//! Per-domain presentation and control rules (what the HA frontend does in
//! `common/entity/*` and the tile/entities card code), kept as pure functions.

use crate::model::{ColorControls, FanSpeedStyle, Feature, ModeList, ModeStyle};
use crate::state::EntityState;
use crate::timefmt;
use crate::translations::Translations;

/// `"switch.a"` → `"switch"`.
pub fn domain_of(entity_id: &str) -> &str {
    entity_id
        .split_once('.')
        .map(|(d, _)| d)
        .unwrap_or(entity_id)
}

/// Domains that respond to `<domain>.toggle` and are shown with a switch.
pub fn is_toggleable(domain: &str) -> bool {
    matches!(
        domain,
        "switch"
            | "light"
            | "fan"
            | "input_boolean"
            | "automation"
            | "humidifier"
            | "siren"
            | "remote"
            | "media_player"
    )
}

/// Whether the entity should be drawn in the "active" colour.
pub fn is_active(domain: &str, state: &str) -> bool {
    if matches!(
        state,
        "unavailable"
            | "unknown"
            | ""
            | "off"
            | "closed"
            | "idle"
            | "standby"
            | "not_home"
            | "locked"
            | "disarmed"
    ) {
        return false;
    }
    match domain {
        "cover" => matches!(state, "open" | "opening" | "closing"),
        "lock" => state == "unlocked",
        "alarm_control_panel" => state != "disarmed",
        "climate" => state != "off",
        "media_player" => matches!(state, "on" | "playing" | "paused" | "buffering"),
        "person" | "device_tracker" => state == "home",
        "binary_sensor" | "switch" | "light" | "fan" | "input_boolean" | "automation"
        | "script" | "update" | "humidifier" | "siren" | "remote" | "timer" | "vacuum" => {
            matches!(state, "on" | "active" | "cleaning" | "returning")
        }
        "sensor" | "number" | "input_number" | "button" | "scene" | "select" | "input_select" => {
            false
        }
        _ => state == "on",
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn pretty_word(state: &str) -> String {
    capitalise(&state.replace('_', " "))
}

/// Format a numeric string: trims float noise, keeps at most 2 decimals unless
/// the source already had fewer.
pub fn format_number(raw: &str) -> String {
    let Ok(v) = raw.trim().parse::<f64>() else {
        return raw.to_string();
    };
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let decimals = raw
        .split('.')
        .nth(1)
        .map(|d| d.trim_end_matches('0').len())
        .unwrap_or(0);
    let d = decimals.min(2);
    format!("{v:.d$}")
}

fn with_unit(value: String, unit: Option<&str>) -> String {
    match unit {
        None | Some("") => value,
        Some("%") => format!("{value}%"),
        Some(u) => format!("{value} {u}"),
    }
}

fn binary_sensor_text(device_class: Option<&str>, on: bool) -> &'static str {
    match (device_class.unwrap_or(""), on) {
        ("connectivity", true) => "Connected",
        ("connectivity", false) => "Disconnected",
        ("door" | "window" | "opening" | "garage_door", true) => "Open",
        ("door" | "window" | "opening" | "garage_door", false) => "Closed",
        (
            "motion" | "occupancy" | "presence" | "sound" | "vibration" | "smoke" | "gas"
            | "carbon_monoxide" | "light",
            true,
        ) => "Detected",
        (
            "motion" | "occupancy" | "presence" | "sound" | "vibration" | "smoke" | "gas"
            | "carbon_monoxide" | "light",
            false,
        ) => "Clear",
        ("problem" | "safety" | "tamper", true) => "Problem",
        ("problem" | "safety" | "tamper", false) => "OK",
        ("battery", true) => "Low",
        ("battery", false) => "Normal",
        ("battery_charging", true) => "Charging",
        ("battery_charging", false) => "Not charging",
        ("plug" | "power", true) => "Plugged in",
        ("plug" | "power", false) => "Unplugged",
        ("lock", true) => "Unlocked",
        ("lock", false) => "Locked",
        ("moisture", true) => "Wet",
        ("moisture", false) => "Dry",
        ("running", true) => "Running",
        ("running", false) => "Not running",
        ("update", true) => "Update available",
        ("update", false) => "Up-to-date",
        ("cold", true) => "Cold",
        ("heat", true) => "Hot",
        ("cold" | "heat", false) => "Normal",
        ("moving", true) => "Moving",
        ("moving", false) => "Not moving",
        (_, true) => "On",
        (_, false) => "Off",
    }
}

/// Human readable state text for an entity (English).
pub fn format_state(entity_id: &str, st: &EntityState) -> String {
    format_state_tr(entity_id, st, timefmt::now_unix(), None)
}

pub fn format_state_at(entity_id: &str, st: &EntityState, now: f64) -> String {
    format_state_tr(entity_id, st, now, None)
}

/// Only the state word ("Playing", or HA's translation), without extra details.
pub fn state_word(entity_id: &str, st: &EntityState, tr: Option<&Translations>) -> String {
    tr.and_then(|t| t.state(domain_of(entity_id), st.device_class(), &st.state))
        .map(str::to_string)
        .unwrap_or_else(|| pretty_word(&st.state))
}

/// `state_content` names that are not attributes.
pub const STATE_CONTENT_BUILTINS: &[&str] = &["state", "name", "last_changed", "last_updated"];

/// A tile's second line from its `state_content`: the parts joined by " · ", as
/// HA does. Missing or empty attributes are left out; with nothing left, the state.
pub fn state_content_text(
    entity_id: &str,
    name: &str,
    st: &EntityState,
    parts: &[String],
    now: f64,
    tr: Option<&Translations>,
) -> String {
    let texts: Vec<String> = parts
        .iter()
        .filter_map(|p| match p.as_str() {
            "state" => Some(format_state_tr(entity_id, st, now, tr)),
            "name" => Some(name.to_string()),
            "last_changed" => Some(timefmt::relative(st.last_changed, now)),
            "last_updated" => Some(timefmt::relative(st.last_updated, now)),
            attr => match st.attributes.get(attr)? {
                serde_json::Value::Null => None,
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Bool(b) => Some(pretty_word(if *b { "on" } else { "off" })),
                serde_json::Value::Number(n) => Some(format_number(&n.to_string())),
                other => Some(other.to_string()),
            },
        })
        .filter(|t| !t.trim().is_empty())
        .collect();
    if texts.is_empty() {
        format_state_tr(entity_id, st, now, tr)
    } else {
        texts.join(" · ")
    }
}

/// State text using Home Assistant's translations when available.
pub fn format_state_tr(
    entity_id: &str,
    st: &EntityState,
    now: f64,
    tr: Option<&Translations>,
) -> String {
    let domain = domain_of(entity_id);
    let state = st.state.as_str();
    let dc = st.device_class();
    // Translated word for a plain state, falling back to a prettified English one.
    let word = |s: &str| -> String {
        tr.and_then(|t| t.state(domain, dc, s))
            .map(str::to_string)
            .unwrap_or_else(|| pretty_word(s))
    };
    match state {
        "unavailable" => return word_or(tr, domain, dc, state, "Unavailable"),
        "unknown" => return word_or(tr, domain, dc, state, "Unknown"),
        _ => {}
    }
    match domain {
        "weather" => crate::weather::condition_text(state, tr),
        // The option as Home Assistant shows it: verbatim, not prettified.
        "select" | "input_select" => state.to_string(),
        "sensor" | "number" | "input_number" => {
            if st.device_class() == Some("timestamp") {
                return timefmt::parse_rfc3339(state)
                    .map(|ts| timefmt::relative(ts, now))
                    .unwrap_or_else(|| state.to_string());
            }
            if st.device_class() == Some("enum") {
                return word(state);
            }
            if state.parse::<f64>().is_ok() {
                with_unit(format_number(state), st.unit())
            } else {
                word(state)
            }
        }
        "binary_sensor" => tr
            .and_then(|t| t.state(domain, dc, state))
            .map(str::to_string)
            .unwrap_or_else(|| binary_sensor_text(dc, state == "on").to_string()),
        "cover" => match st.attr_u32("current_position") {
            // As HA: an open cover shows its position, also at 100%.
            Some(p) if state == "open" => format!("{} · {p}%", word(state)),
            _ => word(state),
        },
        "light" => match (state, st.attr_u32("brightness")) {
            ("on", Some(b)) => format!("{}%", (f64::from(b) * 100.0 / 255.0).round() as u32),
            _ => word(state),
        },
        "fan" => match (state, st.attr_u32("percentage")) {
            ("on", Some(p)) => format!("{p}%"),
            _ => word(state),
        },
        "climate" => {
            let mut s = word(state);
            if let Some(t) = st.attr_f64("temperature") {
                s = format!(
                    "{s} · {}",
                    with_unit(format_number(&t.to_string()), Some("°"))
                );
            }
            s
        }
        "media_player" => match state {
            "playing" | "paused" => {
                let title = st.attr_str("media_title").unwrap_or("");
                if title.is_empty() {
                    word(state)
                } else {
                    format!("{} · {title}", word(state))
                }
            }
            _ => word(state),
        },
        "update" => match state {
            "on" => match (st.attr_bool("in_progress"), st.attr_str("latest_version")) {
                (Some(true), _) => "Installing…".into(),
                (_, Some(v)) => {
                    format!("{}: {v}", word_or(tr, domain, dc, "on", "Update available"))
                }
                _ => word_or(tr, domain, dc, "on", "Update available"),
            },
            "off" => word_or(tr, domain, dc, "off", "Up-to-date"),
            _ => word(state),
        },
        "person" | "device_tracker" => match state {
            "home" => word_or(tr, domain, dc, state, "Home"),
            "not_home" => word_or(tr, domain, dc, state, "Away"),
            other => word(other),
        },
        "button" | "scene" | "script" => {
            if domain == "script" && state == "on" {
                word_or(tr, domain, dc, state, "Running")
            } else if let Some(ts) = timefmt::parse_rfc3339(state) {
                timefmt::relative(ts, now)
            } else {
                word(state)
            }
        }
        _ => word(state),
    }
}

fn word_or(
    tr: Option<&Translations>,
    domain: &str,
    dc: Option<&str>,
    state: &str,
    fallback: &str,
) -> String {
    tr.and_then(|t| t.state(domain, dc, state))
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

/// Interactive control a row/tile offers.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    None,
    Toggle,
    Slider(SliderSpec),
    OpenCloseStop,
    Press,
    Run,
    Install,
    /// Pick one of the entity's `options` (select / input_select), or of a
    /// climate mode list, from the option list.
    Select,
    /// A button per mode, the current one highlighted.
    ModeButtons,
    /// `light-color` with both controls: hue and saturation sliders, one at a time.
    HueSaturation,
    /// A button per favourite colour of a light.
    ColorFavorites,
    /// A cover's favourite positions (crate::favorites).
    PositionButtons,
    OpenDoor,
    TrendGraph,
    /// The value's place between the lowest and the highest one, 0 to 1.
    BarGauge(f64),
    /// Of a weather entity (`crate::forecast_tile`).
    Forecast,
    /// A media player's playback buttons (`crate::media::playback_buttons`).
    Playback,
    /// − volume + (`step`), and mute.
    VolumeButtons(SliderSpec),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SliderSpec {
    pub kind: SliderKind,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub value: f64,
    /// Shown after the value on the slider. `"%"` means the label is the position
    /// in the range as a percentage, whatever the range (a 0–1 volume shows 35 %).
    pub unit: std::borrow::Cow<'static, str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderKind {
    BrightnessPct,
    FanPercentage,
    CoverPosition,
    CoverTilt,
    Number,
    Temperature,
    /// Media player volume, 0–100 %.
    Volume,
    /// A climate entity's target humidity, %.
    Humidity,
    /// A light's colour temperature, K.
    ColorTemp,
    /// A light's hue, 0–360°.
    Hue,
    /// A light's saturation, 0–100 %.
    Saturation,
}

/// The one control shown at the right of an `entities` row / glance tap.
pub fn primary_control(entity_id: &str, st: Option<&EntityState>) -> Control {
    let domain = domain_of(entity_id);
    match domain {
        d if is_toggleable(d) => Control::Toggle,
        "cover" => Control::OpenCloseStop,
        "button" => Control::Press,
        "script" | "scene" => Control::Run,
        "update" => {
            if st.is_some_and(|s| s.state == "on") {
                Control::Install
            } else {
                Control::None
            }
        }
        "number" | "input_number" => st
            .map(|s| Control::Slider(number_slider(s)))
            .unwrap_or(Control::None),
        "select" | "input_select" => Control::Select,
        _ => Control::None,
    }
}

/// Whether the entity picks one of a list of options (select / input_select).
pub fn is_select(domain: &str) -> bool {
    matches!(domain, "select" | "input_select")
}

/// The options a select or input_select offers, in order.
pub fn select_options(st: &EntityState) -> Vec<String> {
    mode_options(st, ModeList::Select)
}

impl ModeList {
    /// The modes of a list that is the same for every entity.
    fn fixed_options(self) -> Option<&'static [&'static str]> {
        match self {
            ModeList::FanDirection => Some(&["forward", "reverse"]),
            ModeList::FanOscillate => Some(&["no", "yes"]),
            ModeList::LockCommand => Some(&["lock", "unlock"]),
            ModeList::HumidifierPower => Some(&["off", "on"]),
            _ => None,
        }
    }

    /// The attribute listing the modes.
    pub fn options_attr(self) -> &'static str {
        match self {
            ModeList::Select => "options",
            ModeList::Hvac => "hvac_modes",
            ModeList::Preset | ModeList::FanPreset => "preset_modes",
            // Fixed (see `fixed_options`).
            ModeList::FanDirection => "direction",
            ModeList::FanOscillate => "oscillating",
            ModeList::Alarm
            | ModeList::LockCommand
            | ModeList::VacuumCommand
            | ModeList::MowerCommand
            | ModeList::ValveCommand
            | ModeList::TimerAction
            | ModeList::TimerPreset
            | ModeList::CounterAction
            | ModeList::HumidifierPower => "",
            ModeList::WaterHeater => "operation_list",
            ModeList::HumidifierMode => "available_modes",
            ModeList::VacuumFanSpeed => "fan_speed_list",
            ModeList::Fan => "fan_modes",
            ModeList::Swing => "swing_modes",
            ModeList::SwingHorizontal => "swing_horizontal_modes",
            ModeList::Effect => "effect_list",
            ModeList::Source => "source_list",
            ModeList::SoundMode => "sound_mode_list",
        }
    }

    /// Whether an entity of this domain has this list.
    pub fn applies_to(self, domain: &str) -> bool {
        match self {
            ModeList::Select => matches!(domain, "select" | "input_select"),
            _ => domain == self.domain(),
        }
    }

    /// The domain whose entities have the list (and its translations).
    pub fn domain(self) -> &'static str {
        match self {
            ModeList::Select => "select",
            ModeList::Effect => "light",
            ModeList::FanPreset | ModeList::FanDirection | ModeList::FanOscillate => "fan",
            ModeList::Alarm => "alarm_control_panel",
            ModeList::LockCommand => "lock",
            ModeList::VacuumFanSpeed | ModeList::VacuumCommand => "vacuum",
            ModeList::MowerCommand => "lawn_mower",
            ModeList::ValveCommand => "valve",
            ModeList::TimerAction | ModeList::TimerPreset => "timer",
            ModeList::CounterAction => "counter",
            ModeList::WaterHeater => "water_heater",
            ModeList::HumidifierPower | ModeList::HumidifierMode => "humidifier",
            ModeList::Source | ModeList::SoundMode => "media_player",
            _ => "climate",
        }
    }

    /// The `supported_features` bit the list needs, if any.
    fn feature_bit(self) -> u64 {
        match self {
            ModeList::Effect => 4,          // LightEntityFeature.EFFECT
            ModeList::FanOscillate => 2,    // FanEntityFeature.OSCILLATE
            ModeList::FanDirection => 4,    // FanEntityFeature.DIRECTION
            ModeList::FanPreset => 8,       // FanEntityFeature.PRESET_MODE
            ModeList::HumidifierMode => 1,  // HumidifierEntityFeature.MODES
            ModeList::VacuumFanSpeed => 32, // VacuumEntityFeature.FAN_SPEED
            ModeList::Source => 2048,       // MediaPlayerEntityFeature.SELECT_SOURCE
            ModeList::SoundMode => 65536,   // MediaPlayerEntityFeature.SELECT_SOUND_MODE
            _ => 0,
        }
    }

    /// The attribute holding the current mode; `None`: it is the state.
    pub fn current_attr(self) -> Option<&'static str> {
        match self {
            ModeList::Select | ModeList::Hvac | ModeList::Alarm => None,
            ModeList::LockCommand | ModeList::VacuumCommand | ModeList::MowerCommand => None,
            ModeList::VacuumFanSpeed => Some("fan_speed"),
            ModeList::ValveCommand | ModeList::HumidifierPower => None,
            ModeList::TimerAction | ModeList::TimerPreset | ModeList::CounterAction => None,
            // The current one is the state (see `mode_current`).
            ModeList::WaterHeater => Some("operation_mode"),
            ModeList::HumidifierMode => Some("mode"),
            ModeList::Preset | ModeList::FanPreset => Some("preset_mode"),
            ModeList::FanDirection => Some("direction"),
            ModeList::FanOscillate => Some("oscillating"),
            ModeList::Fan => Some("fan_mode"),
            ModeList::Swing => Some("swing_mode"),
            ModeList::SwingHorizontal => Some("swing_horizontal_mode"),
            ModeList::Effect => Some("effect"),
            ModeList::Source => Some("source"),
            ModeList::SoundMode => Some("sound_mode"),
        }
    }
}

