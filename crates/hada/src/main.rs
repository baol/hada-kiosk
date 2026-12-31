//! hada — native fullscreen Home Assistant dashboard (Linux desktop and kiosk).

#[cfg(feature = "screenshot")]
use hada::{app, headless};
use hada::{AppWindow, VERSION};

use anyhow::{bail, Context};
use clap::Parser;
#[cfg(feature = "screenshot")]
use hada_core::ha::HaEvent;
use hada_core::ha::{self, Auth, DashboardSource, HaConfig};
use hada_core::lovelace::LovelaceConfig;
use hada_core::model::Dashboard;
use hada_core::normalise;
use serde::Deserialize;
use slint::ComponentHandle;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "hada",
    version = VERSION,
    about = "Native fullscreen Home Assistant dashboard"
)]
struct Cli {
    /// Home Assistant URL (default http://localhost:8123). A dashboard URL such as
    /// http://host:8123/lovelace/kiosk also selects the dashboard and the view.
    #[arg(long, env = "HADA_URL")]
    url: Option<String>,
    /// Long-lived access token. Without a token the trusted-networks login flow is used.
    #[arg(long, env = "HADA_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Read the token from this file instead
    #[arg(long, env = "HADA_TOKEN_FILE")]
    token_file: Option<PathBuf>,
    /// Home Assistant user (name or id) to log in as with trusted networks, when several are allowed
    #[arg(long, env = "HADA_USER")]
    user: Option<String>,
    /// Language for state texts (default from LANG, e.g. `it`)
    #[arg(long, env = "HADA_LANG")]
    lang: Option<String>,
    /// Dashboard: a Lovelace url_path (e.g. `dashboard-kiosk`) or a local .yaml file
    #[arg(long, env = "HADA_DASHBOARD")]
    dashboard: Option<String>,
    /// View to open first (path, title or index)
    #[arg(long, env = "HADA_VIEW")]
    view: Option<String>,
    /// Fullscreen window (the linuxkms backend is always fullscreen)
    #[arg(long, env = "HADA_FULLSCREEN")]
    fullscreen: bool,
    /// UI scale factor (sets SLINT_SCALE_FACTOR)
    #[arg(long)]
    scale: Option<f32>,
    /// Config file (default: $XDG_CONFIG_HOME/hada/config.toml)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Render one frame to this PNG and exit (no display needed; requires the `screenshot` feature)
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Entity states for --screenshot: JSON in the `subscribe_entities` event format
    #[arg(long)]
    states: Option<PathBuf>,
    /// Icon resources for --screenshot (output of `frontend/get_icons`)
    #[arg(long)]
    icons: Option<PathBuf>,
    /// Calendar events for --screenshot: JSON `{ "calendar.x": [ {start, end, summary, location?} ] }`
    #[arg(long)]
    events: Option<PathBuf>,
    /// State translations for --screenshot (output of `frontend/get_translations`)
    #[arg(long)]
    translations: Option<PathBuf>,
    /// Weather forecasts for --screenshot: JSON `{ "weather.x": {"type": "daily", "forecast": [...]} }`
    #[arg(long)]
    forecast: Option<PathBuf>,
    /// Rendered templates for --screenshot: JSON `{ "<template as written>": "<result>" }`
    #[arg(long)]
    templates: Option<PathBuf>,
    /// History and statistics for --screenshot: JSON `{"history": <history/history_during_period
    /// result>, "statistics": [{"days": 7, "period": "hour", "result": <recorder/statistics_during_period result>}]}`
    #[arg(long)]
    history: Option<PathBuf>,
    /// Areas for --screenshot: JSON `{"areas": [...], "devices": [...], "entities": {...}}`
    /// (results of the area, device and entity registry list commands)
    #[arg(long)]
    areas: Option<PathBuf>,
    /// Entity registry entries for --screenshot: the result of
    /// `config/entity_registry/get_entries` (lights' favourite colours)
    #[arg(long)]
    entity_registry: Option<PathBuf>,
    /// Screenshot size, e.g. 1024x600
    #[arg(long, default_value = "1024x600")]
    size: String,
    /// --screenshot: album art for a media player, as `media_player.x=cover.png` (repeatable)
    #[arg(long, hide = true)]
    artwork: Vec<String>,
    /// --screenshot: show the option list of this select, as if it had been tapped;
    /// `climate.x:preset` (hvac, preset, fan, swing, swing_horizontal) `light.x:effect` or `media_player.x:source` (sound_mode) for a mode list
    #[arg(long, hide = true)]
    open_select: Option<String>,
    /// --screenshot: open the search of the first cover wall and type this text (may be empty)
    #[arg(long, hide = true)]
    wall_search: Option<String>,
    /// --screenshot: images standing in for cover-wall covers (each URL gets one of them)
    #[arg(long, hide = true)]
    covers: Option<PathBuf>,
    /// --screenshot: tap at `X,Y` (after scrolling), e.g. a button that asks for a confirmation
    #[arg(long, hide = true)]
    tap: Option<String>,
    /// --screenshot: scroll the view down by this many pixels
    #[arg(long, hide = true, default_value_t = 0.0)]
    scroll: f32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FileConfig {
    url: Option<String>,
    token: Option<String>,
    token_file: Option<PathBuf>,
    user: Option<String>,
    lang: Option<String>,
    dashboard: Option<String>,
    view: Option<String>,
    fullscreen: Option<bool>,
    scale: Option<f32>,
}

fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "hada").map(|d| d.config_dir().to_path_buf())
}

