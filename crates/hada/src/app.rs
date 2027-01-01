//! UI-thread application state: owns the Slint models, applies Home Assistant
//! events to them and turns UI actions into service calls.

use crate::build_ui::{self, Built, CardSlot, Ctx, RowRef, TapAction};
use crate::{ActionKind, Actions, AppWindow, LastTap, Picker, Question, WallSearchAction, Words};
use hada_core::actions::{header_toggle, Action, EntityAction, ServiceCall};
use hada_core::ha::{HaCommand, HaEvent};
use hada_core::icons::{IconResolver, IconResources};
use hada_core::model::{ActionSpec, Dashboard, EntityRef, Feature, ModeList};
use hada_core::state::StateStore;
use hada_core::timefmt::Locale;
use hada_core::translations::Translations;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

/// Run `f` with the application state (UI thread only).
pub fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            f(&mut app.borrow_mut());
        }
    });
}

/// Where the status chip opens no settings, a tap on it while connected checks the
/// dashboard for changes.
pub fn refresh_on_status_tap(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_status_clicked(move || {
        if weak.upgrade().is_some_and(|ui| ui.get_connected()) {
            with_app(|app| app.refresh_dashboard());
        }
    });
}

/// Scroll the view on screen to `y` (negative downwards).
pub fn scroll_to(ui: &AppWindow, y: f32) {
    ui.set_scroll_to(y);
    ui.set_scroll_requests(ui.get_scroll_requests().wrapping_add(1));
}

/// What a question is about.
enum Asked {
    Call(Option<Arc<str>>, ServiceCall),
    Navigate(String),
}

pub struct App {
    /// Waiting for a yes.
    asked: Option<Asked>,
    /// The dashboard's path in Home Assistant; `None` = the default one.
    pub url_path: Option<String>,
    /// Paths of the views left for the subview on screen, oldest first.
    came_from: Vec<String>,
    ui: slint::Weak<AppWindow>,
    cmd_tx: Option<UnboundedSender<HaCommand>>,
    pub store: StateStore,
    pub icons: IconResolver,
    dashboard: Option<Dashboard>,
    built: Option<Built>,
    views_model: Rc<VecModel<crate::ViewData>>,
    content_width: f32,
    /// Window width (logical px), for `screen` visibility conditions.
    screen_width: f32,
    /// Which conditional cards and sections the current UI shows; a rebuild
    /// follows when a state or the width changes it.
    visibility: Vec<bool>,
    visibility_entities: std::collections::BTreeSet<Arc<str>>,
    visibility_screen: bool,
    initial_view: Option<String>,
    icon_cache_path: Option<std::path::PathBuf>,
    pub translations: Option<Translations>,
    translations_cache_path: Option<std::path::PathBuf>,
    locale: &'static Locale,
    calendar_events: std::collections::HashMap<String, Vec<hada_core::ha::ws::CalendarEvent>>,
    /// Last result of each template, for markdown cards rebuilt later.
    templates: hada_core::visibility::Rendered,
    forecasts: crate::graph::Forecasts,
    /// Home Assistant address, for relative artwork URLs.
    base_url: Option<String>,
    /// Decoded album art per media player, and the URL it was asked for.
    artworks: std::collections::HashMap<Arc<str>, slint::Image>,
    artwork_urls: std::collections::HashMap<Arc<str>, String>,
    /// Moves the media progress bars on while something plays.
    media_timer: slint::Timer,
    /// History of the history graphs' entities (fetched, then live states).
    history: std::collections::HashMap<Arc<str>, hada_core::history::StateHistory>,
    statistics: crate::graph::StatisticsStore,
    /// Areas of the area cards (from the registries).
    areas: std::collections::HashMap<String, hada_core::area::Area>,
    /// Lights' favourite colours, from their registry entries.
    favorites: hada_core::favorites::EntityOptions,
    /// Moves the graphs' time axes on.
    graph_timer: slint::Timer,
    /// To the next moment a clock card reads differently.
    clock_timer: slint::Timer,
    /// Entities whose graphs are to be redrawn, and the timer that does it: runs
    /// for `GRAPH_REDRAW` after each redraw.
    graphs_due: std::collections::HashSet<Arc<str>>,
    graph_redraw: slint::Timer,
    /// Fetches new frames for cameras in picture cards.
    camera_timer: slint::Timer,
    /// Map cards by key: the view last asked for, and the image last received.
    map_requested: std::collections::HashMap<String, hada_core::map::MapView>,
    map_images: std::collections::HashMap<String, (hada_core::map::MapView, slint::Image)>,
    /// Where map tiles are kept between runs.
    tile_cache: Option<std::path::PathBuf>,
    /// Downloaded cover-wall images.
    cover_cache: Option<std::path::PathBuf>,
    /// Map requests made without a network thread (served by the screenshot mode).
    pub map_queue: Vec<HaCommand>,
    /// Decoded cover-wall thumbnails by URL, bounded so long walls fit old tablets.
    covers: hada_core::wall::Lru<String, slint::Image>,
    /// Cover URLs asked for and not answered yet.
    covers_requested: std::collections::HashSet<String>,
    /// Cover requests made without a network thread (served by the screenshot mode).
    pub cover_queue: Vec<String>,
    /// Resets the cover walls' searches when nobody uses them any more.
    wall_timer: slint::Timer,
}

/// How often a picture card showing a camera fetches a new frame.
const CAMERA_REFRESH: Duration = Duration::from_secs(10);
/// How often graphs are redrawn so their time axis follows the clock.
const GRAPH_TICK: Duration = Duration::from_secs(60);
/// New states redraw the graphs at most this often: a redraw goes through a
/// day or more of history, and some sensors report every second.
const GRAPH_REDRAW: Duration = Duration::from_secs(1);
/// Covers kept decoded: 240 × 160² × 4 bytes ≈ 25 MB at most, several screens' worth.
const COVER_CACHE: usize = 240;
/// Tiles before and after the visible ones whose covers are fetched too.
const COVER_MARGIN: usize = 12;
/// Cover images kept on disk (a few tens of KB each).
const COVER_CACHE_FILES: usize = 5000;
/// A cover wall's search is cleared this long after the last tap or scroll.
const WALL_SEARCH_RESET: Duration = Duration::from_secs(60);

impl App {
    /// Create the state, install it in the thread-local and wire the UI callbacks.
    pub fn install(
        ui: &AppWindow,
        cmd_tx: Option<UnboundedSender<HaCommand>>,
        initial_view: Option<String>,
        cache_dir: Option<std::path::PathBuf>,
        language: &str,
        base_url: Option<String>,
    ) -> Rc<RefCell<App>> {
        let icon_cache_path = cache_dir.as_ref().map(|d| d.join("icons.json"));
        let tile_cache = cache_dir.as_ref().map(|d| d.join("tiles"));
        let cover_cache = cache_dir.as_ref().map(|d| d.join("covers"));
        if let Some(dir) = cover_cache.clone() {
            std::thread::spawn(move || {
                let n = hada_core::artwork::prune_cache(&dir, COVER_CACHE_FILES);
                if n > 0 {
                    tracing::info!("pruned {n} cached covers");
                }
            });
        }
        let translations_cache_path = cache_dir
            .as_ref()
            .map(|d| d.join(format!("translations-{language}.json")));
        let translations = translations_cache_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| Translations::from_json_str(&s).ok())
            .filter(|t| !t.is_empty());
        let views_model = Rc::new(VecModel::from(Vec::<crate::ViewData>::new()));
        ui.set_views(ModelRc::from(views_model.clone()));
        let mut icons = IconResolver::default();
        if let Some(p) = &icon_cache_path {
            if let Ok(s) = std::fs::read_to_string(p) {
                if let Ok(r) = IconResources::from_json_str(&s) {
                    tracing::info!("loaded cached icon resources from {}", p.display());
                    icons.set_resources(r);
                }
            }
        }
        let app = Rc::new(RefCell::new(App {
            ui: ui.as_weak(),
            cmd_tx,
            asked: None,
            url_path: None,
            came_from: Vec::new(),
            store: StateStore::new(),
            icons,
            dashboard: None,
            built: None,
            views_model,
            content_width: 900.0,
            screen_width: 900.0,
            visibility: Vec::new(),
            visibility_entities: std::collections::BTreeSet::new(),
            visibility_screen: false,
            initial_view,
            icon_cache_path,
            translations,
            translations_cache_path,
            locale: Locale::for_language(language),
            calendar_events: std::collections::HashMap::new(),
            templates: std::collections::HashMap::new(),
            forecasts: std::collections::HashMap::new(),
            base_url,
            artworks: std::collections::HashMap::new(),
            artwork_urls: std::collections::HashMap::new(),
            media_timer: slint::Timer::default(),
            history: std::collections::HashMap::new(),
            statistics: std::collections::HashMap::new(),
            areas: std::collections::HashMap::new(),
            favorites: Default::default(),
            graph_timer: slint::Timer::default(),
            clock_timer: slint::Timer::default(),
            graphs_due: std::collections::HashSet::new(),
            graph_redraw: slint::Timer::default(),
            camera_timer: slint::Timer::default(),
            map_requested: std::collections::HashMap::new(),
            map_images: std::collections::HashMap::new(),
            tile_cache,
            cover_cache,
            map_queue: Vec::new(),
            covers: hada_core::wall::Lru::new(COVER_CACHE),
            covers_requested: std::collections::HashSet::new(),
            cover_queue: Vec::new(),
            wall_timer: slint::Timer::default(),
        }));
        APP.with(|a| *a.borrow_mut() = Some(app.clone()));

