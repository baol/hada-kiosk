//! The `temperature-forecast` and `precipitation-forecast` features of a weather
//! tile: what to draw from a forecast. The rules are those of HA's frontend.

use crate::state::EntityState;
use crate::state_color::Rgb;
use crate::timefmt::{parse_rfc3339, Locale, WallClock};
use crate::weather::{ForecastItem, ForecastType};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shown {
    Temperature,
    /// The amount of rain, or its probability.
    Precipitation {
        probability: bool,
    },
}

/// The feature as configured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForecastTile {
    pub shown: Shown,
    /// `forecast_type`; `None`: the first one the entity has.
    pub wanted: Option<ForecastType>,
    pub days: u32,
    pub hours: u32,
    pub color: Option<Rgb>,
    pub labels: bool,
}

/// Colours of a line of temperatures.
const BANDS: u32 = 8;

/// A bar of a day or hour, in a plot `height` px high.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    /// Its centre, as a fraction of the width.
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
    /// Colours at its top and bottom.
    pub high: Rgb,
    pub low: Rgb,
    /// Nothing to show there: a dot at the bottom.
    pub dot: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub bars: Vec<Bar>,
    /// How many bars would fill the width.
    pub slots: u32,
    /// Hourly temperatures: `(time, value)` of a line from `start` to `end`.
    pub line: Vec<(f64, f64)>,
    pub start: f64,
    pub end: f64,
    /// The line's colours, in bands of the same height from the top.
    pub bands: Vec<Rgb>,
    /// Below the plot: the position as a fraction of the width, and the text.
    pub labels: Vec<(f32, String)>,
}

/// Room above and below the bars.
const PADDING: f32 = 4.0;
const HOUR: f64 = 3600.0;

/// HA's colours of -6 °C to 42 °C, one per degree.
const PALETTE: [u32; 49] = [
    0x249df2, 0x239dec, 0x239fec, 0x23a3eb, 0x23a6eb, 0x23a9e9, 0x22abe6, 0x22aee4, 0x22b1e0,
    0x21b1dd, 0x23b6da, 0x28b8d6, 0x2abdd3, 0x2fbfcf, 0x34c4cc, 0x36c6c9, 0x43c9c0, 0x59c9b3,
    0x6fc9a3, 0x82c992, 0x98c985, 0xa8c977, 0xb9c762, 0xc7c74d, 0xd1be31, 0xdbb921, 0xe6ba22,
    0xecc123, 0xecba23, 0xeeb424, 0xecaa23, 0xeca023, 0xec9723, 0xec8f23, 0xec8523, 0xec7c23,
    0xee7f24, 0xe67122, 0xdf6321, 0xdf5b21, 0xdd5421, 0xdb4c21, 0xdb4121, 0xdb3721, 0xd62f20,
    0xcc301f, 0xc22a1d, 0xca2d1e, 0xc82c1d,
];

fn temperature_color(celsius: f64) -> Rgb {
    let at = (celsius + 6.0).clamp(0.0, (PALETTE.len() - 1) as f64);
    let rgb = |i: usize| PALETTE[i].to_be_bytes();
    let (a, b) = (
        rgb(at as usize),
        rgb((at as usize + 1).min(PALETTE.len() - 1)),
    );
    let mix = |i: usize| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * at.fract()).round() as u8;
    [mix(1), mix(2), mix(3)]
}