fn cache_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "hada").map(|d| d.cache_dir().to_path_buf())
}

fn load_file_config(path: Option<&Path>) -> anyhow::Result<FileConfig> {
    let path = match path {
        Some(p) => p.to_path_buf(),
        None => match config_dir() {
            Some(d) => d.join("config.toml"),
            None => return Ok(FileConfig::default()),
        },
    };
    if !path.exists() {
        return Ok(FileConfig::default());
    }
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn load_local_dashboard(path: &Path) -> anyhow::Result<Dashboard> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let cfg = LovelaceConfig::from_yaml_str(&text)
        .with_context(|| format!("parsing {}", path.display()))?;
    Ok(normalise::normalise(&cfg))
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        // A failed write (terminal closed) would be reported with eprintln!, which
        // panics when stderr itself fails, killing whichever thread logged.
        .log_internal_errors(false)
        .init();

    let cli = Cli::parse();
    tracing::info!("hada {VERSION}");
    let file = load_file_config(cli.config.as_deref())?;

    // The URL may be a full dashboard address: http://host:8123/<url_path>/<view>.
    let (url, url_dashboard, url_view) = ha::ws::split_dashboard_url(
        &cli.url
            .or(file.url)
            .unwrap_or_else(|| "http://localhost:8123".to_string()),
    );
    let language = hada_core::translations::normalise_language(
        &cli.lang
            .or(file.lang)
            .or_else(|| std::env::var("LC_ALL").ok().filter(|s| !s.is_empty()))
            .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|s| !s.is_empty()))
            .or_else(|| std::env::var("LANG").ok())
            .unwrap_or_default(),
    );
    let user = cli.user.or(file.user);
    let token = match (cli.token, cli.token_file.or(file.token_file), file.token) {
        (Some(t), _, _) => Some(t),
        (None, Some(p), _) => Some(
            std::fs::read_to_string(&p)
                .with_context(|| format!("reading token file {}", p.display()))?
                .trim()
                .to_string(),
        ),
        (None, None, t) => t,
    };
    let dashboard_arg = cli.dashboard.or(file.dashboard).or(url_dashboard);
    let view = cli.view.or(file.view).or(url_view);
    let fullscreen = cli.fullscreen || file.fullscreen.unwrap_or(false);
    if let Some(s) = cli.scale.or(file.scale) {
        // Safe: nothing else is running yet.
        std::env::set_var("SLINT_SCALE_FACTOR", s.to_string());
    }
    if fullscreen {
        std::env::set_var("SLINT_FULLSCREEN", "1");
    }

    // Local YAML file or remote url_path?
    let source = match &dashboard_arg {
        Some(d) if (d.ends_with(".yaml") || d.ends_with(".yml")) && Path::new(d).exists() => {
            tracing::info!("using local dashboard {d}");
            DashboardSource::Local(load_local_dashboard(Path::new(d))?)
        }
        Some(d) if d.ends_with(".yaml") || d.ends_with(".yml") => {
            bail!("dashboard file {d} not found")
        }
        Some(d) => DashboardSource::Remote {
            url_path: Some(d.clone()),
        },
        None => DashboardSource::Remote { url_path: None },
    };

    if let Some(out) = cli.screenshot {
        let fixtures = Fixtures {
            states: cli.states.as_deref(),
            icons: cli.icons.as_deref(),
            events: cli.events.as_deref(),
            translations: cli.translations.as_deref(),
            forecast: cli.forecast.as_deref(),
            templates: cli.templates.as_deref(),
            history: cli.history.as_deref(),
            areas: cli.areas.as_deref(),
            entity_registry: cli.entity_registry.as_deref(),
            artwork: &cli.artwork,
            open_select: cli.open_select.as_deref(),
            wall_search: cli.wall_search.as_deref(),
            covers: cli.covers.as_deref(),
            scroll: cli.scroll,
            tap: cli.tap.as_deref(),
        };
        return screenshot(out, &cli.size, source, fixtures, view, &language);
    }

    let auth = match token {
        Some(t) => Auth::Token(t),
        None => {
            tracing::info!("no token given: using the trusted_networks login flow at {url}");
            Auth::TrustedNetwork { user }
        }
    };

    let ui = AppWindow::new()?;
    let cache = cache_dir();
    let cfg = HaConfig {
        base_url: url,
        auth,
        auth_store: cache.as_ref().map(|d| d.join("auth.json")),
        language,
        source,
        cached: None,
        dashboard_cache: None,
    };
    let session = hada::start_session(&ui, cfg, view, cache)?;
    hada::app::refresh_on_status_tap(&ui);
    ui.run()?;
    session.stop();
    Ok(())
}

