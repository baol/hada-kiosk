//! Visibility conditions of cards and sections (`visibility:`) and of the
//! `conditional` card (`conditions:`), parsed from the config and checked against
//! the entity states and the screen width.

use crate::state::StateStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Condition {
    /// The entity's state is (or, with `not`, is not) one of `states`.
    State {
        entity: Arc<str>,
        states: Vec<String>,
        not: bool,
    },
    /// The entity's state is a number above and/or below the bounds.
    NumericState {
        entity: Arc<str>,
        above: Option<Bound>,
        below: Option<Bound>,
    },
    /// `screen`: the window's width is within these bounds (CSS px, inclusive).
    Screen {
        min_width: Option<f32>,
        max_width: Option<f32>,
    },
    /// The template gives a text (`show_empty: false`), or none is known yet.
    HasText(crate::model::Template),
    And(Vec<Condition>),
    Or(Vec<Condition>),
    /// A condition hada cannot check (`user` without knowing who is logged in,
    /// `location`, unknown types): it counts as met, so the card is shown.
    Always,
}

/// A `numeric_state` bound: a number or another entity's state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Bound {
    Value(f64),
    Entity(Arc<str>),
}

/// What conditions are checked against.
pub struct Context<'a> {
    pub store: &'a StateStore,
    /// Window width in logical px (what a browser's media queries see).
    pub screen_width: f32,
    /// What Home Assistant made of the templates so far.
    pub templates: &'a Rendered,
}

pub type Rendered = std::collections::HashMap<crate::model::Template, Result<String, String>>;

/// Every condition is met (an empty list is).
pub fn all_met(conditions: &[Condition], ctx: &Context<'_>) -> bool {
    conditions.iter().all(|c| c.met(ctx))
}

impl Condition {
    pub fn met(&self, ctx: &Context<'_>) -> bool {
        match self {
            Condition::State {
                entity,
                states,
                not,
            } => {
                let state = ctx.store.get(entity).map(|s| s.state.as_str());
                let is = state.is_some_and(|s| states.iter().any(|w| w == s));
                is != *not
            }
            Condition::NumericState {
                entity,
                above,
                below,
            } => {
                let Some(v) = number(ctx, entity) else {
                    return false;
                };
                let bound = |b: &Bound| match b {
                    Bound::Value(x) => Some(*x),
                    Bound::Entity(id) => number(ctx, id),
                };
                above
                    .as_ref()
                    .is_none_or(|b| bound(b).is_some_and(|a| v > a))
                    && below
                        .as_ref()
                        .is_none_or(|b| bound(b).is_some_and(|b| v < b))
            }
            Condition::Screen {
                min_width,
                max_width,
            } => {
                let w = ctx.screen_width;
                min_width.is_none_or(|m| w >= m) && max_width.is_none_or(|m| w <= m)
            }
            Condition::HasText(t) => ctx.templates.get(t) != Some(&Ok(String::new())),
            Condition::And(cs) => cs.iter().all(|c| c.met(ctx)),
            Condition::Or(cs) => cs.iter().any(|c| c.met(ctx)),
            Condition::Always => true,
        }
    }

    /// Entities whose state the condition reads.
    pub fn collect_entities(&self, out: &mut BTreeSet<Arc<str>>) {
        match self {
            Condition::State { entity, .. } => {
                out.insert(entity.clone());
            }
            Condition::NumericState {
                entity,
                above,
                below,
            } => {
                out.insert(entity.clone());
                for b in [above, below].into_iter().flatten() {
                    if let Bound::Entity(id) = b {
                        out.insert(id.clone());
                    }
                }
            }
            Condition::And(cs) | Condition::Or(cs) => {
                cs.iter().for_each(|c| c.collect_entities(out))
            }
            Condition::Screen { .. } | Condition::HasText(_) | Condition::Always => {}
        }
    }

    /// Whether the result depends on the window width.
    pub fn uses_screen(&self) -> bool {
        match self {
            Condition::Screen { .. } => true,
            Condition::And(cs) | Condition::Or(cs) => cs.iter().any(Condition::uses_screen),
            _ => false,
        }
    }
}

fn number(ctx: &Context<'_>, id: &str) -> Option<f64> {
    ctx.store.get(id)?.state.trim().parse().ok()
}

/// Parse a `visibility:` or `conditions:` list. `default_entity` is what a
/// condition without `entity` refers to (a conditional row's entity).
pub fn parse_list(v: Option<&Value>, default_entity: Option<&str>) -> Vec<Condition> {
    match v {
        Some(Value::Array(items)) => items.iter().map(|i| parse(i, default_entity)).collect(),
        _ => Vec::new(),
    }
}

