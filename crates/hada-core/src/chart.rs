//! Graphs of history and long-term statistics: axis ticks with readable labels
//! and the line paths, worked out for the size the graph is drawn at.
//!
//! Lines are SVG path commands in a box the size of the plot area in px (y
//! grows downwards), as the UI draws paths at their own aspect ratio. Ticks carry their position as a
//! fraction of the axis, so the UI only places them.

use crate::timefmt::{Locale, WallClock};

/// Vertical room one y label needs (font size plus a gap), in logical px.
pub const Y_LABEL_PITCH: f32 = 26.0;
/// Width of one character of a tick label, and the gap between two labels.
pub const CHAR_WIDTH: f32 = 7.0;
pub const LABEL_GAP: f32 = 16.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    /// Position along the axis: 0 = left / bottom, 1 = right / top.
    pub pos: f32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub lo: f64,
    pub hi: f64,
    pub ticks: Vec<Tick>,
}

impl Axis {
    /// Characters of the longest label.
    pub fn label_chars(&self) -> usize {
        self.ticks
            .iter()
            .map(|t| t.label.chars().count())
            .max()
            .unwrap_or(0)
    }
}

/// Width of a legend's item without its text, and the space between two items,
/// as in the UI.
const LEGEND_MARK: f32 = 20.0;
const LEGEND_GAP: f32 = 12.0;
/// Widest legend item: longer names are cut, as in HA.
pub const LEGEND_ITEM: f32 = 260.0;

/// How many items stand on each line of a legend `width` px wide, given the
/// characters of each item (name and value).
pub fn legend_lines(chars: impl IntoIterator<Item = usize>, width: f32) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut used = 0.0;
    for n in chars {
        let item = (LEGEND_MARK + n as f32 * CHAR_WIDTH).min(LEGEND_ITEM);
        match lines.last_mut() {
            Some(line) if used + LEGEND_GAP + item <= width => {
                *line += 1;
                used += LEGEND_GAP + item;
            }
            _ => {
                lines.push(1);
                used = item;
            }
        }
    }
    lines
}

/// A value axis covering `min..=max` with round steps (1, 2 or 5 × 10ⁿ) and at
/// most `max_ticks` ticks, all labelled with as many decimals as the step needs.
pub fn value_axis(min: f64, max: f64, max_ticks: usize) -> Axis {
    let max_ticks = max_ticks.max(2);
    let (mut min, mut max) = if min.is_finite() && max.is_finite() && min <= max {
        (min, max)
    } else {
        (0.0, 1.0)
    };
    if max - min < 1e-9 {
        // A flat line: centre it in a small range around the value.
        let pad = if min.abs() > 1e-9 {
            min.abs() * 0.1
        } else {
            1.0
        };
        min -= pad;
        max += pad;
    }
    let raw = (max - min) / (max_ticks - 1) as f64;
    let mut exp = raw.log10().floor() as i32;
    let mut step;
    let mut lo;
    let mut hi;
    let mut i = 0;
    loop {
        let mag = 10f64.powi(exp);
        step = [1.0, 2.0, 5.0, 10.0][i] * mag;
        lo = (min / step).floor() * step;
        hi = (max / step).ceil() * step;
        if (((hi - lo) / step).round() as usize) < max_ticks {
            break;
        }
        i += 1;
        if i == 4 {
            i = 0;
            exp += 1;
        }
    }
    let decimals = if step >= 1.0 {
        0
    } else {
        (-step.log10().floor()) as usize
    };
    let n = ((hi - lo) / step).round() as usize;
    let ticks = (0..=n)
        .map(|k| {
            let v = lo + k as f64 * step;
            Tick {
                pos: (k as f64 / n.max(1) as f64) as f32,
                label: number(v, decimals),
            }
        })
        .collect();
    Axis { lo, hi, ticks }
}

/// A value axis for bars: as [`value_axis`], and always with 0, where bars stand.
pub fn bar_axis(min: f64, max: f64, max_ticks: usize) -> Axis {
    let (min, max) = (min.min(0.0), max.max(0.0));
    let max = if max - min < 1e-9 { 1.0 } else { max };
    value_axis(min, max, max_ticks)
}

/// A compact value axis: two ticks, at exactly the lowest and highest value,
/// with enough decimals to tell them apart (the sensor card's small graph).
pub fn tight_axis(min: f64, max: f64) -> Axis {
    let (mut lo, mut hi) = if min.is_finite() && max.is_finite() && min <= max {
        (min, max)
    } else {
        (0.0, 1.0)
    };
    if hi - lo < 1e-9 {
        let pad = if lo.abs() > 1e-9 {
            lo.abs() * 0.05
        } else {
            0.5
        };
        lo -= pad;
        hi += pad;
    }
    let decimals = (-((hi - lo) / 10.0).log10()).ceil().clamp(0.0, 3.0) as usize;
    Axis {
        lo,
        hi,
        ticks: vec![
            Tick {
                pos: 0.0,
                label: number(lo, decimals),
            },
            Tick {
                pos: 1.0,
                label: number(hi, decimals),
            },
        ],
    }
}

