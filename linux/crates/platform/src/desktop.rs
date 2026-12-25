//! What a shortcut button (protocol.md §8.5 actions) means on the desktop this computer runs. Linux desktops differ:
//! GNOME uses Super, Xfce has its own tools, KDE its own keys. Each action becomes either a key chord or the
//! desktop's own command; a command that isn't installed falls back to the keys.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Kde,
    Xfce,
    Cinnamon,
    Mate,
    Other,
}

impl Desktop {
    /// From `XDG_CURRENT_DESKTOP` ("ubuntu:GNOME", "KDE", "XFCE", "X-Cinnamon", "MATE", …).
    pub fn from_env_value(v: &str) -> Desktop {
        let v = v.to_ascii_lowercase();
        if v.contains("gnome") || v.contains("unity") || v.contains("pop") {
            Desktop::Gnome
        } else if v.contains("kde") || v.contains("plasma") {
            Desktop::Kde
        } else if v.contains("xfce") {
            Desktop::Xfce
        } else if v.contains("cinnamon") {
            Desktop::Cinnamon
        } else if v.contains("mate") {
            Desktop::Mate
        } else {
            Desktop::Other
        }
    }

    pub fn detect() -> Desktop {
        Desktop::from_env_value(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
    }
}

/// How to carry out an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Press these evdev keys together, release in reverse.
    Keys(Vec<u16>),
    /// Run this program with these arguments (in the background).
    Run(Vec<&'static str>),
}

// evdev codes
const SUPER: u16 = 125;
const CTRL: u16 = 29;
const ALT: u16 = 56;
const SHIFT: u16 = 42;
const TAB: u16 = 15;
const SPACE: u16 = 57;
const LEFT: u16 = 105;
const RIGHT: u16 = 106;
const UP: u16 = 103;
const DOWN: u16 = 108;
const PAGE_UP: u16 = 104;
const PAGE_DOWN: u16 = 109;
const PRINT: u16 = 99;
const F1: u16 = 59;
const F2: u16 = 60;
const A: u16 = 30;
const C: u16 = 46;
const D: u16 = 32;
const L: u16 = 38;
const N: u16 = 49;
const S: u16 = 31;
const V: u16 = 47;
const W: u16 = 17;

fn keys(k: &[u16]) -> Option<Act> {
    Some(Act::Keys(k.to_vec()))
}

/// The desktop's own way first; `installed` says whether a program is there (else its keys are used).
pub fn action(d: Desktop, name: &str, installed: &dyn Fn(&str) -> bool) -> Option<Act> {
    let run = |cmd: &[&'static str], fallback: Option<Act>| -> Option<Act> {
        if installed(cmd[0]) { Some(Act::Run(cmd.to_vec())) } else { fallback }
    };
    // The same everywhere.
    match name {
        "vol_up" => return keys(&[115]),
        "vol_down" => return keys(&[114]),
        "vol_mute" => return keys(&[113]),
        "media_play_pause" => return keys(&[164]),
        "media_next" => return keys(&[163]),
        "media_prev" => return keys(&[165]),
        "brightness_up" => return keys(&[225]),
        "brightness_down" => return keys(&[224]),
        "copy" => return keys(&[CTRL, C]),
        "paste" => return keys(&[CTRL, V]),
        "zoom_in" => return keys(&[CTRL, 13]),
        "zoom_out" => return keys(&[CTRL, 12]),
        "app_expose" => return keys(&[ALT, TAB]), // switch to the previous window
        _ => {}
    }
    match d {
        Desktop::Gnome | Desktop::Other => match name {
            "mission_control" | "spotlight" => keys(&[SUPER]), // Activities overview, type to search
            "app_drawer" => keys(&[SUPER, A]),
            "notifications" => keys(&[SUPER, V]),
            "quick_settings" => keys(&[SUPER, S]),
            "desktop_left" => keys(&[SUPER, PAGE_UP]),
            "desktop_right" => keys(&[SUPER, PAGE_DOWN]),
            "show_desktop" => keys(&[SUPER, D]),
            "screenshot" => keys(&[PRINT]),
            "lock" => keys(&[SUPER, L]),
            _ => None,
        },
        Desktop::Kde => match name {
            "mission_control" => keys(&[SUPER, W]), // Overview
            "app_drawer" => keys(&[SUPER]),         // the application launcher
            "spotlight" => keys(&[ALT, SPACE]),     // KRunner
            "notifications" => keys(&[SUPER, N]),
            "quick_settings" => run(&["systemsettings"], None),
            "desktop_left" => run(
                &["gdbus", "call", "--session", "--dest", "org.kde.kglobalaccel", "--object-path", "/component/kwin",
                  "--method", "org.kde.kglobalaccel.Component.invokeShortcut", "Switch One Desktop to the Left"],
                keys(&[CTRL, ALT, LEFT]),
            ),
            "desktop_right" => run(
                &["gdbus", "call", "--session", "--dest", "org.kde.kglobalaccel", "--object-path", "/component/kwin",
                  "--method", "org.kde.kglobalaccel.Component.invokeShortcut", "Switch One Desktop to the Right"],
                keys(&[CTRL, ALT, RIGHT]),
            ),
            "show_desktop" => keys(&[SUPER, D]),
            "screenshot" => run(&["spectacle"], keys(&[PRINT])),
            "lock" => keys(&[SUPER, L]),
            _ => None,
        },
        Desktop::Xfce => match name {
            "mission_control" => run(&["xfdesktop", "--windowlist"], keys(&[ALT, TAB])),
            "app_drawer" => run(&["xfce4-appfinder"], keys(&[ALT, F2])),
            "spotlight" => run(&["xfce4-appfinder", "--collapsed"], keys(&[ALT, F2])),
            "notifications" => run(&["xfce4-notifyd-config"], None),
            "quick_settings" => run(&["xfce4-settings-manager"], None),
            "desktop_left" => keys(&[CTRL, ALT, LEFT]),
            "desktop_right" => keys(&[CTRL, ALT, RIGHT]),
            "show_desktop" => keys(&[CTRL, ALT, D]),
            "screenshot" => run(&["xfce4-screenshooter", "-r"], keys(&[PRINT])),
            "lock" => run(&["xflock4"], keys(&[CTRL, ALT, L])),
            _ => None,
        },
        Desktop::Cinnamon => match name {
            "mission_control" => keys(&[CTRL, ALT, UP]),  // Expo
            "app_drawer" | "spotlight" => keys(&[SUPER]), // the menu
            "quick_settings" => run(&["cinnamon-settings"], None),
            "desktop_left" => keys(&[CTRL, ALT, LEFT]),
            "desktop_right" => keys(&[CTRL, ALT, RIGHT]),
            "show_desktop" => keys(&[SUPER, D]),
            "screenshot" => keys(&[PRINT]),
            "lock" => keys(&[CTRL, ALT, L]),
            "notifications" => keys(&[CTRL, ALT, DOWN]), // window overview (Cinnamon has no notification list key)
            _ => None,
        },
        Desktop::Mate => match name {
            "mission_control" | "app_drawer" | "spotlight" => keys(&[ALT, F1]), // the main menu
            "quick_settings" => run(&["mate-control-center"], None),
            "desktop_left" => keys(&[CTRL, ALT, LEFT]),
            "desktop_right" => keys(&[CTRL, ALT, RIGHT]),
            "show_desktop" => keys(&[CTRL, ALT, D]),
            "screenshot" => keys(&[PRINT]),
            "lock" => keys(&[CTRL, ALT, L]),
            _ => None,
        },
    }
    .or(match name {
        // Nothing desktop-specific: the common default.
        "screenshot" => keys(&[SHIFT, PRINT]),
        _ => None,
    })
}

/// Whether a program is on `PATH`.
pub fn installed(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| Path::new(&d).join(name).is_file()))
}