fn parse(v: &Value, default_entity: Option<&str>) -> Condition {
    let Some(o) = v.as_object() else {
        return Condition::Always;
    };
    let entity = || {
        o.get("entity")
            .and_then(Value::as_str)
            .or(default_entity)
            .map(Arc::<str>::from)
    };
    let strings = |key: &str| -> Option<Vec<String>> {
        match o.get(key)? {
            Value::Array(a) => Some(a.iter().filter_map(scalar).collect()),
            v => scalar(v).map(|s| vec![s]),
        }
    };
    let kind = o.get("condition").and_then(Value::as_str);
    match kind {
        // The legacy form of the conditional card has no `condition` key.
        Some("state") | None if o.contains_key("state") || o.contains_key("state_not") => {
            let Some(entity) = entity() else {
                return Condition::Always;
            };
            match (strings("state"), strings("state_not")) {
                (Some(states), _) => Condition::State {
                    entity,
                    states,
                    not: false,
                },
                (None, Some(states)) => Condition::State {
                    entity,
                    states,
                    not: true,
                },
                (None, None) => Condition::Always,
            }
        }
        Some("numeric_state") | None if o.contains_key("above") || o.contains_key("below") => {
            let Some(entity) = entity() else {
                return Condition::Always;
            };
            let bound = |key: &str| match o.get(key)? {
                Value::Number(n) => n.as_f64().map(Bound::Value),
                Value::String(s) => match s.trim().parse::<f64>() {
                    Ok(x) => Some(Bound::Value(x)),
                    Err(_) => Some(Bound::Entity(s.as_str().into())),
                },
                _ => None,
            };
            Condition::NumericState {
                entity,
                above: bound("above"),
                below: bound("below"),
            }
        }
        Some("screen") => {
            let (min_width, max_width) = o
                .get("media_query")
                .and_then(Value::as_str)
                .map(media_query)
                .unwrap_or((None, None));
            Condition::Screen {
                min_width,
                max_width,
            }
        }
        Some("and") => Condition::And(parse_list(o.get("conditions"), default_entity)),
        Some("or") => Condition::Or(parse_list(o.get("conditions"), default_entity)),
        _ => Condition::Always,
    }
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `min-width` / `max-width` of a media query such as HA's
/// `(min-width: 768px) and (max-width: 1023px)`; other features are ignored.
fn media_query(q: &str) -> (Option<f32>, Option<f32>) {
    let mut min = None;
    let mut max = None;
    for part in q.split(['(', ')']) {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let px = value
            .trim()
            .trim_end_matches("px")
            .trim()
            .parse::<f32>()
            .ok();
        match key.trim() {
            "min-width" => min = px.or(min),
            "max-width" => max = px.or(max),
            _ => {}
        }
    }
    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::EntityState;
    use serde_json::json;

    fn store() -> StateStore {
        let mut s = StateStore::default();
        s.insert("light.hall".into(), EntityState::new("on"));
        s.insert("sensor.temp".into(), EntityState::new("21.5"));
        s.insert("input_number.limit".into(), EntityState::new("20"));
        s
    }

    fn met(v: Value, width: f32) -> bool {
        let store = store();
        let ctx = Context {
            store: &store,
            screen_width: width,
            templates: &Default::default(),
        };
        all_met(&parse_list(Some(&v), None), &ctx)
    }

    #[test]
    fn state_conditions() {
        assert!(met(
            json!([{"condition": "state", "entity": "light.hall", "state": "on"}]),
            600.0
        ));
        assert!(!met(
            json!([{"condition": "state", "entity": "light.hall", "state_not": "on"}]),
            600.0
        ));
        assert!(met(
            json!([{"condition": "state", "entity": "light.hall", "state": ["off", "on"]}]),
            600.0
        ));
        // Legacy conditional-card form.
        assert!(met(
            json!([{"entity": "light.hall", "state_not": "off"}]),
            600.0
        ));
        // A missing entity is never in a state, so always "not" in one.
        assert!(!met(
            json!([{"entity": "light.nope", "state": "on"}]),
            600.0
        ));
        assert!(met(
            json!([{"entity": "light.nope", "state_not": "on"}]),
            600.0
        ));
    }

    #[test]
    fn numeric_conditions() {
        assert!(met(
            json!([{"condition": "numeric_state", "entity": "sensor.temp", "above": 20}]),
            0.0
        ));
        assert!(!met(
            json!([{"condition": "numeric_state", "entity": "sensor.temp", "below": "21"}]),
            0.0
        ));
        assert!(met(
            json!([{"condition": "numeric_state", "entity": "sensor.temp", "above": "input_number.limit", "below": 30}]),
            0.0
        ));
        assert!(!met(
            json!([{"condition": "numeric_state", "entity": "light.hall", "above": 0}]),
            0.0
        ));
    }

    #[test]
    fn screen_and_logic() {
        let tablet = json!([{"condition": "screen", "media_query": "(min-width: 768px) and (max-width: 1023px)"}]);
        assert!(met(tablet.clone(), 800.0));
        assert!(!met(tablet.clone(), 600.0));
        assert!(!met(tablet, 1024.0));
        let or = json!([{"condition": "or", "conditions": [
            {"condition": "screen", "media_query": "(max-width: 767px)"},
            {"condition": "state", "entity": "light.hall", "state": "off"}
        ]}]);
        assert!(met(or.clone(), 600.0));
        assert!(!met(or, 900.0));
        let and = json!([{"condition": "and", "conditions": [
            {"condition": "state", "entity": "light.hall", "state": "on"},
            {"condition": "numeric_state", "entity": "sensor.temp", "above": 25}
        ]}]);
        assert!(!met(and, 600.0));
        // Who is logged in is not known: user conditions show the card.
        assert!(met(json!([{"condition": "user", "users": ["abc"]}]), 600.0));
        assert!(met(json!([]), 600.0));
    }

    #[test]
    fn entities_and_screen_use() {
        let conds = parse_list(
            Some(&json!([{"condition": "or", "conditions": [
                {"condition": "numeric_state", "entity": "sensor.temp", "above": "input_number.limit"},
                {"condition": "screen", "media_query": "(max-width: 500px)"}
            ]}])),
            None,
        );
        let mut ids = BTreeSet::new();
        conds.iter().for_each(|c| c.collect_entities(&mut ids));
        assert_eq!(ids.len(), 2);
        assert!(conds[0].uses_screen());
    }
}
