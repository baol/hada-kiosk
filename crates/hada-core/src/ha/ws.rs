//! Home Assistant websocket session driver.
//!
//! [`run`] keeps a connection alive for the lifetime of the app: it
//! authenticates, loads the dashboard (unless a local one was given), subscribes
//! to the referenced entities and then forwards state events to the UI while
//! executing service calls coming back from it. Icons, translations and the like
//! are fetched beside that: neither states nor taps wait for them.
//! On any failure it reconnects with exponential backoff.

use crate::actions::ServiceCall;
use crate::artwork::{self, Artwork};
use crate::dashboard_cache::{self, cache_key, source_hash, Stored};
use crate::ha::auth::{Auth, AuthState};
use crate::ha::messages::{auth_message, command, Incoming, WsError};
use crate::icons::IconResources;
use crate::lovelace::LovelaceConfig;
use crate::map::{self, MapStyle, MapView};
use crate::model::{Dashboard, Template};
use crate::normalise;
use crate::state::EntitiesEvent;
use crate::translations::Translations;
use crate::weather::{parse_forecast, ForecastItem, ForecastType};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{interval, timeout, MissedTickBehavior};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async_with_config, MaybeTlsStream, WebSocketStream};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// How often the session checks whether the app was suspended (phone locked, app in
/// the background, computer asleep).
const WAKE_CHECK: Duration = Duration::from_secs(5);
/// A check this much later than due means the process was not running: the server
/// has likely dropped the socket and states were missed, so reconnect at once
/// instead of waiting up to two ping intervals for the ping timeout.
const SUSPEND_GAP: Duration = Duration::from_secs(20);
const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const AUTH_FAIL_BACKOFF: Duration = Duration::from_secs(60);
const CALENDAR_REFRESH: Duration = Duration::from_secs(15 * 60);
/// History and statistics graphs are fetched again this often (the app adds
/// live states to history graphs in between).
const GRAPH_REFRESH: Duration = Duration::from_secs(30 * 60);
/// Cover-wall thumbnails downloading at the same time.
const COVER_DOWNLOADS: usize = 4;

#[derive(Debug, Clone)]
pub struct HaConfig {
    /// `http://host:8123` or `https://…` (also accepts `ws://`/`wss://`).
    pub base_url: String,
    pub auth: Auth,
    /// Where to persist the refresh token obtained through the login flow.
    pub auth_store: Option<std::path::PathBuf>,
    /// Language for `frontend/get_translations`, e.g. `it`.
    pub language: String,
    pub source: DashboardSource,
    /// The dashboard from the on-disk cache, already shown by the UI (remote only).
    pub cached: Option<Stored>,
    /// Where to keep the dashboard cache (remote only).
    pub dashboard_cache: Option<std::path::PathBuf>,
}

/// The dashboard this app shows, kept across reconnects, and the hash of the config
/// text it was made from (see [`dashboard_cache::source_hash`]).
#[derive(Default)]
struct DashState {
    current: Option<Dashboard>,
    hash: Option<u64>,
}

#[derive(Debug, Clone)]
pub enum DashboardSource {
    /// Fetch with `lovelace/config`; `None` = the default dashboard.
    Remote { url_path: Option<String> },
    /// Already loaded from a local YAML file.
    Local(Dashboard),
}

#[derive(Debug, Clone)]
pub enum HaEvent {
    Connecting {
        attempt: u32,
    },
    Connected {
        ha_version: String,
    },
    /// The dashboard to render (sent once per successful connection).
    Dashboard(Dashboard),
    Icons(IconResources),
    /// State translations for the configured language.
    Translations(Translations),
    Entities(EntitiesEvent),
    /// Upcoming events of one calendar entity (`calendar.get_events`).
    Calendar {
        entity_id: String,
        events: Vec<CalendarEvent>,
    },
    /// The areas shown by area cards, with their entities (sent before the states).
    Areas(Vec<crate::area::Area>),
    /// The favourite colours of the lights whose tiles show them.
    EntityOptions(crate::favorites::EntityOptions),
    /// State history of the history graphs' entities (replaces what came before).
    History {
        series: HashMap<String, crate::history::StateHistory>,
    },
    /// Long-term statistics for the statistics graphs over `days` by `period`.
    Statistics {
        days: u32,
        period: String,
        series: HashMap<String, Vec<crate::history::StatPoint>>,
    },
    /// Forecast of one weather entity (`weather/subscribe_forecast`), pushed on every update.
    Forecast {
        entity_id: String,
        /// The type asked for; `None`: any.
        wanted: Option<ForecastType>,
        /// The type it is.
        forecast_type: ForecastType,
        items: Vec<ForecastItem>,
    },
    /// A template as Home Assistant rendered it (`render_template`), pushed
    /// again whenever the result changes; `Err` holds Home Assistant's message.
    Template {
        template: Template,
        result: Result<String, String>,
    },
    CallFailed {
        call: ServiceCall,
        error: String,
    },
    /// Album art asked for with [`HaCommand::FetchArtwork`]; `None` if it failed.
    Artwork {
        entity_id: String,
        url: String,
        image: Option<Artwork>,
    },
    /// A cover-wall thumbnail asked for with [`HaCommand::FetchCover`]; `None` if it failed.
    Cover {
        url: String,
        image: Option<Artwork>,
    },
    /// A map image asked for with [`HaCommand::FetchMap`]; `None` if it failed.
    Map {
        key: String,
        view: MapView,
        image: Option<Artwork>,
    },
    Disconnected {
        reason: String,
        retry_in: Duration,
    },
    /// Token rejected; retrying slowly.
    AuthFailed(String),
}

/// One event as returned by the `calendar.get_events` service response.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct CalendarEvent {
    /// `YYYY-MM-DD` for all-day events, otherwise an ISO date-time with offset.
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
}

