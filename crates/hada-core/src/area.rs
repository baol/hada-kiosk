//! Areas for the `area` card: which entities are in an area, from Home
//! Assistant's area, device and entity registries.

use serde_json::Value;
use std::collections::HashMap;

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