/// The current mode of a list (the state for a select or the hvac mode).
pub fn mode_current(st: &EntityState, list: ModeList) -> Option<&str> {
    if matches!(
        list,
        ModeList::LockCommand
            | ModeList::VacuumCommand
            | ModeList::MowerCommand
            | ModeList::TimerAction
            | ModeList::TimerPreset
            | ModeList::CounterAction
    ) {
        return None;
    }
    if list == ModeList::FanOscillate {
        return Some(match st.attr_bool("oscillating") {
            Some(true) => "yes",
            _ => "no",
        });
    }
    if list == ModeList::WaterHeater {
        return Some(&st.state);
    }
    if list == ModeList::ValveCommand {
        return match st.state.as_str() {
            "open" | "opening" | "closing" => Some("open_valve"),
            "closed" => Some("close_valve"),
            _ => None,
        };
    }
    match list.current_attr() {
        None => Some(st.state.as_str()),
        Some(a) => st.attr_str(a),
    }
}

/// An alarm that rings or is about to: it can only be disarmed.
fn alarm_changing(st: &EntityState) -> bool {
    matches!(st.state.as_str(), "triggered" | "arming" | "pending")
}

/// The modes of an alarm, in HA's order, with their `supported_features` bit.
const ALARM_MODES: &[(&str, u64)] = &[
    ("disarmed", 0),
    ("armed_custom_bypass", 16),
    ("armed_vacation", 32),
    ("armed_night", 4),
    ("armed_away", 2),
    ("armed_home", 1),
];