#[derive(Debug, Clone)]
pub enum HaCommand {
    CallService(ServiceCall),
    /// Download and decode a media player's artwork or a picture card's image,
    /// shrunk to fit `max_side` (answered with `HaEvent::Artwork`).
    FetchArtwork {
        entity_id: String,
        url: String,
        max_side: u32,
    },
    /// Download a cover of a cover wall as a small thumbnail (answered with
    /// `HaEvent::Cover`). At most a few download at once. Files are kept in
    /// `cache` when given.
    FetchCover {
        url: String,
        cache: Option<std::path::PathBuf>,
    },
    /// Download the tiles of a map card's view and stitch them (answered with
    /// `HaEvent::Map`). Tiles are kept in `cache` when given.
    FetchMap {
        key: String,
        view: MapView,
        style: MapStyle,
        cache: Option<std::path::PathBuf>,
    },
    /// Fetch the dashboard again on the open connection; shown if it changed.
    /// Nothing when not connected: every connection starts with that check.
    RefreshDashboard,
    /// Drop the connection and start over (re-fetches the dashboard).
    Reload,
    Shutdown,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("invalid Home Assistant URL: {0}")]
    Url(String),
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("connection timed out")]
    Timeout,
    #[error("authentication rejected: {0}")]
    Auth(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("websocket error: {0}")]
    Ws(String),
    #[error("{0}")]
    Server(WsError),
    #[error("dashboard config invalid: {0}")]
    Dashboard(String),
    #[error("connection closed")]
    Closed,
}

enum SessionEnd {
    Shutdown,
    Reconnect,
}

/// Turn the configured base URL into the websocket endpoint.
pub fn websocket_url(base: &str) -> Result<String, SessionError> {
    let mut u = url::Url::parse(base.trim()).map_err(|e| SessionError::Url(e.to_string()))?;
    let scheme = match u.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(SessionError::Url(format!("unsupported scheme {other}"))),
    };
    u.set_scheme(scheme)
        .map_err(|_| SessionError::Url("cannot set scheme".into()))?;
    let path = u.path().trim_end_matches('/');
    let new_path = if path.ends_with("/api/websocket") {
        path.to_string()
    } else {
        format!("{path}/api/websocket")
    };
    u.set_path(&new_path);
    u.set_query(None);
    u.set_fragment(None);
    Ok(u.to_string())
}

/// Split a Home Assistant address into (base URL, dashboard url_path, view path).
///
/// `http://host:8123` → base only; `http://host:8123/lovelace/kiosk` → default
/// dashboard (`lovelace`) and view `kiosk`; `http://host:8123/dashboard-x/1` →
/// dashboard `dashboard-x`, view `1`. `/api/websocket` is ignored.
pub fn split_dashboard_url(input: &str) -> (String, Option<String>, Option<String>) {
    let Ok(mut u) = url::Url::parse(input.trim()) else {
        return (input.trim().to_string(), None, None);
    };
    let segments: Vec<String> = u
        .path_segments()
        .map(|p| p.filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    u.set_path("/");
    u.set_query(None);
    u.set_fragment(None);
    let base = u.to_string().trim_end_matches('/').to_string();
    if segments.first().map(String::as_str) == Some("api") || segments.is_empty() {
        return (base, None, None);
    }
    let dashboard = match segments[0].as_str() {
        "lovelace" => None,
        other => Some(other.to_string()),
    };
    let view = segments.get(1).cloned();
    (base, dashboard, view)
}

type Tx = SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>;
type Rx = SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>;

struct Conn {
    tx: Tx,
    rx: Rx,
    next_id: u64,
    /// Events received while waiting for a result; replayed afterwards.
    stray_events: Vec<Incoming>,
}

impl Conn {
    async fn send(&mut self, kind: &str, fields: Value) -> Result<u64, SessionError> {
        let id = self.next_id;
        self.next_id += 1;
        self.tx
            .send(Message::text(command(id, kind, fields)))
            .await
            .map_err(|e| SessionError::Ws(e.to_string()))?;
        Ok(id)
    }

    async fn next_message(&mut self) -> Result<Incoming, SessionError> {
        loop {
            match self.rx.next().await {
                None => return Err(SessionError::Closed),
                Some(Err(e)) => return Err(SessionError::Ws(e.to_string())),
                Some(Ok(Message::Text(t))) => {
                    return serde_json::from_str::<Incoming>(t.as_str())
                        .map_err(|e| SessionError::Protocol(format!("bad JSON from server: {e}")));
                }
                Some(Ok(Message::Close(_))) => return Err(SessionError::Closed),
                // Binary frames are not used by HA; ping/pong are handled by tungstenite.
                Some(Ok(_)) => continue,
            }
        }
    }

    /// Send a command and wait for its `result`. Events seen meanwhile are kept.
    async fn request(
        &mut self,
        kind: &str,
        fields: Value,
    ) -> Result<Option<Box<RawValue>>, SessionError> {
        let id = self.send(kind, fields).await?;
        let mut results = self.results(&[id]).await?;
        results.remove(0).map_err(SessionError::Server)
    }

    /// Wait for the results of commands sent before, in their order. Events seen meanwhile are kept.
    async fn results(&mut self, ids: &[u64]) -> Result<Vec<Answer>, SessionError> {
        let mut results: Vec<Option<Answer>> = ids.iter().map(|_| None).collect();
        let fut = async {
            while results.iter().any(Option::is_none) {
                let msg = self.next_message().await?;
                match msg.kind.as_str() {
                    "result" => {
                        let Some(i) = ids.iter().position(|id| msg.id == Some(*id)) else {
                            continue;
                        };
                        results[i] = Some(if msg.success.unwrap_or(false) {
                            Ok(msg.result)
                        } else {
                            Err(msg.error.unwrap_or(WsError {
                                code: "unknown_error".into(),
                                message: "request failed".into(),
                            }))
                        });
                    }
                    "event" => self.stray_events.push(msg),
                    _ => {}
                }
            }
            Ok(())
        };
        timeout(REQUEST_TIMEOUT, fut)
            .await
            .map_err(|_| SessionError::Timeout)??;
        Ok(results.into_iter().flatten().collect())
    }
}

/// A command's result, or the server's refusal.
type Answer = Result<Option<Box<RawValue>>, WsError>;

/// Drive the connection forever (until [`HaCommand::Shutdown`]).
pub async fn run<F>(cfg: HaConfig, mut cmds: mpsc::UnboundedReceiver<HaCommand>, emit: F)
where
    F: Fn(HaEvent) + Send + 'static,
{
    let mut backoff = MIN_BACKOFF;
    let mut attempt: u32 = 0;
    let mut auth = AuthState::new(cfg.auth.clone(), &cfg.base_url, cfg.auth_store.clone());
    let mut dash = match &cfg.cached {
        Some(c) => DashState {
            current: Some(c.dashboard.clone()),
            hash: Some(c.source_hash),
        },
        None => DashState::default(),
    };
    loop {
        attempt += 1;
        emit(HaEvent::Connecting { attempt });
        let outcome = session(&cfg, &mut auth, &mut cmds, &emit, &mut dash).await;
        let wait = match outcome {
            Ok(SessionEnd::Shutdown) => return,
            Ok(SessionEnd::Reconnect) => {
                backoff = MIN_BACKOFF;
                MIN_BACKOFF
            }
            Err(SessionError::Auth(msg)) => {
                tracing::error!("authentication failed: {msg}");
                emit(HaEvent::AuthFailed(msg));
                // With the trusted-networks flow a fresh token is fetched on the next
                // attempt, so retry soon; a rejected long-lived token will not fix itself.
                if auth.is_trusted_network() {
                    auth.invalidate();
                    Duration::from_secs(5)
                } else {
                    AUTH_FAIL_BACKOFF
                }
            }
            Err(e) => {
                tracing::warn!("connection lost: {e}; retrying in {backoff:?}");
                emit(HaEvent::Disconnected {
                    reason: e.to_string(),
                    retry_in: backoff,
                });
                let w = backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                w
            }
        };
        // Wait, but keep draining commands so a Shutdown is honoured promptly.
        let sleep = tokio::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                cmd = cmds.recv() => match cmd {
                    None | Some(HaCommand::Shutdown) => return,
                    Some(HaCommand::Reload) => break,
                    Some(HaCommand::CallService(call)) => emit(HaEvent::CallFailed {
                        call,
                        error: "not connected".into(),
                    }),
                    // The UI asks again when the dashboard is rebuilt on reconnecting.
                    Some(HaCommand::FetchCover { url, .. }) => emit(HaEvent::Cover { url, image: None }),
                    Some(HaCommand::FetchArtwork { .. } | HaCommand::FetchMap { .. } | HaCommand::RefreshDashboard) => {}
                },
            }
        }
    }
}

