//! Screen time (protocol.md §15), both ways. Pure: the app brings the local clock and the app in front.
//!
//! - [`Accumulator`]: this computer's own time per app, hour and day, and the `screen_time` message built from it
//!   (this computer as `screentime_source`).
//! - [`Board`]: every device's screen time as this computer shows it (`screentime_sink`): the last 30 days per device, a
//!   day replaced when its sender sends it again, every value clamped to what a day or an hour can hold.

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use protocol::message::Read;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

pub fn day_key(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalDay {
    pub secs: f64,
    pub hours: [f64; 24],
    /// App id → (name, seconds).
    pub apps: HashMap<String, (String, f64)>,
}

/// This computer's own screen time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Accumulator {
    pub days: BTreeMap<String, LocalDay>,
}

impl Accumulator {
    /// The longest stretch counted at once (a missed sleep never counts a whole night).
    pub const MAX_SEGMENT_SECS: i64 = 4 * 3600;

    /// Adds the local time from `start` to `end` in app `id` (shown as `name`), split at hour boundaries.
    pub fn add(&mut self, id: &str, name: &str, start: NaiveDateTime, end: NaiveDateTime) {
        if end <= start || (end - start).num_seconds() > Self::MAX_SEGMENT_SECS {
            return;
        }
        let mut t = start;
        while t < end {
            let next_hour = t.date().and_hms_opt(t.hour(), 0, 0).unwrap_or(t) + Duration::hours(1);
            let stop = end.min(next_hour);
            let secs = (stop - t).num_milliseconds() as f64 / 1000.0;
            let day = self.days.entry(day_key(t.date())).or_default();
            day.secs += secs;
            day.hours[t.hour() as usize] += secs;
            let app = day.apps.entry(id.to_string()).or_insert_with(|| (name.to_string(), 0.0));
            app.1 += secs;
            t = stop;
        }
    }

    /// Keeps the newest `keep` days.
    pub fn prune(&mut self, keep: usize) {
        while self.days.len() > keep {
            let first = self.days.keys().next().cloned().unwrap_or_default();
            self.days.remove(&first);
        }
    }

