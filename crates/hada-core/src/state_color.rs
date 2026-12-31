//! Colours of tiles, their features and badges, as Home Assistant's default theme
//! has them: the card's `color` while the entity is active, else one for the
//! entity's domain and state.

use serde_json::Value;

use crate::domain::domain_of;
use crate::model::{Feature, HeadingColor, ModeList};
use crate::state::EntityState;

pub type Rgb = [u8; 3];

const RED: Rgb = [0xf4, 0x43, 0x36];
const DEEP_PURPLE: Rgb = [0x6e, 0x41, 0xab];
const INDIGO: Rgb = [0x3f, 0x51, 0xb5];
const BLUE: Rgb = [0x21, 0x96, 0xf3];
/// Of `weather.*` when it rains.
pub const RAIN: Rgb = BLUE;
const LIGHT_BLUE: Rgb = [0x03, 0xa9, 0xf4];
const CYAN: Rgb = [0x00, 0xbc, 0xd4];
const TEAL: Rgb = [0x00, 0x96, 0x88];
const GREEN: Rgb = [0x4c, 0xaf, 0x50];
const LIME: Rgb = [0xcd, 0xdc, 0x39];
const YELLOW: Rgb = [0xff, 0xeb, 0x3b];
const AMBER: Rgb = [0xff, 0xc1, 0x07];
const ORANGE: Rgb = [0xff, 0x98, 0x00];
const DEEP_ORANGE: Rgb = [0xff, 0x6f, 0x22];
const LIGHT_GREY: Rgb = [0xbd, 0xbd, 0xbd];
const GREY: Rgb = [0x9e, 0x9e, 0x9e];
const BLUE_GREY: Rgb = [0x60, 0x7d, 0x8b];
/// HA's success, warning and error colours, as a gauge's `severity` names them.
pub const SEVERITY: [(&str, Rgb); 3] = [
    ("green", [0x43, 0xa0, 0x47]),
    ("yellow", [0xff, 0xa6, 0x00]),
    ("red", [0xdb, 0x44, 0x37]),
];
const PRIMARY: Rgb = [0x00, 0x9a, 0xc7];
/// `--state-icon-color`: an active entity whose domain has no colours (a sensor).
const ICON: Rgb = [0x44, 0x73, 0x9e];
const UNAVAILABLE: Rgb = [0x6f, 0x6f, 0x6f];

/// A `color:` option: one of HA's names, `#rgb` or `#rrggbb`. `None` for anything
/// else, such as `state`: the entity's own colour.
pub fn parse(color: &str) -> Option<Rgb> {
    let color = color.trim();
    if let Some(hex) = color.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 => Some([n >> 8, n >> 4, n].map(|c| (c & 0xf) as u8 * 0x11)),
            6 => Some([n >> 16, n >> 8, n].map(|c| (c & 0xff) as u8)),
            _ => None,
        };
    }
    Some(match color {
        "primary" => PRIMARY,
        "accent" | "orange" => ORANGE,
        "red" => RED,
        "pink" => [0xe9, 0x1e, 0x63],
        "purple" => [0x92, 0x6b, 0xc7],
        "deep-purple" => DEEP_PURPLE,
        "indigo" => INDIGO,
        "blue" => BLUE,
        "light-blue" => LIGHT_BLUE,
        "cyan" => CYAN,
        "teal" => TEAL,
        "green" => GREEN,
        "light-green" => [0x8b, 0xc3, 0x4a],
        "lime" => LIME,
        "yellow" => YELLOW,
        "amber" => AMBER,
        "deep-orange" => DEEP_ORANGE,
        "brown" => [0x79, 0x55, 0x48],
        "light-grey" => LIGHT_GREY,
        "grey" => GREY,
        "dark-grey" => [0x60, 0x60, 0x60],
        "blue-grey" => BLUE_GREY,
        "black" => [0, 0, 0],
        "white" => [0xff, 0xff, 0xff],
        "primary-text" => [0xe1, 0xe1, 0xe1],
        "secondary-text" => [0x9b, 0x9b, 0x9b],
        "disabled" => [0x46, 0x46, 0x46],
        _ => return None,
    })
}

