//! Normalised dashboard tree consumed by the UI layer.
//!
//! Produced from [`crate::lovelace::LovelaceConfig`] by [`crate::normalise`].
//! Everything the renderer needs is resolved here: shorthand strings are
//! expanded, grid options are concrete, and each leaf knows which entity ids
//! it displays.

pub use crate::forecast_tile::ForecastTile;
use crate::lovelace::{Segment, Severity};
use crate::state_color::Rgb;
use crate::visibility::{self, Condition};
pub use crate::weather::{ForecastType, WeatherDisplay};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
    pub title: Option<String>,
    pub views: Vec<View>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub title: String,
    pub path: String,
    pub icon: Option<String>,
    /// Not in the rail; it has a way back instead.
    pub subview: bool,
    /// Where that goes, if not to the view before.
    pub back_path: Option<String>,
    pub badges: Vec<Badge>,
    pub layout: Layout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Layout {
    /// Classic masonry view: cards flow into N columns.
    Masonry(Vec<CardNode>),
    /// `type: panel` view: its first card alone, across the whole width.
    Panel(Vec<CardNode>),
    /// `type: sections` view.
    Sections {
        max_columns: u32,
        sections: Vec<Section>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub title: Option<String>,
    pub column_span: u32,
    pub cards: Vec<CardNode>,
    /// `visibility`: the section is shown only while all of these are met.
    pub visibility: Vec<Condition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Badge {
    pub entity: EntityRef,
    pub show_name: bool,
    pub show_state: bool,
    pub show_icon: bool,
    /// `color`: shown while the entity is active; `None` = its state's.
    pub color: Option<Rgb>,
    /// What a tap does; `None` = not tappable.
    pub tap: Option<ActionSpec>,
    pub more: MoreTaps,
    /// The badge is shown only while all of these are met.
    pub visibility: Vec<Condition>,
}

/// An entity beside a heading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadingBadge {
    pub entity: EntityRef,
    pub show_state: bool,
    pub show_icon: bool,
    pub color: HeadingColor,
    /// As a tile's.
    pub state_content: Vec<String>,
    /// The badge is shown only while all of these are met.
    pub visibility: Vec<Condition>,
}

/// The `color` of a heading's badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeadingColor {
    /// The text's (HA's default).
    Text,
    /// `state`: the one of the entity's state.
    State,
    /// Shown while the entity is active.
    Fixed(Rgb),
}

/// Reference to an entity with optional display overrides from the config.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityRef {
    pub entity_id: Arc<str>,
    pub name: Option<String>,
    pub icon: Option<String>,
}

impl EntityRef {
    pub fn new(id: &str) -> Self {
        EntityRef {
            entity_id: Arc::from(id),
            name: None,
            icon: None,
        }
    }
    pub fn domain(&self) -> &str {
        crate::domain::domain_of(&self.entity_id)
    }
}

/// Concrete grid placement inside a sections-view grid (12 columns wide).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridOpts {
    /// 1..=12 columns.
    pub columns: u32,
    /// `None` = auto height; `Some(n)` = n rows of 56 px.
    pub rows: Option<u32>,
    /// `columns` is the card type's default (no `grid_options.columns`), so the
    /// renderer may pick a density that fits the screen.
    pub auto_columns: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardNode {
    pub kind: CardKind,
    pub title: Option<String>,
    pub grid: GridOpts,
    /// Original `type` string, for diagnostics and placeholders.
    pub raw_type: String,
    /// Of the cards with an action of their own.
    pub more: MoreTaps,
    /// `visibility` (and a `conditional` card's `conditions`): the card is
    /// shown only while all of these are met.
    pub visibility: Vec<Condition>,
}

/// What a `button` card shows: `show_name`, `show_icon`, `show_state` and
/// `icon_height` (px).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ButtonLook {
    pub show_name: bool,
    pub show_icon: bool,
    pub show_state: bool,
    pub icon_height: Option<u32>,
}

