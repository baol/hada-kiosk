//! History and statistics graph cards: series from the fetched history (plus
//! live states) or long-term statistics, drawn with `hada_core::chart`.

use crate::build_ui::{display_name, CardSlot};
use crate::{
    FeatureData, GraphLegend, GraphLegendLine, GraphLine, GraphPlot, GraphSegment, GraphTick,
    GraphTimeline, LeafCard,
};
use crate::{ForecastBar, ForecastLabel, ForecastPlot};
use hada_core::chart::{self, Axis, Tone};
use hada_core::domain;
use hada_core::forecast_tile::{ForecastTile, Shown};
use hada_core::history::{StatPoint, StateHistory};
use hada_core::model::{EntityRef, StatisticsChart};
use hada_core::state::{EntityState, StateStore};
use hada_core::timefmt::{self, Locale};
use hada_core::translations::Translations;
use hada_core::weather::{ForecastItem, ForecastType};
use slint::{Color, Model, ModelRc, SharedString, VecModel};
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Height of a plot (logical px), as in `GraphCard`.
pub const PLOT_HEIGHT: f32 = 120.0;
/// Height of a sensor card's small graph, as in `SensorCard`.
pub const SPARK_HEIGHT: f32 = 40.0;
/// Height of a tile's `trend-graph`, as in `FeatureRow`.
pub const TREND_HEIGHT: f32 = 42.0;
/// Horizontal padding of a card (both sides).
const CARD_PADDING: f32 = 24.0;

/// Home Assistant's chart colours (`--color-1` … `--color-12`).
const PALETTE: [u32; 12] = [
    0x4269d0, 0xf4bd4a, 0xff725c, 0x6cc5b0, 0xa463f2, 0xff8ab7, 0x9c6b4e, 0x97bbf5, 0x01ab63,
    0x094bad, 0xc99000, 0xd84f3e,
];

#[derive(Clone)]
pub enum GraphSpec {
    History {
        entities: Vec<EntityRef>,
        hours: u32,
    },
    Statistics {
        entities: Vec<EntityRef>,
        days: u32,
        period: String,
        stat: String,
        chart: StatisticsChart,
    },
    /// A sensor card's `graph: line`: one entity, compact, no timelines.
    Sensor { entity: EntityRef, hours: u32 },
    /// A tile's `trend-graph` feature: a line in that row of `features`.
    Trend {
        entity: EntityRef,
        hours: u32,
        detail: bool,
        features: Rc<VecModel<FeatureData>>,
        index: usize,
    },
    /// A weather tile's `temperature-forecast` or `precipitation-forecast`.
    Forecast {
        entity: EntityRef,
        tile: ForecastTile,
        features: Rc<VecModel<FeatureData>>,
        index: usize,
    },
}

/// Received forecasts: of an entity, for the type asked for, with the type got.
pub type Forecasts = HashMap<(Arc<str>, Option<ForecastType>), (ForecastType, Vec<ForecastItem>)>;

impl GraphSpec {
    /// In a row of a tile, not a card of its own.
    pub fn is_feature(&self) -> bool {
        matches!(self, GraphSpec::Trend { .. } | GraphSpec::Forecast { .. })
    }

    pub fn entities(&self) -> &[EntityRef] {
        match self {
            GraphSpec::History { entities, .. } | GraphSpec::Statistics { entities, .. } => {
                entities
            }
            GraphSpec::Sensor { entity, .. }
            | GraphSpec::Trend { entity, .. }
            | GraphSpec::Forecast { entity, .. } => std::slice::from_ref(entity),
        }
    }
}

/// A graph card in the UI.
#[derive(Clone)]
pub struct GraphRef {
    pub slot: CardSlot,
    pub spec: GraphSpec,
    pub card_id: usize,
    /// The view it is in.
    pub view: usize,
    /// Card width it was built for (logical px).
    pub width: f32,
    /// Plot width as the card reported it, once drawn.
    pub plot_width: Option<f32>,
}

/// Fetched data: history per entity, statistics per (days, period) and statistic id.
pub type StatisticsStore = HashMap<(u32, String), HashMap<String, Vec<StatPoint>>>;

