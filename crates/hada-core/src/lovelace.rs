//! Serde model of a Lovelace dashboard configuration.
//!
//! The same structs are used for the JSON returned by the `lovelace/config`
//! websocket command and for a YAML file exported from Home Assistant. Every
//! field is optional so unknown or partial configs still load; card specific
//! keys live in one flat [`CardConfig`] struct and are interpreted by
//! [`crate::normalise`] based on `type`. An item of a list that cannot be read
//! (a card, a badge, ...) is logged and left out, or kept without its options: it
//! never costs the rest of the dashboard.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::fmt;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LovelaceConfig {
    pub title: Option<String>,
    #[serde(deserialize_with = "items")]
    pub views: Vec<ViewConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ViewConfig {
    pub title: Option<String>,
    pub path: Option<String>,
    pub icon: Option<String>,
    pub theme: Option<String>,
    #[serde(rename = "type")]
    pub view_type: Option<String>,
    pub subview: bool,
    pub back_path: Option<String>,
    #[serde(deserialize_with = "items")]
    pub badges: Vec<BadgeConfig>,
    #[serde(deserialize_with = "items")]
    pub cards: Vec<CardConfig>,
    #[serde(deserialize_with = "items")]
    pub sections: Vec<SectionConfig>,
    pub max_columns: Option<u32>,
    pub dense_section_placement: bool,
}