impl Default for ButtonLook {
    /// HA's defaults: name and icon, no state.
    fn default() -> Self {
        ButtonLook {
            show_name: true,
            show_icon: true,
            show_state: false,
            icon_height: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CardKind {
    Tile {
        entity: EntityRef,
        features: Vec<Feature>,
        hide_state: bool,
        vertical: bool,
        /// A tap on the tile (`tap_action`); `None` = nothing.
        tap: Option<ActionSpec>,
        /// A tap on its icon (`icon_tap_action`); `None` = nothing.
        icon_tap: Option<ActionSpec>,
        /// `color`: shown while the entity is active; `None` = its state's.
        color: Option<Rgb>,
        /// `state_content`: what the second line shows, in order (`state`,
        /// `last_changed`, `last_updated` or attribute names); empty = the state.
        state_content: Vec<String>,
    },
    Entities {
        rows: Vec<Row>,
        /// Show the header toggle (only meaningful when toggleable rows exist).
        header_toggle: bool,
        /// Colour icons by state (`state_color` / `color: state`).
        state_color: bool,
    },
    Glance {
        items: Vec<EntityRef>,
        /// What a tap on each of the `items` does.
        taps: Vec<Option<ActionSpec>>,
        more: Vec<MoreTaps>,
        show_name: bool,
        show_icon: bool,
        show_state: bool,
        columns: Option<u32>,
    },
    /// `sensor` card, and the `entity` card (which may show an attribute).
    Sensor {
        entity: EntityRef,
        unit: Option<String>,
        attribute: Option<String>,
        /// `graph: line`: a small graph of the last this many hours.
        graph_hours: Option<u32>,
    },
    Gauge {
        entity: EntityRef,
        min: f64,
        max: f64,
        unit: Option<String>,
        needle: bool,
        severity: Option<Severity>,
        segments: Vec<Segment>,
    },
    Grid {
        columns: u32,
        square: bool,
        cards: Vec<CardNode>,
    },
    Markdown {
        /// The content as written; for a template, what it showed last is kept
        /// by the UI, and these lines stay empty.
        lines: Vec<crate::markdown::Line>,
        /// Content with `{{ }}` or `{% %}`: rendered by Home Assistant.
        template: Option<Template>,
        /// `text_only`: without the card around it.
        text_only: bool,
    },
    /// `heading` card: a section title or subtitle, an icon and entity badges.
    Heading {
        text: String,
        /// `heading_style: subtitle` (smaller, dimmer) instead of `title`.
        subtitle: bool,
        icon: Option<String>,
        badges: Vec<HeadingBadge>,
        action: Option<ActionSpec>,
    },
    Button {
        entity: Option<EntityRef>,
        name: Option<String>,
        icon: Option<String>,
        action: Option<ActionSpec>,
        look: ButtonLook,
    },
    /// `calendar` card: upcoming events of one or more calendar entities.
    Calendar {
        entities: Vec<EntityRef>,
        /// Days to list (7 for `listWeek`, 1 for `dayGridDay`, 31 for `dayGridMonth`).
        days: u32,
    },
    /// `weather-forecast` card: current conditions and a forecast row.
    Weather {
        entity: EntityRef,
        show_current: bool,
        show_forecast: bool,
        /// Configured `forecast_type`; `None` = the first one the entity supports.
        forecast_type: Option<ForecastType>,
        display: WeatherDisplay,
    },
    /// `media-control` card: artwork, track, transport controls and volume.
    Media {
        entity: EntityRef,
    },
    /// `custom:apple-music-wall-card`: covers from a sensor's `items`; a tap
    /// publishes the item to apple-music-mqtt's play topic.
    CoverWall {
        /// Sensor whose `items` attribute lists the covers.
        entity: EntityRef,
        /// Sensor whose `source_id` attribute is the id of the item playing.
        now_playing: EntityRef,
        topic: String,
        /// Minimum tile width (logical px).
        tile: u32,
        /// Name and artist under the covers.
        names: bool,
        /// A search box above the covers.
        filter: bool,
    },
    /// `area` card: an area's picture (or icon), name, temperature and
    /// humidity, and toggles for its lights, switches and fans. The entities
    /// come from the registries once connected.
    Area {
        area: String,
        /// Its `area-controls` feature. `None`: a toggle per entity.
        controls: Option<crate::area::AreaControls>,
    },
    /// `history-graph`: the last `hours` of each entity, as lines (numbers) or
    /// timelines (other states).
    History {
        entities: Vec<EntityRef>,
        hours: u32,
    },
    /// `statistics-graph`: long-term statistics over `days`, one value per `period`.
    Statistics {
        entities: Vec<EntityRef>,
        days: u32,
        /// `5minute`, `hour`, `day`, `week` or `month`.
        period: String,
        /// Which statistic is drawn: `mean`, `min`, `max`, `state`, `sum` or `change`.
        stat: String,
    },
    /// `picture` card: an image from a URL or an `image_entity`'s picture.
    Picture {
        /// `image`: an absolute URL or a path on Home Assistant (`/local/…`).
        image: Option<String>,
        /// `image_entity`: an image (or person) entity whose `entity_picture` is shown.
        entity: Option<EntityRef>,
        /// `entity`: what a `toggle` tap acts on (else the image entity).
        target: Option<EntityRef>,
        action: Option<ActionSpec>,
        /// What is drawn over the image (`picture-entity`, `picture-glance`).
        overlay: PictureOverlay,
    },
    Map {
        /// People, device trackers and zones with `latitude`/`longitude`.
        entities: Vec<EntityRef>,
        /// Closest zoom (HA's `default_zoom`); zooms out to fit everyone.
        zoom: u8,
        dark: bool,
        /// Height / width.
        aspect: f32,
    },
    Unsupported {
        entities: Vec<EntityRef>,
    },
}

/// The bar along the bottom of a picture card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum PictureOverlay {
    #[default]
    None,
    /// `picture-entity`: the entity's name and/or state.
    Entity {
        entity: EntityRef,
        name: bool,
        state: bool,
    },
    /// `picture-glance`: the card title and the entities' icons (a tap toggles).
    Glance { entities: Vec<EntityRef> },
}

/// Long-term statistics asked for together (`recorder/statistics_during_period`).
#[derive(Debug, Clone, PartialEq)]
pub struct StatisticsRequest {
    pub days: u32,
    pub period: String,
    pub ids: Vec<Arc<str>>,
}

/// A Jinja template rendered by Home Assistant (`render_template`), as the
/// markdown card's content is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Template {
    pub template: String,
    /// The card's `entity_id` option: entities whose changes re-render it, as
    /// a hint beside the ones Home Assistant finds in the template.
    pub entity_ids: Vec<String>,
}

impl Template {
    /// Whether text has template syntax; plain text is shown as it is.
    pub fn is_template(text: &str) -> bool {
        text.contains("{{") || text.contains("{%")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Row {
    Entity {
        entity: EntityRef,
        /// Label of the run/press button for scripts and scenes (default "Run").
        action_name: Option<String>,
        secondary_info: Option<String>,
        tap_action: Option<ActionSpec>,
        more: MoreTaps,
    },
    Section {
        label: Option<String>,
    },
    Divider,
    Button {
        name: Option<String>,
        icon: Option<String>,
        action_name: Option<String>,
        action: Option<ActionSpec>,
        more: MoreTaps,
    },
    Attribute {
        entity: EntityRef,
        attribute: String,
        prefix: Option<String>,
        suffix: Option<String>,
    },
    Weblink {
        name: Option<String>,
        url: String,
    },
    Buttons(Vec<EntityRef>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Feature {
    Toggle,
    CoverOpenClose,
    CoverPosition,
    ValvePosition,
    CoverTilt,
    CoverTiltPosition,
    LightBrightness,
    /// `fan-speed`: a button per speed or a slider (`style:`, else HA's
    /// default for the fan's number of speeds).
    FanSpeed {
        style: Option<FanSpeedStyle>,
    },
    NumericInput,
    TargetTemperature,
    UpdateActions,
    /// `media-player-volume-slider`: volume slider, plus mute when supported.
    MediaPlayerVolumeSlider,
    /// `select-options`: the current option; a tap lists the others.
    SelectOptions,
    /// `climate-hvac-modes`, `climate-preset-modes`, `climate-fan-modes`,
    /// `climate-swing-modes`, `climate-swing-horizontal-modes`: the entity's
    /// modes as buttons or as the current one with a list. `only`: the modes
    /// the card names, in its order (empty: all the entity has).
    Modes {
        list: ModeList,
        style: ModeStyle,
        only: Vec<String>,
    },
    /// `target-humidity`: a slider on a climate entity's target humidity.
    TargetHumidity,
    /// `light-color-temp`: a slider over the light's colour temperatures.
    LightColorTemp,
    /// `light-color`: hue and/or saturation sliders (`controls:`).
    LightColor {
        controls: ColorControls,
    },
    /// `light-color-favorites`: a button per favourite colour.
    LightColorFavorites,
    /// `cover-position-favorite`, `cover-tilt-favorite`: a button per
    /// favourite position.
    CoverFavorites {
        tilt: bool,
    },
    /// `lock-open-door`: opens it, after a question.
    LockOpenDoor,
    /// `trend-graph`: the last `hours` of a sensor as a line; not `detail`: one
    /// mean value per hour.
    TrendGraph {
        hours: u32,
        detail: bool,
    },
    /// `bar-gauge`: where the sensor's value is between `min` and `max`.
    /// `levels`: the colour from a value on (none: the tile's).
    BarGauge {
        min: f64,
        max: f64,
        levels: Vec<(f64, Rgb)>,
    },
    /// `temperature-forecast`, `precipitation-forecast` of a weather entity.
    Forecast(ForecastTile),
    /// `media-player-playback`: a row of playback buttons. `controls`: the
    /// card's (None: HA's default row); `hide_disabled`: leave out the
    /// buttons that do not apply now instead of dimming them.
    MediaPlayback {
        controls: Option<Vec<PlaybackControl>>,
        hide_disabled: bool,
    },
    /// `media-player-volume-buttons`: − volume + in `step` %, and mute.
    MediaVolumeButtons {
        step: u8,
        show_mute: bool,
    },
    Button {
        action_name: Option<String>,
    },
    Unknown(String),
}

/// One button of `media-player-playback` (its `controls:` names).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackControl {
    TurnOn,
    TurnOff,
    /// On or off, as the player is.
    Power,
    Play,
    Pause,
    /// Play, or pause (stop if it cannot pause) while playing.
    PlayPause,
    Stop,
    Previous,
    Next,
    VolumeDown,
    VolumeUp,
    VolumeMute,
    Shuffle,
    Repeat,
}

impl PlaybackControl {
    pub fn from_name(s: &str) -> Option<Self> {
        use PlaybackControl::*;
        Some(match s {
            "turn_on" => TurnOn,
            "turn_off" => TurnOff,
            "power" => Power,
            "media_play" => Play,
            "media_pause" => Pause,
            "media_play_pause" => PlayPause,
            "media_stop" => Stop,
            "media_previous_track" => Previous,
            "media_next_track" => Next,
            "volume_down" => VolumeDown,
            "volume_up" => VolumeUp,
            "volume_mute" => VolumeMute,
            "shuffle" => Shuffle,
            "repeat" => Repeat,
            _ => return None,
        })
    }
}

/// Which sliders a `light-color` feature shows (`controls:`; HA's default: hue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorControls {
    Hue,
    Saturation,
    /// Both: one shown large, a small swatch beside it switches to the other.
    HueSaturation,
}

/// A list of modes an entity picks one from: a select's options, one of a
/// climate entity's mode lists, or a light's effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModeList {
    Select,
    Hvac,
    Preset,
    Fan,
    Swing,
    SwingHorizontal,
    Effect,
    /// A media player's sources.
    Source,
    /// A media player's sound modes.
    SoundMode,
    FanPreset,
    /// `forward` and `reverse`.
    FanDirection,
    /// `no` and `yes`.
    FanOscillate,
    /// The states an alarm can be set to.
    Alarm,
    /// `lock` and `unlock`: commands, none is the current one.
    LockCommand,
    VacuumFanSpeed,
    /// The services behind a vacuum's buttons (see domain::vacuum_commands).
    VacuumCommand,
    /// The same for a lawn mower.
    MowerCommand,
    /// The services `close_valve`, `stop_valve` and `open_valve`.
    ValveCommand,
    WaterHeater,
    /// `off` and `on`.
    HumidifierPower,
    HumidifierMode,
    /// What a timer's buttons do (`restart` is `start` on a running one).
    TimerAction,
    /// Durations in seconds, from the timer's registry entry.
    TimerPreset,
    CounterAction,
}

impl ModeList {
    const ALL: [ModeList; 24] = [
        ModeList::Select,
        ModeList::Hvac,
        ModeList::Preset,
        ModeList::Fan,
        ModeList::Swing,
        ModeList::SwingHorizontal,
        ModeList::Effect,
        ModeList::Source,
        ModeList::SoundMode,
        ModeList::FanPreset,
        ModeList::FanDirection,
        ModeList::FanOscillate,
        ModeList::Alarm,
        ModeList::LockCommand,
        ModeList::VacuumFanSpeed,
        ModeList::VacuumCommand,
        ModeList::MowerCommand,
        ModeList::ValveCommand,
        ModeList::WaterHeater,
        ModeList::HumidifierPower,
        ModeList::HumidifierMode,
        ModeList::TimerAction,
        ModeList::TimerPreset,
        ModeList::CounterAction,
    ];