/// `v` with `decimals` decimals, never "-0".
pub fn number(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if s.trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

/// How many y ticks fit a plot `height` px tall.
pub fn y_ticks_for(height: f32) -> usize {
    ((height / Y_LABEL_PITCH).floor() as usize + 1).clamp(2, 8)
}

/// Tick steps for time axes, in seconds.
const TIME_STEPS: [i64; 17] = [
    300,
    600,
    900,
    1800,
    3600,
    2 * 3600,
    3 * 3600,
    6 * 3600,
    12 * 3600,
    86_400,
    2 * 86_400,
    7 * 86_400,
    14 * 86_400,
    30 * 86_400,
    91 * 86_400,
    182 * 86_400,
    365 * 86_400,
];

/// A time axis from `start` to `end` (Unix seconds) for a plot `width` px wide.
/// Ticks sit on round local times (every 3 h, every day at midnight, every
/// Monday…), as many as fit without their labels touching. Labels are the time
/// of day ("15:00"), or the date ("5 dic") at midnight and for steps of a day or
/// more. `offset` gives the UTC offset (seconds) at a time.
pub fn time_axis(
    start: f64,
    end: f64,
    width: f32,
    locale: &Locale,
    offset: &dyn Fn(f64) -> i64,
) -> Axis {
    let end = if end > start { end } else { start + 3600.0 };
    let span = end - start;
    // Widest label: a time ("00:00") or a short date ("28 nov").
    let date_chars = 6.0;
    let slot = date_chars * CHAR_WIDTH + LABEL_GAP;
    let max_ticks = ((width / slot).floor() as usize).max(2);
    let step = TIME_STEPS
        .iter()
        .copied()
        .find(|s| span / *s as f64 <= max_ticks as f64)
        .unwrap_or(*TIME_STEPS.last().unwrap_or(&86_400));
    let mut ticks = Vec::new();
    let off0 = offset(start);
    let local_start = start.floor() as i64 + off0;
    // First tick: the first multiple of the step (in local time) at or after start.
    let first_local = if step >= 7 * 86_400 {
        // Whole days, from a Monday (day 0 of the epoch was a Thursday).
        let day = local_start.div_euclid(86_400) + i64::from(local_start.rem_euclid(86_400) != 0);
        let days_step = step / 86_400;
        let from_monday = (day - 4).rem_euclid(days_step);
        let day = if from_monday == 0 {
            day
        } else {
            day + days_step - from_monday
        };
        day * 86_400
    } else {
        local_start.div_euclid(step) * step
            + if local_start.rem_euclid(step) != 0 {
                step
            } else {
                0
            }
    };
    let mut local = first_local;
    loop {
        // Back to Unix time with the offset at that moment (DST changes in range).
        let guess = (local - off0) as f64;
        let t = (local - offset(guess)) as f64;
        if t > end + 1.0 {
            break;
        }
        let wc = WallClock::from_unix(t, offset(t));
        let midnight = wc.hour == 0 && wc.minute == 0;
        let label = if step >= 86_400 || midnight {
            short_date(locale, &wc)
        } else {
            wc.time_label()
        };
        if t >= start - 1.0 {
            ticks.push(Tick {
                pos: ((t - start) / span) as f32,
                label,
            });
        }
        local += step;
        if ticks.len() > 64 {
            break;
        }
    }
    Axis {
        lo: start,
        hi: end,
        ticks,
    }
}

/// Seconds of a statistics `period` (a month: 30 days).
fn period_seconds(period: &str) -> f64 {
    match period {
        "5minute" => 300.0,
        "hour" => 3600.0,
        "week" => 7.0 * 86_400.0,
        "month" => 30.0 * 86_400.0,
        _ => 86_400.0,
    }
}

/// From a period's start to the middle of its bars. As in HA: bars of a day or
/// more stand at its start, where the date is; shorter ones in its middle.
fn bar_shift(period: &str) -> f64 {
    match period {
        "5minute" | "hour" => period_seconds(period) / 2.0,
        _ => 0.0,
    }
}

/// The time axis of a bar graph, with room for the bars of every period that
/// starts at one of `starts` (oldest first). Periods of a day or more are
/// labelled under their bars, as many as fit; shorter ones as in [`time_axis`].
pub fn bar_time_axis(
    starts: &[f64],
    period: &str,
    width: f32,
    locale: &Locale,
    offset: &dyn Fn(f64) -> i64,
) -> Axis {
    let half = period_seconds(period) / 2.0;
    let first = starts.first().copied().unwrap_or(0.0);
    let last = starts.last().copied().unwrap_or(first);
    let shift = bar_shift(period);
    let (lo, hi) = (first + shift - half, last + shift + half);
    if shift > 0.0 {
        return time_axis(lo, hi, width, locale, offset);
    }
    let fits = ((width / (6.0 * CHAR_WIDTH + LABEL_GAP)).floor() as usize).max(1);
    let ticks = starts
        .iter()
        .step_by(starts.len().div_ceil(fits).max(1))
        .map(|&t| {
            let day = WallClock::from_unix(t, offset(t));
            Tick {
                pos: ((t - lo) / (hi - lo)) as f32,
                label: if period == "month" {
                    locale.months_short[(day.month.clamp(1, 12) - 1) as usize].to_string()
                } else {
                    short_date(locale, &day)
                },
            }
        })
        .collect();
    Axis { lo, hi, ticks }
}

/// Bars of one time on each other: those above 0 upwards, those below downwards.
#[derive(Default)]
struct Stacks(std::collections::HashMap<u64, (f64, f64)>);

impl Stacks {
    /// Adds `v` at time `t`; returns where its bar starts and ends.
    fn add(&mut self, t: f64, v: f64) -> (f64, f64) {
        let (below, above) = self.0.entry(t.to_bits()).or_default();
        let side = if v < 0.0 { below } else { above };
        let from = *side;
        *side += v;
        (from, *side)
    }
}

/// The lowest and highest end of stacked bars.
pub fn stacked_range(series: &[&[(f64, f64)]]) -> (f64, f64) {
    let mut stacks = Stacks::default();
    let points = series.iter().flat_map(|s| s.iter());
    points
        .filter(|p| p.1.is_finite())
        .map(|&(t, v)| stacks.add(t, v).1)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        })
}