/// Starts a program detached from AirBridge (its own session, no inherited output).
pub fn spawn(cmd: &[&str]) -> bool {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(cmd[0])
        .args(&cmd[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .is_ok()
}

/// Path to the user's KDE Portal Integration notification config (`xdg-desktop-portal-kde.notifyrc`).
pub fn kde_notifyrc_path() -> Option<std::path::PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(std::path::PathBuf::from(xdg).join("xdg-desktop-portal-kde.notifyrc"));
    }
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/xdg-desktop-portal-kde.notifyrc"))
}

/// Pure parser: true when `[Event/inputcapturestarted]` sets `Action=None` (or empty `Action=`).
pub fn parse_kde_notice_muted(content: &str) -> bool {
    let mut in_group = false;
    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_group = line == "[Event/inputcapturestarted]";
            continue;
        }
        if in_group {
            if let Some(val) = line.strip_prefix("Action=") {
                let v = val.trim();
                return v.is_empty() || v.eq_ignore_ascii_case("none");
            }
        }
    }
    false
}

/// Pure updater for `xdg-desktop-portal-kde.notifyrc`: sets `[Event/inputcapturestarted]` `Action=None` or `Action=Popup`
/// while preserving all other groups and keys.
pub fn update_kde_notice_config(content: &str, muted: bool) -> String {
    let value = if muted { "None" } else { "Popup" };
    let mut out: Vec<String> = Vec::new();
    let mut in_group = false;
    let mut seen_group = false;
    let mut replaced_action = false;
    for raw in content.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_group && !replaced_action {
                out.push(format!("Action={value}"));
                replaced_action = true;
            }
            in_group = trimmed == "[Event/inputcapturestarted]";
            if in_group {
                seen_group = true;
            }
            out.push(raw.to_string());
            continue;
        }
        if in_group && trimmed.starts_with("Action=") {
            out.push(format!("Action={value}"));
            replaced_action = true;
            continue;
        }
        out.push(raw.to_string());
    }
    if in_group && !replaced_action {
        out.push(format!("Action={value}"));
    } else if !seen_group {
        if !out.is_empty() && !out.last().is_some_and(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push("[Event/inputcapturestarted]".into());
        out.push(format!("Action={value}"));
    }
    let mut res = out.join("\n");
    if !res.ends_with('\n') {
        res.push('\n');
    }
    res
}