    /// A small number for the UI, and back.
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> ModeList {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(ModeList::Select)
    }
}

/// How `fan-speed` shows the speeds (`style:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FanSpeedStyle {
    Buttons,
    Slider,
}

/// How a mode feature shows its modes (`style:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeStyle {
    /// A button per mode, the current one highlighted.
    Icons,
    /// The current mode; a tap lists them all.
    Dropdown,
}

/// What runs beside a tap: `hold_action` and `double_tap_action`, where hada can
/// run them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MoreTaps {
    pub hold: Option<ActionSpec>,
    pub double: Option<ActionSpec>,
}

impl MoreTaps {
    pub fn any(&self) -> bool {
        self.hold.is_some() || self.double.is_some()
    }
}

/// A resolved `tap_action`-style action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ActionSpec {
    MoreInfo,
    Toggle,
    PerformAction {
        domain: String,
        service: String,
        #[serde(with = "json_text")]
        data: serde_json::Value,
        #[serde(with = "json_text")]
        target: serde_json::Value,
    },
    Navigate(String),
    Url(String),
    Assist,
    None,
    /// `confirmation`: ask, and run the action only on a yes.
    Confirm {
        /// The configured question; `None` = one made from the action.
        text: Option<String>,
        action: Box<ActionSpec>,
    },
}