/// HA's `stateActive`: whether the entity shows a colour at all. Wider than
/// [`crate::domain::is_active`], which is about on and off: a sensor with a value
/// is active here.
fn active(domain: &str, state: &str) -> bool {
    // Domains whose state is a time, or nothing yet.
    if matches!(
        domain,
        "button" | "event" | "image" | "input_button" | "notify" | "scene" | "tag" | "datetime"
    ) {
        return state != "unavailable";
    }
    if matches!(state, "unavailable" | "unknown" | "") || (state == "off" && domain != "alert") {
        return false;
    }
    match domain {
        "alarm_control_panel" => state != "disarmed",
        "alert" => state != "idle",
        "cover" | "valve" => state != "closed",
        "person" | "device_tracker" => state != "not_home",
        "lawn_mower" | "vacuum" => !matches!(state, "docked" | "paused" | "idle"),
        "lock" => state != "locked",
        "media_player" => state != "standby",
        "plant" => state == "problem",
        "group" => matches!(state, "on" | "home" | "open" | "locked" | "problem"),
        "timer" => state == "active",
        "camera" => matches!(state, "streaming" | "recording"),
        _ => true,
    }
}

/// HA's `stateColorCss`: the colour of a state; `None` for domains without colours.
/// (HA colours a group like its members; here it has the general colour.)
fn state_color(domain: &str, state: &str, class: Option<&str>) -> Option<Rgb> {
    if state == "unavailable" {
        return Some(UNAVAILABLE);
    }
    if domain == "sensor" && class == Some("battery") {
        return state.trim().parse::<f64>().ok().map(|v| match v {
            v if v >= 70.0 => GREEN,
            v if v >= 30.0 => ORANGE,
            _ => RED,
        });
    }
    // States with a colour of their own, active or not.
    let own = match (domain, state) {
        ("alarm_control_panel", "arming" | "disarming" | "pending") => Some(ORANGE),
        ("alarm_control_panel", "triggered") => Some(RED),
        ("alarm_control_panel", s) if s.starts_with("armed_") => Some(GREEN),
        ("alert", "off") => Some(ORANGE),
        ("alert", "on") => Some(RED),
        ("climate", "auto") => Some(GREEN),
        ("climate", "cool") => Some(BLUE),
        ("climate", "dry") => Some(ORANGE),
        ("climate", "fan_only") => Some(CYAN),
        ("climate", "heat") => Some(DEEP_ORANGE),
        ("lawn_mower" | "vacuum", "error") => Some(RED),
        ("lock", "locked") => Some(GREEN),
        ("lock", "unlocked" | "open" | "jammed") => Some(RED),
        ("lock", "locking" | "unlocking" | "opening") => Some(ORANGE),
        ("person" | "device_tracker", "home") => Some(GREEN),
        ("sun", "below_horizon") => Some(INDIGO),
        ("water_heater", "eco") => Some(GREEN),
        ("water_heater", "electric" | "gas" | "heat_pump") => Some(ORANGE),
        ("water_heater", "high_demand" | "performance") => Some(DEEP_ORANGE),
        ("weather", "clear-night") => Some(DEEP_PURPLE),
        ("weather", "cloudy") => Some(LIGHT_GREY),
        ("weather", "exceptional") => Some(RED),
        ("weather", "fog") => Some(GREY),
        ("weather", "hail") => Some(CYAN),
        ("weather", "lightning") => Some(YELLOW),
        ("weather", "lightning-rainy") => Some(LIME),
        ("weather", "partlycloudy") => Some(BLUE_GREY),
        ("weather", "pouring") => Some(INDIGO),
        ("weather", "rainy") => Some(BLUE),
        ("weather", "snowy") => Some([0xc0, 0xe0, 0xff]),
        ("weather", "snowy-rainy") => Some(LIGHT_BLUE),
        ("weather", "windy" | "windy-variant") => Some(GREEN),
        _ => None,
    };
    if own.is_some() {
        return own;
    }
    let on = match domain {
        "binary_sensor" => match class {
            Some(
                "battery" | "carbon_monoxide" | "gas" | "glass_break" | "heat" | "lock"
                | "moisture" | "problem" | "safety" | "smoke" | "sound" | "tamper",
            ) => RED,
            _ => AMBER,
        },
        "cover" | "valve" | "humidifier" | "person" | "device_tracker" => BLUE,
        "fan" => CYAN,
        "lawn_mower" | "vacuum" => TEAL,
        "media_player" => LIGHT_BLUE,
        "plant" | "siren" => RED,
        "update" => ORANGE,
        "alarm_control_panel"
        | "alert"
        | "automation"
        | "calendar"
        | "camera"
        | "climate"
        | "group"
        | "input_boolean"
        | "light"
        | "lock"
        | "remote"
        | "schedule"
        | "script"
        | "sun"
        | "switch"
        | "timer"
        | "water_heater"
        | "weather" => AMBER,
        _ => return None,
    };
    Some(if active(domain, state) { on } else { GREY })
}