async fn session<F>(
    cfg: &HaConfig,
    auth: &mut AuthState,
    cmds: &mut mpsc::UnboundedReceiver<HaCommand>,
    emit: &F,
    dash: &mut DashState,
) -> Result<SessionEnd, SessionError>
where
    F: Fn(HaEvent),
{
    let url = websocket_url(&cfg.base_url)?;
    let token = auth
        .access_token(&cfg.base_url)
        .await
        .map_err(|e| SessionError::Auth(e.to_string()))?;
    tracing::info!("connecting to {url}");
    // No Nagle: it holds a small message (a tap) back while an earlier one is not
    // acknowledged yet, which can take 40 ms and more.
    let connect = connect_async_with_config(url, None, true);
    let (stream, _) = timeout(CONNECT_TIMEOUT, connect)
        .await
        .map_err(|_| SessionError::Timeout)?
        .map_err(|e| SessionError::Connect(e.to_string()))?;
    let (tx, rx) = stream.split();
    let mut conn = Conn {
        tx,
        rx,
        next_id: 1,
        stray_events: Vec::new(),
    };

    // --- auth -------------------------------------------------------------
    let first = timeout(CONNECT_TIMEOUT, conn.next_message())
        .await
        .map_err(|_| SessionError::Timeout)??;
    if first.kind != "auth_required" {
        return Err(SessionError::Protocol(format!(
            "expected auth_required, got {}",
            first.kind
        )));
    }
    conn.tx
        .send(Message::text(auth_message(&token)))
        .await
        .map_err(|e| SessionError::Ws(e.to_string()))?;
    let resp = timeout(CONNECT_TIMEOUT, conn.next_message())
        .await
        .map_err(|_| SessionError::Timeout)??;
    match resp.kind.as_str() {
        "auth_ok" => {}
        "auth_invalid" => {
            return Err(SessionError::Auth(
                resp.message.unwrap_or_else(|| "invalid token".into()),
            ))
        }
        other => {
            return Err(SessionError::Protocol(format!(
                "expected auth_ok, got {other}"
            )))
        }
    }
    let ha_version = resp
        .ha_version
        .clone()
        .or(first.ha_version)
        .unwrap_or_default();
    tracing::info!("authenticated with Home Assistant {ha_version}");
    emit(HaEvent::Connected { ha_version });

    // --- dashboard --------------------------------------------------------
    // On every connect: is the cached / shown dashboard still current?
    let dashboard = match &cfg.source {
        DashboardSource::Local(d) => {
            emit(HaEvent::Dashboard(d.clone()));
            d.clone()
        }
        DashboardSource::Remote { url_path } => {
            let raw = conn
                .request("lovelace/config", lovelace_fields(url_path))
                .await?;
            update_dashboard(
                cfg,
                dash,
                raw.as_deref().map_or("null", RawValue::get),
                emit,
            )?;
            dash.current
                .clone()
                .ok_or_else(|| SessionError::Dashboard("no dashboard".into()))?
        }
    };
    let mut ids: Vec<String> = dashboard
        .entity_ids()
        .iter()
        .map(|s| s.to_string())
        .collect();
    let calendars: Vec<(String, u32)> = dashboard
        .calendar_entities()
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    let history_ids: Vec<String> = dashboard
        .history_entities()
        .keys()
        .map(|k| k.to_string())
        .collect();
    let history_hours = dashboard
        .history_entities()
        .values()
        .copied()
        .max()
        .unwrap_or(24);
    let statistics = dashboard.statistics_requests();
    let forecasts = dashboard.forecasts();
    let templates = dashboard.templates();

    // --- areas (best effort): their entities join the subscription ---------
    let area_ids = dashboard.area_ids();
    if !area_ids.is_empty() {
        // Asked for together, so it takes one round trip.
        let kinds = [
            "config/area_registry/list",
            "config/device_registry/list",
            "config/entity_registry/list_for_display",
        ];
        let mut asked = Vec::new();
        for kind in kinds {
            asked.push(conn.send(kind, Value::Null).await?);
        }
        let mut parts = Vec::new();
        for (kind, result) in kinds.iter().zip(conn.results(&asked).await?) {
            match result {
                Ok(v) => parts.push(decode::<Value>(v.as_deref()).unwrap_or(Value::Null)),
                Err(e) => tracing::warn!("{kind} failed: {e}"),
            }
        }
        if let [areas, devices, entities] = parts.as_slice() {
            let all = crate::area::resolve(areas, devices, entities);
            let known: Vec<&str> = all.iter().map(|a| a.id.as_str()).collect();
            if area_ids.iter().any(|id| !known.contains(&id.as_str())) {
                tracing::warn!("areas in Home Assistant: {}", known.join(", "));
            }
            let areas: Vec<crate::area::Area> = all
                .into_iter()
                .filter(|a| area_ids.contains(&a.id))
                .collect();
            for id in &area_ids {
                match areas.iter().find(|a| &a.id == id) {
                    Some(a) => tracing::info!("area {id}: {} entities", a.entities.len()),
                    None => tracing::warn!("area {id} not found"),
                }
            }
            for a in &areas {
                for e in &a.entities {
                    if !ids.contains(e) {
                        ids.push(e.clone());
                    }
                }
            }
            emit(HaEvent::Areas(areas));
        }
    }

    // --- subscribe ----------------------------------------------------------
    let sub_id = conn.next_id;
    conn.request("subscribe_entities", json!({ "entity_ids": ids }))
        .await?;
    for ev in std::mem::take(&mut conn.stray_events) {
        handle_event(&ev, sub_id, emit);
    }
    // Dashboard edits in Home Assistant (allowed for non-admin users too).
    let lovelace_sub = match &cfg.source {
        DashboardSource::Remote { .. } => Some(
            conn.send(
                "subscribe_events",
                json!({ "event_type": "lovelace_updated" }),
            )
            .await?,
        ),
        DashboardSource::Local(_) => None,
    };
    let mut refetch = Refetch::default();

    // --- icons, translations, light favourites (best effort) -----------------
    // Their results come in the main loop. Non-admin users may read entries.
    let mut pending_extras: HashMap<u64, Extra> = HashMap::new();
    let component = json!({ "category": "entity_component" });
    let id = conn.send("frontend/get_icons", component).await?;
    pending_extras.insert(id, Extra::Icons);
    let fields = json!({ "language": cfg.language, "category": "entity_component" });
    let id = conn.send("frontend/get_translations", fields).await?;
    pending_extras.insert(id, Extra::Translations);
    let entities = dashboard.entities_with_options();
    if !entities.is_empty() {
        let fields = json!({ "entity_ids": entities });
        let id = conn
            .send("config/entity_registry/get_entries", fields)
            .await?;
        pending_extras.insert(id, Extra::EntityOptions);
    }

    // --- main loop ----------------------------------------------------------
    let mut ping = interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.tick().await; // first tick fires immediately; skip it
    let mut awaiting_pong: Option<u64> = None;
    let mut wake = interval(WAKE_CHECK);
    wake.set_missed_tick_behavior(MissedTickBehavior::Delay);
    wake.tick().await;
    let mut last_wake = (std::time::Instant::now(), std::time::SystemTime::now());
    let mut pending_calls: HashMap<u64, ServiceCall> = HashMap::new();
    let mut pending_calendars: HashMap<u64, String> = HashMap::new();
    let mut calendar_tick = interval(CALENDAR_REFRESH);
    calendar_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut pending_history: Option<u64> = None;
    let mut pending_statistics: HashMap<u64, (u32, String)> = HashMap::new();
    let mut graph_tick = interval(GRAPH_REFRESH);
    graph_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Artwork downloads, and the reading of long results, run beside the websocket
    // and report back here.
    let (art_tx, mut art_rx) = mpsc::unbounded_channel::<HaEvent>();
    // Cover walls ask for many covers while scrolling: a few downloads at a time.
    let cover_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(COVER_DOWNLOADS));
    // Forecast subscriptions: awaiting their result (with the types left to try), and active.
    type Forecast = (std::sync::Arc<str>, Option<ForecastType>);
    let mut forecast_pending: HashMap<u64, (Forecast, ForecastType, Vec<ForecastType>)> =
        HashMap::new();
    let mut forecast_subs: HashMap<u64, (Forecast, ForecastType)> = HashMap::new();
    for forecast in forecasts {
        let mut types = ForecastType::candidates(forecast.1);
        let first = types.remove(0);
        let id = subscribe_forecast(&mut conn, &forecast.0, first).await?;
        forecast_pending.insert(id, (forecast, first, types));
    }
    // Template subscriptions, by id: their results come as events.
    let mut template_subs: HashMap<u64, Template> = HashMap::new();
    for t in templates {
        let id = conn
            .send(
                "render_template",
                json!({
                    "template": t.template,
                    "entity_ids": t.entity_ids,
                    "report_errors": true,
                    "strict": false,
                }),
            )
            .await?;
        template_subs.insert(id, t);
    }

    loop {
        tokio::select! {
            msg = conn.next_message() => {
                let msg = msg?;
                match msg.kind.as_str() {
                    "event" => {
                        let forecast = msg.id.and_then(|id| {
                            forecast_subs.get(&id).cloned()
                                .or_else(|| forecast_pending.get(&id).map(|(e, t, _)| (e.clone(), *t)))
                        });
                        match forecast {
                            Some(((entity_id, wanted), got)) => handle_forecast_event(&msg, &entity_id, wanted, got, emit),
                            None if msg.id.is_some_and(|id| template_subs.contains_key(&id)) => {
                                let template = template_subs[&msg.id.unwrap_or_default()].clone();
                                if let Some(result) = template_event(&msg) {
                                    emit(HaEvent::Template { template, result });
                                }
                            }
                            None if msg.id.is_some() && msg.id == lovelace_sub => {
                                if let DashboardSource::Remote { url_path } = &cfg.source {
                                    if is_our_dashboard(&msg, url_path.as_deref()) {
                                        tracing::info!("dashboard edited in Home Assistant: checking");
                                        refetch.ask(&mut conn, &cfg.source).await?;
                                    }
                                }
                            }
                            None => handle_event(&msg, sub_id, emit),
                        }
                    }
                    "pong" => awaiting_pong = None,
                    "result" => {
                        if msg.id.is_some() && msg.id == refetch.pending {
                            refetch.pending = None;
                            if msg.success.unwrap_or(false) {
                                let text = msg.result.as_deref().map_or("null", RawValue::get);
                                if update_dashboard(cfg, dash, text, emit)? {
                                    // New entities, calendars or forecasts: subscribe afresh.
                                    let _ = conn.tx.send(Message::Close(None)).await;
                                    return Ok(SessionEnd::Reconnect);
                                }
                            } else {
                                tracing::warn!("reloading the dashboard failed: {:?}", msg.error);
                            }
                            if std::mem::take(&mut refetch.again) {
                                refetch.ask(&mut conn, &cfg.source).await?;
                            }
                        } else if let Some(t) = msg.id.and_then(|id| template_subs.get(&id)).filter(|_| !msg.success.unwrap_or(false)) {
                            // Refused at once (a syntax error): no events follow.
                            let error = msg.error.as_ref().map_or_else(|| "template error".to_string(), |e| e.message.clone());
                            tracing::warn!("template refused: {error}");
                            emit(HaEvent::Template { template: t.clone(), result: Err(error) });
                        } else if msg.id.is_some() && msg.id == lovelace_sub && !msg.success.unwrap_or(false) {
                            tracing::warn!("cannot follow dashboard edits: {:?}", msg.error);
                        } else if let Some((forecast, tried, mut rest)) = msg.id.and_then(|id| forecast_pending.remove(&id)) {
                            let entity_id = forecast.0.clone();
                            if msg.success.unwrap_or(false) {
                                tracing::info!("{entity_id}: {} forecast subscribed", tried.as_str());
                                forecast_subs.insert(msg.id.unwrap_or_default(), (forecast, tried));
                            } else if !rest.is_empty() {
                                let next = rest.remove(0);
                                tracing::info!("{entity_id}: no {} forecast, trying {}", tried.as_str(), next.as_str());
                                let id = subscribe_forecast(&mut conn, &entity_id, next).await?;
                                forecast_pending.insert(id, (forecast, next, rest));
                            } else {
                                tracing::warn!("{entity_id}: no forecast available: {:?}", msg.error);
                            }
                        } else if msg.id.is_some() && msg.id == pending_history {
                            pending_history = None;
                            if msg.success.unwrap_or(false) {
                                read_aside(msg.result, "the history", &art_tx, |v: Value| {
                                    HaEvent::History { series: crate::history::parse_history(&v) }
                                });
                            } else {
                                tracing::warn!("history/history_during_period failed: {:?}", msg.error);
                            }
                        } else if let Some((days, period)) = msg.id.and_then(|id| pending_statistics.remove(&id)) {
                            if msg.success.unwrap_or(false) {
                                read_aside(msg.result, "statistics", &art_tx, move |v: Value| {
                                    HaEvent::Statistics { days, period, series: crate::history::parse_statistics(&v) }
                                });
                            } else {
                                tracing::warn!("recorder/statistics_during_period failed: {:?}", msg.error);
                            }
                        } else if let Some(extra) = msg.id.and_then(|id| pending_extras.remove(&id)) {
                            if msg.success.unwrap_or(false) {
                                match extra {
                                    Extra::Icons => read_aside(msg.result, "icons", &art_tx, HaEvent::Icons),
                                    Extra::Translations => read_aside(msg.result, "translations", &art_tx, HaEvent::Translations),
                                    Extra::EntityOptions => read_aside(msg.result, "entity options", &art_tx, |v: Value| {
                                        HaEvent::EntityOptions(crate::favorites::from_registry_entries(&v))
                                    }),
                                }
                            } else {
                                tracing::warn!("fetching {extra:?} failed: {:?}", msg.error);
                            }
                        } else if let Some(entity_id) = msg.id.and_then(|id| pending_calendars.remove(&id)) {
                            handle_calendar_result(entity_id, &msg, emit);
                        } else if let Some(call) = msg.id.and_then(|id| pending_calls.remove(&id)) {
                            if !msg.success.unwrap_or(false) {
                                let error = msg.error.map(|e| e.to_string()).unwrap_or_else(|| "unknown error".into());
                                tracing::warn!("service call {}.{} failed: {error}", call.domain, call.service);
                                emit(HaEvent::CallFailed { call, error });
                            }
                        }
                    }
                    other => tracing::debug!("ignoring message type {other}"),
                }
            }
            cmd = cmds.recv() => match cmd {
                None | Some(HaCommand::Shutdown) => {
                    let _ = conn.tx.send(Message::Close(None)).await;
                    return Ok(SessionEnd::Shutdown);
                }
                Some(HaCommand::Reload) => {
                    let _ = conn.tx.send(Message::Close(None)).await;
                    return Ok(SessionEnd::Reconnect);
                }
                Some(HaCommand::RefreshDashboard) => {
                    tracing::info!("dashboard refresh asked for: checking");
                    refetch.ask(&mut conn, &cfg.source).await?;
                }
                Some(HaCommand::CallService(call)) => {
                    let fields = serde_json::to_value(&call).unwrap_or(Value::Null);
                    let id = conn.send("call_service", fields).await?;
                    pending_calls.insert(id, call);
                }
                Some(HaCommand::FetchArtwork {
                    entity_id,
                    url,
                    max_side,
                }) => {
                    let tx = art_tx.clone();
                    tokio::spawn(async move {
                        let image = match artwork::fetch_sized(&url, max_side).await {
                            Ok(a) => Some(a),
                            Err(e) => {
                                tracing::warn!("artwork for {entity_id}: {e}");
                                None
                            }
                        };
                        let _ = tx.send(HaEvent::Artwork { entity_id, url, image });
                    });
                }
                Some(HaCommand::FetchCover { url, cache }) => {
                    let tx = art_tx.clone();
                    let slots = cover_slots.clone();
                    tokio::spawn(async move {
                        let _slot = slots.acquire().await;
                        let image = match artwork::fetch_cached(&url, crate::wall::THUMB_SIDE, cache.as_deref()).await {
                            Ok(a) => Some(a),
                            Err(e) => {
                                tracing::warn!("cover {url}: {e}");
                                None
                            }
                        };
                        let _ = tx.send(HaEvent::Cover { url, image });
                    });
                }
                Some(HaCommand::FetchMap { key, view, style, cache }) => {
                    let tx = art_tx.clone();
                    tokio::spawn(async move {
                        let image = match map::render(&view, style, cache.as_deref()).await {
                            Ok(a) => Some(a),
                            Err(e) => {
                                tracing::warn!("map {key}: {e}");
                                None
                            }
                        };
                        let _ = tx.send(HaEvent::Map { key, view, image });
                    });
                }
            },
            Some(ev) = art_rx.recv() => emit(ev),
            _ = wake.tick() => {
                let now = (std::time::Instant::now(), std::time::SystemTime::now());
                if let Some(gap) = suspended_for(last_wake, now) {
                    tracing::info!("app was suspended for {gap:?}; reconnecting");
                    return Ok(SessionEnd::Reconnect);
                }
                last_wake = now;
            }
            _ = ping.tick() => {
                if awaiting_pong.is_some() {
                    return Err(SessionError::Protocol("ping timeout".into()));
                }
                awaiting_pong = Some(conn.send("ping", Value::Null).await?);
            }
            // Fires immediately on the first tick, then every GRAPH_REFRESH.
            _ = graph_tick.tick() => {
                let now = crate::timefmt::now_unix();
                if !history_ids.is_empty() && pending_history.is_none() {
                    let fields = crate::history::history_request(&history_ids, history_hours, now);
                    pending_history = Some(conn.send("history/history_during_period", fields).await?);
                }
                for r in &statistics {
                    let ids: Vec<String> = r.ids.iter().map(|i| i.to_string()).collect();
                    let fields = crate::history::statistics_request(&ids, r.days, &r.period, now);
                    let id = conn.send("recorder/statistics_during_period", fields).await?;
                    pending_statistics.insert(id, (r.days, r.period.clone()));
                }
            }
            // Fires immediately on the first tick, then every CALENDAR_REFRESH.
            _ = calendar_tick.tick() => {
                for (entity_id, days) in &calendars {
                    let fields = json!({
                        "domain": "calendar",
                        "service": "get_events",
                        "service_data": { "duration": { "days": days } },
                        "target": { "entity_id": entity_id },
                        "return_response": true,
                    });
                    let id = conn.send("call_service", fields).await?;
                    pending_calendars.insert(id, entity_id.clone());
                }
            }
        }
    }
}