/// Whether a lock can get this command (`lock`, `unlock` or `open`) now.
pub fn lock_can(st: &EntityState, command: &str) -> bool {
    let already = match command {
        "lock" => "locked",
        "unlock" => "unlocked",
        _ => "open",
    };
    !st.is_unavailable()
        && (st.attr_bool("assumed_state") == Some(true)
            || !(st.state == already
                || matches!(st.state.as_str(), "opening" | "unlocking" | "locking")))
}

/// The services behind a vacuum's buttons: of the commands the card names,
/// else HA's three, those it supports.
fn vacuum_commands(st: &EntityState, only: &[String]) -> Vec<String> {
    const PAUSE: u64 = 4;
    const STATE: u64 = 4096;
    const START: u64 = 8192;
    let has = |bit: u64| supported(st) & bit != 0;
    let service = |command: &str| match command {
        // Old integrations have one service for both.
        "start_pause" if has(PAUSE) && !has(STATE) && !has(START) => Some("start_pause"),
        "start_pause" if has(PAUSE) && vacuum_cleaning(st) => Some("pause"),
        "start_pause" if has(PAUSE) || has(START) => Some("start"),
        "stop" if has(8) => Some("stop"),
        "clean_spot" if has(1024) => Some("clean_spot"),
        "locate" if has(512) => Some("locate"),
        "return_home" if has(16) => Some("return_to_base"),
        _ => None,
    };
    services(only, &["start_pause", "stop", "return_home"], service)
}

fn vacuum_cleaning(st: &EntityState) -> bool {
    matches!(st.state.as_str(), "cleaning" | "on")
}

/// The same for a lawn mower.
fn mower_commands(st: &EntityState, only: &[String]) -> Vec<String> {
    const START: u64 = 1;
    const PAUSE: u64 = 2;
    let has = |bit: u64| supported(st) & bit != 0;
    let service = |command: &str| match command {
        "start_pause" if has(PAUSE) && st.state == "mowing" => Some("pause"),
        "start_pause" if has(PAUSE) || has(START) => Some("start_mowing"),
        "stop" if has(8) => Some("stop"),
        "dock" if has(4) => Some("dock"),
        _ => None,
    };
    services(only, &["start_pause", "stop", "dock"], service)
}

fn services(
    only: &[String],
    default: &[&str],
    service: impl Fn(&str) -> Option<&'static str>,
) -> Vec<String> {
    let found: Vec<Option<&str>> = if only.is_empty() {
        default.iter().map(|c| service(c)).collect()
    } else {
        only.iter().map(|c| service(c)).collect()
    };
    found.into_iter().flatten().map(str::to_string).collect()
}

fn at_limit(st: &EntityState, attr: &str) -> bool {
    st.attr_f64(attr).is_some_and(|l| st.state.parse() == Ok(l))
}

/// Whether a command of a lock, vacuum, mower, timer or counter applies in its state.
pub fn command_applies(st: &EntityState, list: ModeList, command: &str) -> bool {
    let state = st.state.as_str();
    match (list, command) {
        (ModeList::LockCommand, _) => lock_can(st, command),
        (ModeList::VacuumCommand, "start") => !vacuum_cleaning(st),
        (ModeList::VacuumCommand, "stop") => !matches!(state, "docked" | "off" | "idle"),
        (ModeList::VacuumCommand, "return_to_base") => state != "returning",
        (ModeList::MowerCommand, "start_mowing") => supported(st) & 1 != 0 && state != "mowing",
        (ModeList::MowerCommand, "stop") => !matches!(state, "docked" | "idle"),
        (ModeList::MowerCommand, "dock") => state != "docked",
        (ModeList::TimerAction, "pause") => state == "active",
        (ModeList::TimerAction, "cancel" | "finish") => state != "idle",
        (ModeList::CounterAction, "increment") => !at_limit(st, "maximum"),
        (ModeList::CounterAction, "decrement") => !at_limit(st, "minimum"),
        _ => true,
    }
}