        let words = ui.global::<Words>();
        words.set_open_door(Locale::for_language(language).open_door.into());
        ui.global::<Actions>()
            .on_action(|entity_id, kind, value, card_id| {
                with_app(|app| app.on_action(entity_id.as_str(), kind, value, card_id));
            });
        ui.global::<Actions>()
            .on_answer(|yes| with_app(|app| app.answer(yes)));
        ui.global::<Actions>().on_open_select(|entity_id, list| {
            with_app(|app| app.open_select(entity_id.as_str(), ModeList::from_index(list)));
        });
        ui.global::<Actions>().on_media_button(|entity_id, index| {
            with_app(|app| app.media_button(entity_id.as_str(), index));
        });
        ui.global::<Actions>().on_set_favorite(|entity_id, index| {
            with_app(|app| app.set_favorite(entity_id.as_str(), index));
        });
        ui.global::<Actions>()
            .on_set_mode(|entity_id, list, value| {
                with_app(|app| {
                    app.set_mode(
                        entity_id.as_str(),
                        ModeList::from_index(list),
                        value.as_str(),
                    )
                });
            });
        ui.global::<Actions>().on_wall_play(|card_id, index| {
            with_app(|app| app.wall_play(card_id, index));
        });
        ui.global::<Actions>()
            .on_wall_visible(|card_id, first, last| {
                with_app(|app| app.wall_visible(card_id, first, last));
            });
        ui.global::<Actions>().on_wall_search(|card_id, what, key| {
            with_app(|app| app.wall_search(card_id, what, key.as_str()));
        });
        ui.global::<Actions>().on_graph_width(|card_id, width| {
            with_app(|app| app.graph_width(card_id, width));
        });
        ui.on_view_changed(|| with_app(|app| app.view_changed()));
        ui.on_back(|| with_app(|app| app.go_back()));
        ui.on_relayout(|width| {
            with_app(|app| app.on_relayout(width));
        });
        // The kiosk window never resizes, so `changed avail` never fires there:
        // take the initial width now, and once more when the event loop runs.
        let initial = ui.get_avail();
        tracing::info!("initial content width {initial} px");
        with_app(|app| app.on_relayout(initial));
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                let w = ui.get_avail();
                with_app(|app| app.on_relayout(w));
            }
        });
        app
    }

    pub fn ui(&self) -> Option<AppWindow> {
        self.ui.upgrade()
    }

    fn refresh_dashboard(&self) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(HaCommand::RefreshDashboard);
        }
    }

    fn set_status(&self, text: &str, connected: bool) {
        if let Some(ui) = self.ui() {
            ui.set_status_text(text.into());
            ui.set_connected(connected);
        }
    }

    /// The templates of the markdown cards shown now.
    pub fn templates_shown(&self) -> Vec<hada_core::model::Template> {
        self.built
            .as_ref()
            .map(|b| b.templates.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn handle(&mut self, ev: HaEvent) {
        match ev {
            HaEvent::Connecting { attempt } => {
                if attempt > 1 {
                    self.set_status(&format!("Reconnecting ({attempt})…"), false);
                } else {
                    self.set_status("Connecting…", false);
                }
            }
            HaEvent::Connected { ha_version } => self.set_status(&format!("HA {ha_version}"), true),
            HaEvent::Dashboard(d) => self.set_dashboard(d),
            // Sent on every connection, mostly the same as in the cache.
            HaEvent::Icons(r) if r == *self.icons.resources() => {}
            HaEvent::Translations(t) if self.translations.as_ref() == Some(&t) => {}
            HaEvent::Icons(r) => {
                if let Some(p) = &self.icon_cache_path {
                    save_json(p, &r);
                }
                self.icons.set_resources(r);
                self.refresh_all();
            }
            HaEvent::Translations(t) => {
                if let Some(p) = &self.translations_cache_path {
                    save_json(p, &t);
                }
                self.translations = Some(t);
                self.refresh_all();
            }
            HaEvent::Calendar { entity_id, events } => {
                self.calendar_events
                    .insert(entity_id.clone(), events.clone());
                let now = hada_core::timefmt::now_unix();
                if let Some(refs) = self
                    .built
                    .as_ref()
                    .and_then(|b| b.calendars.get(entity_id.as_str()))
                {
                    for r in refs {
                        let (rows, subtitle) =
                            build_ui::calendar_rows(&events, now, r.days, self.locale);
                        r.rows.set_vec(rows);
                        let title = r
                            .title_from
                            .as_ref()
                            .map(|e| build_ui::display_name(e, self.store.get(&e.entity_id)));
                        if let Some(slot) = &r.slot {
                            slot.update(|leaf| {
                                leaf.subtitle = subtitle.as_str().into();
                                if let Some(t) = &title {
                                    leaf.title = t.as_str().into();
                                }
                            });
                        }
                    }
                }
            }
            HaEvent::EntityOptions(f) => {
                if f != self.favorites {
                    self.favorites = f;
                    self.rebuild();
                }
            }
            HaEvent::Areas(list) => {
                let areas: std::collections::HashMap<String, hada_core::area::Area> =
                    list.into_iter().map(|a| (a.id.clone(), a)).collect();
                if areas != self.areas {
                    self.areas = areas;
                    self.rebuild();
                }
            }
            HaEvent::History { series } => {
                self.history = series
                    .into_iter()
                    .map(|(k, v)| (Arc::<str>::from(k), v))
                    .collect();
                self.refresh_graphs(None);
            }
            HaEvent::Statistics {
                days,
                period,
                series,
            } => {
                self.statistics.insert((days, period), series);
                self.refresh_graphs(None);
            }
            HaEvent::Artwork {
                entity_id,
                url,
                image,
            } => {
                let id: Arc<str> = entity_id.as_str().into();
                if self.artwork_urls.get(&id) == Some(&url) {
                    if let Some(a) = image {
                        self.set_artwork(&id, &a);
                    }
                }
            }
            HaEvent::Cover { url, image } => self.set_cover(url, image),
            HaEvent::Map { key, view, image } => {
                if self.map_requested.get(&key) == Some(&view) {
                    match image {
                        Some(a) => {
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &a.rgba, a.width, a.height,
                                );
                            self.map_images
                                .insert(key.clone(), (view, slint::Image::from_rgba8(buf)));
                            self.update_map(&key);
                        }
                        // Ask again on the next position update.
                        None => {
                            self.map_requested.remove(&key);
                        }
                    }
                }
            }
            HaEvent::Forecast {
                entity_id,
                wanted,
                forecast_type,
                items,
            } => {
                let hourly = forecast_type == hada_core::weather::ForecastType::Hourly;
                if let Some(refs) = self
                    .built
                    .as_ref()
                    .and_then(|b| b.weather.get(entity_id.as_str()))
                {
                    for r in refs.iter().filter(|r| r.wanted == wanted) {
                        r.rows.set_vec(build_ui::forecast_rows(
                            &items,
                            hourly,
                            r.max_items,
                            &self.icons,
                            self.locale,
                        ));
                    }
                }
                let entity_id: Arc<str> = entity_id.into();
                self.forecasts
                    .insert((entity_id.clone(), wanted), (forecast_type, items));
                self.refresh_graphs(Some(&[entity_id].into()));
            }
            HaEvent::Template { template, result } => {
                if let Some(rows) = self.built.as_ref().and_then(|b| b.templates.get(&template)) {
                    let new = build_ui::template_rows(&result);
                    for r in rows {
                        r.set_vec(new.clone());
                    }
                }
                self.templates.insert(template, result);
                self.check_visibility();
            }
            HaEvent::Entities(ev) => {
                let changed = self.store.apply(ev);
                let area_sensor = self
                    .built
                    .as_ref()
                    .is_some_and(|b| changed.iter().any(|id| b.area_pending.contains(id)));
                if area_sensor {
                    // An area card can now tell its temperature sensor from the rest.
                    self.rebuild();
                }
                let mut visibility = false;
                for id in changed {
                    visibility |= self.visibility_entities.contains(&id);
                    self.refresh_entity(&id);
                    self.append_history(&id);
                }
                if !self.graph_redraw.running() {
                    self.redraw_due_graphs();
                }
                if visibility {
                    self.check_visibility();
                }
            }
            HaEvent::CallFailed { call, error } => {
                self.set_status(
                    &format!("{}.{} failed: {error}", call.domain, call.service),
                    true,
                );
                self.refresh_all();
            }
            HaEvent::Disconnected { reason, retry_in } => {
                self.set_status(
                    &format!("Offline: {reason} (retry {}s)", retry_in.as_secs()),
                    false,
                );
            }
            HaEvent::AuthFailed(msg) => self.set_status(&format!("Auth failed: {msg}"), false),
        }
    }

    pub fn set_dashboard(&mut self, d: Dashboard) {
        if self.dashboard.as_ref() == Some(&d) {
            return;
        }
        tracing::info!("building UI for {} views", d.views.len());
        self.store.keep_attributes(d.extra_attributes());
        if let (None, Some(ui)) = (&self.dashboard, self.ui()) {
            ui.set_current_view(d.first_view() as i32);
        }
        self.dashboard = Some(d);
        self.rebuild();
    }

    /// The window's width in logical px (what a browser's media queries see).
    fn window_width(&self) -> Option<f32> {
        let ui = self.ui()?;
        let w = ui.window().size().width as f32 / ui.window().scale_factor().max(0.1);
        (w > 0.0).then_some(w)
    }

    fn visibility_context(&self) -> hada_core::visibility::Context<'_> {
        hada_core::visibility::Context {
            store: &self.store,
            screen_width: self.screen_width,
            templates: &self.templates,
        }
    }

    /// Rebuild when a conditional card or section should appear or disappear.
    fn check_visibility(&mut self) {
        let Some(d) = &self.dashboard else { return };
        if d.visibility_signature(&self.visibility_context()) != self.visibility {
            tracing::info!("visibility changed: rebuilding the dashboard");
            self.rebuild();
        }
    }

    /// The view on screen.
    fn current_view(&self) -> usize {
        let i = self.ui().map_or(0, |ui| ui.get_current_view());
        usize::try_from(i).unwrap_or(0)
    }

    /// Show the view a `navigation_path` names.
    fn navigate(&mut self, path: &str) {
        let (Some(ui), Some(d)) = (self.ui(), &self.dashboard) else {
            return;
        };
        let Some(to) = d.view_at(path, self.url_path.as_deref()) else {
            tracing::warn!("{path:?} is no view of this dashboard");
            return;
        };
        let from = self.current_view();
        if to == from {
            return;
        }
        if !d.views[to].subview {
            self.came_from.clear();
        } else if let Some(v) = d.views.get(from) {
            self.came_from.push(v.path.clone());
        }
        ui.set_current_view(to as i32);
    }

    /// Leave a subview: to its `back_path`, or else to the view before it.
    fn go_back(&mut self) {
        let (Some(ui), Some(d)) = (self.ui(), &self.dashboard) else {
            return;
        };
        let from = self.current_view();
        let own = self.url_path.as_deref();
        let set = d.views.get(from).and_then(|v| v.back_path.as_deref());
        let mut to = set.and_then(|p| d.view_at(p, own));
        // An edit can have removed a view on the way.
        while let (None, Some(path)) = (to, self.came_from.pop()) {
            to = d.views.iter().position(|v| v.path == path);
        }
        let to = to.unwrap_or_else(|| d.first_view());
        if !d.views.get(to).is_some_and(|v| v.subview) {
            self.came_from.clear();
        }
        ui.set_current_view(to as i32);
    }

    /// Bring the graphs and cameras of the view shown now up to date: they are
    /// left alone while nobody sees them.
    fn view_changed(&mut self) {
        self.refresh_graphs(None);
        self.refresh_cameras();
    }

    /// Width available to the content, read from the window itself (logical px).
    /// Mirrors `avail` in app.slint: full width in portrait, minus the side rail otherwise.
    fn window_avail(&self) -> Option<f32> {
        let ui = self.ui()?;
        let size = ui.window().size();
        let scale = ui.window().scale_factor().max(0.1);
        let (w, h) = (size.width as f32 / scale, size.height as f32 / scale);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some(if w < h { w } else { w - 104.0 })
    }

    fn rebuild(&mut self) {
        let Some(d) = self.dashboard.clone() else {
            return;
        };
        let d = &d;
        if let Some(w) = self.window_avail() {
            self.content_width = w;
        }
        if let Some(w) = self.window_width() {
            self.screen_width = w;
        }
        self.visibility = d.visibility_signature(&self.visibility_context());
        self.visibility_entities = d.visibility_entities();
        self.visibility_screen = d.visibility_uses_screen();
        tracing::info!("layout for content width {} px", self.content_width);
        let searches: std::collections::HashMap<_, _> = self
            .built
            .iter()
            .flat_map(|b| (0..b.walls.len()).map(|i| (wall_key(&b.walls, i), &b.walls[i].search)))
            .map(|(key, s)| (key, (s.text().to_string(), s.is_open())))
            .collect();
        let mut built = build_ui::build(
            d,
            Ctx {
                store: &self.store,
                icons: &self.icons,
                translations: self.translations.as_ref(),
                locale: self.locale,
                artworks: &self.artworks,
                screen_width: self.screen_width,
                history: &self.history,
                statistics: &self.statistics,
                templates: &self.templates,
                forecasts: &self.forecasts,
                areas: &self.areas,
                favorites: &self.favorites,
            },
            self.content_width,
        );
        for i in 0..built.walls.len() {
            let search = searches.get(&wall_key(&built.walls, i));
            let w = &mut built.walls[i];
            if let Some((text, open)) = search.filter(|_| w.filter) {
                w.search.resume(text, *open);
            }
        }
        let views: Vec<crate::ViewData> = built.views.iter().map(|v| v.data.clone()).collect();
        // Rows replaced in place keep each view's scroll area, and so its position.
        if views.len() == self.views_model.row_count() {
            for (i, view) in views.into_iter().enumerate() {
                self.views_model.set_row_data(i, view);
            }
        } else {
            self.views_model.set_vec(views);
        }
        self.built = Some(built);
        let keys: Vec<String> = self
            .built
            .as_ref()
            .map(|b| b.maps.iter().map(|m| m.key.clone()).collect())
            .unwrap_or_default();
        for key in keys {
            self.update_map(&key);
        }
        let walls = self.built.as_ref().map_or(0, |b| b.walls.len());
        for i in 0..walls {
            self.update_wall(i);
        }
        let pictures = self
            .built
            .as_ref()
            .map(|b| b.pictures.clone())
            .unwrap_or_default();
        let base = self.base_url.clone().unwrap_or_default();
        for (key, url) in pictures {
            match url {
                Some(url) => {
                    if let Some(url) = hada_core::media::absolute_url(&base, &url) {
                        self.request_image(&key, url, hada_core::artwork::PICTURE_SIDE);
                    }
                }
                None => self.update_artwork(&key),
            }
        }
        // A rebuilt calendar card starts empty; refill it from the last fetch.
        for (entity_id, events) in self.calendar_events.clone() {
            self.handle(HaEvent::Calendar { entity_id, events });
        }
        for (template, result) in self.templates.clone() {
            self.handle(HaEvent::Template { template, result });
        }
        for ((entity_id, wanted), (forecast_type, items)) in self.forecasts.clone() {
            self.handle(HaEvent::Forecast {
                entity_id: entity_id.to_string(),
                wanted,
                forecast_type,
                items,
            });
        }
        let has_camera = self.built.as_ref().is_some_and(|b| {
            b.pictures
                .iter()
                .any(|(k, u)| u.is_none() && k.starts_with("camera."))
        });
        if has_camera && !self.camera_timer.running() {
            self.camera_timer
                .start(slint::TimerMode::Repeated, CAMERA_REFRESH, || {
                    with_app(|app| app.refresh_cameras())
                });
        } else if !has_camera {
            self.camera_timer.stop();
        }
        let has_graphs = self.built.as_ref().is_some_and(|b| !b.graphs.is_empty());
        if has_graphs && !self.graph_timer.running() {
            self.graph_timer
                .start(slint::TimerMode::Repeated, GRAPH_TICK, || {
                    with_app(|app| app.refresh_graphs(None))
                });
        } else if !has_graphs {
            self.graph_timer.stop();
        }
        self.tick_clocks();
        let has_media = self.built.as_ref().is_some_and(|b| !b.media.is_empty());
        if has_media && !self.media_timer.running() {
            self.media_timer
                .start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
                    with_app(|app| app.tick_media())
                });
        } else if !has_media {
            self.media_timer.stop();
        }
        if let Some(ui) = self.ui() {
            if let Some(key) = self.initial_view.take() {
                if let Some(i) = d.view_index(&key) {
                    ui.set_current_view(i as i32);
                } else {
                    tracing::warn!("view {key:?} not found; showing the first view");
                }
            }
            let tabs = (0..).zip(&d.views).filter(|(_, v)| !v.subview);
            let tabs: Vec<i32> = tabs.map(|(i, _)| i).collect();
            ui.set_tabs(ModelRc::from(Rc::new(VecModel::from(tabs))));
            let cur = ui.get_current_view();
            if cur < 0 || cur as usize >= d.views.len() {
                ui.set_current_view(d.first_view() as i32);
            }
        }
    }

    fn on_relayout(&mut self, width: f32) {
        if width <= 0.0 || (width - self.content_width).abs() < 1.0 {
            return;
        }
        tracing::info!("content width {width} px");
        self.content_width = width;
        let Some(built) = &mut self.built else { return };
        let mut rebuild = false;
        for (i, v) in built.views.iter_mut().enumerate() {
            if let Some(cards) = &v.masonry {
                let n = build_ui::view_columns(v.panel, width);
                if v.columns != n {
                    v.columns = n;
                    v.rows_model.set_vec(build_ui::masonry_rows(cards, n));
                    if let Some(mut data) = self.views_model.row_data(i) {
                        data.max_columns = n as i32;
                        self.views_model.set_row_data(i, data);
                    }
                }
            } else if let (Some(sections), Some(key)) = (&v.sections, &v.sections_key) {
                let spans: Vec<u32> = sections.iter().map(|(_, span)| *span).collect();
                if build_ui::sections_key(&spans, v.max_columns, width) != *key {
                    rebuild = true; // card density changes: regroup the cards
                }
            }
        }
        if let Some(w) = self.window_width() {
            self.screen_width = w;
        }
        if rebuild {
            self.rebuild();
        } else if self.visibility_screen {
            self.check_visibility();
        }
    }

    fn refresh_all(&mut self) {
        let ids: Vec<Arc<str>> = self
            .built
            .as_ref()
            .map(|b| b.index.keys().cloned().collect())
            .unwrap_or_default();
        for id in ids {
            self.refresh_entity(&id);
        }
    }

    /// Show this artwork for a player (also used by the screenshot mode).
    pub fn set_artwork(&mut self, id: &Arc<str>, a: &hada_core::artwork::Artwork) {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &a.rgba, a.width, a.height,
        );
        self.artworks
            .insert(id.clone(), slint::Image::from_rgba8(buf));
        self.refresh_entity(id);
    }

    /// Ask for the artwork when a player's picture URL changed.
    fn update_artwork(&mut self, id: &Arc<str>) {
        let base = self.base_url.clone().unwrap_or_default();
        let picture = self.built.as_ref().is_some_and(|b| b.is_picture_entity(id));
        let camera = picture && id.starts_with("camera.");
        // Frames are large: none for a view nobody sees.
        let shown = (id.clone(), self.current_view());
        if camera
            && !self
                .built
                .as_ref()
                .is_some_and(|b| b.camera_views.contains(&shown))
        {
            return;
        }
        let now = hada_core::timefmt::now_unix();
        let url = self.store.get(id).and_then(|st| {
            if camera {
                hada_core::media::camera_url(&base, st, now, CAMERA_REFRESH.as_secs_f64())
            } else if picture {
                hada_core::media::picture_url(&base, st)
            } else {
                hada_core::media::artwork_url(&base, st)
            }
        });
        let max_side = if picture {
            hada_core::artwork::PICTURE_SIDE
        } else {
            hada_core::artwork::MAX_SIDE
        };
        match url {
            Some(url) if self.artwork_urls.get(id) != Some(&url) => {
                self.artwork_urls.insert(id.clone(), url.clone());
                if let Some(tx) = &self.cmd_tx {
                    tracing::info!("fetching artwork for {id}");
                    let _ = tx.send(HaCommand::FetchArtwork {
                        entity_id: id.to_string(),
                        url,
                        max_side,
                    });
                }
            }
            Some(_) => {}
            None => {
                self.artwork_urls.remove(id);
                self.artworks.remove(id);
            }
        }
    }

    /// Set the clock and date cards to the time, and wait for the next change.
    fn tick_clocks(&mut self) {
        let now = hada_core::timefmt::now_unix();
        let clocks = self.built.as_ref().map_or(&[][..], |b| &b.clocks);
        for c in clocks {
            if let Some(slot) = &c.slot {
                slot.update(|l| build_ui::set_clock(&mut l.clock, &c.clock, self.locale, now));
            }
        }
        let next = clocks.iter().map(|c| c.clock.next_change(now));
        match next.min_by(f64::total_cmp) {
            Some(wait) => self.clock_timer.start(
                slint::TimerMode::SingleShot,
                // Just after it: a timer a little early would find nothing new.
                Duration::from_secs_f64(wait + 0.01),
                || with_app(|app| app.tick_clocks()),
            ),
            None => self.clock_timer.stop(),
        }
    }

    /// Advance the progress bars of the players that are playing.
    fn tick_media(&mut self) {
        let playing: Vec<Arc<str>> = self
            .built
            .as_ref()
            .map(|b| b.media.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| self.store.get(id).is_some_and(|s| s.state == "playing"))
            .collect();
        for id in playing {
            self.refresh_entity(&id);
        }
    }

    /// Show the options of a select, or a climate entity's modes, in the picker.
    pub fn open_select(&mut self, entity_id: &str, list: ModeList) {
        let Some(ui) = self.ui() else { return };
        let picker = ui.global::<Picker>();
        picker.set_entity_id(entity_id.into());
        picker.set_list(list.index());
        self.fill_picker(&ui);
        picker.set_open(true);
    }

    /// Picker contents from the entity's state (also while open, when it changes).
    fn fill_picker(&self, ui: &AppWindow) {
        let picker = ui.global::<Picker>();
        let id = picker.get_entity_id();
        let list = ModeList::from_index(picker.get_list());
        let st = self.store.get(id.as_str());
        // The modes the tapped feature offers (its `only` list), else all of them.
        let only = self.feature_modes(id.as_str(), list);
        let options = st
            .map(|s| self.favorites.modes(&id, s, list, &only))
            .unwrap_or_default();
        let current = st
            .and_then(|s| hada_core::domain::mode_current(s, list))
            .and_then(|c| options.iter().position(|o| o == c))
            .map_or(-1, |i| i as i32);
        let name = self
            .dashboard_name(id.as_str())
            .unwrap_or_else(|| build_ui::display_name(&EntityRef::new(id.as_str()), st));
        let title = match list {
            ModeList::Select => name,
            _ => format!(
                "{name} · {}",
                build_ui::mode_list_name(self.translations.as_ref(), list)
            ),
        };
        picker.set_title(title.into());
        let domain = hada_core::domain::domain_of(id.as_str());
        let labels: Vec<slint::SharedString> = options
            .iter()
            .map(|o| build_ui::mode_label(self.translations.as_ref(), domain, list, o).into())
            .collect();
        let values: Vec<slint::SharedString> = options.iter().map(|o| o.as_str().into()).collect();
        picker.set_options(ModelRc::new(VecModel::from(labels)));
        picker.set_values(ModelRc::new(VecModel::from(values)));
        picker.set_current(current);
    }

    /// The modes a dashboard's mode feature names for this entity and list.
    fn feature_modes(&self, id: &str, list: ModeList) -> Vec<String> {
        let Some(refs) = self.built.as_ref().and_then(|b| b.index.get(id)) else {
            return Vec::new();
        };
        refs.iter()
            .find_map(|r| match r {
                RowRef::Feature {
                    feature: Feature::Modes { list: l, only, .. },
                    ..
                } if *l == list => Some(only.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The name the dashboard gives an entity (`name:` in a card), if any.
    fn dashboard_name(&self, id: &str) -> Option<String> {
        let refs = self.built.as_ref()?.index.get(id)?;
        refs.iter().find_map(|r| match r {
            RowRef::Row { spec, .. } => spec.entity.name.clone(),
            _ => None,
        })
    }

    /// A playback button tapped: the row built again from the player's
    /// state, as drawn, and that button's action.
    fn media_button(&mut self, entity_id: &str, index: i32) {
        let feature = self
            .built
            .as_ref()
            .and_then(|b| b.index.get(entity_id))
            .and_then(|refs| {
                refs.iter().find_map(|r| match r {
                    RowRef::Feature {
                        feature: f @ Feature::MediaPlayback { .. },
                        ..
                    } => Some(f.clone()),
                    _ => None,
                })
            });
        let (
            Some(Feature::MediaPlayback {
                controls,
                hide_disabled,
            }),
            Some(st),
        ) = (feature, self.store.get(entity_id))
        else {
            return;
        };
        let buttons = hada_core::media::playback_buttons(st, controls.as_deref(), hide_disabled);
        let Some(b) = usize::try_from(index).ok().and_then(|i| buttons.get(i)) else {
            return;
        };
        let ea = EntityAction::new(entity_id, b.action.clone());
        if let Some(call) = ea.to_service_call() {
            self.mark_pending(&ea.entity_id);
            self.send(call);
        }
    }

    /// A favourite colour tapped: the light's own, or HA's defaults.
    fn set_favorite(&mut self, entity_id: &str, index: i32) {
        let colors = hada_core::favorites::colors_for(
            &self.favorites.colors,
            entity_id,
            self.store.get(entity_id),
        );
        let Some(c) = usize::try_from(index).ok().and_then(|i| colors.get(i)) else {
            return;
        };
        let ea = EntityAction::new(entity_id, Action::SetLightColor(c.clone()));
        if let Some(call) = ea.to_service_call() {
            self.mark_pending(&ea.entity_id);
            self.send(call);
        }
    }

    /// A mode chosen in the picker or with a mode button.
    fn set_mode(&mut self, entity_id: &str, list: ModeList, value: &str) {
        let ea = EntityAction::new(entity_id, Action::SetMode(list, value.to_string()));
        match ea.to_service_call() {
            Some(call) => {
                self.mark_pending(&ea.entity_id);
                self.send(call);
            }
            None => tracing::warn!("{entity_id} has no {list:?} modes to set"),
        }
    }

    /// Ask for a new frame of every camera shown in a picture card.
    fn refresh_cameras(&mut self) {
        let cams: Vec<Arc<str>> = self
            .built
            .as_ref()
            .map(|b| {
                b.pictures
                    .iter()
                    .filter(|(k, u)| u.is_none() && k.starts_with("camera."))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in cams {
            self.update_artwork(&id);
        }
    }

    /// Redraw the graphs with new states, then none for `GRAPH_REDRAW`: what
    /// arrives meanwhile is drawn together at the end of it.
    fn redraw_due_graphs(&mut self) {
        if self.graphs_due.is_empty() {
            return;
        }
        let due = std::mem::take(&mut self.graphs_due);
        self.refresh_graphs(Some(&due));
        self.graph_redraw
            .start(slint::TimerMode::SingleShot, GRAPH_REDRAW, || {
                with_app(|app| app.redraw_due_graphs())
            });
    }

    /// Redraw the graph cards of the view on screen (only those showing one of
    /// `entities`, if given).
    fn refresh_graphs(&mut self, entities: Option<&std::collections::HashSet<Arc<str>>>) {
        let Some(built) = &self.built else { return };
        let src = crate::graph::Sources {
            store: &self.store,
            history: &self.history,
            statistics: &self.statistics,
            forecasts: &self.forecasts,
            translations: self.translations.as_ref(),
            locale: self.locale,
            now: hada_core::timefmt::now_unix(),
        };
        let view = self.current_view();
        for g in built.graphs.iter().filter(|g| g.view == view) {
            let shows = |ids: &std::collections::HashSet<Arc<str>>| {
                g.spec.entities().iter().any(|e| ids.contains(&e.entity_id))
            };
            if entities.is_some_and(|ids| !shows(ids)) {
                continue;
            }
            g.slot.update(|leaf| crate::graph::fill(leaf, g, &src));
        }
    }

    /// A graph card's plots turned out `width` px wide: redraw it for that width.
    fn graph_width(&mut self, card_id: i32, width: f32) {
        let view = self.current_view();
        let Some(built) = &mut self.built else { return };
        // A tile can have several graphs, all as wide.
        let mut changed = Vec::new();
        for g in &mut built.graphs {
            let same = g.plot_width.is_some_and(|w| (w - width).abs() < 1.0);
            if g.card_id as i32 != card_id || same {
                continue;
            }
            g.plot_width = Some(width);
            // A view not on screen is laid out too: its graphs are drawn when it is shown.
            if g.view == view {
                changed.push(g.clone());
            }
        }
        let src = crate::graph::Sources {
            store: &self.store,
            history: &self.history,
            statistics: &self.statistics,
            forecasts: &self.forecasts,
            translations: self.translations.as_ref(),
            locale: self.locale,
            now: hada_core::timefmt::now_unix(),
        };
        for g in changed {
            g.slot.update(|leaf| crate::graph::fill(leaf, &g, &src));
        }
    }

    /// A history graph's entity changed: add the state to its line, drawn by
    /// `redraw_due_graphs`.
    fn append_history(&mut self, id: &Arc<str>) {
        let Some(built) = &self.built else { return };
        let hours = built
            .graphs
            .iter()
            .filter_map(|g| match &g.spec {
                crate::graph::GraphSpec::History { entities, hours }
                    if entities.iter().any(|e| e.entity_id == *id) =>
                {
                    Some(*hours)
                }
                crate::graph::GraphSpec::Sensor { entity, hours }
                | crate::graph::GraphSpec::Trend { entity, hours, .. }
                    if entity.entity_id == *id =>
                {
                    Some(*hours)
                }
                _ => None,
            })
            .max();
        let (Some(hours), Some(st)) = (hours, self.store.get(id)) else {
            return;
        };
        let now = hada_core::timefmt::now_unix();
        let t = if st.last_changed > 0.0 {
            st.last_changed
        } else {
            now
        };
        let state = st.state.clone();
        crate::graph::append_state(
            self.history.entry(id.clone()).or_default(),
            t,
            &state,
            now - f64::from(hours) * 3600.0,
        );
        self.graphs_due.insert(id.clone());
    }

    fn refresh_entity(&mut self, id: &Arc<str>) {
        if let Some(ui) = self.ui() {
            let picker = ui.global::<Picker>();
            if picker.get_open() && picker.get_entity_id().as_str() == &**id {
                self.fill_picker(&ui);
            }
        }
        if self
            .built
            .as_ref()
            .is_some_and(|b| b.media.contains(id) || b.is_picture_entity(id))
        {
            self.update_artwork(id);
        }
        let Some(built) = &self.built else { return };
        let Some(refs) = built.index.get(id) else {
            return;
        };
        let st = self.store.get(id);
        let mut maps = Vec::new();
        let mut walls = Vec::new();
        for r in refs {
            match r {
                RowRef::Map { key } => maps.push(key.clone()),
                RowRef::Wall { wall } => walls.push(*wall),
                RowRef::Row { model, index, spec } => {
                    build_ui::update_row(model, *index, |row| {
                        let keep_id = row.entity_id.clone();
                        build_ui::fill_row(row, spec, st, &self.icons, self.translations.as_ref());
                        if keep_id.starts_with("card:") {
                            row.entity_id = keep_id; // button cards route through a synthetic key
                        }
                    });
                }
                RowRef::Feature {
                    model,
                    index,
                    entity,
                    feature,
                    color,
                } => {
                    build_ui::update_row(model, *index, |f| {
                        build_ui::fill_feature(
                            f,
                            entity,
                            feature,
                            st,
                            &self.icons,
                            self.translations.as_ref(),
                        );
                        build_ui::fill_options(f, entity, feature, st, &self.favorites);
                        build_ui::fill_tint(f, entity, feature, st, *color);
                    });
                }
                RowRef::Header { card_id } => {
                    let ctx = &built.cards[*card_id];
                    let on = build_ui::header_state(&ctx.header_ids, &self.store);
                    if let Some(slot) = &ctx.slot {
                        slot.update(|leaf| leaf.header_toggle = i32::from(on));
                    }
                }
                RowRef::Weather {
                    slot,
                    entity,
                    display,
                } => slot.update(|leaf| {
                    build_ui::fill_weather(
                        leaf,
                        entity,
                        display,
                        st,
                        &self.icons,
                        self.translations.as_ref(),
                    )
                }),
                RowRef::AreaButton {
                    model,
                    index,
                    button,
                } => build_ui::update_row(model, *index, |row| {
                    build_ui::fill_area_button(row, button, &self.store, &self.icons)
                }),
                RowRef::Picture { slot } => {
                    slot.update(|leaf| build_ui::fill_picture(leaf, self.artworks.get(id)))
                }
                RowRef::Media { slot, entity } => slot.update(|leaf| {
                    build_ui::fill_media(
                        leaf,
                        entity,
                        st,
                        &self.icons,
                        self.translations.as_ref(),
                        self.artworks.get(id),
                        hada_core::timefmt::now_unix(),
                    )
                }),
            }
        }
        for key in maps {
            self.update_map(&key);
        }
        for wall in walls {
            self.update_wall(wall);
        }
    }

    /// Bring a cover wall up to date: show it again when `items` changed,
    /// else only move the now-playing ring.
    fn update_wall(&mut self, i: usize) {
        use hada_core::wall;
        let Some(w) = self.built.as_mut().and_then(|b| b.walls.get_mut(i)) else {
            return;
        };
        let st = self.store.get(&w.entity.entity_id);
        let current = wall::current_id(self.store.get(&w.now_playing.entity_id));
        // Compare first: the list is long and changes rarely.
        let items = st.map(wall::items).unwrap_or_default();
        if !w.filled || items != w.items {
            w.filled = true;
            w.urls = items.iter().map(wall::WallItem::thumb_url).collect();
            w.search.set_items(&items);
            tracing::info!("cover wall {}: {} items", w.entity.entity_id, items.len());
            w.items = items;
            w.current = current;
            self.show_wall(i);
        } else if current != w.current {
            let old = std::mem::replace(&mut w.current, current.clone());
            for (pos, &item) in w.search.shown().iter().enumerate() {
                let id = Some(w.items[item].id.as_str());
                if id == old.as_deref() || id == current.as_deref() {
                    if let Some(mut t) = w.tiles.row_data(pos) {
                        t.current = id == current.as_deref();
                        w.tiles.set_row_data(pos, t);
                    }
                }
            }
        }
    }

    /// Fill a cover wall's tiles and texts from its items and search.
    fn show_wall(&mut self, i: usize) {
        let Some(w) = self.built.as_ref().and_then(|b| b.walls.get(i)) else {
            return;
        };
        let shown = w.search.shown();
        let tiles: Vec<crate::WallTile> = shown
            .iter()
            .map(|&item| {
                let it = &w.items[item];
                let url = w.urls[item].as_ref();
                let cover = url.and_then(|u| self.covers.get(u)).cloned();
                crate::WallTile {
                    name: it.name.as_str().into(),
                    artist: it.artist.as_deref().unwrap_or("").into(),
                    initial: it.initial().into(),
                    has_cover: cover.is_some(),
                    cover: cover.unwrap_or_else(build_ui::no_image),
                    current: w.current.as_deref() == Some(it.id.as_str()),
                }
            })
            .collect();
        w.tiles.set_vec(tiles);
        let count = w.items.len();
        let subtitle = match shown.len() {
            _ if count == 0 => String::new(),
            n if n < count => format!("{n} / {count}"),
            _ => count.to_string(),
        };
        let empty = match self.store.get(&w.entity.entity_id) {
            _ if count > 0 => String::new(),
            Some(_) => "Nothing here yet — the library is still loading.".into(),
            None => format!("Entity {} not found.", w.entity.entity_id),
        };
        let keys: Vec<crate::WallKey> = w
            .search
            .keys()
            .iter()
            .map(|k| crate::WallKey {
                label: k.label.into(),
                enabled: k.enabled,
            })
            .collect();
        if let Some(slot) = &w.slot {
            slot.update(|leaf| {
                leaf.subtitle = subtitle.as_str().into();
                leaf.detail = empty.as_str().into();
                leaf.can_search = w.filter && count > 0;
                leaf.search_open = w.search.is_open();
                leaf.search_text = w.search.text().into();
                leaf.search_keys = ModelRc::new(VecModel::from(keys));
            });
        }
        self.request_covers(i);
    }

    /// The search box or letter pad of a cover wall was tapped.
    pub fn wall_search(&mut self, card_id: i32, what: WallSearchAction, key: &str) {
        let Some(i) = self.wall_index(card_id) else {
            return;
        };
        let Some(w) = self.built.as_mut().map(|b| &mut b.walls[i]) else {
            return;
        };
        if !w.filter {
            return;
        }
        match what {
            WallSearchAction::Open => w.search.open(),
            WallSearchAction::Key => {
                if let Some(c) = key.chars().next() {
                    w.search.push(c);
                }
            }
            WallSearchAction::Erase => w.search.erase(),
            WallSearchAction::Close => w.search.close(),
        }
        self.show_wall(i);
        self.restart_wall_timer();
    }

    /// Open the search of the first cover wall and type `text`, for --screenshot.
    #[cfg(feature = "screenshot")]
    pub fn search_first_wall(&mut self, text: &str) -> anyhow::Result<()> {
        let first = self.built.as_ref().and_then(|b| b.walls.first());
        let Some(wall) = first.filter(|w| w.filter && !w.items.is_empty()) else {
            anyhow::bail!("--wall-search: no cover wall, or the first one has no search box");
        };
        let card_id = wall.card_id as i32;
        self.wall_search(card_id, WallSearchAction::Open, "");
        for (i, c) in text.char_indices() {
            self.wall_search(card_id, WallSearchAction::Key, &c.to_string());
            let typed = &text[..i + c.len_utf8()];
            let walls = self.built.iter().flat_map(|b| &b.walls);
            if walls.take(1).any(|w| w.search.text() != typed) {
                anyhow::bail!("--wall-search: nothing matches {typed:?}");
            }
        }
        Ok(())
    }

    /// Clear every search and close its pad, so the next person finds whole walls.
    pub fn reset_wall_searches(&mut self) {
        let walls = self.built.as_ref().map_or(0, |b| b.walls.len());
        for i in 0..walls {
            let Some(w) = self.built.as_mut().map(|b| &mut b.walls[i]) else {
                return;
            };
            if w.search.is_open() {
                w.search.close();
                self.show_wall(i);
            }
        }
    }

    fn restart_wall_timer(&self) {
        self.wall_timer
            .start(slint::TimerMode::SingleShot, WALL_SEARCH_RESET, || {
                with_app(|app| app.reset_wall_searches())
            });
    }

    /// A wall was used without its pad: keep the open searches for longer.
    fn keep_wall_searches(&self) {
        let mut walls = self.built.iter().flat_map(|b| &b.walls);
        if walls.any(|w| w.search.is_open()) {
            self.restart_wall_timer();
        }
    }

    fn wall_index(&self, card_id: i32) -> Option<usize> {
        let walls = &self.built.as_ref()?.walls;
        walls.iter().position(|w| w.card_id as i32 == card_id)
    }

    /// The card reports the tiles on screen.
    fn wall_visible(&mut self, card_id: i32, first: i32, last: i32) {
        let Some(i) = self.wall_index(card_id) else {
            return;
        };
        let Some(w) = self.built.as_mut().map(|b| &mut b.walls[i]) else {
            return;
        };
        let visible = (last >= first && first >= 0).then_some((first as usize, last as usize));
        let before = std::mem::replace(&mut w.visible, visible);
        self.request_covers(i);
        // The first report comes from building the card, not from a scroll.
        if before.is_some() && before != visible {
            self.keep_wall_searches();
        }
    }

    /// Fetch the covers of the tiles on screen (and a few around them) that are
    /// not decoded yet; show the ones that are.
    fn request_covers(&mut self, i: usize) {
        let Some(w) = self.built.as_ref().and_then(|b| b.walls.get(i)) else {
            return;
        };
        let shown = w.search.shown();
        // Before the card says what is on screen, the top of the wall.
        let (first, last) = w.visible.unwrap_or((0, 2 * COVER_MARGIN));
        // The last report can lie past the end of a list filtered since.
        let end = (last + COVER_MARGIN + 1).min(shown.len());
        let start = first.saturating_sub(COVER_MARGIN).min(end);
        let mut fetch = Vec::new();
        for (pos, &item) in shown.iter().enumerate().take(end).skip(start) {
            let Some(url) = &w.urls[item] else { continue };
            match self.covers.get(url) {
                Some(img) => {
                    if let Some(mut t) = w.tiles.row_data(pos) {
                        if !t.has_cover {
                            t.cover = img.clone();
                            t.has_cover = true;
                            w.tiles.set_row_data(pos, t);
                        }
                    }
                }
                None if !self.covers_requested.contains(url) => fetch.push(url.clone()),
                None => {}
            }
        }
        for url in fetch {
            self.covers_requested.insert(url.clone());
            match &self.cmd_tx {
                Some(tx) => {
                    let _ = tx.send(HaCommand::FetchCover {
                        url,
                        cache: self.cover_cache.clone(),
                    });
                }
                None => self.cover_queue.push(url),
            }
        }
    }

    /// A cover arrived (or failed): show it on every tile with this URL, and
    /// blank the tiles whose cover dropped out of the cache.
    pub fn set_cover(&mut self, url: String, image: Option<hada_core::artwork::Artwork>) {
        self.covers_requested.remove(&url);
        let Some(a) = image else { return };
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &a.rgba, a.width, a.height,
        );
        let img = slint::Image::from_rgba8(buf);
        let evicted = self.covers.insert(url.clone(), img.clone());
        let Some(b) = &self.built else { return };
        for w in &b.walls {
            for (pos, &item) in w.search.shown().iter().enumerate() {
                let Some(u) = &w.urls[item] else { continue };
                let show = if *u == url {
                    Some(img.clone())
                } else if evicted.contains(u) {
                    None
                } else {
                    continue;
                };
                if let Some(mut t) = w.tiles.row_data(pos) {
                    t.has_cover = show.is_some();
                    t.cover = show.unwrap_or_else(build_ui::no_image);
                    w.tiles.set_row_data(pos, t);
                }
            }
        }
    }

    /// A cover was tapped: publish it to apple-music-mqtt's play topic.
    fn wall_play(&mut self, card_id: i32, index: i32) {
        let call = self.built.as_ref().and_then(|b| {
            let w = b.walls.iter().find(|w| w.card_id as i32 == card_id)?;
            let shown = w.search.shown();
            let item = &w.items[*shown.get(usize::try_from(index).ok()?)?];
            tracing::info!("cover wall: play {} {:?}", item.kind, item.name);
            Some(hada_core::wall::play_call(&w.topic, item))
        });
        if let Some(call) = call {
            self.send(call);
        }
        self.keep_wall_searches();
    }

    /// Fit the map card `key` around its entities: ask for a new image when the
    /// view changed, and place the markers on the image shown now.
    fn update_map(&mut self, key: &str) {
        use hada_core::map::{self, TILE};
        let Some(card) = self
            .built
            .as_ref()
            .and_then(|b| b.maps.iter().find(|m| m.key == key))
            .cloned()
        else {
            return;
        };
        let base = self.base_url.clone().unwrap_or_default();
        struct Spot {
            id: Arc<str>,
            lat: f64,
            lon: f64,
            initials: String,
            /// Zones: radius in metres.
            radius: Option<f64>,
        }
        let mut spots = Vec::new();
        let mut pictures = Vec::new();
        for e in &card.entities {
            let Some(st) = self.store.get(&e.entity_id) else {
                continue;
            };
            let (Some(lat), Some(lon)) = (st.attr_f64("latitude"), st.attr_f64("longitude")) else {
                continue;
            };
            let zone = e.entity_id.starts_with("zone.");
            if !zone {
                if let Some(url) = hada_core::media::artwork_url(&base, st) {
                    pictures.push((e.entity_id.clone(), url));
                }
            }
            spots.push(Spot {
                id: e.entity_id.clone(),
                lat,
                lon,
                initials: initials(&build_ui::display_name(e, Some(st))),
                radius: if zone {
                    Some(st.attr_f64("radius").unwrap_or(100.0))
                } else {
                    None
                },
            });
        }
        for (id, url) in pictures {
            self.request_image(&id, url, hada_core::artwork::MAX_SIDE);
        }
        let points: Vec<(f64, f64)> = spots.iter().map(|s| (s.lat, s.lon)).collect();
        if let Some(view) = map::fit(&points, card.zoom, card.width, card.height) {
            if self.map_requested.get(key) != Some(&view) {
                self.map_requested.insert(key.to_string(), view);
                let cmd = HaCommand::FetchMap {
                    key: key.to_string(),
                    view,
                    style: card.style,
                    cache: self.tile_cache.clone(),
                };
                match &self.cmd_tx {
                    Some(tx) => {
                        tracing::info!("fetching map {key} at zoom {}", view.zoom);
                        let _ = tx.send(cmd);
                    }
                    None => self.map_queue.push(cmd),
                }
            }
        }
        let shown = self.map_images.get(key).cloned();
        let markers: Vec<crate::MapMarker> = match &shown {
            Some((v, _)) => spots
                .iter()
                .filter_map(|s| {
                    let (x, y) = v.project(s.lat, s.lon);
                    if !(-0.1..=1.1).contains(&x) || !(-0.1..=1.1).contains(&y) {
                        return None;
                    }
                    // Metres per image pixel at this latitude and zoom.
                    let mpp = 40_075_016.686 * s.lat.to_radians().cos()
                        / (TILE * f64::from(1u32 << v.zoom));
                    let radius = s.radius.map_or(0.0, |r| r / mpp / f64::from(v.width));
                    let picture = self.artworks.get(&s.id).cloned();
                    Some(crate::MapMarker {
                        initials: s.initials.as_str().into(),
                        has_picture: picture.is_some(),
                        picture: picture.unwrap_or_else(build_ui::no_image),
                        x: x as f32,
                        y: y as f32,
                        radius: radius as f32,
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        card.slot.update(|leaf| {
            match &shown {
                Some((_, img)) => {
                    leaf.artwork = img.clone();
                    leaf.has_artwork = true;
                }
                None => leaf.has_artwork = false,
            }
            build_ui::set_rows(&mut leaf.markers, markers);
        });
    }

    /// Fetch an image stored under `id` (a person's picture for the map markers,
    /// a picture card's fixed image), once per URL.
    fn request_image(&mut self, id: &Arc<str>, url: String, max_side: u32) {
        if self.artwork_urls.get(id) == Some(&url) {
            return;
        }
        self.artwork_urls.insert(id.clone(), url.clone());
        if let Some(tx) = &self.cmd_tx {
            tracing::info!("fetching image for {id}");
            let _ = tx.send(HaCommand::FetchArtwork {
                entity_id: id.to_string(),
                url,
                max_side,
            });
        }
    }

    fn mark_pending(&mut self, id: &Arc<str>) {
        let Some(built) = &self.built else { return };
        let Some(refs) = built.index.get(id) else {
            return;
        };
        for r in refs {
            match r {
                RowRef::Row { model, index, .. } => {
                    if let Some(mut row) = model.row_data(*index) {
                        row.pending = true;
                        model.set_row_data(*index, row);
                    }
                }
                RowRef::Feature { model, index, .. } => {
                    if let Some(mut f) = model.row_data(*index) {
                        f.pending = true;
                        model.set_row_data(*index, f);
                    }
                }
                RowRef::Header { .. }
                | RowRef::Weather { .. }
                | RowRef::Media { .. }
                | RowRef::Map { .. }
                | RowRef::Wall { .. }
                | RowRef::Picture { .. }
                | RowRef::AreaButton { .. } => {}
            }
        }
        // Clear the pending marker if no state change arrives in time.
        let id = id.clone();
        slint::Timer::single_shot(Duration::from_secs(5), move || {
            with_app(|app| app.refresh_entity(&id));
        });
    }

    fn send(&self, mut call: hada_core::actions::ServiceCall) {
        // Some players (Samsung TVs) reject media_player.toggle; like HA's frontend,
        // send turn_on or turn_off from the state instead.
        if call.domain == "media_player" && call.service == "toggle" {
            let id = call
                .target
                .as_ref()
                .and_then(|t| t.get("entity_id")?.as_str());
            if let Some(st) = id.and_then(|id| self.store.get(id)) {
                let on = hada_core::domain::is_active("media_player", &st.state);
                call.service = if on { "turn_off" } else { "turn_on" }.into();
            }
        }
        tracing::info!(
            "call_service {}.{} {:?}",
            call.domain,
            call.service,
            call.target
        );
        match &self.cmd_tx {
            Some(tx) => {
                if tx.send(HaCommand::CallService(call)).is_err() {
                    tracing::error!("network thread is gone");
                }
            }
            None => tracing::info!("(no connection; action dropped)"),
        }
    }

    /// Run a configured action, after its question if it has one.
    fn run_tap(&mut self, tap: &TapAction) {
        if let Some(ActionSpec::Navigate(path)) = tap.spec.as_ref().map(ActionSpec::unconfirmed) {
            match &tap.spec {
                Some(ActionSpec::Confirm { text, .. }) => {
                    let question = text.clone().unwrap_or_else(|| self.ask_view(path));
                    self.ask(&question, Asked::Navigate(path.clone()));
                }
                _ => self.navigate(path),
            }
            return;
        }
        let target = tap.entity.as_deref().unwrap_or("");
        let ea = match (tap.spec.as_ref().map(ActionSpec::unconfirmed), &tap.entity) {
            (Some(spec @ (ActionSpec::PerformAction { .. } | ActionSpec::Toggle)), _) => {
                EntityAction::from_spec(target, spec)
            }
            (None, Some(e)) => Some(EntityAction::new(e, Action::Toggle)),
            _ => None,
        };
        let Some(call) = ea.and_then(|a| a.to_service_call()) else {
            tracing::info!("the action is not a service call ({:?})", tap.spec);
            return;
        };
        match &tap.spec {
            Some(ActionSpec::Confirm { text, .. }) => {
                let question = text.clone().unwrap_or_else(|| self.question(tap, &call));
                self.ask(&question, Asked::Call(tap.entity.clone(), call));
            }
            _ => self.run_call(tap.entity.as_ref(), call),
        }
    }

    /// The question before opening a view, when `confirmation` has no text.
    fn ask_view(&self, path: &str) -> String {
        let d = self.dashboard.as_ref();
        let view = d.and_then(|d| d.views.get(d.view_at(path, self.url_path.as_deref())?));
        let name = view.map_or(path, |v| v.title.as_str());
        self.locale.ask_open.replace("{name}", name)
    }

    /// The question for an action whose `confirmation` has no text.
    fn question(&self, tap: &TapAction, call: &ServiceCall) -> String {
        let shown = |id: &Arc<str>| {
            let entity = EntityRef {
                entity_id: id.clone(),
                name: None,
                icon: None,
            };
            build_ui::display_name(&entity, self.store.get(id))
        };
        let name = tap.name.clone().or_else(|| tap.entity.as_ref().map(shown));
        let template = match (tap.spec.as_ref().map(ActionSpec::unconfirmed), &name) {
            (Some(ActionSpec::Toggle), _) => self.locale.ask_toggle,
            (_, Some(_)) => self.locale.ask_run_on,
            (_, None) => self.locale.ask_run,
        };
        let action = format!("{}.{}", call.domain, call.service);
        template
            .replace("{action}", &action)
            .replace("{name}", &name.unwrap_or_default())
    }

    /// Ask before `what`, with "yes" in the other half of the window than the tap.
    fn ask(&mut self, text: &str, what: Asked) {
        let Some(ui) = self.ui() else { return };
        let window = ui.window();
        let height = window.size().to_logical(window.scale_factor()).height;
        let question = ui.global::<Question>();
        question.set_text(text.into());
        question.set_yes(self.locale.yes.into());
        question.set_no(self.locale.no.into());
        question.set_yes_below(ui.global::<LastTap>().get_y() < height / 2.0);
        question.set_open(true);
        self.asked = Some(what);
    }

    fn answer(&mut self, yes: bool) {
        if let Some(ui) = self.ui() {
            ui.global::<Question>().set_open(false);
        }
        match self.asked.take().filter(|_| yes) {
            Some(Asked::Call(entity, call)) => self.run_call(entity.as_ref(), call),
            Some(Asked::Navigate(path)) => self.navigate(&path),
            None => {}
        }
    }

    fn run_call(&mut self, entity: Option<&Arc<str>>, call: ServiceCall) {
        if let Some(e) = entity {
            self.mark_pending(e);
        }
        self.send(call);
    }

    fn on_action(&mut self, entity_id: &str, kind: ActionKind, value: f32, card_id: i32) {
        if let Some(i) = entity_id.strip_prefix(build_ui::AREA_BUTTON) {
            let buttons = self.built.as_ref().map(|b| &b.area_buttons);
            let button = i.parse().ok().and_then(|i: usize| buttons?.get(i));
            if let Some(call) = button.and_then(|b| b.toggle(&self.store)) {
                self.send(call);
            }
            return;
        }
        let pct = value.round().clamp(0.0, 255.0) as u8;
        let action = match kind {
            ActionKind::Toggle => Some(Action::Toggle),
            ActionKind::TurnOn => Some(Action::TurnOn),
            ActionKind::TurnOff => Some(Action::TurnOff),
            ActionKind::SetBrightness => Some(Action::SetBrightnessPct(pct)),
            ActionKind::SetFan => Some(Action::SetPercentage(pct)),
            ActionKind::SetCoverPosition => Some(Action::SetCoverPosition(pct)),
            ActionKind::SetCoverTilt => Some(Action::SetCoverTilt(pct)),
            ActionKind::SetNumber => Some(Action::SetValue(value as f64)),
            ActionKind::SetTemperature => {
                Some(Action::SetTemperature((value as f64 * 2.0).round() / 2.0))
            }
            ActionKind::SetHumidity => Some(Action::SetHumidity(value as f64)),
            ActionKind::SetColorTemp => {
                Some(Action::SetColorTempKelvin(value.round().max(0.0) as u32))
            }
            // As in HA: the other half of the colour comes from the light's state.
            ActionKind::SetHue => {
                let (h, s) = hada_core::domain::hs_for_hue(self.store.get(entity_id), value as f64);
                Some(Action::SetHsColor(h, s))
            }
            ActionKind::SetSaturation => {
                let (h, s) =
                    hada_core::domain::hs_for_saturation(self.store.get(entity_id), value as f64);
                Some(Action::SetHsColor(h, s))
            }
            ActionKind::Open => Some(Action::OpenCover),
            ActionKind::Close => Some(Action::CloseCover),
            ActionKind::Stop => Some(Action::StopCover),
            // Never at once: a door is not opened by a stray tap.
            ActionKind::OpenDoor => {
                let id: Arc<str> = entity_id.into();
                let name = self.dashboard_name(entity_id).unwrap_or_else(|| {
                    build_ui::display_name(&EntityRef::new(entity_id), self.store.get(entity_id))
                });
                let text = self.locale.ask_open.replace("{name}", &name);
                if let Some(call) = EntityAction::new(entity_id, Action::OpenLock).to_service_call()
                {
                    self.ask(&text, Asked::Call(Some(id), call));
                }
                return;
            }
            ActionKind::Press => Some(Action::Press),
            ActionKind::Run => Some(Action::Run),
            ActionKind::Install => Some(Action::Install),
            ActionKind::MediaPlayPause => Some(Action::MediaPlayPause),
            ActionKind::MediaPrevious => Some(Action::MediaPrevious),
            ActionKind::MediaNext => Some(Action::MediaNext),
            ActionKind::SetVolume => Some(Action::VolumeSet(value as f64 / 100.0)),
            ActionKind::Mute => Some(Action::VolumeMute(value >= 0.5)),
            ActionKind::HeaderToggle => {
                let Some(ctx) = self
                    .built
                    .as_ref()
                    .and_then(|b| b.cards.get(card_id as usize))
                else {
                    return;
                };
                let ids = ctx.header_ids.clone();
                let on = value >= 0.5;
                if let Some(slot) = ctx.slot.clone() {
                    CardSlot::update(&slot, |leaf| leaf.header_toggle = i32::from(on));
                }
                for id in &ids {
                    self.mark_pending(id);
                }
                self.send(header_toggle(&ids, on));
                return;
            }
            ActionKind::RowAction => {
                let Some(ctx) = self
                    .built
                    .as_ref()
                    .and_then(|b| b.cards.get(card_id as usize))
                else {
                    return;
                };
                let Some(tap) = ctx.row_actions.get(entity_id).cloned() else {
                    tracing::warn!("no action configured for {entity_id}");
                    return;
                };
                self.run_tap(&tap);
                return;
            }
        };
        let Some(action) = action else { return };
        // Row-level tap_action overrides for toggles (e.g. perform-action on an entities row).
        if matches!(action, Action::Toggle) {
            if let Some(ctx) = self
                .built
                .as_ref()
                .and_then(|b| b.cards.get(card_id as usize))
            {
                let tap = ctx.row_actions.get(entity_id);
                if let Some(tap) = tap
                    .filter(|t| t.spec.as_ref().is_some_and(ActionSpec::runs))
                    // The switch still switches; the rest of the row leads there.
                    .filter(|t| {
                        let spec = t.spec.as_ref().map(ActionSpec::unconfirmed);
                        !matches!(spec, Some(ActionSpec::Navigate(_)))
                    })
                    .cloned()
                {
                    self.run_tap(&tap);
                    return;
                }
            }
        }
        let ea = EntityAction::new(entity_id, action);
        match ea.to_service_call() {
            Some(call) => {
                self.mark_pending(&ea.entity_id);
                self.send(call);
            }
            None => tracing::warn!("no service for {:?} on {entity_id}", ea.action),
        }
    }
}

/// Write a cache file without keeping the UI waiting for the disk.
fn save_json(path: &std::path::Path, value: &impl serde::Serialize) {
    let Ok(text) = serde_json::to_string(value) else {
        return;
    };
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, text);
    });
}

/// What a cover wall is recognised by after a rebuild: its sensor, and how many
/// earlier walls show the same one.
fn wall_key(walls: &[build_ui::WallCard], i: usize) -> (Arc<str>, usize) {
    let sensor = |w: &build_ui::WallCard| w.entity.entity_id.clone();
    let id = sensor(&walls[i]);
    let earlier = walls[..i].iter().filter(|w| sensor(w) == id).count();
    (id, earlier)
}

/// "Ada Lovelace" → "AL", as HA's map markers without a picture.
fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(all(test, feature = "screenshot"))]
mod tests {
    use super::*;
    use crate::{ControlKind, ModeButton};
    use crate::{LeafCard, WallSearchAction, WallTile};
    use hada_core::artwork::Artwork;
    use serde_json::{json, Value};
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    /// Two walls, below a card that shows while `input_boolean.x` is on.
    const DASHBOARD: &str = "
views:
  - cards:
      - type: conditional
        conditions:
          - entity: input_boolean.x
            state: 'on'
        card:
          type: markdown
          content: Hello
      - type: custom:apple-music-wall-card
        entity: sensor.a
        now_playing: sensor.np
        topic: a
      - type: custom:apple-music-wall-card
        entity: sensor.p
        now_playing: sensor.np
        topic: p
";

    /// One wall over the full width: its box and keys are where `Fixture::tap_*` say.
    const PANEL: &str = "
views:
  - type: panel
    cards:
      - type: custom:apple-music-wall-card
        entity: sensor.a
        topic: a
";

    struct Fixture {
        app: Rc<RefCell<App>>,
        commands: UnboundedReceiver<HaCommand>,
        ui: AppWindow,
        /// Window position of the wall's top, for the taps.
        wall_y: std::cell::Cell<f32>,
    }

    /// The app showing `dashboard`, with three albums in `sensor.a` and two
    /// playlists in `sensor.p`.
    fn fixture(dashboard: &str) -> Fixture {
        // Slint keeps its platform per thread and each test has its own, except
        // with --test-threads=1: there the first test's platform serves them all.
        let _ = crate::headless::install(1024, 600);
        let ui = AppWindow::new().unwrap();
        let (tx, commands) = unbounded_channel();
        let app = App::install(&ui, Some(tx), None, None, "en", None);
        let config = hada_core::lovelace::LovelaceConfig::from_yaml_str(dashboard).unwrap();
        app.borrow_mut()
            .set_dashboard(hada_core::normalise::normalise(&config));
        let wall_y = std::cell::Cell::new(12.0);
        let f = Fixture {
            app,
            commands,
            ui,
            wall_y,
        };
        f.set_state("input_boolean.x", "off", json!({}));
        f.set_items(
            "sensor.a",
            &[("a1", "Alpha"), ("a2", "Beta"), ("a3", "Bravo")],
        );
        f.set_items("sensor.p", &[("p1", "Party"), ("p2", "Beach")]);
        f
    }

    impl Fixture {
        fn set_state(&self, id: &str, state: &str, attributes: Value) {
            let event = json!({ "a": { id: { "s": state, "a": attributes } } });
            let event = serde_json::from_value(event).unwrap();
            self.app.borrow_mut().handle(HaEvent::Entities(event));
        }

        fn set_items(&self, sensor: &str, items: &[(&str, &str)]) {
            let rows: Vec<Value> = items
                .iter()
                .map(|(id, name)| json!([id, name, "", cover_url(id)]))
                .collect();
            let count = rows.len().to_string();
            self.set_state(sensor, &count, json!({ "kind": "album", "items": rows }));
        }

        fn card_id(&self, wall: usize) -> i32 {
            self.app.borrow().built.as_ref().unwrap().walls[wall].card_id as i32
        }

        fn search(&self, wall: usize, what: WallSearchAction, key: &str) {
            let card_id = self.card_id(wall);
            let actions = self.ui.global::<Actions>();
            actions.invoke_wall_search(card_id, what, key.into());
        }

        /// Open the pad of the albums and type "B".
        fn search_b(&self) {
            self.search(0, WallSearchAction::Open, "");
            self.search(0, WallSearchAction::Key, "B");
        }

        fn tiles(&self, wall: usize) -> Vec<WallTile> {
            let app = self.app.borrow();
            app.built.as_ref().unwrap().walls[wall]
                .tiles
                .iter()
                .collect()
        }

        fn names(&self, wall: usize) -> Vec<String> {
            self.tiles(wall)
                .iter()
                .map(|t| t.name.to_string())
                .collect()
        }

        /// Positions of the tiles that show a cover.
        fn with_cover(&self, wall: usize) -> Vec<usize> {
            positions(&self.tiles(wall), |t| t.has_cover)
        }

        /// Positions of the tiles with the now-playing ring.
        fn current(&self, wall: usize) -> Vec<usize> {
            positions(&self.tiles(wall), |t| t.current)
        }

        fn leaf(&self, wall: usize) -> LeafCard {
            let app = self.app.borrow();
            let slot = app.built.as_ref().unwrap().walls[wall].slot.as_ref();
            let mut leaf = LeafCard::default();
            slot.unwrap().update(|l| leaf = l.clone());
            leaf
        }

        fn draw(&self) {
            crate::headless::prerender(1024, 600).unwrap();
        }

        /// Tap the window, as a finger does.
        fn tap(&self, x: f32, y: f32) {
            crate::headless::tap(self.ui.window(), x, y);
        }

        // In `PANEL` the box is 872 px wide from (128, 72), 60 px below the top of
        // the card, with 13 keys to a row from 10 px below it.
        fn tap_box(&self) {
            self.tap(400.0, self.wall_y.get() + 84.0);
        }

        fn tap_erase(&self) {
            self.tap(922.0, self.wall_y.get() + 84.0);
        }

        fn tap_close(&self) {
            self.tap(974.0, self.wall_y.get() + 84.0);
        }

        fn tap_keys(&self, keys: &str) {
            for key in keys.bytes() {
                let i = key - b'A';
                let (column, row) = (f32::from(i % 13), f32::from(i / 13));
                let y = self.wall_y.get() + 142.0 + row * 54.0;
                self.tap(159.0 + column * 67.5, y);
            }
        }

        fn commands(&mut self) -> Vec<HaCommand> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
        }

        /// Dashboard refreshes asked for by a tap on the status chip.
        fn refreshes_on_status_tap(&mut self) -> usize {
            self.commands();
            self.ui.invoke_status_clicked();
            let refresh = |c: &&HaCommand| matches!(c, HaCommand::RefreshDashboard);
            self.commands().iter().filter(refresh).count()
        }

        /// Tap a tile; the topic and item id published.
        fn play(&mut self, wall: usize, position: i32) -> (String, String) {
            self.commands();
            let card_id = self.card_id(wall);
            self.app.borrow_mut().wall_play(card_id, position);
            let calls = self.commands();
            let [HaCommand::CallService(call)] = &calls[..] else {
                panic!("not one service call: {calls:?}");
            };
            let payload = call.service_data["payload"].as_str().unwrap();
            let payload: Value = serde_json::from_str(payload).unwrap();
            let text = |v: &Value| v.as_str().unwrap().to_string();
            (text(&call.service_data["topic"]), text(&payload["id"]))
        }
    }

    fn cover_url(id: &str) -> String {
        format!("https://x/{id}.jpg")
    }

    fn positions(tiles: &[WallTile], f: impl Fn(&WallTile) -> bool) -> Vec<usize> {
        (0..tiles.len()).filter(|&i| f(&tiles[i])).collect()
    }

    fn published(topic: &str, id: &str) -> (String, String) {
        (topic.into(), id.into())
    }

    /// Three buttons down the window, each asking before it runs.
    const ASKING: &str = r#"
views:
  - type: panel
    cards:
      - type: vertical-stack
        cards:
          - type: button
            entity: input_boolean.x
            name: Lamp
            tap_action: { action: toggle, confirmation: { text: "Really switch it?" } }
          - type: button
            name: Garden
            tap_action:
              action: perform-action
              perform_action: script.water
              confirmation: true
          - type: tile
            entity: input_boolean.x
            icon_tap_action: { action: toggle, confirmation: true }
          - type: entities
            entities:
              - entity: input_boolean.x
                name: Row
                tap_action: { action: toggle, confirmation: true }
"#;

    impl Fixture {
        /// Tap the `card`th card with an action of `ASKING` by its key; the question asked.
        fn ask(&mut self, key: &str, kind: ActionKind) -> String {
            self.commands();
            let card_id = {
                let app = self.app.borrow();
                let cards = &app.built.as_ref().unwrap().cards;
                let has = |c: &crate::build_ui::CardCtx| c.row_actions.contains_key(key);
                cards.iter().position(has).unwrap() as i32
            };
            let actions = self.ui.global::<Actions>();
            actions.invoke_action(key.into(), kind, 0.0, card_id);
            assert!(self.commands().is_empty(), "ran without asking");
            let question = self.ui.global::<Question>();
            assert!(question.get_open(), "no question");
            question.get_text().into()
        }

        fn answer(&mut self, yes: bool) -> Vec<String> {
            self.ui.global::<Actions>().invoke_answer(yes);
            assert!(!self.ui.global::<Question>().get_open());
            self.calls()
        }

        fn calls(&mut self) -> Vec<String> {
            let call = |c| match c {
                HaCommand::CallService(c) => Some(format!("{}.{}", c.domain, c.service)),
                _ => None,
            };
            self.commands().into_iter().filter_map(call).collect()
        }
    }

    #[test]
    fn a_confirmation_runs_the_action_only_on_yes() {
        let mut f = fixture(ASKING);
        for (key, kind, question) in [
            ("input_boolean.x", ActionKind::Toggle, "Toggle Row?"),
            ("icon", ActionKind::RowAction, "Toggle x?"),
        ] {
            assert_eq!(f.ask(key, kind), question);
            assert!(f.answer(false).is_empty());
            f.ask(key, kind);
            assert_eq!(f.answer(true), ["input_boolean.toggle"]);
            // Answered once: a second yes has nothing left to run.
            assert!(f.answer(true).is_empty());
        }
    }

    #[test]
    fn yes_is_away_from_the_finger_and_a_tap_beside_the_answers_is_no() {
        let mut f = fixture(ASKING);
        f.draw();
        // The first button is at the top: no is there, yes in the lower half.
        f.tap(500.0, 60.0);
        let question = f.ui.global::<Question>();
        assert!(question.get_open());
        assert_eq!(question.get_text(), "Really switch it?");
        assert!(f.calls().is_empty());
        f.draw();
        f.tap(500.0, 150.0);
        assert!(!f.ui.global::<Question>().get_open());
        assert!(f.calls().is_empty(), "no");
        f.tap(500.0, 60.0);
        f.draw();
        f.tap(500.0, 450.0);
        assert_eq!(f.calls(), ["input_boolean.toggle"]);
        f.tap(500.0, 60.0);
        f.draw();
        f.tap(20.0, 450.0);
        assert!(!f.ui.global::<Question>().get_open());
        assert!(f.calls().is_empty(), "beside the buttons");

        // Tapped low in the window: the other way round.
        f.ui.global::<LastTap>().set_y(500.0);
        let key = {
            let app = f.app.borrow();
            let cards = &app.built.as_ref().unwrap().cards;
            let mut taps = cards.iter().flat_map(|c| c.row_actions.iter());
            let garden = taps.find(|(_, t)| t.name.as_deref() == Some("Garden"));
            garden.unwrap().0.clone()
        };
        assert_eq!(
            f.ask(&key, ActionKind::RowAction),
            "Run script.water on Garden?"
        );
        f.draw();
        f.tap(500.0, 150.0);
        assert_eq!(f.calls(), ["script.water"]);
    }

    #[test]
    fn taps_on_a_tile_its_icon_and_glance_items() {
        let mut f = fixture(
            r#"
views:
  - type: panel
    cards:
      - type: vertical-stack
        cards:
          - type: tile
            entity: input_boolean.x
            tap_action: { action: perform-action, perform_action: script.water }
          - type: glance
            entities:
              - entity: input_boolean.x
                tap_action: { action: none }
              - entity: input_boolean.x
                tap_action: { action: perform-action, perform_action: script.water }
"#,
        );
        f.draw();
        f.calls();
        // Both cards are 172 px wide from x = 116; the tile is 64 px high.
        f.tap(230.0, 44.0);
        assert_eq!(f.calls(), ["script.water"], "the tile");
        f.tap(148.0, 44.0);
        assert_eq!(f.calls(), ["input_boolean.toggle"], "its icon");
        f.tap(164.0, 130.0);
        assert!(f.calls().is_empty(), "an item with no action");
        f.tap(240.0, 130.0);
        assert_eq!(f.calls(), ["script.water"], "an item with its own");
    }

    #[test]
    fn badges_follow_their_visibility() {
        let f = fixture(
            r#"
views:
  - badges:
      - entity: input_boolean.x
      - entity: person.kim
        visibility: [{ condition: state, entity: person.kim, state_not: [unknown, unavailable] }]
      - entity: sensor.ink
        visibility: [{ condition: numeric_state, entity: sensor.level, below: 15 }]
"#,
        );
        let badges = || -> Vec<String> {
            let view = f.ui.get_views().row_data(0).unwrap();
            view.badges.iter().map(|b| b.entity_id.into()).collect()
        };
        f.set_state("person.kim", "unknown", json!({}));
        f.set_state("sensor.ink", "black", json!({}));
        f.set_state("sensor.level", "30", json!({}));
        assert_eq!(badges(), ["input_boolean.x"]);
        f.set_state("person.kim", "home", json!({}));
        assert_eq!(badges(), ["input_boolean.x", "person.kim"]);
        f.set_state("sensor.level", "14", json!({}));
        assert_eq!(badges(), ["input_boolean.x", "person.kim", "sensor.ink"]);
        f.set_state("person.kim", "unavailable", json!({}));
        assert_eq!(badges(), ["input_boolean.x", "sensor.ink"]);
        // Home Assistant only sends the entities asked for.
        let ids = f.app.borrow().dashboard.as_ref().unwrap().entity_ids();
        assert!(ids.contains("sensor.level"), "{ids:?}");
    }

    #[test]
    fn tiles_features_and_badges_take_their_color() {
        let f = fixture(
            r##"
views:
  - badges:
      - { entity: input_boolean.x, color: "#010203" }
      - sensor.t
    cards:
      - type: tile
        entity: input_boolean.x
        color: teal
        features: [{ type: toggle }]
      - type: tile
        entity: cover.y
        features: [{ type: cover-position }]
      - type: tile
        entity: light.z
"##,
        );
        let hex = |c: slint::Color| format!("{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
        let badges = || -> Vec<String> {
            let view = f.ui.get_views().row_data(0).unwrap();
            view.badges.iter().map(|b| hex(b.tint)).collect()
        };
        // The icon, then the features.
        let tile = |entity: &str| -> Vec<String> {
            let view = f.ui.get_views().row_data(0).unwrap();
            let cards = view.rows.iter().flat_map(|r| {
                let columns: Vec<_> = r.sections.iter().collect();
                columns.into_iter().flat_map(|c| {
                    let rows: Vec<_> = c.rows.iter().collect();
                    rows.into_iter()
                        .flat_map(|r| r.cards.iter().collect::<Vec<_>>())
                })
            });
            let leaf = cards
                .map(|c| c.leaf)
                .find(|l| l.rows.row_data(0).is_some_and(|r| r.entity_id == entity))
                .unwrap();
            let icon = leaf.rows.row_data(0).unwrap().tint;
            let features = leaf.features.iter().map(|f| f.tint);
            std::iter::once(icon).chain(features).map(hex).collect()
        };
        f.set_state("sensor.t", "21", json!({}));
        f.set_state("cover.y", "closed", json!({ "current_position": 0 }));
        assert_eq!(badges(), ["9e9e9e", "009ac7"]);
        assert_eq!(tile("input_boolean.x"), ["9e9e9e", "9e9e9e"]);
        assert_eq!(tile("cover.y"), ["9e9e9e", "2196f3"]);
        f.set_state("input_boolean.x", "on", json!({}));
        f.set_state("light.z", "on", json!({ "rgb_color": [255, 0, 0] }));
        assert_eq!(badges(), ["010203", "009ac7"]);
        assert_eq!(tile("input_boolean.x"), ["009688", "009688"]);
        assert_eq!(tile("light.z"), ["ff0000"]);
        assert!(hada_core::state::KEPT_ATTRIBUTES.contains(&"rgb_color"));
    }

    #[test]
    fn cover_buttons_share_the_width_of_their_tile() {
        let mut f = fixture(
            r#"
views:
  - type: sections
    max_columns: 2
    sections:
      - cards:
          - type: tile
            entity: cover.y
            features: [{ type: cover-open-close }]
"#,
        );
        f.set_state("cover.y", "open", json!({ "supported_features": 15 }));
        f.draw();
        f.calls();
        // Half a section: the tile's content is 193 px wide from x = 128.
        for x in [158.0, 224.0, 270.0, 315.0] {
            f.tap(x, 96.0);
        }
        assert_eq!(
            f.calls(),
            [
                "cover.open_cover",
                "cover.stop_cover",
                "cover.close_cover",
                "cover.close_cover"
            ]
        );
    }

    #[test]
    fn heading_badges_follow_their_options() {
        let f = fixture(
            r##"
views:
  - cards:
      - type: heading
        heading: Room
        badges:
          - entity: input_boolean.x
          - { entity: input_boolean.x, color: state, show_state: false }
          - { entity: input_boolean.x, color: teal, show_icon: false }
          - entity: sensor.t
            name: Outside
            icon: mdi:abacus
            state_content: [name, state]
            visibility: [{ condition: numeric_state, entity: sensor.limit, above: 5 }]
"##,
        );
        // Icon shown, text, colour (none: that of the text).
        let badges = || -> Vec<(bool, String, String)> {
            let view = f.ui.get_views().row_data(0).unwrap();
            let columns = view.rows.row_data(0).unwrap().sections;
            let cards = columns.row_data(0).unwrap().rows.row_data(0).unwrap().cards;
            let rows = cards.row_data(0).unwrap().leaf.rows;
            let hex = |c: slint::Color| match c.alpha() {
                0 => "-".to_string(),
                _ => format!("{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()),
            };
            rows.iter()
                .skip(1)
                .map(|r| (!r.glyph.is_empty(), r.state_text.into(), hex(r.tint)))
                .collect()
        };
        let want = |rows: &[(bool, &str, &str)]| -> Vec<(bool, String, String)> {
            rows.iter()
                .map(|(icon, text, color)| (*icon, text.to_string(), color.to_string()))
                .collect()
        };
        f.set_state("sensor.t", "21", json!({}));
        f.set_state("sensor.limit", "3", json!({}));
        let off = [(true, "Off", "-"), (true, "", "-"), (false, "Off", "-")];
        assert_eq!(badges(), want(&off));
        f.set_state("input_boolean.x", "on", json!({}));
        f.set_state("sensor.limit", "9", json!({}));
        let on = [
            (true, "On", "-"),
            (true, "", "ffc107"),
            (false, "On", "009688"),
            (true, "Outside · 21", "-"),
        ];
        assert_eq!(badges(), want(&on));
        let ids = f.app.borrow().dashboard.as_ref().unwrap().entity_ids();
        assert!(ids.contains("sensor.limit"), "{ids:?}");
    }

    /// A tile of 6 columns with one feature: its row is 193 px wide from
    /// (128, 96).
    fn one_feature(entity: &str, feature: &str) -> Fixture {
        fixture(&format!(
            r#"
views:
  - type: sections
    max_columns: 2
    sections:
      - cards:
          - type: tile
            entity: {entity}
            features: [{{ type: {feature} }}]
"#
        ))
    }

    /// The buttons of that feature, the current one in brackets.
    fn feature_buttons(f: &Fixture) -> Vec<String> {
        let view = f.ui.get_views().row_data(0).unwrap();
        let columns = view.rows.row_data(0).unwrap().sections;
        let cards = columns.row_data(0).unwrap().rows.row_data(0).unwrap().cards;
        let feature = cards
            .row_data(0)
            .unwrap()
            .leaf
            .features
            .row_data(0)
            .unwrap();
        if feature.kind == ControlKind::None {
            return Vec::new();
        }
        let buttons = [ControlKind::ModeButtons, ControlKind::PositionButtons];
        if !buttons.contains(&feature.kind) {
            return vec![format!("{:?}: {}", feature.kind, feature.label)];
        }
        let show = |b: ModeButton| match b.selected {
            true => format!("[{}]", b.value),
            false => b.value.to_string(),
        };
        feature.buttons.iter().map(show).collect()
    }

    #[test]
    fn fan_features() {
        let fan = |features: u32| {
            json!({ "supported_features": features, "direction": "forward", "oscillating": true,
                    "preset_mode": "eco", "preset_modes": ["auto", "eco"] })
        };
        let mut f = one_feature("fan.y", "fan-oscillate");
        f.set_state("fan.y", "on", fan(2));
        assert_eq!(feature_buttons(&f), ["no", "[yes]"]);
        f.draw();
        f.calls();
        f.tap(170.0, 96.0);
        assert_eq!(f.calls(), ["fan.oscillate"]);

        let mut f = one_feature("fan.y", "fan-direction");
        f.set_state("fan.y", "on", fan(4));
        assert_eq!(feature_buttons(&f), ["[forward]", "reverse"]);
        f.draw();
        f.calls();
        f.tap(280.0, 96.0);
        assert_eq!(f.calls(), ["fan.set_direction"]);

        let f = one_feature("fan.y", "fan-preset-modes");
        f.set_state("fan.y", "on", fan(8));
        assert_eq!(feature_buttons(&f), ["Select: Preset: eco"]);
        let f = one_feature(
            "fan.y",
            "fan-preset-modes, style: icons, preset_modes: [eco]",
        );
        f.set_state("fan.y", "on", fan(8));
        assert_eq!(feature_buttons(&f), ["[eco]"]);
        // Not offered by this fan.
        f.set_state("fan.y", "on", fan(1));
        assert!(feature_buttons(&f).is_empty());
    }

    #[test]
    fn cover_favourite_positions() {
        let cover = |features: u32| json!({ "supported_features": features, "current_position": 75, "current_tilt_position": 40 });
        let mut f = one_feature("cover.y", "cover-position-favorite");
        f.set_state("cover.y", "open", cover(15));
        assert_eq!(feature_buttons(&f), ["0", "25", "[75]", "100"], "HA's own");
        f.draw();
        f.calls();
        f.tap(300.0, 96.0);
        assert_eq!(f.calls(), ["cover.set_cover_position"]);
        let entries = json!({ "cover.y": { "options": { "cover": {
            "favorite_positions": [30, 75, 30, 140], "favorite_tilt_positions": [40] } } } });
        let favorites = hada_core::favorites::from_registry_entries(&entries);
        f.app
            .borrow_mut()
            .handle(HaEvent::EntityOptions(favorites.clone()));
        assert_eq!(feature_buttons(&f), ["30", "[75]", "100"]);
        f.set_state("cover.y", "open", cover(3));
        assert!(feature_buttons(&f).is_empty(), "cannot be positioned");

        let mut f = one_feature("cover.y", "cover-tilt-favorite");
        f.set_state("cover.y", "open", cover(128));
        f.app.borrow_mut().handle(HaEvent::EntityOptions(favorites));
        assert_eq!(feature_buttons(&f), ["[40]"]);
        f.draw();
        f.calls();
        f.tap(224.0, 96.0);
        assert_eq!(f.calls(), ["cover.set_cover_tilt_position"]);
        let ids = f
            .app
            .borrow()
            .dashboard
            .as_ref()
            .unwrap()
            .entities_with_options();
        assert_eq!(ids, ["cover.y"]);
    }

    /// Which of the feature's buttons can be tapped.
    fn enabled(f: &Fixture) -> Vec<bool> {
        let view = f.ui.get_views().row_data(0).unwrap();
        let columns = view.rows.row_data(0).unwrap().sections;
        let cards = columns.row_data(0).unwrap().rows.row_data(0).unwrap().cards;
        let feature = cards
            .row_data(0)
            .unwrap()
            .leaf
            .features
            .row_data(0)
            .unwrap();
        let buttons = feature.buttons.iter();
        buttons.map(|b| feature.available && !b.disabled).collect()
    }

    fn options(f: &Fixture, entries: Value) {
        let options = hada_core::favorites::from_registry_entries(&entries);
        f.app.borrow_mut().handle(HaEvent::EntityOptions(options));
    }

    #[test]
    fn lock_commands() {
        let mut f = one_feature("lock.y", "lock-commands");
        f.set_state("lock.y", "locked", json!({}));
        assert_eq!(feature_buttons(&f), ["lock", "unlock"]);
        assert_eq!(enabled(&f), [false, true]);
        f.draw();
        f.calls();
        f.tap(170.0, 96.0);
        assert!(f.calls().is_empty(), "locked already");
        f.tap(280.0, 96.0);
        assert_eq!(f.calls(), ["lock.unlock"]);
        f.set_state("lock.y", "unlocking", json!({}));
        assert_eq!(enabled(&f), [false, false]);
        f.set_state("lock.y", "unlocked", json!({ "assumed_state": true }));
        assert_eq!(enabled(&f), [true, true]);
        // hada cannot ask for a code: only with Home Assistant's default one.
        f.set_state("lock.y", "locked", json!({ "code_format": "^[0-9]+$" }));
        assert_eq!(enabled(&f), [false, false]);
        options(
            &f,
            json!({ "lock.y": { "options": { "lock": { "default_code": "0000" } } } }),
        );
        assert_eq!(enabled(&f), [false, true]);
    }

    #[test]
    fn opening_a_door_asks_first() {
        let mut f = one_feature("lock.y", "lock-open-door");
        f.set_state(
            "lock.y",
            "locked",
            json!({ "supported_features": 1, "friendly_name": "Front" }),
        );
        f.draw();
        f.calls();
        f.tap(224.0, 96.0);
        assert!(f.ui.global::<Question>().get_open());
        // A double tap answers no.
        f.tap(224.0, 96.0);
        assert!(!f.ui.global::<Question>().get_open());
        assert!(f.calls().is_empty(), "opened without an answer");
        f.tap(224.0, 96.0);
        assert_eq!(f.ui.global::<Question>().get_text(), "Open Front?");
        assert_eq!(f.answer(true), ["lock.open"]);
        f.set_state("lock.y", "locked", json!({}));
        assert!(feature_buttons(&f).is_empty(), "cannot open");
    }

    #[test]
    fn alarm_modes() {
        let mut f = one_feature("alarm_control_panel.y", "alarm-modes");
        let panel = json!({ "supported_features": 3 });
        f.set_state("alarm_control_panel.y", "armed_away", panel.clone());
        assert_eq!(
            feature_buttons(&f),
            ["disarmed", "[armed_away]", "armed_home"]
        );
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        f.tap(300.0, 96.0);
        assert_eq!(
            f.calls(),
            [
                "alarm_control_panel.alarm_disarm",
                "alarm_control_panel.alarm_arm_home"
            ]
        );
        f.set_state("alarm_control_panel.y", "arming", panel);
        assert_eq!(feature_buttons(&f), ["disarmed"]);
        let code = |arm: bool| json!({ "supported_features": 3, "code_format": "number", "code_arm_required": arm });
        f.set_state("alarm_control_panel.y", "disarmed", code(false));
        assert_eq!(enabled(&f), [false, true, true]);
        f.set_state("alarm_control_panel.y", "disarmed", code(true));
        assert_eq!(enabled(&f), [false, false, false]);
        options(
            &f,
            json!({ "alarm_control_panel.y":
            { "options": { "alarm_control_panel": { "default_code": "0000" } } } }),
        );
        assert_eq!(enabled(&f), [true, true, true]);
    }

    #[test]
    fn vacuum_commands() {
        let mut f = one_feature("vacuum.y", "vacuum-commands");
        // PAUSE, STOP, RETURN_HOME, LOCATE, STATE, START
        let robot = json!({ "supported_features": 4 + 8 + 16 + 512 + 4096 + 8192 });
        f.set_state("vacuum.y", "docked", robot.clone());
        assert_eq!(feature_buttons(&f), ["start", "stop", "return_to_base"]);
        assert_eq!(enabled(&f), [true, false, true]);
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        assert_eq!(f.calls(), ["vacuum.start"]);
        f.set_state("vacuum.y", "cleaning", robot.clone());
        assert_eq!(feature_buttons(&f), ["pause", "stop", "return_to_base"]);
        assert_eq!(enabled(&f), [true, true, true]);
        f.draw();
        f.tap(150.0, 96.0);
        f.tap(300.0, 96.0);
        assert_eq!(f.calls(), ["vacuum.pause", "vacuum.return_to_base"]);
        f.set_state("vacuum.y", "returning", robot);
        assert_eq!(enabled(&f), [true, true, false]);
        // Cleaning, but it cannot pause.
        f.set_state(
            "vacuum.y",
            "cleaning",
            json!({ "supported_features": 8192 }),
        );
        assert_eq!(feature_buttons(&f), ["start"]);
        assert_eq!(enabled(&f), [false]);
        // An old one, with a single service for both.
        f.set_state("vacuum.y", "off", json!({ "supported_features": 4 }));
        assert_eq!(feature_buttons(&f), ["start_pause"]);
    }

    #[test]
    fn vacuum_fan_speed() {
        let f = one_feature("vacuum.y", "vacuum-fan-speed");
        let speeds = |bits: u32| {
            json!({ "supported_features": bits, "fan_speed": "max",
                "fan_speed_list": ["quiet", "max"] })
        };
        f.set_state("vacuum.y", "docked", speeds(32));
        assert_eq!(feature_buttons(&f), ["Select: Fan speed: max"]);
        f.set_state("vacuum.y", "docked", speeds(0));
        assert!(feature_buttons(&f).is_empty());
        let set = Action::SetMode(ModeList::VacuumFanSpeed, "quiet".into());
        let call = EntityAction::new("vacuum.y", set)
            .to_service_call()
            .unwrap();
        assert_eq!(call.service, "set_fan_speed");
        assert_eq!(call.service_data["fan_speed"], "quiet");
    }

    #[test]
    fn lawn_mower_commands() {
        let mut f = one_feature("lawn_mower.y", "lawn-mower-commands");
        let mower = json!({ "supported_features": 15 });
        f.set_state("lawn_mower.y", "docked", mower.clone());
        assert_eq!(feature_buttons(&f), ["start_mowing", "stop", "dock"]);
        assert_eq!(enabled(&f), [true, false, false]);
        f.set_state("lawn_mower.y", "mowing", mower);
        assert_eq!(feature_buttons(&f), ["pause", "stop", "dock"]);
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        f.tap(300.0, 96.0);
        assert_eq!(f.calls(), ["lawn_mower.pause", "lawn_mower.dock"]);
        // It can pause, not start.
        f.set_state("lawn_mower.y", "paused", json!({ "supported_features": 2 }));
        assert_eq!(feature_buttons(&f), ["start_mowing"]);
        assert_eq!(enabled(&f), [false]);
    }

    #[test]
    fn valve_open_close() {
        let mut f = one_feature("valve.y", "valve-open-close");
        f.set_state("valve.y", "open", json!({ "supported_features": 11 }));
        assert_eq!(feature_buttons(&f), ["close_valve", "[open_valve]"]);
        f.draw();
        f.calls();
        f.tap(170.0, 96.0);
        assert_eq!(f.calls(), ["valve.close_valve"]);
        f.set_state("valve.y", "closed", json!({ "supported_features": 11 }));
        assert_eq!(feature_buttons(&f), ["[close_valve]", "open_valve"]);
        // Its state is a guess: also a stop button, as in HA.
        let guess = json!({ "supported_features": 11, "assumed_state": true });
        f.set_state("valve.y", "open", guess);
        assert_eq!(
            feature_buttons(&f),
            ["close_valve", "stop_valve", "[open_valve]"]
        );
        f.set_state("valve.y", "open", json!({ "supported_features": 4 }));
        assert!(feature_buttons(&f).is_empty(), "neither opens nor closes");
    }

    #[test]
    fn valve_positions() {
        let valve = |bits: u32| json!({ "supported_features": bits, "current_position": 25 });
        let mut f = one_feature("valve.y", "valve-position-favorite");
        f.set_state("valve.y", "open", valve(4));
        assert_eq!(feature_buttons(&f), ["0", "[25]", "75", "100"]);
        f.draw();
        f.calls();
        f.tap(300.0, 96.0);
        assert_eq!(f.calls(), ["valve.set_valve_position"]);
        options(
            &f,
            json!({ "valve.y": { "options": { "valve": { "favorite_positions": [40] } } } }),
        );
        assert_eq!(feature_buttons(&f), ["40"]);

        let mut f = one_feature("valve.y", "valve-position");
        f.set_state("valve.y", "open", valve(4));
        assert_eq!(feature_buttons(&f), ["Slider: "]);
        f.draw();
        f.calls();
        f.tap(224.0, 96.0);
        assert_eq!(f.calls(), ["valve.set_valve_position"]);
        f.set_state("valve.y", "open", valve(3));
        assert!(feature_buttons(&f).is_empty(), "cannot be positioned");
    }

    #[test]
    fn water_heater_modes() {
        let mut f = one_feature("water_heater.y", "water-heater-operation-modes");
        let heater = json!({ "operation_list": ["eco", "off", "electric"] });
        f.set_state("water_heater.y", "eco", heater);
        assert_eq!(
            feature_buttons(&f),
            ["off", "[eco]", "electric"],
            "HA's order"
        );
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        assert_eq!(f.calls(), ["water_heater.set_operation_mode"]);
    }

    #[test]
    fn humidifier_features() {
        let mut f = one_feature("humidifier.y", "humidifier-toggle");
        f.set_state("humidifier.y", "off", json!({}));
        assert_eq!(feature_buttons(&f), ["[off]", "on"]);
        f.draw();
        f.calls();
        f.tap(280.0, 96.0);
        assert_eq!(f.calls(), ["humidifier.turn_on"]);
        assert_eq!(
            feature_buttons(&f),
            ["[off]", "on"],
            "not before HA says so"
        );
        f.set_state("humidifier.y", "on", json!({}));
        f.tap(170.0, 96.0);
        assert_eq!(f.calls(), ["humidifier.turn_off"]);

        let f = one_feature("humidifier.y", "humidifier-modes");
        let modes = |bits: u32| json!({ "supported_features": bits, "mode": "eco", "available_modes": ["eco", "sleep"] });
        f.set_state("humidifier.y", "on", modes(1));
        assert_eq!(feature_buttons(&f), ["Select: Mode: eco"]);
        f.set_state("humidifier.y", "on", modes(0));
        assert!(feature_buttons(&f).is_empty());
        let set = Action::SetMode(ModeList::HumidifierMode, "sleep".into());
        let call = EntityAction::new("humidifier.y", set)
            .to_service_call()
            .unwrap();
        assert_eq!(
            (call.service.as_str(), &call.service_data["mode"]),
            ("set_mode", &json!("sleep"))
        );
    }

    #[test]
    fn timer_actions() {
        let mut f = one_feature("timer.y", "timer-actions");
        f.set_state("timer.y", "idle", json!({}));
        assert_eq!(feature_buttons(&f), ["start", "pause", "cancel"]);
        assert_eq!(enabled(&f), [true, false, false]);
        f.set_state("timer.y", "active", json!({}));
        assert_eq!(feature_buttons(&f), ["restart", "pause", "cancel"]);
        f.draw();
        f.calls();
        for x in [150.0, 224.0, 300.0] {
            f.tap(x, 96.0);
        }
        assert_eq!(f.calls(), ["timer.start", "timer.pause", "timer.cancel"]);
        f.set_state("timer.y", "paused", json!({}));
        assert_eq!(enabled(&f), [true, false, true]);
    }

    #[test]
    fn timer_presets() {
        let mut f = one_feature("timer.y", "timer-presets");
        f.set_state("timer.y", "idle", json!({}));
        assert!(feature_buttons(&f).is_empty(), "none set in Home Assistant");
        let entries = json!({ "timer.y": { "options": { "timer": {
            "presets": [300, 90.7, 0, 300, 3600] } } } });
        options(&f, entries.clone());
        assert_eq!(feature_buttons(&f), ["300", "90", "3600"]);
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        let started = f.commands().into_iter().find_map(|c| match c {
            HaCommand::CallService(c) => Some(c),
            _ => None,
        });
        let started = started.unwrap();
        assert_eq!(
            (started.service.as_str(), &started.service_data["duration"]),
            ("start", &json!(300))
        );

        let f = one_feature("timer.y", "timer-presets, style: dropdown");
        f.set_state("timer.y", "idle", json!({}));
        assert!(feature_buttons(&f).is_empty());
        options(&f, entries);
        assert_eq!(feature_buttons(&f), ["Select: Presets"]);
        f.draw();
        f.tap(224.0, 96.0);
        let labels: Vec<_> = f.ui.global::<Picker>().get_options().iter().collect();
        assert_eq!(labels, ["5:00", "1:30", "1:00:00"]);
    }

    #[test]
    fn counter_actions() {
        let mut f = one_feature("counter.y", "counter-actions");
        f.set_state("counter.y", "3", json!({ "minimum": 0, "maximum": 3 }));
        assert_eq!(feature_buttons(&f), ["decrement", "reset", "increment"]);
        assert_eq!(enabled(&f), [true, true, false]);
        f.draw();
        f.calls();
        f.tap(150.0, 96.0);
        f.tap(224.0, 96.0);
        assert_eq!(f.calls(), ["counter.decrement", "counter.reset"]);
        f.set_state("counter.y", "0", json!({ "minimum": 0, "maximum": null }));
        assert_eq!(enabled(&f), [false, true, true]);
    }

    /// The first feature of the first tile.
    fn first_feature(f: &Fixture) -> Option<crate::FeatureData> {
        let view = f.ui.get_views().row_data(0)?;
        let columns = view.rows.row_data(0)?.sections;
        let cards = columns.row_data(0)?.rows.row_data(0)?.cards;
        let features = cards.row_data(0)?.leaf.features;
        features.row_data(0)
    }

    #[test]
    fn bar_gauge() {
        let bar = |options: &str, state: &str, attrs: Value| {
            let f = one_feature("sensor.y", &format!("bar-gauge{options}"));
            f.set_state("sensor.y", state, attrs);
            let feature = first_feature(&f).expect("no bar");
            let c = feature.tint;
            let color = format!("{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
            (feature.kind == ControlKind::BarGauge).then_some((feature.value, color))
        };
        let ppm = json!({ "unit_of_measurement": "ppm" });
        let plain = bar("", "40", ppm.clone()).unwrap();
        assert_eq!(plain.0, 0.4);
        assert_eq!(bar("", "140", ppm.clone()).unwrap().0, 1.0);
        assert_eq!(
            bar(", min: 400, max: 2000", "800", ppm.clone()).unwrap().0,
            0.25
        );
        let levels = ", severity: { green: 0, yellow: 50, red: 80 }";
        let color = |options: &str, state: &str| bar(options, state, ppm.clone()).unwrap().1;
        assert_eq!(color(levels, "10"), "43a047");
        assert_eq!(color(levels, "50"), "ffa600");
        assert_eq!(color(levels, "99"), "db4437");
        let segments = ", segments: [{ from: 30, color: '#112233' }, { from: 60, color: teal }]";
        assert_eq!(color(segments, "45"), "112233");
        assert_eq!(color(segments, "60"), "009688");
        assert_eq!(
            color(segments, "10"),
            plain.1,
            "below all: the tile's colour"
        );
        assert_eq!(bar("", "unavailable", ppm.clone()), None);
        assert_eq!(bar("", "40", json!({})), None, "not a number");
        assert_eq!(bar(", min: 5, max: 5", "5", ppm.clone()), None);
    }

    #[test]
    fn a_markdown_card_without_text_is_hidden() {
        let f = fixture(
            r#"
views:
  - type: sections
    sections:
      - cards:
          - { type: markdown, content: "{{ a }}", show_empty: false, text_only: true }
          - { type: markdown, content: "**b** and `c`" }
"#,
        );
        let cards = || -> Vec<LeafCard> {
            let view = f.ui.get_views().row_data(0).unwrap();
            let columns = view.rows.row_data(0).unwrap().sections;
            let rows = columns.row_data(0).unwrap().rows;
            let cards = rows.iter().flat_map(|r| r.cards.iter().collect::<Vec<_>>());
            cards.map(|c| c.leaf).collect()
        };
        let rendered = |text: &str| {
            let template = {
                let app = f.app.borrow();
                let all = app.dashboard.as_ref().unwrap().templates();
                all.into_iter().next().unwrap()
            };
            f.app.borrow_mut().handle(HaEvent::Template {
                template,
                result: Ok(text.into()),
            })
        };
        rendered("# Hello");
        assert_eq!(cards().len(), 2);
        assert!(cards()[0].text_only && !cards()[1].text_only);
        let line = cards()[0].rows.row_data(0).unwrap().markdown;
        assert!(line.size > 20.0, "a heading");
        rendered("");
        assert_eq!(cards().len(), 1);
        rendered("back");
        assert_eq!(cards().len(), 2);
        assert_eq!(cards()[0].rows.row_count(), 1);
    }

    #[test]
    fn area_controls() {
        let mut f = fixture(
            r#"
views:
  - type: sections
    sections:
      - cards:
          - type: area
            area: den
            exclude_entities: [light.night]
            features: [{ type: area-controls, controls: [light, cover-blind, { entity_id: switch.pump }] }]
"#,
        );
        f.app
            .borrow_mut()
            .handle(HaEvent::Areas(vec![hada_core::area::Area {
                id: "den".into(),
                name: "Den".into(),
                entities: ["cover.b", "light.a", "light.b", "light.night", "switch.s"]
                    .map(str::to_string)
                    .to_vec(),
                ..Default::default()
            }]));
        f.set_state("light.a", "off", json!({}));
        f.set_state("light.b", "on", json!({}));
        f.set_state("cover.b", "closed", json!({ "device_class": "blind" }));
        f.set_state("switch.pump", "off", json!({}));
        let area_leaf = |f: &Fixture| {
            let view = f.ui.get_views().row_data(0).unwrap();
            let columns = view.rows.row_data(0).unwrap().sections;
            let cards = columns.row_data(0).unwrap().rows.row_data(0).unwrap().cards;
            cards.row_data(0).unwrap().leaf
        };
        let on = |f: &Fixture| -> Vec<bool> {
            let rows = area_leaf(f).rows;
            rows.iter().skip(1).map(|r| r.active).collect()
        };
        assert_eq!(on(&f), [true, false, false]);
        let mut tap = |i: usize| {
            let id = area_leaf(&f).rows.row_data(1 + i).unwrap().entity_id;
            f.app
                .borrow_mut()
                .on_action(&id, ActionKind::Toggle, 0.0, area_leaf(&f).card_id);
            let Some(HaCommand::CallService(call)) = f.commands().pop() else {
                panic!("no call");
            };
            let target = call.target.unwrap()["entity_id"].to_string();
            (format!("{}.{}", call.domain, call.service), target)
        };
        assert_eq!(
            tap(0),
            ("light.turn_off".into(), r#"["light.a","light.b"]"#.into())
        );
        assert_eq!(tap(1).0, "cover.open_cover");
        assert!(tap(2).1.contains("switch.pump"));
        assert_eq!(on(&f), [true, false, false], "not before HA says so");
        f.set_state("light.b", "off", json!({}));
        f.set_state("cover.b", "opening", json!({ "device_class": "blind" }));
        assert_eq!(on(&f), [false, true, false]);
    }

    #[test]
    fn forecast_tiles() {
        use hada_core::weather::ForecastType::{Daily, Hourly};
        let day = 86_400.0;
        let now = hada_core::timefmt::now_unix();
        let iso = |t: f64| {
            let w = hada_core::timefmt::WallClock::from_unix(t, 0);
            format!(
                "{}-{:02}-{:02}T{:02}:00:00Z",
                w.year, w.month, w.day, w.hour
            )
        };
        let send = |f: &Fixture, wanted, forecast_type, step: f64| {
            let items: Vec<_> = (0..5)
                .map(|i| json!({ "datetime": iso(now + step * f64::from(i)), "temperature": 10 + i, "templow": i, "precipitation": i }))
                .collect();
            f.app.borrow_mut().handle(HaEvent::Forecast {
                entity_id: "weather.home".into(),
                wanted,
                forecast_type,
                items: hada_core::weather::parse_forecast(&json!(items)),
            });
        };
        let attrs = json!({ "supported_features": 3, "temperature": 9 });
        let f = one_feature("weather.home", "temperature-forecast, days_to_show: 4");
        f.set_state("weather.home", "sunny", attrs.clone());
        assert_eq!(first_feature(&f).unwrap().kind, ControlKind::Forecast);
        send(&f, None, Daily, day);
        let plot = first_feature(&f).unwrap().forecast;
        assert_eq!((plot.bars.row_count(), plot.labels.row_count()), (4, 4));
        // A state keeps the drawing; another type's forecast is not for it.
        f.set_state("weather.home", "cloudy", attrs.clone());
        send(&f, Some(Hourly), Hourly, 3600.0);
        assert_eq!(first_feature(&f).unwrap().forecast.bars.row_count(), 4);

        let hourly = "temperature-forecast, forecast_type: hourly, show_labels: false";
        let f = one_feature("weather.home", hourly);
        f.set_state("weather.home", "sunny", attrs.clone());
        send(&f, Some(Hourly), Hourly, 3600.0);
        let feature = first_feature(&f).unwrap();
        assert!(feature.line.starts_with('M'), "{}", feature.line);
        assert_eq!(feature.forecast.labels.row_count(), 0);

        let f = one_feature("weather.home", "precipitation-forecast");
        f.set_state("weather.home", "sunny", attrs);
        send(&f, None, Daily, day);
        let bars = first_feature(&f).unwrap().forecast.bars;
        let dots: Vec<bool> = bars.iter().map(|b| b.dot).collect();
        assert_eq!(dots, [true, false, false, false, false]);
        // Without forecasts there is no feature.
        f.set_state("weather.home", "sunny", json!({}));
        assert_eq!(first_feature(&f).unwrap().kind, ControlKind::None);
    }

    #[test]
    fn trend_graph() {
        let f = one_feature("sensor.y", "trend-graph, hours_to_show: 12");
        let wanted = f
            .app
            .borrow()
            .dashboard
            .as_ref()
            .unwrap()
            .history_entities();
        assert_eq!(wanted.get("sensor.y"), Some(&12));
        f.set_state("sensor.y", "21", json!({ "unit_of_measurement": "°C" }));
        let feature = first_feature(&f).expect("no graph");
        assert_eq!(feature.kind, ControlKind::TrendGraph);
        let now = hada_core::timefmt::now_unix();
        let points = (0..50).map(|i| (now - 600.0 * f64::from(50 - i), (i % 9).to_string()));
        let series = [("sensor.y".to_string(), points.collect())];
        let before = feature.line;
        f.app.borrow_mut().handle(HaEvent::History {
            series: series.into_iter().collect(),
        });
        let line = first_feature(&f).unwrap().line;
        assert!(line.len() > before.len() && line.starts_with('M'), "{line}");
        // A sensor of words has no graph.
        f.set_state("sensor.y", "windy", json!({}));
        assert_eq!(first_feature(&f).unwrap().kind, ControlKind::None);
    }

    #[test]
    fn a_tap_on_the_status_chip_refreshes_the_dashboard_when_connected() {
        let mut f = fixture(PANEL);
        refresh_on_status_tap(&f.ui);
        assert_eq!(f.refreshes_on_status_tap(), 0, "not connected yet");
        f.app.borrow_mut().handle(HaEvent::Connected {
            ha_version: "2026.12.4".into(),
        });
        assert_eq!(f.refreshes_on_status_tap(), 1);
    }

    #[test]
    fn a_filtered_wall_plays_the_cover_shown() {
        let mut f = fixture(DASHBOARD);
        f.search_b();
        assert_eq!(f.names(0), ["Beta", "Bravo"]);
        assert_eq!(f.tiles(1).len(), 2, "the other wall is not filtered");
        assert_eq!(f.leaf(0).subtitle, "2 / 3");
        assert_eq!(f.play(0, 0), published("a", "a2"));
        assert_eq!(f.play(0, 1), published("a", "a3"));
    }

    #[test]
    fn a_cover_lands_on_its_own_tile() {
        let mut f = fixture(DASHBOARD);
        f.search_b();
        let image = Artwork {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        };
        let url = cover_url("a3");
        f.app.borrow_mut().set_cover(url.clone(), Some(image));
        assert_eq!(f.with_cover(0), [1]);
        f.search(0, WallSearchAction::Close, "");
        assert_eq!(f.names(0), ["Alpha", "Beta", "Bravo"]);
        assert_eq!(f.with_cover(0), [2]);
        let asked = f
            .commands()
            .iter()
            .filter(|c| matches!(c, HaCommand::FetchCover { url: u, .. } if *u == url))
            .count();
        assert_eq!(asked, 1);
    }

    #[test]
    fn the_ring_follows_the_item() {
        let f = fixture(DASHBOARD);
        f.search_b();
        f.set_state("sensor.np", "Song", json!({ "source_id": "a3" }));
        assert_eq!(f.current(0), [1]);
    }

    #[test]
    fn a_new_list_keeps_the_search() {
        let mut f = fixture(DASHBOARD);
        f.search_b();
        f.set_items("sensor.a", &[("a1", "Alpha"), ("a4", "Blue")]);
        assert_eq!(f.names(0), ["Blue"]);
        assert_eq!(f.play(0, 0), published("a", "a4"));
    }

    #[test]
    fn a_rebuild_keeps_the_search() {
        let f = fixture(DASHBOARD);
        f.search_b();
        let before = f.card_id(0);
        f.set_state("input_boolean.x", "on", json!({}));
        assert_ne!(f.card_id(0), before, "the dashboard is not rebuilt");
        assert_eq!(f.names(0), ["Beta", "Bravo"]);
        assert!(f.leaf(0).search_open);
        assert!(!f.leaf(1).search_open);
        assert!(
            f.app.borrow().wall_timer.running(),
            "the search still resets"
        );
    }

    #[test]
    fn reset_shows_the_whole_wall() {
        let f = fixture(DASHBOARD);
        f.search_b();
        f.app.borrow_mut().reset_wall_searches();
        assert_eq!(f.tiles(0).len(), 3);
        assert!(!f.leaf(0).search_open);
        assert_eq!(f.leaf(0).subtitle, "3");
    }

    #[test]
    fn no_box_without_filter_or_items() {
        let f = fixture(&DASHBOARD.replace("topic: a", "filter: false"));
        assert!(!f.leaf(0).can_search);
        assert!(f.leaf(1).can_search);
        f.set_items("sensor.p", &[]);
        assert!(!f.leaf(1).can_search);
    }

    #[test]
    fn a_cover_found_far_down_is_fetched() {
        let mut f = fixture(DASHBOARD);
        let ids: Vec<String> = (0..100).map(|i| format!("n{i}")).collect();
        let mut items: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "Name")).collect();
        items.push(("z", "Zed"));
        f.set_items("sensor.a", &items);
        // Scrolled down, to positions the filtered wall does not have.
        let card_id = f.card_id(0);
        f.app.borrow_mut().wall_visible(card_id, 40, 50);
        f.commands();
        f.search(0, WallSearchAction::Open, "");
        f.search(0, WallSearchAction::Key, "Z");
        f.app.borrow_mut().wall_visible(card_id, 0, 0);
        let asked = f.commands();
        assert!(
            matches!(&asked[..], [HaCommand::FetchCover { url, .. }] if *url == cover_url("z")),
            "{asked:?}"
        );
    }

    #[test]
    fn only_a_scroll_restarts_the_reset() {
        let f = fixture(DASHBOARD);
        // Whether a report of the first wall's range starts the stopped timer again.
        let restarts = |first, last| {
            let card_id = f.card_id(0);
            let mut app = f.app.borrow_mut();
            app.wall_timer.stop();
            app.wall_visible(card_id, first, last);
            app.wall_timer.running()
        };
        restarts(0, 1);
        assert!(!restarts(0, 2), "no search is open");
        f.search_b();
        assert!(restarts(0, 1), "a scroll");
        assert!(!restarts(0, 1), "the same range again");
        f.set_state("input_boolean.x", "on", json!({}));
        assert!(!restarts(0, 0), "the first report after a rebuild");
        assert!(restarts(0, 1), "a scroll after the rebuild");
    }

    #[test]
    fn a_drawn_rebuild_does_not_restart_the_reset() {
        let f = fixture(DASHBOARD);
        let visible = || f.app.borrow().built.as_ref().unwrap().walls[0].visible;
        f.draw();
        f.search_b();
        f.draw();
        f.app.borrow().wall_timer.stop();
        f.set_state("input_boolean.x", "on", json!({}));
        assert_eq!(visible(), None);
        f.draw();
        assert!(visible().is_some(), "the card has not reported");
        assert!(!f.app.borrow().wall_timer.running());
    }

    #[test]
    fn a_search_nobody_can_see_is_ignored() {
        let f = fixture(&DASHBOARD.replace("topic: a", "filter: false"));
        f.search_b();
        f.app
            .borrow_mut()
            .wall_search(-1, WallSearchAction::Open, "");
        assert_eq!(f.tiles(0).len(), 3);
        assert!(!f.leaf(0).search_open);
        assert!(!f.app.borrow().wall_timer.running());
    }

    #[test]
    fn taps_open_type_erase_and_close() {
        let f = fixture(PANEL);
        f.draw();
        f.tap_keys("B");
        assert!(!f.leaf(0).search_open, "a key without its pad");
        f.tap_box();
        assert!(f.leaf(0).search_open);
        f.draw();
        f.tap_keys("B");
        assert_eq!(f.names(0), ["Beta", "Bravo"]);
        f.draw();
        f.tap_keys("Z");
        assert_eq!(f.leaf(0).search_text, "B", "a dimmed key");
        f.tap_keys("R");
        assert_eq!(f.names(0), ["Bravo"]);
        f.draw();
        f.tap_erase();
        assert_eq!(f.leaf(0).search_text, "B");
        f.draw();
        f.tap_close();
        assert!(!f.leaf(0).search_open);
        assert_eq!(f.names(0), ["Alpha", "Beta", "Bravo"]);
        f.draw();
        f.tap_close();
        assert!(
            f.leaf(0).search_open,
            "the closed box opens over its full width"
        );
    }

    #[test]
    fn quick_taps_are_all_typed() {
        // Each tap replaces the keys; the next ones come before they are drawn.
        let f = fixture(PANEL);
        f.draw();
        f.tap_box();
        f.tap_keys("BRAVO");
        assert_eq!(f.leaf(0).search_text, "BRAVO");
        f.tap_erase();
        f.tap_erase();
        assert_eq!(f.leaf(0).search_text, "BRA");
    }

    #[test]
    fn an_emptied_wall_has_no_pad() {
        let f = fixture(PANEL);
        f.draw();
        f.tap_box();
        f.set_items("sensor.a", &[]);
        assert!(f.leaf(0).search_open);
        f.draw();
        f.tap_close();
        assert!(
            f.leaf(0).search_open,
            "a button of an undrawn box was tapped"
        );
        // The covers come back under the open pad.
        f.set_items("sensor.a", &[("a1", "Alpha")]);
        f.draw();
        f.tap_keys("A");
        assert_eq!(f.leaf(0).search_text, "A");
    }

    /// `count` albums called "Name", then `zeds` called "Zed".
    fn set_long_wall(f: &Fixture, count: usize, zeds: usize) {
        let ids: Vec<String> = (0..count + zeds).map(|i| format!("n{i}")).collect();
        let name = |i| if i < count { "Name" } else { "Zed" };
        let items: Vec<(&str, &str)> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), name(i)))
            .collect();
        f.set_items("sensor.a", &items);
    }

    /// `scroll-y` at the end of `PANEL`, with this many rows of covers and of keys.
    fn panel_end(rows: usize, key_rows: usize) -> f32 {
        let pad = if key_rows > 0 { key_rows * 54 + 8 } else { 0 };
        // View padding, card padding, title, box, pad, covers: 209 px a row, less a gap.
        let content = 2 * 12 + 2 * 12 + 48 + 58 + pad + rows * 209 - 10;
        600.0 - content as f32
    }

    #[test]
    fn a_shorter_view_scrolls_back_to_its_end() {
        let f = fixture(PANEL);
        // 60 covers, 6 to a row; 20 of them are found.
        set_long_wall(&f, 40, 20);
        f.draw();
        f.search(0, WallSearchAction::Open, "");
        f.draw();
        let near = |y: f32| (f.ui.get_scroll_y() - y).abs() < 1.0;
        scroll_to(&f.ui, panel_end(10, 2));
        f.draw();
        assert!(near(panel_end(10, 2)), "{}", f.ui.get_scroll_y());
        f.search(0, WallSearchAction::Key, "Z");
        f.draw();
        assert!(near(panel_end(4, 2)), "{}", f.ui.get_scroll_y());
        f.app.borrow_mut().reset_wall_searches();
        f.draw();
        scroll_to(&f.ui, -9999.0);
        f.draw();
        assert!(near(panel_end(10, 0)), "{}", f.ui.get_scroll_y());
    }

    #[test]
    fn a_view_shorter_than_the_window_stays_at_the_top() {
        let f = fixture(PANEL);
        set_long_wall(&f, 60, 1);
        f.draw();
        scroll_to(&f.ui, -60.0);
        f.draw();
        f.search(0, WallSearchAction::Open, "");
        f.search(0, WallSearchAction::Key, "Z");
        f.draw();
        f.search(0, WallSearchAction::Close, "");
        set_long_wall(&f, 0, 1);
        f.draw();
        assert_eq!(f.ui.get_scroll_y(), 0.0);
        f.draw();
        assert_eq!(f.ui.get_scroll_y(), 0.0);
    }

    const SUBVIEWS: &str = r#"
views:
  - title: Hidden
    path: hidden
    subview: true
  - title: Home
    path: home
    cards:
      - type: button
        name: More
        tap_action: { action: navigate, navigation_path: /lovelace/lamps }
      - type: tile
        entity: sensor.a
        tap_action: { action: navigate, navigation_path: "/lovelace/garden#top" }
      - type: button
        name: Sure
        tap_action: { action: navigate, navigation_path: garden, confirmation: true }
      - type: entities
        entities:
          - entity: input_boolean.x
            tap_action: { action: navigate, navigation_path: garden }
      - type: button
        name: Elsewhere
        tap_action: { action: navigate, navigation_path: /other/lamps }
  - title: Lamps
    path: lamps
    subview: true
    cards:
      - type: button
        name: One
        tap_action: { action: navigate, navigation_path: lamp }
  - title: Garden
    path: garden
  - title: Lamp
    path: lamp
    subview: true
  - title: Cellar
    path: cellar
    subview: true
    back_path: /lovelace/garden
"#;

    impl Fixture {
        fn view(&self) -> String {
            let view = self
                .ui
                .get_views()
                .row_data(self.ui.get_current_view() as usize);
            view.unwrap().path.into()
        }

        /// Tap the action named so, or else the one of this entity.
        fn follow(&self, name: &str) {
            let (card, key) = {
                let app = self.app.borrow();
                let cards = &app.built.as_ref().unwrap().cards;
                let is = |t: &TapAction| {
                    t.name.as_deref() == Some(name) || t.entity.as_deref() == Some(name)
                };
                let mut keys = cards.iter().enumerate().flat_map(|(i, c)| {
                    let of_card = c.row_actions.iter().filter(|(_, t)| is(t));
                    of_card.map(move |(k, _)| (i as i32, k.clone()))
                });
                keys.next().unwrap()
            };
            let actions = self.ui.global::<Actions>();
            actions.invoke_action(key.into(), ActionKind::RowAction, 0.0, card);
        }
    }

    #[test]
    fn navigate_opens_a_view() {
        let mut f = fixture(SUBVIEWS);
        assert_eq!(f.view(), "home", "the first view that is no subview");
        f.follow("sensor.a");
        assert_eq!(f.view(), "garden");
        f.ui.set_current_view(1);
        f.follow("input_boolean.x");
        assert_eq!(f.view(), "garden");
        f.ui.set_current_view(1);
        f.follow("Sure");
        assert_eq!(f.view(), "home", "asks first");
        assert_eq!(f.ui.global::<Question>().get_text(), "Open Garden?");
        assert!(f.answer(false).is_empty());
        assert_eq!(f.view(), "home");
        f.follow("Sure");
        f.answer(true);
        assert_eq!(f.view(), "garden");
        // The view of that name on this dashboard is another one.
        f.ui.set_current_view(1);
        f.follow("Elsewhere");
        assert_eq!(f.view(), "home");
        assert!(f.calls().is_empty());
    }

    #[test]
    fn a_switch_whose_row_navigates_still_switches() {
        let mut f = fixture(SUBVIEWS);
        f.calls();
        let actions = f.ui.global::<Actions>();
        actions.invoke_action("input_boolean.x".into(), ActionKind::Toggle, 0.0, 3);
        assert_eq!(f.calls(), ["input_boolean.toggle"]);
        assert_eq!(f.view(), "home");
    }

    #[test]
    fn a_subview_goes_back_the_way_it_was_reached() {
        let f = fixture(SUBVIEWS);
        f.follow("More");
        assert_eq!(f.view(), "lamps");
        f.follow("One");
        assert_eq!(f.view(), "lamp");
        f.ui.invoke_back();
        assert_eq!(f.view(), "lamps");
        f.ui.invoke_back();
        assert_eq!(f.view(), "home");
        // Shown from the start: `back_path`, or else the first view.
        f.ui.set_current_view(5);
        f.ui.invoke_back();
        assert_eq!(f.view(), "garden");
        f.ui.set_current_view(2);
        f.ui.invoke_back();
        assert_eq!(f.view(), "home");
    }

    #[test]
    fn the_rail_has_no_subviews_and_on_one_only_the_way_back() {
        let f = fixture(SUBVIEWS);
        f.draw();
        // Tabs are 76 px apart: Home, then Garden.
        f.tap(52.0, 120.0);
        assert_eq!(f.view(), "garden");
        f.draw();
        f.tap(52.0, 200.0);
        assert_eq!(f.view(), "garden", "no third tab");
        f.tap(52.0, 44.0);
        assert_eq!(f.view(), "home");
        f.follow("More");
        f.draw();
        f.tap(52.0, 120.0);
        assert_eq!(f.view(), "lamps", "no tabs");
        f.tap(52.0, 44.0);
        assert_eq!(f.view(), "home");
    }

    #[test]
    fn each_view_keeps_its_own_scroll_position() {
        let wall = "{ type: custom:apple-music-wall-card, entity: sensor.a, topic: a }";
        let f = fixture(&format!(
            "
views:
  - cards: [{wall}]
  - cards: [{wall}]
  - cards: [{{ type: tile, entity: light.x }}]
"
        ));
        set_long_wall(&f, 300, 0);
        f.draw();
        // The tabs are 72 px tall with 4 px between them, from 8 px down the rail.
        let tap_tab = |i: usize| {
            f.tap(52.0, 8.0 + 76.0 * i as f32 + 36.0);
            f.draw();
        };
        let scroll_to = |y: f32| {
            scroll_to(&f.ui, y);
            f.draw();
        };
        scroll_to(-3000.0);
        tap_tab(1);
        assert_eq!(f.ui.get_current_view(), 1);
        assert_eq!(
            f.ui.get_scroll_y(),
            0.0,
            "a view not seen yet starts at the top"
        );
        scroll_to(-1000.0);
        tap_tab(0);
        assert_eq!(f.ui.get_scroll_y(), -3000.0);
        // A view shorter than the window in between changes nothing.
        tap_tab(2);
        assert_eq!(f.ui.get_scroll_y(), 0.0);
        tap_tab(1);
        assert_eq!(f.ui.get_scroll_y(), -1000.0);
        tap_tab(1);
        assert_eq!(
            f.ui.get_scroll_y(),
            -1000.0,
            "the tab of the view on screen"
        );
        tap_tab(0);
        assert_eq!(f.ui.get_scroll_y(), -3000.0);
    }

    #[test]
    fn a_rebuild_keeps_the_scroll_position() {
        let f = fixture(DASHBOARD);
        set_long_wall(&f, 300, 0);
        f.draw();
        scroll_to(&f.ui, -5000.0);
        f.draw();
        assert_eq!(f.ui.get_scroll_y(), -5000.0, "the wall is not long enough");
        for state in ["on", "off"] {
            let before = f.card_id(0);
            f.set_state("input_boolean.x", state, json!({}));
            assert_ne!(f.card_id(0), before, "the dashboard is not rebuilt");
            // What the event loop does before it draws.
            slint::platform::update_timers_and_animations();
            assert_eq!(f.ui.get_scroll_y(), -5000.0, "{state}, before drawing");
            f.draw();
            assert_eq!(f.ui.get_scroll_y(), -5000.0, "{state}, drawn");
        }
    }

    /// Switches above a wall of 60 albums called "Name" and one "Zed", scrolled
    /// until the wall is at the top of the window.
    fn wall_below_switches() -> Fixture {
        let switches: String = (0..14)
            .map(|i| format!("          - type: tile\n            entity: switch.s{i}\n"))
            .collect();
        let f = fixture(&format!(
            "
views:
  - type: panel
    cards:
      - type: vertical-stack
        cards:
{switches}          - type: custom:apple-music-wall-card
            entity: sensor.a
            topic: a
"
        ));
        for i in 0..14 {
            f.set_state(&format!("switch.s{i}"), "off", json!({}));
        }
        set_long_wall(&f, 60, 1);
        f.draw();
        // The end of the view tells where the wall starts.
        scroll_to(&f.ui, -99999.0);
        f.draw();
        let above = panel_end(11, 0) - f.ui.get_scroll_y();
        assert!(
            above > 600.0,
            "the switches do not fill the window: {above}"
        );
        scroll_to(&f.ui, -above);
        f.draw();
        f
    }

    fn service_calls(f: &mut Fixture) -> usize {
        let calls = f.commands();
        let is_call = |c: &&HaCommand| matches!(c, HaCommand::CallService(_));
        calls.iter().filter(is_call).count()
    }

    #[test]
    fn the_pad_stays_under_the_finger() {
        let mut f = wall_below_switches();
        let scroll = f.ui.get_scroll_y();
        f.tap_box();
        f.draw();
        for (key, text) in [("Z", "Z"), ("E", "ZE"), ("D", "ZED")] {
            f.tap_keys(key);
            f.draw();
            assert_eq!(f.leaf(0).search_text, text);
            assert_eq!(f.ui.get_scroll_y(), scroll, "after {text}");
        }
        for text in ["ZE", "Z", ""] {
            f.tap_erase();
            f.draw();
            assert_eq!(f.leaf(0).search_text, text);
            assert_eq!(f.ui.get_scroll_y(), scroll, "back to {text:?}");
        }
        assert_eq!(service_calls(&mut f), 0, "a switch was tapped");
    }

    #[test]
    fn the_pad_stays_with_its_keys_at_the_top_edge() {
        let mut f = wall_below_switches();
        f.tap_box();
        f.draw();
        // Only the keys are left on screen: title and box are above the window.
        scroll_to(&f.ui, f.ui.get_scroll_y() - 130.0);
        f.wall_y.set(f.wall_y.get() - 130.0);
        f.draw();
        let scroll = f.ui.get_scroll_y();
        f.tap_keys("Z");
        f.draw();
        f.tap_keys("E");
        f.draw();
        assert_eq!(f.leaf(0).search_text, "ZE");
        assert_eq!(f.ui.get_scroll_y(), scroll);
        assert_eq!(service_calls(&mut f), 0, "a switch was tapped");
    }

    #[test]
    fn closing_the_pad_leaves_no_empty_space() {
        let f = wall_below_switches();
        let above = -f.ui.get_scroll_y();
        let close = || f.tap_close();
        let reset = || f.app.borrow_mut().reset_wall_searches();
        let ways: [&dyn Fn(); 2] = [&close, &reset];
        for way in ways {
            set_long_wall(&f, 60, 1);
            f.draw();
            scroll_to(&f.ui, -above);
            f.draw();
            f.tap_box();
            f.draw();
            // The list shrinks meanwhile: the open pad holds the view.
            set_long_wall(&f, 0, 1);
            f.draw();
            assert_eq!(f.ui.get_scroll_y(), -above);
            way();
            f.draw();
            assert!(!f.leaf(0).search_open);
            let end = panel_end(1, 0) - above;
            assert!((f.ui.get_scroll_y() - end).abs() < 1.0, "{end}");
        }
    }

    #[test]
    fn a_rotated_view_ends_within_its_content() {
        let f = fixture(PANEL);
        set_long_wall(&f, 60, 0);
        crate::headless::prerender(600, 1024).unwrap();
        scroll_to(&f.ui, -99999.0);
        crate::headless::prerender(600, 1024).unwrap();
        let portrait = f.ui.get_scroll_y();
        assert!(portrait < panel_end(10, 0) - 100.0, "{portrait}");
        f.draw();
        let y = f.ui.get_scroll_y();
        assert!((y - panel_end(10, 0)).abs() < 1.0, "{portrait} to {y}");
    }

    #[test]
    fn a_rotated_view_of_fixed_height_ends_within_its_content() {
        // Turned to portrait, the window is taller and the cards stay as they are.
        let cards = "          - type: tile\n            entity: switch.x\n".repeat(30);
        let f = fixture(&format!(
            "
views:
  - type: panel
    cards:
      - type: vertical-stack
        cards:
{cards}"
        ));
        f.draw();
        scroll_to(&f.ui, -99999.0);
        f.draw();
        let landscape = f.ui.get_scroll_y();
        assert!(landscape < -1000.0, "{landscape}");
        crate::headless::prerender(600, 1024).unwrap();
        // The bar with the views takes 72 px.
        let end = landscape - 600.0 + (1024.0 - 72.0);
        let y = f.ui.get_scroll_y();
        assert!((y - end).abs() < 1.0, "{landscape} to {y}, not {end}");
    }

    /// Cards of most kinds showing `sensor.x`, `light.x` or `media_player.x`.
    const MIXED: &str = "
views:
  - cards:
      - type: entities
        title: Lights
        entities: [light.x, light.y]
      - type: tile
        entity: light.x
        features:
          - type: light-color-favorites
      - type: tile
        entity: media_player.x
        features:
          - type: media-player-playback
      - type: media-control
        entity: media_player.x
      - type: horizontal-stack
        cards:
          - type: gauge
            entity: sensor.x
          - type: button
            entity: light.x
";

    #[test]
    fn a_state_that_shows_the_same_is_not_drawn_again() {
        let f = fixture(MIXED);
        let hs = json!({ "supported_color_modes": ["hs"], "color_mode": "hs" });
        f.set_state("light.x", "on", hs.clone());
        f.set_state("light.y", "off", json!({}));
        let player = json!({ "supported_features": 16437, "media_title": "Song" });
        f.set_state("media_player.x", "paused", player.clone());
        f.set_state("sensor.x", "20", json!({}));
        f.draw();
        assert!(!crate::headless::needs_drawing(), "drawn until it settles");

        f.set_state("light.x", "on", hs);
        f.set_state("media_player.x", "paused", player);
        f.set_state("sensor.x", "20", json!({ "not_kept": 1 }));
        assert!(!crate::headless::needs_drawing(), "nothing changed");

        f.set_state("sensor.x", "21", json!({}));
        assert!(crate::headless::needs_drawing(), "a new value");
    }

    #[test]
    fn clocks_show_the_time_and_go_on() {
        let f = fixture(
            "
views:
  - cards:
      - { type: clock, time_zone: UTC, show_seconds: true }
      - { type: clock, clock_style: analog, time_zone: UTC }
",
        );
        let shown = |i: usize| {
            let app = f.app.borrow();
            let mut clock = Default::default();
            let slot = app.built.as_ref().unwrap().clocks[i].slot.clone();
            slot.unwrap().update(|l| clock = l.clock.clone());
            clock
        };
        let first = shown(0);
        assert_eq!((first.time.len(), first.seconds.len()), (5, 2));
        assert!(!first.analog && shown(1).analog);
        assert_eq!(shown(1).major_ticks.matches('M').count(), 12);
        std::thread::sleep(Duration::from_millis(1100));
        slint::platform::update_timers_and_animations();
        assert_ne!(shown(0).seconds, first.seconds, "it goes on");
        let second = shown(0).seconds;
        std::thread::sleep(Duration::from_millis(1100));
        slint::platform::update_timers_and_animations();
        assert_ne!(shown(0).seconds, second, "and on");
    }

    #[test]
    fn graphs_draw_states_that_come_fast_together() {
        let f = fixture(
            "
views:
  - cards:
      - type: history-graph
        entities: [sensor.x]
",
        );
        let value = || {
            let app = f.app.borrow();
            let mut value = String::new();
            app.built.as_ref().unwrap().graphs[0].slot.update(|l| {
                let item = l.legend.row_data(0).and_then(|l| l.items.row_data(0));
                value = item.map(|i| i.value.to_string()).unwrap_or_default();
            });
            value
        };
        f.set_state("sensor.x", "1", json!({ "unit_of_measurement": "W" }));
        assert_eq!(value(), "1 W", "the first is drawn at once");
        f.set_state("sensor.x", "2", json!({ "unit_of_measurement": "W" }));
        f.set_state("sensor.x", "3", json!({ "unit_of_measurement": "W" }));
        assert_eq!(value(), "1 W", "the next ones wait");
        std::thread::sleep(GRAPH_REDRAW);
        slint::platform::update_timers_and_animations();
        assert_eq!(value(), "3 W", "and are drawn together");
        assert_eq!(f.app.borrow().history["sensor.x"].len(), 3, "none is lost");
    }

    #[test]
    fn only_the_legend_of_a_history_says_the_values() {
        let f = fixture(
            "
views:
  - cards:
      - { type: statistics-graph, entities: [sensor.x, sensor.y], period: day, chart_type: bar }
      - { type: history-graph, entities: [sensor.x, sensor.y] }
",
        );
        for id in ["sensor.x", "sensor.y"] {
            f.set_state(id, "1", json!({ "unit_of_measurement": "W" }));
        }
        let point = hada_core::history::StatPoint {
            start: hada_core::timefmt::now_unix() - 86_400.0,
            mean: Some(2.0),
            ..Default::default()
        };
        let series = ["sensor.x", "sensor.y"].map(|id| (id.to_string(), vec![point.clone()]));
        f.app.borrow_mut().handle(HaEvent::Statistics {
            days: 30,
            period: "day".into(),
            series: series.into(),
        });
        std::thread::sleep(GRAPH_REDRAW);
        slint::platform::update_timers_and_animations();
        let legend = |i: usize| {
            let app = f.app.borrow();
            let mut items = Vec::new();
            app.built.as_ref().unwrap().graphs[i].slot.update(|l| {
                let of = l
                    .legend
                    .iter()
                    .flat_map(|l| l.items.iter().collect::<Vec<_>>());
                items = of
                    .map(|i| (i.name.to_string(), i.value.to_string()))
                    .collect();
            });
            items
        };
        let item = |name: &str, value: &str| (name.to_string(), value.to_string());
        assert_eq!(legend(0), [item("x", ""), item("y", "")]);
        assert_eq!(legend(1), [item("x", "1 W"), item("y", "1 W")]);
    }

    #[test]
    fn graphs_and_cameras_of_hidden_views_wait_until_shown() {
        let mut f = fixture(
            "
views:
  - cards: [{ type: tile, entity: light.x }]
  - cards:
      - type: history-graph
        entities: [sensor.x]
      - type: picture-entity
        entity: camera.x
",
        );
        f.app.borrow_mut().base_url = Some("http://ha".into());
        let frames = |f: &mut Fixture| {
            let camera = |c: &HaCommand| matches!(c, HaCommand::FetchArtwork { .. });
            f.commands().iter().filter(|c| camera(c)).count()
        };
        let plots = |f: &Fixture| {
            let mut n = 0;
            let app = f.app.borrow();
            let graph = &app.built.as_ref().unwrap().graphs[0];
            graph.slot.update(|l| n = l.plots.row_count());
            n
        };
        f.set_state("camera.x", "idle", json!({ "entity_picture": "/api/c" }));
        f.set_state("sensor.x", "1", json!({ "unit_of_measurement": "W" }));
        f.app.borrow_mut().refresh_cameras();
        f.draw();
        assert_eq!((plots(&f), frames(&mut f)), (0, 0), "hidden");
        f.ui.set_current_view(1);
        f.draw();
        assert_eq!((plots(&f), frames(&mut f)), (1, 1), "shown");
    }
}