async fn subscribe_forecast(
    conn: &mut Conn,
    entity_id: &str,
    forecast_type: ForecastType,
) -> Result<u64, SessionError> {
    conn.send(
        "weather/subscribe_forecast",
        json!({ "entity_id": entity_id, "forecast_type": forecast_type.as_str() }),
    )
    .await
}

/// A `render_template` event: `{"result": …, "listeners": …}`, or with
/// `report_errors`, `{"error": "…", "level": "ERROR" | "WARNING"}`. A warning
/// (an undefined variable, say) leaves the result as it was.
fn template_event(msg: &Incoming) -> Option<Result<String, String>> {
    let ev = msg.event.as_ref()?;
    if let Some(error) = ev.get("error").and_then(Value::as_str) {
        if ev.get("level").and_then(Value::as_str) == Some("WARNING") {
            tracing::info!("template warning: {error}");
            return None;
        }
        return Some(Err(error.to_string()));
    }
    // Home Assistant parses results that look like numbers or lists.
    Some(Ok(match ev.get("result")? {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }))
}

/// `{"type": "daily", "forecast": [...] | null}`
fn handle_forecast_event<F: Fn(HaEvent)>(
    msg: &Incoming,
    entity_id: &str,
    wanted: Option<ForecastType>,
    forecast_type: ForecastType,
    emit: &F,
) {
    let Some(ev) = &msg.event else { return };
    let items = parse_forecast(ev.get("forecast").unwrap_or(&Value::Null));
    emit(HaEvent::Forecast {
        entity_id: entity_id.to_string(),
        wanted,
        forecast_type,
        items,
    });
}

