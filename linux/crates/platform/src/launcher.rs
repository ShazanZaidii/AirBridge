//! The app-menu entry: a freedesktop desktop entry in `~/.local/share/applications` and an icon in the hicolor theme, so
//! AirBridge shows up in every desktop's app menu and search (GNOME, KDE, Xfce, Cinnamon…) even when it was started as a
//! plain binary. Written again when the program moves.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "airbridge.desktop";

/// `$XDG_DATA_HOME`, else `~/.local/share`.
pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"))
}

/// The desktop entry that opens AirBridge (`exec` is the program's path).
pub fn entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=AirBridge\nGenericName=Device bridge\nComment=Clipboard, files, one keyboard and mouse, and screens across your devices\nExec=\"{exec}\"\nIcon=airbridge\nTerminal=false\nCategories=Network;Utility;\nKeywords=phone;clipboard;mirror;share;keyboard;mouse;\nStartupNotify=true\nSingleMainWindow=true\n"
    )
}

/// The app icon: a white bridge arch on a charcoal rounded square (the look of the other AirBridge apps).
pub const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><rect x="8" y="8" width="112" height="112" rx="26" fill="#1c1c1e"/><rect x="8.5" y="8.5" width="111" height="111" rx="25.5" fill="none" stroke="#ffffff" stroke-opacity="0.12"/><path d="M30 84 A34 34 0 0 1 98 84 L84 84 A20 20 0 0 0 44 84 Z" fill="#ffffff"/><rect x="22" y="84" width="84" height="10" rx="3" fill="#ffffff"/></svg>"##;

/// Writes the entry and the icon under `data` when they are missing or name another program path. True when written.
pub fn install(data: &Path, exec: &str) -> io::Result<bool> {
    let apps = data.join("applications");
    let file = apps.join(FILE_NAME);
    let want = entry(exec);
    if fs::read_to_string(&file).ok().as_deref() == Some(want.as_str()) {
        return Ok(false);
    }
    fs::create_dir_all(&apps)?;
    fs::write(&file, want)?;
    let icons = data.join("icons/hicolor/scalable/apps");
    fs::create_dir_all(&icons)?;
    fs::write(icons.join("airbridge.svg"), ICON_SVG)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_once_and_again_when_moved() {
        let d = tempfile::tempdir().unwrap();
        assert!(install(d.path(), "/opt/AirBridge/airbridge").unwrap());
        assert!(!install(d.path(), "/opt/AirBridge/airbridge").unwrap(), "unchanged: not written again");
        let text = fs::read_to_string(d.path().join("applications/airbridge.desktop")).unwrap();
        assert!(text.contains("Exec=\"/opt/AirBridge/airbridge\"\n") && text.contains("Icon=airbridge"));
        assert!(d.path().join("icons/hicolor/scalable/apps/airbridge.svg").exists());
        assert!(install(d.path(), "/home/me/airbridge").unwrap(), "moved: written again");
    }
}
