//! Convert a [`LovelaceConfig`] into the renderer-facing [`Dashboard`] tree.

use crate::area::{AreaControl, AreaControls};
use crate::domain;
use crate::forecast_tile::Shown;
use crate::lovelace::*;
use crate::model::*;
use crate::state_color;
use crate::visibility;

/// Section grids in Home Assistant are 12 columns wide.
pub const SECTION_COLUMNS: u32 = 12;

pub fn normalise(cfg: &LovelaceConfig) -> Dashboard {
    let views = cfg
        .views
        .iter()
        .enumerate()
        .map(|(i, v)| normalise_view(v, i))
        .collect();
    Dashboard {
        title: cfg.title.clone(),
        views,
    }
}

fn normalise_view(v: &ViewConfig, index: usize) -> View {
    let title = v
        .title
        .clone()
        .unwrap_or_else(|| format!("View {}", index + 1));
    let path = v.path.clone().unwrap_or_else(|| index.to_string());
    let badges = v.badges.iter().filter_map(badge).collect();
    let layout = if v.view_type.as_deref() == Some("sections") {
        Layout::Sections {
            max_columns: v.max_columns.unwrap_or(4).max(1),
            sections: v
                .sections
                .iter()
                .map(|s| Section {
                    title: s.title.clone(),
                    column_span: s.column_span.unwrap_or(1).max(1),
                    cards: s.cards.iter().map(card).collect(),
                    visibility: visibility::parse_list(s.visibility.as_ref(), None),
                })
                .collect(),
        }
    } else if v.view_type.as_deref() == Some("panel") {
        // As in HA, a panel view shows only its first card.
        Layout::Panel(v.cards.iter().take(1).map(card).collect())
    } else {
        Layout::Masonry(v.cards.iter().map(card).collect())
    };
    View {
        title,
        path,
        icon: v.icon.clone(),
        subview: v.subview,
        back_path: v.back_path.clone(),
        badges,
        layout,
    }
}

fn badge(b: &BadgeConfig) -> Option<Badge> {
    match b {
        BadgeConfig::Id(id) => Some(Badge {
            entity: EntityRef::new(id),
            show_name: false,
            show_state: true,
            show_icon: true,
            color: None,
            tap: entity_tap(id, None),
            more: MoreTaps::default(),
            visibility: Vec::new(),
        }),
        BadgeConfig::Object(o) => {
            let id = o.entity.as_deref()?;
            Some(Badge {
                entity: EntityRef {
                    entity_id: id.into(),
                    name: o.name.clone(),
                    icon: o.icon.clone(),
                },
                show_name: o.show_name.unwrap_or(false),
                show_state: o.show_state.unwrap_or(true),
                show_icon: o.show_icon.unwrap_or(true),
                color: o.color.as_deref().and_then(state_color::parse),
                tap: entity_tap(id, o.tap_action.as_ref()),
                more: more_taps(&o.hold_action, &o.double_tap_action),
                visibility: visibility::parse_list(o.visibility.as_ref(), None),
            })
        }
    }
}

/// The tap of a badge, tile or glance item: the configured toggle or action. HA's default opens the
/// more-info dialog, which hada does not have; its main control toggles a
/// switch-like entity and runs a script, scene or button, so a tap does that.
fn entity_tap(id: &str, tap: Option<&ActionConfig>) -> Option<ActionSpec> {
    let domain = domain::domain_of(id);
    match tap.and_then(action) {
        Some(a) if a.runs() => Some(a),
        None | Some(ActionSpec::MoreInfo)
            if domain::is_toggleable(domain) || matches!(domain, "script" | "scene" | "button") =>
        {
            Some(ActionSpec::Toggle)
        }
        _ => None,
    }
}

fn more_taps(hold: &Option<ActionConfig>, double: &Option<ActionConfig>) -> MoreTaps {
    let runs = |a: &Option<ActionConfig>| a.as_ref().and_then(action).filter(ActionSpec::runs);
    MoreTaps {
        hold: runs(hold),
        double: runs(double),
    }
}

/// A tile's taps, on its body and on its icon.
fn tile_taps(id: &str, c: &CardConfig) -> (Option<ActionSpec>, Option<ActionSpec>) {
    let body = c.tap_action.as_ref().and_then(action);
    let configured = body.as_ref().is_some_and(|a| *a != ActionSpec::MoreInfo);
    let tap = entity_tap(id, c.tap_action.as_ref());
    match c.icon_tap_action.as_ref().and_then(action) {
        // As in HA: an icon without an action is part of the tile.
        Some(ActionSpec::None) if configured => (tap.clone(), tap),
        Some(icon) => {
            let icon = Some(icon).filter(ActionSpec::runs);
            // Only the icon has an action: the whole tile takes it, or the lack of
            // one, instead of a default nobody chose.
            (if configured { tap } else { icon.clone() }, icon)
        }
        None if domain::is_toggleable(domain::domain_of(id)) => (tap, Some(ActionSpec::Toggle)),
        None => (tap.clone(), tap),
    }
}

/// A card's `entity` followed by its `entities`.
fn card_entities(c: &CardConfig) -> Vec<EntityRef> {
    let mut entities: Vec<EntityRef> = c
        .entities
        .iter()
        .filter_map(|e| match e {
            EntityRowConfig::Id(id) => Some(EntityRef::new(id)),
            EntityRowConfig::Row(r) => r
                .entity
                .as_deref()
                .map(|id| entity_ref(id, &r.name, &r.icon)),
        })
        .collect();
    if let Some(id) = &c.entity {
        entities.insert(0, entity_ref(id, &c.name, &c.icon));
    }
    entities
}

/// HA's `aspect_ratio` as height / width: "16:9" or "16x9" (width:height),
/// "50%" (height as a share of the width), or a number (width / height).
fn aspect_ratio(v: &serde_json::Value) -> Option<f32> {
    let ratio = match v {
        serde_json::Value::Number(n) => 1.0 / n.as_f64()?,
        serde_json::Value::String(s) => {
            let s = s.trim();
            if let Some(p) = s.strip_suffix('%') {
                p.trim().parse::<f64>().ok()? / 100.0
            } else if let Some((w, h)) = s.split_once([':', 'x']) {
                h.trim().parse::<f64>().ok()? / w.trim().parse::<f64>().ok()?
            } else {
                1.0 / s.parse::<f64>().ok()?
            }
        }
        _ => return None,
    };
    (ratio.is_finite() && ratio > 0.0).then_some(ratio as f32)
}

fn entity_ref(id: &str, name: &Option<String>, icon: &Option<String>) -> EntityRef {
    EntityRef {
        entity_id: id.into(),
        name: name.clone(),
        icon: icon.clone(),
    }
}

/// A tile's `state_content`: one name or a list of them.
fn heading_badge(b: &serde_json::Value) -> Option<HeadingBadge> {
    let text = |k: &str| b.get(k).and_then(|v| v.as_str());
    let shown = |k: &str| b.get(k).and_then(|v| v.as_bool()).unwrap_or(true);
    let id = b.as_str().or_else(|| text("entity"))?;
    Some(HeadingBadge {
        entity: EntityRef {
            entity_id: id.into(),
            name: text("name").map(str::to_string),
            icon: text("icon").map(str::to_string),
        },
        show_state: shown("show_state"),
        show_icon: shown("show_icon"),
        color: match text("color") {
            Some("state") => HeadingColor::State,
            Some(c) => state_color::parse(c).map_or(HeadingColor::Text, HeadingColor::Fixed),
            None => HeadingColor::Text,
        },
        state_content: state_content(b.get("state_content")),
        visibility: visibility::parse_list(b.get("visibility"), None),
    })
}

fn state_content(v: Option<&serde_json::Value>) -> Vec<String> {
    let names: Vec<String> = match v {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    names.into_iter().filter(|n| !n.trim().is_empty()).collect()
}

/// `32px`, `32` or `"32"` → 32 (clamped to 8–400); other units are ignored.
fn px(v: &serde_json::Value) -> Option<u32> {
    let n = match v {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) => s.trim().trim_end_matches("px").trim().parse().ok()?,
        _ => return None,
    };
    (n.is_finite() && n > 0.0).then(|| n.round().clamp(8.0, 400.0) as u32)
}

fn grid_opts(c: &CardConfig, default_columns: u32, default_rows: Option<u32>) -> GridOpts {
    let mut g = GridOpts {
        columns: default_columns,
        rows: default_rows,
        auto_columns: true,
    };
    if let Some(o) = &c.grid_options {
        match &o.columns {
            Some(GridSize::Cells(n)) => {
                g.columns = (*n).clamp(1, SECTION_COLUMNS);
                g.auto_columns = false;
            }
            Some(GridSize::Word(w)) if w == "full" => {
                g.columns = SECTION_COLUMNS;
                g.auto_columns = false;
            }
            _ => {}
        }
        match &o.rows {
            Some(GridSize::Cells(n)) => g.rows = Some((*n).max(1)),
            Some(GridSize::Word(w)) if w == "auto" => g.rows = None,
            _ => {}
        }
    }
    g
}

