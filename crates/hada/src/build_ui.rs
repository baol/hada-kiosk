//! Turn a normalised [`Dashboard`] into Slint models, and keep the per-entity
//! rows up to date when states change.

use crate::mdi;
use crate::ClockData;
use crate::MarkdownLine;
use crate::{
    CardData, CardRow, ColumnData, ControlKind, FeatureData, LeafCard, ModeButton, RowData,
    SectionRow, SliderKind, Track, ViewData,
};
use hada_core::actions::{Action, EntityAction, ServiceCall};
use hada_core::area::{self, AreaControl};
use hada_core::clock::{Clock, Ticks};
use hada_core::domain::{self, Control, SliderKind as CoreSliderKind};
use hada_core::icons::IconResolver;
use hada_core::markdown::{self, LineKind};
use hada_core::model::*;
use hada_core::state::{EntityState, StateStore};
use hada_core::state_color::{self, Rgb};
use hada_core::timefmt::Locale;
use hada_core::translations::Translations;
use hada_core::wall_search::WallSearch;
use hada_core::weather::{self, ForecastItem};
use slint::{Model, ModelRc, SharedString, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Width (logical px) one masonry column wants.
pub const MASONRY_COLUMN_WIDTH: f32 = 330.0;
pub const MASONRY_MAX_COLUMNS: usize = 5;
/// A sections-view column narrower than this is not worth splitting off: on a
/// portrait kiosk (600 or 800 px) every section gets the full width.
pub const SECTION_MIN_WIDTH: f32 = 420.0;
/// Target width of a half-size card (tile) in a section; decides 2, 3 or 4 per row.
pub const TILE_TARGET_WIDTH: f32 = 240.0;
/// Width of one forecast column of a weather card, and the most columns shown.
pub const FORECAST_COLUMN_WIDTH: f32 = 60.0;
pub const FORECAST_MAX_COLUMNS: usize = 8;

/// Where a card's `LeafCard` lives, so it can be rewritten in place.
#[derive(Clone)]
pub enum CardSlot {
    Card(Rc<VecModel<CardData>>, usize),
    Leaf(Rc<VecModel<LeafCard>>, usize),
}

impl CardSlot {
    pub fn update(&self, f: impl FnOnce(&mut LeafCard)) {
        match self {
            CardSlot::Card(m, i) => update_row(m, *i, |c| f(&mut c.leaf)),
            CardSlot::Leaf(m, i) => update_row(m, *i, f),
        }
    }
}

/// Rewrite one row of a model, if that changes it: Slint lays out and repaints
/// around every row that is set, even to what it already was.
pub fn update_row<T: Clone + PartialEq + 'static>(
    model: &VecModel<T>,
    index: usize,
    f: impl FnOnce(&mut T),
) {
    let Some(old) = model.row_data(index) else {
        return;
    };
    let mut new = old.clone();
    f(&mut new);
    if new != old {
        model.set_row_data(index, new);
    }
}

/// The image of a card, marker or tile that has none. Slint's own empty image is
/// not equal to itself, so a card holding it would count as changed every time.
pub fn no_image() -> slint::Image {
    thread_local! {
        static BLANK: slint::Image =
            slint::Image::from_rgba8(slint::SharedPixelBuffer::new(1, 1));
    }
    BLANK.with(Clone::clone)
}

/// Put `rows` in `model`, unless it holds them already: models compare by
/// identity, so a new one with the same rows counts as a change.
pub fn set_rows<T: Clone + PartialEq + 'static>(model: &mut ModelRc<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() || !model.iter().eq(rows.iter().cloned()) {
        *model = ModelRc::new(VecModel::from(rows));
    }
}

/// What a `RowData` shows, so it can be recomputed from a new state.
#[derive(Clone)]
pub struct RowSpec {
    pub entity: EntityRef,
    /// Rows in read-only lists (placeholders, attribute rows) have no control.
    pub interactive: bool,
    pub action_name: Option<String>,
    pub attribute: Option<String>,
    /// Badge rows: which parts are hidden (`show_name`, `show_state`, `show_icon` = false).
    pub hide: Option<(bool, bool, bool)>,
    /// A tile's `state_content` (empty: the state).
    pub state_content: Vec<String>,
    /// How the icon of a tile or badge is coloured.
    pub tint: Option<Tint>,
}

/// Which of HA's colour rules a row follows, with the card's own `color`.
#[derive(Debug, Clone, Copy)]
pub enum Tint {
    Tile(Option<Rgb>),
    Badge(Option<Rgb>),
    Heading(HeadingColor),
}

pub(crate) fn color([r, g, b]: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

#[derive(Clone)]
pub enum RowRef {
    Row {
        model: Rc<VecModel<RowData>>,
        index: usize,
        spec: RowSpec,
    },
    Feature {
        model: Rc<VecModel<FeatureData>>,
        index: usize,
        entity: EntityRef,
        feature: Feature,
        /// The tile's `color`.
        color: Option<Rgb>,
    },
    /// This entity participates in a card's header toggle.
    Header { card_id: usize },
    /// Current conditions of a weather card.
    Weather {
        slot: CardSlot,
        entity: EntityRef,
        display: WeatherDisplay,
    },
    /// A media card.
    Media { slot: CardSlot, entity: EntityRef },
    /// An entity on the map card with this key (see [`MapCard`]).
    Map { key: String },
    /// The items or now-playing sensor of `Built::walls[wall]`.
    Wall { wall: usize },
    /// A picture card showing the image downloaded for this key.
    Picture { slot: CardSlot },
    /// One of the entities of an area card's button.
    AreaButton {
        model: Rc<VecModel<RowData>>,
        index: usize,
        button: Rc<AreaButton>,
    },
}

/// A button of an area card's `area-controls`.
pub struct AreaButton {
    control: AreaControl,
    ids: Vec<Arc<str>>,
}

/// Before the index in `Built::area_buttons`, in the button's `entity-id`.
pub const AREA_BUTTON: &str = "area-button:";

impl AreaButton {
    /// Its domain, and the state its entities have together.
    fn state(&self, store: &StateStore) -> (&str, String) {
        let states = self.ids.iter().filter_map(|id| store.get(id));
        let states: Vec<&str> = states.map(|s| s.state.as_str()).collect();
        let domain = domain::domain_of(&self.ids[0]);
        match &self.control {
            // Not of a domain with on and off, perhaps.
            AreaControl::Entity(_) => {
                (domain, states.first().unwrap_or(&"unavailable").to_string())
            }
            AreaControl::Kind(..) => (domain, area::group_state(domain, &states).into()),
        }
    }

    pub fn toggle(&self, store: &StateStore) -> Option<ServiceCall> {
        let (domain, state) = self.state(store);
        match &self.control {
            AreaControl::Entity(id) if domain != "cover" => {
                EntityAction::new(id, Action::Toggle).to_service_call()
            }
            _ => Some(area::group_toggle(domain, &state, &self.ids)),
        }
    }
}

pub fn fill_area_button(
    row: &mut RowData,
    button: &AreaButton,
    store: &StateStore,
    icons: &IconResolver,
) {
    let (domain, state) = button.state(store);
    row.active = domain::is_active(domain, &state);
    row.unavailable = state == "unavailable";
    let id = &button.ids[0];
    row.glyph = glyph_str(&match &button.control {
        AreaControl::Entity(_) => icons.resolve(id, store.get(id), None),
        // The kind's icon, not the first entity's own.
        AreaControl::Kind(_, class) => {
            let mut st = EntityState::new(&state);
            if let Some(c) = class {
                st = st.with_attr("device_class", c.as_str().into());
            }
            icons.resolve(id, Some(&st), None)
        }
    });
}

/// A cover wall (`custom:apple-music-wall-card`). Its tiles are rebuilt only
/// when the `items` list or the search changes; covers are fetched for the tiles on screen.
pub struct WallCard {
    pub card_id: usize,
    pub slot: Option<CardSlot>,
    /// The items shown: the one at a position is `items[search.shown()[position]]`.
    pub tiles: Rc<VecModel<crate::WallTile>>,
    pub entity: EntityRef,
    pub now_playing: EntityRef,
    pub topic: String,
    pub items: Vec<hada_core::wall::WallItem>,
    /// Thumbnail URL of each item.
    pub urls: Vec<Option<String>>,
    /// Id of the item playing now.
    pub current: Option<String>,
    /// Tiles on screen, as last reported by the card.
    pub visible: Option<(usize, usize)>,
    /// `items` has been read at least once.
    pub filled: bool,
    /// The card may show its search box.
    pub filter: bool,
    pub search: WallSearch,
}

/// A map card: the app fits a view around its entities, asks the network thread
/// for that image and places the markers.
#[derive(Clone)]
pub struct MapCard {
    /// Stable across rebuilds while the entities, zoom and size stay the same.
    pub key: String,
    pub slot: CardSlot,
    pub entities: Vec<EntityRef>,
    pub zoom: u8,
    pub style: hada_core::map::MapStyle,
    /// Image size in pixels (the card's logical size: tiles show at HA's scale).
    pub width: u32,
    pub height: u32,
}

/// What a tap runs.
#[derive(Clone, Default)]
pub struct TapAction {
    pub entity: Option<Arc<str>>,
    /// The name shown on the card, for the question of a `confirmation`.
    pub name: Option<String>,
    /// `None` with an entity toggles it.
    pub spec: Option<ActionSpec>,
}

impl TapAction {
    fn on(entity: &EntityRef, spec: &ActionSpec) -> Self {
        TapAction {
            entity: Some(entity.entity_id.clone()),
            name: entity.name.clone(),
            spec: Some(spec.clone()),
        }
    }
}

pub struct CardCtx {
    pub slot: Option<CardSlot>,
    /// Entities behind the header toggle.
    pub header_ids: Vec<Arc<str>>,
    /// Synthetic row keys → configured actions (button rows / button cards);
    /// "tap" and "icon" are a tile's, "item:0"… a glance card's.
    pub row_actions: HashMap<String, TapAction>,
}

pub struct ViewBuild {
    pub data: ViewData,
    pub rows_model: Rc<VecModel<SectionRow>>,
    /// Masonry only: each card wrapped in its own single-element model with its height estimate.
    pub masonry: Option<Vec<(Rc<VecModel<CardData>>, u32)>>,
    /// A panel view: one column whatever the width.
    pub panel: bool,
    /// Sections only: the sections with their configured column span, and the configured maximum.
    pub sections: Option<Vec<(ColumnData, u32)>>,
    pub max_columns: u32,
    /// Columns currently in use (masonry columns, or section grid columns).
    pub columns: usize,
    /// Sections only: the layout this view was built for (see `sections_key`).
    pub sections_key: Option<(usize, Vec<u32>)>,
}

pub struct Built {
    pub views: Vec<ViewBuild>,
    pub cards: Vec<CardCtx>,
    pub index: HashMap<Arc<str>, Vec<RowRef>>,
    /// Calendar entity → calendar cards showing it (rows model, card slot for the subtitle, days).
    pub calendars: HashMap<Arc<str>, Vec<CalendarRef>>,
    pub area_buttons: Vec<Rc<AreaButton>>,
    /// Weather entity → forecast rows of the weather cards showing it.
    pub weather: HashMap<Arc<str>, Vec<WeatherRef>>,
    /// Template → rows of the markdown cards showing it once rendered.
    pub templates: HashMap<Template, Vec<Rc<VecModel<RowData>>>>,
    /// Clock and date cards: they change with the time.
    pub clocks: Vec<ClockRef>,
    /// Media players shown in media cards (their progress bars tick while playing).
    pub media: Vec<Arc<str>>,
    pub maps: Vec<MapCard>,
    pub walls: Vec<WallCard>,
    /// Picture cards' images: the key their artwork is stored under (the image
    /// entity, or `picture:<url>`) and the fixed URL (`None`: the entity's picture).
    pub pictures: Vec<(Arc<str>, Option<String>)>,
    /// The views each camera's picture card is in.
    pub camera_views: std::collections::HashSet<(Arc<str>, usize)>,
    /// History and statistics graphs.
    pub graphs: Vec<crate::graph::GraphRef>,
    /// Sensors in an area card's area whose device class was not known yet
    /// (no state): the dashboard is rebuilt when one gets a state.
    pub area_pending: std::collections::HashSet<Arc<str>>,
}

impl Built {
    /// Whether `id` is an image entity shown by a picture card.
    pub fn is_picture_entity(&self, id: &str) -> bool {
        self.pictures.iter().any(|(k, u)| &**k == id && u.is_none())
    }
}

pub struct ClockRef {
    pub slot: Option<CardSlot>,
    pub clock: Clock,
}

/// What a clock card shows at `now`; its face stays as it is in `data`.
pub fn set_clock(data: &mut ClockData, clock: &Clock, locale: &Locale, now: f64) {
    let shown = clock.show(locale, now);
    data.time = shown.time.into();
    data.seconds = shown.seconds.into();
    data.am_pm = shown.am_pm.into();
    data.date = shown.date.into();
    data.hour = shown.hands.hour;
    data.minute = shown.hands.minute;
    // Not drawn, not changed: a hidden hand must not repaint the card.
    data.second = if data.show_second {
        shown.hands.second
    } else {
        0.0
    };
}

/// The parts of a clock card that do not change with the time.
fn clock_face(clock: &Clock) -> ClockData {
    let mut data = ClockData {
        size: clock.size as i32,
        ..ClockData::default()
    };
    if let Some((time, face)) = clock.time.and_then(|t| Some((t, t.face?))) {
        let labels = face.labels();
        let (major, minor) = if labels.is_empty() {
            (7.0, 4.0)
        } else {
            (3.0, 1.5)
        };
        let ticks = |every: usize, length: f32, skip: usize| -> String {
            let at = |i: usize, r: f32| {
                let (sin, cos) = (i as f32 * 6.0).to_radians().sin_cos();
                format!("{:.2} {:.2}", 50.0 + r * sin, 50.0 - r * cos)
            };
            (0..60)
                .step_by(every)
                .filter(|i| skip == 0 || i % skip != 0)
                .map(|i| format!("M {} L {} ", at(i, 49.0), at(i, 49.0 - length)))
                .collect()
        };
        data.analog = true;
        data.border = face.border;
        data.show_second = time.seconds;
        data.major_ticks = match face.ticks {
            Ticks::None => String::new(),
            Ticks::Quarter => ticks(15, major, 0),
            Ticks::Hour | Ticks::Minute => ticks(5, major, 0),
        }
        .into();
        if face.ticks == Ticks::Minute {
            data.minor_ticks = ticks(1, minor, 5).into();
        }
        let labels: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
        data.numbers = ModelRc::new(VecModel::from(labels));
    }
    data
}

#[derive(Clone)]
pub struct WeatherRef {
    pub rows: Rc<VecModel<RowData>>,
    pub wanted: Option<hada_core::weather::ForecastType>,
    /// Forecast columns that fit the card.
    pub max_items: usize,
}

#[derive(Clone)]
pub struct CalendarRef {
    pub rows: Rc<VecModel<RowData>>,
    pub slot: Option<CardSlot>,
    pub days: u32,
    /// Set when the card has no title: it shows this entity's name instead,
    /// recomputed once states are known.
    pub title_from: Option<EntityRef>,
}

pub struct Ctx<'a> {
    pub store: &'a StateStore,
    pub icons: &'a IconResolver,
    pub translations: Option<&'a Translations>,
    pub locale: &'static Locale,
    /// Downloaded album art per media player.
    pub artworks: &'a HashMap<Arc<str>, slint::Image>,
    /// Window width (logical px) for `screen` visibility conditions.
    pub screen_width: f32,
    /// Fetched history and statistics for graph cards.
    pub history: &'a HashMap<Arc<str>, hada_core::history::StateHistory>,
    pub statistics: &'a crate::graph::StatisticsStore,
    pub forecasts: &'a crate::graph::Forecasts,
    pub templates: &'a hada_core::visibility::Rendered,
    /// Areas of area cards, by id (from the registries).
    pub areas: &'a HashMap<String, hada_core::area::Area>,
    /// Lights' favourite colours (from their registry entries).
    pub favorites: &'a hada_core::favorites::EntityOptions,
}