pub struct Sources<'a> {
    pub store: &'a StateStore,
    pub history: &'a HashMap<Arc<str>, StateHistory>,
    pub statistics: &'a StatisticsStore,
    pub forecasts: &'a Forecasts,
    pub translations: Option<&'a Translations>,
    pub locale: &'static Locale,
    pub now: f64,
}

struct Numeric {
    name: String,
    unit: Option<String>,
    points: Vec<(f64, f64)>,
    value: String,
}

/// An entity shown as a timeline of its states.
struct StateLine<'a> {
    name: String,
    entity: &'a EntityRef,
    states: Cow<'a, [(f64, String)]>,
}

fn color(rgb: u32) -> Color {
    Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn tone_color(t: Tone) -> Color {
    match t {
        Tone::On => color(0x2d9cdb),
        Tone::Off => color(0x4a5160),
        Tone::Unavailable => Color::from_argb_u8(0x80, 0x5f, 0x66, 0x75),
        Tone::Other(h) => color(PALETTE[h % PALETTE.len()]),
    }
}

fn ticks(a: &Axis) -> ModelRc<GraphTick> {
    ModelRc::new(VecModel::from(
        a.ticks
            .iter()
            .map(|t| GraphTick {
                pos: t.pos,
                label: t.label.as_str().into(),
            })
            .collect::<Vec<_>>(),
    ))
}

fn is_missing(s: &str) -> bool {
    matches!(s, "unavailable" | "unknown" | "")
}

/// Redraw a tile's `trend-graph`.
fn fill_trend(g: &GraphRef, src: &Sources<'_>) {
    let GraphSpec::Trend {
        entity,
        hours,
        detail,
        features,
        index,
    } = &g.spec
    else {
        return;
    };
    let Some(mut f) = features.row_data(*index) else {
        return;
    };
    let start = src.now - f64::from(*hours) * 3600.0;
    let width = g
        .plot_width
        .unwrap_or(g.width - CARD_PADDING)
        .max(20.0)
        .round();
    let number = |s: &str| s.trim().parse().unwrap_or(f64::NAN);
    let points: Vec<(f64, f64)> = match src.history.get(&entity.entity_id) {
        Some(h) => h.iter().map(|(t, s)| (*t, number(s))).collect(),
        // Until the history arrives: the current state, as if it had not changed.
        None => {
            let st = src.store.get(&entity.entity_id);
            st.map(|s| (start, number(&s.state))).into_iter().collect()
        }
    };
    let by_width = if *detail { f64::from(width) / 5.0 } else { 0.0 };
    let max_points = by_width.max(10.0).max(f64::from(*hours));
    let size = (f64::from(width), f64::from(TREND_HEIGHT));
    let (line, area) =
        chart::trend(&points, start, src.now, max_points, !detail, size).unwrap_or_default();
    if f.line == line.as_str() && f.graph_width == width {
        return;
    }
    f.line = line.into();
    f.area = area.into();
    f.graph_width = width;
    features.set_row_data(*index, f);
}

/// Height of the hours or days below a forecast.
const FORECAST_LABELS: f32 = 12.0;

/// Redraw a tile's forecast.
fn fill_forecast(g: &GraphRef, src: &Sources<'_>) {
    let GraphSpec::Forecast {
        entity,
        tile,
        features,
        index,
    } = &g.spec
    else {
        return;
    };
    let Some(mut f) = features.row_data(*index) else {
        return;
    };
    let width = g
        .plot_width
        .unwrap_or(g.width - CARD_PADDING)
        .max(20.0)
        .round();
    let height = TREND_HEIGHT - if tile.labels { FORECAST_LABELS } else { 0.0 };
    let key = (entity.entity_id.clone(), tile.wanted);
    let drawn = match (src.forecasts.get(&key), src.store.get(&entity.entity_id)) {
        (Some((got, items)), Some(st)) => {
            let zone = (
                src.locale,
                &hada_core::timefmt::local_offset as &dyn Fn(f64) -> i64,
            );
            hada_core::forecast_tile::draw(tile, *got, items, st, src.now, height, zone)
        }
        _ => Default::default(),
    };
    let mut plot = ForecastPlot {
        height,
        slots: drawn.slots as i32,
        temperature: tile.shown == Shown::Temperature,
        ..ForecastPlot::default()
    };
    if !drawn.line.is_empty() {
        let size = (f64::from(width), f64::from(height));
        let (line, area) = chart::smooth_path(&drawn.line, drawn.start, drawn.end, size);
        (f.line, f.area) = (line.into(), area.into());
    } else {
        (f.line, f.area) = Default::default();
    }
    let color = crate::build_ui::color;
    plot.bands = model(drawn.bands.iter().map(|c| color(*c)));
    plot.bars = model(drawn.bars.iter().map(|b| ForecastBar {
        x: b.x,
        top: b.top,
        bottom: b.bottom,
        high: color(b.high),
        low: color(b.low),
        dot: b.dot,
    }));
    plot.labels = model(drawn.labels.iter().map(|(x, text)| ForecastLabel {
        x: *x,
        text: text.as_str().into(),
    }));
    f.forecast = plot;
    f.graph_width = width;
    features.set_row_data(*index, f);
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.collect::<Vec<_>>()))
}