/// Line width of a bar's outline (px), drawn inside the bar.
pub const BAR_STROKE: f64 = 1.5;

/// The bars of each series, as one SVG path per series in a box `size` (width,
/// height): those of a period side by side, or on each other if `stacked`. A
/// NaN value has no bar; 0 is a line on the axis.
pub fn bar_paths(
    series: &[&[(f64, f64)]],
    x: &Axis,
    y: &Axis,
    period: &str,
    stacked: bool,
    size: (f64, f64),
) -> Vec<String> {
    use std::fmt::Write;
    let (bw, bh) = size;
    let px = bw / (x.hi - x.lo);
    let sy = |v: f64| bh - ((v - y.lo) / (y.hi - y.lo) * bh).clamp(0.0, bh);
    // A fifth of the period stays free between its bars and the next ones.
    let group = period_seconds(period) * px * 0.8;
    let lanes = if stacked { 1 } else { series.len().max(1) };
    let lane = group / lanes as f64;
    // Bars too thin for a gap and an outline still show their colour.
    let gap = if lane > 4.0 { lane * 0.12 } else { 0.0 };
    let inset = (gap / 2.0 + BAR_STROKE / 2.0)
        .min(lane / 2.0 - 0.1)
        .max(0.0);
    let mut stacks = Stacks::default();
    series
        .iter()
        .enumerate()
        .map(|(i, points)| {
            let mut out = String::new();
            let column = if stacked { 0 } else { i };
            for &(t, v) in points.iter().filter(|p| p.1.is_finite()) {
                let middle = (t + bar_shift(period) - x.lo) * px;
                let left = middle - group / 2.0 + column as f64 * lane + inset;
                let right = left + lane - 2.0 * inset;
                let (from, to) = if stacked { stacks.add(t, v) } else { (0.0, v) };
                let (from, to) = (sy(from), sy(to));
                let height = (from - to).abs();
                if height <= BAR_STROKE {
                    let _ = write!(out, "M{left:.1} {from:.1} L{right:.1} {from:.1} ");
                    continue;
                }
                let end = to + (from - to).signum() * BAR_STROKE / 2.0;
                let r = if stacked { 0.0 } else { 4.0f64 }
                    .min((right - left) / 2.0)
                    .min((from - end).abs());
                let shoulder = end + (from - end).signum() * r;
                let (l, rr) = (left + r, right - r);
                let _ = write!(
                    out,
                    "M{left:.1} {from:.1} L{left:.1} {shoulder:.1} \
                     Q{left:.1} {end:.1} {l:.1} {end:.1} L{rr:.1} {end:.1} \
                     Q{right:.1} {end:.1} {right:.1} {shoulder:.1} \
                     L{right:.1} {from:.1} Z "
                );
            }
            out.trim_end().to_string()
        })
        .collect()
}

/// "5 dic" / "Dec 5"
pub fn short_date(locale: &Locale, w: &WallClock) -> String {
    let m = locale.months_short[(w.month.clamp(1, 12) - 1) as usize];
    if locale.dmy {
        format!("{} {}", w.day, m)
    } else {
        format!("{} {}", m, w.day)
    }
}

/// The x axis title: the dates the graph spans ("4 – 5 dic 2026", or one date).
pub fn time_title(start: f64, end: f64, locale: &Locale, offset: &dyn Fn(f64) -> i64) -> String {
    let a = WallClock::from_unix(start, offset(start));
    let b = WallClock::from_unix(end, offset(end));
    if a.same_day(&b) {
        locale.long_date(&a)
    } else {
        locale.range_label(&a, &b)
    }
}

/// SVG path of a series of `(time, value)` points on axes `x` and `y`. A NaN
/// value is a gap. `step`: hold each value until the next point (states), and
/// to the end of the axis after the last one; otherwise straight segments.
/// The path fills a box `size` (width, height) px.
pub fn line_path(
    points: &[(f64, f64)],
    x: &Axis,
    y: &Axis,
    step: bool,
    size: (f64, f64),
) -> String {
    let (bw, bh) = size;
    let sx = |t: f64| ((t - x.lo) / (x.hi - x.lo) * bw).clamp(0.0, bw);
    let sy = |v: f64| bh - ((v - y.lo) / (y.hi - y.lo) * bh).clamp(0.0, bh);
    let mut out = String::new();
    let mut pen = false;
    let mut last: Option<(f64, f64)> = None;
    let push = |out: &mut String, cmd: char, px: f64, py: f64| {
        use std::fmt::Write;
        let _ = write!(out, "{cmd}{px:.1} {py:.1} ");
    };
    for &(t, v) in reduce(points, x, bw).iter() {
        if !v.is_finite() {
            if step {
                if let Some((_, lv)) = last {
                    push(&mut out, 'L', sx(t), sy(lv));
                }
            }
            pen = false;
            last = None;
            continue;
        }
        let (px, py) = (sx(t), sy(v));
        if !pen {
            push(&mut out, 'M', px, py);
            pen = true;
        } else {
            if step {
                if let Some((_, lv)) = last {
                    push(&mut out, 'L', px, sy(lv));
                }
            }
            push(&mut out, 'L', px, py);
        }
        last = Some((t, v));
    }
    if step {
        if let Some((_, lv)) = last {
            push(&mut out, 'L', bw, sy(lv));
        }
    }
    out.trim_end().to_string()
}