impl ActionSpec {
    /// Whether hada can run it: a toggle, a service call or another view, asked
    /// about or not.
    pub fn runs(&self) -> bool {
        matches!(
            self.unconfirmed(),
            ActionSpec::Toggle | ActionSpec::PerformAction { .. } | ActionSpec::Navigate(_)
        )
    }

    /// The action itself, without the question before it.
    pub fn unconfirmed(&self) -> &ActionSpec {
        match self {
            ActionSpec::Confirm { action, .. } => action.unconfirmed(),
            other => other,
        }
    }
}

impl Dashboard {
    /// Every entity id referenced anywhere in the dashboard, sorted and unique.
    pub fn entity_ids(&self) -> BTreeSet<Arc<str>> {
        let mut out = BTreeSet::new();
        for v in &self.views {
            for b in &v.badges {
                out.insert(b.entity.entity_id.clone());
                b.visibility
                    .iter()
                    .for_each(|c| c.collect_entities(&mut out));
            }
            match &v.layout {
                Layout::Masonry(cards) | Layout::Panel(cards) => {
                    cards.iter().for_each(|c| c.collect_entities(&mut out))
                }
                Layout::Sections { sections, .. } => {
                    for s in sections {
                        s.visibility
                            .iter()
                            .for_each(|c| c.collect_entities(&mut out));
                        s.cards.iter().for_each(|c| c.collect_entities(&mut out));
                    }
                }
            }
        }
        out
    }

