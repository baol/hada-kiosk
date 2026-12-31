//! The `clock` and `date` cards: what they read at a moment, and when that
//! changes next.
use crate::lovelace::CardConfig;
use crate::timefmt::{local_offset, Locale, WallClock};
use chrono::{Offset, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A `clock` card, or a `date` card (one without the time).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Clock {
    pub time: Option<Time>,
    /// `date_format`; a date card without one has [`DateFormat::Default`].
    pub date: Option<DateFormat>,
    pub size: Size,
    /// `time_zone`, an IANA name. `None`: this device's.
    pub zone: Option<String>,
    pub no_background: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Time {
    pub seconds: bool,
    /// `time_format: "12"`: with AM and PM. 24 hours otherwise, as everywhere in hada.
    pub h12: bool,
    /// `clock_style: analog`: a round face with hands instead of digits.
    pub face: Option<Face>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Face {
    pub border: bool,
    pub ticks: Ticks,
    pub numbers: Numbers,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ticks {
    None,
    Quarter,
    #[default]
    Hour,
    Minute,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Numbers {
    #[default]
    None,
    Arabic,
    Roman,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    #[default]
    Small,
    Medium,
    Large,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateFormat {
    /// Weekday, day and month: a date card without a `date_format`.
    Default,
    Short,
    Medium,
    Long,
    Full,
    Iso,
    /// Parts in the order written; only separators keep them from being
    /// joined by a space.
    Parts(Vec<DatePart>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatePart {
    WeekdayShort,
    WeekdayLong,
    Day,
    Day2,
    MonthShort,
    MonthLong,
    Month,
    Month2,
    Year2,
    Year,
    Dash,
    Slash,
    Dot,
    Comma,
    NewLine,
}

/// What a clock or date card shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    /// "21:47", empty on a date card and an analog clock.
    pub time: String,
    pub seconds: String,
    pub am_pm: String,
    pub date: String,
    pub hands: Hands,
}

/// Where the hands of an analog clock point: degrees from 12, clockwise.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hands {
    pub hour: f32,
    pub minute: f32,
    pub second: f32,
}

impl Clock {
    /// From a `clock` or `date` card. `None`: it names a time zone that does not exist.
    pub fn from_config(c: &CardConfig) -> Option<Clock> {
        let is = |k: &str| c.extra.get(k).and_then(Value::as_bool).unwrap_or(false);
        let text = |k: &str| c.extra.get(k).and_then(Value::as_str);
        let zone = text("time_zone").filter(|z| !z.is_empty());
        if zone.is_some_and(|z| z.parse::<Tz>().is_err()) {
            return None;
        }
        let is_date = c.card_type == "date";
        let date = c.extra.get("date_format").and_then(DateFormat::parse);
        Some(Clock {
            time: (!is_date).then(|| Time {
                seconds: is("show_seconds"),
                h12: text("time_format") == Some("12"),
                face: Face::from_config(c),
            }),
            date: date.or(is_date.then_some(DateFormat::Default)),
            size: match text(if is_date { "date_size" } else { "clock_size" }) {
                Some("medium") => Size::Medium,
                Some("large") => Size::Large,
                _ => Size::Small,
            },
            zone: zone.map(str::to_string),
            no_background: is("no_background"),
        })
    }

    /// Rows of 56 px it takes in a section, as in Home Assistant, and one more
    /// where its lines need it.
    pub fn section_rows(&self, title: bool) -> u32 {
        if self.time.is_some_and(|t| t.face.is_some()) {
            return 2 + self.size as u32 + u32::from(title);
        }
        let date_lines = match &self.date {
            None => 0,
            Some(DateFormat::Parts(p)) => {
                1 + p.iter().filter(|p| **p == DatePart::NewLine).count() as u32
            }
            Some(_) => 1,
        };
        let lines = u32::from(title) + u32::from(self.time.is_some()) + date_lines;
        let (rows, fit) = match self.size {
            Size::Small => (1, 2),
            Size::Medium => (2, 3),
            Size::Large => (2, 2),
        };
        rows + u32::from(lines > fit)
    }

    pub fn show(&self, locale: &Locale, now: f64) -> Shown {
        let w = WallClock::from_unix(now, self.offset(now));
        let mut out = Shown::default();
        if let Some(t) = self.time {
            // Offsets are whole minutes: seconds are the same everywhere.
            let second = (now.floor() as i64).rem_euclid(60);
            if t.face.is_some() {
                out.hands = Hands::at(w.hour, w.minute, second);
            } else {
                out.time = if t.h12 {
                    format!("{}:{:02}", (w.hour + 11) % 12 + 1, w.minute)
                } else {
                    w.time_label()
                };
                if t.seconds {
                    out.seconds = format!("{second:02}");
                }
                if t.h12 {
                    out.am_pm = if w.hour < 12 { "AM" } else { "PM" }.into();
                }
            }
        }
        if let Some(d) = &self.date {
            out.date = d.format(locale, &w);
        }
        out
    }

    /// Seconds from `now` until the card reads differently: to the next second
    /// or minute.
    pub fn next_change(&self, now: f64) -> f64 {
        let step = match self.time {
            Some(Time { seconds: true, .. }) => 1.0,
            _ => 60.0,
        };
        step - now.rem_euclid(step)
    }

    fn offset(&self, now: f64) -> i64 {
        let zone = self.zone.as_deref().and_then(|z| z.parse::<Tz>().ok());
        match (
            zone,
            chrono::DateTime::from_timestamp(now.floor() as i64, 0),
        ) {
            (Some(zone), Some(utc)) => {
                let there = zone.offset_from_utc_datetime(&utc.naive_utc());
                i64::from(there.fix().local_minus_utc())
            }
            _ => local_offset(now),
        }
    }
}

impl Hands {
    fn at(hour: i64, minute: i64, second: i64) -> Hands {
        Hands {
            hour: (hour % 12) as f32 * 30.0 + minute as f32 / 2.0,
            minute: minute as f32 * 6.0,
            second: second as f32 * 6.0,
        }
    }
}

impl Face {
    fn from_config(c: &CardConfig) -> Option<Face> {
        let text = |k: &str| c.extra.get(k).and_then(Value::as_str);
        if text("clock_style") != Some("analog") {
            return None;
        }
        let style = text("face_style").unwrap_or("");
        Some(Face {
            border: c.extra.get("border").and_then(Value::as_bool) == Some(true),
            ticks: match text("ticks") {
                Some("none") => Ticks::None,
                Some("quarter") => Ticks::Quarter,
                Some("minute") => Ticks::Minute,
                _ => Ticks::Hour,
            },
            // `numbers_upright`, `roman`; older ones: `numbers`, `roman_upright`.
            numbers: match style {
                s if s.starts_with("numbers") => Numbers::Arabic,
                s if s.starts_with("roman") => Numbers::Roman,
                _ => Numbers::None,
            },
        })
    }

    /// The numbers of the face, from 12 on; empty where it has none. They
    /// belong to the ticks: none without them.
    pub fn labels(&self) -> Vec<&'static str> {
        const ARABIC: [&str; 12] = [
            "12", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11",
        ];
        const ROMAN: [&str; 12] = [
            "XII", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI",
        ];
        let all = match (self.ticks, self.numbers) {
            (Ticks::None, _) | (_, Numbers::None) => return Vec::new(),
            (_, Numbers::Arabic) => ARABIC,
            (_, Numbers::Roman) => ROMAN,
        };
        let quarters = self.ticks == Ticks::Quarter;
        let shown = |(i, l)| if quarters && i % 3 != 0 { "" } else { l };
        all.into_iter().enumerate().map(shown).collect()
    }
}

impl DateFormat {
    /// `None` for nothing to show: no preset of this name, or no known part.
    fn parse(v: &Value) -> Option<DateFormat> {
        match v {
            Value::String(s) => Some(match s.as_str() {
                "short" => DateFormat::Short,
                "medium" => DateFormat::Medium,
                "long" => DateFormat::Long,
                "full" => DateFormat::Full,
                "iso" => DateFormat::Iso,
                _ => return None,
            }),
            Value::Array(a) => {
                let parts = a.iter().filter_map(|p| DatePart::parse(p.as_str()?));
                let parts: Vec<DatePart> = parts.collect();
                (!parts.is_empty()).then_some(DateFormat::Parts(parts))
            }
            _ => None,
        }
    }

    /// As the browser's `Intl.DateTimeFormat` writes it.
    fn format(&self, l: &Locale, w: &WallClock) -> String {
        let (y, m, d) = (w.year, w.month, w.day);
        let y2 = y.rem_euclid(100);
        let month = l.months[(m.clamp(1, 12) - 1) as usize];
        let day_month = match l.code {
            "de" => format!("{d}. {month}"),
            "es" => format!("{d} de {month}"),
            _ if l.dmy => format!("{d} {month}"),
            _ => format!("{month} {d}"),
        };
        let long = match l.code {
            "es" => format!("{day_month} de {y}"),
            _ if l.dmy => format!("{day_month} {y}"),
            _ => format!("{day_month}, {y}"),
        };
        let with_weekday = |date: &str| match l.code {
            "it" | "fr" => format!("{} {date}", l.weekday(w)),
            _ => format!("{}, {date}", l.weekday(w)),
        };
        match self {
            DateFormat::Iso => format!("{y:04}-{m:02}-{d:02}"),
            DateFormat::Short => match l.code {
                "de" => format!("{d:02}.{m:02}.{y2:02}"),
                "fr" => format!("{d:02}/{m:02}/{y}"),
                "es" => format!("{d}/{m}/{y2:02}"),
                _ if l.dmy => format!("{d:02}/{m:02}/{y2:02}"),
                _ => format!("{m}/{d}/{y2:02}"),
            },
            DateFormat::Medium => match (l.code, month_short(l, m)) {
                ("de", _) => format!("{d:02}.{m:02}.{y}"),
                (_, short) if l.dmy => format!("{d} {short} {y}"),
                (_, short) => format!("{short} {d}, {y}"),
            },
            DateFormat::Default => with_weekday(&day_month),
            DateFormat::Long => long,
            DateFormat::Full => with_weekday(&long),
            DateFormat::Parts(parts) => {
                let mut out = String::new();
                let mut after_value = false;
                for p in parts {
                    let (text, value) = p.format(l, w);
                    if after_value && value {
                        out.push(' ');
                    }
                    out.push_str(&text);
                    after_value = value;
                }
                out
            }
        }
    }
}

/// French shortens months with a full stop, where the name is cut.
fn month_short(l: &Locale, month: i64) -> String {
    let i = (month.clamp(1, 12) - 1) as usize;
    let dot = l.code == "fr" && l.months_short[i] != l.months[i];
    format!("{}{}", l.months_short[i], if dot { "." } else { "" })
}

impl DatePart {
    fn parse(s: &str) -> Option<DatePart> {
        Some(match s {
            "weekday-short" => DatePart::WeekdayShort,
            "weekday-long" => DatePart::WeekdayLong,
            "day-numeric" => DatePart::Day,
            "day-2-digit" => DatePart::Day2,
            "month-short" => DatePart::MonthShort,
            "month-long" => DatePart::MonthLong,
            "month-numeric" => DatePart::Month,
            "month-2-digit" => DatePart::Month2,
            "year-2-digit" => DatePart::Year2,
            "year-numeric" => DatePart::Year,
            "separator-dash" => DatePart::Dash,
            "separator-slash" => DatePart::Slash,
            "separator-dot" => DatePart::Dot,
            "separator-comma" => DatePart::Comma,
            "separator-new-line" => DatePart::NewLine,
            _ => return None,
        })
    }

    /// Its text, and whether it is a value (not a separator).
    fn format(self, l: &Locale, w: &WallClock) -> (String, bool) {
        let value = match self {
            DatePart::Dash => return ("-".into(), false),
            DatePart::Slash => return ("/".into(), false),
            DatePart::Dot => return (".".into(), false),
            DatePart::Comma => return (", ".into(), false),
            DatePart::NewLine => return ("\n".into(), false),
            DatePart::WeekdayShort => l.weekday_short(w).to_string(),
            DatePart::WeekdayLong => l.weekday(w).to_string(),
            DatePart::Day => w.day.to_string(),
            DatePart::Day2 => format!("{:02}", w.day),
            DatePart::MonthShort => month_short(l, w.month),
            DatePart::MonthLong => l.months[(w.month.clamp(1, 12) - 1) as usize].to_string(),
            DatePart::Month => w.month.to_string(),
            DatePart::Month2 => format!("{:02}", w.month),
            DatePart::Year2 => format!("{:02}", w.year.rem_euclid(100)),
            DatePart::Year => w.year.to_string(),
        };
        (value, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2024-11-08 10:20:30 UTC, a Friday.
    const NOW: f64 = 1_731_061_230.0;

    fn clock(yaml: &str) -> Clock {
        Clock::from_config(&serde_yaml_ng::from_str(yaml).unwrap()).unwrap()
    }

    fn show(yaml: &str, lang: &str, now: f64) -> Shown {
        clock(yaml).show(Locale::for_language(lang), now)
    }

    fn date(format: &str, lang: &str) -> String {
        let yaml = format!("{{ type: date, time_zone: UTC, date_format: {format} }}");
        show(&yaml, lang, NOW).date
    }

    #[test]
    fn options_are_read() {
        assert_eq!(
            clock("{ type: clock }"),
            Clock {
                time: Some(Time::default()),
                ..Clock::default()
            }
        );
        let c = clock(
            "{ type: clock, clock_size: large, show_seconds: true, time_format: '12', \
             time_zone: Asia/Tokyo, no_background: true, date_format: iso }",
        );
        assert_eq!(
            c,
            Clock {
                time: Some(Time {
                    seconds: true,
                    h12: true,
                    face: None,
                }),
                date: Some(DateFormat::Iso),
                size: Size::Large,
                zone: Some("Asia/Tokyo".into()),
                no_background: true,
            }
        );
        let d = clock("{ type: date, date_size: medium }");
        assert_eq!((d.time, d.size), (None, Size::Medium));
        assert_eq!(d.date, Some(DateFormat::Default));
        let empty = clock("{ type: clock, date_format: [nonsense] }");
        assert_eq!(empty.date, None, "nothing left to show");
    }

    #[test]
    fn a_time_zone_that_does_not_exist() {
        let c = serde_yaml_ng::from_str("{ type: clock, time_zone: Mars/Base }").unwrap();
        assert_eq!(Clock::from_config(&c), None);
    }

    #[test]
    fn times() {
        let s = show("{ type: clock, time_zone: Europe/Rome }", "en", NOW);
        assert_eq!((s.time.as_str(), s.seconds.as_str()), ("11:20", ""));
        assert_eq!((s.am_pm.as_str(), s.date.as_str()), ("", ""));
        let s = show(
            "{ type: clock, time_zone: Asia/Tokyo, time_format: '12', show_seconds: true }",
            "en",
            NOW,
        );
        assert_eq!(s.time, "7:20");
        assert_eq!((s.seconds.as_str(), s.am_pm.as_str()), ("30", "PM"));
        let midnight = NOW - 10.0 * 3600.0;
        let s = |f: &str| {
            let yaml = format!("{{ type: clock, time_zone: UTC, time_format: '{f}' }}");
            show(&yaml, "en", midnight).time
        };
        assert_eq!((s("12"), s("24")), ("12:20".into(), "00:20".into()));
    }

    #[test]
    fn a_time_zone_follows_its_summer_time() {
        let july = NOW - 120.0 * 86_400.0;
        let s = show("{ type: clock, time_zone: Europe/Rome }", "en", july);
        assert_eq!(s.time, "12:20");
    }

    #[test]
    fn the_date_is_the_time_zones() {
        let night = NOW + 6.0 * 3600.0;
        let yaml = "{ type: date, time_zone: Asia/Tokyo, date_format: iso }";
        assert_eq!(show(yaml, "en", night).date, "2024-11-09");
    }

    #[test]
    fn date_presets() {
        assert_eq!(date("iso", "it"), "2024-11-08");
        for (lang, short, medium, long, full) in [
            (
                "en",
                "11/8/24",
                "Nov 8, 2024",
                "November 8, 2024",
                "Friday, November 8, 2024",
            ),
            (
                "it",
                "08/11/24",
                "8 nov 2024",
                "8 novembre 2024",
                "venerdì 8 novembre 2024",
            ),
            (
                "de",
                "08.11.24",
                "08.11.2024",
                "8. November 2024",
                "Freitag, 8. November 2024",
            ),
            (
                "fr",
                "08/11/2024",
                "8 nov. 2024",
                "8 novembre 2024",
                "vendredi 8 novembre 2024",
            ),
            (
                "es",
                "8/11/24",
                "8 nov 2024",
                "8 de noviembre de 2024",
                "viernes, 8 de noviembre de 2024",
            ),
        ] {
            assert_eq!(date("short", lang), short, "{lang}");
            assert_eq!(date("medium", lang), medium, "{lang}");
            assert_eq!(date("long", lang), long, "{lang}");
            assert_eq!(date("full", lang), full, "{lang}");
        }
    }

    #[test]
    fn a_date_card_without_a_format() {
        let d = |lang| show("{ type: date, time_zone: UTC }", lang, NOW).date;
        assert_eq!(d("en"), "Friday, November 8");
        assert_eq!(d("it"), "venerdì 8 novembre");
        assert_eq!(d("de"), "Freitag, 8. November");
        assert_eq!(d("fr"), "vendredi 8 novembre");
        assert_eq!(d("es"), "viernes, 8 de noviembre");
    }

    #[test]
    fn date_parts_and_separators() {
        for (parts, want) in [
            (
                "[month-numeric, separator-slash, day-2-digit, separator-dash, year-2-digit]",
                "11/08-24",
            ),
            (
                "[day-numeric, separator-dot, month-numeric, year-numeric]",
                "8.11 2024",
            ),
            ("[day-numeric, separator-dash, separator-dot]", "8-."),
            ("[separator-slash, separator-dot, day-numeric]", "/.8"),
            (
                "[weekday-long, separator-comma, day-numeric, month-long]",
                "Friday, 8 November",
            ),
            (
                "[weekday-short, separator-new-line, month-2-digit, month-short]",
                "Fri\n11 Nov",
            ),
            ("[month-short, invalid, year-2-digit]", "Nov 24"),
        ] {
            assert_eq!(date(parts, "en"), want, "{parts}");
        }
    }

    #[test]
    fn it_changes_with_the_second_or_the_minute() {
        let next = |yaml: &str, now: f64| clock(yaml).next_change(now);
        assert_eq!(next("{ type: clock }", NOW), 30.0);
        assert_eq!(next("{ type: clock }", NOW + 30.0), 60.0, "just changed");
        assert_eq!(
            next("{ type: clock, show_seconds: true }", NOW + 0.25),
            0.75
        );
        assert_eq!(next("{ type: date }", NOW), 30.0);
    }

    #[test]
    fn analog_faces() {
        let face = |options: &str| {
            let c = clock(&format!("{{ type: clock, clock_style: analog{options} }}"));
            c.time.unwrap().face.unwrap()
        };
        assert_eq!(face(""), Face::default());
        assert!(face("").labels().is_empty());
        let f = face(", border: true, ticks: minute, face_style: numbers_upright");
        assert!(f.border && f.ticks == Ticks::Minute);
        assert_eq!(f.labels()[..4], ["12", "1", "2", "3"]);
        let quarters = face(", ticks: quarter, face_style: roman").labels();
        assert_eq!(quarters[..7], ["XII", "", "", "III", "", "", "VI"]);
        let none = face(", ticks: none, face_style: roman");
        assert!(none.labels().is_empty(), "numbers belong to ticks");
    }

    #[test]
    fn hands_point_at_the_time() {
        let yaml = "{ type: clock, clock_style: analog, time_zone: Asia/Tokyo }";
        let s = show(yaml, "en", NOW);
        assert_eq!(s.time, "", "no digits");
        // 19:20:30
        assert_eq!(
            s.hands,
            Hands {
                hour: 220.0,
                minute: 120.0,
                second: 180.0
            }
        );
    }

    #[test]
    fn rows_in_a_section() {
        let rows = |options: &str, title: bool| {
            clock(&format!("{{ type: clock{options} }}")).section_rows(title)
        };
        assert_eq!(rows("", false), 1);
        assert_eq!(rows(", clock_size: large", false), 2);
        assert_eq!(rows(", clock_style: analog", false), 2);
        assert_eq!(rows(", clock_style: analog, clock_size: medium", false), 3);
        assert_eq!(rows(", clock_style: analog, clock_size: large", false), 4);
        // One more for what would not fit.
        assert_eq!(rows(", clock_style: analog", true), 3);
        assert_eq!(rows("", true), 1);
        assert_eq!(rows(", date_format: iso", true), 2);
        assert_eq!(rows(", date_format: iso, clock_size: medium", true), 2);
        assert_eq!(rows(", date_format: iso, clock_size: large", true), 3);
        let two_lines = ", date_format: [day-numeric, separator-new-line, year-numeric]";
        assert_eq!(rows(two_lines, false), 2);
    }
}