/// Whether HA wants a code for this mode of an alarm or command of a lock.
pub fn needs_code(st: &EntityState, list: ModeList, mode: &str) -> bool {
    let has_code = st.attr_str("code_format").is_some_and(|c| !c.is_empty());
    match list {
        ModeList::Alarm if mode != "disarmed" => {
            has_code && st.attr_bool("code_arm_required") == Some(true)
        }
        ModeList::Alarm | ModeList::LockCommand => has_code,
        _ => false,
    }
}

/// The modes to offer: the entity's, or those of `only` it has, in that order.
pub fn offered_modes(st: &EntityState, list: ModeList, only: &[String]) -> Vec<String> {
    match list {
        ModeList::VacuumCommand => return vacuum_commands(st, only),
        ModeList::MowerCommand => return mower_commands(st, only),
        ModeList::TimerAction => {
            return services(only, &["start", "pause", "cancel"], |a| match a {
                "start" if st.state == "active" => Some("restart"),
                "start" => Some("start"),
                "pause" => Some("pause"),
                "cancel" => Some("cancel"),
                "finish" => Some("finish"),
                _ => None,
            })
        }
        ModeList::CounterAction => {
            return services(only, &["decrement", "reset", "increment"], |a| match a {
                "decrement" => Some("decrement"),
                "reset" => Some("reset"),
                "increment" => Some("increment"),
                _ => None,
            })
        }
        _ => {}
    }
    let all = mode_options(st, list);
    // Whatever modes the card names: an alarm going off can be stopped.
    if list == ModeList::Alarm && alarm_changing(st) {
        return all;
    }
    if only.is_empty() {
        all
    } else {
        only.iter().filter(|m| all.contains(m)).cloned().collect()
    }
}

/// The modes an entity lists for `list`, in order.
pub fn mode_options(st: &EntityState, list: ModeList) -> Vec<String> {
    if list == ModeList::Alarm {
        let changing = alarm_changing(st);
        return ALARM_MODES
            .iter()
            .filter(|(m, bit)| *m == "disarmed" || (!changing && supported(st) & bit != 0))
            .map(|(m, _)| m.to_string())
            .collect();
    }
    if list == ModeList::ValveCommand {
        // Stop only where HA has buttons and not a switch: the state is a guess.
        let guess = st.attr_bool("assumed_state") == Some(true) || st.state == "unknown";
        return [("close_valve", 2), ("stop_valve", 8), ("open_valve", 1)]
            .iter()
            .filter(|(m, bit)| supported(st) & bit != 0 && (guess || *m != "stop_valve"))
            .map(|(m, _)| m.to_string())
            .collect();
    }
    if let Some(fixed) = list.fixed_options() {
        return fixed.iter().map(|m| m.to_string()).collect();
    }
    let mut modes: Vec<String> = match st.attributes.get(list.options_attr()) {
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| match v {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Null => None,
                other => Some(other.to_string()),
            })
            .collect(),
        _ => Vec::new(),
    };
    if list == ModeList::WaterHeater {
        // In HA's order, those it does not know last.
        modes.sort_by_key(|m| {
            const ORDER: [&str; 7] = [
                "off",
                "high_demand",
                "performance",
                "eco",
                "heat_pump",
                "gas",
                "electric",
            ];
            ORDER.iter().position(|o| o == m).unwrap_or(ORDER.len())
        });
    }
    modes
}

fn number_slider(st: &EntityState) -> SliderSpec {
    let min = st.attr_f64("min").unwrap_or(0.0);
    let max = st.attr_f64("max").unwrap_or(100.0);
    // A number without a unit over 0–1 or 0–100 is a level (a volume, say): show it
    // as a percentage, as for a media player's volume.
    let unit = match st.unit() {
        Some("%") => "%".into(),
        Some(u) if u.starts_with('°') => u.to_string().into(),
        Some(u) => format!(" {u}").into(),
        None if min == 0.0 && (max == 1.0 || max == 100.0) => "%".into(),
        None => "".into(),
    };
    SliderSpec {
        kind: SliderKind::Number,
        min,
        max,
        step: st.attr_f64("step").unwrap_or(1.0),
        value: st.numeric_state().unwrap_or(0.0),
        unit,
    }
}

/// Controls for a tile card's feature list.
fn is_measured(s: &EntityState) -> bool {
    s.unit().is_some() || s.attr_str("state_class").is_some()
}

