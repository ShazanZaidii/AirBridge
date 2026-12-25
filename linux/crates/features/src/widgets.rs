//! What AirBridge's desktop widgets show (Batteries, Screen Time), like the Mac's and Windows' widgets: every connected
//! device's battery, its Bluetooth accessories and this computer's, and today's screen time summed across devices. Pure.

use crate::notif::{normalize_accessory_kind, BatteryAccessory};
use crate::screentime::{amount, Board};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// One device for the Batteries widget: its name, platform, battery (percent, charging), and connected accessories.
pub struct Dev<'a> {
    pub name: &'a str,
    pub plat: &'a str,
    pub battery: Option<(u8, bool)>,
    pub accessories: &'a [BatteryAccessory],
}

fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn build(devices: &[Dev], this: Option<(u8, bool)>, board: &Board, today: &str) -> Value {
    let mut batteries: Vec<Value> = devices
        .iter()
        .filter_map(|d| {
            let (pct, charging) = d.battery?;
            let kind = if matches!(d.plat, "android" | "ios") { "phone" } else { "computer" };
            Some(json!({"name": d.name, "kind": kind, "pct": pct.min(100), "charging": charging}))
        })
        .collect();
    if let Some((pct, charging)) = this {
        batteries.push(json!({"name": "This computer", "kind": "this", "pct": pct.min(100), "charging": charging}));
    }
    let mut seen_accessories: HashSet<String> = HashSet::new();
    for d in devices {
        for a in d.accessories {
            let name = a.name.trim();
            let norm = normalize_name(name);
            if norm.is_empty() || !seen_accessories.insert(norm) {
                continue;
            }
            let kind = normalize_accessory_kind(&a.kind);
            batteries.push(json!({
                "name": name,
                "kind": kind,
                "pct": a.pct.min(100),
                "charging": a.charging,
            }));
        }
    }

    let mut secs = 0u64;
    let mut counted = 0usize;
    let mut hours = [0u64; 24];
    let mut apps: HashMap<String, (String, u64)> = HashMap::new();
    for dev in board.devices.values() {
        let Some(day) = dev.days.get(today) else { continue };
        if day.secs == 0 {
            continue;
        }
        counted += 1;
        secs += day.secs;
        if let Some(h) = day.hours {
            for (a, b) in hours.iter_mut().zip(h) {
                *a += b;
            }
        }
        for a in &day.apps {
            let e = apps.entry(a.id.clone()).or_insert_with(|| (a.name.clone(), 0));
            e.1 += a.secs;
        }
    }
    let mut top: Vec<(String, u64)> = apps.into_values().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let most = top.first().map_or(1, |a| a.1.max(1)) as f64;
    let top_hour = (*hours.iter().max().unwrap_or(&0)).max(1) as f64;
    json!({
        "batteries": batteries,
        "screen_time": {
            "total": if secs > 0 { amount(secs) } else { String::new() },
            "devices": match counted { 0 => String::new(), 1 => "On 1 device".to_string(), n => format!("Across {n} devices") },
            "apps": top.iter().take(4).map(|(n, s)| json!({"name": n, "time": amount(*s), "frac": *s as f64 / most})).collect::<Vec<_>>(),
            "hours": hours.iter().map(|h| *h as f64 / top_hour).collect::<Vec<_>>(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acc(id: &str, name: &str, kind: &str, pct: u8, charging: bool) -> BatteryAccessory {
        BatteryAccessory { id: id.into(), name: name.into(), kind: kind.into(), pct, charging }
    }

    #[test]
    fn batteries_and_screen_time() {
        let mut board = Board::default();
        board.apply("P", "Pixel", "android", &json!({"t":"screen_time","days":[{"day":"2026-12-11","s":5400,"apps":[{"id":"wa","name":"WhatsApp","s":3000},{"id":"yt","name":"YouTube","s":2400}]}]}));
        board.apply("", "This computer", "linux", &json!({"t":"screen_time","days":[{"day":"2026-12-11","s":1800,"apps":[{"id":"firefox","name":"Firefox","s":1800}],"hours":[0,0,0,0,0,0,0,0,0,600,1200,0,0,0,0,0,0,0,0,0,0,0,0,0]}]}));
        let devs = [
            Dev { name: "Pixel", plat: "android", battery: Some((87, true)), accessories: &[] },
            Dev { name: "Desk", plat: "windows", battery: None, accessories: &[] },
            Dev { name: "Mac", plat: "macos", battery: Some((54, false)), accessories: &[] },
        ];
        let v = build(&devs, Some((72, false)), &board, "2026-12-11");
        let b = v["batteries"].as_array().unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0]["kind"], "phone");
        assert_eq!(b[1]["kind"], "computer");
        assert_eq!(b[2]["name"], "This computer");
        let st = &v["screen_time"];
        assert_eq!(st["total"], "2h");
        assert_eq!(st["devices"], "Across 2 devices");
        assert_eq!(st["apps"][0]["name"], "WhatsApp");
        assert_eq!(st["apps"][0]["frac"], 1.0);
        assert_eq!(st["hours"][10], 1.0);
    }

    #[test]
    fn accessories_included_and_deduplicated() {
        let phone_acc = [
            acc("1", "Sony WH-1000XM5", "headphones", 85, false),
            acc("2", "Pixel Watch", "watch", 62, true),
            acc("3", "Mystery Gear", "unknown_kind", 40, false),
        ];
        let mac_acc = [
            acc("9", "  sony   wh-1000xm5 ", "headphones", 80, false),
            acc("10", "AirPods Pro", "earbuds", 95, false),
        ];
        let desk_acc = [
            acc("11", "MX Master", "mouse", 70, false),
            acc("12", "  ", "keyboard", 50, false),
        ];
        let devs = [
            Dev { name: "Pixel", plat: "android", battery: Some((87, true)), accessories: &phone_acc },
            Dev { name: "Mac", plat: "macos", battery: Some((54, false)), accessories: &mac_acc },
            Dev { name: "Desk", plat: "windows", battery: None, accessories: &desk_acc },
        ];
        let v = build(&devs, Some((72, false)), &Board::default(), "2026-12-11");
        let b = v["batteries"].as_array().unwrap();
        // 3 devices (Pixel, Mac, This computer) + 5 unique accessories (Sony, Watch, Mystery Gear, AirPods Pro, MX Master)
        assert_eq!(b.len(), 8);
        assert_eq!(b[3]["name"], "Sony WH-1000XM5");
        assert_eq!(b[3]["kind"], "headphones");
        assert_eq!(b[3]["pct"], 85);
        assert_eq!(b[4]["name"], "Pixel Watch");
        assert_eq!(b[4]["kind"], "watch");
        assert_eq!(b[4]["charging"], true);
        assert_eq!(b[5]["name"], "Mystery Gear");
        assert_eq!(b[5]["kind"], "accessory");
        assert_eq!(b[6]["name"], "AirPods Pro");
        assert_eq!(b[6]["kind"], "earbuds");
        assert_eq!(b[7]["name"], "MX Master");
        assert_eq!(b[7]["kind"], "mouse");
    }

    #[test]
    fn nothing_yet() {
        let v = build(&[], None, &Board::default(), "2026-12-11");
        assert_eq!(v["batteries"].as_array().unwrap().len(), 0);
        assert_eq!(v["screen_time"]["total"], "");
        assert_eq!(v["screen_time"]["devices"], "");
    }
}