/// Rewrite a graph card's plots, timelines and axes.
pub fn fill(leaf: &mut LeafCard, g: &GraphRef, src: &Sources<'_>) {
    if matches!(g.spec, GraphSpec::Trend { .. }) {
        return fill_trend(g, src);
    }
    if matches!(g.spec, GraphSpec::Forecast { .. }) {
        return fill_forecast(g, src);
    }
    let now = src.now;
    let compact = matches!(g.spec, GraphSpec::Sensor { .. });
    let (start, history) = match &g.spec {
        GraphSpec::History { hours, .. } | GraphSpec::Sensor { hours, .. } => {
            (now - f64::from(*hours) * 3600.0, true)
        }
        GraphSpec::Statistics { days, .. } => (now - f64::from(*days) * 86_400.0, false),
        GraphSpec::Trend { .. } | GraphSpec::Forecast { .. } => return,
    };
    let mut numeric: Vec<Numeric> = Vec::new();
    let mut timelines: Vec<GraphTimeline> = Vec::new();
    let mut state_lines: Vec<StateLine<'_>> = Vec::new();

    for e in g.spec.entities() {
        let st = src.store.get(&e.entity_id);
        let name = display_name(e, st);
        let unit = st.and_then(|s| s.unit()).map(str::to_string);
        match &g.spec {
            GraphSpec::History { .. } | GraphSpec::Sensor { .. } => {
                // Until the history arrives: the current state since it changed.
                let states: Cow<'_, [(f64, String)]> = match src.history.get(&e.entity_id) {
                    Some(h) => Cow::Borrowed(h),
                    None => st
                        .map(|s| vec![(s.last_changed.max(start), s.state.clone())])
                        .unwrap_or_default()
                        .into(),
                };
                if states.is_empty() {
                    continue;
                }
                // Histories can hold tens of thousands of states: read each once.
                let numbers: Vec<Option<f64>> =
                    states.iter().map(|(_, s)| s.trim().parse().ok()).collect();
                let any_number = numbers.iter().any(Option::is_some);
                let all_numbers = || {
                    let mut both = states.iter().zip(&numbers);
                    both.all(|((_, s), n)| n.is_some() || is_missing(s))
                };
                if any_number && (unit.is_some() || all_numbers()) {
                    let points = states
                        .iter()
                        .zip(&numbers)
                        .map(|((t, _), n)| (*t, n.unwrap_or(f64::NAN)))
                        .collect();
                    let value = st
                        .map(|s| domain::format_state_tr(&e.entity_id, s, now, src.translations))
                        .unwrap_or_default();
                    numeric.push(Numeric {
                        name,
                        unit,
                        points,
                        value,
                    });
                } else if !compact {
                    state_lines.push(StateLine {
                        name,
                        entity: e,
                        states,
                    });
                }
            }
            GraphSpec::Trend { .. } | GraphSpec::Forecast { .. } => {}
            GraphSpec::Statistics {
                days, period, stat, ..
            } => {
                let points: Vec<(f64, f64)> = src
                    .statistics
                    .get(&(*days, period.clone()))
                    .and_then(|m| m.get(&*e.entity_id))
                    .map(|ps| {
                        ps.iter()
                            .map(|p| (p.start, p.get(stat).unwrap_or(f64::NAN)))
                            .collect()
                    })
                    .unwrap_or_default();
                if points.is_empty() {
                    continue;
                }
                numeric.push(Numeric {
                    name,
                    unit,
                    points,
                    // As in HA: only a history says the current value.
                    value: String::new(),
                });
            }
        }
    }

    // One plot per unit, in the order the units first appear.
    let mut groups: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    for (i, n) in numeric.iter().enumerate() {
        match groups.iter_mut().find(|(u, _)| *u == n.unit) {
            Some((_, v)) => v.push(i),
            None => groups.push((n.unit.clone(), vec![i])),
        }
    }
    // Bars: of which period, and on each other?
    let bars = match &g.spec {
        GraphSpec::Statistics { period, chart, .. } => match chart {
            StatisticsChart::Line => None,
            StatisticsChart::Bar => Some((period.as_str(), false)),
            StatisticsChart::BarStack => Some((period.as_str(), true)),
        },
        _ => None,
    };
    let series = |members: &[usize]| -> Vec<&[(f64, f64)]> {
        members.iter().map(|&i| &*numeric[i].points).collect()
    };
    let y_axes: Vec<Axis> = groups
        .iter()
        .map(|(_, members)| {
            let (lo, hi) = members
                .iter()
                .flat_map(|&i| numeric[i].points.iter().map(|p| p.1))
                .filter(|v| v.is_finite())
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                });
            if compact {
                // Lowest and highest value, with the unit (the card has no axis title).
                let mut a = chart::tight_axis(lo, hi);
                if let Some(u) = &numeric[members[0]].unit {
                    for t in &mut a.ticks {
                        t.label = format!("{} {u}", t.label);
                    }
                }
                a
            } else if let Some((_, stacked)) = bars {
                let (lo, hi) = if stacked {
                    chart::stacked_range(&series(members))
                } else {
                    (lo, hi)
                };
                chart::bar_axis(lo, hi, chart::y_ticks_for(PLOT_HEIGHT))
            } else {
                chart::value_axis(lo, hi, chart::y_ticks_for(PLOT_HEIGHT))
            }
        })
        .collect();
    // The y labels' column: as wide as the widest label of any plot, so plots
    // and timelines line up.
    let chars = y_axes.iter().map(Axis::label_chars).max().unwrap_or(0);
    let gutter = if chars > 0 {
        chars as f32 * chart::CHAR_WIDTH + 10.0
    } else {
        0.0
    };
    let plot_width = g
        .plot_width
        .unwrap_or(g.width - CARD_PADDING - gutter)
        .max(60.0)
        .round();
    let plot_height = if compact { SPARK_HEIGHT } else { PLOT_HEIGHT };
    let size = (f64::from(plot_width), f64::from(plot_height));
    let offset = |t: f64| timefmt::local_offset(t);
    let (start, x) = match bars {
        Some((period, _)) if !numeric.is_empty() => {
            // As in HA: from the first period that has a value.
            let points = numeric.iter().flat_map(|n| n.points.iter());
            let mut starts: Vec<f64> = points.map(|p| p.0).collect();
            starts.sort_by(f64::total_cmp);
            starts.dedup();
            let x = chart::bar_time_axis(&starts, period, plot_width, src.locale, &offset);
            (starts[0], x)
        }
        _ => (
            start,
            chart::time_axis(start, now, plot_width, src.locale, &offset),
        ),
    };

    let mut plots = Vec::new();
    let mut legend = Vec::new();
    for ((unit, members), y) in groups.iter().zip(&y_axes) {
        let paths = match bars {
            Some((period, stacked)) => {
                chart::bar_paths(&series(members), &x, y, period, stacked, size)
            }
            None => members
                .iter()
                .map(|&i| chart::line_path(&numeric[i].points, &x, y, history, size))
                .collect(),
        };
        let lines: Vec<GraphLine> = members
            .iter()
            .zip(paths)
            .map(|(&i, path)| {
                let n = &numeric[i];
                let c = color(PALETTE[legend.len() % PALETTE.len()]);
                let fill = if bars.is_some() {
                    c.with_alpha(0.5)
                } else {
                    Color::default()
                };
                legend.push(GraphLegend {
                    color: c,
                    fill: if bars.is_some() { fill } else { c },
                    name: n.name.as_str().into(),
                    value: n.value.as_str().into(),
                });
                GraphLine {
                    commands: path.into(),
                    color: c,
                    fill,
                }
            })
            .collect();
        // Without a unit the axis is named after what it shows.
        let title = unit
            .clone()
            .unwrap_or_else(|| numeric[members[0]].name.clone());
        plots.push(GraphPlot {
            y_title: title.into(),
            y_ticks: ticks(y),
            lines: ModelRc::new(VecModel::from(lines)),
        });
    }
    for StateLine {
        name,
        entity: e,
        states,
    } in state_lines
    {
        // States as Home Assistant words them (device class from the current state).
        let mut probe = EntityState::new("");
        if let Some(cur) = src.store.get(&e.entity_id) {
            probe.attributes = cur.attributes.clone();
        }
        let mut words: HashMap<String, SharedString> = HashMap::new();
        let segments: Vec<GraphSegment> = chart::timeline(&states, &x)
            .into_iter()
            .map(|s| GraphSegment {
                x0: s.x0,
                x1: s.x1,
                color: tone_color(s.tone),
                label: match words.get(&s.state) {
                    Some(word) => word.clone(),
                    None => {
                        probe.state.clone_from(&s.state);
                        let word = domain::state_word(&e.entity_id, &probe, src.translations);
                        words.entry(s.state).or_insert(word.into()).clone()
                    }
                },
            })
            .collect();
        timelines.push(GraphTimeline {
            name: name.into(),
            segments: ModelRc::new(VecModel::from(segments)),
        });
    }

    let empty = plots.is_empty() && timelines.is_empty();
    leaf.min = gutter;
    leaf.max = plot_width;
    leaf.x_ticks = if empty { ModelRc::default() } else { ticks(&x) };
    if compact {
        // The value above says what it is; no title, no "loading" text.
        leaf.plots = ModelRc::new(VecModel::from(plots));
        leaf.timelines = ModelRc::default();
        return;
    }
    leaf.x_title = if empty {
        "".into()
    } else {
        chart::time_title(start, now, src.locale, &offset).into()
    };
    leaf.plots = ModelRc::new(VecModel::from(plots));
    let chars = legend.iter().map(|i| {
        let value = i.value.chars().count();
        i.name.chars().count() + if value > 0 { value + 1 } else { 0 }
    });
    let lines = chart::legend_lines(chars, gutter + plot_width);
    let mut legend = legend.into_iter();
    leaf.legend = model(lines.into_iter().map(|n| GraphLegendLine {
        items: model(legend.by_ref().take(n).collect::<Vec<_>>().into_iter()),
    }));
    leaf.timelines = ModelRc::new(VecModel::from(timelines));
    leaf.detail = if empty {
        src.locale.loading.into()
    } else {
        "".into()
    };
}

/// Add a live state to an entity's history (if it changed), dropping what is
/// older than `keep_from`.
pub fn append_state(h: &mut StateHistory, t: f64, state: &str, keep_from: f64) {
    if h.last().is_some_and(|(_, s)| s == state) {
        return;
    }
    let t = h.last().map_or(t, |(last, _)| t.max(*last));
    h.push((t, state.to_string()));
    // Keep the state in force at `keep_from` (the line starts with it).
    let first_kept = h.iter().rposition(|(t, _)| *t <= keep_from).unwrap_or(0);
    if first_kept > 0 {
        h.drain(..first_kept);
    }
}