pub fn feature_control(entity_id: &str, feature: &Feature, st: Option<&EntityState>) -> Control {
    let domain = domain_of(entity_id);
    match feature {
        Feature::Toggle => Control::Toggle,
        Feature::CoverOpenClose | Feature::CoverTilt => Control::OpenCloseStop,
        Feature::ValvePosition => match st {
            Some(s) if domain == "valve" && supported(s) & 4 != 0 => {
                feature_control(entity_id, &Feature::CoverPosition, st)
            }
            _ => Control::None,
        },
        Feature::CoverPosition => Control::Slider(SliderSpec {
            kind: SliderKind::CoverPosition,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            value: st
                .and_then(|s| s.attr_f64("current_position"))
                .unwrap_or(0.0),
            unit: "%".into(),
        }),
        Feature::CoverTiltPosition => Control::Slider(SliderSpec {
            kind: SliderKind::CoverTilt,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            value: st
                .and_then(|s| s.attr_f64("current_tilt_position"))
                .unwrap_or(0.0),
            unit: "%".into(),
        }),
        Feature::LightBrightness => Control::Slider(SliderSpec {
            kind: SliderKind::BrightnessPct,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            value: st
                .filter(|s| s.state == "on")
                .and_then(|s| s.attr_f64("brightness"))
                .map(|b| (b * 100.0 / 255.0).round())
                .unwrap_or(0.0),
            unit: "%".into(),
        }),
        // As in HA: only for a fan that can set its speed (SET_SPEED).
        Feature::FanSpeed { style } => match st {
            Some(s) if domain == "fan" && supported(s) & 1 != 0 => {
                if fan_speed_style(s, *style) == FanSpeedStyle::Buttons {
                    Control::ModeButtons
                } else {
                    Control::Slider(SliderSpec {
                        kind: SliderKind::FanPercentage,
                        min: 0.0,
                        max: 100.0,
                        step: fan_step(s),
                        value: fan_percentage(s).round().max(0.0),
                        unit: "%".into(),
                    })
                }
            }
            _ => Control::None,
        },
        Feature::NumericInput => st
            .map(|s| Control::Slider(number_slider(s)))
            .unwrap_or(Control::None),
        Feature::TargetTemperature => Control::Slider(SliderSpec {
            kind: SliderKind::Temperature,
            min: st.and_then(|s| s.attr_f64("min_temp")).unwrap_or(7.0),
            max: st.and_then(|s| s.attr_f64("max_temp")).unwrap_or(35.0),
            step: st
                .and_then(|s| s.attr_f64("target_temp_step"))
                .unwrap_or(0.5),
            value: st.and_then(|s| s.attr_f64("temperature")).unwrap_or(20.0),
            unit: "°".into(),
        }),
        Feature::UpdateActions => {
            if st.is_some_and(|s| s.state == "on") {
                Control::Install
            } else {
                Control::None
            }
        }
        Feature::MediaPlayerVolumeSlider => match st {
            Some(s) if crate::media::MediaFeatures::of(s).volume => Control::Slider(SliderSpec {
                kind: SliderKind::Volume,
                min: 0.0,
                max: 100.0,
                step: 1.0,
                value: (s.attr_f64("volume_level").unwrap_or(0.0) * 100.0).round(),
                unit: "%".into(),
            }),
            _ => Control::None,
        },
        Feature::Button { .. } => match domain {
            "button" => Control::Press,
            _ => Control::Run,
        },
        Feature::SelectOptions => match domain {
            "select" | "input_select" => Control::Select,
            _ => Control::None,
        },
        // As in HA: nothing when the entity has none of the modes.
        Feature::Modes { list, style, only } => match st {
            Some(s)
                if list.applies_to(domain)
                    && supported(s) & list.feature_bit() == list.feature_bit()
                    // Presets are not in the state (crate::favorites).
                    && (*list == ModeList::TimerPreset
                        || !offered_modes(s, *list, only).is_empty()) =>
            {
                match style {
                    ModeStyle::Icons => Control::ModeButtons,
                    ModeStyle::Dropdown => Control::Select,
                }
            }
            _ => Control::None,
        },
        // TARGET_HUMIDITY (4) in supported_features.
        Feature::TargetHumidity => match st {
            Some(s)
                if domain == "climate"
                    && s.attr_f64("supported_features").unwrap_or(0.0) as u64 & 4 != 0 =>
            {
                Control::Slider(SliderSpec {
                    kind: SliderKind::Humidity,
                    min: s.attr_f64("min_humidity").unwrap_or(30.0),
                    max: s.attr_f64("max_humidity").unwrap_or(99.0),
                    step: 1.0,
                    value: s.attr_f64("humidity").unwrap_or(50.0),
                    // Not "%" (the position in the range): the humidity itself.
                    unit: " %".into(),
                })
            }
            _ => Control::None,
        },
        Feature::LightColorTemp => match st {
            Some(s) if domain == "light" && light_supports_color_temp(s) => {
                let (min, max) = kelvin_range(s);
                Control::Slider(SliderSpec {
                    kind: SliderKind::ColorTemp,
                    min,
                    max,
                    step: 1.0,
                    // Below the range when the light shows a colour (no
                    // temperature): as in HA, no thumb.
                    value: s.attr_f64("color_temp_kelvin").unwrap_or(min - 1.0),
                    unit: " K".into(),
                })
            }
            _ => Control::None,
        },
        Feature::LightColor { controls } => match st {
            Some(s) if domain == "light" && light_supports_color(s) => match controls {
                ColorControls::Hue => Control::Slider(hue_slider(s)),
                ColorControls::Saturation => Control::Slider(saturation_slider(s)),
                ColorControls::HueSaturation => Control::HueSaturation,
            },
            _ => Control::None,
        },
        Feature::MediaPlayback { .. } => match st {
            Some(_) if domain == "media_player" => Control::Playback,
            _ => Control::None,
        },
        Feature::MediaVolumeButtons { step, .. } => match st {
            Some(s) if domain == "media_player" && crate::media::MediaFeatures::of(s).volume => {
                Control::VolumeButtons(SliderSpec {
                    kind: SliderKind::Volume,
                    min: 0.0,
                    max: 100.0,
                    step: f64::from((*step).max(1)),
                    value: (s.attr_f64("volume_level").unwrap_or(0.0) * 100.0).round(),
                    unit: " %".into(),
                })
            }
            _ => Control::None,
        },
        // The favourites themselves come from the registry (crate::favorites).
        Feature::LightColorFavorites => match st {
            Some(s)
                if domain == "light"
                    && (light_supports_color(s) || light_supports_color_temp(s)) =>
            {
                Control::ColorFavorites
            }
            _ => Control::None,
        },
        // As in HA: sensors with a unit or a state class.
        Feature::TrendGraph { .. } => match st {
            Some(s) if domain == "sensor" && is_measured(s) => Control::TrendGraph,
            _ => Control::None,
        },
        Feature::BarGauge { min, max, .. } => match st {
            Some(s) if domain == "sensor" && is_measured(s) && min < max => {
                match s.state.trim().parse::<f64>() {
                    Ok(v) if v.is_finite() => {
                        Control::BarGauge(((v - min) / (max - min)).clamp(0.0, 1.0))
                    }
                    _ => Control::None,
                }
            }
            _ => Control::None,
        },
        // FORECAST_DAILY (1), _HOURLY (2) and _TWICE_DAILY (4).
        Feature::Forecast(_) => match st {
            Some(s) if domain == "weather" && supported(s) & 7 != 0 => Control::Forecast,
            _ => Control::None,
        },
        Feature::LockOpenDoor => match st {
            Some(s) if domain == "lock" && supported(s) & 1 != 0 => Control::OpenDoor,
            _ => Control::None,
        },
        // SET_POSITION (4) and SET_TILT_POSITION (128) in supported_features.
        Feature::CoverFavorites { tilt } => match st {
            Some(s) if domain == "cover" && supported(s) & if *tilt { 128 } else { 4 } != 0 => {
                Control::PositionButtons
            }
            Some(s) if domain == "valve" && !tilt && supported(s) & 4 != 0 => {
                Control::PositionButtons
            }
            _ => Control::None,
        },
        Feature::Unknown(_) => Control::None,
    }
}

// Fan speeds, as HA's frontend computes them (`src/data/fan.ts`).

/// Fans with up to this many speeds (off included) show buttons by default.
const FAN_SPEED_COUNT_MAX_FOR_BUTTONS: usize = 6;
/// Above this many speeds (off included) a fan has no list of speeds.
const FAN_SPEED_COUNT_MAX_FOR_DISCRETE_SPEEDS: usize = 11;

/// `percentage_step`, 1 when the fan gives none.
fn fan_step(s: &EntityState) -> f64 {
    s.attr_f64("percentage_step").unwrap_or(1.0)
}

/// The fan's percentage while it is on, else 0.
fn fan_percentage(s: &EntityState) -> f64 {
    if is_active("fan", &s.state) {
        s.attr_f64("percentage").unwrap_or(0.0)
    } else {
        0.0
    }
}

/// The number of speeds, off included.
pub fn fan_speed_count(s: &EntityState) -> usize {
    let n = (100.0 / fan_step(s)).round();
    if n.is_finite() && n >= 0.0 {
        n as usize + 1
    } else {
        usize::MAX
    }
}

/// The fan's speeds, off first: off/on, off/low/high, off/low/medium/high,
/// else off and numbers; `None` for more than 11 speeds.
pub fn fan_speeds(s: &EntityState) -> Option<Vec<String>> {
    let named: &[&str] = match fan_speed_count(s) {
        2 => &["off", "on"],
        3 => &["off", "low", "high"],
        4 => &["off", "low", "medium", "high"],
        n if n <= FAN_SPEED_COUNT_MAX_FOR_DISCRETE_SPEEDS => {
            return Some(
                std::iter::once("off".to_string())
                    .chain((1..n).map(|i| i.to_string()))
                    .collect(),
            )
        }
        _ => return None,
    };
    Some(named.iter().map(|s| s.to_string()).collect())
}

/// Buttons or slider: `style` when the fan allows the choice (3 to 11
/// speeds), else buttons up to 6 speeds.
pub fn fan_speed_style(s: &EntityState, style: Option<FanSpeedStyle>) -> FanSpeedStyle {
    let n = fan_speed_count(s);
    match style {
        Some(st) if (3..=FAN_SPEED_COUNT_MAX_FOR_DISCRETE_SPEEDS).contains(&n) => st,
        _ if n <= FAN_SPEED_COUNT_MAX_FOR_BUTTONS => FanSpeedStyle::Buttons,
        _ => FanSpeedStyle::Slider,
    }
}