struct Builder<'a> {
    ctx: Ctx<'a>,
    cards: Vec<CardCtx>,
    index: HashMap<Arc<str>, Vec<RowRef>>,
    calendars: HashMap<Arc<str>, Vec<CalendarRef>>,
    weather: HashMap<Arc<str>, Vec<WeatherRef>>,
    area_buttons: Vec<Rc<AreaButton>>,
    templates: HashMap<Template, Vec<Rc<VecModel<RowData>>>>,
    clocks: Vec<ClockRef>,
    media: Vec<Arc<str>>,
    maps: Vec<MapCard>,
    walls: Vec<WallCard>,
    pictures: Vec<(Arc<str>, Option<String>)>,
    camera_views: std::collections::HashSet<(Arc<str>, usize)>,
    /// Index of the view being built.
    view: usize,
    graphs: Vec<crate::graph::GraphRef>,
    area_pending: std::collections::HashSet<Arc<str>>,
    /// Estimated width of the card being built (logical px).
    width_hint: f32,
}

pub fn build(dash: &Dashboard, ctx: Ctx<'_>, content_width: f32) -> Built {
    let mut b = Builder {
        ctx,
        cards: Vec::new(),
        index: HashMap::new(),
        calendars: HashMap::new(),
        weather: HashMap::new(),
        area_buttons: Vec::new(),
        templates: HashMap::new(),
        clocks: Vec::new(),
        media: Vec::new(),
        maps: Vec::new(),
        walls: Vec::new(),
        pictures: Vec::new(),
        camera_views: std::collections::HashSet::new(),
        view: 0,
        graphs: Vec::new(),
        area_pending: std::collections::HashSet::new(),
        width_hint: content_width,
    };
    let mut views = Vec::with_capacity(dash.views.len());
    for (i, v) in dash.views.iter().enumerate() {
        b.view = i;
        views.push(b.view(v, content_width));
    }
    Built {
        views,
        cards: b.cards,
        index: b.index,
        calendars: b.calendars,
        weather: b.weather,
        area_buttons: b.area_buttons,
        templates: b.templates,
        clocks: b.clocks,
        media: b.media,
        maps: b.maps,
        walls: b.walls,
        pictures: b.pictures,
        camera_views: b.camera_views,
        graphs: b.graphs,
        area_pending: b.area_pending,
    }
}

/// A track through five evenly spaced colours.
fn five(c: [[u8; 3]; 5]) -> Track {
    let c = c.map(|[r, g, b]| slint::Color::from_rgb_u8(r, g, b));
    Track {
        hue: false,
        c0: c[0],
        c1: c[1],
        c2: c[2],
        c3: c[3],
        c4: c[4],
    }
}

/// Warm to cool across the light's range, as HA draws it.
fn kelvin_track(min: f64, max: f64) -> Track {
    five(std::array::from_fn(|i| {
        hada_core::color::kelvin_to_rgb(min + (max - min) * i as f64 / 4.0)
    }))
}

/// HA's hue track: the colour wheel, red to red (drawn in Slint).
fn hue_track() -> Track {
    Track {
        hue: true,
        ..Default::default()
    }
}

/// White to the light's hue at full saturation.
fn saturation_track(hue: f64) -> Track {
    five(std::array::from_fn(|i| {
        hada_core::color::hs_to_rgb(hue, i as f64 * 25.0)
    }))
}

fn sl_hue(s: &EntityState) -> f64 {
    domain::hs_color(s).map_or(0.0, |(h, _)| h)
}

/// A mode as Home Assistant words it: hvac modes are the entity's states,
/// the other climate modes attribute values; a select's options as they are.
pub fn mode_label(
    translations: Option<&Translations>,
    domain: &str,
    list: ModeList,
    mode: &str,
) -> String {
    if let (ModeList::TimerPreset, Ok(s)) = (list, mode.parse::<u32>()) {
        let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
        return match (h, m) {
            (0, 0) => format!("{s} s"),
            (0, _) => format!("{m}:{s:02}"),
            _ => format!("{h}:{m:02}:{s:02}"),
        };
    }
    let t = translations.and_then(|t| match list {
        ModeList::Select => None,
        ModeList::Hvac | ModeList::WaterHeater => t.state(domain, None, mode),
        _ => t.attribute_state(domain, list.current_attr()?, mode),
    });
    t.map_or_else(|| mode.to_string(), str::to_string)
}

/// The name of a mode list ("Preset"), translated when Home Assistant says so.
pub fn mode_list_name(translations: Option<&Translations>, list: ModeList) -> String {
    let attr = list.current_attr().unwrap_or("hvac_mode");
    if let Some(t) = translations.and_then(|t| t.attribute_name(list.domain(), attr)) {
        return t.to_string();
    }
    match list {
        ModeList::Select => "Option",
        ModeList::Hvac => "Mode",
        ModeList::Preset => "Preset",
        ModeList::Fan => "Fan mode",
        ModeList::Swing => "Swing mode",
        ModeList::SwingHorizontal => "Horizontal swing mode",
        ModeList::Effect => "Effect",
        ModeList::Source => "Source",
        ModeList::SoundMode => "Sound mode",
        ModeList::FanPreset => "Preset",
        ModeList::FanDirection => "Direction",
        ModeList::FanOscillate => "Oscillation",
        ModeList::Alarm => "Mode",
        ModeList::LockCommand => "Lock",
        ModeList::VacuumFanSpeed => "Fan speed",
        ModeList::VacuumCommand | ModeList::MowerCommand | ModeList::ValveCommand => "Commands",
        ModeList::WaterHeater | ModeList::HumidifierMode => "Mode",
        ModeList::HumidifierPower => "State",
        ModeList::TimerAction | ModeList::CounterAction => "Actions",
        ModeList::TimerPreset => "Presets",
    }
    .into()
}

/// The rows of a markdown card: one per line. Of a line that is only a link, the
/// URL is in `state_text`.
pub fn markdown_rows(lines: &[markdown::Line]) -> Vec<RowData> {
    let line = |l: &markdown::Line| {
        let mut md = MarkdownLine {
            text: styled(&l.spans, matches!(l.kind, LineKind::Heading(_))),
            gap: l.gap,
            size: 15.0,
            ..MarkdownLine::default()
        };
        // Styled text has one font: an icon is drawn only in front of it.
        if let Some(icon) = l.spans.first().and_then(|s| s.icon.as_deref()) {
            md.icon = glyph_str(icon);
        }
        match &l.kind {
            LineKind::Text => {}
            LineKind::Heading(level) => {
                md.size = [26.0, 22.0, 18.0, 16.0, 15.0, 13.0][usize::from(*level).clamp(1, 6) - 1]
            }
            LineKind::Item { depth, marker } => {
                md.depth = i32::from(*depth);
                match marker.as_str() {
                    // Not in every font.
                    "☑" => md.icon = glyph_str("mdi:checkbox-marked-outline"),
                    "☐" => md.icon = glyph_str("mdi:checkbox-blank-outline"),
                    m => md.marker = m.into(),
                }
            }
            LineKind::Quote => md.quote = true,
            LineKind::Code => md.size = 13.0,
            LineKind::Rule => md.rule = true,
        }
        RowData {
            kind: 4,
            name: l.text().into(),
            state_text: l.url().unwrap_or("").into(),
            markdown: md,
            control: ControlKind::None,
            ..RowData::default()
        }
    };
    lines.iter().map(line).collect()
}

/// Spans for Slint, which reads them from markdown.
fn styled(spans: &[markdown::Span], bold: bool) -> slint::StyledText {
    let mut out = String::new();
    for s in spans {
        let mut marks = String::new();
        for (on, mark) in [(s.bold || bold, "**"), (s.italic, "*"), (s.strike, "~~")] {
            if on {
                marks += mark;
            }
        }
        // Marks count only next to a word: the spaces go outside.
        let text = s.text.trim();
        let start = s.text.len() - s.text.trim_start().len();
        let end = if text.is_empty() {
            start
        } else {
            start + text.len()
        };
        out += &s.text[..start];
        if !text.is_empty() {
            let escaped: String = text
                .chars()
                .flat_map(|c| {
                    c.is_ascii_punctuation()
                        .then_some('\\')
                        .into_iter()
                        .chain([c])
                })
                .collect();
            let closing: String = marks.chars().rev().collect();
            let inner = format!("{marks}{escaped}{closing}");
            out += &match &s.link {
                Some(url) if !url.contains(['<', '>', '\n']) => format!("[{inner}](<{url}>)"),
                _ => inner,
            };
        }
        out += &s.text[end..];
    }
    slint::StyledText::from_markdown(&out).unwrap_or_else(|_| {
        let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
        slint::StyledText::from_plain_text(&plain)
    })
}

/// The rows of a rendered template: its text as markdown, or Home Assistant's
/// error, so a broken template does not leave the card silently empty.
pub fn template_rows(result: &Result<String, String>) -> Vec<RowData> {
    match result {
        Ok(text) => markdown_rows(&markdown::parse(text)),
        Err(error) => markdown_rows(&[markdown::Line::plain(&format!("Template error: {error}"))]),
    }
}

/// A picture card shows the image once it is downloaded, at its own aspect ratio.
pub fn fill_picture(leaf: &mut LeafCard, image: Option<&slint::Image>) {
    match image {
        Some(img) => {
            let size = img.size();
            leaf.artwork = img.clone();
            leaf.has_artwork = true;
            if size.width > 0 {
                leaf.aspect = size.height as f32 / size.width as f32;
            }
        }
        None => leaf.has_artwork = false,
    }
}

/// Everything a media card shows, from the player's state.
pub fn fill_media(
    leaf: &mut LeafCard,
    entity: &EntityRef,
    st: Option<&EntityState>,
    icons: &IconResolver,
    tr: Option<&Translations>,
    artwork: Option<&slint::Image>,
    now: f64,
) {
    use hada_core::media::{self, MediaFeatures};
    leaf.title = display_name(entity, st).into();
    leaf.glyph = glyph_str(&icons.resolve(&entity.entity_id, st, entity.icon.as_deref()));
    let Some(s) = st else {
        leaf.subtitle = "—".into();
        leaf.value_text = SharedString::default();
        leaf.detail = SharedString::default();
        leaf.powered = false;
        leaf.playing = false;
        leaf.has_artwork = false;
        leaf.progress = -1.0;
        return;
    };
    let f = MediaFeatures::of(s);
    leaf.powered = media::is_powered(s);
    leaf.playing = s.state == "playing";
    leaf.subtitle = domain::state_word(&entity.entity_id, s, tr).into();
    leaf.value_text = s.attr_str("media_title").unwrap_or("").into();
    leaf.detail = media::subtitle(s).into();
    leaf.can_play = f.play_pause;
    leaf.can_previous = f.previous;
    leaf.can_next = f.next;
    leaf.can_power = f.power && !s.is_unavailable();
    leaf.can_volume = f.volume;
    leaf.can_mute = f.mute;
    leaf.muted = s.attr_bool("is_volume_muted").unwrap_or(false);
    leaf.volume = (s.attr_f64("volume_level").unwrap_or(0.0) * 100.0) as f32;
    match media::progress(s, now).filter(|_| leaf.powered) {
        Some((pos, dur)) => {
            leaf.progress = (pos / dur) as f32;
            leaf.progress_text =
                format!("{} / {}", media::fmt_time(pos), media::fmt_time(dur)).into();
        }
        None => leaf.progress = -1.0,
    }
    match artwork.filter(|_| leaf.powered) {
        Some(img) => {
            leaf.artwork = img.clone();
            leaf.has_artwork = true;
        }
        None => leaf.has_artwork = false,
    }
}