/// What makes states look better, but is not needed to show them.
#[derive(Debug)]
enum Extra {
    Icons,
    Translations,
    EntityOptions,
}

/// Parse a result that can be long beside the network thread, so that states and
/// taps do not wait for it.
fn read_aside<T: serde::de::DeserializeOwned>(
    raw: Option<Box<RawValue>>,
    what: &'static str,
    done: &mpsc::UnboundedSender<HaEvent>,
    event: impl FnOnce(T) -> HaEvent + Send + 'static,
) {
    let done = done.clone();
    tokio::task::spawn_blocking(move || match decode::<T>(raw.as_deref()) {
        Ok(v) => {
            let _ = done.send(event(v));
        }
        Err(e) => tracing::warn!("cannot parse {what}: {e}"),
    });
}

/// Decode a command result straight from its JSON text.
fn decode<T: serde::de::DeserializeOwned>(raw: Option<&RawValue>) -> serde_json::Result<T> {
    serde_json::from_str(raw.map_or("null", RawValue::get))
}

fn lovelace_fields(url_path: &Option<String>) -> Value {
    let mut fields = json!({ "force": false });
    if let Some(p) = url_path {
        fields["url_path"] = json!(p);
    }
    fields
}

/// Fetching the dashboard again on an open connection.
#[derive(Default)]
struct Refetch {
    /// The request being answered.
    pending: Option<u64>,
    /// Asked again meanwhile: that answer may be from before the last edit.
    again: bool,
}