    /// Every badge's, card's and section's `visibility` list, in a fixed order.
    fn for_each_visibility(&self, f: &mut impl FnMut(&[Condition])) {
        fn card(c: &CardNode, f: &mut impl FnMut(&[Condition])) {
            if !c.visibility.is_empty() {
                f(&c.visibility);
            }
            match &c.kind {
                CardKind::Grid { cards, .. } => cards.iter().for_each(|c| card(c, f)),
                CardKind::Heading { badges, .. } => badges
                    .iter()
                    .filter(|b| !b.visibility.is_empty())
                    .for_each(|b| f(&b.visibility)),
                _ => {}
            }
        }
        for v in &self.views {
            for b in v.badges.iter().filter(|b| !b.visibility.is_empty()) {
                f(&b.visibility);
            }
            match &v.layout {
                Layout::Masonry(cards) | Layout::Panel(cards) => {
                    cards.iter().for_each(|c| card(c, f))
                }
                Layout::Sections { sections, .. } => {
                    for s in sections {
                        if !s.visibility.is_empty() {
                            f(&s.visibility);
                        }
                        s.cards.iter().for_each(|c| card(c, f));
                    }
                }
            }
        }
    }

    /// Which conditional cards and sections are shown now. The UI is rebuilt
    /// when this changes (a state or the window width moved one of them).
    pub fn visibility_signature(&self, ctx: &visibility::Context<'_>) -> Vec<bool> {
        let mut out = Vec::new();
        self.for_each_visibility(&mut |cs| out.push(visibility::all_met(cs, ctx)));
        out
    }

    /// Entities that visibility conditions read.
    pub fn visibility_entities(&self) -> BTreeSet<Arc<str>> {
        let mut out = BTreeSet::new();
        self.for_each_visibility(&mut |cs| cs.iter().for_each(|c| c.collect_entities(&mut out)));
        out
    }

    /// Whether any visibility condition depends on the window width.
    pub fn visibility_uses_screen(&self) -> bool {
        let mut any = false;
        self.for_each_visibility(&mut |cs| any |= cs.iter().any(Condition::uses_screen));
        any
    }

    /// The view shown when none is named.
    pub fn first_view(&self) -> usize {
        self.views.iter().position(|v| !v.subview).unwrap_or(0)
    }