/// Files standing in for Home Assistant in --screenshot mode.
#[cfg_attr(not(feature = "screenshot"), allow(dead_code))]
struct Fixtures<'a> {
    states: Option<&'a Path>,
    icons: Option<&'a Path>,
    events: Option<&'a Path>,
    translations: Option<&'a Path>,
    forecast: Option<&'a Path>,
    templates: Option<&'a Path>,
    history: Option<&'a Path>,
    areas: Option<&'a Path>,
    entity_registry: Option<&'a Path>,
    artwork: &'a [String],
    open_select: Option<&'a str>,
    wall_search: Option<&'a str>,
    covers: Option<&'a Path>,
    scroll: f32,
    tap: Option<&'a str>,
}

#[cfg(feature = "screenshot")]
fn screenshot(
    out: PathBuf,
    size: &str,
    source: DashboardSource,
    fixtures: Fixtures<'_>,
    view: Option<String>,
    language: &str,
) -> anyhow::Result<()> {
    let Fixtures {
        states,
        icons,
        events,
        translations,
        forecast,
        templates,
        history,
        areas,
        entity_registry,
        artwork,
        open_select,
        wall_search,
        covers,
        scroll,
        tap,
    } = fixtures;
    let (w, h) = size
        .split_once('x')
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
        .context("--size must look like 1024x600")?;
    let DashboardSource::Local(dashboard) = source else {
        bail!("--screenshot needs a local --dashboard file");
    };
    headless::install(w, h).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let ui = AppWindow::new()?;
    let app = app::App::install(&ui, None, view, None, language, None);
    {
        let mut a = app.borrow_mut();
        if let Some(p) = translations {
            let text = std::fs::read_to_string(p)?;
            a.translations = Some(hada_core::translations::Translations::from_json_str(&text)?);
        }
        if let Some(p) = icons {
            let text = std::fs::read_to_string(p)?;
            a.icons
                .set_resources(hada_core::icons::IconResources::from_json_str(&text)?);
        }
        // Same order as a live session: dashboard, areas, then the state snapshot
        // arrives as an event and must reach every row through the update path.
        a.set_dashboard(dashboard);
        a.handle(HaEvent::Connected {
            ha_version: "fixture".into(),
        });
        if let Some(p) = areas {
            let text = std::fs::read_to_string(p)?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            a.handle(HaEvent::Areas(hada_core::area::resolve(
                &v["areas"],
                &v["devices"],
                &v["entities"],
            )));
        }
        if let Some(p) = entity_registry {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p)?)?;
            a.handle(HaEvent::EntityOptions(
                hada_core::favorites::from_registry_entries(&v),
            ));
        }
        if let Some(p) = states {
            let text = std::fs::read_to_string(p)?;
            let ev: hada_core::state::EntitiesEvent = serde_json::from_str(&text)?;
            a.handle(HaEvent::Entities(ev));
        }
        if let Some(p) = events {
            let text = std::fs::read_to_string(p)?;
            let all: std::collections::HashMap<String, Vec<hada_core::ha::ws::CalendarEvent>> =
                serde_json::from_str(&text)?;
            for (entity_id, events) in all {
                a.handle(HaEvent::Calendar { entity_id, events });
            }
        }
        for spec in artwork {
            let (entity, path) = spec
                .split_once('=')
                .context("--artwork must look like media_player.x=cover.png")?;
            let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
            let art = hada_core::artwork::decode(&bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
            a.set_artwork(&entity.into(), &art);
        }
        if let Some(p) = forecast {
            let text = std::fs::read_to_string(p)?;
            let all: std::collections::HashMap<String, serde_json::Value> =
                serde_json::from_str(&text)?;
            for (entity_id, v) in all {
                let forecast_type = v["type"]
                    .as_str()
                    .and_then(hada_core::weather::ForecastType::parse)
                    .context("forecast fixture: \"type\" must be daily, hourly or twice_daily")?;
                let items = hada_core::weather::parse_forecast(&v["forecast"]);
                // For the cards that name this type, and those that name none.
                for wanted in [None, Some(forecast_type)] {
                    a.handle(HaEvent::Forecast {
                        entity_id: entity_id.clone(),
                        wanted,
                        forecast_type,
                        items: items.clone(),
                    });
                }
            }
        }
        if let Some(p) = templates {
            let text = std::fs::read_to_string(p)?;
            let all: std::collections::HashMap<String, String> = serde_json::from_str(&text)
                .context("templates fixture: an object of template → result")?;
            for template in a.templates_shown() {
                if let Some(result) = all.get(&template.template) {
                    a.handle(HaEvent::Template {
                        template,
                        result: Ok(result.clone()),
                    });
                }
            }
        }
        if let Some(p) = history {
            let text = std::fs::read_to_string(p)?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            a.handle(HaEvent::History {
                series: hada_core::history::parse_history(&v["history"]),
            });
            for s in v["statistics"].as_array().into_iter().flatten() {
                a.handle(HaEvent::Statistics {
                    days: s["days"].as_u64().unwrap_or(30) as u32,
                    period: s["period"].as_str().unwrap_or("day").to_string(),
                    series: hada_core::history::parse_statistics(&s["result"]),
                });
            }
        }
        // Map cards: download their tiles here, as there is no network thread.
        let requests = std::mem::take(&mut a.map_queue);
        if !requests.is_empty() {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let cache =
                directories::ProjectDirs::from("", "", "hada").map(|d| d.cache_dir().join("tiles"));
            for cmd in requests {
                if let hada_core::ha::HaCommand::FetchMap {
                    key, view, style, ..
                } = cmd
                {
                    let image = rt
                        .block_on(hada_core::map::render(&view, style, cache.as_deref()))
                        .map_err(|e| tracing::warn!("map {key}: {e}"))
                        .ok();
                    a.handle(HaEvent::Map { key, view, image });
                }
            }
        }
    }
    if let Some(spec) = open_select {
        use hada_core::model::ModeList;
        let (id, list) = match spec.split_once(':') {
            None => (spec, ModeList::Select),
            Some((id, l)) => (
                id,
                match l {
                    "hvac" => ModeList::Hvac,
                    "preset" => ModeList::Preset,
                    "fan" => ModeList::Fan,
                    "swing" => ModeList::Swing,
                    "swing_horizontal" => ModeList::SwingHorizontal,
                    "effect" => ModeList::Effect,
                    "fan_preset" => ModeList::FanPreset,
                    "fan_direction" => ModeList::FanDirection,
                    "source" => ModeList::Source,
                    "sound_mode" => ModeList::SoundMode,
                    other => bail!("--open-select: unknown mode list {other}"),
                },
            ),
        };
        app.borrow_mut().open_select(id, list);
    }
    if let Some(text) = wall_search {
        app.borrow_mut().search_first_wall(text)?;
    }
    // Cover walls ask for the covers on screen once drawn: answer from --covers.
    // Drawn once at the top and once scrolled, as a scroll on the device would.
    headless::prerender(w, h)?;
    if scroll != 0.0 {
        hada::app::scroll_to(&ui, -scroll);
        headless::prerender(w, h)?;
    }
    if let Some(at) = tap {
        let (x, y) = at
            .split_once(',')
            .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
            .context("--tap must look like 500,300")?;
        headless::tap(ui.window(), x, y);
    }
    let queue = std::mem::take(&mut app.borrow_mut().cover_queue);
    if let Some(dir) = covers {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "png" || x == "jpg"))
            .collect();
        files.sort();
        tracing::info!(
            "serving {} cover requests from {} files",
            queue.len(),
            files.len()
        );
        if !files.is_empty() {
            for url in queue {
                // FNV-1a: the same URL always gets the same picture.
                let hash = url.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
                });
                let bytes = std::fs::read(&files[(hash % files.len() as u64) as usize])?;
                let art = hada_core::artwork::decode_sized(&bytes, hada_core::wall::THUMB_SIDE)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                app.borrow_mut().set_cover(url, Some(art));
            }
        }
    }
    ui.set_status_text("Demo".into());
    headless::render_png(w, h, &out)?;
    tracing::info!("wrote {}", out.display());
    Ok(())
}

#[cfg(not(feature = "screenshot"))]
fn screenshot(
    _: PathBuf,
    _: &str,
    _: DashboardSource,
    _: Fixtures<'_>,
    _: Option<String>,
    _: &str,
) -> anyhow::Result<()> {
    bail!("this binary was built without the `screenshot` feature")
}