/// Lay out a forecast of type `got`, `now` in Unix seconds. `height`: of the
/// plot, in px. `offset`: the time zone's, in seconds, at a time.
pub fn draw(
    tile: &ForecastTile,
    got: ForecastType,
    items: &[ForecastItem],
    st: &EntityState,
    now: f64,
    height: f32,
    (loc, offset): (&Locale, &dyn Fn(f64) -> i64),
) -> Drawing {
    let hourly = got == ForecastType::Hourly;
    let items: Vec<(f64, &ForecastItem)> = items
        .iter()
        .filter_map(|i| Some((parse_rfc3339(&i.datetime)?, i)))
        .collect();
    let mut out = match (tile.shown, hourly) {
        (Shown::Temperature, true) => temperature_line(tile, &items, st, now),
        (Shown::Temperature, false) => temperature_bars(tile, got, &items, st, height),
        (Shown::Precipitation { probability }, _) => {
            precipitation(tile, got, &items, st, now, height, probability)
        }
    };
    if !tile.labels || (out.bars.is_empty() && out.line.is_empty()) {
        return out;
    }
    let clock = |t: f64| WallClock::from_unix(t, offset(t));
    let hour = |t: f64| format!("{:02}", clock(t).hour);
    let step = (f64::from(tile.hours) / 4.0).round().max(1.0) as usize;
    if !out.line.is_empty() {
        let times: Vec<f64> = (0..=tile.hours as usize)
            .step_by(step)
            .map(|h| now + h as f64 * HOUR)
            .take_while(|t| *t <= out.end)
            .collect();
        let last = times.len().saturating_sub(1).max(1) as f32;
        let at = |(i, t): (usize, &f64)| (i as f32 / last, hour(*t));
        out.labels = times.iter().enumerate().map(at).collect();
    } else if hourly {
        out.labels = (0..out.slots)
            .step_by(step)
            .map(|i| {
                (
                    center(i as usize, out.slots),
                    hour(out.start + f64::from(i) * HOUR),
                )
            })
            .collect();
    } else {
        let per_day = per_day(got);
        let days = out.slots.div_ceil(per_day);
        out.labels = day_times(tile, &items, out.slots)
            .step_by(per_day as usize)
            .enumerate()
            .map(|(i, t)| {
                let name = loc.weekday_short(&clock(t));
                let first = name.chars().take(1).flat_map(char::to_uppercase);
                (center(i, days), first.collect())
            })
            .collect();
    }
    out
}

fn per_day(got: ForecastType) -> u32 {
    1 + u32::from(got == ForecastType::TwiceDaily)
}

fn center(i: usize, slots: u32) -> f32 {
    (i as f32 + 0.5) / slots.max(1) as f32
}

/// High and low of a day; without both it is not shown.
fn high_low(i: &ForecastItem) -> Option<(f64, f64)> {
    i.temperature.zip(i.templow)
}

/// The times of the days drawn.
fn day_times<'a>(
    tile: &'a ForecastTile,
    items: &'a [(f64, &ForecastItem)],
    slots: u32,
) -> impl Iterator<Item = f64> + 'a {
    items
        .iter()
        .filter(|(_, i)| tile.shown != Shown::Temperature || high_low(i).is_some())
        .take(slots as usize)
        .map(|(t, _)| *t)
}

fn to_celsius(st: &EntityState) -> impl Fn(f64) -> f64 {
    let fahrenheit = st.attr_str("temperature_unit") == Some("°F");
    move |t| if fahrenheit { (t - 32.0) / 1.8 } else { t }
}

fn temperature_bars(
    tile: &ForecastTile,
    got: ForecastType,
    items: &[(f64, &ForecastItem)],
    st: &EntityState,
    height: f32,
) -> Drawing {
    let days: Vec<(f64, f64)> = items
        .iter()
        .filter_map(|(_, i)| high_low(i))
        .take((tile.days * per_day(got)) as usize)
        .collect();
    let mut min = days.iter().map(|d| d.1).fold(f64::INFINITY, f64::min);
    let mut max = days.iter().map(|d| d.0).fold(f64::NEG_INFINITY, f64::max);
    if min >= max {
        (min, max) = (min - 1.0, max + 1.0);
    }
    let room = height - 2.0 * PADDING;
    let y = |v: f64| PADDING + room - ((v - min) / (max - min)) as f32 * room;
    let celsius = to_celsius(st);
    let slots = days.len() as u32;
    let bar = |(i, (high, low)): (usize, &(f64, f64))| {
        // Cool days are nearly of one colour, warm ones go through more.
        let (h, l) = (celsius(*high), celsius(*low));
        let mid = (h + l) / 2.0;
        let spread = (0.025 * mid - 0.15).clamp(0.05, 1.0);
        let color = |t: f64| {
            tile.color
                .unwrap_or_else(|| temperature_color(mid + spread * (t - mid)))
        };
        Bar {
            x: center(i, slots),
            top: y(*high),
            bottom: y(*low).max(y(*high) + 1.0),
            high: color(h),
            low: color(l),
            dot: false,
        }
    };
    Drawing {
        bars: days.iter().enumerate().map(bar).collect(),
        slots,
        ..Drawing::default()
    }
}