impl Refetch {
    async fn ask(&mut self, conn: &mut Conn, source: &DashboardSource) -> Result<(), SessionError> {
        let DashboardSource::Remote { url_path } = source else {
            return Ok(());
        };
        if self.pending.is_some() {
            self.again = true;
        } else {
            let fields = lovelace_fields(url_path);
            self.pending = Some(conn.send("lovelace/config", fields).await?);
        }
        Ok(())
    }
}

/// `lovelace_updated` carries `{"url_path": ...}`. The default dashboard is null, or
/// "lovelace" since Home Assistant 2026.2, which still answers a request without a
/// `url_path` with it.
fn is_our_dashboard(msg: &Incoming, url_path: Option<&str>) -> bool {
    let edited = msg
        .event
        .as_ref()
        .and_then(|e| e.get("data"))
        .and_then(|d| d.get("url_path"))
        .and_then(Value::as_str);
    edited.unwrap_or("lovelace") == url_path.unwrap_or("lovelace")
}

/// The dashboard config as received. Unchanged text (same hash) costs nothing;
/// changed text is parsed, normalised, shown and cached. Returns whether it changed.
fn update_dashboard<F: Fn(HaEvent)>(
    cfg: &HaConfig,
    dash: &mut DashState,
    text: &str,
    emit: &F,
) -> Result<bool, SessionError> {
    // RUST_LOG=trace shows the config as Home Assistant sent it.
    tracing::trace!("dashboard config: {text}");
    let hash = source_hash(text);
    if dash.current.is_some() && dash.hash == Some(hash) {
        tracing::info!("dashboard unchanged");
        return Ok(false);
    }
    let started = std::time::Instant::now();
    let lovelace: LovelaceConfig =
        serde_json::from_str(text).map_err(|e| SessionError::Dashboard(e.to_string()))?;
    let dashboard = normalise::normalise(&lovelace);
    tracing::info!(
        "dashboard parsed and normalised in {:.1} ms ({} bytes of JSON)",
        started.elapsed().as_secs_f64() * 1000.0,
        text.len()
    );
    if let (Some(path), DashboardSource::Remote { url_path }) = (&cfg.dashboard_cache, &cfg.source)
    {
        let stored = Stored {
            key: cache_key(&cfg.base_url, url_path.as_deref()),
            source_hash: hash,
            dashboard: dashboard.clone(),
        };
        match dashboard_cache::save(path, &stored) {
            Ok(()) => tracing::info!("dashboard cached in {}", path.display()),
            Err(e) => tracing::warn!("cannot cache the dashboard in {}: {e}", path.display()),
        }
    }
    dash.current = Some(dashboard.clone());
    dash.hash = Some(hash);
    emit(HaEvent::Dashboard(dashboard));
    Ok(true)
}

