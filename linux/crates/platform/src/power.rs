//! This computer's battery (a laptop's), from the kernel's power-supply class: for the devices that list batteries
//! (`dev_battery`, §14) and the desktop widgets. A desktop without one reports none.

use std::path::Path;

/// Percent and charging, from one power supply's `type`, `capacity`, `status` and `scope` files.
pub fn parse(kind: &str, capacity: &str, status: &str, scope: &str) -> Option<(u8, bool)> {
    // A wireless mouse or keyboard says scope "Device"; only the computer's own battery counts.
    if kind.trim() != "Battery" || scope.trim() == "Device" {
        return None;
    }
    let pct: u8 = capacity.trim().parse::<u32>().ok()?.min(100) as u8;
    let charging = matches!(status.trim(), "Charging" | "Full");
    Some((pct, charging))
}

/// The first system battery under `root` (normally /sys/class/power_supply).
pub fn read_from(root: &Path) -> Option<(u8, bool)> {
    let mut entries: Vec<_> = std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    entries.iter().find_map(|p| {
        let f = |n: &str| std::fs::read_to_string(p.join(n)).unwrap_or_default();
        parse(&f("type"), &f("capacity"), &f("status"), &f("scope"))
    })
}

pub fn battery() -> Option<(u8, bool)> {
    read_from(Path::new("/sys/class/power_supply"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_batteries_only() {
        assert_eq!(parse("Battery\n", "87\n", "Charging\n", ""), Some((87, true)));
        assert_eq!(parse("Battery", "100", "Full", "System"), Some((100, true)));
        assert_eq!(parse("Battery", "41", "Discharging", ""), Some((41, false)));
        assert_eq!(parse("Battery", "60", "Discharging", "Device"), None);
        assert_eq!(parse("Mains", "", "", ""), None);
        assert_eq!(parse("Battery", "x", "", ""), None);
    }

    #[test]
    fn reads_a_folder_like_sysfs() {
        let d = tempfile::tempdir().unwrap();
        let ac = d.path().join("AC");
        std::fs::create_dir(&ac).unwrap();
        std::fs::write(ac.join("type"), "Mains\n").unwrap();
        let bat = d.path().join("BAT0");
        std::fs::create_dir(&bat).unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        std::fs::write(bat.join("capacity"), "73\n").unwrap();
        std::fs::write(bat.join("status"), "Discharging\n").unwrap();
        assert_eq!(read_from(d.path()), Some((73, false)));
        assert_eq!(read_from(&d.path().join("none")), None);
    }
}