    /// The `screen_time` message: the newest days up to `today`, each with its hours and most used apps.
    pub fn message(&self, today: NaiveDate, max_days: usize, max_apps: usize) -> Value {
        let today = day_key(today);
        let days: Vec<Value> = self
            .days
            .iter()
            .filter(|(k, _)| **k <= today)
            .rev()
            .take(max_days)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|(k, d)| {
                let mut apps: Vec<(&String, &(String, f64))> = d.apps.iter().collect();
                apps.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
                let apps: Vec<Value> = apps.into_iter().take(max_apps).filter(|a| a.1 .1 >= 1.0).map(|(id, (name, s))| json!({"id": id, "name": name, "s": s.round() as u64})).collect();
                json!({"day": k, "s": d.secs.round().min(86_400.0) as u64, "hours": d.hours.iter().map(|h| h.round().min(3600.0) as u64).collect::<Vec<_>>(), "apps": apps})
            })
            .collect();
        json!({"t": "screen_time", "days": days})
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        for (k, d) in &self.days {
            let apps: Map<String, Value> = d.apps.iter().map(|(id, (n, s))| (id.clone(), json!([n, s]))).collect();
            m.insert(k.clone(), json!({"s": d.secs, "hours": d.hours.to_vec(), "apps": apps}));
        }
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Accumulator {
        let mut a = Accumulator::default();
        for (k, d) in v.as_object().into_iter().flatten() {
            let mut day = LocalDay { secs: d.get("s").and_then(|x| x.as_f64()).unwrap_or(0.0), ..Default::default() };
            for (i, h) in d.get("hours").and_then(|x| x.as_array()).into_iter().flatten().take(24).enumerate() {
                day.hours[i] = h.as_f64().unwrap_or(0.0);
            }
            for (id, p) in d.get("apps").and_then(|x| x.as_object()).into_iter().flatten() {
                if let (Some(n), Some(s)) = (p.get(0).and_then(|x| x.as_str()), p.get(1).and_then(|x| x.as_f64())) {
                    day.apps.insert(id.clone(), (n.to_string(), s));
                }
            }
            a.days.insert(k.clone(), day);
        }
        a
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUse {
    pub id: String,
    pub name: String,
    pub secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayUse {
    pub secs: u64,
    pub hours: Option<[u64; 24]>,
    pub unlocks: Option<u64>,
    pub notifs: Option<u64>,
    pub apps: Vec<AppUse>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub plat: String,
    pub days: BTreeMap<String, DayUse>,
}

/// Every device's screen time as this computer shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Board {
    pub devices: BTreeMap<String, Device>,
}

fn valid_day(d: &str) -> bool {
    d.len() == 10 && NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()
}

impl Board {
    pub const KEEP_DAYS: usize = 30;

    /// A `screen_time` message from device `id`. False = it didn't parse (nothing changed).
    pub fn apply(&mut self, id: &str, name: &str, plat: &str, m: &Value) -> bool {
        let Some(arr) = (m.t() == Some("screen_time")).then(|| m.get("days").and_then(|d| d.as_array())).flatten() else { return false };
        let mut days = Vec::new();
        for o in arr.iter().rev().take(31).rev() {
            let (Some(day), Some(s)) = (o.s("day").filter(|d| valid_day(d)), o.u("s")) else { return false };
            let hours = o.get("hours").and_then(|h| h.as_array()).filter(|h| h.len() == 24).map(|h| {
                let mut a = [0u64; 24];
                for (i, v) in h.iter().enumerate() {
                    a[i] = v.as_u64().unwrap_or(0).min(3600);
                }
                a
            });
            let apps = o
                .get("apps")
                .and_then(|a| a.as_array())
                .into_iter()
                .flatten()
                .take(50)
                .filter_map(|a| {
                    let id = a.s("id").filter(|i| !i.is_empty() && i.len() <= 200)?;
                    let name: String = a.s("name").map(str::trim).filter(|n| !n.is_empty()).unwrap_or(id).chars().take(80).collect();
                    Some(AppUse { id: id.into(), name, secs: a.u("s").unwrap_or(0).min(86_400) })
                })
                .collect();
            days.push((day.to_string(), DayUse { secs: s.min(86_400), hours, unlocks: o.u("unlocks").map(|u| u.min(100_000)), notifs: o.u("notifs").map(|n| n.min(1_000_000)), apps }));
        }
        let dev = self.devices.entry(id.into()).or_default();
        if !name.is_empty() {
            dev.name = name.into();
        }
        if !plat.is_empty() {
            dev.plat = plat.into();
        }
        for (k, d) in days {
            dev.days.insert(k, d);
        }
        while dev.days.len() > Self::KEEP_DAYS {
            let first = dev.days.keys().next().cloned().unwrap_or_default();
            dev.days.remove(&first);
        }
        true
    }

    pub fn forget(&mut self, id: &str) {
        self.devices.remove(id);
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        for (id, d) in &self.devices {
            let days: Vec<Value> = d
                .days
                .iter()
                .map(|(k, u)| {
                    let mut o = json!({"day": k, "s": u.secs, "apps": u.apps.iter().map(|a| json!({"id": a.id, "name": a.name, "s": a.secs})).collect::<Vec<_>>()});
                    if let Some(h) = u.hours {
                        o["hours"] = json!(h.to_vec());
                    }
                    if let Some(x) = u.unlocks {
                        o["unlocks"] = json!(x);
                    }
                    if let Some(x) = u.notifs {
                        o["notifs"] = json!(x);
                    }
                    o
                })
                .collect();
            m.insert(id.clone(), json!({"name": d.name, "plat": d.plat, "msg": {"t": "screen_time", "days": days}}));
        }
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Board {
        let mut b = Board::default();
        for (id, d) in v.as_object().into_iter().flatten() {
            if let Some(m) = d.get("msg") {
                b.apply(id, d.s("name").unwrap_or(""), d.s("plat").unwrap_or(""), m);
            }
        }
        b
    }
}

/// "4h 12m", "35m", "under a minute".
pub fn amount(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    match (h, m) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn time_is_split_by_hour_and_day_and_long_gaps_never_count() {
        let mut a = Accumulator::default();
        a.add("firefox", "Firefox", at(10, 23, 30), at(11, 0, 15));
        let d10 = &a.days["2026-12-10"];
        assert_eq!((d10.secs, d10.hours[23]), (1800.0, 1800.0));
        assert_eq!(a.days["2026-12-11"].hours[0], 900.0);
        a.add("code", "Code", at(11, 9, 0), at(11, 14, 0));
        assert_eq!(a.days["2026-12-11"].secs, 900.0, "over four hours at once: a missed sleep, not counted");
        let m = a.message(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(), 14, 20);
        assert_eq!(m["days"].as_array().unwrap().len(), 2);
        assert_eq!(m["days"][1]["apps"][0], json!({"id":"firefox","name":"Firefox","s":900}));
        assert_eq!(Accumulator::from_json(&a.to_json()), a);
        a.prune(1);
        assert_eq!(a.days.keys().collect::<Vec<_>>(), ["2026-12-11"]);
    }

    #[test]
    fn the_board_keeps_clamps_and_replaces_days() {
        let mut b = Board::default();
        let msg = json!({"t":"screen_time","days":[{"day":"2026-12-10","s":99999,"hours":[4000,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
            "unlocks":41,"apps":[{"id":"com.whatsapp","name":"WhatsApp","s":5400},{"id":"","s":1}]}]});
        assert!(b.apply("p", "Pixel", "android", &msg));
        let d = &b.devices["p"].days["2026-12-10"];
        assert_eq!((d.secs, d.hours.unwrap()[0], d.unlocks, d.apps.len()), (86_400, 3600, Some(41), 1));
        assert!(b.apply("p", "", "", &json!({"t":"screen_time","days":[{"day":"2026-12-10","s":60}]})));
        assert_eq!(b.devices["p"].days["2026-12-10"].secs, 60, "sent again: replaced");
        assert!(!b.apply("p", "", "", &json!({"t":"screen_time","days":[{"day":"bad","s":1}]})));
        assert_eq!(Board::from_json(&b.to_json()), b);
        assert_eq!((amount(30), amount(35 * 60), amount(4 * 3600 + 12 * 60), amount(7200)), ("under a minute".into(), "35m".into(), "4h 12m".into(), "2h".into()));
    }
}