fn handle_calendar_result<F: Fn(HaEvent)>(entity_id: String, msg: &Incoming, emit: &F) {
    if !msg.success.unwrap_or(false) {
        tracing::warn!(
            "calendar.get_events for {entity_id} failed: {:?}",
            msg.error
        );
        return;
    }
    // {"response": {"calendar.x": {"events": [...]}}}
    #[derive(serde::Deserialize)]
    struct Response {
        #[serde(default)]
        response: HashMap<String, Events>,
    }
    #[derive(serde::Deserialize)]
    struct Events {
        #[serde(default)]
        events: Vec<CalendarEvent>,
    }
    match decode::<Response>(msg.result.as_deref()) {
        Ok(mut r) => {
            let mut events = r
                .response
                .remove(&entity_id)
                .map(|e| e.events)
                .unwrap_or_default();
            events.sort_by(|a, b| a.start.cmp(&b.start));
            emit(HaEvent::Calendar { entity_id, events });
        }
        Err(e) => tracing::warn!("cannot parse calendar events for {entity_id}: {e}"),
    }
}

fn handle_event<F: Fn(HaEvent)>(msg: &Incoming, sub_id: u64, emit: &F) {
    if msg.id != Some(sub_id) {
        return;
    }
    let Some(ev) = &msg.event else { return };
    match serde_json::from_value::<EntitiesEvent>(ev.clone()) {
        Ok(e) => emit(HaEvent::Entities(e)),
        Err(e) => tracing::warn!("cannot parse entities event: {e}"),
    }
}