fn of_state(id: &str, st: &EntityState) -> Option<Rgb> {
    state_color(domain_of(id), &st.state, st.attr_str("device_class"))
}

/// A lit light's colour, made strong enough to see (as HA does).
fn light_color(st: &EntityState) -> Option<Rgb> {
    let rgb = st.attributes.get("rgb_color")?.as_array()?;
    let [r, g, b] = rgb.iter().map(Value::as_f64).collect::<Vec<_>>()[..] else {
        return None;
    };
    let c = [r?, g?, b?].map(|c| c.clamp(0.0, 255.0));
    let max = c.iter().copied().fold(0.0, f64::max);
    let min = c.iter().copied().fold(255.0, f64::min);
    let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
    // Near white: only its brightness is set. Pale: at least 40 % saturated.
    let (value, new_sat) = match sat {
        s if s < 0.1 => (225.0, s),
        s if s < 0.4 => (max, 0.4),
        s => (max, s),
    };
    Some(c.map(|c| {
        // How far the channel is below the strongest one, 0..1.
        let below = if max > min {
            (max - c) / (max - min)
        } else {
            0.0
        };
        (value * (1.0 - new_sat * below)).round() as u8
    }))
}

fn card(id: &str, st: Option<&EntityState>, color: Option<Rgb>, tile: bool) -> Rgb {
    let Some(st) = st else { return UNAVAILABLE };
    let domain = domain_of(id);
    let active = active(domain, &st.state);
    let own = match color {
        Some(c) => active.then_some(c),
        // HA shows where a person is on a small badge of the tile.
        None if tile && matches!(domain, "person" | "device_tracker") => None,
        None => (domain == "light")
            .then(|| light_color(st))
            .flatten()
            .or_else(|| of_state(id, st)),
    };
    own.unwrap_or(match (active, tile) {
        (false, _) => GREY,
        (true, true) => ICON,
        (true, false) => PRIMARY,
    })
}

/// The colour of a tile: its icon, the circle around it and most features.
pub fn tile(id: &str, st: Option<&EntityState>, color: Option<Rgb>) -> Rgb {
    card(id, st, color, true)
}

/// The colour of a badge's icon.
pub fn badge(id: &str, st: Option<&EntityState>, color: Option<Rgb>) -> Rgb {
    card(id, st, color, false)
}

/// The colour of the icon of a heading's badge; `None`: the text's.
pub fn heading_badge(id: &str, st: Option<&EntityState>, color: HeadingColor) -> Option<Rgb> {
    let st = st?;
    let active = active(domain_of(id), &st.state);
    match color {
        HeadingColor::Text => None,
        HeadingColor::Fixed(c) => active.then_some(c),
        HeadingColor::State => light_color(st)
            .filter(|_| domain_of(id) == "light")
            // An inactive state's grey is left out, as in HA.
            .or_else(|| of_state(id, st).filter(|c| active || *c != GREY)),
    }
}