/// The line of a tile's `trend-graph`, and the area under it: SVG paths in a
/// box `size` (width, height). As in HA: a smooth line through the lowest and
/// highest value (or the `mean`) of about `max_points` stretches of the time
/// from `start` to `now`, with a value that stayed the same for long held
/// instead of curving to the next one. `None` without a number.
pub fn trend(
    points: &[(f64, f64)],
    start: f64,
    now: f64,
    max_points: f64,
    mean: bool,
    size: (f64, f64),
) -> Option<(String, String)> {
    // The value in force at the start counts from there.
    let first = points.iter().rposition(|p| p.0 <= start).unwrap_or(0);
    // Each with whether the value is unknown (unavailable) after it.
    let mut known: Vec<(f64, f64, bool)> = Vec::new();
    for &(t, v) in &points[first..] {
        if v.is_finite() {
            known.push((t.clamp(start, now), v, false));
        } else if let Some(k) = known.last_mut() {
            k.2 = true;
        }
    }
    if known.is_empty() || now <= start {
        return None;
    }
    let line = sample(&known, start, now, max_points.floor().max(1.0), mean);
    Some(smooth_path(&line, start, now, size))
}

/// The points [`trend`] goes through.
fn sample(
    known: &[(f64, f64, bool)],
    start: f64,
    now: f64,
    max_points: f64,
    mean: bool,
) -> Vec<(f64, f64)> {
    let frame = ((now - start) / max_points).max(f64::MIN_POSITIVE);
    let width = now - known[0].0;
    let until = |i: usize| known.get(i + 1).map_or(now, |n| n.0);
    // Quiet after this one: much longer than the other readings are apart, and
    // a good part of the graph.
    let quiet = |i: usize| {
        let gap = until(i) - known[i].0;
        let others = known.len().saturating_sub(1) as f64;
        let mut apart = (width - gap) / others;
        if apart.is_nan() || apart <= 0.0 {
            apart = gap / 10.0;
        }
        known.len() > 1
            && !known[i].2
            && gap > 3.0 * apart
            && ((i == 0 && known[0].0 <= start) || (gap > 0.1 * width && gap > frame))
    };
    let held: Vec<bool> = (0..known.len()).map(quiet).collect();
    let held_width: f64 = (0..known.len())
        .filter(|i| held[*i])
        .map(|i| until(i) - known[i].0)
        .sum();
    let apart = (width - held_width) / (max_points.min(known.len() as f64) - 1.0).max(1.0);

    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut bucket: Vec<(f64, f64)> = Vec::new();
    let mut key = f64::NAN;
    let push = |out: &mut Vec<(f64, f64)>, p: (f64, f64)| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    let flush = |bucket: &mut Vec<(f64, f64)>, out: &mut Vec<(f64, f64)>| {
        if bucket.is_empty() {
            return;
        }
        if mean {
            let n = bucket.len() as f64;
            let sum = bucket
                .iter()
                .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
            push(out, (sum.0 / n, sum.1 / n));
        } else {
            let by_value = |a: &&(f64, f64), b: &&(f64, f64)| a.1.total_cmp(&b.1);
            let lo = *bucket.iter().min_by(by_value).unwrap_or(&bucket[0]);
            let hi = *bucket.iter().max_by(by_value).unwrap_or(&bucket[0]);
            let (a, b) = if lo.0 <= hi.0 { (lo, hi) } else { (hi, lo) };
            push(out, a);
            push(out, b);
        }
        bucket.clear();
    };
    for (i, &(t, v, _)) in known.iter().enumerate() {
        let k = ((t - start) / frame).floor();
        if k != key {
            flush(&mut bucket, &mut out);
            key = k;
        }
        // The first one after a held value is where the line leaves it.
        if i > 0 && held[i - 1] && !mean {
            push(&mut out, (t, v));
        }
        bucket.push((t, v));
        if held[i] {
            flush(&mut bucket, &mut out);
            let gap = until(i) - t;
            let step = if apart > 0.0 { apart } else { gap / 10.0 }.min(gap / 4.0);
            push(&mut out, (t, v));
            for at in [t + step, until(i) - 2.0 * step, until(i) - step] {
                out.push((at, v));
            }
            key = f64::NAN;
        }
    }
    flush(&mut bucket, &mut out);
    if let Some(&(t, v)) = out.last().filter(|p| p.0 < now) {
        debug_assert!(t.is_finite());
        out.push((now, v));
    }
    out
}