/// Forecast columns that fit a card this wide.
pub fn forecast_columns(card_width: f32) -> usize {
    (((card_width - 32.0) / FORECAST_COLUMN_WIDTH).floor() as usize).clamp(1, FORECAST_MAX_COLUMNS)
}

/// Columns of a weather card's forecast (kind 10). Daily and twice-daily entries
/// are labelled with the weekday, hourly ones with the time, in this device's time zone.
pub fn forecast_rows(
    items: &[ForecastItem],
    hourly: bool,
    max: usize,
    icons: &IconResolver,
    loc: &Locale,
) -> Vec<RowData> {
    use hada_core::timefmt::{local_offset, parse_rfc3339, WallClock};
    items
        .iter()
        .filter_map(|f| {
            let ts = parse_rfc3339(&f.datetime)?;
            let when = WallClock::from_unix(ts, local_offset(ts));
            let label = if hourly {
                when.time_label()
            } else {
                loc.weekday_short(&when).to_string()
            };
            let condition = f.condition.as_deref().unwrap_or("");
            let st = EntityState::new(condition);
            Some(RowData {
                kind: 10,
                name: label.into(),
                glyph: glyph_str(&icons.resolve("weather.forecast", Some(&st), None)),
                state_text: f
                    .temperature
                    .map(weather::short_temperature)
                    .unwrap_or_else(|| "—".into())
                    .into(),
                secondary: f
                    .templow
                    .map(weather::short_temperature)
                    .unwrap_or_default()
                    .into(),
                active: f.is_daytime != Some(false),
                ..RowData::default()
            })
        })
        .take(max)
        .collect()
}

/// Current conditions of a weather card.
pub fn fill_weather(
    leaf: &mut LeafCard,
    entity: &EntityRef,
    display: &WeatherDisplay,
    st: Option<&EntityState>,
    icons: &IconResolver,
    tr: Option<&Translations>,
) {
    leaf.title = display_name(entity, st).into();
    leaf.glyph = glyph_str(&icons.resolve(&entity.entity_id, st, entity.icon.as_deref()));
    match st {
        Some(s) if !s.is_unavailable() => {
            leaf.subtitle = weather::condition_text(&s.state, tr).into();
            leaf.value_text = weather::current_temperature(s, display.round_temperature)
                .unwrap_or_default()
                .into();
            leaf.detail = weather::secondary_line(s, display.secondary_attribute.as_deref()).into();
        }
        Some(s) => {
            leaf.subtitle = domain::format_state_tr(&entity.entity_id, s, 0.0, tr).into();
            leaf.value_text = SharedString::default();
            leaf.detail = SharedString::default();
        }
        None => {
            leaf.subtitle = "—".into();
            leaf.value_text = SharedString::default();
            leaf.detail = SharedString::default();
        }
    }
}

/// Rows of a calendar card: a day header (kind 6: weekday / full date) followed
/// by its events (kind 7). `now` is Unix seconds; the day labels use the UTC
/// offset found in the events. Also returns the range subtitle ("9 – 15 nov 2026").
pub fn calendar_rows(
    events: &[hada_core::ha::ws::CalendarEvent],
    now: f64,
    days: u32,
    loc: &Locale,
) -> (Vec<RowData>, String) {
    use hada_core::timefmt::{parse_offset, WallClock};
    let offset = events
        .iter()
        .find_map(|e| parse_offset(&e.start))
        .unwrap_or(0);
    let today = WallClock::from_unix(now, offset);
    let tomorrow = WallClock::from_unix(now + 86_400.0, offset);
    let last = WallClock::from_unix(now + 86_400.0 * f64::from(days.max(1) - 1), offset);
    let subtitle = if days > 1 {
        loc.range_label(&today, &last)
    } else {
        loc.long_date(&today)
    };
    let mut rows = Vec::new();
    if events.is_empty() {
        rows.push(RowData {
            kind: 6,
            name: loc.no_events.into(),
            ..RowData::default()
        });
        return (rows, subtitle);
    }
    let mut last_day: Option<WallClock> = None;
    for e in events {
        let Some(start) = WallClock::parse(&e.start) else {
            continue;
        };
        let end = WallClock::parse(&e.end);
        if !last_day.is_some_and(|d| d.same_day(&start)) {
            let weekday = if start.same_day(&today) {
                loc.today.to_string()
            } else if start.same_day(&tomorrow) {
                loc.tomorrow.to_string()
            } else {
                loc.weekday(&start).to_string()
            };
            rows.push(RowData {
                kind: 6,
                name: weekday.into(),
                state_text: loc.long_date(&start).into(),
                active: start.same_day(&today),
                ..RowData::default()
            });
            last_day = Some(start);
        }
        let time = if !start.has_time {
            loc.all_day.to_string()
        } else {
            match end {
                Some(en) if en.has_time && en.same_day(&start) => {
                    format!("{} – {}", start.time_label(), en.time_label())
                }
                _ => start.time_label(),
            }
        };
        rows.push(RowData {
            kind: 7,
            name: e.summary.as_str().into(),
            state_text: time.into(),
            secondary: e.location.as_deref().unwrap_or("").into(),
            active: start.same_day(&today),
            ..RowData::default()
        });
    }
    (rows, subtitle)
}

pub fn masonry_columns(content_width: f32) -> usize {
    ((content_width - 24.0) / MASONRY_COLUMN_WIDTH)
        .floor()
        .clamp(1.0, MASONRY_MAX_COLUMNS as f32) as usize
}

/// Columns of a masonry view, or 1 for a panel view (its card spans the width).
pub fn view_columns(panel: bool, content_width: f32) -> usize {
    if panel {
        1
    } else {
        masonry_columns(content_width)
    }
}

/// Columns of a sections view for the available width (collapses on narrow screens).
pub fn section_columns(content_width: f32, max_columns: u32) -> usize {
    ((content_width - 24.0) / SECTION_MIN_WIDTH)
        .floor()
        .clamp(1.0, max_columns.max(1) as f32) as usize
}

/// Cards with a default half width (tiles, sensors, …) per row in a section this wide.
pub fn tiles_per_row(section_width: f32) -> u32 {
    (section_width / TILE_TARGET_WIDTH).floor().clamp(2.0, 4.0) as u32
}

/// What a sections view's layout depends on: column count and cards per row of each section.
pub fn sections_key(spans: &[u32], max_columns: u32, content_width: f32) -> (usize, Vec<u32>) {
    let cols = section_columns(content_width, max_columns);
    let unit = (content_width - 24.0) / cols as f32;
    let per_row = spans
        .iter()
        .map(|span| tiles_per_row(unit * (*span).min(cols as u32) as f32))
        .collect();
    (cols, per_row)
}

/// Group sections into rows of at most `cols` column units.
pub fn section_rows(sections: &[(ColumnData, u32)], cols: usize) -> Vec<SectionRow> {
    let cols = cols.max(1) as u32;
    let mut rows: Vec<SectionRow> = Vec::new();
    let mut current: Vec<ColumnData> = Vec::new();
    let mut used = 0u32;
    for (section, span) in sections {
        let span = (*span).min(cols);
        if used + span > cols && !current.is_empty() {
            rows.push(SectionRow {
                sections: ModelRc::new(VecModel::from(std::mem::take(&mut current))),
                fill: (cols - used) as i32,
            });
            used = 0;
        }
        let mut s = section.clone();
        s.span = span as i32;
        current.push(s);
        used += span;
    }
    if !current.is_empty() {
        rows.push(SectionRow {
            sections: ModelRc::new(VecModel::from(current)),
            fill: (cols - used) as i32,
        });
    }
    rows
}

/// Distribute masonry cards over `n` columns (shortest column first).
pub fn masonry_rows(cards: &[(Rc<VecModel<CardData>>, u32)], n: usize) -> Vec<SectionRow> {
    let n = n.max(1);
    let mut heights = vec![0u32; n];
    let mut columns: Vec<Vec<CardRow>> = vec![Vec::new(); n];
    for (model, est) in cards {
        let (col, _) = heights
            .iter()
            .enumerate()
            .min_by_key(|(i, h)| (**h, *i))
            .unwrap();
        heights[col] += *est + 1;
        columns[col].push(CardRow {
            cards: ModelRc::from(model.clone()),
            fill: 0,
        });
    }
    let sections: Vec<ColumnData> = columns
        .into_iter()
        .map(|rows| ColumnData {
            title: SharedString::default(),
            span: 1,
            rows: ModelRc::new(VecModel::from(rows)),
        })
        .collect();
    vec![SectionRow {
        sections: ModelRc::new(VecModel::from(sections)),
        fill: 0,
    }]
}

/// A card's place in a flattened grid.
struct Cell<'a> {
    card: &'a CardNode,
    row: u32,
    col: u32,
    colspan: u32,
    rowspan: u32,
}

/// Columns a (nested) grid needs so every cell is a whole number of them:
/// a grid's column count times the most its children need. Capped, so an
/// unusual nesting only gets slightly unequal columns.
fn grid_units(c: &CardNode, shown: &dyn Fn(&CardNode) -> bool) -> u32 {
    fn gcd(a: u32, b: u32) -> u32 {
        if b == 0 {
            a
        } else {
            gcd(b, a % b)
        }
    }
    match &c.kind {
        CardKind::Grid { columns, cards, .. } => {
            let inner = cards
                .iter()
                .filter(|c| shown(c))
                .map(|c| grid_units(c, shown))
                .fold(1, |a, b| a / gcd(a, b) * b);
            ((*columns).max(1) * inner).min(60)
        }
        _ => 1,
    }
}

/// Lay `c` out from column `x` over `width` columns, starting at `row`; returns
/// the rows it takes. Cards next to a taller nested stack span its rows.
fn place_cells<'a>(
    c: &'a CardNode,
    x: u32,
    width: u32,
    row: u32,
    shown: &dyn Fn(&CardNode) -> bool,
    out: &mut Vec<Cell<'a>>,
) -> u32 {
    let CardKind::Grid { columns, cards, .. } = &c.kind else {
        out.push(Cell {
            card: c,
            row,
            col: x,
            colspan: width.max(1),
            rowspan: 1,
        });
        return 1;
    };
    let n = (*columns).max(1) as usize;
    let visible: Vec<&CardNode> = cards.iter().filter(|c| shown(c)).collect();
    let cell_w = (width / n as u32).max(1);
    let mut used = 0;
    for chunk in visible.chunks(n) {
        let mut leaves = Vec::new();
        let mut height = 1;
        for (j, child) in chunk.iter().enumerate() {
            let col = x + j as u32 * cell_w;
            // The last cell takes what integer division left over.
            let w = if j + 1 == n { x + width - col } else { cell_w };
            if !matches!(child.kind, CardKind::Grid { .. }) {
                leaves.push(out.len());
            }
            height = height.max(place_cells(child, col, w, row + used, shown, out));
        }
        for i in leaves {
            out[i].rowspan = height;
        }
        used += height;
    }
    used
}