pub fn card(c: &CardConfig) -> CardNode {
    let mut own = visibility::parse_list(c.extra.get("visibility"), None);
    if c.card_type == "conditional" {
        // The card inside, shown while the conditions (and the card's own
        // visibility) are met.
        let inner = c
            .extra
            .get("card")
            .and_then(|v| serde_json::from_value::<CardConfig>(v.clone()).ok());
        if let Some(inner) = inner {
            let mut node = card(&inner);
            node.visibility.extend(own);
            node.visibility
                .extend(visibility::parse_list(c.extra.get("conditions"), None));
            return node;
        }
    }
    let raw_type = c.card_type.clone();
    let (kind, grid) = match c.card_type.as_str() {
        "tile" => {
            let id = c.entity.clone().unwrap_or_default();
            let features: Vec<Feature> = c.features.iter().map(feature).collect();
            let (tap, icon_tap) = tile_taps(&id, c);
            let vertical = c.vertical.unwrap_or(false);
            // HA's tile getGridOptions: one row per feature plus one when vertical,
            // at least 3 columns when vertical and 6 otherwise.
            let rows = 1
                + u32::from(vertical)
                + features
                    .iter()
                    .filter(|f| !matches!(f, Feature::Unknown(_)))
                    .count() as u32;
            let mut grid = grid_opts(c, 6, Some(rows));
            grid.columns = grid.columns.max(if vertical { 3 } else { 6 });
            grid.rows = grid.rows.map(|r| r.max(rows));
            (
                CardKind::Tile {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    features,
                    hide_state: c.hide_state.unwrap_or(false),
                    vertical,
                    tap,
                    icon_tap,
                    color: c.color.as_deref().and_then(state_color::parse),
                    state_content: state_content(c.extra.get("state_content")),
                },
                grid,
            )
        }
        "entities" => {
            let rows: Vec<Row> = c.entities.iter().filter_map(row).collect();
            let has_toggleable = rows.iter().any(|r| match r {
                Row::Entity { entity, .. } => domain::is_toggleable(entity.domain()),
                _ => false,
            });
            let state_color =
                c.state_color.unwrap_or(false) || matches!(c.color.as_deref(), Some("state"));
            (
                CardKind::Entities {
                    rows,
                    header_toggle: c.show_header_toggle.unwrap_or(true) && has_toggleable,
                    state_color,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "glance" => {
            let (items, (taps, more)) = c
                .entities
                .iter()
                .filter_map(|e| match e {
                    EntityRowConfig::Id(id) => {
                        let tap = entity_tap(id, None);
                        Some((EntityRef::new(id), (tap, MoreTaps::default())))
                    }
                    EntityRowConfig::Row(r) => {
                        let id = r.entity.as_deref()?;
                        let tap = entity_tap(id, r.tap_action.as_ref());
                        let more = more_taps(&r.hold_action, &r.double_tap_action);
                        Some((entity_ref(id, &r.name, &r.icon), (tap, more)))
                    }
                })
                .unzip();
            (
                CardKind::Glance {
                    items,
                    taps,
                    more,
                    show_name: c.show_name.unwrap_or(true),
                    show_icon: c.show_icon.unwrap_or(true),
                    show_state: c.show_state.unwrap_or(true),
                    columns: c.columns,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "sensor" => {
            let id = c.entity.clone().unwrap_or_default();
            let graph_hours = (c.graph.as_deref() == Some("line"))
                .then(|| c.hours_to_show.unwrap_or(24).clamp(1, 24 * 31));
            (
                CardKind::Sensor {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    unit: c.unit.clone(),
                    attribute: None,
                    graph_hours,
                },
                // Room for the graph under the value.
                grid_opts(c, 6, Some(if graph_hours.is_some() { 3 } else { 2 })),
            )
        }
        "area" => (
            CardKind::Area {
                area: c
                    .extra
                    .get("area")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
                controls: area_controls(c),
            },
            grid_opts(c, SECTION_COLUMNS, None),
        ),
        "history-graph" => (
            CardKind::History {
                entities: card_entities(c),
                hours: c.hours_to_show.unwrap_or(24).clamp(1, 24 * 31),
            },
            grid_opts(c, SECTION_COLUMNS, None),
        ),
        "statistics-graph" => {
            let days = c
                .extra
                .get("days_to_show")
                .and_then(|v| v.as_f64())
                .map_or(30, |d| d.clamp(1.0, 3650.0) as u32);
            let period = c
                .extra
                .get("period")
                .and_then(|v| v.as_str())
                .filter(|p| matches!(*p, "5minute" | "hour" | "day" | "week" | "month"))
                .map(str::to_string)
                // HA's default: hourly up to a few days, daily beyond.
                .unwrap_or_else(|| if days <= 3 { "hour" } else { "day" }.into());
            // The first of `stat_types` (HA draws several; one line per entity here).
            let stat = match c.extra.get("stat_types") {
                Some(serde_json::Value::Array(a)) => a.first().and_then(|v| v.as_str()),
                Some(serde_json::Value::String(s)) => Some(s.as_str()),
                _ => None,
            }
            .filter(|s| matches!(*s, "mean" | "min" | "max" | "state" | "sum" | "change"))
            .unwrap_or("mean")
            .to_string();
            (
                CardKind::Statistics {
                    entities: card_entities(c),
                    days,
                    period,
                    stat,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        // The entity card: name, icon and the state (or an attribute) in large type.
        "entity" => {
            let id = c.entity.clone().unwrap_or_default();
            (
                CardKind::Sensor {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    unit: c.unit.clone(),
                    attribute: c
                        .extra
                        .get("attribute")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    graph_hours: None,
                },
                grid_opts(c, 6, Some(2)),
            )
        }
        // The light and thermostat cards: a tall tile with the main control
        // (brightness, target temperature) and any features configured.
        "light" | "thermostat" => {
            let id = c.entity.clone().unwrap_or_default();
            let main = if c.card_type == "light" {
                Feature::LightBrightness
            } else {
                Feature::TargetTemperature
            };
            let mut features = vec![main.clone()];
            features.extend(
                c.features
                    .iter()
                    .map(feature)
                    .filter(|f| !matches!(f, Feature::Unknown(_)) && *f != main),
            );
            let rows = 2 + features.len() as u32;
            let mut grid = grid_opts(c, 6, Some(rows));
            grid.rows = grid.rows.map(|r| r.max(rows));
            (
                CardKind::Tile {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    features,
                    hide_state: false,
                    vertical: true,
                    tap: (c.card_type == "light").then_some(ActionSpec::Toggle),
                    icon_tap: (c.card_type == "light").then_some(ActionSpec::Toggle),
                    color: None,
                    state_content: Vec::new(),
                },
                grid,
            )
        }
        "gauge" => {
            let id = c.entity.clone().unwrap_or_default();
            (
                CardKind::Gauge {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    min: c.min.unwrap_or(0.0),
                    max: c.max.unwrap_or(100.0),
                    unit: c.unit.clone(),
                    needle: c.needle.unwrap_or(false),
                    severity: c.severity,
                    segments: c.segments.clone(),
                },
                grid_opts(c, 6, Some(4)),
            )
        }
        "grid" => (
            CardKind::Grid {
                columns: c.columns.unwrap_or(3).max(1),
                square: c.square.unwrap_or(true),
                cards: c.cards.iter().map(card).collect(),
            },
            grid_opts(c, SECTION_COLUMNS, None),
        ),
        "vertical-stack" | "horizontal-stack" => {
            let cards: Vec<CardNode> = c.cards.iter().map(card).collect();
            let columns = if c.card_type == "vertical-stack" {
                1
            } else {
                cards.len().max(1) as u32
            };
            (
                CardKind::Grid {
                    columns,
                    square: false,
                    cards,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "heading" => {
            let text = |k: &str| c.extra.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let badges = match c.extra.get("badges") {
                Some(serde_json::Value::Array(items)) => {
                    items.iter().filter_map(heading_badge).collect()
                }
                _ => Vec::new(),
            };
            (
                CardKind::Heading {
                    text: text("heading").unwrap_or_default(),
                    subtitle: text("heading_style").as_deref() == Some("subtitle"),
                    icon: c.icon.clone(),
                    badges,
                    action: c
                        .tap_action
                        .as_ref()
                        .and_then(action)
                        .filter(|a| !matches!(a, ActionSpec::MoreInfo | ActionSpec::None)),
                },
                grid_opts(c, SECTION_COLUMNS, Some(1)),
            )
        }
        "markdown" => {
            let content = c.content.as_deref().unwrap_or("");
            // Templates are rendered by Home Assistant; `entity_id` (one or a
            // list) names entities that re-render it.
            let template = Template::is_template(content).then(|| Template {
                template: content.to_string(),
                entity_ids: match c.extra.get("entity_id") {
                    Some(serde_json::Value::String(s)) => vec![s.clone()],
                    Some(serde_json::Value::Array(a)) => a
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect(),
                    _ => Vec::new(),
                },
            });
            if c.extra.get("show_empty") == Some(&serde_json::Value::Bool(false)) {
                own.push(match &template {
                    Some(t) => visibility::Condition::HasText(t.clone()),
                    // Of nothing: never met.
                    None if content.is_empty() => visibility::Condition::Or(Vec::new()),
                    None => visibility::Condition::Always,
                });
            }
            (
                CardKind::Markdown {
                    lines: if template.is_some() {
                        Vec::new()
                    } else {
                        crate::markdown::parse(content)
                    },
                    template,
                    text_only: c.text_only.unwrap_or(false),
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "calendar" => {
            let entities = c
                .entities
                .iter()
                .filter_map(|e| match e {
                    EntityRowConfig::Id(id) => Some(EntityRef::new(id)),
                    EntityRowConfig::Row(r) => r
                        .entity
                        .as_deref()
                        .map(|id| entity_ref(id, &r.name, &r.icon)),
                })
                .collect();
            let days = match c.initial_view.as_deref() {
                Some("dayGridDay") => 1,
                Some("dayGridMonth") => 31,
                _ => 7,
            };
            (
                CardKind::Calendar { entities, days },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "media-control" => {
            let id = c.entity.clone().unwrap_or_default();
            (
                CardKind::Media {
                    entity: entity_ref(&id, &c.name, &c.icon),
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "map" => (
            CardKind::Map {
                entities: card_entities(c),
                zoom: c.default_zoom.unwrap_or(14.0).clamp(0.0, 20.0) as u8,
                // hada is dark, so "auto" is dark too.
                dark: c.theme_mode.as_deref() != Some("light"),
                aspect: c
                    .aspect_ratio
                    .as_ref()
                    .and_then(aspect_ratio)
                    .unwrap_or(1.0),
            },
            grid_opts(c, SECTION_COLUMNS, None),
        ),
        "weather-forecast" => {
            let id = c.entity.clone().unwrap_or_default();
            let forecast_type = c.forecast_type.as_deref().and_then(|t| {
                let parsed = ForecastType::parse(t);
                if parsed.is_none() {
                    tracing::warn!("unknown forecast_type {t:?}; using the first supported one");
                }
                parsed
            });
            (
                CardKind::Weather {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    show_current: c.show_current.unwrap_or(true),
                    show_forecast: c.show_forecast.unwrap_or(true),
                    forecast_type,
                    display: WeatherDisplay {
                        secondary_attribute: c.secondary_info_attribute.clone(),
                        round_temperature: c.round_temperature.unwrap_or(false),
                    },
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "button" => {
            let entity = c
                .entity
                .as_deref()
                .map(|id| entity_ref(id, &c.name, &c.icon));
            (
                CardKind::Button {
                    entity,
                    name: c.name.clone(),
                    icon: c.icon.clone(),
                    action: c.tap_action.as_ref().and_then(action),
                    look: ButtonLook {
                        show_name: c.show_name.unwrap_or(true),
                        show_icon: c.show_icon.unwrap_or(true),
                        show_state: c.show_state.unwrap_or(false),
                        icon_height: c.extra.get("icon_height").and_then(px),
                    },
                },
                grid_opts(c, 6, Some(2)),
            )
        }
        "picture" => {
            let text = |k: &str| {
                c.extra
                    .get(k)
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
            };
            (
                CardKind::Picture {
                    image: text("image"),
                    entity: text("image_entity").map(|id| EntityRef::new(&id)),
                    target: c.entity.as_deref().map(EntityRef::new),
                    // HA's default opens more-info, which hada does not have.
                    action: c
                        .tap_action
                        .as_ref()
                        .and_then(action)
                        .filter(|a| !matches!(a, ActionSpec::MoreInfo)),
                    overlay: PictureOverlay::None,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        // An entity's picture (a camera, an image or a person) or a fixed image,
        // with the entity's name and state over it.
        "picture-entity" | "picture-glance" => {
            let text = |k: &str| {
                c.extra
                    .get(k)
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
            };
            let entity = c
                .entity
                .as_deref()
                .map(|id| entity_ref(id, &c.name, &c.icon));
            let image = text("image");
            // The picture: `camera_image`, else (without `image`) the entity's own.
            let image_entity = text("camera_image")
                .or_else(|| text("image_entity"))
                .map(|id| EntityRef::new(&id))
                .or_else(|| image.is_none().then(|| entity.clone()).flatten());
            let overlay = if c.card_type == "picture-entity" {
                match &entity {
                    Some(e) => PictureOverlay::Entity {
                        entity: e.clone(),
                        name: c.show_name.unwrap_or(true),
                        state: c.show_state.unwrap_or(true),
                    },
                    None => PictureOverlay::None,
                }
            } else {
                PictureOverlay::Glance {
                    entities: card_entities(c),
                }
            };
            (
                CardKind::Picture {
                    image: if image_entity.is_some() { None } else { image },
                    entity: image_entity,
                    target: entity,
                    action: c
                        .tap_action
                        .as_ref()
                        .and_then(action)
                        .filter(|a| !matches!(a, ActionSpec::MoreInfo)),
                    overlay,
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        "custom:apple-music-wall-card" => {
            use crate::wall;
            let text = |k: &str| c.extra.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let id = c.entity.clone().unwrap_or_default();
            let now_playing =
                text("now_playing").unwrap_or_else(|| wall::DEFAULT_NOW_PLAYING.into());
            // `max_height` scrolls inside the card in a browser; on a kiosk the
            // whole view scrolls.
            (
                CardKind::CoverWall {
                    entity: entity_ref(&id, &c.name, &c.icon),
                    now_playing: EntityRef::new(&now_playing),
                    topic: text("topic").unwrap_or_else(|| wall::DEFAULT_TOPIC.into()),
                    tile: c
                        .extra
                        .get("tile")
                        .and_then(|v| {
                            v.as_f64()
                                .or_else(|| v.as_str()?.trim_end_matches("px").parse().ok())
                        })
                        .map_or(wall::DEFAULT_TILE, |t| t.clamp(48.0, 600.0) as u32),
                    names: c
                        .extra
                        .get("names")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                    filter: c
                        .extra
                        .get("filter")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                },
                grid_opts(c, SECTION_COLUMNS, None),
            )
        }
        _ => (
            CardKind::Unsupported {
                entities: card_entities(c),
            },
            grid_opts(c, SECTION_COLUMNS, Some(2)),
        ),
    };
    CardNode {
        kind,
        title: c.title.clone(),
        grid,
        raw_type,
        more: more_taps(&c.hold_action, &c.double_tap_action),
        visibility: own,
    }
}

fn row(e: &EntityRowConfig) -> Option<Row> {
    match e {
        EntityRowConfig::Id(id) => Some(Row::Entity {
            entity: EntityRef::new(id),
            action_name: None,
            secondary_info: None,
            tap_action: None,
            more: MoreTaps::default(),
        }),
        EntityRowConfig::Row(r) => row_object(r),
    }
}

fn row_object(r: &EntityRowObject) -> Option<Row> {
    match r.row_type.as_deref() {
        Some("section") => Some(Row::Section {
            label: r.label.clone(),
        }),
        Some("divider") => Some(Row::Divider),
        Some("button") => Some(Row::Button {
            name: r.name.clone(),
            icon: r.icon.clone(),
            action_name: r.action_name.clone(),
            action: r.tap_action.as_ref().and_then(action),
            more: more_taps(&r.hold_action, &r.double_tap_action),
        }),
        Some("attribute") => Some(Row::Attribute {
            entity: entity_ref(r.entity.as_deref()?, &r.name, &r.icon),
            attribute: r.attribute.clone()?,
            prefix: r.prefix.clone(),
            suffix: r.suffix.clone(),
        }),
        Some("weblink") => Some(Row::Weblink {
            name: r.name.clone(),
            url: r.url.clone()?,
        }),
        Some("buttons") => Some(Row::Buttons(
            r.entities
                .iter()
                .filter_map(|e| match e {
                    EntityRowConfig::Id(id) => Some(EntityRef::new(id)),
                    EntityRowConfig::Row(o) => o
                        .entity
                        .as_deref()
                        .map(|id| entity_ref(id, &o.name, &o.icon)),
                })
                .collect(),
        )),
        // We cannot evaluate conditions without more context; show the inner row.
        Some("conditional") => r.row.as_deref().and_then(row_object),
        Some("cast") | Some("custom") => None,
        Some(t) if t.starts_with("custom:") => None,
        _ => {
            let id = r.entity.as_deref()?;
            let secondary_info = match &r.secondary_info {
                Some(serde_json::Value::String(s)) => Some(s.clone()),
                _ => None,
            };
            Some(Row::Entity {
                entity: entity_ref(id, &r.name, &r.icon),
                action_name: r.action_name.clone(),
                secondary_info,
                tap_action: r.tap_action.as_ref().and_then(action),
                more: more_taps(&r.hold_action, &r.double_tap_action),
            })
        }
    }
}

pub fn feature(f: &FeatureConfig) -> Feature {
    match f.feature_type.as_str() {
        "toggle" => Feature::Toggle,
        "cover-open-close" => Feature::CoverOpenClose,
        "cover-position" => Feature::CoverPosition,
        "cover-tilt" => Feature::CoverTilt,
        "cover-tilt-position" => Feature::CoverTiltPosition,
        "light-brightness" => Feature::LightBrightness,
        "fan-speed" => Feature::FanSpeed {
            style: match f.style.as_deref() {
                Some("buttons") => Some(FanSpeedStyle::Buttons),
                Some("slider") => Some(FanSpeedStyle::Slider),
                _ => None,
            },
        },
        "numeric-input" => Feature::NumericInput,
        "target-temperature" => Feature::TargetTemperature,
        "update-actions" => Feature::UpdateActions,
        "media-player-volume-slider" => Feature::MediaPlayerVolumeSlider,
        "select-options" => Feature::SelectOptions,
        "climate-hvac-modes" => modes(f, ModeList::Hvac, "hvac_modes", ModeStyle::Icons),
        "climate-preset-modes" => modes(f, ModeList::Preset, "preset_modes", ModeStyle::Dropdown),
        "climate-fan-modes" => modes(f, ModeList::Fan, "fan_modes", ModeStyle::Dropdown),
        "climate-swing-modes" => modes(f, ModeList::Swing, "swing_modes", ModeStyle::Dropdown),
        "climate-swing-horizontal-modes" => modes(
            f,
            ModeList::SwingHorizontal,
            "swing_horizontal_modes",
            ModeStyle::Dropdown,
        ),
        "fan-preset-modes" => modes(f, ModeList::FanPreset, "preset_modes", ModeStyle::Dropdown),
        "fan-direction" => modes(f, ModeList::FanDirection, "directions", ModeStyle::Icons),
        // Always buttons in HA.
        "fan-oscillate" => Feature::Modes {
            list: ModeList::FanOscillate,
            style: ModeStyle::Icons,
            only: Vec::new(),
        },
        // These have no `style:` in HA.
        "alarm-modes" => modes_as(f, ModeList::Alarm, "modes", ModeStyle::Icons),
        "vacuum-commands" => modes_as(f, ModeList::VacuumCommand, "commands", ModeStyle::Icons),
        "lawn-mower-commands" => modes_as(f, ModeList::MowerCommand, "commands", ModeStyle::Icons),
        "timer-actions" => modes_as(f, ModeList::TimerAction, "actions", ModeStyle::Icons),
        "timer-presets" => modes(f, ModeList::TimerPreset, "", ModeStyle::Icons),
        "counter-actions" => modes_as(f, ModeList::CounterAction, "actions", ModeStyle::Icons),
        "valve-open-close" => modes_as(f, ModeList::ValveCommand, "", ModeStyle::Icons),
        "humidifier-toggle" => modes_as(f, ModeList::HumidifierPower, "", ModeStyle::Icons),
        "humidifier-modes" => modes(f, ModeList::HumidifierMode, "modes", ModeStyle::Dropdown),
        "water-heater-operation-modes" => modes(
            f,
            ModeList::WaterHeater,
            "operation_modes",
            ModeStyle::Icons,
        ),
        "valve-position" => Feature::ValvePosition,
        "valve-position-favorite" => Feature::CoverFavorites { tilt: false },
        "vacuum-fan-speed" => modes_as(
            f,
            ModeList::VacuumFanSpeed,
            "fan_speeds",
            ModeStyle::Dropdown,
        ),
        "lock-commands" => Feature::Modes {
            list: ModeList::LockCommand,
            style: ModeStyle::Icons,
            only: Vec::new(),
        },
        "lock-open-door" => Feature::LockOpenDoor,
        "trend-graph" => Feature::TrendGraph {
            hours: number(f, "hours_to_show").map_or(24, |h| h.clamp(1.0, 24.0 * 31.0) as u32),
            detail: f.extra.get("detail") != Some(&serde_json::Value::Bool(false)),
        },
        "bar-gauge" => Feature::BarGauge {
            min: number(f, "min").unwrap_or(0.0),
            max: number(f, "max").unwrap_or(100.0),
            levels: levels(f),
        },
        "temperature-forecast" => forecast(f, Shown::Temperature),
        "precipitation-forecast" => forecast(
            f,
            Shown::Precipitation {
                probability: name(f, "precipitation_type") == Some("probability"),
            },
        ),
        "target-humidity" => Feature::TargetHumidity,
        "light-color-temp" => Feature::LightColorTemp,
        "light-color-favorites" => Feature::LightColorFavorites,
        "cover-position-favorite" => Feature::CoverFavorites { tilt: false },
        "cover-tilt-favorite" => Feature::CoverFavorites { tilt: true },
        "media-player-playback" => Feature::MediaPlayback {
            controls: f.extra.get("controls").and_then(|v| v.as_array()).map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().and_then(PlaybackControl::from_name))
                    .collect()
            }),
            hide_disabled: f
                .extra
                .get("hide_disabled_controls")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        },
        "media-player-volume-buttons" => Feature::MediaVolumeButtons {
            step: f
                .extra
                .get("step")
                .and_then(|v| v.as_f64())
                .map_or(5, |s| s.round().clamp(1.0, 100.0) as u8),
            show_mute: f
                .extra
                .get("show_mute_button")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        },
        "media-player-source" => dropdown(f, ModeList::Source, "sources"),
        "media-player-sound-mode" => dropdown(f, ModeList::SoundMode, "sound_modes"),
        "light-color" => Feature::LightColor {
            controls: match f.extra.get("controls").and_then(|v| v.as_str()) {
                Some("saturation") => ColorControls::Saturation,
                Some("hue_saturation") => ColorControls::HueSaturation,
                _ => ColorControls::Hue,
            },
        },
        // Always a dropdown in HA; `effects:` filters and orders the list.
        "light-effect" => dropdown(f, ModeList::Effect, "effects"),
        "button" => Feature::Button {
            action_name: f.action_name.clone(),
        },
        other => Feature::Unknown(other.to_string()),
    }
}

/// A mode list HA always shows as a dropdown, filtered by `key`.
fn dropdown(f: &FeatureConfig, list: ModeList, key: &str) -> Feature {
    match modes(f, list, key, ModeStyle::Dropdown) {
        Feature::Modes { list, only, .. } => Feature::Modes {
            list,
            style: ModeStyle::Dropdown,
            only,
        },
        other => other,
    }
}

/// A climate mode feature: `style` (as in HA: hvac modes default to icons,
/// the others to a dropdown) and the modes it names under `key`.
fn name<'a>(f: &'a FeatureConfig, key: &str) -> Option<&'a str> {
    f.extra.get(key)?.as_str()
}

fn forecast(f: &FeatureConfig, shown: Shown) -> Feature {
    let up_to = |key, default, most| {
        number(f, key).map_or(default, |n| n.clamp(1.0, f64::from(most)) as u32)
    };
    Feature::Forecast(ForecastTile {
        shown,
        wanted: name(f, "forecast_type").and_then(ForecastType::parse),
        days: up_to("days_to_show", 7, 31),
        hours: up_to("hours_to_show", 24, 24 * 7),
        color: name(f, "color").and_then(crate::state_color::parse),
        labels: f.extra.get("show_labels") != Some(&serde_json::Value::Bool(false)),
    })
}

/// An area card's `area-controls` feature.
fn area_controls(c: &CardConfig) -> Option<AreaControls> {
    use serde_json::Value;
    let f = c
        .features
        .iter()
        .find(|f| f.feature_type == "area-controls")?;
    let control = |v: &Value| {
        let name = v.as_str().or_else(|| v.get("entity_id")?.as_str())?;
        Some(AreaControl::parse(name))
    };
    let list = |v: Option<&Value>| v.and_then(Value::as_array).cloned();
    let exclude = list(c.extra.get("exclude_entities")).unwrap_or_default();
    Some(AreaControls {
        only: list(f.extra.get("controls")).map(|l| l.iter().filter_map(control).collect()),
        exclude: exclude
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    })
}

fn number(f: &FeatureConfig, key: &str) -> Option<f64> {
    f.extra.get(key)?.as_f64()
}

/// A bar gauge's colours, lowest first: its `segments:`, else its `severity:`.
fn levels(f: &FeatureConfig) -> Vec<(f64, crate::state_color::Rgb)> {
    let mut out: Vec<(f64, crate::state_color::Rgb)> =
        match (f.extra.get("segments"), f.extra.get("severity")) {
            (Some(serde_json::Value::Array(segments)), _) => segments
                .iter()
                .filter_map(|s| {
                    let color = crate::state_color::parse(s.get("color")?.as_str()?)?;
                    Some((s.get("from")?.as_f64()?, color))
                })
                .collect(),
            (_, Some(severity)) => crate::state_color::SEVERITY
                .iter()
                .filter_map(|(name, color)| Some((severity.get(name)?.as_f64()?, *color)))
                .collect(),
            _ => Vec::new(),
        };
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// A mode feature that is always shown in the same way.
fn modes_as(f: &FeatureConfig, list: ModeList, key: &str, style: ModeStyle) -> Feature {
    let only = names(f, key);
    Feature::Modes { list, style, only }
}

/// The names listed under a key of the feature, if any.
fn names(f: &FeatureConfig, key: &str) -> Vec<String> {
    match f.extra.get(key) {
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn modes(f: &FeatureConfig, list: ModeList, key: &str, default: ModeStyle) -> Feature {
    let style = match f.style.as_deref() {
        Some("icons") => ModeStyle::Icons,
        Some("dropdown") => ModeStyle::Dropdown,
        _ => default,
    };
    modes_as(f, list, key, style)
}

pub fn action(a: &ActionConfig) -> Option<ActionSpec> {
    let spec = plain_action(a)?;
    let asks = match &a.confirmation {
        Some(serde_json::Value::Bool(ask)) => *ask,
        Some(serde_json::Value::Object(_)) => true,
        _ => false,
    };
    if !asks || matches!(spec, ActionSpec::MoreInfo | ActionSpec::None) {
        return Some(spec);
    }
    let text = a
        .confirmation
        .as_ref()
        .and_then(|c| c.get("text")?.as_str());
    Some(ActionSpec::Confirm {
        text: text.filter(|t| !t.trim().is_empty()).map(str::to_string),
        action: Box::new(spec),
    })
}

fn plain_action(a: &ActionConfig) -> Option<ActionSpec> {
    match a.action.as_deref()? {
        "more-info" => Some(ActionSpec::MoreInfo),
        "toggle" => Some(ActionSpec::Toggle),
        "none" => Some(ActionSpec::None),
        "assist" => Some(ActionSpec::Assist),
        "navigate" => a.navigation_path.clone().map(ActionSpec::Navigate),
        "url" => a.url_path.clone().map(ActionSpec::Url),
        "perform-action" | "call-service" => {
            let svc = a.perform_action.as_deref().or(a.service.as_deref())?;
            let (domain, service) = svc.split_once('.')?;
            Some(ActionSpec::PerformAction {
                domain: domain.to_string(),
                service: service.to_string(),
                data: a
                    .data
                    .clone()
                    .or_else(|| a.service_data.clone())
                    .unwrap_or(serde_json::Value::Null),
                target: a.target.clone().unwrap_or(serde_json::Value::Null),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../tests/fixtures/dashboard.yaml");

    fn dash() -> Dashboard {
        normalise(&LovelaceConfig::from_yaml_str(FIXTURE).unwrap())
    }

    #[test]
    fn panel_view_keeps_its_first_card() {
        let d = normalise(
            &LovelaceConfig::from_yaml_str(
                "views:\n  - type: panel\n    title: Albums\n    cards:\n      - type: markdown\n        content: first\n      - type: markdown\n        content: second\n",
            )
            .unwrap(),
        );
        let Layout::Panel(cards) = &d.views[0].layout else {
            panic!("{:?}", d.views[0].layout);
        };
        assert_eq!(cards.len(), 1, "HA shows only a panel view's first card");
    }

    #[test]
    fn aspect_ratios() {
        let r = |v: serde_json::Value| aspect_ratio(&v);
        assert_eq!(r(serde_json::json!("16:9")), Some(9.0 / 16.0));
        assert_eq!(r(serde_json::json!("16x9")), Some(9.0 / 16.0));
        assert_eq!(r(serde_json::json!("50%")), Some(0.5));
        assert_eq!(r(serde_json::json!(2)), Some(0.5));
        assert_eq!(r(serde_json::json!("nonsense")), None);
    }

    #[test]
    fn actions_with_a_confirmation() {
        let parse = |kind: &str, confirmation: serde_json::Value| {
            action(&ActionConfig {
                action: Some(kind.into()),
                confirmation: Some(confirmation),
                ..Default::default()
            })
        };
        let asks = |text: Option<&str>| {
            Some(ActionSpec::Confirm {
                text: text.map(str::to_string),
                action: Box::new(ActionSpec::Toggle),
            })
        };
        use serde_json::json;
        assert_eq!(parse("toggle", json!(true)), asks(None));
        assert_eq!(parse("toggle", json!({})), asks(None));
        assert_eq!(
            parse(
                "toggle",
                json!({"text": "Sure?", "exemptions": [{"user": "a"}]})
            ),
            asks(Some("Sure?"))
        );
        assert_eq!(parse("toggle", json!({"text": " "})), asks(None));
        assert_eq!(parse("toggle", json!(false)), Some(ActionSpec::Toggle));
        assert_eq!(parse("toggle", json!(null)), Some(ActionSpec::Toggle));
        // Nothing runs, so there is nothing to ask.
        assert_eq!(parse("none", json!(true)), Some(ActionSpec::None));
        assert_eq!(parse("more-info", json!(true)), Some(ActionSpec::MoreInfo));

        // A badge keeps the question, and a tile whose icon toggles asks it too.
        let sure = ActionConfig {
            action: Some("toggle".into()),
            confirmation: Some(json!(true)),
            ..Default::default()
        };
        assert_eq!(entity_tap("switch.x", Some(&sure)), asks(None));
        let tile = CardConfig {
            card_type: "tile".into(),
            entity: Some("switch.x".into()),
            icon_tap_action: Some(sure),
            ..Default::default()
        };
        let CardKind::Tile { icon_tap, .. } = card(&tile).kind else {
            panic!()
        };
        assert_eq!(icon_tap, asks(None));
    }

    #[test]
    fn tile_and_glance_taps() {
        let yaml = r#"
views:
  - cards:
      - type: tile
        entity: script.water
        tap_action: { action: perform-action, perform_action: script.turn_on }
      - type: tile
        entity: switch.pump
        tap_action: { action: toggle, confirmation: true }
        icon_tap_action: { action: more-info }
      - { type: tile, entity: switch.pump }
      - type: tile
        entity: switch.pump
        icon_tap_action: { action: none }
      - type: tile
        entity: switch.pump
        icon_tap_action: { action: more-info }
      - type: tile
        entity: switch.pump
        tap_action: { action: none }
      - { type: tile, entity: scene.evening }
      - { type: tile, entity: sensor.t }
      - type: glance
        entities:
          - switch.pump
          - entity: switch.pump
            tap_action: { action: none }
          - entity: sensor.t
            tap_action: { action: perform-action, perform_action: script.water }
          - entity: switch.pump
            tap_action: { action: toggle, confirmation: true }
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        let show = |a: &Option<ActionSpec>| match a {
            None => "-".to_string(),
            Some(ActionSpec::Confirm { action, .. }) => format!("ask {action:?}"),
            Some(ActionSpec::PerformAction {
                domain, service, ..
            }) => format!("{domain}.{service}"),
            Some(other) => format!("{other:?}"),
        };
        let tiles: Vec<[String; 2]> = cards
            .iter()
            .filter_map(|c| match &c.kind {
                CardKind::Tile { tap, icon_tap, .. } => Some([show(tap), show(icon_tap)]),
                _ => None,
            })
            .collect();
        assert_eq!(
            tiles,
            [
                // An icon with no action of its own is part of the tile.
                ["script.turn_on", "script.turn_on"],
                // more-info on the icon was chosen: it must not toggle unasked.
                ["ask Toggle", "-"],
                ["Toggle", "Toggle"],
                // Toggling was turned off, whichever way it is written.
                ["-", "-"],
                ["-", "-"],
                ["-", "Toggle"],
                ["Toggle", "Toggle"],
                ["-", "-"],
            ]
        );
        let CardKind::Glance { taps, .. } = &cards[8].kind else {
            panic!()
        };
        let taps: Vec<String> = taps.iter().map(show).collect();
        assert_eq!(taps, ["Toggle", "-", "script.water", "ask Toggle"]);
    }

    #[test]
    fn badge_taps() {
        let cfg = |a: &str| ActionConfig {
            action: Some(a.into()),
            ..Default::default()
        };
        assert_eq!(entity_tap("script.bed", None), Some(ActionSpec::Toggle));
        assert_eq!(
            entity_tap("scene.x", Some(&cfg("more-info"))),
            Some(ActionSpec::Toggle)
        );
        assert_eq!(
            entity_tap("switch.x", Some(&cfg("toggle"))),
            Some(ActionSpec::Toggle)
        );
        assert_eq!(entity_tap("sensor.t", None), None);
        assert_eq!(
            entity_tap("input_boolean.radio2", None),
            Some(ActionSpec::Toggle)
        );
        assert_eq!(entity_tap("lock.door", None), None);
        assert_eq!(entity_tap("script.bed", Some(&cfg("none"))), None);
    }

    #[test]
    fn hold_and_double_tap() {
        let both = "hold_action: { action: toggle }, \
                    double_tap_action: { action: navigate, navigation_path: x }";
        let yaml = format!(
            "
views:
  - badges:
      - {{ entity: sensor.t, {both} }}
    cards:
      - {{ type: tile, entity: sensor.t, {both} }}
      - {{ type: tile, entity: sensor.t, hold_action: {{ action: more-info }} }}
      - {{ type: button, {both} }}
      - {{ type: heading, heading: Up, {both} }}
      - {{ type: picture, image: /x.png, {both} }}
      - {{ type: glance, entities: [{{ entity: sensor.t, {both} }}, sensor.t] }}
      - {{ type: entities, entities: [{{ entity: sensor.t, {both} }}, {{ type: button, {both} }}] }}
"
        );
        let d = normalise(&LovelaceConfig::from_yaml_str(&yaml).unwrap());
        let set = MoreTaps {
            hold: Some(ActionSpec::Toggle),
            double: Some(ActionSpec::Navigate("x".into())),
        };
        assert_eq!(d.views[0].badges[0].more, set);
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        for i in [0, 2, 3, 4] {
            assert_eq!(cards[i].more, set, "{}", cards[i].raw_type);
        }
        // hada has no more-info to open.
        assert_eq!(cards[1].more, MoreTaps::default());
        let CardKind::Glance { more, .. } = &cards[5].kind else {
            panic!()
        };
        assert_eq!(more, &[set.clone(), MoreTaps::default()]);
        let CardKind::Entities { rows, .. } = &cards[6].kind else {
            panic!()
        };
        for row in rows {
            let (Row::Entity { more, .. } | Row::Button { more, .. }) = row else {
                panic!()
            };
            assert_eq!(more, &set);
        }
    }

    #[test]
    fn navigation_paths() {
        let yaml = "
views:
  - { title: First, subview: true, path: first }
  - { title: Second }
  - { title: Third, path: third, back_path: /lovelace/first }
";
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        for (own, path, view) in [
            (None, "/lovelace/third", Some(2)),
            (None, "third", Some(2)),
            (None, "/lovelace/third/", Some(2)),
            (None, "/lovelace/third?edit=1#x", Some(2)),
            (None, "/lovelace/1", Some(1)),
            (None, "/lovelace/2", Some(2)),
            // The dashboard alone: its first view that is no subview.
            (None, "/lovelace", Some(1)),
            (None, "/lovelace/gone", None),
            // Titles are not paths.
            (None, "Second", None),
            (None, "/kiosk/third", None),
            (None, "#x", None),
            (None, "", None),
            (Some("kiosk"), "/kiosk/third", Some(2)),
            (Some("kiosk"), "/lovelace/third", None),
        ] {
            assert_eq!(d.view_at(path, own), view, "{path} on {own:?}");
        }
        assert_eq!(d.views[2].back_path.as_deref(), Some("/lovelace/first"));
    }

    #[test]
    fn views_and_layouts() {
        let d = dash();
        assert_eq!(d.views.len(), 8);
        assert_eq!(d.views[0].title, "Home");
        assert_eq!(d.views[0].path, "0");
        assert!(matches!(d.views[0].layout, Layout::Masonry(_)));
        let kiosk = &d.views[3];
        assert_eq!(kiosk.path, "kiosk");
        assert_eq!(kiosk.badges.len(), 1);
        match &kiosk.layout {
            Layout::Sections {
                max_columns,
                sections,
            } => {
                assert_eq!(*max_columns, 2);
                assert_eq!(sections.len(), 3);
                assert_eq!(sections[2].column_span, 2);
                let cal = &sections[2].cards[0];
                assert_eq!(cal.raw_type, "calendar");
                assert_eq!(
                    cal.grid,
                    GridOpts {
                        columns: 12,
                        rows: None,
                        auto_columns: false
                    }
                );
                assert!(matches!(cal.kind, CardKind::Calendar { days: 7, .. }));
                assert_eq!(sections[0].cards.len(), 6);
                assert_eq!(
                    sections[0].cards[0].grid,
                    GridOpts {
                        columns: 6,
                        rows: Some(2),
                        auto_columns: true
                    }
                );
            }
            _ => panic!("Kiosk should be a sections view"),
        }
    }

    #[test]
    fn card_kinds_resolve() {
        let d = dash();
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        let kinds: Vec<&str> = cards.iter().map(|c| c.raw_type.as_str()).collect();
        assert_eq!(kinds[0], "map");
        let unsupported: Vec<&str> = cards
            .iter()
            .filter(|c| matches!(c.kind, CardKind::Unsupported { .. }))
            .map(|c| c.raw_type.as_str())
            .collect();
        assert!(unsupported.is_empty(), "{unsupported:?}");
        match &cards[0].kind {
            CardKind::Map {
                entities,
                zoom,
                dark,
                aspect,
            } => {
                assert_eq!(&*entities[0].entity_id, "person.alex");
                assert_eq!((*zoom, *dark, *aspect), (14, true, 1.0));
            }
            other => panic!("expected a map card, got {other:?}"),
        }
        let weather = cards
            .iter()
            .find(|c| c.raw_type == "weather-forecast")
            .unwrap();
        match &weather.kind {
            CardKind::Weather {
                entity,
                show_current,
                show_forecast,
                forecast_type,
                display,
            } => {
                assert_eq!(&*entity.entity_id, "weather.home");
                assert!(*show_current && *show_forecast);
                assert_eq!(*forecast_type, None);
                assert_eq!(display, &WeatherDisplay::default());
            }
            other => panic!("expected a weather card, got {other:?}"),
        }
        // grid of two media-control cards.
        let grid = cards.iter().find(|c| c.raw_type == "grid").unwrap();
        match &grid.kind {
            CardKind::Grid {
                columns,
                square,
                cards,
            } => {
                assert_eq!(*columns, 1);
                assert!(!square);
                assert_eq!(cards.len(), 2);
                assert!(
                    matches!(&cards[0].kind, CardKind::Media { entity } if &*entity.entity_id == "media_player.kitchen_speaker")
                );
            }
            _ => panic!(),
        }
        // Tile with cover features.
        let blind = cards.iter().find(|c| c.raw_type == "tile" && matches!(&c.kind, CardKind::Tile{entity,..} if &*entity.entity_id == "cover.kids_room_blind")).unwrap();
        match &blind.kind {
            CardKind::Tile { features, tap, .. } => {
                assert_eq!(features, &[Feature::CoverOpenClose, Feature::CoverPosition]);
                assert!(tap.is_none(), "covers are not toggleable by tap");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn select_entities() {
        let d = dash();
        let music = &d.views[d.view_index("music").unwrap()];
        let Layout::Sections { sections, .. } = &music.layout else {
            panic!("music should be a sections view")
        };
        let cards = &sections[0].cards;
        match &cards[0].kind {
            CardKind::Tile {
                entity,
                features,
                tap,
                ..
            } => {
                assert_eq!(&*entity.entity_id, "select.apple_music_playlist");
                assert_eq!(entity.name.as_deref(), Some("Playlist"));
                assert_eq!(features, &[Feature::SelectOptions]);
                assert!(tap.is_none(), "a tap lists the options instead");
            }
            other => panic!("expected a tile, got {other:?}"),
        }
        // A select tile without features is one row high, like any other tile.
        assert_eq!(cards[1].grid.rows, Some(1));
        assert_eq!(cards[0].grid.rows, Some(2));
        match &cards[2].kind {
            CardKind::Entities {
                rows,
                header_toggle,
                ..
            } => {
                let ids: Vec<&str> = rows
                    .iter()
                    .filter_map(|r| match r {
                        Row::Entity { entity, .. } => Some(&*entity.entity_id),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    ids,
                    [
                        "select.apple_music_album",
                        "select.apple_music_repeat",
                        "input_select.house_mode"
                    ]
                );
                assert!(!header_toggle, "selects are not toggleable");
            }
            other => panic!("expected entities, got {other:?}"),
        }
        assert!(matches!(&cards[3].kind, CardKind::Glance { items, .. } if items.len() == 2));
        let ids = d.entity_ids();
        assert!(ids.contains("select.apple_music_playlist"));
        assert!(ids.contains("input_select.house_mode"));
    }

    #[test]
    fn button_look_and_tile_state_content() {
        let yaml = r#"
views:
  - cards:
      - type: tile
        entity: sensor.np
        state_content: [state, artist]
      - type: tile
        entity: sensor.np
        state_content: last_changed
      - type: button
        entity: switch.power
        show_name: false
        show_state: true
        icon_height: 32px
      - type: button
        icon: mdi:skip-next
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        let content = |i: usize| match &cards[i].kind {
            CardKind::Tile { state_content, .. } => state_content.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!(content(0), ["state", "artist"]);
        assert_eq!(content(1), ["last_changed"]);
        let look = |i: usize| match &cards[i].kind {
            CardKind::Button { look, .. } => look.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!(
            look(2),
            ButtonLook {
                show_name: false,
                show_icon: true,
                show_state: true,
                icon_height: Some(32),
            }
        );
        assert_eq!(look(3), ButtonLook::default());
        assert_eq!(
            d.extra_attributes().into_iter().collect::<Vec<_>>(),
            ["artist"],
            "only attribute names, not state / last_changed"
        );
        assert_eq!(px(&serde_json::json!(" 40 px")), Some(40));
        assert_eq!(px(&serde_json::json!("3em")), None);
    }

    #[test]
    fn cover_wall_card() {
        let d = dash();
        let music = &d.views[d.view_index("music").unwrap()];
        let Layout::Sections { sections, .. } = &music.layout else {
            panic!()
        };
        let wall = &sections[1].cards[0];
        assert_eq!(wall.raw_type, "custom:apple-music-wall-card");
        assert_eq!(wall.title.as_deref(), Some("Albums"));
        assert_eq!(wall.grid.columns, 12);
        assert_eq!(
            wall.kind,
            CardKind::CoverWall {
                entity: EntityRef::new("sensor.apple_music_albums"),
                now_playing: EntityRef::new("sensor.apple_music_now_playing"),
                topic: "apple-music-mqtt/apple_music/play/set".into(),
                tile: 120,
                names: true,
                filter: true,
            }
        );
        let ids = d.entity_ids();
        assert!(ids.contains("sensor.apple_music_albums"));
        assert!(ids.contains("sensor.apple_music_now_playing"));

        let yaml = r#"
views:
  - cards:
      - type: custom:apple-music-wall-card
        entity: sensor.apple_music_playlists
        topic: music/play
        now_playing: sensor.np
        tile: "90px"
        names: false
        filter: false
      - type: custom:something-else
        entity: sensor.x
      - type: custom:apple-music-wall-card
        entity: sensor.apple_music_albums
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        assert_eq!(
            cards[0].kind,
            CardKind::CoverWall {
                entity: EntityRef::new("sensor.apple_music_playlists"),
                now_playing: EntityRef::new("sensor.np"),
                topic: "music/play".into(),
                tile: 90,
                names: false,
                filter: false,
            }
        );
        assert!(matches!(cards[1].kind, CardKind::Unsupported { .. }));
        assert!(matches!(
            cards[2].kind,
            CardKind::CoverWall { filter: true, .. }
        ));
    }

    #[test]
    fn stacks_heading_and_visibility() {
        use crate::visibility::Condition;
        let yaml = r#"
views:
  - type: sections
    sections:
      - type: grid
        visibility:
          - condition: screen
            media_query: "(min-width: 768px)"
        cards:
          - type: heading
            heading: Living room
            icon: mdi:sofa
            badges:
              - type: entity
                entity: sensor.temp
              - light.hall
          - type: heading
            heading: Lights
            heading_style: subtitle
          - type: vertical-stack
            cards:
              - type: tile
                entity: light.a
              - type: horizontal-stack
                cards:
                  - type: tile
                    entity: light.b
                  - type: tile
                    entity: light.c
          - type: conditional
            conditions:
              - entity: light.hall
                state: "on"
            card:
              type: tile
              entity: light.d
              visibility:
                - condition: numeric_state
                  entity: sensor.temp
                  above: 20
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Sections { sections, .. } = &d.views[0].layout else {
            panic!()
        };
        let s = &sections[0];
        assert!(
            matches!(s.visibility[..], [Condition::Screen { min_width: Some(w), max_width: None }] if w == 768.0)
        );
        assert_eq!(
            s.cards[0].kind,
            CardKind::Heading {
                text: "Living room".into(),
                subtitle: false,
                icon: Some("mdi:sofa".into()),
                badges: ["sensor.temp", "light.hall"]
                    .map(|id| HeadingBadge {
                        entity: EntityRef::new(id),
                        show_state: true,
                        show_icon: true,
                        color: HeadingColor::Text,
                        state_content: Vec::new(),
                        visibility: Vec::new(),
                    })
                    .to_vec(),
                action: None,
            }
        );
        assert_eq!(s.cards[0].grid.columns, 12);
        assert!(matches!(
            s.cards[1].kind,
            CardKind::Heading { subtitle: true, .. }
        ));
        let CardKind::Grid {
            columns: 1,
            square: false,
            cards,
        } = &s.cards[2].kind
        else {
            panic!("{:?}", s.cards[2].kind)
        };
        assert_eq!(cards.len(), 2);
        assert!(
            matches!(&cards[1].kind, CardKind::Grid { columns: 2, square: false, cards } if cards.len() == 2)
        );
        // The conditional card becomes its inner card, with both condition lists.
        let cond = &s.cards[3];
        assert_eq!(cond.raw_type, "tile");
        assert_eq!(cond.visibility.len(), 2);
        let ids = d.entity_ids();
        for id in [
            "light.a",
            "light.b",
            "light.c",
            "light.d",
            "light.hall",
            "sensor.temp",
        ] {
            assert!(ids.contains(id), "{id}");
        }
        assert!(d.visibility_uses_screen());
        assert_eq!(d.visibility_entities().len(), 2);

        // The signature follows the states and the width: the UI rebuilds when it changes.
        use crate::state::{EntityState, StateStore};
        use crate::visibility::Context;
        let mut store = StateStore::new();
        store.insert("light.hall".into(), EntityState::new("on"));
        store.insert("sensor.temp".into(), EntityState::new("25"));
        let sig = |store: &StateStore, w: f32| {
            d.visibility_signature(&Context {
                store,
                screen_width: w,
                templates: &Default::default(),
            })
        };
        assert_eq!(sig(&store, 1024.0), vec![true, true]);
        assert_eq!(sig(&store, 600.0), vec![false, true]);
        store.insert("light.hall".into(), EntityState::new("off"));
        assert_eq!(sig(&store, 1024.0), vec![true, false]);
    }

    #[test]
    fn more_cards() {
        let yaml = r#"
views:
  - cards:
      - type: entity
        entity: climate.lounge
        attribute: current_temperature
        unit: °C
      - type: light
        entity: light.hall
      - type: thermostat
        entity: climate.lounge
      - type: history-graph
        hours_to_show: 2000
        entities: [sensor.a, sensor.b]
      - type: statistics-graph
        entities: [sensor.a]
        days_to_show: 2
        stat_types: [max, mean]
      - type: statistics-graph
        entities: [sensor.e]
        period: week
      - type: picture-entity
        entity: camera.door
        show_state: false
      - type: picture-glance
        title: Hall
        image: /local/hall.jpg
        entities: [light.hall]
      - type: area
        area: kitchen
      - type: sensor
        entity: sensor.c
        graph: line
        hours_to_show: 6
      - type: sensor
        entity: sensor.d
        graph: none
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        assert!(matches!(
            &cards[0].kind,
            CardKind::Sensor { attribute: Some(a), unit: Some(u), .. }
                if a == "current_temperature" && u == "°C"
        ));
        match &cards[1].kind {
            CardKind::Tile {
                features,
                vertical,
                tap,
                ..
            } => {
                assert_eq!(features[0], Feature::LightBrightness);
                assert!(*vertical && tap.is_some());
            }
            k => panic!("{k:?}"),
        }
        match &cards[2].kind {
            CardKind::Tile { features, tap, .. } => {
                assert_eq!(features[0], Feature::TargetTemperature);
                assert!(tap.is_none());
            }
            k => panic!("{k:?}"),
        }
        // Hours are capped at a month.
        assert!(
            matches!(&cards[3].kind, CardKind::History { entities, hours: 744 } if entities.len() == 2)
        );
        assert!(matches!(
            &cards[4].kind,
            CardKind::Statistics { days: 2, period, stat, .. } if period == "hour" && stat == "max"
        ));
        assert!(matches!(
            &cards[5].kind,
            CardKind::Statistics { days: 30, period, stat, .. } if period == "week" && stat == "mean"
        ));
        match &cards[6].kind {
            CardKind::Picture {
                image: None,
                entity: Some(e),
                overlay:
                    PictureOverlay::Entity {
                        name: true,
                        state: false,
                        ..
                    },
                ..
            } => assert_eq!(&*e.entity_id, "camera.door"),
            k => panic!("{k:?}"),
        }
        assert!(matches!(
            &cards[7].kind,
            CardKind::Picture { image: Some(i), entity: None, overlay: PictureOverlay::Glance { entities }, .. }
                if i == "/local/hall.jpg" && entities.len() == 1
        ));
        assert_eq!(
            cards[8].kind,
            CardKind::Area {
                area: "kitchen".into(),
                controls: None
            }
        );
        assert_eq!(d.area_ids(), ["kitchen"]);
        assert!(matches!(
            &cards[9].kind,
            CardKind::Sensor {
                graph_hours: Some(6),
                ..
            }
        ));
        assert!(matches!(
            &cards[10].kind,
            CardKind::Sensor {
                graph_hours: None,
                ..
            }
        ));
        assert_eq!(d.history_entities().get("sensor.c"), Some(&6));
        assert!(!d.history_entities().contains_key("sensor.d"));
        assert_eq!(d.history_entities().get("sensor.b"), Some(&744));
        let reqs = d.statistics_requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].ids.len(), 1);
        for id in [
            "camera.door",
            "light.hall",
            "sensor.a",
            "sensor.e",
            "climate.lounge",
        ] {
            assert!(d.entity_ids().contains(id), "{id}");
        }
    }

    #[test]
    fn picture_card() {
        let yaml = r#"
views:
  - cards:
      - type: picture
        image_entity: image.apple_music_artwork
      - type: picture
        image: /local/floorplan.png
        entity: light.hall
        tap_action:
          action: toggle
      - type: picture
        image: https://example.com/a.jpg
        tap_action:
          action: more-info
"#;
        let d = normalise(&LovelaceConfig::from_yaml_str(yaml).unwrap());
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        assert_eq!(
            cards[0].kind,
            CardKind::Picture {
                image: None,
                entity: Some(EntityRef::new("image.apple_music_artwork")),
                target: None,
                action: None,
                overlay: PictureOverlay::None,
            }
        );
        assert_eq!(
            cards[1].kind,
            CardKind::Picture {
                image: Some("/local/floorplan.png".into()),
                entity: None,
                target: Some(EntityRef::new("light.hall")),
                action: Some(ActionSpec::Toggle),
                overlay: PictureOverlay::None,
            }
        );
        // more-info has no dialog here: no action.
        assert!(matches!(
            cards[2].kind,
            CardKind::Picture { action: None, .. }
        ));
        assert!(d.entity_ids().contains("image.apple_music_artwork"));
    }

    #[test]
    fn tile_feature_types() {
        let of = |t: &str| {
            feature(&crate::lovelace::FeatureConfig {
                feature_type: t.into(),
                ..Default::default()
            })
        };
        assert_eq!(
            of("media-player-volume-slider"),
            Feature::MediaPlayerVolumeSlider
        );
        assert_eq!(of("light-brightness"), Feature::LightBrightness);
        assert_eq!(of("select-options"), Feature::SelectOptions);
        assert_eq!(of("target-humidity"), Feature::TargetHumidity);
        assert_eq!(of("light-color-temp"), Feature::LightColorTemp);
        assert_eq!(of("light-color-favorites"), Feature::LightColorFavorites);
        // Media: HA's defaults, then the options.
        assert_eq!(
            of("media-player-playback"),
            Feature::MediaPlayback {
                controls: None,
                hide_disabled: false
            }
        );
        assert_eq!(
            of("media-player-volume-buttons"),
            Feature::MediaVolumeButtons {
                step: 5,
                show_mute: true
            }
        );
        let parsed = |v: serde_json::Value| {
            feature(&serde_json::from_value::<crate::lovelace::FeatureConfig>(v).unwrap())
        };
        assert_eq!(
            parsed(serde_json::json!({"type": "media-player-playback",
                "controls": ["shuffle", "media_play_pause", "nonsense"], "hide_disabled_controls": true})),
            Feature::MediaPlayback {
                controls: Some(vec![PlaybackControl::Shuffle, PlaybackControl::PlayPause]),
                hide_disabled: true
            }
        );
        assert_eq!(
            parsed(
                serde_json::json!({"type": "media-player-volume-buttons", "step": 10, "show_mute_button": false})
            ),
            Feature::MediaVolumeButtons {
                step: 10,
                show_mute: false
            }
        );
        assert_eq!(
            parsed(serde_json::json!({"type": "media-player-source", "sources": ["TV"]})),
            Feature::Modes {
                list: ModeList::Source,
                style: ModeStyle::Dropdown,
                only: vec!["TV".into()]
            }
        );
        assert_eq!(
            of("media-player-sound-mode"),
            Feature::Modes {
                list: ModeList::SoundMode,
                style: ModeStyle::Dropdown,
                only: vec![]
            }
        );
        let with = |v: serde_json::Value| {
            feature(&serde_json::from_value::<crate::lovelace::FeatureConfig>(v).unwrap())
        };
        assert_eq!(
            of("light-color"),
            Feature::LightColor {
                controls: ColorControls::Hue
            }
        );
        assert_eq!(
            with(serde_json::json!({"type": "light-color", "controls": "hue_saturation"})),
            Feature::LightColor {
                controls: ColorControls::HueSaturation
            }
        );
        assert_eq!(
            with(serde_json::json!({"type": "light-color", "controls": "saturation"})),
            Feature::LightColor {
                controls: ColorControls::Saturation
            }
        );
        // Effects are always a dropdown; `effects:` picks and orders them.
        assert_eq!(
            with(
                serde_json::json!({"type": "light-effect", "style": "icons", "effects": ["b", "a"]})
            ),
            Feature::Modes {
                list: ModeList::Effect,
                style: ModeStyle::Dropdown,
                only: vec!["b".into(), "a".into()]
            }
        );
        // As in HA: hvac modes default to icons, the others to a dropdown.
        assert_eq!(
            of("climate-hvac-modes"),
            Feature::Modes {
                list: ModeList::Hvac,
                style: ModeStyle::Icons,
                only: vec![]
            }
        );
        assert_eq!(
            of("climate-swing-horizontal-modes"),
            Feature::Modes {
                list: ModeList::SwingHorizontal,
                style: ModeStyle::Dropdown,
                only: vec![]
            }
        );
        let fan: crate::lovelace::FeatureConfig = serde_json::from_value(
            serde_json::json!({"type": "climate-fan-modes", "style": "icons", "fan_modes": ["low", "high"]}),
        )
        .unwrap();
        assert_eq!(
            feature(&fan),
            Feature::Modes {
                list: ModeList::Fan,
                style: ModeStyle::Icons,
                only: vec!["low".into(), "high".into()]
            }
        );
        assert_eq!(of("date-set"), Feature::Unknown("date-set".into()));
    }

    #[test]
    fn entities_rows_and_header_toggle() {
        let d = dash();
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        let luci = cards
            .iter()
            .find(|c| c.title.as_deref() == Some("Living room lights"))
            .unwrap();
        match &luci.kind {
            CardKind::Entities {
                rows,
                header_toggle,
                state_color,
            } => {
                assert_eq!(rows.len(), 4);
                assert!(*header_toggle);
                assert!(*state_color);
            }
            _ => panic!(),
        }
        let devices = cards
            .iter()
            .find(|c| c.title.as_deref() == Some("Devices"))
            .unwrap();
        match &devices.kind {
            CardKind::Entities {
                header_toggle,
                state_color,
                ..
            } => {
                // script + media_players: media_player is toggleable, so header toggle shows.
                assert!(*header_toggle);
                assert!(!*state_color);
            }
            _ => panic!(),
        }
        // Devices view: bare string + named rows, printer card has no toggleable rows.
        let Layout::Masonry(cards) = &d.views[2].layout else {
            panic!()
        };
        match &cards[0].kind {
            CardKind::Entities {
                rows,
                header_toggle,
                ..
            } => {
                assert!(!*header_toggle);
                match &rows[1] {
                    Row::Entity { entity, .. } => {
                        assert_eq!(entity.name.as_deref(), Some("Black toner"))
                    }
                    _ => panic!(),
                }
            }
            _ => panic!(),
        }
    }

    #[test]
    fn markdown_links() {
        let d = dash();
        let Layout::Masonry(cards) = &d.views[2].layout else {
            panic!()
        };
        let links = cards.iter().find(|c| c.raw_type == "markdown").unwrap();
        match &links.kind {
            CardKind::Markdown { lines, .. } => {
                assert_eq!(lines.len(), 7);
                assert_eq!(lines[0].text(), "NAS");
                assert_eq!(lines[0].url(), Some("http://nas.local:5000"));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn markdown_templates() {
        let d = normalise(
            &LovelaceConfig::from_yaml_str(
                r#"
views:
  - cards:
      - type: markdown
        content: "Plain **text**"
      - type: markdown
        entity_id: [sensor.a, sensor.b]
        content: "{{ states('sensor.a') }}"
      - type: vertical-stack
        cards:
          - type: markdown
            content: "{% if true %}yes{% endif %}"
  - cards:
      - type: markdown
        entity_id: sensor.a
        content: "{{ states('sensor.a') }}"
"#,
            )
            .unwrap(),
        );
        let Layout::Masonry(cards) = &d.views[0].layout else {
            panic!()
        };
        match &cards[0].kind {
            CardKind::Markdown {
                lines, template, ..
            } => {
                assert_eq!(lines[0].text(), "Plain text");
                assert_eq!(*template, None);
            }
            _ => panic!(),
        }
        match &cards[1].kind {
            CardKind::Markdown {
                lines, template, ..
            } => {
                assert!(lines.is_empty());
                let t = template.as_ref().unwrap();
                assert_eq!(t.template, "{{ states('sensor.a') }}");
                assert_eq!(t.entity_ids, ["sensor.a", "sensor.b"]);
            }
            _ => panic!(),
        }
        // Inside a stack too; the same text with other hints is another subscription.
        let all = d.templates();
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|t| t.template.starts_with("{% if")));
        assert!(all
            .iter()
            .any(|t| t.entity_ids == ["sensor.a"] && t.template.contains("states")));
    }

    #[test]
    fn lights_with_favourites() {
        assert_eq!(
            dash().entities_with_options(),
            ["light.desk_strip", "light.hall_bulb"]
        );
    }

    #[test]
    fn entity_id_set() {
        let d = dash();
        let ids = d.entity_ids();
        assert!(ids.contains("switch.garden_lights"));
        assert!(ids.contains("sensor.living_room_temperature"));
        assert!(ids.contains("calendar.family"));
        assert!(ids.contains("person.alex"));
        assert_eq!(ids.len(), 81, "{ids:?}");
        let cals = d.calendar_entities();
        assert_eq!(cals.get("calendar.family"), Some(&7));
        assert_eq!(cals.len(), 1);
        let forecasts = d.forecasts();
        assert_eq!(forecasts.len(), 1);
        assert!(forecasts.contains(&("weather.home".into(), None)));
        assert_eq!(d.view_index("kiosk"), Some(3));
        assert_eq!(d.view_index("home"), Some(0));
        assert_eq!(d.view_index("2"), Some(2));
    }
}