    /// The view a `navigation_path` names, on the dashboard at `own` (`None` = the
    /// default one); `None` when it leads elsewhere.
    pub fn view_at(&self, path: &str, own: Option<&str>) -> Option<usize> {
        let path = path.split(['?', '#']).next()?;
        let view = match path.strip_prefix('/') {
            Some(p) => {
                let (dashboard, view) = p.split_once('/').unwrap_or((p, ""));
                if dashboard != own.unwrap_or("lovelace") {
                    return None;
                }
                view.trim_end_matches('/')
            }
            None if path.is_empty() => return None,
            None => path.trim_end_matches('/'),
        };
        if view.is_empty() {
            return Some(self.first_view());
        }
        let named = self.views.iter().position(|v| v.path == view);
        named.or_else(|| view.parse().ok().filter(|i| *i < self.views.len()))
    }

    /// Find a view by `path` or (case-insensitive) title; falls back to index.
    pub fn view_index(&self, key: &str) -> Option<usize> {
        if let Ok(i) = key.parse::<usize>() {
            if i < self.views.len() {
                return Some(i);
            }
        }
        self.views
            .iter()
            .position(|v| v.path == key || v.title.eq_ignore_ascii_case(key))
    }
}

impl CardNode {
    pub fn collect_entities(&self, out: &mut BTreeSet<Arc<str>>) {
        self.visibility.iter().for_each(|c| c.collect_entities(out));
        match &self.kind {
            CardKind::Tile { entity, .. }
            | CardKind::Sensor { entity, .. }
            | CardKind::Gauge { entity, .. }
            | CardKind::Weather { entity, .. }
            | CardKind::Media { entity } => {
                out.insert(entity.entity_id.clone());
            }
            CardKind::Entities { rows, .. } => {
                for r in rows {
                    match r {
                        Row::Entity { entity, .. } | Row::Attribute { entity, .. } => {
                            out.insert(entity.entity_id.clone());
                        }
                        Row::Buttons(list) => list.iter().for_each(|e| {
                            out.insert(e.entity_id.clone());
                        }),
                        _ => {}
                    }
                }
            }
            CardKind::Glance { items, .. }
            | CardKind::History {
                entities: items, ..
            }
            | CardKind::Statistics {
                entities: items, ..
            }
            | CardKind::Map {
                entities: items, ..
            }
            | CardKind::Unsupported { entities: items }
            | CardKind::Calendar {
                entities: items, ..
            } => items.iter().for_each(|e| {
                out.insert(e.entity_id.clone());
            }),
            CardKind::Grid { cards, .. } => cards.iter().for_each(|c| c.collect_entities(out)),
            CardKind::CoverWall {
                entity,
                now_playing,
                ..
            } => {
                out.insert(entity.entity_id.clone());
                out.insert(now_playing.entity_id.clone());
            }
            CardKind::Button {
                entity: Some(e), ..
            } => {
                out.insert(e.entity_id.clone());
            }
            CardKind::Picture {
                entity,
                target,
                overlay,
                ..
            } => {
                for e in [entity, target].into_iter().flatten() {
                    out.insert(e.entity_id.clone());
                }
                match overlay {
                    PictureOverlay::None => {}
                    PictureOverlay::Entity { entity, .. } => {
                        out.insert(entity.entity_id.clone());
                    }
                    PictureOverlay::Glance { entities } => entities.iter().for_each(|e| {
                        out.insert(e.entity_id.clone());
                    }),
                }
            }
            CardKind::Heading { badges, .. } => badges.iter().for_each(|b| {
                out.insert(b.entity.entity_id.clone());
                b.visibility.iter().for_each(|c| c.collect_entities(out));
            }),
            CardKind::Button { entity: None, .. } | CardKind::Markdown { .. } => {}
            CardKind::Area { controls, .. } => {
                let only = controls.iter().flat_map(|c| &c.only).flatten();
                out.extend(only.filter_map(|c| match c {
                    crate::area::AreaControl::Entity(id) => Some(id.clone()),
                    _ => None,
                }));
            }
        }
    }