/// How long the process was not running between two wake checks, if that is more
/// than [`SUSPEND_GAP`]. Both clocks count: the wall clock goes on while the device
/// sleeps (the monotonic one stops on Apple and Linux), and a check that fires late
/// on the monotonic clock means the app was frozen while the device was awake.
fn suspended_for(
    last: (std::time::Instant, std::time::SystemTime),
    now: (std::time::Instant, std::time::SystemTime),
) -> Option<Duration> {
    let mono = now.0.saturating_duration_since(last.0);
    let wall = now.1.duration_since(last.1).unwrap_or_default();
    let late = mono.max(wall).saturating_sub(WAKE_CHECK);
    (late > SUSPEND_GAP).then_some(late)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_events() {
        let ev = |event: &str| -> Incoming {
            serde_json::from_str(&format!(r#"{{"id":7,"type":"event","event":{event}}}"#)).unwrap()
        };
        assert_eq!(
            template_event(&ev(r#"{"result":"21 °C","listeners":{}}"#)),
            Some(Ok("21 °C".into()))
        );
        // A result that looks like a number comes parsed.
        assert_eq!(
            template_event(&ev(r#"{"result":21.5,"listeners":{}}"#)),
            Some(Ok("21.5".into()))
        );
        assert_eq!(
            template_event(&ev(
                r#"{"error":"UndefinedError: 'x' is undefined","level":"ERROR"}"#
            )),
            Some(Err("UndefinedError: 'x' is undefined".into()))
        );
        // A warning keeps what was shown.
        assert_eq!(
            template_event(&ev(
                r#"{"error":"Template variable warning","level":"WARNING"}"#
            )),
            None
        );
    }

    #[test]
    fn lovelace_updated_matches_our_dashboard_only() {
        let ev = |data: &str| -> Incoming {
            serde_json::from_str(&format!(
                r#"{{"id":5,"type":"event","event":{{"event_type":"lovelace_updated","data":{data}}}}}"#
            ))
            .unwrap()
        };
        // The default dashboard is null, or "lovelace" since Home Assistant 2026.2.
        for data in [r#"{"url_path":null}"#, r#"{"url_path":"lovelace"}"#] {
            assert!(is_our_dashboard(&ev(data), None));
            assert!(is_our_dashboard(&ev(data), Some("lovelace")));
            assert!(!is_our_dashboard(&ev(data), Some("kiosk")));
        }
        assert!(!is_our_dashboard(
            &ev(r#"{"url_path":null}"#),
            Some("kiosk")
        ));
        assert!(is_our_dashboard(
            &ev(r#"{"url_path":"kiosk"}"#),
            Some("kiosk")
        ));
        assert!(!is_our_dashboard(&ev(r#"{"url_path":"kiosk"}"#), None));
        assert!(!is_our_dashboard(
            &ev(r#"{"url_path":"other"}"#),
            Some("kiosk")
        ));
    }

    #[test]
    fn notices_a_suspended_app() {
        use std::time::{Instant, SystemTime};
        let t0 = (Instant::now(), SystemTime::now());
        let at = |mono: u64, wall: u64| {
            (
                t0.0 + Duration::from_secs(mono),
                t0.1 + Duration::from_secs(wall),
            )
        };
        assert_eq!(suspended_for(t0, at(5, 5)), None, "on time");
        assert_eq!(suspended_for(t0, at(6, 7)), None, "a little late");
        assert_eq!(
            suspended_for(t0, at(5, 3605)),
            Some(Duration::from_secs(3600)),
            "device slept: only the wall clock moved"
        );
        assert_eq!(
            suspended_for(t0, at(605, 605)),
            Some(Duration::from_secs(600)),
            "app frozen while the device was awake"
        );
        // The wall clock set back must not panic or count.
        assert_eq!(suspended_for(at(0, 100), at(5, 0)), None);
    }

    #[test]
    fn url_mapping() {
        assert_eq!(
            websocket_url("http://ha.local:8123").unwrap(),
            "ws://ha.local:8123/api/websocket"
        );
        assert_eq!(
            websocket_url("https://ha.example.com/").unwrap(),
            "wss://ha.example.com/api/websocket"
        );
        assert_eq!(
            websocket_url("ws://1.2.3.4:8123/api/websocket").unwrap(),
            "ws://1.2.3.4:8123/api/websocket"
        );
        assert_eq!(
            websocket_url("https://host/prefix").unwrap(),
            "wss://host/prefix/api/websocket"
        );
        assert!(websocket_url("ftp://x").is_err());
        assert!(websocket_url("not a url").is_err());
    }

    #[test]
    fn dashboard_urls() {
        assert_eq!(
            split_dashboard_url("http://localhost:8123"),
            ("http://localhost:8123".into(), None, None)
        );
        assert_eq!(
            split_dashboard_url("http://localhost:8123/lovelace/kiosk"),
            ("http://localhost:8123".into(), None, Some("kiosk".into()))
        );
        assert_eq!(
            split_dashboard_url("https://ha.example.com/dashboard-kiosk/0?edit=1"),
            (
                "https://ha.example.com".into(),
                Some("dashboard-kiosk".into()),
                Some("0".into())
            )
        );
        assert_eq!(
            split_dashboard_url("ws://1.2.3.4:8123/api/websocket"),
            ("ws://1.2.3.4:8123".into(), None, None)
        );
        assert_eq!(
            split_dashboard_url("http://localhost:8123/lovelace"),
            ("http://localhost:8123".into(), None, None)
        );
    }
}