/// Whether KDE's "Input Capture Started" pop-up is currently muted in the user's KDE notification config.
pub fn kde_input_capture_notice_muted() -> bool {
    kde_notifyrc_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| parse_kde_notice_muted(&s))
}

/// Mutes or restores KDE's "Input Capture Started" pop-up (`xdg-desktop-portal-kde.notifyrc`) and asks KDE to re-read it.
pub fn set_kde_input_capture_notice_muted(muted: bool) -> bool {
    let Some(path) = kde_notifyrc_path() else { return false };
    let cur = std::fs::read_to_string(&path).unwrap_or_default();
    let next = update_kde_notice_config(&cur, muted);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, next).is_err() {
        return false;
    }
    // Notify KNotifications / xdg-desktop-portal-kde to reparse the notifyrc immediately without logging out.
    if installed("gdbus") {
        spawn(&[
            "gdbus", "emit", "--session",
            "--object-path", "/Config",
            "--signal", "org.kde.KConfig.notifyConfigChanged",
            "{'xdg-desktop-portal-kde.notifyrc': ['Event/inputcapturestarted']}",
        ]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_desktops() {
        assert_eq!(Desktop::from_env_value("ubuntu:GNOME"), Desktop::Gnome);
        assert_eq!(Desktop::from_env_value("KDE"), Desktop::Kde);
        assert_eq!(Desktop::from_env_value("XFCE"), Desktop::Xfce);
        assert_eq!(Desktop::from_env_value("X-Cinnamon"), Desktop::Cinnamon);
        assert_eq!(Desktop::from_env_value("MATE"), Desktop::Mate);
        assert_eq!(Desktop::from_env_value("sway"), Desktop::Other);
    }

    #[test]
    fn each_desktop_its_own_way() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        assert_eq!(action(Desktop::Gnome, "app_drawer", &all), Some(Act::Keys(vec![125, 30])));
        assert_eq!(action(Desktop::Xfce, "app_drawer", &all), Some(Act::Run(vec!["xfce4-appfinder"])));
        assert_eq!(action(Desktop::Xfce, "screenshot", &none), Some(Act::Keys(vec![99])), "tool missing: the key");
        assert_eq!(action(Desktop::Kde, "spotlight", &all), Some(Act::Keys(vec![56, 57])));
        assert_eq!(action(Desktop::Xfce, "quick_settings", &none), None, "nothing to fall back on: nothing");
        assert_eq!(action(Desktop::Mate, "copy", &all), Some(Act::Keys(vec![29, 46])));
        assert_eq!(action(Desktop::Other, "screenshot", &all), Some(Act::Keys(vec![99])));
        assert_eq!(action(Desktop::Gnome, "made_up", &all), None);
    }

    #[test]
    fn every_rail_button_does_something_everywhere() {
        // The phone's Linux rail (ScreenShortcuts.kt): each must map on every desktop when its tools are installed.
        let rail = ["mission_control", "app_expose", "desktop_left", "desktop_right", "app_drawer", "spotlight", "quick_settings", "screenshot", "lock"];
        let all = |_: &str| true;
        for d in [Desktop::Gnome, Desktop::Kde, Desktop::Xfce, Desktop::Cinnamon, Desktop::Mate, Desktop::Other] {
            for a in rail {
                if d == Desktop::Other && a == "quick_settings" {
                    continue;
                }
                assert!(action(d, a, &all).is_some(), "{d:?} {a}");
            }
        }
    }

    #[test]
    fn kde_input_capture_notice_config_round_trip() {
        assert!(!parse_kde_notice_muted(""));
        let muted = update_kde_notice_config("[Event/other]\nAction=Sound\n", true);
        assert!(parse_kde_notice_muted(&muted));
        assert!(muted.contains("[Event/other]\nAction=Sound\n"));
        assert!(muted.contains("[Event/inputcapturestarted]\nAction=None\n"));
        let restored = update_kde_notice_config(&muted, false);
        assert!(!parse_kde_notice_muted(&restored));
        assert!(restored.contains("[Event/other]\nAction=Sound\n"));
        assert!(restored.contains("[Event/inputcapturestarted]\nAction=Popup\n"));
    }
}