    /// Rough height estimate in "row units" used for masonry column balancing.
    pub fn estimated_rows(&self) -> u32 {
        let header = u32::from(self.title.is_some());
        match &self.kind {
            CardKind::Tile { features, .. } => 1 + features.len() as u32,
            CardKind::Entities { rows, .. } => header + rows.len() as u32,
            CardKind::Glance { items, columns, .. } => {
                let cols = columns.unwrap_or(5).max(1);
                header + items.len().div_ceil(cols as usize) as u32 * 2
            }
            CardKind::Sensor {
                graph_hours: Some(_),
                ..
            } => 3,
            CardKind::Sensor { .. } => 2,
            CardKind::Gauge { .. } => 3,
            CardKind::Grid { columns, cards, .. } => {
                let cols = (*columns).max(1) as usize;
                let mut rows_total = header;
                for chunk in cards.chunks(cols) {
                    rows_total += chunk.iter().map(|c| c.estimated_rows()).max().unwrap_or(1);
                }
                rows_total
            }
            // A template's lines are only known once rendered: a guess.
            CardKind::Markdown {
                template: Some(_), ..
            } => header + 3,
            CardKind::Markdown { lines, .. } => header + lines.len() as u32,
            CardKind::Button { .. } => 2,
            CardKind::Calendar { .. } => 8,
            CardKind::Weather {
                show_current,
                show_forecast,
                ..
            } => 2 * u32::from(*show_current) + 2 * u32::from(*show_forecast),
            CardKind::Media { .. } => 4,
            CardKind::CoverWall { .. } => 8,
            CardKind::Picture { .. } | CardKind::Area { .. } => 5,
            CardKind::Heading { .. } => 1,
            CardKind::History { entities, .. } => 4 + entities.len() as u32,
            CardKind::Statistics { .. } => 5,
            CardKind::Map { aspect, .. } => (6.0 * aspect).round().max(2.0) as u32,
            CardKind::Unsupported { .. } => 2,
        }
    }

    fn collect_templates(&self, out: &mut std::collections::BTreeSet<Template>) {
        match &self.kind {
            CardKind::Markdown {
                template: Some(t), ..
            } => {
                out.insert(t.clone());
            }
            CardKind::Grid { cards, .. } => cards.iter().for_each(|c| c.collect_templates(out)),
            _ => {}
        }
    }

    fn collect_calendars(&self, out: &mut std::collections::BTreeMap<Arc<str>, u32>) {
        match &self.kind {
            CardKind::Calendar { entities, days } => {
                for e in entities {
                    let d = out.entry(e.entity_id.clone()).or_insert(0);
                    *d = (*d).max(*days);
                }
            }
            CardKind::Grid { cards, .. } => cards.iter().for_each(|c| c.collect_calendars(out)),
            _ => {}
        }
    }
}