fn temperature_line(
    tile: &ForecastTile,
    items: &[(f64, &ForecastItem)],
    st: &EntityState,
    now: f64,
) -> Drawing {
    let end = ((now + f64::from(tile.hours) * HOUR) / HOUR).floor() * HOUR;
    let current = st.attr_f64("temperature").map(|t| (now, t));
    let coming = items
        .iter()
        .filter(|(t, _)| (now..=end).contains(t))
        .filter_map(|(t, i)| Some((*t, i.temperature?)));
    let line: Vec<(f64, f64)> = current.into_iter().chain(coming).collect();
    let mut bands = Vec::new();
    if let (false, Some((lo, hi))) = (line.is_empty(), crate::chart::line_range(&line)) {
        let celsius = to_celsius(st);
        bands = match tile.color {
            Some(c) => vec![c],
            None => (0..BANDS)
                .map(|i| hi - (f64::from(i) + 0.5) / f64::from(BANDS) * (hi - lo))
                .map(|t| temperature_color(celsius(t)))
                .collect(),
        };
    }
    Drawing {
        line,
        start: now,
        end,
        bands,
        ..Drawing::default()
    }
}

fn precipitation(
    tile: &ForecastTile,
    got: ForecastType,
    items: &[(f64, &ForecastItem)],
    st: &EntityState,
    now: f64,
    height: f32,
    probability: bool,
) -> Drawing {
    let value = |i: &ForecastItem| match probability {
        true => i.precipitation_probability,
        false => i.precipitation,
    };
    let hourly = got == ForecastType::Hourly;
    let start = (now / HOUR).ceil() * HOUR;
    let (slots, values): (u32, Vec<(f32, f64)>) = if hourly {
        let range = f64::from(tile.hours) * HOUR;
        let half = 0.5 / tile.hours.max(1) as f32;
        let at = |t: f64| ((t - start) / range) as f32 + half;
        let within = items
            .iter()
            .filter(|(t, _)| (start..start + range).contains(t));
        let values = within.map(|(t, i)| (at(*t), value(i).unwrap_or(0.0)));
        (tile.hours, values.collect())
    } else {
        let slots = items.len().min((tile.days * per_day(got)) as usize);
        let values = items[..slots].iter().enumerate();
        let values = values.map(|(n, (_, i))| (center(n, slots as u32), value(i).unwrap_or(0.0)));
        (slots as u32, values.collect())
    };
    // A full bar: this much rain, or the most there is.
    let inches = st.attr_str("precipitation_unit") == Some("in");
    let full = match (probability, got, inches) {
        (true, ..) => 100.0,
        (_, ForecastType::Hourly, false) => 2.5,
        (_, ForecastType::Hourly, true) => 0.1,
        (_, ForecastType::TwiceDaily, false) => 6.0,
        (_, ForecastType::TwiceDaily, true) => 0.25,
        (_, ForecastType::Daily, false) => 10.0,
        (_, ForecastType::Daily, true) => 0.4,
    };
    let full = values.iter().map(|v| v.1).fold(full, f64::max);
    let bottom = if hourly { height } else { height - PADDING };
    let color = tile.color.unwrap_or(crate::state_color::RAIN);
    let bar = |&(x, v): &(f32, f64)| Bar {
        x,
        top: bottom - ((v / full) as f32 * (bottom - PADDING)).max(1.0),
        bottom,
        high: color,
        low: color,
        dot: v <= 0.0,
    };
    Drawing {
        bars: values.iter().map(bar).collect(),
        slots,
        start,
        ..Drawing::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timefmt::LOCALE_IT;
    use crate::weather::parse_forecast;
    use serde_json::json;

    fn tile(shown: Shown) -> ForecastTile {
        ForecastTile {
            shown,
            wanted: None,
            days: 7,
            hours: 24,
            color: None,
            labels: true,
        }
    }

    fn drawn(t: &ForecastTile, got: ForecastType, items: &serde_json::Value, now: &str) -> Drawing {
        let st = EntityState::new("sunny").with_attr("temperature", json!(9.0));
        let now = parse_rfc3339(now).unwrap();
        draw(
            t,
            got,
            &parse_forecast(items),
            &st,
            now,
            38.0,
            (&LOCALE_IT, &|_| 0),
        )
    }

    #[test]
    fn daily_temperatures_are_bars_from_low_to_high() {
        let days = json!([
            { "datetime": "2026-11-09T12:00:00Z", "temperature": 20, "templow": 10 },
            { "datetime": "2026-11-10T12:00:00Z", "temperature": 15, "templow": 0 },
            { "datetime": "2026-11-11T12:00:00Z", "temperature": 15 }
        ]);
        let mut t = tile(Shown::Temperature);
        let d = drawn(&t, ForecastType::Daily, &days, "2026-11-09T08:00:00Z");
        let at: Vec<_> = d.bars.iter().map(|b| (b.x, b.top, b.bottom)).collect();
        assert_eq!(
            at,
            [(0.25, 4.0, 19.0), (0.75, 11.5, 34.0)],
            "no low: left out"
        );
        assert_ne!(d.bars[0].high, d.bars[0].low, "coloured by temperature");
        assert_eq!(d.labels, [(0.25, "L".to_string()), (0.75, "M".to_string())]);
        t.color = Some([1, 2, 3]);
        t.days = 1;
        t.labels = false;
        let d = drawn(&t, ForecastType::Daily, &days, "2026-11-09T08:00:00Z");
        assert_eq!(d.bars.len(), 1);
        assert_eq!((d.bars[0].high, d.bars[0].low), ([1, 2, 3], [1, 2, 3]));
        assert!(d.labels.is_empty());
    }

    #[test]
    fn hourly_temperatures_are_a_line_from_now() {
        let hours = json!([
            { "datetime": "2026-11-09T08:00:00Z", "temperature": 1 },
            { "datetime": "2026-11-09T09:00:00Z", "temperature": 10 },
            { "datetime": "2026-11-09T10:00:00Z", "temperature": 12 },
            { "datetime": "2026-11-09T13:00:00Z", "temperature": 30 }
        ]);
        let mut t = tile(Shown::Temperature);
        t.hours = 4;
        let d = drawn(&t, ForecastType::Hourly, &hours, "2026-11-09T08:30:00Z");
        let values: Vec<f64> = d.line.iter().map(|p| p.1).collect();
        assert_eq!(values, [9.0, 10.0, 12.0], "the current one first");
        assert_eq!(d.end - d.start, 3.5 * 3600.0, "to a full hour");
        let labels: Vec<&str> = d.labels.iter().map(|l| l.1.as_str()).collect();
        assert_eq!(labels, ["08", "09", "10", "11"]);
        assert!(d.bars.is_empty());
        assert_eq!(d.bands.len(), 8);
        assert_eq!(temperature_color(20.0), [0xe6, 0xba, 0x22]);
        assert_eq!(temperature_color(-40.0), [0x24, 0x9d, 0xf2]);
        assert_eq!(temperature_color(99.0), [0xc8, 0x2c, 0x1d]);
    }

    #[test]
    fn precipitation_bars_and_dots() {
        let days = json!([
            { "datetime": "2026-11-09T12:00:00Z", "precipitation": 5, "precipitation_probability": 100 },
            { "datetime": "2026-11-10T12:00:00Z", "precipitation": 0 }
        ]);
        let now = "2026-11-09T08:00:00Z";
        let amount = tile(Shown::Precipitation { probability: false });
        let d = drawn(&amount, ForecastType::Daily, &days, now);
        assert_eq!((d.bars[0].top, d.bars[0].bottom), (19.0, 34.0), "of 10 mm");
        assert!(!d.bars[0].dot && d.bars[1].dot);
        let probability = tile(Shown::Precipitation { probability: true });
        let d = drawn(&probability, ForecastType::Daily, &days, now);
        assert_eq!(d.bars[0].top, 4.0);
        // Hours: in the slot of their time.
        let hours = json!([
            { "datetime": "2026-11-09T08:00:00Z", "precipitation": 9 },
            { "datetime": "2026-11-09T11:00:00Z", "precipitation": 5 }
        ]);
        let mut hourly = amount.clone();
        hourly.hours = 4;
        let d = drawn(
            &hourly,
            ForecastType::Hourly,
            &hours,
            "2026-11-09T08:30:00Z",
        );
        assert_eq!((d.slots, d.bars.len()), (4, 1));
        assert_eq!(
            (d.bars[0].x, d.bars[0].top, d.bars[0].bottom),
            (0.625, 4.0, 38.0)
        );
    }
}
