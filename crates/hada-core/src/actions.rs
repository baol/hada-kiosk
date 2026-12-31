//! User actions and their mapping to Home Assistant service calls.

use crate::domain::domain_of;
use crate::model::ActionSpec;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Toggle,
    TurnOn,
    TurnOff,
    /// Light brightness in percent (0–100).
    SetBrightnessPct(u8),
    /// Fan speed percentage.
    SetPercentage(u8),
    OpenCover,
    CloseCover,
    StopCover,
    /// `lock.open`: unlatches the door.
    OpenLock,
    SetCoverPosition(u8),
    SetCoverTilt(u8),
    /// `button.press`.
    Press,
    /// `script.turn_on` / `scene.turn_on`.
    Run,
    /// `update.install`.
    Install,
    /// `number.set_value` / `input_number.set_value`.
    SetValue(f64),
    /// `climate.set_temperature`.
    SetTemperature(f64),
    /// `media_player.media_play_pause`.
    MediaPlayPause,
    /// `media_player.media_previous_track`.
    MediaPrevious,
    /// `media_player.media_next_track`.
    MediaNext,
    /// `media_player.volume_set`, 0.0–1.0.
    VolumeSet(f64),
    /// `media_player.volume_mute`.
    VolumeMute(bool),
    /// `select.select_option` / `input_select.select_option`.
    SelectOption(String),
    /// A mode from one of the lists: a select's option, or
    /// `climate.set_hvac_mode` / `set_preset_mode` / `set_fan_mode` /
    /// `set_swing_mode` / `set_swing_horizontal_mode`.
    SetMode(crate::model::ModeList, String),
    /// `climate.set_humidity`, in %.
    SetHumidity(f64),
    /// `light.turn_on color_temp_kelvin`.
    SetColorTempKelvin(u32),
    /// `light.turn_on hs_color` (hue 0–360, saturation 0–100).
    SetHsColor(f64, f64),
    /// `light.turn_on` with a favourite colour, in its own form.
    SetLightColor(crate::favorites::LightColor),
    /// A `media_player` service without data (`media_play`, `volume_up`, …).
    MediaService(&'static str),
    /// `media_player.shuffle_set`.
    Shuffle(bool),
    /// `media_player.repeat_set` (`off`, `one`, `all`).
    Repeat(&'static str),
    /// Explicit `perform-action` from the dashboard config.
    Perform {
        domain: String,
        service: String,
        data: Value,
        target: Value,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityAction {
    pub entity_id: Arc<str>,
    pub action: Action,
}

/// A `call_service` websocket command payload (without `id`/`type`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceCall {
    pub domain: String,
    pub service: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub service_data: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Value>,
}

impl ServiceCall {
    pub fn new(domain: &str, service: &str, entity_id: &str) -> Self {
        ServiceCall {
            domain: domain.into(),
            service: service.into(),
            service_data: Map::new(),
            target: Some(json!({ "entity_id": entity_id })),
        }
    }

    /// A call without a target (`mqtt.publish`, `notify.*`, …).
    pub fn untargeted(domain: &str, service: &str) -> Self {
        ServiceCall {
            domain: domain.into(),
            service: service.into(),
            service_data: Map::new(),
            target: None,
        }
    }

    pub fn with(mut self, key: &str, value: Value) -> Self {
        self.service_data.insert(key.into(), value);
        self
    }

    pub fn for_entities(domain: &str, service: &str, ids: &[Arc<str>]) -> Self {
        ServiceCall {
            domain: domain.into(),
            service: service.into(),
            service_data: Map::new(),
            target: Some(
                json!({ "entity_id": ids.iter().map(|s| s.as_ref()).collect::<Vec<_>>() }),
            ),
        }
    }
}

impl EntityAction {
    pub fn new(entity_id: &str, action: Action) -> Self {
        EntityAction {
            entity_id: entity_id.into(),
            action,
        }
    }

    pub fn from_spec(entity_id: &str, spec: &ActionSpec) -> Option<Self> {
        match spec {
            ActionSpec::Toggle => Some(Self::new(entity_id, Action::Toggle)),
            ActionSpec::PerformAction {
                domain,
                service,
                data,
                target,
            } => Some(Self::new(
                entity_id,
                Action::Perform {
                    domain: domain.clone(),
                    service: service.clone(),
                    data: data.clone(),
                    target: target.clone(),
                },
            )),
            _ => None,
        }
    }

    /// Map to a service call. `None` when the action makes no sense for the domain.
    pub fn to_service_call(&self) -> Option<ServiceCall> {
        let id = &*self.entity_id;
        let domain = domain_of(id);
        let call = match &self.action {
            Action::Toggle => match domain {
                // A scene has no state to undo; a running script stops, as in HA.
                "scene" => ServiceCall::new("scene", "turn_on", id),
                "button" => ServiceCall::new("button", "press", id),
                "cover" => ServiceCall::new("cover", "toggle", id),
                "lock" => return None,
                "switch" | "light" | "fan" | "input_boolean" | "automation" | "media_player"
                | "script" | "humidifier" | "siren" | "remote" | "climate" | "vacuum" => {
                    ServiceCall::new(domain, "toggle", id)
                }
                _ => ServiceCall::new("homeassistant", "toggle", id),
            },
            Action::TurnOn => ServiceCall::new(service_domain(domain), "turn_on", id),
            Action::TurnOff => ServiceCall::new(service_domain(domain), "turn_off", id),
            Action::SetBrightnessPct(p) => {
                if *p == 0 {
                    ServiceCall::new("light", "turn_off", id)
                } else {
                    ServiceCall::new("light", "turn_on", id)
                        .with("brightness_pct", json!(p.min(&100)))
                }
            }
            Action::SetPercentage(p) => {
                if *p == 0 {
                    ServiceCall::new("fan", "turn_off", id)
                } else {
                    ServiceCall::new("fan", "set_percentage", id)
                        .with("percentage", json!(p.min(&100)))
                }
            }
            Action::OpenCover => ServiceCall::new("cover", "open_cover", id),
            Action::CloseCover => ServiceCall::new("cover", "close_cover", id),
            Action::StopCover => ServiceCall::new("cover", "stop_cover", id),
            Action::OpenLock if domain == "lock" => ServiceCall::new("lock", "open", id),
            Action::OpenLock => return None,
            Action::SetCoverPosition(p) if domain == "valve" => {
                ServiceCall::new("valve", "set_valve_position", id)
                    .with("position", json!(p.min(&100)))
            }
            Action::SetCoverPosition(p) => ServiceCall::new("cover", "set_cover_position", id)
                .with("position", json!(p.min(&100))),
            Action::SetCoverTilt(p) => ServiceCall::new("cover", "set_cover_tilt_position", id)
                .with("tilt_position", json!(p.min(&100))),
            Action::Press => ServiceCall::new("button", "press", id),
            Action::Run => ServiceCall::new(
                if domain == "scene" { "scene" } else { "script" },
                "turn_on",
                id,
            ),
            Action::Install => ServiceCall::new("update", "install", id),
            Action::SetValue(v) => {
                ServiceCall::new(service_domain(domain), "set_value", id).with("value", json!(v))
            }
            Action::SetTemperature(t) => {
                ServiceCall::new("climate", "set_temperature", id).with("temperature", json!(t))
            }
            Action::MediaPlayPause => ServiceCall::new("media_player", "media_play_pause", id),
            Action::MediaPrevious => ServiceCall::new("media_player", "media_previous_track", id),
            Action::MediaNext => ServiceCall::new("media_player", "media_next_track", id),
            Action::VolumeSet(v) => ServiceCall::new("media_player", "volume_set", id).with(
                "volume_level",
                json!((v.clamp(0.0, 1.0) * 100.0).round() / 100.0),
            ),
            Action::VolumeMute(m) => ServiceCall::new("media_player", "volume_mute", id)
                .with("is_volume_muted", json!(m)),
            Action::SelectOption(option) => match domain {
                "select" | "input_select" => {
                    ServiceCall::new(domain, "select_option", id).with("option", json!(option))
                }
                _ => return None,
            },
            Action::SetMode(crate::model::ModeList::Select, option) => {
                return EntityAction::new(id, Action::SelectOption(option.clone()))
                    .to_service_call()
            }
            Action::SetMode(list, mode) => {
                use crate::model::ModeList;
                let (service, field) = match list {
                    ModeList::Hvac => ("set_hvac_mode", "hvac_mode"),
                    ModeList::Preset => ("set_preset_mode", "preset_mode"),
                    ModeList::Fan => ("set_fan_mode", "fan_mode"),
                    ModeList::Swing => ("set_swing_mode", "swing_mode"),
                    ModeList::SwingHorizontal => {
                        ("set_swing_horizontal_mode", "swing_horizontal_mode")
                    }
                    ModeList::Effect => {
                        if domain != "light" {
                            return None;
                        }
                        return Some(
                            ServiceCall::new("light", "turn_on", id).with("effect", json!(mode)),
                        );
                    }
                    ModeList::Source | ModeList::SoundMode => {
                        if domain != "media_player" {
                            return None;
                        }
                        let (service, field) = if *list == ModeList::Source {
                            ("select_source", "source")
                        } else {
                            ("select_sound_mode", "sound_mode")
                        };
                        return Some(
                            ServiceCall::new("media_player", service, id).with(field, json!(mode)),
                        );
                    }
                    // Without a code: HA adds the entity's default one.
                    ModeList::Alarm => {
                        let service = match mode.as_str() {
                            "armed_home" => "alarm_arm_home",
                            "armed_away" => "alarm_arm_away",
                            "armed_night" => "alarm_arm_night",
                            "armed_vacation" => "alarm_arm_vacation",
                            "armed_custom_bypass" => "alarm_arm_custom_bypass",
                            "disarmed" => "alarm_disarm",
                            _ => return None,
                        };
                        return (domain == "alarm_control_panel")
                            .then(|| ServiceCall::new(domain, service, id));
                    }
                    ModeList::VacuumFanSpeed => {
                        return (domain == "vacuum").then(|| {
                            ServiceCall::new(domain, "set_fan_speed", id)
                                .with("fan_speed", json!(mode))
                        });
                    }
                    ModeList::WaterHeater | ModeList::HumidifierMode => {
                        let (service, field) = match list {
                            ModeList::WaterHeater => ("set_operation_mode", "operation_mode"),
                            _ => ("set_mode", "mode"),
                        };
                        return (domain == list.domain()).then(|| {
                            ServiceCall::new(domain, service, id).with(field, json!(mode))
                        });
                    }
                    ModeList::HumidifierPower => {
                        let service = if mode == "on" { "turn_on" } else { "turn_off" };
                        return (domain == list.domain())
                            .then(|| ServiceCall::new(domain, service, id));
                    }
                    ModeList::TimerPreset => {
                        let seconds: u32 = mode.parse().ok()?;
                        return (domain == "timer").then(|| {
                            ServiceCall::new(domain, "start", id).with("duration", json!(seconds))
                        });
                    }
                    ModeList::TimerAction | ModeList::CounterAction => {
                        let service = if mode == "restart" { "start" } else { mode };
                        return (domain == list.domain())
                            .then(|| ServiceCall::new(domain, service, id));
                    }
                    // The mode is the service (see domain::offered_modes).
                    ModeList::VacuumCommand | ModeList::MowerCommand | ModeList::ValveCommand => {
                        return (domain == list.domain())
                            .then(|| ServiceCall::new(domain, mode, id));
                    }
                    ModeList::LockCommand => {
                        let known = domain == "lock" && matches!(mode.as_str(), "lock" | "unlock");
                        return known.then(|| ServiceCall::new("lock", mode, id));
                    }
                    ModeList::FanPreset | ModeList::FanDirection | ModeList::FanOscillate => {
                        if domain != "fan" {
                            return None;
                        }
                        let (service, field, value) = match list {
                            ModeList::FanPreset => ("set_preset_mode", "preset_mode", json!(mode)),
                            ModeList::FanDirection => ("set_direction", "direction", json!(mode)),
                            _ => ("oscillate", "oscillating", json!(mode == "yes")),
                        };
                        return Some(ServiceCall::new("fan", service, id).with(field, value));
                    }
                    ModeList::Select => unreachable!("handled above"),
                };
                if domain != "climate" {
                    return None;
                }
                ServiceCall::new("climate", service, id).with(field, json!(mode))
            }
            Action::SetHumidity(h) => {
                if domain != "climate" {
                    return None;
                }
                ServiceCall::new("climate", "set_humidity", id).with("humidity", json!(h.round()))
            }
            Action::SetColorTempKelvin(k) => {
                if domain != "light" {
                    return None;
                }
                ServiceCall::new("light", "turn_on", id).with("color_temp_kelvin", json!(k))
            }
            Action::MediaService(service) => {
                if domain != "media_player" {
                    return None;
                }
                ServiceCall::new("media_player", service, id)
            }
            Action::Shuffle(on) => {
                if domain != "media_player" {
                    return None;
                }
                ServiceCall::new("media_player", "shuffle_set", id).with("shuffle", json!(on))
            }
            Action::Repeat(mode) => {
                if domain != "media_player" {
                    return None;
                }
                ServiceCall::new("media_player", "repeat_set", id).with("repeat", json!(mode))
            }
            Action::SetLightColor(c) => {
                if domain != "light" {
                    return None;
                }
                let (field, value) = c.service_data();
                ServiceCall::new("light", "turn_on", id).with(field, value)
            }
            Action::SetHsColor(h, s) => {
                if domain != "light" {
                    return None;
                }
                ServiceCall::new("light", "turn_on", id).with(
                    "hs_color",
                    json!([h.round().clamp(0.0, 360.0), s.round().clamp(0.0, 100.0)]),
                )
            }
            Action::Perform {
                domain,
                service,
                data,
                target,
            } => {
                let service_data = match data {
                    Value::Object(m) => m.clone(),
                    _ => Map::new(),
                };
                let target = match target {
                    Value::Null => Some(json!({ "entity_id": id })),
                    other => Some(other.clone()),
                };
                ServiceCall {
                    domain: domain.clone(),
                    service: service.clone(),
                    service_data,
                    target,
                }
            }
        };
        Some(call)
    }
}

fn service_domain(domain: &str) -> &str {
    match domain {
        "number" | "input_number" | "switch" | "light" | "fan" | "input_boolean" | "automation"
        | "media_player" | "humidifier" | "siren" | "remote" | "climate" | "vacuum" | "script"
        | "scene" => domain,
        _ => "homeassistant",
    }
}

/// The header toggle of an `entities` card: turn every toggleable row on or off.
pub fn header_toggle(ids: &[Arc<str>], on: bool) -> ServiceCall {
    ServiceCall::for_entities(
        "homeassistant",
        if on { "turn_on" } else { "turn_off" },
        ids,
    )
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn media_services() {
        let call = |a| {
            EntityAction::new("media_player.m", a)
                .to_service_call()
                .unwrap()
        };
        assert_eq!(call(Action::MediaPlayPause).service, "media_play_pause");
        assert_eq!(call(Action::MediaPrevious).service, "media_previous_track");
        assert_eq!(call(Action::MediaNext).service, "media_next_track");
        let v = call(Action::VolumeSet(0.456));
        assert_eq!(
            (v.domain.as_str(), v.service.as_str()),
            ("media_player", "volume_set")
        );
        assert_eq!(v.service_data["volume_level"], json!(0.46));
        assert_eq!(
            call(Action::VolumeSet(3.0)).service_data["volume_level"],
            json!(1.0)
        );
        let m = call(Action::VolumeMute(true));
        assert_eq!(m.service, "volume_mute");
        assert_eq!(m.service_data["is_volume_muted"], json!(true));
        assert_eq!(m.target, Some(json!({"entity_id": "media_player.m"})));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, a: Action) -> ServiceCall {
        EntityAction::new(id, a).to_service_call().unwrap()
    }

    #[test]
    fn toggle_mapping() {
        let c = call("switch.garden_lights", Action::Toggle);
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("switch", "toggle")
        );
        assert_eq!(c.target, Some(json!({"entity_id": "switch.garden_lights"})));
        let c = call("script.play_radio", Action::Toggle);
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("script", "toggle")
        );
        let c = call("scene.evening", Action::Toggle);
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("scene", "turn_on")
        );
        let c = call("button.router_reboot", Action::Toggle);
        assert_eq!((c.domain.as_str(), c.service.as_str()), ("button", "press"));
        let c = call("update.nas_os", Action::Install);
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("update", "install")
        );
        let c = call("lock.x", Action::TurnOn);
        assert_eq!(c.domain, "homeassistant");
    }

    #[test]
    fn climate_modes_and_humidity() {
        use crate::model::ModeList;
        for (list, service, field) in [
            (ModeList::Hvac, "set_hvac_mode", "hvac_mode"),
            (ModeList::Preset, "set_preset_mode", "preset_mode"),
            (ModeList::Fan, "set_fan_mode", "fan_mode"),
            (ModeList::Swing, "set_swing_mode", "swing_mode"),
            (
                ModeList::SwingHorizontal,
                "set_swing_horizontal_mode",
                "swing_horizontal_mode",
            ),
        ] {
            let c = call("climate.ac", Action::SetMode(list, "eco".into()));
            assert_eq!(
                (c.domain.as_str(), c.service.as_str()),
                ("climate", service)
            );
            assert_eq!(c.service_data.get(field), Some(&json!("eco")));
        }
        // A select's option goes through select_option.
        let c = call("select.x", Action::SetMode(ModeList::Select, "b".into()));
        assert_eq!(
            (c.service.as_str(), c.service_data.get("option")),
            ("select_option", Some(&json!("b")))
        );
        assert!(
            EntityAction::new("light.l", Action::SetMode(ModeList::Fan, "x".into()))
                .to_service_call()
                .is_none()
        );
        let c = call("climate.ac", Action::SetHumidity(44.6));
        assert_eq!(c.service, "set_humidity");
        assert_eq!(c.service_data.get("humidity"), Some(&json!(45.0)));
    }

    #[test]
    fn media_player_features() {
        use crate::model::ModeList;
        let c = call(
            "media_player.m",
            Action::SetMode(ModeList::Source, "TV".into()),
        );
        assert_eq!(
            (c.service.as_str(), c.service_data.get("source")),
            ("select_source", Some(&json!("TV")))
        );
        let c = call(
            "media_player.m",
            Action::SetMode(ModeList::SoundMode, "movie".into()),
        );
        assert_eq!(
            (c.service.as_str(), c.service_data.get("sound_mode")),
            ("select_sound_mode", Some(&json!("movie")))
        );
        let c = call("media_player.m", Action::MediaService("volume_down"));
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("media_player", "volume_down")
        );
        let c = call("media_player.m", Action::Shuffle(true));
        assert_eq!(
            (c.service.as_str(), c.service_data.get("shuffle")),
            ("shuffle_set", Some(&json!(true)))
        );
        let c = call("media_player.m", Action::Repeat("one"));
        assert_eq!(
            (c.service.as_str(), c.service_data.get("repeat")),
            ("repeat_set", Some(&json!("one")))
        );
        for a in [
            Action::SetMode(ModeList::Source, "TV".into()),
            Action::MediaService("media_play"),
            Action::Shuffle(true),
            Action::Repeat("all"),
        ] {
            assert!(EntityAction::new("light.l", a).to_service_call().is_none());
        }
    }

    #[test]
    fn light_colour_and_effect() {
        use crate::model::ModeList;
        let c = call("light.l", Action::SetColorTempKelvin(3200));
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("light", "turn_on")
        );
        assert_eq!(c.service_data.get("color_temp_kelvin"), Some(&json!(3200)));
        use crate::favorites::LightColor;
        let c = call(
            "light.l",
            Action::SetLightColor(LightColor::Rgbw([1, 2, 3, 4])),
        );
        assert_eq!(c.service, "turn_on");
        assert_eq!(c.service_data.get("rgbw_color"), Some(&json!([1, 2, 3, 4])));
        assert!(
            EntityAction::new("switch.s", Action::SetLightColor(LightColor::Kelvin(3000)))
                .to_service_call()
                .is_none()
        );
        let c = call("light.l", Action::SetHsColor(400.4, 59.6));
        assert_eq!(c.service_data.get("hs_color"), Some(&json!([360.0, 60.0])));
        let c = call(
            "light.l",
            Action::SetMode(ModeList::Effect, "colorloop".into()),
        );
        assert_eq!(c.service, "turn_on");
        assert_eq!(c.service_data.get("effect"), Some(&json!("colorloop")));
        for a in [
            Action::SetColorTempKelvin(3000),
            Action::SetHsColor(1.0, 1.0),
            Action::SetMode(ModeList::Effect, "x".into()),
        ] {
            assert!(EntityAction::new("switch.s", a).to_service_call().is_none());
        }
    }

    #[test]
    fn sliders() {
        let c = call("light.l", Action::SetBrightnessPct(40));
        assert_eq!(c.service, "turn_on");
        assert_eq!(c.service_data.get("brightness_pct"), Some(&json!(40)));
        let c = call("light.l", Action::SetBrightnessPct(0));
        assert_eq!(c.service, "turn_off");
        let c = call("cover.kids_room_blind", Action::SetCoverPosition(130));
        assert_eq!(c.service, "set_cover_position");
        assert_eq!(c.service_data.get("position"), Some(&json!(100)));
        let c = call("fan.air_purifier", Action::SetPercentage(66));
        assert_eq!(c.service, "set_percentage");
        let c = call("number.n", Action::SetValue(3.5));
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("number", "set_value")
        );
    }

    #[test]
    fn select_option() {
        let opt = "Hits – Various Artists";
        for domain in ["select", "input_select"] {
            let id = format!("{domain}.apple_music_album");
            let c = call(&id, Action::SelectOption(opt.into()));
            assert_eq!(
                (c.domain.as_str(), c.service.as_str()),
                (domain, "select_option")
            );
            assert_eq!(c.service_data.get("option"), Some(&json!(opt)));
            assert_eq!(c.target, Some(json!({ "entity_id": id })));
        }
        let none = EntityAction::new("switch.a", Action::SelectOption("x".into()));
        assert_eq!(none.to_service_call(), None);
    }

    #[test]
    fn untargeted_call_has_no_target() {
        let c = ServiceCall::untargeted("mqtt", "publish").with("topic", json!("a/b"));
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v,
            json!({"domain": "mqtt", "service": "publish", "service_data": {"topic": "a/b"}})
        );
    }

    #[test]
    fn header_and_perform() {
        let ids: Vec<Arc<str>> = vec!["switch.a".into(), "switch.b".into()];
        let c = header_toggle(&ids, true);
        assert_eq!(
            (c.domain.as_str(), c.service.as_str()),
            ("homeassistant", "turn_on")
        );
        assert_eq!(
            c.target,
            Some(json!({"entity_id": ["switch.a", "switch.b"]}))
        );
        let spec = ActionSpec::PerformAction {
            domain: "light".into(),
            service: "turn_on".into(),
            data: json!({"brightness_pct": 10}),
            target: Value::Null,
        };
        let c = EntityAction::from_spec("light.l", &spec)
            .unwrap()
            .to_service_call()
            .unwrap();
        assert_eq!(c.service_data.get("brightness_pct"), Some(&json!(10)));
        assert_eq!(c.target, Some(json!({"entity_id": "light.l"})));
        let s = serde_json::to_value(&c).unwrap();
        assert_eq!(s["domain"], "light");
        assert!(s.get("service_data").is_some());
    }

    #[test]
    fn fan_modes() {
        use crate::model::ModeList;
        for (list, mode, service, data) in [
            (
                ModeList::FanPreset,
                "eco",
                "set_preset_mode",
                json!({"preset_mode": "eco"}),
            ),
            (
                ModeList::FanDirection,
                "reverse",
                "set_direction",
                json!({"direction": "reverse"}),
            ),
            (
                ModeList::FanOscillate,
                "yes",
                "oscillate",
                json!({"oscillating": true}),
            ),
            (
                ModeList::FanOscillate,
                "no",
                "oscillate",
                json!({"oscillating": false}),
            ),
        ] {
            let set = |id: &str| {
                EntityAction::new(id, Action::SetMode(list, mode.into())).to_service_call()
            };
            let c = set("fan.a").unwrap();
            assert_eq!((c.domain.as_str(), c.service.as_str()), ("fan", service));
            assert_eq!(Value::Object(c.service_data), data);
            assert!(set("climate.a").is_none());
        }
    }
}