impl Dashboard {
    /// Areas shown by area cards.
    pub fn area_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.for_each_card(&mut |c| {
            if let CardKind::Area { area, .. } = &c.kind {
                if !out.contains(area) {
                    out.push(area.clone());
                }
            }
        });
        out
    }

    /// Entities of history graphs, with the most hours any graph shows.
    pub fn history_entities(&self) -> std::collections::BTreeMap<Arc<str>, u32> {
        let mut out = std::collections::BTreeMap::new();
        self.for_each_card(&mut |c| {
            let (entities, hours) = match &c.kind {
                CardKind::History { entities, hours } => (entities.as_slice(), *hours),
                CardKind::Sensor {
                    entity,
                    graph_hours: Some(hours),
                    ..
                } => (std::slice::from_ref(entity), *hours),
                CardKind::Tile {
                    entity, features, ..
                } => {
                    let hours = features.iter().filter_map(|f| match f {
                        Feature::TrendGraph { hours, .. } => Some(*hours),
                        _ => None,
                    });
                    match hours.max() {
                        Some(hours) => (std::slice::from_ref(entity), hours),
                        None => return,
                    }
                }
                _ => return,
            };
            for e in entities {
                let h = out.entry(e.entity_id.clone()).or_insert(0);
                *h = (*h).max(hours);
            }
        });
        out
    }

    /// Entities whose tiles show their favourite colours or positions, or may
    /// need a code (their registry entries are fetched).
    pub fn entities_with_options(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.for_each_card(&mut |c| {
            if let CardKind::Tile {
                entity, features, ..
            } = &c.kind
            {
                let id = entity.entity_id.to_string();
                let has = features.iter().any(|f| {
                    matches!(
                        f,
                        Feature::LightColorFavorites
                            | Feature::CoverFavorites { .. }
                            | Feature::LockOpenDoor
                            | Feature::Modes {
                                list: ModeList::Alarm
                                    | ModeList::LockCommand
                                    | ModeList::TimerPreset,
                                ..
                            }
                    )
                });
                if has && !out.contains(&id) {
                    out.push(id);
                }
            }
        });
        out
    }

    /// Attributes the cards name besides the ones the UI always reads (a tile's
    /// `state_content`), for the state store to keep.
    pub fn extra_attributes(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.for_each_card(&mut |c| {
            let mut add = |state_content: &[String]| {
                out.extend(
                    state_content
                        .iter()
                        .filter(|n| !crate::domain::STATE_CONTENT_BUILTINS.contains(&n.as_str()))
                        .cloned(),
                );
            };
            match &c.kind {
                CardKind::Tile { state_content, .. } => add(state_content),
                CardKind::Heading { badges, .. } => {
                    badges.iter().for_each(|b| add(&b.state_content))
                }
                _ => {}
            }
        });
        out
    }

    /// Statistics to fetch: one request per (days, period), with its statistic ids.
    pub fn statistics_requests(&self) -> Vec<StatisticsRequest> {
        let mut out: Vec<StatisticsRequest> = Vec::new();
        self.for_each_card(&mut |c| {
            if let CardKind::Statistics {
                entities,
                days,
                period,
                ..
            } = &c.kind
            {
                let i = match out
                    .iter()
                    .position(|r| r.days == *days && r.period == *period)
                {
                    Some(i) => i,
                    None => {
                        out.push(StatisticsRequest {
                            days: *days,
                            period: period.clone(),
                            ids: Vec::new(),
                        });
                        out.len() - 1
                    }
                };
                for e in entities {
                    if !out[i].ids.contains(&e.entity_id) {
                        out[i].ids.push(e.entity_id.clone());
                    }
                }
            }
        });
        out
    }

    /// Every card, grids' children included.
    fn for_each_card(&self, f: &mut impl FnMut(&CardNode)) {
        fn card(c: &CardNode, f: &mut impl FnMut(&CardNode)) {
            f(c);
            if let CardKind::Grid { cards, .. } = &c.kind {
                cards.iter().for_each(|c| card(c, f));
            }
        }
        for v in &self.views {
            match &v.layout {
                Layout::Masonry(cards) | Layout::Panel(cards) => {
                    cards.iter().for_each(|c| card(c, f))
                }
                Layout::Sections { sections, .. } => sections
                    .iter()
                    .flat_map(|s| s.cards.iter())
                    .for_each(|c| card(c, f)),
            }
        }
    }

    /// Calendar entities shown by calendar cards, with the number of days to fetch.
    pub fn calendar_entities(&self) -> std::collections::BTreeMap<Arc<str>, u32> {
        let mut out = std::collections::BTreeMap::new();
        for v in &self.views {
            match &v.layout {
                Layout::Masonry(cards) | Layout::Panel(cards) => {
                    cards.iter().for_each(|c| c.collect_calendars(&mut out))
                }
                Layout::Sections { sections, .. } => sections
                    .iter()
                    .flat_map(|s| s.cards.iter())
                    .for_each(|c| c.collect_calendars(&mut out)),
            }
        }
        out
    }

    /// Every template the dashboard renders, once each.
    pub fn templates(&self) -> std::collections::BTreeSet<Template> {
        let mut out = std::collections::BTreeSet::new();
        for v in &self.views {
            match &v.layout {
                Layout::Masonry(cards) | Layout::Panel(cards) => {
                    cards.iter().for_each(|c| c.collect_templates(&mut out))
                }
                Layout::Sections { sections, .. } => sections
                    .iter()
                    .flat_map(|s| s.cards.iter())
                    .for_each(|c| c.collect_templates(&mut out)),
            }
        }
        out
    }

    /// The forecasts shown: weather entities with the `forecast_type` configured
    /// for them (`None`: the first one the entity has).
    pub fn forecasts(&self) -> std::collections::BTreeSet<(Arc<str>, Option<ForecastType>)> {
        let mut out = std::collections::BTreeSet::new();
        self.for_each_card(&mut |c| match &c.kind {
            CardKind::Weather {
                entity,
                show_forecast: true,
                forecast_type,
                ..
            } => {
                out.insert((entity.entity_id.clone(), *forecast_type));
            }
            CardKind::Tile {
                entity, features, ..
            } => out.extend(features.iter().filter_map(|f| match f {
                Feature::Forecast(t) => Some((entity.entity_id.clone(), t.wanted)),
                _ => None,
            })),
            _ => {}
        });
        out
    }
}

/// Free-form JSON (action data) is kept as JSON text in the binary dashboard cache,
/// which cannot hold self-describing values.
mod json_text {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &serde_json::Value, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<serde_json::Value, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        serde_json::from_str(&text).map_err(serde::de::Error::custom)
    }
}
