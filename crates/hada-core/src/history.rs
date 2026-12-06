//! State history (`history/history_during_period`) and long-term statistics
//! (`recorder/statistics_during_period`) for the graph cards.

use serde_json::{json, Value};
use std::collections::HashMap;

/// State changes of one entity: (Unix seconds, state), oldest first.
pub type StateHistory = Vec<(f64, String)>;

/// One period of a long-term statistic.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatPoint {
    /// Start of the period, Unix seconds.
    pub start: f64,
    pub mean: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub state: Option<f64>,
    pub sum: Option<f64>,
    pub change: Option<f64>,
}

impl StatPoint {
    /// The value of statistic `stat` (`mean`, `min`, `max`, `state`, `sum`, `change`).
    pub fn get(&self, stat: &str) -> Option<f64> {
        match stat {
            "min" => self.min,
            "max" => self.max,
            "state" => self.state,
            "sum" => self.sum,
            "change" => self.change,
            _ => self.mean,
        }
    }
}

/// Fields of a `history/history_during_period` request for the last `hours`.
pub fn history_request(entity_ids: &[String], hours: u32, now: f64) -> Value {
    json!({
        "start_time": iso(now - f64::from(hours) * 3600.0),
        "entity_ids": entity_ids,
        "minimal_response": true,
        "no_attributes": true,
        "significant_changes_only": false,
    })
}

/// Fields of a `recorder/statistics_during_period` request.
pub fn statistics_request(ids: &[String], days: u32, period: &str, now: f64) -> Value {
    json!({
        "start_time": iso(now - f64::from(days) * 86_400.0),
        "statistic_ids": ids,
        "period": period,
        "types": ["mean", "min", "max", "state", "sum", "change"],
    })
}

/// `{"sensor.x": [{"s": "21.5", "lu": 1764950400.1}, …], …}` (the compressed
/// form; `lc` when `lu` is missing). Entities in no state are left out.
pub fn parse_history(v: &Value) -> HashMap<String, StateHistory> {
    let mut out = HashMap::new();
    let Some(map) = v.as_object() else {
        return out;
    };
    for (id, items) in map {
        let Some(items) = items.as_array() else {
            continue;
        };
        let mut states: StateHistory = items
            .iter()
            .filter_map(|i| {
                let s = i.get("s")?.as_str()?.to_string();
                let t = i
                    .get("lu")
                    .or_else(|| i.get("lc"))
                    .and_then(Value::as_f64)?;
                Some((t, s))
            })
            .collect();
        states.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !states.is_empty() {
            out.insert(id.clone(), states);
        }
    }
    out
}

/// `{"sensor.x": [{"start": 1764950400000, "mean": 21.5, …}, …], …}`; `start`
/// is in milliseconds (older versions: seconds or an ISO string).
pub fn parse_statistics(v: &Value) -> HashMap<String, Vec<StatPoint>> {
    let mut out = HashMap::new();
    let Some(map) = v.as_object() else {
        return out;
    };
    for (id, items) in map {
        let Some(items) = items.as_array() else {
            continue;
        };
        let mut points: Vec<StatPoint> = items
            .iter()
            .filter_map(|i| {
                let start = match i.get("start")? {
                    Value::Number(n) => {
                        let n = n.as_f64()?;
                        if n > 1e11 {
                            n / 1000.0
                        } else {
                            n
                        }
                    }
                    Value::String(s) => crate::timefmt::parse_rfc3339(s)?,
                    _ => return None,
                };
                let f = |k: &str| i.get(k).and_then(Value::as_f64);
                Some(StatPoint {
                    start,
                    mean: f("mean"),
                    min: f("min"),
                    max: f("max"),
                    state: f("state"),
                    sum: f("sum"),
                    change: f("change"),
                })
            })
            .collect();
        points.sort_by(|a, b| a.start.total_cmp(&b.start));
        out.insert(id.clone(), points);
    }
    out
}

/// Unix seconds as an ISO 8601 UTC time.
fn iso(ts: f64) -> String {
    let w = crate::timefmt::WallClock::from_unix(ts, 0);
    let secs = (ts.floor() as i64).rem_euclid(60);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        w.year, w.month, w.day, w.hour, w.minute, secs
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        let r = history_request(&["sensor.a".into()], 24, 1_796_472_000.0);
        assert_eq!(r["start_time"], "2026-12-04T12:00:00Z");
        assert_eq!(r["minimal_response"], true);
        let r = statistics_request(&["sensor.a".into()], 7, "hour", 1_796_472_000.0);
        assert_eq!(r["start_time"], "2026-11-28T12:00:00Z");
        assert_eq!(r["period"], "hour");
    }

    #[test]
    fn parses_history_and_statistics() {
        let h = parse_history(&json!({
            "sensor.t": [{"s": "21.0", "a": {}, "lu": 100.5}, {"s": "21.5", "lu": 200.0}],
            "light.x": [{"s": "on", "lc": 50.0}],
            "sensor.none": []
        }));
        assert_eq!(
            h["sensor.t"],
            vec![(100.5, "21.0".into()), (200.0, "21.5".into())]
        );
        assert_eq!(h["light.x"], vec![(50.0, "on".into())]);
        assert!(!h.contains_key("sensor.none"));
        let s = parse_statistics(&json!({
            "sensor.e": [
                {"start": 1_796_472_000_000.0_f64, "end": 0, "mean": 2.5, "max": 4.0},
                {"start": "2026-12-04T11:00:00+00:00", "change": 1.0}
            ]
        }));
        let e = &s["sensor.e"];
        assert_eq!(e.len(), 2);
        assert!(e[0].start < e[1].start);
        assert_eq!(e[1].get("mean"), Some(2.5));
        assert_eq!(e[1].get("max"), Some(4.0));
        assert_eq!(e[0].get("change"), Some(1.0));
    }
}