/// The current speed: the percentage over the step, rounded ("off" past the list).
pub fn fan_current_speed(s: &EntityState) -> String {
    let i = (fan_percentage(s) / fan_step(s)).round();
    fan_speeds(s)
        .and_then(|v| (i >= 0.0).then(|| v.get(i as usize).cloned()).flatten())
        .unwrap_or_else(|| "off".into())
}

/// The percentage `fan.set_percentage` gets for a speed: its place times the step.
pub fn fan_speed_percentage(s: &EntityState, speed: &str) -> f64 {
    fan_speeds(s)
        .and_then(|v| v.iter().position(|x| x == speed))
        .map(|i| (i as f64 * fan_step(s)).floor())
        .unwrap_or(0.0)
}

/// A speed's icon; `None` for a numbered speed (shown as its number).
pub fn fan_speed_icon(s: &EntityState, speed: &str) -> Option<&'static str> {
    match speed {
        "on" => return Some("mdi:fan"),
        "off" => return Some("mdi:fan-off"),
        _ if speed.parse::<f64>().is_ok() => return None,
        _ => {}
    }
    let i = fan_speeds(s)
        .and_then(|v| v.iter().position(|x| x == speed))
        .unwrap_or(1);
    ["mdi:fan-speed-1", "mdi:fan-speed-2", "mdi:fan-speed-3"]
        .get(i.wrapping_sub(1))
        .copied()
}

fn supported(s: &EntityState) -> u64 {
    s.attr_f64("supported_features").unwrap_or(0.0) as u64
}

/// The light's colour modes (`supported_color_modes`).
fn color_modes(s: &EntityState) -> Vec<&str> {
    match s.attributes.get("supported_color_modes") {
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect(),
        _ => Vec::new(),
    }
}

const COLOR_MODES: [&str; 5] = ["hs", "xy", "rgb", "rgbw", "rgbww"];

/// HA's `lightSupportsColorMode(…, COLOR_TEMP)`.
pub fn light_supports_color_temp(s: &EntityState) -> bool {
    color_modes(s).contains(&"color_temp")
}

/// HA's `lightSupportsColor`: one of the colour modes.
pub fn light_supports_color(s: &EntityState) -> bool {
    color_modes(s).iter().any(|m| COLOR_MODES.contains(m))
}

/// The light's colour temperatures, K (HA's defaults: 2000–6500).
pub fn kelvin_range(s: &EntityState) -> (f64, f64) {
    (
        s.attr_f64("min_color_temp_kelvin").unwrap_or(2000.0),
        s.attr_f64("max_color_temp_kelvin").unwrap_or(6500.0),
    )
}

/// `hs_color` as (hue, saturation), when the light reports it.
pub fn hs_color(s: &EntityState) -> Option<(f64, f64)> {
    match s.attributes.get("hs_color") {
        Some(serde_json::Value::Array(a)) if a.len() == 2 => Some((a[0].as_f64()?, a[1].as_f64()?)),
        _ => None,
    }
}

/// The colour to send when the hue moves: as in HA, the saturation is kept
/// while the light shows a colour, else full.
pub fn hs_for_hue(s: Option<&EntityState>, hue: f64) -> (f64, f64) {
    let in_color = s
        .and_then(|s| s.attr_str("color_mode"))
        .is_some_and(|m| COLOR_MODES.contains(&m));
    let sat = s
        .and_then(hs_color)
        .map(|(_, sat)| sat)
        .filter(|_| in_color);
    (hue, sat.unwrap_or(100.0))
}

/// The colour to send when the saturation moves: the light's hue (else red).
pub fn hs_for_saturation(s: Option<&EntityState>, sat: f64) -> (f64, f64) {
    (s.and_then(hs_color).map_or(0.0, |(h, _)| h), sat)
}

pub fn hue_slider(s: &EntityState) -> SliderSpec {
    SliderSpec {
        kind: SliderKind::Hue,
        min: 0.0,
        max: 360.0,
        step: 1.0,
        value: hs_color(s).map_or(0.0, |(h, _)| h),
        unit: "°".into(),
    }
}