/// The values at the bottom and top of a [`smooth_path`]: a tenth of the range
/// below and above the points'.
pub(crate) fn line_range(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut values = points.iter().map(|p| p.1);
    let first = values.next()?;
    let (lo, hi) = values.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let range = if hi > lo { hi - lo } else { lo.abs() * 0.1 };
    let (lo, hi) = (lo - range * 0.1, hi + range * 0.1);
    Some((lo, if hi > lo { hi } else { lo + 1.0 }))
}

/// A curve through the middles between points, and the area from it to zero (or
/// to the edge of the box, when all values are on one side of it).
pub fn smooth_path(
    points: &[(f64, f64)],
    start: f64,
    now: f64,
    (width, height): (f64, f64),
) -> (String, String) {
    use std::fmt::Write;
    let (lo, hi) = line_range(points).unwrap_or((0.0, 1.0));
    let mut zero = height;
    if hi < 0.0 {
        zero = 0.0;
    } else if lo < 0.0 {
        zero = hi / (hi - lo) * height;
    }
    let at = |p: &(f64, f64)| {
        (
            (p.0 - start) / (now - start) * width,
            height - (p.1 - lo) / (hi - lo) * height,
        )
    };
    let first = at(&points[0]);
    let mut out = format!("M{:.1} {:.1}", first.0, first.1);
    let mut last = first;
    for (i, p) in points.iter().enumerate().skip(1) {
        let next = at(p);
        let (mx, my) = ((last.0 + next.0) / 2.0, (last.1 + next.1) / 2.0);
        // From the middle before a point to the one after it, bent by the point.
        let _ = match i {
            1 => write!(out, " L{mx:.1} {my:.1}"),
            _ => write!(out, " Q{:.1} {:.1} {mx:.1} {my:.1}", last.0, last.1),
        };
        last = next;
    }
    let _ = write!(out, " L{:.1} {:.1}", last.0, last.1);
    let area = format!("{out} L{:.1} {zero:.1} L{:.1} {zero:.1} Z", last.0, first.0);
    (out, area)
}

/// Thin out a long history for a plot `plot_width` px wide: 2 points per 2 px
/// (lines are 2 px thick), the lowest and highest value there, at the same time
/// and the one nearer to the line so far first. Drawing takes as long as the line
/// is, and a noisy sensor's would go up and down many times within a pixel.
fn reduce(points: &[(f64, f64)], x: &Axis, plot_width: f64) -> Vec<(f64, f64)> {
    let buckets = (plot_width / 2.0).clamp(50.0, 400.0).round();
    if points.len() <= 4 * buckets as usize {
        return points.to_vec();
    }
    let width = (x.hi - x.lo) / buckets;
    let mut out = Vec::new();
    let mut bucket: Vec<(f64, f64)> = Vec::new();
    let mut key = f64::NAN;
    let flush = |bucket: &mut Vec<(f64, f64)>, out: &mut Vec<(f64, f64)>| {
        if bucket.is_empty() {
            return;
        }
        if bucket.iter().any(|p| !p.1.is_finite()) {
            out.append(bucket);
            return;
        }
        let at = bucket[0].0;
        let (lo, hi) = bucket
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.1), hi.max(p.1))
            });
        let from = out.last().map(|p| p.1).filter(|v| v.is_finite());
        let from = from.unwrap_or(bucket[0].1);
        let up = (from - lo).abs() <= (from - hi).abs();
        let (near, far) = if up { (lo, hi) } else { (hi, lo) };
        out.push((at, near));
        if far != near {
            out.push((at, far));
        }
        bucket.clear();
    };
    for &p in points {
        let k = ((p.0 - x.lo) / width).floor();
        if k != key {
            flush(&mut bucket, &mut out);
            key = k;
        }
        bucket.push(p);
    }
    flush(&mut bucket, &mut out);
    // The line ends (and a state holds on) at the last value.
    if let Some(&last) = points.last() {
        if out.last() != Some(&last) {
            out.push(last);
        }
    }
    out
}

/// One stretch of a timeline: from `x0` to `x1` (fractions of the axis).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub x0: f32,
    pub x1: f32,
    /// Index into the state's colour: see [`state_tone`].
    pub tone: Tone,
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    On,
    Off,
    Unavailable,
    /// Other states, by a stable hash of the state.
    Other(usize),
}

/// The colour family of a state on a timeline.
pub fn state_tone(state: &str) -> Tone {
    match state {
        "on" | "open" | "home" | "playing" | "heat" | "cool" | "heat_cool" | "auto"
        | "unlocked" | "detected" | "active" => Tone::On,
        "off" | "closed" | "not_home" | "idle" | "standby" | "paused" | "locked" | "clear"
        | "inactive" => Tone::Off,
        "unavailable" | "unknown" | "" => Tone::Unavailable,
        s => Tone::Other(
            s.bytes()
                .fold(5381usize, |h, b| h.wrapping_mul(33) ^ b as usize),
        ),
    }
}

