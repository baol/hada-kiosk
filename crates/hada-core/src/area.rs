//! Areas for the `area` card: which entities are in an area, from Home
//! Assistant's area, device and entity registries.

use crate::actions::ServiceCall;
use crate::domain::domain_of;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Area {
    pub id: String,
    pub name: String,
    /// Path of the area's picture on Home Assistant, if it has one.
    pub picture: Option<String>,
    pub icon: Option<String>,
    /// Entities in the area (directly, or through their device), sorted;
    /// hidden entities and configuration / diagnostic ones are left out.
    pub entities: Vec<String>,
}

/// Domains an area card offers a toggle for.
pub const TOGGLE_DOMAINS: [&str; 3] = ["light", "switch", "fan"];
/// Sensor device classes an area card shows a value of.
pub const SENSOR_CLASSES: [&str; 2] = ["temperature", "humidity"];
/// Binary sensor device classes an area card shows an alert icon for while on.
pub const ALERT_CLASSES: [&str; 6] = ["moisture", "motion", "door", "window", "smoke", "gas"];

/// The `area-controls` feature: a button per kind of device in the area.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AreaControls {
    /// `controls:`, in its order; `None`: the first kinds the area has.
    pub only: Option<Vec<AreaControl>>,
    /// The card's `exclude_entities`.
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AreaControl {
    /// All the area's entities of a domain, for covers of a device class.
    Kind(String, Option<String>),
    Entity(Arc<str>),
}

/// Without `controls:`, no more than these are shown.
const MOST_CONTROLS: usize = 4;
const COVER_CLASSES: [&str; 10] = [
    "shutter", "blind", "curtain", "shade", "awning", "garage", "gate", "door", "window", "damper",
];

impl AreaControl {
    /// `light`, `cover-blind`…, or an entity id.
    pub fn parse(s: &str) -> Self {
        let class = s
            .strip_prefix("cover-")
            .filter(|c| COVER_CLASSES.contains(c));
        match class {
            Some(c) => AreaControl::Kind("cover".into(), Some(c.into())),
            None if TOGGLE_DOMAINS.contains(&s) => AreaControl::Kind(s.into(), None),
            None => AreaControl::Entity(s.into()),
        }
    }

    /// Every kind, in HA's order.
    fn all() -> Vec<Self> {
        let covers = COVER_CLASSES.map(|c| format!("cover-{c}"));
        let names = ["light", "fan"].into_iter();
        let names = names.chain(covers.iter().map(String::as_str));
        names.chain(["switch"]).map(Self::parse).collect()
    }
}

impl AreaControls {
    /// The buttons: what each stands for, and the entities it switches.
    pub fn buttons(
        &self,
        area: &Area,
        class: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(AreaControl, Vec<Arc<str>>)> {
        let kept = |id: &str| !self.exclude.iter().any(|e| e == id);
        let entities = |c: &AreaControl| -> Vec<Arc<str>> {
            match c {
                AreaControl::Entity(id) => {
                    let id = Some(id.clone()).filter(|id| kept(id));
                    id.into_iter().collect()
                }
                AreaControl::Kind(domain, wanted) => area
                    .entities
                    .iter()
                    .filter(|id| kept(id) && domain_of(id) == domain.as_str())
                    .filter(|id| wanted.is_none() || class(id) == *wanted)
                    .map(|id| id.as_str().into())
                    .collect(),
            }
        };
        let most = match self.only {
            Some(_) => usize::MAX,
            None => MOST_CONTROLS,
        };
        let list = self.only.clone().unwrap_or_else(AreaControl::all);
        list.into_iter()
            .map(|c| (entities(&c), c))
            .filter(|(ids, _)| !ids.is_empty())
            .map(|(ids, c)| (c, ids))
            .take(most)
            .collect()
    }
}

/// The state of several entities of a domain together: on (or open) when one is.
pub fn group_state(domain: &str, states: &[&str]) -> &'static str {
    let has = |s: &str| states.contains(&s);
    if states.iter().all(|s| *s == "unavailable") {
        "unavailable"
    } else if states
        .iter()
        .all(|s| matches!(*s, "unavailable" | "unknown"))
    {
        "unknown"
    } else if domain == "cover" {
        let moving = ["opening", "closing", "open"].into_iter().find(|s| has(s));
        moving.unwrap_or("closed")
    } else if has("on") {
        "on"
    } else {
        "off"
    }
}

/// What a tap on them does, all at once; covers on the move stop.
pub fn group_toggle(domain: &str, state: &str, ids: &[Arc<str>]) -> ServiceCall {
    let service = match (domain, state) {
        ("cover", "opening" | "closing") => "stop_cover",
        ("cover", "open") => "close_cover",
        ("cover", _) => "open_cover",
        (_, "on") => "turn_off",
        _ => "turn_on",
    };
    ServiceCall::for_entities(domain, service, ids)
}