/// A badge is either a bare entity id or an object.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum BadgeConfig {
    Id(String),
    Object(Box<BadgeObject>),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BadgeObject {
    #[serde(rename = "type")]
    pub badge_type: Option<String>,
    pub entity: Option<String>,
    #[serde(deserialize_with = "name")]
    pub name: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub show_name: Option<bool>,
    pub show_state: Option<bool>,
    pub show_icon: Option<bool>,
    pub tap_action: Option<ActionConfig>,
    pub visibility: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SectionConfig {
    #[serde(rename = "type")]
    pub section_type: Option<String>,
    pub title: Option<String>,
    #[serde(deserialize_with = "items")]
    pub cards: Vec<CardConfig>,
    pub column_span: Option<u32>,
    pub visibility: Option<Value>,
}

/// Flat union of the configuration keys of every card type we understand.
/// Unknown keys are kept in `extra` for diagnostics.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CardConfig {
    #[serde(rename = "type")]
    pub card_type: String,
    pub entity: Option<String>,
    #[serde(deserialize_with = "items")]
    pub entities: Vec<EntityRowConfig>,
    pub title: Option<String>,
    #[serde(deserialize_with = "name")]
    pub name: Option<String>,
    pub icon: Option<String>,
    #[serde(deserialize_with = "items")]
    pub features: Vec<FeatureConfig>,
    pub features_position: Option<String>,
    #[serde(deserialize_with = "items")]
    pub cards: Vec<CardConfig>,
    pub columns: Option<u32>,
    pub square: Option<bool>,
    pub content: Option<String>,
    pub text_only: Option<bool>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub needle: Option<bool>,
    pub severity: Option<Severity>,
    pub segments: Vec<Segment>,
    pub unit: Option<String>,
    pub detail: Option<u32>,
    pub graph: Option<String>,
    pub hours_to_show: Option<u32>,
    pub show_name: Option<bool>,
    pub show_icon: Option<bool>,
    pub show_state: Option<bool>,
    pub hide_state: Option<bool>,
    pub vertical: Option<bool>,
    pub state_color: Option<bool>,
    pub color: Option<String>,
    pub show_header_toggle: Option<bool>,
    pub grid_options: Option<GridOptions>,
    pub initial_view: Option<String>,
    pub show_current: Option<bool>,
    pub show_forecast: Option<bool>,
    pub forecast_type: Option<String>,
    pub secondary_info_attribute: Option<String>,
    pub round_temperature: Option<bool>,
    pub tap_action: Option<ActionConfig>,
    pub icon_tap_action: Option<ActionConfig>,
    pub hold_action: Option<ActionConfig>,
    // map
    pub default_zoom: Option<f64>,
    pub theme_mode: Option<String>,
    pub aspect_ratio: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An entry of an `entities` list: a bare entity id or a row object.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum EntityRowConfig {
    Id(String),
    Row(Box<EntityRowObject>),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EntityRowObject {
    #[serde(rename = "type")]
    pub row_type: Option<String>,
    pub entity: Option<String>,
    #[serde(deserialize_with = "name")]
    pub name: Option<String>,
    pub icon: Option<String>,
    pub action_name: Option<String>,
    pub secondary_info: Option<Value>,
    pub label: Option<String>,
    pub attribute: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub url: Option<String>,
    #[serde(deserialize_with = "items")]
    pub entities: Vec<EntityRowConfig>,
    pub row: Option<Box<EntityRowObject>>,
    pub show_name: Option<bool>,
    pub show_icon: Option<bool>,
    pub tap_action: Option<ActionConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FeatureConfig {
    #[serde(rename = "type")]
    pub feature_type: String,
    pub action_name: Option<String>,
    pub style: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GridOptions {
    pub columns: Option<GridSize>,
    pub rows: Option<GridSize>,
}

/// `grid_options.columns` / `rows`: an integer or the words `full` / `auto`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum GridSize {
    Cells(u32),
    Word(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Severity {
    pub green: f64,
    pub yellow: f64,
    pub red: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    pub from: f64,
    pub color: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActionConfig {
    pub action: Option<String>,
    pub perform_action: Option<String>,
    /// Legacy spelling of `perform_action`.
    pub service: Option<String>,
    pub target: Option<Value>,
    pub data: Option<Value>,
    /// Legacy spelling of `data`.
    pub service_data: Option<Value>,
    pub navigation_path: Option<String>,
    pub url_path: Option<String>,
    pub entity: Option<String>,
    /// `true`, or an object with `text` and `exemptions`.
    pub confirmation: Option<Value>,
}

#[derive(Debug)]
pub enum LoadError {
    Yaml(serde_yaml_ng::Error),
    Json(serde_json::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Yaml(e) => write!(f, "invalid dashboard YAML: {e}"),
            LoadError::Json(e) => write!(f, "invalid dashboard JSON: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// An item of a dashboard's lists.
trait Item: Sized {
    /// What the item is called in the log.
    const KIND: &'static str;

    fn read(v: Value) -> Result<Self, serde_json::Error>;

    /// What to show for an item that cannot be read; `None` leaves it out.
    fn instead(_: &Value) -> Option<Self> {
        None
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_owned)
}

/// Reads a string as a bare entity id and anything else as an object, so an
/// error names what is wrong in the object.
fn id_or_object<T, O: DeserializeOwned>(
    v: Value,
    id: fn(String) -> T,
    object: fn(Box<O>) -> T,
) -> Result<T, serde_json::Error> {
    match v {
        Value::String(s) => Ok(id(s)),
        v => serde_json::from_value(v).map(object),
    }
}

impl Item for ViewConfig {
    const KIND: &'static str = "view";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(v)
    }

    /// Keeps its place: a view without a path is found by its number.
    fn instead(v: &Value) -> Option<Self> {
        Some(Self {
            title: text(v, "title"),
            path: text(v, "path"),
            icon: text(v, "icon"),
            ..Self::default()
        })
    }
}

impl Item for SectionConfig {
    const KIND: &'static str = "section";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(v)
    }
}

impl Item for CardConfig {
    const KIND: &'static str = "card";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(v)
    }

    fn instead(v: &Value) -> Option<Self> {
        Some(Self {
            card_type: text(v, "type")?,
            entity: text(v, "entity"),
            ..Self::default()
        })
    }
}

impl Item for BadgeConfig {
    const KIND: &'static str = "badge";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        id_or_object(v, Self::Id, Self::Object)
    }
}

impl Item for EntityRowConfig {
    const KIND: &'static str = "entity row";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        id_or_object(v, Self::Id, Self::Row)
    }
}

impl Item for FeatureConfig {
    const KIND: &'static str = "feature";

    fn read(v: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(v)
    }
}

/// A list whose unreadable items are logged and replaced or left out.
fn items<'de, D: Deserializer<'de>, T: Item>(d: D) -> Result<Vec<T>, D::Error> {
    let list = Option::<Vec<Value>>::deserialize(d)?.unwrap_or_default();
    Ok(list
        .into_iter()
        .filter_map(|v| {
            let of_type = text(&v, "type").unwrap_or_default();
            let instead = T::instead(&v);
            T::read(v)
                .inspect_err(|e| {
                    tracing::warn!("{} {of_type:?} cannot be read: {e}", T::KIND);
                })
                .ok()
                .or(instead)
        })
        .collect())
}

/// A `name`: a text, or one part or a list of them.
/// Parts other than texts need the registries: the entity's own name is shown.
fn name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let parts = match Value::deserialize(d)? {
        Value::String(s) => return Ok(Some(s)),
        Value::Array(parts) => parts,
        part => vec![part],
    };
    let texts: Option<Vec<String>> = parts
        .iter()
        .map(|p| text(p, "text").filter(|_| p["type"] == "text"))
        .collect();
    Ok(texts.filter(|t| !t.is_empty()).map(|t| t.join(" ")))
}

impl LovelaceConfig {
    pub fn from_yaml_str(s: &str) -> Result<Self, LoadError> {
        serde_yaml_ng::from_str(s).map_err(LoadError::Yaml)
    }

    pub fn from_json_value(v: Value) -> Result<Self, LoadError> {
        serde_json::from_value(v).map_err(LoadError::Json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../tests/fixtures/dashboard.yaml");

    #[test]
    fn parses_fixture() {
        let cfg = LovelaceConfig::from_yaml_str(FIXTURE).unwrap();
        assert_eq!(cfg.title.as_deref(), Some("Demo"));
        assert_eq!(cfg.views.len(), 8);
        let kiosk = &cfg.views[3];
        assert_eq!(kiosk.view_type.as_deref(), Some("sections"));
        assert_eq!(kiosk.sections.len(), 3);
        assert_eq!(kiosk.sections[2].column_span, Some(2));
        let cal = &kiosk.sections[2].cards[0];
        assert_eq!(cal.card_type, "calendar");
        assert_eq!(
            cal.grid_options.as_ref().unwrap().columns,
            Some(GridSize::Word("full".into()))
        );
        // Bare-string entity row in the Devices view.
        let devices = &cfg.views[2];
        match &devices.cards[0].entities[0] {
            EntityRowConfig::Id(id) => assert_eq!(id, "sensor.printer"),
            other => panic!("expected bare id, got {other:?}"),
        }
        match &devices.cards[0].entities[1] {
            EntityRowConfig::Row(r) => {
                assert_eq!(r.name.as_deref(), Some("Black toner"))
            }
            other => panic!("expected row object, got {other:?}"),
        }
    }

    #[test]
    fn parses_json_value_too() {
        let v: Value = serde_json::json!({
            "views": [{"title": "T", "cards": [{"type": "tile", "entity": "switch.a",
                        "features": [{"type": "toggle"}], "unknown_key": 1}]}]
        });
        let cfg = LovelaceConfig::from_json_value(v).unwrap();
        let card = &cfg.views[0].cards[0];
        assert_eq!(card.features[0].feature_type, "toggle");
        assert!(card.extra.contains_key("unknown_key"));
    }

    fn load(v: Value) -> LovelaceConfig {
        // As the websocket session does: from the text Home Assistant sent.
        serde_json::from_str(&v.to_string()).unwrap()
    }

    #[test]
    fn names_may_be_made_of_parts() {
        let cfg = load(serde_json::json!({"views": [{
        "badges": [
            {"type": "entity", "entity": "sensor.a", "name": {"type": "text", "text": "Outside"}},
            {"type": "entity", "entity": "sensor.a", "name": [
                {"type": "text", "text": "Outside"}, {"type": "text", "text": "air"}]},
            {"type": "entity", "entity": "sensor.a", "name": [{"type": "area"}, {"type": "entity"}]},
        ],
        "cards": [
            {"type": "tile", "entity": "light.a", "name": [{"type": "text", "text": "Lamp"}]},
            {"type": "entities", "entities": [
                {"entity": "light.a", "name": {"type": "text", "text": "Lamp"}}]},
        ]}]}));
        let names: Vec<_> = cfg.views[0]
            .badges
            .iter()
            .map(|b| match b {
                BadgeConfig::Object(o) => o.name.as_deref(),
                BadgeConfig::Id(id) => panic!("expected an object, got {id}"),
            })
            .collect();
        // Parts that need the registries: no name, so the entity's own is shown.
        assert_eq!(names, [Some("Outside"), Some("Outside air"), None]);
        let cards = &cfg.views[0].cards;
        assert_eq!(cards[0].name.as_deref(), Some("Lamp"));
        match &cards[1].entities[0] {
            EntityRowConfig::Row(r) => assert_eq!(r.name.as_deref(), Some("Lamp")),
            other => panic!("expected row object, got {other:?}"),
        }
    }

    #[test]
    fn an_unreadable_item_leaves_the_rest_of_the_dashboard() {
        let cfg = load(serde_json::json!({"views": [
            {"path": "a", "badges": [
                "sensor.a",
                {"type": "entity", "entity": "sensor.b", "show_name": {"odd": 1}},
                null,
                {"type": "entity", "entity": "sensor.c"}],
             "cards": [
                {"type": "tile", "entity": "light.a", "vertical": "odd"},
                {"type": "tile", "entity": "light.b"},
                {"type": "entities", "entities": [{"entity": "light.c", "icon": 5}, "light.d"]},
                {"type": "tile", "entity": "light.e", "features": [{"type": 3}, {"type": "toggle"}]}]},
            {"path": "b", "badges": null, "type": "sections", "sections": [
                {"cards": [{"type": "grid", "cards": [{"type": "tile", "columns": -1}]}]},
                {"title": ["odd"], "cards": []},
                {"title": "Last", "cards": []}]}]}));
        let a = &cfg.views[0];
        assert_eq!(a.badges.len(), 2);
        // A card keeps its place, its type and its entity.
        assert_eq!(a.cards.len(), 4);
        assert_eq!(a.cards[0].card_type, "tile");
        assert_eq!(a.cards[0].entity.as_deref(), Some("light.a"));
        assert_eq!(a.cards[0].vertical, None);
        assert_eq!(a.cards[2].entities.len(), 1);
        assert_eq!(a.cards[3].features.len(), 1);
        let b = &cfg.views[1];
        assert_eq!(b.sections.len(), 2);
        assert_eq!(b.sections[0].cards[0].cards[0].card_type, "tile");
        assert_eq!(b.sections[1].title.as_deref(), Some("Last"));
    }
}