impl Builder<'_> {
    /// Whether a badge, card or section with these visibility conditions is shown now.
    fn shown(&self, conditions: &[hada_core::visibility::Condition]) -> bool {
        hada_core::visibility::all_met(
            conditions,
            &hada_core::visibility::Context {
                store: self.ctx.store,
                screen_width: self.ctx.screen_width,
                templates: self.ctx.templates,
            },
        )
    }

    fn view(&mut self, v: &View, content_width: f32) -> ViewBuild {
        let badges_model: Rc<VecModel<RowData>> = Rc::new(VecModel::from(Vec::<RowData>::new()));
        // The badges' tap actions go through a card context like button rows do.
        let badge_card = self.new_card(None);
        let badges: Vec<&Badge> = v
            .badges
            .iter()
            .filter(|b| self.shown(&b.visibility))
            .collect();
        for b in badges {
            let spec = RowSpec {
                entity: b.entity.clone(),
                interactive: false,
                action_name: None,
                attribute: None,
                hide: Some((!b.show_name, !b.show_state, !b.show_icon)),
                state_content: Vec::new(),
                tint: Some(Tint::Badge(b.color)),
            };
            let mut row = RowData::default();
            fill_row(
                &mut row,
                &spec,
                self.ctx.store.get(&b.entity.entity_id),
                self.ctx.icons,
                self.ctx.translations,
            );
            if let Some(tap) = &b.tap {
                row.tappable = true;
                self.cards[badge_card].row_actions.insert(
                    b.entity.entity_id.to_string(),
                    TapAction::on(&b.entity, tap),
                );
            }
            let index = badges_model.row_count();
            badges_model.push(row);
            // Registered like any other row so state changes reach the badge.
            self.index
                .entry(b.entity.entity_id.clone())
                .or_default()
                .push(RowRef::Row {
                    model: badges_model.clone(),
                    index,
                    spec,
                });
        }
        let mut sections_key_out: Option<(usize, Vec<u32>)> = None;
        let (rows, masonry, sections_built, columns, is_sections, max_columns) = match &v.layout {
            Layout::Masonry(cards) | Layout::Panel(cards) => {
                let panel = matches!(v.layout, Layout::Panel(_));
                self.width_hint =
                    (content_width - 24.0) / view_columns(panel, content_width) as f32 - 12.0;
                let shown: Vec<&CardNode> =
                    cards.iter().filter(|c| self.shown(&c.visibility)).collect();
                let wrapped: Vec<(Rc<VecModel<CardData>>, u32)> = shown
                    .into_iter()
                    .map(|c| {
                        let est = c.estimated_rows();
                        let model = Rc::new(VecModel::from(vec![CardData::default()]));
                        let slot = CardSlot::Card(model.clone(), 0);
                        let data = self.card(c, Some(slot), false);
                        model.set_row_data(0, data);
                        (model, est)
                    })
                    .collect();
                let n = view_columns(panel, content_width);
                (
                    masonry_rows(&wrapped, n),
                    Some(wrapped),
                    None,
                    n,
                    false,
                    n as u32,
                )
            }
            Layout::Sections {
                max_columns,
                sections,
            } => {
                // An empty section (no cards, no title) would only hold empty space.
                let kept: Vec<&Section> = sections
                    .iter()
                    .filter(|s| self.shown(&s.visibility))
                    .filter(|s| {
                        s.title.is_some() || s.cards.iter().any(|c| self.shown(&c.visibility))
                    })
                    .collect();
                let spans: Vec<u32> = kept
                    .iter()
                    .map(|s| s.column_span.clamp(1, *max_columns))
                    .collect();
                let key = sections_key(&spans, *max_columns, content_width);
                let unit = (content_width - 24.0) / key.0 as f32;
                let built: Vec<(ColumnData, u32)> = kept
                    .iter()
                    .zip(&spans)
                    .zip(&key.1)
                    .map(|((s, span), per_row)| {
                        let width = unit * (*span).min(key.0 as u32) as f32;
                        (self.section(s, *span, *per_row, width), *span)
                    })
                    .collect();
                sections_key_out = Some(key);
                let cols = section_columns(content_width, *max_columns);
                (
                    section_rows(&built, cols),
                    None,
                    Some(built),
                    cols,
                    true,
                    *max_columns,
                )
            }
        };
        let rows_model = Rc::new(VecModel::from(rows));
        let data = ViewData {
            title: v.title.as_str().into(),
            subview: v.subview,
            glyph: glyph_str(v.icon.as_deref().unwrap_or("mdi:view-dashboard")),
            path: v.path.as_str().into(),
            is_sections,
            max_columns: columns as i32,
            badges: ModelRc::from(badges_model),
            badge_card: badge_card as i32,
            rows: ModelRc::from(rows_model.clone()),
        };
        ViewBuild {
            data,
            rows_model,
            masonry,
            panel: matches!(v.layout, Layout::Panel(_)),
            sections: sections_built,
            max_columns,
            columns,
            sections_key: sections_key_out,
        }
    }

    fn section(&mut self, s: &Section, span: u32, per_row: u32, width: f32) -> ColumnData {
        let mut rows: Vec<CardRow> = Vec::new();
        let mut current_cards: Vec<CardNode> = Vec::new();
        let mut used = 0u32;
        let flush =
            |b: &mut Self, cards: &mut Vec<CardNode>, used: u32, rows: &mut Vec<CardRow>| {
                if cards.is_empty() {
                    return;
                }
                let model = Rc::new(VecModel::from(vec![CardData::default(); cards.len()]));
                for (i, c) in cards.drain(..).enumerate() {
                    b.width_hint = width * c.grid.columns.clamp(1, 12) as f32 / 12.0 - 12.0;
                    let data = b.card(&c, Some(CardSlot::Card(model.clone(), i)), true);
                    model.set_row_data(i, data);
                }
                rows.push(CardRow {
                    cards: ModelRc::from(model),
                    fill: (12 - used.min(12)) as i32,
                });
            };
        let shown: Vec<CardNode> = s
            .cards
            .iter()
            .filter(|c| self.shown(&c.visibility))
            .cloned()
            .collect();
        for mut c in shown {
            // Half-width default cards (tiles…) follow the density that fits the section.
            if c.grid.auto_columns && c.grid.columns == 6 {
                c.grid.columns = 12 / per_row.clamp(1, 12);
            }
            let cols = c.grid.columns.clamp(1, 12);
            if used + cols > 12 && !current_cards.is_empty() {
                flush(self, &mut current_cards, used, &mut rows);
                used = 0;
            }
            current_cards.push(c);
            used += cols;
        }
        flush(self, &mut current_cards, used, &mut rows);
        ColumnData {
            title: s.title.as_deref().unwrap_or("").into(),
            span: span as i32,
            rows: ModelRc::new(VecModel::from(rows)),
        }
    }

    fn card(&mut self, c: &CardNode, slot: Option<CardSlot>, in_sections: bool) -> CardData {
        match &c.kind {
            CardKind::Grid { .. } => {
                let card_id = self.new_card(slot.clone());
                let outer_width = self.width_hint;
                // Nested grids and stacks are flattened into one grid: each card
                // gets a cell spanning its share of `units` columns.
                let units = grid_units(c, &|n| self.shown(&n.visibility));
                let mut cells = Vec::new();
                place_cells(c, 0, units, 0, &|n| self.shown(&n.visibility), &mut cells);
                let children_model =
                    Rc::new(VecModel::from(vec![LeafCard::default(); cells.len()]));
                for (i, cell) in cells.iter().enumerate() {
                    self.width_hint = outer_width * cell.colspan as f32 / units as f32 - 8.0;
                    let mut leaf = self.leaf(
                        cell.card,
                        Some(CardSlot::Leaf(children_model.clone(), i)),
                        in_sections,
                    );
                    leaf.grid_row = cell.row as i32;
                    leaf.grid_col = cell.col as i32;
                    leaf.grid_colspan = cell.colspan as i32;
                    leaf.grid_rowspan = cell.rowspan as i32;
                    children_model.set_row_data(i, leaf);
                }
                self.width_hint = outer_width;
                let columns = &units;
                let mut leaf = LeafCard {
                    kind: 5,
                    raw_type: "grid".into(),
                    title: c.title.as_deref().unwrap_or("").into(),
                    card_id: card_id as i32,
                    header_toggle: -1,
                    artwork: no_image(),
                    rows: ModelRc::new(VecModel::from(Vec::<RowData>::new())),
                    features: ModelRc::new(VecModel::from(Vec::<FeatureData>::new())),
                    ..LeafCard::default()
                };
                apply_grid(&mut leaf, c, in_sections);
                CardData {
                    leaf,
                    is_grid: true,
                    grid_columns: *columns as i32,
                    children: ModelRc::from(children_model),
                }
            }
            _ => {
                let leaf = self.leaf(c, slot, in_sections);
                CardData {
                    leaf,
                    is_grid: false,
                    grid_columns: 0,
                    children: ModelRc::new(VecModel::from(Vec::<LeafCard>::new())),
                }
            }
        }
    }

    fn new_card(&mut self, slot: Option<CardSlot>) -> usize {
        self.cards.push(CardCtx {
            slot,
            header_ids: Vec::new(),
            row_actions: HashMap::new(),
        });
        self.cards.len() - 1
    }

    fn leaf(&mut self, c: &CardNode, slot: Option<CardSlot>, in_sections: bool) -> LeafCard {
        let card_id = self.new_card(slot.clone());
        let rows_model: Rc<VecModel<RowData>> = Rc::new(VecModel::from(Vec::<RowData>::new()));
        let features_model: Rc<VecModel<FeatureData>> =
            Rc::new(VecModel::from(Vec::<FeatureData>::new()));
        let mut leaf = LeafCard {
            raw_type: c.raw_type.as_str().into(),
            title: c.title.as_deref().unwrap_or("").into(),
            card_id: card_id as i32,
            header_toggle: -1,
            artwork: no_image(),
            rows: ModelRc::from(rows_model.clone()),
            features: ModelRc::from(features_model.clone()),
            show_name: true,
            show_icon: true,
            show_state: true,
            ..LeafCard::default()
        };
        apply_grid(&mut leaf, c, in_sections);

        match &c.kind {
            CardKind::Tile {
                entity,
                features,
                hide_state,
                vertical,
                tap,
                icon_tap,
                color,
                state_content,
            } => {
                leaf.kind = 0;
                leaf.hide_state = *hide_state;
                leaf.vertical = *vertical;
                leaf.icon_taps = icon_tap.is_some();
                for (key, action) in [("tap", tap), ("icon", icon_tap)] {
                    if let Some(a) = action {
                        self.cards[card_id]
                            .row_actions
                            .insert(key.into(), TapAction::on(entity, a));
                    }
                }
                // A select tile lists its options on a tap, so its row carries the control.
                let interactive = domain::is_select(entity.domain());
                let spec = RowSpec {
                    entity: entity.clone(),
                    interactive,
                    action_name: None,
                    attribute: None,
                    hide: None,
                    state_content: state_content.clone(),
                    tint: Some(Tint::Tile(*color)),
                };
                self.push_row_spec(&rows_model, spec, 0);
                if let Some(mut row) = rows_model.row_data(0).filter(|_| tap.is_some()) {
                    row.tappable = true;
                    rows_model.set_row_data(0, row);
                }
                for f in features {
                    if matches!(f, Feature::Unknown(name) if { tracing::info!("ignoring unsupported tile feature {name}"); true })
                    {
                        continue;
                    }
                    let idx = features_model.row_count();
                    let data = self.feature_data(entity, f, *color);
                    features_model.push(data);
                    if let Feature::TrendGraph { hours, detail } = f {
                        let spec = crate::graph::GraphSpec::Trend {
                            entity: entity.clone(),
                            hours: *hours,
                            detail: *detail,
                            features: features_model.clone(),
                            index: idx,
                        };
                        self.graph(&mut leaf, slot.clone(), spec);
                    }
                    if let Feature::Forecast(tile) = f {
                        let spec = crate::graph::GraphSpec::Forecast {
                            entity: entity.clone(),
                            tile: tile.clone(),
                            features: features_model.clone(),
                            index: idx,
                        };
                        self.graph(&mut leaf, slot.clone(), spec);
                    }
                    self.index
                        .entry(entity.entity_id.clone())
                        .or_default()
                        .push(RowRef::Feature {
                            model: features_model.clone(),
                            index: idx,
                            entity: entity.clone(),
                            feature: f.clone(),
                            color: *color,
                        });
                }
            }
            CardKind::Entities {
                rows,
                header_toggle,
                state_color,
            } => {
                leaf.kind = 1;
                leaf.state_color = *state_color;
                for r in rows {
                    self.push_entities_row(&rows_model, card_id, r);
                }
                if *header_toggle {
                    let ids: Vec<Arc<str>> = rows
                        .iter()
                        .filter_map(|r| match r {
                            Row::Entity { entity, .. }
                                if domain::is_toggleable(entity.domain()) =>
                            {
                                Some(entity.entity_id.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    for id in &ids {
                        self.index
                            .entry(id.clone())
                            .or_default()
                            .push(RowRef::Header { card_id });
                    }
                    leaf.header_toggle = i32::from(header_state(&ids, self.ctx.store));
                    self.cards[card_id].header_ids = ids;
                }
            }
            CardKind::Glance {
                items,
                taps,
                show_name,
                show_icon,
                show_state,
                columns,
            } => {
                leaf.kind = 2;
                leaf.show_name = *show_name;
                leaf.show_icon = *show_icon;
                leaf.show_state = *show_state;
                let cols = columns
                    .map(|c| c as usize)
                    .unwrap_or_else(|| items.len().clamp(1, 5))
                    .max(1);
                for (i, e) in items.iter().enumerate() {
                    let mut row = self.entity_row(e, true, None, 0);
                    row.grid_row = (i / cols) as i32;
                    row.grid_col = (i % cols) as i32;
                    if let Some(tap) = taps.get(i).and_then(Option::as_ref) {
                        row.tappable = true;
                        self.cards[card_id]
                            .row_actions
                            .insert(format!("item:{i}"), TapAction::on(e, tap));
                    }
                    let idx = rows_model.row_count();
                    rows_model.push(row);
                    self.index
                        .entry(e.entity_id.clone())
                        .or_default()
                        .push(RowRef::Row {
                            model: rows_model.clone(),
                            index: idx,
                            spec: RowSpec {
                                entity: e.clone(),
                                interactive: true,
                                action_name: None,
                                attribute: None,
                                hide: None,
                                state_content: Vec::new(),
                                tint: None,
                            },
                        });
                }
            }
            CardKind::Sensor {
                entity,
                unit,
                attribute,
                graph_hours,
            } => {
                if let Some(hours) = graph_hours {
                    // `graph: line`: a small graph under the value (leaf.plots).
                    self.graph(
                        &mut leaf,
                        slot.clone(),
                        crate::graph::GraphSpec::Sensor {
                            entity: entity.clone(),
                            hours: *hours,
                        },
                    );
                }
                leaf.kind = 3;
                leaf.unit = unit.as_deref().unwrap_or("").into();
                match attribute {
                    None => self.push_row(&rows_model, card_id, entity, false, None, 0),
                    // An entity card showing an attribute: an attribute row (unit as suffix).
                    Some(attr) => {
                        let unit = unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
                        let spec = RowSpec {
                            entity: entity.clone(),
                            interactive: false,
                            action_name: None,
                            attribute: Some(format!("\u{1}{attr}\u{1}{unit}")),
                            hide: None,
                            state_content: Vec::new(),
                            tint: None,
                        };
                        let mut row = RowData::default();
                        fill_row(
                            &mut row,
                            &spec,
                            self.ctx.store.get(&entity.entity_id),
                            self.ctx.icons,
                            self.ctx.translations,
                        );
                        rows_model.push(row);
                        self.index
                            .entry(entity.entity_id.clone())
                            .or_default()
                            .push(RowRef::Row {
                                model: rows_model.clone(),
                                index: 0,
                                spec,
                            });
                    }
                }
            }
            CardKind::Gauge {
                entity,
                min,
                max,
                unit,
                severity,
                ..
            } => {
                leaf.kind = 4;
                leaf.min = *min as f32;
                leaf.max = *max as f32;
                leaf.unit = unit.as_deref().unwrap_or("").into();
                if let Some(s) = severity {
                    leaf.has_severity = true;
                    leaf.sev_green = s.green as f32;
                    leaf.sev_yellow = s.yellow as f32;
                    leaf.sev_red = s.red as f32;
                }
                self.push_row(&rows_model, card_id, entity, false, None, 0);
            }
            CardKind::Heading {
                text,
                subtitle,
                icon,
                badges,
                action,
            } => {
                leaf.kind = 15;
                leaf.heading_subtitle = *subtitle;
                let key = format!("card:{card_id}");
                if action.is_some() {
                    self.cards[card_id].row_actions.insert(
                        key.clone(),
                        TapAction {
                            entity: None,
                            name: Some(text.clone()),
                            spec: action.clone(),
                        },
                    );
                }
                // rows[0]: the heading itself; the rest: its entity badges.
                rows_model.push(RowData {
                    entity_id: key.into(),
                    name: text.as_str().into(),
                    glyph: icon.as_deref().map(glyph_str).unwrap_or_default(),
                    tappable: action.is_some(),
                    control: ControlKind::None,
                    ..RowData::default()
                });
                let shown: Vec<&HeadingBadge> = badges
                    .iter()
                    .filter(|b| self.shown(&b.visibility))
                    .collect();
                for b in shown {
                    let e = &b.entity;
                    let spec = RowSpec {
                        entity: e.clone(),
                        interactive: false,
                        action_name: None,
                        attribute: None,
                        hide: Some((true, !b.show_state, !b.show_icon)),
                        state_content: b.state_content.clone(),
                        tint: Some(Tint::Heading(b.color)),
                    };
                    let mut row = RowData::default();
                    fill_row(
                        &mut row,
                        &spec,
                        self.ctx.store.get(&e.entity_id),
                        self.ctx.icons,
                        self.ctx.translations,
                    );
                    let index = rows_model.row_count();
                    rows_model.push(row);
                    self.index
                        .entry(e.entity_id.clone())
                        .or_default()
                        .push(RowRef::Row {
                            model: rows_model.clone(),
                            index,
                            spec,
                        });
                }
            }
            CardKind::Markdown {
                lines,
                template,
                text_only,
            } => {
                leaf.kind = 6;
                leaf.text_only = *text_only;
                match template {
                    // Empty until Home Assistant has rendered it.
                    Some(t) => self
                        .templates
                        .entry(t.clone())
                        .or_default()
                        .push(rows_model.clone()),
                    None => markdown_rows(lines)
                        .into_iter()
                        .for_each(|r| rows_model.push(r)),
                }
            }
            CardKind::Clock(clock) => {
                leaf.kind = 17;
                leaf.text_only = clock.no_background;
                leaf.clock = clock_face(clock);
                let now = hada_core::timefmt::now_unix();
                set_clock(&mut leaf.clock, clock, self.ctx.locale, now);
                self.clocks.push(ClockRef {
                    slot,
                    clock: clock.clone(),
                });
            }
            CardKind::Button {
                entity,
                name,
                icon,
                action,
                look,
            } => {
                leaf.kind = 7;
                leaf.show_name = look.show_name;
                leaf.show_icon = look.show_icon;
                leaf.show_state = look.show_state && entity.is_some();
                leaf.icon_size = look.icon_height.unwrap_or(0) as f32;
                let key = format!("card:{card_id}");
                self.cards[card_id].row_actions.insert(
                    key.clone(),
                    TapAction {
                        entity: entity.as_ref().map(|e| e.entity_id.clone()),
                        name: name.clone(),
                        spec: action.clone(),
                    },
                );
                if let Some(e) = entity {
                    let mut row = self.entity_row(e, false, None, 0);
                    row.entity_id = key.into();
                    if let Some(n) = name {
                        row.name = n.as_str().into();
                    }
                    if let Some(i) = icon {
                        row.glyph = glyph_str(i);
                    }
                    rows_model.push(row);
                    self.index
                        .entry(e.entity_id.clone())
                        .or_default()
                        .push(RowRef::Row {
                            model: rows_model.clone(),
                            index: 0,
                            spec: RowSpec {
                                entity: e.clone(),
                                interactive: false,
                                action_name: None,
                                attribute: None,
                                hide: None,
                                state_content: Vec::new(),
                                tint: None,
                            },
                        });
                } else {
                    rows_model.push(RowData {
                        entity_id: key.into(),
                        name: name.as_deref().unwrap_or("").into(),
                        glyph: glyph_str(icon.as_deref().unwrap_or("mdi:gesture-tap-button")),
                        control: ControlKind::None,
                        ..RowData::default()
                    });
                }
            }
            CardKind::Calendar { entities, days } => {
                leaf.kind = 9;
                let title_from = if leaf.title.is_empty() {
                    entities.first().cloned()
                } else {
                    None
                };
                if leaf.title.is_empty() {
                    let name = entities
                        .first()
                        .map(|e| display_name(e, self.ctx.store.get(&e.entity_id)))
                        .unwrap_or_else(|| "Calendar".into());
                    leaf.title = name.into();
                }
                rows_model.push(RowData {
                    kind: 6,
                    name: self.ctx.locale.loading.into(),
                    ..RowData::default()
                });
                for e in entities {
                    self.calendars
                        .entry(e.entity_id.clone())
                        .or_default()
                        .push(CalendarRef {
                            rows: rows_model.clone(),
                            slot: slot.clone(),
                            days: *days,
                            title_from: title_from.clone(),
                        });
                }
            }
            CardKind::Weather {
                entity,
                show_current,
                show_forecast,
                forecast_type,
                display,
            } => {
                leaf.kind = 10;
                leaf.show_state = *show_current;
                leaf.show_icon = *show_forecast;
                fill_weather(
                    &mut leaf,
                    entity,
                    display,
                    self.ctx.store.get(&entity.entity_id),
                    self.ctx.icons,
                    self.ctx.translations,
                );
                if let Some(slot) = &slot {
                    self.index
                        .entry(entity.entity_id.clone())
                        .or_default()
                        .push(RowRef::Weather {
                            slot: slot.clone(),
                            entity: entity.clone(),
                            display: display.clone(),
                        });
                }
                if *show_forecast {
                    self.weather
                        .entry(entity.entity_id.clone())
                        .or_default()
                        .push(WeatherRef {
                            rows: rows_model.clone(),
                            wanted: *forecast_type,
                            max_items: forecast_columns(self.width_hint),
                        });
                }
            }
            CardKind::Media { entity } => {
                leaf.kind = 11;
                rows_model.push(RowData {
                    entity_id: entity.entity_id.as_ref().into(),
                    ..RowData::default()
                });
                fill_media(
                    &mut leaf,
                    entity,
                    self.ctx.store.get(&entity.entity_id),
                    self.ctx.icons,
                    self.ctx.translations,
                    self.ctx.artworks.get(&entity.entity_id),
                    hada_core::timefmt::now_unix(),
                );
                if let Some(slot) = &slot {
                    self.index
                        .entry(entity.entity_id.clone())
                        .or_default()
                        .push(RowRef::Media {
                            slot: slot.clone(),
                            entity: entity.clone(),
                        });
                }
                if !self.media.contains(&entity.entity_id) {
                    self.media.push(entity.entity_id.clone());
                }
            }
            CardKind::Picture {
                image,
                entity,
                target,
                action,
                overlay,
            } => {
                leaf.kind = 14;
                // Until the image arrives: a 16:9 frame (album art and cameras are
                // the common pictures; this avoids a jump for most of them).
                leaf.aspect = 9.0 / 16.0;
                let key: Arc<str> = match (entity, image) {
                    (Some(e), _) => e.entity_id.clone(),
                    (None, Some(url)) => format!("picture:{url}").into(),
                    (None, None) => Arc::from(""),
                };
                let row_key = format!("card:{card_id}");
                if action.is_some() {
                    let on = target.as_ref().or(entity.as_ref());
                    self.cards[card_id].row_actions.insert(
                        row_key.clone(),
                        TapAction {
                            entity: on.map(|e| e.entity_id.clone()),
                            name: on.and_then(|e| e.name.clone()),
                            spec: action.clone(),
                        },
                    );
                }
                rows_model.push(RowData {
                    entity_id: row_key.into(),
                    // Tappable: a pressed state and a tap runs the action.
                    active: action.is_some(),
                    ..RowData::default()
                });
                fill_picture(&mut leaf, self.ctx.artworks.get(&key));
                // The bar over the image: rows[1] (name and state) or rows[1..] (icons).
                match overlay {
                    PictureOverlay::None => {}
                    PictureOverlay::Entity {
                        entity: e,
                        name,
                        state,
                    } => {
                        leaf.min = 1.0;
                        leaf.show_name = *name;
                        leaf.show_state = *state;
                        self.push_row(&rows_model, card_id, e, false, None, 0);
                    }
                    PictureOverlay::Glance { entities } => {
                        leaf.min = 2.0;
                        for e in entities {
                            self.push_row(&rows_model, card_id, e, true, None, 0);
                        }
                    }
                }
                if !key.is_empty() {
                    if let Some(slot) = &slot {
                        self.index
                            .entry(key.clone())
                            .or_default()
                            .push(RowRef::Picture { slot: slot.clone() });
                    }
                    let url = if entity.is_some() {
                        None
                    } else {
                        image.clone()
                    };
                    if url.is_none() && key.starts_with("camera.") {
                        self.camera_views.insert((key.clone(), self.view));
                    }
                    if !self.pictures.iter().any(|(k, _)| *k == key) {
                        self.pictures.push((key, url));
                    }
                }
            }
            CardKind::Map {
                entities,
                zoom,
                dark,
                aspect,
            } => {
                leaf.kind = 12;
                leaf.aspect = *aspect;
                let width = self.width_hint.max(160.0).round() as u32;
                let height = (width as f32 * aspect).round().max(1.0) as u32;
                let ids: Vec<&str> = entities.iter().map(|e| &*e.entity_id).collect();
                let key = format!("{zoom}/{width}x{height}/{}", ids.join(","));
                if let Some(slot) = &slot {
                    for e in entities {
                        self.index
                            .entry(e.entity_id.clone())
                            .or_default()
                            .push(RowRef::Map { key: key.clone() });
                    }
                    self.maps.push(MapCard {
                        key,
                        slot: slot.clone(),
                        entities: entities.clone(),
                        zoom: *zoom,
                        style: if *dark {
                            hada_core::map::MapStyle::Dark
                        } else {
                            hada_core::map::MapStyle::Light
                        },
                        width,
                        height,
                    });
                }
            }
            CardKind::CoverWall {
                entity,
                now_playing,
                topic,
                tile,
                names,
                filter,
            } => {
                leaf.kind = 13;
                leaf.min = *tile as f32;
                leaf.show_name = *names;
                let tiles = Rc::new(VecModel::from(Vec::<crate::WallTile>::new()));
                leaf.tiles = ModelRc::from(tiles.clone());
                let wall = self.walls.len();
                for id in [&entity.entity_id, &now_playing.entity_id] {
                    self.index
                        .entry(id.clone())
                        .or_default()
                        .push(RowRef::Wall { wall });
                }
                self.walls.push(WallCard {
                    card_id,
                    slot: slot.clone(),
                    tiles,
                    entity: entity.clone(),
                    now_playing: now_playing.clone(),
                    topic: topic.clone(),
                    items: Vec::new(),
                    urls: Vec::new(),
                    current: None,
                    visible: None,
                    filled: false,
                    filter: *filter,
                    search: WallSearch::default(),
                });
            }
            CardKind::Area { area, controls } => {
                leaf.kind = 14;
                leaf.min = 3.0;
                leaf.aspect = 9.0 / 16.0;
                rows_model.push(RowData {
                    entity_id: format!("card:{card_id}").into(),
                    ..RowData::default()
                });
                let info = self.ctx.areas.get(area);
                if leaf.title.is_empty() {
                    let name = info.map_or(area.as_str(), |a| a.name.as_str());
                    leaf.title = name.into();
                }
                leaf.glyph = glyph_str(
                    info.and_then(|a| a.icon.as_deref())
                        .unwrap_or("mdi:texture-box"),
                );
                if let Some(a) = info {
                    // The area's picture, fetched like a picture card's image.
                    if let Some(p) = &a.picture {
                        let key: Arc<str> = format!("picture:{p}").into();
                        fill_picture(&mut leaf, self.ctx.artworks.get(&key));
                        if let Some(slot) = &slot {
                            self.index
                                .entry(key.clone())
                                .or_default()
                                .push(RowRef::Picture { slot: slot.clone() });
                        }
                        if !self.pictures.iter().any(|(k, _)| *k == key) {
                            self.pictures.push((key, Some(p.clone())));
                        }
                    }
                    for id in &a.entities {
                        let by_class = ["sensor", "binary_sensor", "cover"];
                        if by_class.contains(&domain::domain_of(id))
                            && self.ctx.store.get(id).is_none()
                        {
                            self.area_pending.insert(id.as_str().into());
                        }
                    }
                    let class = |id: &str| {
                        self.ctx
                            .store
                            .get(id)
                            .and_then(|s| s.device_class())
                            .map(str::to_string)
                    };
                    // rows[1..]: one sensor per class (kind 11), alerts (12), toggles (0).
                    for dc in hada_core::area::SENSOR_CLASSES {
                        if let Some(id) = a.entities.iter().find(|id| {
                            id.starts_with("sensor.") && class(id).as_deref() == Some(dc)
                        }) {
                            self.push_row(
                                &rows_model,
                                card_id,
                                &EntityRef::new(id),
                                false,
                                None,
                                11,
                            );
                        }
                    }
                    for id in &a.entities {
                        if id.starts_with("binary_sensor.")
                            && class(id).is_some_and(|c| {
                                hada_core::area::ALERT_CLASSES.contains(&c.as_str())
                            })
                        {
                            self.push_row(
                                &rows_model,
                                card_id,
                                &EntityRef::new(id),
                                false,
                                None,
                                12,
                            );
                        }
                    }
                    let buttons = controls.as_ref().map(|c| c.buttons(a, &class));
                    for (control, ids) in buttons.into_iter().flatten() {
                        let button = Rc::new(AreaButton { control, ids });
                        let mut row = RowData {
                            entity_id: format!("{AREA_BUTTON}{}", self.area_buttons.len()).into(),
                            control: ControlKind::Toggle,
                            ..RowData::default()
                        };
                        fill_area_button(&mut row, &button, self.ctx.store, self.ctx.icons);
                        for id in &button.ids {
                            let row = RowRef::AreaButton {
                                model: rows_model.clone(),
                                index: rows_model.row_count(),
                                button: button.clone(),
                            };
                            self.index.entry(id.clone()).or_default().push(row);
                        }
                        rows_model.push(row);
                        self.area_buttons.push(button);
                    }
                    for id in a.entities.iter().filter(|_| controls.is_none()) {
                        if hada_core::area::TOGGLE_DOMAINS.contains(&domain::domain_of(id)) {
                            self.push_row(&rows_model, card_id, &EntityRef::new(id), true, None, 0);
                        }
                    }
                }
            }
            CardKind::History { entities, hours } => {
                self.graph(
                    &mut leaf,
                    slot,
                    crate::graph::GraphSpec::History {
                        entities: entities.clone(),
                        hours: *hours,
                    },
                );
            }
            CardKind::Statistics {
                entities,
                days,
                period,
                stat,
                chart,
            } => {
                self.graph(
                    &mut leaf,
                    slot,
                    crate::graph::GraphSpec::Statistics {
                        entities: entities.clone(),
                        days: *days,
                        period: period.clone(),
                        stat: stat.clone(),
                        chart: *chart,
                    },
                );
            }
            CardKind::Unsupported { entities } => {
                leaf.kind = 8;
                for e in entities {
                    self.push_row(&rows_model, card_id, e, false, None, 5);
                }
            }
            CardKind::Grid { .. } => unreachable!("grids are handled in card()"),
        }
        leaf
    }

    fn graph(
        &mut self,
        leaf: &mut LeafCard,
        slot: Option<CardSlot>,
        spec: crate::graph::GraphSpec,
    ) {
        if !spec.is_feature() {
            leaf.kind = 16;
        }
        let Some(slot) = slot else { return };
        let g = crate::graph::GraphRef {
            slot,
            spec,
            card_id: leaf.card_id as usize,
            view: self.view,
            width: self.width_hint.max(200.0),
            plot_width: None,
        };
        crate::graph::fill(
            leaf,
            &g,
            &crate::graph::Sources {
                store: self.ctx.store,
                history: self.ctx.history,
                statistics: self.ctx.statistics,
                forecasts: self.ctx.forecasts,
                translations: self.ctx.translations,
                locale: self.ctx.locale,
                now: hada_core::timefmt::now_unix(),
            },
        );
        self.graphs.push(g);
    }

    fn push_entities_row(&mut self, rows_model: &Rc<VecModel<RowData>>, card_id: usize, r: &Row) {
        match r {
            Row::Entity {
                entity,
                action_name,
                secondary_info,
                tap_action,
            } => {
                let idx = rows_model.row_count();
                let mut row = self.entity_row(entity, true, action_name.as_deref(), 0);
                if let Some(s) = secondary_info {
                    row.secondary = secondary_text(s, self.ctx.store.get(&entity.entity_id)).into();
                }
                if let Some(a) = tap_action {
                    row.tappable = matches!(a.unconfirmed(), ActionSpec::Navigate(_));
                    self.cards[card_id]
                        .row_actions
                        .insert(entity.entity_id.to_string(), TapAction::on(entity, a));
                }
                rows_model.push(row);
                self.index
                    .entry(entity.entity_id.clone())
                    .or_default()
                    .push(RowRef::Row {
                        model: rows_model.clone(),
                        index: idx,
                        spec: RowSpec {
                            entity: entity.clone(),
                            interactive: true,
                            action_name: action_name.clone(),
                            attribute: None,
                            hide: None,
                            state_content: Vec::new(),
                            tint: None,
                        },
                    });
            }
            Row::Section { label } => rows_model.push(RowData {
                kind: 1,
                name: label.as_deref().unwrap_or("").into(),
                ..RowData::default()
            }),
            Row::Divider => rows_model.push(RowData {
                kind: 2,
                ..RowData::default()
            }),
            Row::Button {
                name,
                icon,
                action_name,
                action,
            } => {
                let key = format!("row:{card_id}:{}", rows_model.row_count());
                self.cards[card_id].row_actions.insert(
                    key.clone(),
                    TapAction {
                        entity: None,
                        name: name.clone(),
                        spec: action.clone(),
                    },
                );
                rows_model.push(RowData {
                    kind: 3,
                    entity_id: key.into(),
                    name: name.as_deref().unwrap_or("").into(),
                    glyph: icon.as_deref().map(glyph_str).unwrap_or_default(),
                    action_name: action_name.as_deref().unwrap_or("Run").into(),
                    ..RowData::default()
                });
            }
            Row::Attribute {
                entity,
                attribute,
                prefix,
                suffix,
            } => {
                let idx = rows_model.row_count();
                let spec = RowSpec {
                    entity: entity.clone(),
                    interactive: false,
                    action_name: None,
                    attribute: Some(format!(
                        "{}\u{1}{}\u{1}{}",
                        prefix.as_deref().unwrap_or(""),
                        attribute,
                        suffix.as_deref().unwrap_or("")
                    )),
                    hide: None,
                    state_content: Vec::new(),
                    tint: None,
                };
                let mut row = RowData {
                    kind: 5,
                    ..RowData::default()
                };
                fill_row(
                    &mut row,
                    &spec,
                    self.ctx.store.get(&entity.entity_id),
                    self.ctx.icons,
                    self.ctx.translations,
                );
                rows_model.push(row);
                self.index
                    .entry(entity.entity_id.clone())
                    .or_default()
                    .push(RowRef::Row {
                        model: rows_model.clone(),
                        index: idx,
                        spec,
                    });
            }
            Row::Weblink { name, url } => rows_model.push(RowData {
                kind: 4,
                name: name.as_deref().unwrap_or(url).into(),
                state_text: url.as_str().into(),
                ..RowData::default()
            }),
            Row::Buttons(list) => {
                for e in list {
                    self.push_row(rows_model, card_id, e, true, None, 0);
                }
            }
        }
    }

    fn push_row(
        &mut self,
        rows_model: &Rc<VecModel<RowData>>,
        _card_id: usize,
        entity: &EntityRef,
        interactive: bool,
        action_name: Option<&str>,
        kind: i32,
    ) {
        let spec = RowSpec {
            entity: entity.clone(),
            interactive,
            action_name: action_name.map(str::to_string),
            attribute: None,
            hide: None,
            state_content: Vec::new(),
            tint: None,
        };
        self.push_row_spec(rows_model, spec, kind);
    }

    /// A row with its own spec (for options `push_row` has no parameter for).
    fn push_row_spec(&mut self, rows_model: &Rc<VecModel<RowData>>, spec: RowSpec, kind: i32) {
        let mut row = RowData {
            kind,
            ..RowData::default()
        };
        fill_row(
            &mut row,
            &spec,
            self.ctx.store.get(&spec.entity.entity_id),
            self.ctx.icons,
            self.ctx.translations,
        );
        let index = rows_model.row_count();
        rows_model.push(row);
        self.index
            .entry(spec.entity.entity_id.clone())
            .or_default()
            .push(RowRef::Row {
                model: rows_model.clone(),
                index,
                spec,
            });
    }

    fn entity_row(
        &self,
        entity: &EntityRef,
        interactive: bool,
        action_name: Option<&str>,
        kind: i32,
    ) -> RowData {
        let spec = RowSpec {
            entity: entity.clone(),
            interactive,
            action_name: action_name.map(str::to_string),
            attribute: None,
            hide: None,
            state_content: Vec::new(),
            tint: None,
        };
        let mut row = RowData {
            kind,
            ..RowData::default()
        };
        fill_row(
            &mut row,
            &spec,
            self.ctx.store.get(&entity.entity_id),
            self.ctx.icons,
            self.ctx.translations,
        );
        row
    }

    fn feature_data(
        &self,
        entity: &EntityRef,
        feature: &Feature,
        color: Option<Rgb>,
    ) -> FeatureData {
        let mut f = FeatureData::default();
        fill_feature(
            &mut f,
            entity,
            feature,
            self.ctx.store.get(&entity.entity_id),
            self.ctx.icons,
            self.ctx.translations,
        );
        fill_options(
            &mut f,
            entity,
            feature,
            self.ctx.store.get(&entity.entity_id),
            self.ctx.favorites,
        );
        fill_tint(
            &mut f,
            entity,
            feature,
            self.ctx.store.get(&entity.entity_id),
            color,
        );
        f
    }
}

fn apply_grid(leaf: &mut LeafCard, c: &CardNode, in_sections: bool) {
    // grid_options only apply inside sections; masonry cards always fill their column.
    leaf.span = if in_sections {
        c.grid.columns.clamp(1, 12) as i32
    } else {
        12
    };
    leaf.fixed_rows = if in_sections {
        c.grid.rows.unwrap_or(0) as i32
    } else {
        0
    };
}

pub fn glyph_str(icon: &str) -> SharedString {
    let mut s = SharedString::new();
    s.push_str(mdi::glyph(icon).encode_utf8(&mut [0u8; 4]));
    s
}

pub fn display_name(entity: &EntityRef, st: Option<&EntityState>) -> String {
    if let Some(n) = &entity.name {
        return n.clone();
    }
    if let Some(n) = st.and_then(|s| s.friendly_name()) {
        return n.to_string();
    }
    let tail = entity
        .entity_id
        .split_once('.')
        .map(|(_, t)| t)
        .unwrap_or(&entity.entity_id);
    tail.replace('_', " ")
}

fn secondary_text(kind: &str, st: Option<&EntityState>) -> String {
    let Some(st) = st else { return String::new() };
    let now = hada_core::timefmt::now_unix();
    match kind {
        "last-changed" | "last_changed" => hada_core::timefmt::relative(st.last_changed, now),
        "last-updated" | "last_updated" => hada_core::timefmt::relative(st.last_updated, now),
        "entity-id" | "entity_id" => String::new(),
        other => st.attr_str(other).map(str::to_string).unwrap_or_default(),
    }
}

pub fn header_state(ids: &[Arc<str>], store: &StateStore) -> bool {
    ids.iter().any(|id| {
        store
            .get(id)
            .is_some_and(|s| domain::is_active(domain::domain_of(id), &s.state))
    })
}

fn slider_kind(k: CoreSliderKind) -> SliderKind {
    match k {
        CoreSliderKind::BrightnessPct => SliderKind::BrightnessPct,
        CoreSliderKind::FanPercentage => SliderKind::FanPercentage,
        CoreSliderKind::CoverPosition => SliderKind::CoverPosition,
        CoreSliderKind::CoverTilt => SliderKind::CoverTilt,
        CoreSliderKind::Number => SliderKind::Number,
        CoreSliderKind::Temperature => SliderKind::Temperature,
        CoreSliderKind::Humidity => SliderKind::Humidity,
        CoreSliderKind::ColorTemp => SliderKind::ColorTemp,
        CoreSliderKind::Hue => SliderKind::Hue,
        CoreSliderKind::Saturation => SliderKind::Saturation,
        CoreSliderKind::Volume => SliderKind::Volume,
    }
}

fn control_kind(c: &Control) -> ControlKind {
    match c {
        Control::None => ControlKind::None,
        Control::Toggle => ControlKind::Toggle,
        Control::Slider(_) => ControlKind::Slider,
        Control::OpenCloseStop => ControlKind::OpenCloseStop,
        Control::Press => ControlKind::Press,
        Control::Run => ControlKind::Run,
        Control::Install => ControlKind::Install,
        Control::Select => ControlKind::Select,
        Control::ModeButtons => ControlKind::ModeButtons,
        Control::HueSaturation => ControlKind::HueSaturation,
        Control::ColorFavorites => ControlKind::ColorFavorites,
        Control::PositionButtons => ControlKind::PositionButtons,
        Control::OpenDoor => ControlKind::OpenDoor,
        Control::TrendGraph => ControlKind::TrendGraph,
        Control::BarGauge(_) => ControlKind::BarGauge,
        Control::Forecast => ControlKind::Forecast,
        Control::Playback => ControlKind::Playback,
        Control::VolumeButtons(_) => ControlKind::VolumeButtons,
    }
}

/// Recompute everything state-dependent in a row.
pub fn fill_row(
    row: &mut RowData,
    spec: &RowSpec,
    st: Option<&EntityState>,
    icons: &IconResolver,
    tr: Option<&Translations>,
) {
    let id = &*spec.entity.entity_id;
    let domain = domain::domain_of(id);
    row.entity_id = id.into();
    row.name = display_name(&spec.entity, st).into();
    row.glyph = glyph_str(&icons.resolve(id, st, spec.entity.icon.as_deref()));
    row.action_name = spec.action_name.as_deref().unwrap_or("").into();
    match st {
        Some(s) => {
            row.unavailable = s.is_unavailable();
            row.active = domain::is_active(domain, &s.state);
            row.state_text = if let Some(attr) = &spec.attribute {
                let mut parts = attr.split('\u{1}');
                let prefix = parts.next().unwrap_or("");
                let name = parts.next().unwrap_or("");
                let suffix = parts.next().unwrap_or("");
                let v = s.attributes.get(name).map(|v| match v {
                    serde_json::Value::String(x) => x.clone(),
                    other => other.to_string(),
                });
                format!("{prefix}{}{suffix}", v.unwrap_or_else(|| "—".into())).into()
            } else if !spec.state_content.is_empty() {
                let now = hada_core::timefmt::now_unix();
                domain::state_content_text(id, &row.name, s, &spec.state_content, now, tr).into()
            } else {
                domain::format_state_tr(id, s, hada_core::timefmt::now_unix(), tr).into()
            };
            row.value = s.numeric_state().unwrap_or(0.0) as f32;
        }
        None => {
            row.unavailable = true;
            row.active = false;
            row.state_text = "—".into();
            row.value = 0.0;
        }
    }
    row.pending = false;
    if let Some(tint) = spec.tint {
        row.tint = match tint {
            Tint::Tile(c) => color(state_color::tile(id, st, c)),
            Tint::Badge(c) => color(state_color::badge(id, st, c)),
            // Transparent: the text's colour.
            Tint::Heading(c) => state_color::heading_badge(id, st, c)
                .map(color)
                .unwrap_or_default(),
        };
    }
    if let Some((hide_name, hide_state, hide_icon)) = spec.hide {
        if hide_name {
            row.name = SharedString::default();
        }
        if hide_state {
            row.state_text = SharedString::default();
        }
        if hide_icon {
            row.glyph = SharedString::default();
        }
    }
    let control = if spec.interactive && spec.attribute.is_none() {
        domain::primary_control(id, st)
    } else {
        Control::None
    };
    row.control = control_kind(&control);
    if let Control::Slider(sl) = &control {
        row.slider_kind = slider_kind(sl.kind);
        row.value = sl.value as f32;
        row.min = sl.min as f32;
        row.max = sl.max as f32;
        row.step = sl.step as f32;
        row.unit = sl.unit.as_ref().into();
    }
}

/// A favourites row's colours (after `fill_feature`; nothing for other kinds).
pub fn fill_options(
    f: &mut FeatureData,
    entity: &EntityRef,
    feature: &Feature,
    st: Option<&EntityState>,
    favorites: &hada_core::favorites::EntityOptions,
) {
    let id = &*entity.entity_id;
    if let (
        Feature::Modes {
            list: ModeList::TimerPreset,
            ..
        },
        Some(s),
    ) = (feature, st)
    {
        let presets = favorites.modes(id, s, ModeList::TimerPreset, &[]);
        if presets.is_empty() {
            f.kind = ControlKind::None;
        }
        let buttons = presets.iter().map(|p| ModeButton {
            label: mode_label(None, "timer", ModeList::TimerPreset, p).into(),
            value: p.as_str().into(),
            ..Default::default()
        });
        set_rows(&mut f.buttons, buttons.collect());
        return;
    }
    if let (Feature::Modes { list, .. }, Some(s)) = (feature, st) {
        for i in 0..f.buttons.row_count() {
            let Some(mut b) = f.buttons.row_data(i) else {
                continue;
            };
            let disabled = favorites.mode_disabled(id, s, *list, &b.value);
            if b.disabled != disabled {
                b.disabled = disabled;
                f.buttons.set_row_data(i, b);
            }
        }
    }
    if let (Feature::LockOpenDoor, Some(s)) = (feature, st) {
        f.available = !favorites.mode_disabled(id, s, ModeList::LockCommand, "open");
    }
    if let (ControlKind::PositionButtons, Feature::CoverFavorites { tilt }) = (f.kind, feature) {
        let (attr, slider) = match tilt {
            true => ("current_tilt_position", SliderKind::CoverTilt),
            false => ("current_position", SliderKind::CoverPosition),
        };
        f.slider_kind = slider;
        let current = st.and_then(|s| s.attr_f64(attr));
        let buttons: Vec<ModeButton> = favorites
            .positions_for(&entity.entity_id, *tilt)
            .into_iter()
            .map(|p| ModeButton {
                label: format!("{p}%").into(),
                value: p.to_string().into(),
                selected: current == Some(f64::from(p)),
                ..Default::default()
            })
            .collect();
        // An empty list in the registry: nothing, as in HA.
        if buttons.is_empty() {
            f.kind = ControlKind::None;
        }
        set_rows(&mut f.buttons, buttons);
        return;
    }
    if f.kind != ControlKind::ColorFavorites {
        return;
    }
    let colors: Vec<slint::Color> =
        hada_core::favorites::colors_for(&favorites.colors, &entity.entity_id, st)
            .iter()
            .map(|c| {
                let [r, g, b] = c.display_rgb();
                slint::Color::from_rgb_u8(r, g, b)
            })
            .collect();
    // No favourites (a light without a registry entry): nothing, as in HA.
    if colors.is_empty() {
        f.kind = ControlKind::None;
    }
    set_rows(&mut f.colors, colors);
}

/// A feature's colour, from the tile's `color` and the entity's state.
pub fn fill_tint(
    f: &mut FeatureData,
    entity: &EntityRef,
    feature: &Feature,
    st: Option<&EntityState>,
    tile_color: Option<Rgb>,
) {
    f.tint = color(state_color::feature(
        feature,
        &entity.entity_id,
        st,
        tile_color,
    ));
}

pub fn fill_feature(
    f: &mut FeatureData,
    entity: &EntityRef,
    feature: &Feature,
    st: Option<&EntityState>,
    icons: &IconResolver,
    translations: Option<&Translations>,
) {
    let id = &*entity.entity_id;
    f.entity_id = id.into();
    f.available = st.is_some_and(|s| !s.is_unavailable());
    f.on = st.is_some_and(|s| domain::is_active(domain::domain_of(id), &s.state));
    f.pending = false;
    let control = domain::feature_control(id, feature, st);
    f.kind = control_kind(&control);
    if let Control::BarGauge(value) = control {
        f.value = value as f32;
    }
    if let Control::Slider(sl) = &control {
        f.slider_kind = slider_kind(sl.kind);
        f.value = sl.value as f32;
        f.min = sl.min as f32;
        f.max = sl.max as f32;
        f.step = sl.step as f32;
        f.unit = sl.unit.as_ref().into();
    }
    if let Some(s) = st {
        match &control {
            Control::Slider(sl) => match sl.kind {
                CoreSliderKind::ColorTemp => {
                    f.track = kelvin_track(sl.min, sl.max);
                }
                CoreSliderKind::Hue => f.track = hue_track(),
                CoreSliderKind::Saturation => f.track = saturation_track(sl_hue(s)),
                _ => {}
            },
            Control::HueSaturation => {
                f.value = domain::hue_slider(s).value as f32;
                f.value2 = domain::saturation_slider(s).value as f32;
                f.track = hue_track();
                f.track2 = saturation_track(sl_hue(s));
            }
            _ => {}
        }
    }
    if let Feature::SelectOptions = feature {
        f.label = st.map(|s| s.state.as_str()).unwrap_or("—").into();
    }
    if let Feature::Modes { list, only, .. } = feature {
        let domain = domain::domain_of(id);
        let current = st.and_then(|s| domain::mode_current(s, *list));
        f.mode_list = list.index();
        // Dropdown: "Preset: Eco", as HA's select shows the list's name and its value.
        f.label = match current {
            Some(m) => format!(
                "{}: {}",
                mode_list_name(translations, *list),
                mode_label(translations, domain, *list, m)
            ),
            None => mode_list_name(translations, *list),
        }
        .into();
        // A timer's presets come with the registry entries (`fill_options`).
        if *list == ModeList::TimerPreset {
            return;
        }
        let buttons: Vec<ModeButton> = st
            .map(|s| domain::offered_modes(s, *list, only))
            .unwrap_or_default()
            .iter()
            .map(|m| ModeButton {
                glyph: glyph_str(&icons.mode_icon(domain, *list, m)),
                label: mode_label(translations, domain, *list, m).into(),
                value: m.as_str().into(),
                selected: current == Some(m.as_str()),
                ..Default::default()
            })
            .collect();
        set_rows(&mut f.buttons, buttons);
    }
    // fan-speed as buttons: one per speed, off first; a tap sends the
    // speed's percentage (`value`) as the slider does.
    if let (Control::ModeButtons, Feature::FanSpeed { .. }, Some(s)) = (&control, feature, st) {
        f.slider_kind = SliderKind::FanPercentage;
        let current = domain::fan_current_speed(s);
        let buttons: Vec<ModeButton> = domain::fan_speeds(s)
            .unwrap_or_default()
            .iter()
            .map(|speed| {
                let icon = domain::fan_speed_icon(s, speed);
                ModeButton {
                    glyph: icon.map(glyph_str).unwrap_or_default(),
                    label: if icon.is_none() {
                        speed.as_str().into()
                    } else {
                        SharedString::new()
                    },
                    value: domain::fan_speed_percentage(s, speed).to_string().into(),
                    selected: *speed == current,
                    ..Default::default()
                }
            })
            .collect();
        set_rows(&mut f.buttons, buttons);
    }
    if let Feature::Button { action_name } = feature {
        f.label = action_name.as_deref().unwrap_or("").into();
    }
    if let (Control::VolumeButtons(sl), Feature::MediaVolumeButtons { show_mute, .. }) =
        (&control, feature)
    {
        f.value = sl.value as f32;
        f.step = sl.step as f32;
        f.available = st.is_some_and(hada_core::media::is_powered);
        f.can_mute = *show_mute && st.is_some_and(|s| hada_core::media::MediaFeatures::of(s).mute);
        f.muted = st
            .and_then(|s| s.attr_bool("is_volume_muted"))
            .unwrap_or(false);
    }
    if let (
        Control::Playback,
        Feature::MediaPlayback {
            controls,
            hide_disabled,
        },
        Some(s),
    ) = (&control, feature, st)
    {
        let all = hada_core::media::playback_buttons(s, controls.as_deref(), *hide_disabled);
        let mut narrow = 0;
        let buttons: Vec<ModeButton> = all
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let rank_narrow = if b.track {
                    -1
                } else {
                    narrow += 1;
                    narrow - 1
                };
                ModeButton {
                    glyph: glyph_str(b.icon),
                    disabled: b.disabled,
                    rank: i as i32,
                    rank_narrow,
                    ..Default::default()
                }
            })
            .collect();
        f.count_narrow = narrow;
        f.kind = if buttons.is_empty() {
            ControlKind::None
        } else {
            ControlKind::Playback
        };
        set_rows(&mut f.buttons, buttons);
    }
    if let Feature::MediaPlayerVolumeSlider = feature {
        // Volume only works while the player is on.
        f.available = st.is_some_and(hada_core::media::is_powered);
        f.can_mute = st.is_some_and(|s| hada_core::media::MediaFeatures::of(s).mute);
        f.muted = st
            .and_then(|s| s.attr_bool("is_volume_muted"))
            .unwrap_or(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hada_core::timefmt::LOCALE_IT;
    use serde_json::json;

    #[test]
    fn fan_speed_buttons() {
        let entity = EntityRef::new("fan.f");
        let feature = Feature::FanSpeed { style: None };
        let fan = |step: f64| {
            EntityState::new("on")
                .with_attr("supported_features", json!(1))
                .with_attr("percentage", json!(40))
                .with_attr("percentage_step", json!(step))
        };
        let mut f = FeatureData::default();
        let fill = |f: &mut FeatureData, s: &EntityState| {
            fill_feature(
                f,
                &entity,
                &feature,
                Some(s),
                &IconResolver::default(),
                None,
            )
        };
        fill(&mut f, &fan(100.0 / 3.0));
        assert_eq!(f.kind, ControlKind::ModeButtons);
        assert_eq!(f.slider_kind, SliderKind::FanPercentage);
        let b: Vec<ModeButton> = f.buttons.iter().collect();
        let values: Vec<&str> = b.iter().map(|b| b.value.as_str()).collect();
        assert_eq!(values, ["0", "33", "66", "100"]);
        assert_eq!(b[0].glyph, glyph_str("mdi:fan-off"));
        assert!(b[1].selected && !b[2].selected && b[1].label.is_empty());
        // Numbered speeds show their number instead of an icon.
        fill(&mut f, &fan(20.0));
        let b: Vec<ModeButton> = f.buttons.iter().collect();
        assert_eq!(b.len(), 6);
        assert_eq!((b[2].label.as_str(), b[2].glyph.as_str()), ("2", ""));
        assert!(b[2].selected);
        assert_eq!(b[5].value, "100");
    }

    #[test]
    fn volume_feature_follows_the_player() {
        let entity = EntityRef::new("media_player.avr");
        let feature = Feature::MediaPlayerVolumeSlider;
        // VOLUME_SET (4) | VOLUME_MUTE (8)
        let on = EntityState::new("playing")
            .with_attr("supported_features", json!(12))
            .with_attr("volume_level", json!(0.4))
            .with_attr("is_volume_muted", json!(true));
        let mut f = FeatureData::default();
        fill_feature(
            &mut f,
            &entity,
            &feature,
            Some(&on),
            &IconResolver::default(),
            None,
        );
        assert_eq!(f.kind, ControlKind::Slider);
        assert_eq!(f.slider_kind, SliderKind::Volume);
        assert_eq!(f.value, 40.0);
        assert!(f.available && f.can_mute && f.muted);

        let mut off = on.clone();
        off.state = "off".into();
        fill_feature(
            &mut f,
            &entity,
            &feature,
            Some(&off),
            &IconResolver::default(),
            None,
        );
        assert!(!f.available, "no volume while the player is off");

        let no_mute = EntityState::new("on").with_attr("supported_features", json!(4));
        fill_feature(
            &mut f,
            &entity,
            &feature,
            Some(&no_mute),
            &IconResolver::default(),
            None,
        );
        assert!(f.available && !f.can_mute && !f.muted);
    }

    #[test]
    fn light_colour_features() {
        let entity = EntityRef::new("light.strip");
        let st = EntityState::new("on")
            .with_attr("supported_color_modes", json!(["color_temp", "hs"]))
            .with_attr("color_mode", json!("hs"))
            .with_attr("hs_color", json!([120.0, 50.0]))
            .with_attr("min_color_temp_kelvin", json!(2000))
            .with_attr("max_color_temp_kelvin", json!(6000));
        let icons = IconResolver::default();
        let mut f = FeatureData::default();
        fill_feature(
            &mut f,
            &entity,
            &Feature::LightColorTemp,
            Some(&st),
            &icons,
            None,
        );
        assert_eq!(
            (f.kind, f.slider_kind),
            (ControlKind::Slider, SliderKind::ColorTemp)
        );
        assert!(
            f.value < f.min,
            "no temperature while in colour mode: no thumb"
        );
        assert!(!f.track.hue);
        // Warm on the left, cool on the right.
        assert!(f.track.c0.blue() < f.track.c4.blue());
        let hs = Feature::LightColor {
            controls: ColorControls::HueSaturation,
        };
        let mut f = FeatureData::default();
        fill_feature(&mut f, &entity, &hs, Some(&st), &icons, None);
        assert_eq!(f.kind, ControlKind::HueSaturation);
        assert_eq!((f.value, f.value2), (120.0, 50.0));
        assert!(f.track.hue);
        // Saturation: white to the light's hue (green).
        assert_eq!(f.track2.c0, slint::Color::from_rgb_u8(255, 255, 255));
        assert_eq!(f.track2.c4, slint::Color::from_rgb_u8(0, 255, 0));
        let fx = Feature::Modes {
            list: ModeList::Effect,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        let st = st
            .with_attr("supported_features", json!(4))
            .with_attr("effect_list", json!(["none", "candle"]))
            .with_attr("effect", json!("candle"));
        fill_feature(&mut f, &entity, &fx, Some(&st), &icons, None);
        assert_eq!(
            (f.kind, f.label.as_str()),
            (ControlKind::Select, "Effect: candle")
        );
    }

    #[test]
    fn media_playback_and_volume_buttons() {
        let entity = EntityRef::new("media_player.m");
        // PLAY | PAUSE | PREVIOUS | NEXT | TURN_ON | TURN_OFF | VOLUME_SET | VOLUME_MUTE
        let st = EntityState::new("playing")
            .with_attr(
                "supported_features",
                json!(1 | 4 | 8 | 16 | 32 | 128 | 256 | 16384),
            )
            .with_attr("volume_level", json!(0.3));
        let icons = IconResolver::default();
        let mut f = FeatureData::default();
        let pb = Feature::MediaPlayback {
            controls: None,
            hide_disabled: false,
        };
        fill_feature(&mut f, &entity, &pb, Some(&st), &icons, None);
        assert_eq!(f.kind, ControlKind::Playback);
        let b: Vec<_> = f.buttons.iter().collect();
        assert_eq!(b.len(), 4);
        assert_eq!(b[2].glyph, glyph_str("mdi:pause"));
        // A narrow tile keeps power and play/pause, in that order.
        assert_eq!(f.count_narrow, 2);
        let ranks: Vec<_> = b.iter().map(|b| (b.rank, b.rank_narrow)).collect();
        assert_eq!(ranks, [(0, 0), (1, -1), (2, 1), (3, -1)]);
        let vol = Feature::MediaVolumeButtons {
            step: 10,
            show_mute: false,
        };
        let mut f = FeatureData::default();
        fill_feature(&mut f, &entity, &vol, Some(&st), &icons, None);
        assert_eq!(f.kind, ControlKind::VolumeButtons);
        assert_eq!((f.value, f.step), (30.0, 10.0));
        assert!(f.available && !f.can_mute, "show_mute_button: false");
    }

    #[test]
    fn light_favourites() {
        use hada_core::favorites::{EntityOptions, FavoriteColors, LightColor};
        let st = EntityState::new("on")
            .with_attr("supported_color_modes", json!(["color_temp"]))
            .with_attr("min_color_temp_kelvin", json!(2000))
            .with_attr("max_color_temp_kelvin", json!(6500));
        let mut favs = FavoriteColors::new();
        favs.insert(
            "light.a".into(),
            Some(vec![
                LightColor::Rgb([1, 2, 3]),
                LightColor::Hs(120.0, 100.0),
            ]),
        );
        favs.insert("light.b".into(), None);
        let fill = |id: &str| {
            let entity = EntityRef::new(id);
            let mut f = FeatureData::default();
            fill_feature(
                &mut f,
                &entity,
                &Feature::LightColorFavorites,
                Some(&st),
                &IconResolver::default(),
                None,
            );
            let favorites = EntityOptions {
                colors: favs.clone(),
                ..Default::default()
            };
            let feature = Feature::LightColorFavorites;
            fill_options(&mut f, &entity, &feature, Some(&st), &favorites);
            f
        };
        let a = fill("light.a");
        assert_eq!(a.kind, ControlKind::ColorFavorites);
        let colors: Vec<_> = a.colors.iter().collect();
        assert_eq!(
            colors,
            [
                slint::Color::from_rgb_u8(1, 2, 3),
                slint::Color::from_rgb_u8(0, 255, 0)
            ]
        );
        assert_eq!(fill("light.b").colors.row_count(), 4, "HA's defaults");
        assert_eq!(fill("light.c").kind, ControlKind::None, "no registry entry");
    }

    #[test]
    fn climate_mode_features() {
        let entity = EntityRef::new("climate.ac");
        let st = EntityState::new("cool")
            .with_attr("hvac_modes", json!(["off", "heat", "cool", "dry"]))
            .with_attr("preset_modes", json!(["none", "eco"]))
            .with_attr("preset_mode", json!("eco"));
        let mut tr = Translations::default();
        tr.resources.insert(
            "component.climate.entity_component._.state_attributes.preset_mode.state.eco".into(),
            "Eco".into(),
        );
        let icons = IconResolver::default();
        let mut f = FeatureData::default();
        // Icons: the modes the card names, in its order, the current one selected.
        let hvac = Feature::Modes {
            list: ModeList::Hvac,
            style: ModeStyle::Icons,
            only: vec!["cool".into(), "off".into(), "fan_only".into()],
        };
        fill_feature(&mut f, &entity, &hvac, Some(&st), &icons, Some(&tr));
        assert_eq!(f.kind, ControlKind::ModeButtons);
        assert_eq!(f.mode_list, ModeList::Hvac.index());
        let b: Vec<_> = f.buttons.iter().collect();
        assert_eq!(b.len(), 2, "fan_only is not one of the entity's modes");
        assert_eq!((b[0].value.as_str(), b[0].selected), ("cool", true));
        assert_eq!(b[0].glyph, glyph_str("mdi:snowflake"));
        assert_eq!((b[1].value.as_str(), b[1].selected), ("off", false));
        // Dropdown: the list's name and the current mode, translated.
        let preset = Feature::Modes {
            list: ModeList::Preset,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        fill_feature(&mut f, &entity, &preset, Some(&st), &icons, Some(&tr));
        assert_eq!(f.kind, ControlKind::Select);
        assert_eq!(f.label, "Preset: Eco");
        assert_eq!(f.mode_list, ModeList::Preset.index());
        // No fan modes: nothing to show.
        let fan = Feature::Modes {
            list: ModeList::Fan,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        fill_feature(&mut f, &entity, &fan, Some(&st), &icons, Some(&tr));
        assert_eq!(f.kind, ControlKind::None);
    }

    #[test]
    fn select_rows_and_feature() {
        let entity = EntityRef::new("select.apple_music_repeat");
        let st = EntityState::new("all")
            .with_attr("friendly_name", json!("Repeat"))
            .with_attr("options", json!(["off", "one", "all"]));
        let spec = RowSpec {
            entity: entity.clone(),
            interactive: true,
            action_name: None,
            attribute: None,
            hide: None,
            state_content: Vec::new(),
            tint: None,
        };
        let mut row = RowData::default();
        fill_row(&mut row, &spec, Some(&st), &IconResolver::default(), None);
        assert_eq!(row.control, ControlKind::Select);
        assert_eq!(row.state_text, "all");
        assert_eq!(row.glyph, glyph_str("mdi:format-list-bulleted"));
        assert!(!row.active);
        let mut f = FeatureData::default();
        fill_feature(
            &mut f,
            &entity,
            &Feature::SelectOptions,
            Some(&st),
            &IconResolver::default(),
            None,
        );
        assert_eq!(f.kind, ControlKind::Select);
        assert_eq!(f.label, "all");
        assert!(f.available);
    }

    #[test]
    fn tile_state_content_row() {
        let spec = RowSpec {
            entity: EntityRef::new("sensor.np"),
            interactive: false,
            action_name: None,
            attribute: None,
            hide: None,
            state_content: vec!["state".into(), "artist".into()],
            tint: None,
        };
        let st = EntityState::new("Lumen").with_attr("artist", serde_json::json!("Tessellate"));
        let mut row = RowData::default();
        fill_row(&mut row, &spec, Some(&st), &IconResolver::default(), None);
        assert_eq!(row.state_text, "Lumen · Tessellate");
    }

    #[test]
    fn cover_wall_card_is_built() {
        let cfg = hada_core::lovelace::LovelaceConfig::from_yaml_str(include_str!(
            "../../../tests/fixtures/dashboard.yaml"
        ))
        .unwrap();
        let dash = hada_core::normalise::normalise(&cfg);
        let store = StateStore::new();
        let icons = IconResolver::default();
        let artworks = HashMap::new();
        let built = build(
            &dash,
            Ctx {
                store: &store,
                icons: &icons,
                translations: None,
                locale: &LOCALE_IT,
                artworks: &artworks,
                screen_width: 900.0,
                history: &HashMap::new(),
                statistics: &HashMap::new(),
                forecasts: &Default::default(),
                templates: &Default::default(),
                areas: &HashMap::new(),
                favorites: &Default::default(),
            },
            900.0,
        );
        assert_eq!(built.walls.len(), 1);
        let w = &built.walls[0];
        assert_eq!(&*w.entity.entity_id, "sensor.apple_music_albums");
        assert_eq!(w.topic, hada_core::wall::DEFAULT_TOPIC);
        assert_eq!(w.tiles.row_count(), 0, "tiles come with the state");
        // Both sensors lead back to the wall.
        for id in [
            "sensor.apple_music_albums",
            "sensor.apple_music_now_playing",
        ] {
            assert!(built.index[id]
                .iter()
                .any(|r| matches!(r, RowRef::Wall { wall: 0 })));
        }
        let mut leaf = LeafCard::default();
        w.slot.as_ref().unwrap().update(|l| leaf = l.clone());
        assert_eq!(leaf.kind, 13);
        assert_eq!(leaf.min, 120.0);
        assert!(leaf.show_name);
        assert_eq!(leaf.title, "Albums");
    }

    #[test]
    fn forecast_columns_fit_the_card() {
        assert_eq!(forecast_columns(100.0), 1);
        assert_eq!(forecast_columns(441.0), 6);
        assert_eq!(forecast_columns(2000.0), FORECAST_MAX_COLUMNS);
    }

    #[test]
    fn daily_forecast_rows() {
        let items = hada_core::weather::parse_forecast(&json!([
            // Midday UTC is the same weekday in every time zone from -11 to +11.
            {"datetime": "2026-11-09T12:00:00+00:00", "condition": "rainy", "temperature": 12.4, "templow": 7.6},
            {"datetime": "2026-11-10T12:00:00+00:00", "condition": "sunny", "temperature": 15.0},
            {"datetime": "2026-11-11T12:00:00+00:00", "condition": "cloudy", "is_daytime": false},
        ]));
        let rows = forecast_rows(&items, false, 2, &IconResolver::default(), &LOCALE_IT);
        assert_eq!(rows.len(), 2, "limited to the columns that fit");
        assert_eq!(rows[0].kind, 10);
        assert_eq!(rows[0].name, "lun");
        assert_eq!(rows[0].state_text, "12°");
        assert_eq!(rows[0].secondary, "8°");
        assert_eq!(rows[0].glyph, glyph_str("mdi:weather-rainy"));
        assert_eq!(rows[1].secondary, "");
        let all = forecast_rows(&items, false, 8, &IconResolver::default(), &LOCALE_IT);
        assert_eq!(all[2].state_text, "—");
        assert!(!all[2].active, "night entry");
    }

    #[test]
    fn current_conditions() {
        let st = EntityState::new("rainy")
            .with_attr("friendly_name", json!("Home"))
            .with_attr("temperature", json!(9.46))
            .with_attr("temperature_unit", json!("°C"))
            .with_attr("humidity", json!(90));
        let entity = EntityRef::new("weather.home");
        let mut leaf = LeafCard::default();
        let display = WeatherDisplay {
            secondary_attribute: None,
            round_temperature: true,
        };
        fill_weather(
            &mut leaf,
            &entity,
            &display,
            Some(&st),
            &IconResolver::default(),
            None,
        );
        assert_eq!(leaf.title, "Home");
        assert_eq!(leaf.subtitle, "Rainy");
        assert_eq!(leaf.value_text, "9 °C");
        assert_eq!(leaf.detail, "90%");
        assert_eq!(leaf.glyph, glyph_str("mdi:weather-rainy"));
        fill_weather(
            &mut leaf,
            &entity,
            &display,
            None,
            &IconResolver::default(),
            None,
        );
        assert_eq!(leaf.subtitle, "—");
        assert_eq!(leaf.value_text, "");
    }
}