pub fn saturation_slider(s: &EntityState) -> SliderSpec {
    SliderSpec {
        kind: SliderKind::Saturation,
        min: 0.0,
        max: 100.0,
        step: 1.0,
        value: hs_color(s).map_or(0.0, |(_, sat)| sat),
        unit: " %".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn light_color_features_follow_color_modes() {
        let light = |modes: serde_json::Value| {
            EntityState::new("on")
                .with_attr("supported_color_modes", modes)
                .with_attr("color_mode", json!("hs"))
                .with_attr("hs_color", json!([210.0, 60.0]))
                .with_attr("color_temp_kelvin", json!(3000))
                .with_attr("min_color_temp_kelvin", json!(2200))
                .with_attr("max_color_temp_kelvin", json!(4000))
                .with_attr("effect_list", json!(["none", "colorloop"]))
                .with_attr("effect", json!("colorloop"))
                .with_attr("supported_features", json!(4))
        };
        let both = light(json!(["color_temp", "hs"]));
        let temp_only = light(json!(["color_temp"]));
        let dim_only = light(json!(["brightness"]));
        let ct = Feature::LightColorTemp;
        let hue = Feature::LightColor {
            controls: ColorControls::Hue,
        };
        let hs = Feature::LightColor {
            controls: ColorControls::HueSaturation,
        };
        match feature_control("light.l", &ct, Some(&both)) {
            Control::Slider(s) => {
                assert_eq!(
                    (s.kind, s.min, s.max, s.value),
                    (SliderKind::ColorTemp, 2200.0, 4000.0, 3000.0)
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            feature_control("light.l", &ct, Some(&dim_only)),
            Control::None
        );
        // In colour mode there is no temperature: below the range (no thumb).
        let no_temp = both
            .clone()
            .with_attr("color_temp_kelvin", serde_json::Value::Null);
        match feature_control("light.l", &ct, Some(&no_temp)) {
            Control::Slider(s) => assert!(s.value < s.min),
            other => panic!("{other:?}"),
        }
        match feature_control("light.l", &hue, Some(&both)) {
            Control::Slider(s) => {
                assert_eq!((s.kind, s.value, s.max), (SliderKind::Hue, 210.0, 360.0))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            feature_control("light.l", &hs, Some(&both)),
            Control::HueSaturation
        );
        // Colour temperature only, or not a light: no colour sliders.
        assert_eq!(
            feature_control("light.l", &hue, Some(&temp_only)),
            Control::None
        );
        assert_eq!(
            feature_control("switch.l", &hue, Some(&both)),
            Control::None
        );
        // Effects: EFFECT supported and a list.
        let fx = Feature::Modes {
            list: ModeList::Effect,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        assert_eq!(
            feature_control("light.l", &fx, Some(&both)),
            Control::Select
        );
        let no_fx = both.clone().with_attr("supported_features", json!(0));
        assert_eq!(feature_control("light.l", &fx, Some(&no_fx)), Control::None);
        assert_eq!(mode_current(&both, ModeList::Effect), Some("colorloop"));
        // Favourites: a light with colour or colour temperature.
        let fav = Feature::LightColorFavorites;
        assert_eq!(
            feature_control("light.l", &fav, Some(&temp_only)),
            Control::ColorFavorites
        );
        assert_eq!(
            feature_control("light.l", &fav, Some(&dim_only)),
            Control::None
        );
        assert_eq!(feature_control("light.l", &fav, None), Control::None);
        // Ranges default as in HA.
        assert_eq!(kelvin_range(&EntityState::new("on")), (2000.0, 6500.0));
    }

    #[test]
    fn media_features_follow_supported_features() {
        let player = |flags: u64| {
            EntityState::new("on")
                .with_attr("supported_features", json!(flags))
                .with_attr("source_list", json!(["TV"]))
                .with_attr("sound_mode_list", json!(["movie"]))
                .with_attr("volume_level", json!(0.42))
        };
        let source = Feature::Modes {
            list: ModeList::Source,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        let sound = Feature::Modes {
            list: ModeList::SoundMode,
            style: ModeStyle::Dropdown,
            only: vec![],
        };
        let vol = Feature::MediaVolumeButtons {
            step: 10,
            show_mute: true,
        };
        assert_eq!(
            feature_control("media_player.m", &source, Some(&player(2048))),
            Control::Select
        );
        assert_eq!(
            feature_control("media_player.m", &source, Some(&player(0))),
            Control::None
        );
        assert_eq!(
            feature_control("media_player.m", &sound, Some(&player(65536))),
            Control::Select
        );
        let no_list = player(65536).with_attr("sound_mode_list", json!([]));
        assert_eq!(
            feature_control("media_player.m", &sound, Some(&no_list)),
            Control::None
        );
        match feature_control("media_player.m", &vol, Some(&player(4))) {
            Control::VolumeButtons(s) => assert_eq!((s.value, s.step), (42.0, 10.0)),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            feature_control("media_player.m", &vol, Some(&player(0))),
            Control::None
        );
        let pb = Feature::MediaPlayback {
            controls: None,
            hide_disabled: false,
        };
        assert_eq!(
            feature_control("media_player.m", &pb, Some(&player(0))),
            Control::Playback
        );
        assert_eq!(
            feature_control("light.l", &pb, Some(&player(0))),
            Control::None
        );
    }

    #[test]
    fn hue_and_saturation_keep_the_other_as_ha_does() {
        let in_color = EntityState::new("on")
            .with_attr("color_mode", json!("hs"))
            .with_attr("hs_color", json!([30.0, 40.0]));
        let in_temp = in_color
            .clone()
            .with_attr("color_mode", json!("color_temp"));
        assert_eq!(hs_for_hue(Some(&in_color), 200.0), (200.0, 40.0));
        assert_eq!(hs_for_hue(Some(&in_temp), 200.0), (200.0, 100.0));
        assert_eq!(hs_for_hue(None, 200.0), (200.0, 100.0));
        assert_eq!(hs_for_saturation(Some(&in_temp), 70.0), (30.0, 70.0));
        assert_eq!(hs_for_saturation(None, 70.0), (0.0, 70.0));
    }

    #[test]
    fn state_content_joins_parts() {
        let np = EntityState::new("Lumen")
            .with_attr("artist", json!("Tessellate"))
            .with_attr("album", json!(""))
            .with_attr("track", json!(3));
        let parts = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let text =
            |p: &[&str]| state_content_text("sensor.np", "Player", &np, &parts(p), 0.0, None);
        assert_eq!(text(&["state", "artist"]), "Lumen · Tessellate");
        assert_eq!(
            text(&["artist", "album", "missing", "track"]),
            "Tessellate · 3"
        );
        assert_eq!(text(&["missing"]), "Lumen", "nothing left: the state");
        assert_eq!(text(&[]), "Lumen");
    }

    #[test]
    fn domains_and_activity() {
        assert_eq!(domain_of("switch.table_lamp"), "switch");
        assert!(is_toggleable("switch"));
        assert!(!is_toggleable("sensor"));
        assert!(is_active("switch", "on"));
        assert!(!is_active("switch", "off"));
        assert!(is_active("cover", "open"));
        assert!(!is_active("cover", "closed"));
        assert!(is_active("media_player", "playing"));
        assert!(!is_active("media_player", "standby"));
        assert!(is_active("person", "home"));
        assert!(!is_active("person", "not_home"));
        assert!(!is_active("sensor", "21.5"));
        assert!(!is_active("switch", "unavailable"));
    }

    #[test]
    fn formatting() {
        let t = EntityState::new("21.333").with_attr("unit_of_measurement", json!("°C"));
        assert_eq!(format_state_at("sensor.t", &t, 0.0), "21.33 °C");
        let pct = EntityState::new("85").with_attr("unit_of_measurement", json!("%"));
        assert_eq!(format_state_at("sensor.b", &pct, 0.0), "85%");
        let raw = EntityState::new("12.50").with_attr("unit_of_measurement", json!("MB/s"));
        assert_eq!(format_state_at("sensor.x", &raw, 0.0), "12.5 MB/s");
        let up = EntityState::new("1970-01-01T00:00:00+00:00")
            .with_attr("device_class", json!("timestamp"));
        assert_eq!(format_state_at("sensor.uptime", &up, 90_000.0), "1 d 1 h");
        let conn = EntityState::new("on").with_attr("device_class", json!("connectivity"));
        assert_eq!(format_state_at("binary_sensor.c", &conn, 0.0), "Connected");
        let cov = EntityState::new("open").with_attr("current_position", json!(70));
        assert_eq!(format_state_at("cover.c", &cov, 0.0), "Open · 70%");
        let full = EntityState::new("open").with_attr("current_position", json!(100));
        assert_eq!(format_state_at("cover.c", &full, 0.0), "Open · 100%");
        let light = EntityState::new("on").with_attr("brightness", json!(128));
        assert_eq!(format_state_at("light.l", &light, 0.0), "50%");
        let upd = EntityState::new("on").with_attr("latest_version", json!("8.03"));
        assert_eq!(
            format_state_at("update.u", &upd, 0.0),
            "Update available: 8.03"
        );
        assert_eq!(
            format_state_at("update.u", &EntityState::new("off"), 0.0),
            "Up-to-date"
        );
        assert_eq!(
            format_state_at("person.p", &EntityState::new("not_home"), 0.0),
            "Away"
        );
        assert_eq!(
            format_state_at("switch.s", &EntityState::new("unavailable"), 0.0),
            "Unavailable"
        );
        let mp = EntityState::new("playing").with_attr("media_title", json!("Rai Radio 2"));
        assert_eq!(
            format_state_at("media_player.m", &mp, 0.0),
            "Playing · Rai Radio 2"
        );
        assert_eq!(format_number("1234"), "1234");
        assert_eq!(format_number("0.1000"), "0.1");
    }

    #[test]
    fn translated_states() {
        let tr = Translations::from_json_str(include_str!(
            "../../../tests/fixtures/translations_it.json"
        ))
        .unwrap();
        let tr = Some(&tr);
        assert_eq!(
            format_state_tr("switch.a", &EntityState::new("off"), 0.0, tr),
            "Spento"
        );
        let conn = EntityState::new("off").with_attr("device_class", json!("connectivity"));
        assert_eq!(
            format_state_tr("binary_sensor.c", &conn, 0.0, tr),
            "Disconnesso"
        );
        let cov = EntityState::new("open").with_attr("current_position", json!(70));
        assert_eq!(format_state_tr("cover.c", &cov, 0.0, tr), "Aperto · 70%");
        assert_eq!(
            format_state_tr("person.p", &EntityState::new("not_home"), 0.0, tr),
            "Fuori casa"
        );
        assert_eq!(
            format_state_tr("update.u", &EntityState::new("off"), 0.0, tr),
            "Aggiornato"
        );
        // Numbers and units are untouched.
        let t = EntityState::new("21.4").with_attr("unit_of_measurement", json!("°C"));
        assert_eq!(format_state_tr("sensor.t", &t, 0.0, tr), "21.4 °C");
    }

    #[test]
    fn selects() {
        let st = EntityState::new("Chill_mix · 2024")
            .with_attr("options", json!(["—", "Chill_mix · 2024", "Focus"]));
        for id in ["select.apple_music_playlist", "input_select.mode"] {
            assert_eq!(primary_control(id, Some(&st)), Control::Select);
            assert_eq!(primary_control(id, None), Control::Select);
            // The option verbatim: no capitalising, underscores kept.
            assert_eq!(format_state_at(id, &st, 0.0), "Chill_mix · 2024");
            assert!(!is_active(domain_of(id), &st.state));
            assert_eq!(
                feature_control(id, &Feature::SelectOptions, Some(&st)),
                Control::Select
            );
        }
        assert_eq!(select_options(&st), ["—", "Chill_mix · 2024", "Focus"]);
        assert!(select_options(&EntityState::new("x")).is_empty());
        assert_eq!(
            format_state_at("select.s", &EntityState::new("unavailable"), 0.0),
            "Unavailable"
        );
        assert_eq!(
            feature_control("light.l", &Feature::SelectOptions, Some(&st)),
            Control::None
        );
    }

    #[test]
    fn controls() {
        assert_eq!(primary_control("switch.a", None), Control::Toggle);
        assert_eq!(primary_control("script.a", None), Control::Run);
        assert_eq!(primary_control("button.a", None), Control::Press);
        assert_eq!(primary_control("cover.a", None), Control::OpenCloseStop);
        assert_eq!(primary_control("sensor.a", None), Control::None);
        assert_eq!(
            primary_control("update.a", Some(&EntityState::new("on"))),
            Control::Install
        );
        assert_eq!(
            primary_control("update.a", Some(&EntityState::new("off"))),
            Control::None
        );
        let cov = EntityState::new("open").with_attr("current_position", json!(40));
        match feature_control("cover.a", &Feature::CoverPosition, Some(&cov)) {
            Control::Slider(s) => {
                assert_eq!(s.kind, SliderKind::CoverPosition);
                assert_eq!(s.value, 40.0);
            }
            other => panic!("{other:?}"),
        }
        let light = EntityState::new("on").with_attr("brightness", json!(255));
        match feature_control("light.a", &Feature::LightBrightness, Some(&light)) {
            Control::Slider(s) => assert_eq!(s.value, 100.0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn media_player_volume_slider() {
        let f = Feature::MediaPlayerVolumeSlider;
        // VOLUME_SET (4) | VOLUME_MUTE (8)
        let avr = EntityState::new("on")
            .with_attr("supported_features", json!(12))
            .with_attr("volume_level", json!(0.46));
        match feature_control("media_player.avr", &f, Some(&avr)) {
            Control::Slider(s) => {
                assert_eq!(s.kind, SliderKind::Volume);
                assert_eq!((s.min, s.max, s.step, s.value), (0.0, 100.0, 1.0, 46.0));
                assert_eq!(s.unit, "%");
            }
            other => panic!("{other:?}"),
        }
        let no_volume = EntityState::new("on").with_attr("supported_features", json!(8));
        assert_eq!(
            feature_control("media_player.tv", &f, Some(&no_volume)),
            Control::None
        );
        assert_eq!(feature_control("media_player.tv", &f, None), Control::None);
    }

    #[test]
    fn number_slider_units() {
        let unit_of = |min: f64, max: f64, unit: Option<&str>| {
            let mut st = EntityState::new("0.35")
                .with_attr("min", json!(min))
                .with_attr("max", json!(max));
            if let Some(u) = unit {
                st = st.with_attr("unit_of_measurement", json!(u));
            }
            match primary_control("number.radio_volume", Some(&st)) {
                Control::Slider(s) => s.unit.into_owned(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(unit_of(0.0, 1.0, None), "%", "a unitless 0–1 level");
        assert_eq!(unit_of(0.0, 100.0, None), "%", "a unitless 0–100 level");
        assert_eq!(unit_of(0.0, 30.0, None), "");
        assert_eq!(unit_of(0.0, 100.0, Some("%")), "%");
        assert_eq!(unit_of(-80.0, 18.0, Some("dB")), " dB");
        assert_eq!(unit_of(5.0, 30.0, Some("°C")), "°C");
    }

    fn fan(state: &str, pct: f64, step: f64) -> EntityState {
        EntityState::new(state)
            .with_attr("supported_features", json!(1))
            .with_attr("percentage", json!(pct))
            .with_attr("percentage_step", json!(step))
    }

    #[test]
    fn fan_speeds_as_in_ha() {
        let three = fan("on", 33.0, 100.0 / 3.0);
        assert_eq!(fan_speed_count(&three), 4);
        assert_eq!(
            fan_speeds(&three).unwrap(),
            ["off", "low", "medium", "high"]
        );
        // 33 / 33.3 rounds to the first speed.
        assert_eq!(fan_current_speed(&three), "low");
        assert_eq!(fan_speed_percentage(&three, "medium"), 66.0);
        assert_eq!(fan_speed_percentage(&three, "off"), 0.0);
        assert_eq!(fan_speed_icon(&three, "off"), Some("mdi:fan-off"));
        assert_eq!(fan_speed_icon(&three, "high"), Some("mdi:fan-speed-3"));
        // Off: the off button, whatever the percentage left behind.
        assert_eq!(fan_current_speed(&fan("off", 33.0, 100.0 / 3.0)), "off");

        let two = fan("on", 50.0, 50.0);
        assert_eq!(fan_speeds(&two).unwrap(), ["off", "low", "high"]);
        assert_eq!(fan_speed_icon(&two, "high"), Some("mdi:fan-speed-2"));
        assert_eq!(fan_speeds(&fan("on", 100.0, 100.0)).unwrap(), ["off", "on"]);
        assert_eq!(
            fan_speed_icon(&fan("on", 100.0, 100.0), "on"),
            Some("mdi:fan")
        );

        // More speeds are numbered, and have no icon.
        let five = fan("on", 40.0, 20.0);
        assert_eq!(fan_speeds(&five).unwrap(), ["off", "1", "2", "3", "4", "5"]);
        assert_eq!(fan_current_speed(&five), "2");
        assert_eq!(fan_speed_icon(&five, "2"), None);
        assert_eq!(fan_speed_percentage(&five, "5"), 100.0);
        // Past 11 speeds: no list; a fan without a step has 101.
        assert_eq!(fan_speeds(&fan("on", 40.0, 5.0)), None);
        assert_eq!(fan_speed_count(&EntityState::new("on")), 101);
    }

    #[test]
    fn fan_speed_buttons_or_slider() {
        use FanSpeedStyle::*;
        let f = |step| fan("on", 0.0, step);
        // Default: buttons up to 6 speeds (off included).
        assert_eq!(fan_speed_style(&f(20.0), None), Buttons);
        assert_eq!(fan_speed_style(&f(100.0 / 6.0), None), Slider);
        // `style` counts between 3 and 11 speeds only.
        assert_eq!(fan_speed_style(&f(10.0), Some(Buttons)), Buttons);
        assert_eq!(fan_speed_style(&f(20.0), Some(Slider)), Slider);
        assert_eq!(fan_speed_style(&f(100.0), Some(Slider)), Buttons);
        assert_eq!(fan_speed_style(&f(5.0), Some(Buttons)), Slider);

        let feature = Feature::FanSpeed { style: None };
        assert_eq!(
            feature_control("fan.f", &feature, Some(&f(100.0 / 3.0))),
            Control::ModeButtons
        );
        match feature_control("fan.f", &feature, Some(&fan("on", 42.4, 1.0))) {
            Control::Slider(sl) => assert_eq!((sl.value, sl.step), (42.0, 1.0)),
            other => panic!("{other:?}"),
        }
        // As in HA: nothing without SET_SPEED, or for another domain.
        let no_speed = f(20.0).with_attr("supported_features", json!(0));
        assert_eq!(
            feature_control("fan.f", &feature, Some(&no_speed)),
            Control::None
        );
        assert_eq!(
            feature_control("light.l", &feature, Some(&f(20.0))),
            Control::None
        );
    }
}