/// The stretches of a state history over axis `x`; the last state holds to the end.
pub fn timeline(states: &[(f64, String)], x: &Axis) -> Vec<Segment> {
    let span = x.hi - x.lo;
    let frac = |t: f64| (((t - x.lo) / span).clamp(0.0, 1.0)) as f32;
    let mut out: Vec<Segment> = Vec::new();
    for (i, (t, s)) in states.iter().enumerate() {
        let next = states.get(i + 1).map_or(x.hi, |n| n.0);
        let (x0, x1) = (frac(*t), frac(next));
        if x1 <= x0 {
            continue;
        }
        match out.last_mut() {
            Some(prev) if prev.state == *s && (prev.x1 - x0).abs() < 1e-6 => prev.x1 = x1,
            _ => out.push(Segment {
                x0,
                x1,
                tone: state_tone(s),
                state: s.clone(),
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timefmt::Locale;

    fn labels(a: &Axis) -> Vec<&str> {
        a.ticks.iter().map(|t| t.label.as_str()).collect()
    }

    #[test]
    fn long_histories_have_points_for_the_width_and_keep_their_peaks() {
        let x = Axis {
            lo: 0.0,
            hi: 20_000.0,
            ticks: Vec::new(),
        };
        let mut points: Vec<(f64, f64)> = (0..20_000)
            .map(|i| (f64::from(i), f64::from(i % 7)))
            .collect();
        points[12_345].1 = 99.0;
        points[4_321].1 = -99.0;
        for (width, most) in [(300.0, 300), (600.0, 600), (4000.0, 800)] {
            let kept = reduce(&points, &x, width);
            assert!(kept.len() <= most + 4, "{} at {width} px", kept.len());
            for (t, peak) in [(12_345.0, 99.0), (4_321.0, -99.0)] {
                let p = kept.iter().find(|p| p.1 == peak).expect("a peak");
                assert!((p.0 - t).abs() <= 20_000.0 / (width / 2.0).min(400.0));
            }
            assert!(kept.is_sorted_by(|a, b| a.0 <= b.0));
            assert_eq!(kept.last(), points.last());
            // The line does not go up and down more than once in a bucket.
            let length: f64 = kept.windows(2).map(|w| (w[1].1 - w[0].1).abs()).sum();
            assert!(length < 6.5 * most as f64 / 2.0 + 600.0, "{length}");
        }
    }

    #[test]
    fn value_axis_has_round_steps() {
        let a = value_axis(3.2, 47.9, 5);
        // Steps of 10 would need 6 ticks: steps of 20.
        assert_eq!((a.lo, a.hi), (0.0, 60.0));
        assert_eq!(labels(&a), ["0", "20", "40", "60"]);
        let a = value_axis(20.1, 21.4, 5);
        assert_eq!(labels(&a), ["20.0", "20.5", "21.0", "21.5"]);
        let a = value_axis(0.0, 2400.0, 6);
        assert_eq!(labels(&a), ["0", "500", "1000", "1500", "2000", "2500"]);
        // Never more ticks than asked for, whatever the range.
        for (lo, hi, n) in [
            (0.0, 7.3, 3),
            (-12.0, 55.0, 4),
            (0.001, 0.0093, 5),
            (5.0, 5.0, 4),
        ] {
            let a = value_axis(lo, hi, n);
            assert!(a.ticks.len() <= n, "{lo}..{hi}: {:?}", labels(&a));
            assert!(a.lo <= lo && a.hi >= hi);
            assert_eq!(a.ticks.first().unwrap().pos, 0.0);
            assert_eq!(a.ticks.last().unwrap().pos, 1.0);
        }
        // A flat line still gets an axis, with the value inside it.
        let a = value_axis(21.0, 21.0, 5);
        assert!(a.lo < 21.0 && a.hi > 21.0);
        assert_eq!(number(-0.0001, 1), "0.0");
    }

    #[test]
    fn tight_axis_labels_its_ends() {
        let a = tight_axis(19.04, 21.47);
        assert_eq!(labels(&a), ["19.0", "21.5"]);
        let a = tight_axis(120.0, 2400.0);
        assert_eq!(labels(&a), ["120", "2400"]);
        let a = tight_axis(5.0, 5.0);
        assert!(a.lo < 5.0 && a.hi > 5.0);
    }

    #[test]
    fn y_tick_count_follows_the_height() {
        assert_eq!(y_ticks_for(120.0), 5);
        assert_eq!(y_ticks_for(30.0), 2);
    }

    #[test]
    fn time_axis_ticks_fit_the_width() {
        let it = Locale::for_language("it");
        let utc = |_: f64| 0;
        // 2026-12-04 12:40 UTC to 2026-12-05 12:40 UTC (24 h).
        let start = 1_796_386_800.0 + 20.0 * 60.0;
        let end = start + 86_400.0;
        let a = time_axis(start, end, 400.0, it, &utc);
        // 400 px fit 6 labels: every 6 h, on round hours, midnight as a date.
        assert_eq!(labels(&a), ["18:00", "5 dic", "06:00", "12:00"]);
        let a = time_axis(start, end, 900.0, it, &utc);
        assert_eq!(a.ticks[0].label, "14:00");
        // Labels never touch: neighbours are at least a label's width apart.
        for w in [250.0f32, 400.0, 640.0, 900.0, 1200.0] {
            for span in [
                3600.0,
                6.0 * 3600.0,
                86_400.0,
                7.0 * 86_400.0,
                30.0 * 86_400.0,
                365.0 * 86_400.0,
            ] {
                let a = time_axis(start, start + span, w, it, &utc);
                assert!(
                    a.ticks.len() >= 2 || span < 7200.0,
                    "{w} {span}: {:?}",
                    labels(&a)
                );
                for p in a.ticks.windows(2) {
                    let gap = (p[1].pos - p[0].pos) * w;
                    let need = p[0].label.chars().count().max(p[1].label.chars().count()) as f32
                        * CHAR_WIDTH;
                    assert!(gap >= need, "{w} {span}: {:?}", labels(&a));
                }
            }
        }
        // A week: one tick a day, at midnight.
        let a = time_axis(start, start + 7.0 * 86_400.0, 500.0, it, &utc);
        assert_eq!(a.ticks[0].label, "5 dic");
        assert_eq!(a.ticks.len(), 7);
        // Local time: 1 h east of UTC, ticks still on round local hours.
        let a = time_axis(start, end, 400.0, it, &|_| 3600);
        assert_eq!(a.ticks[0].label, "18:00");
        assert_eq!(time_title(start, end, it, &utc), "4 – 5 dic 2026");
        assert_eq!(
            time_title(start, start + 3600.0, it, &utc),
            "4 dicembre 2026"
        );
    }

    #[test]
    fn paths_and_timelines() {
        let x = Axis {
            lo: 0.0,
            hi: 100.0,
            ticks: vec![],
        };
        let y = value_axis(0.0, 10.0, 3);
        let pts = [(0.0, 0.0), (50.0, 10.0), (75.0, f64::NAN), (80.0, 5.0)];
        assert_eq!(
            line_path(&pts, &x, &y, false, (1000.0, 1000.0)),
            "M0.0 1000.0 L500.0 0.0 M800.0 500.0"
        );
        assert_eq!(
            line_path(&pts, &x, &y, true, (1000.0, 1000.0)),
            "M0.0 1000.0 L500.0 1000.0 L500.0 0.0 L750.0 0.0 M800.0 500.0 L1000.0 500.0"
        );
        let states = vec![
            (-10.0, "off".to_string()),
            (25.0, "on".to_string()),
            (50.0, "on".to_string()),
            (90.0, "unavailable".to_string()),
        ];
        let t = timeline(&states, &x);
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].x0, t[0].x1, t[0].tone), (0.0, 0.25, Tone::Off));
        assert_eq!((t[1].x0, t[1].x1, t[1].tone), (0.25, 0.9, Tone::On));
        assert_eq!(t[2].tone, Tone::Unavailable);
        // Long histories are thinned but keep their extremes.
        let many: Vec<(f64, f64)> = (0..10_000)
            .map(|i| (i as f64 / 100.0, if i == 5000 { 99.0 } else { 1.0 }))
            .collect();
        let r = reduce(&many, &x, 800.0);
        assert!(r.len() < 2000);
        assert!(r.iter().any(|p| p.1 == 99.0));
    }

    #[test]
    fn legends_fill_their_lines() {
        assert_eq!(legend_lines([5, 5, 5], 400.0), [3]);
        // 20 + 10 × 7 px each, and 12 between them.
        assert_eq!(legend_lines([10, 10, 10, 10, 10], 200.0), [2, 2, 1]);
        // Even what is too wide gets a line.
        assert_eq!(legend_lines([90, 3], 100.0), [1, 1]);
        assert!(legend_lines([], 100.0).is_empty());
    }

    #[test]
    fn bar_axes_keep_the_zero_line() {
        assert_eq!(
            labels(&bar_axis(4.0, 9.0, 6)),
            ["0", "2", "4", "6", "8", "10"]
        );
        assert_eq!(labels(&bar_axis(-3.0, -1.0, 5)), ["-3", "-2", "-1", "0"]);
        // Nothing used yet: bars of 0 stand at the bottom.
        assert_eq!(bar_axis(0.0, 0.0, 3).lo, 0.0);
    }

    #[test]
    fn bars_of_a_period_stand_side_by_side_around_its_start() {
        let day = 86_400.0;
        let it = Locale::for_language("it");
        let starts = [10.0 * day, 11.0 * day];
        let x = bar_time_axis(&starts, "day", 200.0, it, &|_| 0);
        assert_eq!((x.lo, x.hi), (9.5 * day, 11.5 * day));
        assert_eq!(labels(&x), ["11 gen", "12 gen"]);
        assert_eq!(x.ticks[0].pos, 0.25);
        let y = bar_axis(0.0, 10.0, 3);
        let a = [(10.0 * day, 10.0), (11.0 * day, 0.0)];
        let b = [(10.0 * day, 5.0), (11.0 * day, f64::NAN)];
        let paths = bar_paths(&[&a, &b], &x, &y, "day", false, (200.0, 100.0));
        // A day is 100 px wide and its bars take 80 of them, around the tick at 50.
        let first = numbers(&paths[0]);
        assert!(first[0] >= 10.0 && first[0] < 14.0, "{}", paths[0]);
        let second = numbers(&paths[1]);
        assert!(second[0] > 50.0 && second[0] < 54.0, "{}", paths[1]);
        // Up to the value; no bar without one, and a line on the axis for 0.
        assert_eq!(paths[0].matches('M').count(), 2);
        assert_eq!(paths[1].matches('M').count(), 1);
        assert!(paths[0].ends_with("100.0"), "{}", paths[0]);
    }

    #[test]
    fn stacked_bars_stand_on_each_other() {
        let x = Axis {
            lo: 0.0,
            hi: 3600.0,
            ticks: vec![],
        };
        let y = bar_axis(0.0, 10.0, 3);
        let (a, b, c) = ([(0.0, 4.0)], [(0.0, 6.0)], [(0.0, -1.0)]);
        assert_eq!(stacked_range(&[&a, &b, &c]), (-1.0, 10.0));
        let p = bar_paths(&[&a, &b], &x, &y, "hour", true, (100.0, 100.0));
        let ys = |p: &str| -> Vec<f64> { numbers(p).chunks(2).map(|c| c[1]).collect() };
        let span = |v: Vec<f64>| {
            (
                v.iter().copied().fold(f64::MAX, f64::min),
                v.iter().copied().fold(0.0, f64::max),
            )
        };
        let (top, bottom) = span(ys(&p[0]));
        assert!((top - 60.0).abs() < 1.0 && (bottom - 100.0).abs() < 1.0);
        let (top, bottom) = span(ys(&p[1]));
        assert!(top.abs() < 1.0 && (bottom - 60.0).abs() < 1.0);
    }

    #[test]
    fn bar_dates_are_thinned_to_fit_and_months_are_named() {
        let starts: Vec<f64> = (0..30).map(|d| f64::from(d) * 86_400.0).collect();
        let x = bar_time_axis(&starts, "day", 320.0, Locale::for_language("en"), &|_| 0);
        assert!((3..=6).contains(&x.ticks.len()), "{}", x.ticks.len());
        let months = [0.0, 31.0 * 86_400.0];
        let x = bar_time_axis(&months, "month", 320.0, Locale::for_language("en"), &|_| 0);
        assert_eq!(labels(&x), ["Jan", "Feb"]);
    }

    /// Points of a path "M x y L x y Q cx cy x y …".
    fn numbers(path: &str) -> Vec<f64> {
        let n = path.replace(['M', 'L', 'Q', 'Z'], " ");
        n.split_whitespace().map(|n| n.parse().unwrap()).collect()
    }

    #[test]
    fn trend_of_a_constant_value_is_a_line_to_now() {
        // Changed before the window: the value it has at its start.
        let (line, area) = trend(&[(-50.0, 21.0)], 0.0, 100.0, 20.0, false, (200.0, 40.0)).unwrap();
        let n = numbers(&line);
        assert_eq!((n[0], n[n.len() - 2]), (0.0, 200.0));
        let y: Vec<f64> = n.iter().skip(1).step_by(2).copied().collect();
        assert!(
            y.iter().all(|v| *v == y[0] && *v > 0.0 && *v < 40.0),
            "{line}"
        );
        assert!(
            area.starts_with(&line) && area.ends_with("L200.0 40.0 L0.0 40.0 Z"),
            "{area}"
        );
        assert_eq!(trend(&[], 0.0, 100.0, 20.0, false, (200.0, 40.0)), None);
        let unknown = [(10.0, f64::NAN)];
        assert_eq!(
            trend(&unknown, 0.0, 100.0, 20.0, false, (200.0, 40.0)),
            None
        );
    }

    #[test]
    fn trend_has_margins_and_a_zero_line() {
        let ys = |points: &[(f64, f64)]| {
            let (line, area) = trend(points, 0.0, 10.0, 50.0, false, (100.0, 120.0)).unwrap();
            let n = numbers(&line);
            let base = numbers(&area)[n.len() + 1];
            let y = n.into_iter().skip(1).step_by(2);
            (
                y.clone().fold(f64::MAX, f64::min),
                y.fold(0.0, f64::max),
                base,
            )
        };
        let up: Vec<(f64, f64)> = (0..=10)
            .map(|t| (t as f64, 100.0 + 10.0 * t as f64))
            .collect();
        assert_eq!(
            ys(&up),
            (10.0, 110.0, 120.0),
            "a tenth of the range above and below"
        );
        let through_zero: Vec<(f64, f64)> = (0..=10).map(|t| (t as f64, t as f64 - 5.0)).collect();
        assert_eq!(ys(&through_zero), (10.0, 110.0, 60.0), "filled to zero");
    }

    #[test]
    fn trend_holds_a_value_that_did_not_change() {
        // Busy, then nothing for half of the time, then a jump.
        let mut p: Vec<(f64, f64)> = (0..=40).map(|t| (t as f64, (t % 2) as f64)).collect();
        p.push((90.0, 10.0));
        p.push((95.0, 10.0));
        let y_at = |p: &[(f64, f64)], x: f64| {
            let (line, _) = trend(p, 0.0, 100.0, 100.0, false, (100.0, 120.0)).unwrap();
            let n = numbers(&line);
            let near = |a: &&[f64], b: &&[f64]| (a[0] - x).abs().total_cmp(&(b[0] - x).abs());
            n.chunks(2).min_by(near).unwrap()[1]
        };
        assert_eq!(y_at(&p, 80.0), y_at(&p, 45.0), "still the old value");
        // Unavailable in between: not held, the line goes across.
        p.insert(41, (41.0, f64::NAN));
        assert!(y_at(&p, 80.0) < y_at(&p, 45.0));
    }

    #[test]
    fn trend_is_thinned_out() {
        let noisy: Vec<(f64, f64)> = (0..20_000).map(|t| (t as f64, (t % 7) as f64)).collect();
        let points = |mean| {
            let (line, _) = trend(&noisy, 0.0, 20_000.0, 24.0, mean, (200.0, 40.0)).unwrap();
            line.matches('Q').count()
        };
        assert!(
            (40..=52).contains(&points(false)),
            "lowest and highest: {}",
            points(false)
        );
        assert!((20..=27).contains(&points(true)), "means: {}", points(true));
    }
}