/// The colour of a tile's feature: the tile's, with HA's exceptions.
pub fn feature(f: &Feature, id: &str, st: Option<&EntityState>, color: Option<Rgb>) -> Rgb {
    let by_state = || st.and_then(|s| of_state(id, s));
    match f {
        // Not grey while closed: the slider would look disabled.
        Feature::CoverPosition | Feature::CoverTiltPosition | Feature::ValvePosition => color
            .or_else(|| match st {
                Some(s) if s.state != "unavailable" => Some(BLUE),
                _ => None,
            })
            .unwrap_or(UNAVAILABLE),
        Feature::BarGauge { levels, .. } => {
            let value = st.and_then(|s| s.state.trim().parse::<f64>().ok());
            let level = value.and_then(|v| levels.iter().rev().find(|(from, _)| v >= *from));
            level.map_or_else(|| tile(id, st, color), |(_, c)| *c)
        }
        Feature::CoverFavorites { .. } => color
            .or_else(by_state)
            .unwrap_or_else(|| tile(id, st, color)),
        // What the thermostat or fan does, whatever the tile's colour.
        Feature::TargetTemperature
        | Feature::Modes {
            list:
                ModeList::Hvac
                | ModeList::FanOscillate
                | ModeList::Alarm
                | ModeList::ValveCommand
                | ModeList::WaterHeater
                | ModeList::HumidifierPower,
            ..
        } => by_state().unwrap_or_else(|| tile(id, st, color)),
        _ => tile(id, st, color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex([r, g, b]: Rgb) -> String {
        format!("{r:02x}{g:02x}{b:02x}")
    }

    fn st(state: &str, attributes: Value) -> EntityState {
        let mut st = EntityState::new(state);
        st.attributes = attributes.as_object().unwrap().clone();
        st
    }

    #[test]
    fn names_and_hex() {
        let of = |c| parse(c).map(hex);
        assert_eq!(of("teal").as_deref(), Some("009688"));
        assert_eq!(of("deep-orange").as_deref(), Some("ff6f22"));
        assert_eq!(of("#12aBef").as_deref(), Some("12abef"));
        assert_eq!(of("#1af").as_deref(), Some("11aaff"));
        for bad in ["state", "", "#12", "#+12345", "#1234567", "#é1"] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    #[test]
    fn tiles_by_domain_and_state() {
        for (id, state, attributes, want) in [
            ("switch.a", "on", json!({}), "ffc107"),
            ("switch.a", "off", json!({}), "9e9e9e"),
            ("switch.a", "unavailable", json!({}), "6f6f6f"),
            ("cover.a", "open", json!({}), "2196f3"),
            ("cover.a", "closed", json!({}), "9e9e9e"),
            ("fan.a", "on", json!({}), "00bcd4"),
            ("media_player.a", "paused", json!({}), "03a9f4"),
            ("climate.a", "heat", json!({}), "ff6f22"),
            ("climate.a", "heat_cool", json!({}), "ffc107"),
            ("lock.a", "locked", json!({}), "4caf50"),
            ("lock.a", "unlocked", json!({}), "f44336"),
            ("vacuum.a", "docked", json!({}), "9e9e9e"),
            ("alert.a", "off", json!({}), "ff9800"),
            ("weather.a", "lightning-rainy", json!({}), "cddc39"),
            (
                "binary_sensor.a",
                "on",
                json!({"device_class": "door"}),
                "ffc107",
            ),
            (
                "binary_sensor.a",
                "on",
                json!({"device_class": "smoke"}),
                "f44336",
            ),
            (
                "binary_sensor.a",
                "off",
                json!({"device_class": "smoke"}),
                "9e9e9e",
            ),
            ("sensor.a", "21", json!({}), "44739e"),
            ("sensor.a", "unknown", json!({}), "9e9e9e"),
            (
                "sensor.a",
                "70",
                json!({"device_class": "battery"}),
                "4caf50",
            ),
            (
                "sensor.a",
                "69",
                json!({"device_class": "battery"}),
                "ff9800",
            ),
            (
                "sensor.a",
                "29",
                json!({"device_class": "battery"}),
                "f44336",
            ),
            ("scene.a", "unknown", json!({}), "44739e"),
            ("person.a", "home", json!({}), "44739e"),
            // A lit light shows its own colour; a pale one a stronger version.
            ("light.a", "on", json!({"rgb_color": [255, 0, 0]}), "ff0000"),
            (
                "light.a",
                "on",
                json!({"rgb_color": [200, 160, 180]}),
                "c878a0",
            ),
            (
                "light.a",
                "on",
                json!({"rgb_color": [255, 255, 255]}),
                "e1e1e1",
            ),
            ("light.a", "on", json!({"rgb_color": null}), "ffc107"),
            ("light.a", "off", json!({"rgb_color": null}), "9e9e9e"),
        ] {
            let got = hex(tile(id, Some(&st(state, attributes.clone())), None));
            assert_eq!(got, want, "{id} {state} {attributes}");
        }
        assert_eq!(hex(tile("switch.a", None, None)), "6f6f6f");
    }

    #[test]
    fn a_card_color_shows_while_active() {
        let teal = parse("teal");
        let of = |id: &str, state: &str| hex(tile(id, Some(&st(state, json!({}))), teal));
        assert_eq!(of("switch.a", "on"), "009688");
        assert_eq!(of("switch.a", "off"), "9e9e9e");
        assert_eq!(of("sensor.a", "21"), "009688");
        assert_eq!(of("scene.a", "unknown"), "009688");
        assert_eq!(of("lock.a", "locked"), "9e9e9e");
        assert_eq!(of("switch.a", "unavailable"), "9e9e9e");
    }

    #[test]
    fn badges_differ_from_tiles() {
        let of = |id: &str, state: &str| hex(badge(id, Some(&st(state, json!({}))), None));
        assert_eq!(of("sensor.a", "21"), "009ac7");
        assert_eq!(of("person.a", "home"), "4caf50");
        assert_eq!(of("person.a", "Work"), "2196f3");
        assert_eq!(of("person.a", "not_home"), "9e9e9e");
    }

    #[test]
    fn heading_badges_have_a_color_only_when_asked() {
        let teal = HeadingColor::Fixed(parse("teal").unwrap());
        let of = |id: &str, state: &str, color| {
            heading_badge(id, Some(&st(state, json!({}))), color).map(hex)
        };
        assert_eq!(of("switch.a", "on", HeadingColor::Text), None);
        let state = |id, s| of(id, s, HeadingColor::State);
        assert_eq!(state("switch.a", "on").as_deref(), Some("ffc107"));
        assert_eq!(state("switch.a", "off"), None);
        assert_eq!(state("lock.a", "locked").as_deref(), Some("4caf50"));
        assert_eq!(state("weather.a", "fog").as_deref(), Some("9e9e9e"));
        assert_eq!(state("sensor.a", "21"), None);
        assert_eq!(of("switch.a", "on", teal).as_deref(), Some("009688"));
        assert_eq!(of("switch.a", "off", teal), None);
    }

    #[test]
    fn features_with_their_own_color() {
        let teal = parse("teal");
        let of = |f: &Feature, id: &str, state: &str, color| {
            hex(feature(f, id, Some(&st(state, json!({}))), color))
        };
        assert_eq!(of(&Feature::Toggle, "switch.a", "on", teal), "009688");
        assert_eq!(of(&Feature::Toggle, "switch.a", "off", teal), "9e9e9e");
        let cover = Feature::CoverPosition;
        assert_eq!(of(&cover, "cover.a", "closed", None), "2196f3");
        assert_eq!(of(&cover, "cover.a", "closed", teal), "009688");
        assert_eq!(of(&cover, "cover.a", "unavailable", None), "6f6f6f");
        let temperature = Feature::TargetTemperature;
        assert_eq!(of(&temperature, "climate.a", "heat", teal), "ff6f22");
        assert_eq!(of(&temperature, "climate.a", "off", teal), "9e9e9e");
    }
}