/// Results of `config/area_registry/list`, `config/device_registry/list` and
/// `config/entity_registry/list_for_display`.
pub fn resolve(areas: &Value, devices: &Value, entities: &Value) -> Vec<Area> {
    let device_area: HashMap<&str, &str> = devices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| Some((d.get("id")?.as_str()?, d.get("area_id")?.as_str()?)))
        .collect();
    let mut by_area: HashMap<&str, Vec<String>> = HashMap::new();
    for e in entities
        .get("entities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = e.get("ei").and_then(Value::as_str) else {
            continue;
        };
        // `ec`: entity category (config / diagnostic); `hb`: hidden.
        if e.get("ec").is_some_and(|v| !v.is_null()) || e.get("hb").is_some_and(|v| v != false) {
            continue;
        }
        let area = e.get("ai").and_then(Value::as_str).or_else(|| {
            e.get("di")
                .and_then(Value::as_str)
                .and_then(|d| device_area.get(d).copied())
        });
        if let Some(a) = area {
            by_area.entry(a).or_default().push(id.to_string());
        }
    }
    areas
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let id = a.get("area_id")?.as_str()?;
            let text = |k: &str| {
                a.get(k)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            let mut entities = by_area.remove(id).unwrap_or_default();
            entities.sort();
            Some(Area {
                id: id.to_string(),
                name: text("name").unwrap_or_else(|| id.to_string()),
                picture: text("picture"),
                icon: text("icon"),
                entities,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn controls_of_an_area() {
        let ids = "cover.a cover.b cover.c fan.f light.x light.y sensor.t switch.s";
        let area = Area {
            entities: ids.split(' ').map(str::to_string).collect(),
            ..Area::default()
        };
        let class = |id: &str| match id {
            "cover.a" | "cover.c" => Some("blind".to_string()),
            "cover.b" => Some("garage".to_string()),
            _ => None,
        };
        let shown = |c: &AreaControls| -> Vec<String> {
            let buttons = c.buttons(&area, &class);
            buttons.iter().map(|(_, ids)| ids.join("+")).collect()
        };
        let mut c = AreaControls::default();
        let first = ["light.x+light.y", "fan.f", "cover.a+cover.c", "cover.b"];
        assert_eq!(shown(&c), first, "four at most");
        c.exclude = vec!["light.x".into(), "fan.f".into()];
        assert_eq!(
            shown(&c),
            ["light.y", "cover.a+cover.c", "cover.b", "switch.s"]
        );
        let named = ["switch", "cover-gate", "light.elsewhere", "light", "fan"];
        c.only = Some(named.map(AreaControl::parse).to_vec());
        assert_eq!(shown(&c), ["switch.s", "light.elsewhere", "light.y"]);
    }

    #[test]
    fn a_group_is_on_when_one_is() {
        assert_eq!(group_state("light", &["off", "on", "unavailable"]), "on");
        assert_eq!(group_state("light", &["off", "unavailable"]), "off");
        assert_eq!(group_state("light", &["unavailable"]), "unavailable");
        assert_eq!(group_state("light", &["unavailable", "unknown"]), "unknown");
        assert_eq!(group_state("cover", &["open", "closing"]), "closing");
        assert_eq!(group_state("cover", &["closed", "unknown"]), "closed");
        let service = |d, s| group_toggle(d, s, &["x.y".into()]).service;
        assert_eq!(service("light", "on"), "turn_off");
        assert_eq!(service("switch", "off"), "turn_on");
        assert_eq!(service("cover", "open"), "close_cover");
        assert_eq!(service("cover", "opening"), "stop_cover");
        assert_eq!(service("cover", "closed"), "open_cover");
    }

    #[test]
    fn entities_by_area() {
        let areas = json!([
            {"area_id": "living_room", "name": "Living room", "picture": "/api/image/serve/abc/512x512", "icon": null},
            {"area_id": "attic", "name": "Attic", "icon": "mdi:home-roof"}
        ]);
        let devices =
            json!([{"id": "d1", "area_id": "living_room"}, {"id": "d2", "area_id": null}]);
        let entities = json!({"entities": [
            {"ei": "light.lamp", "di": "d1"},
            {"ei": "sensor.temp", "ai": "living_room"},
            {"ei": "sensor.diag", "di": "d1", "ec": 1},
            {"ei": "switch.hidden", "di": "d1", "hb": true},
            {"ei": "switch.moved", "di": "d1", "ai": "attic"},
            {"ei": "light.nowhere", "di": "d2"}
        ]});
        let a = resolve(&areas, &devices, &entities);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].entities, ["light.lamp", "sensor.temp"]);
        assert_eq!(
            a[0].picture.as_deref(),
            Some("/api/image/serve/abc/512x512")
        );
        assert_eq!(a[1].entities, ["switch.moved"]);
        assert_eq!(a[1].icon.as_deref(), Some("mdi:home-roof"));
    }
}
