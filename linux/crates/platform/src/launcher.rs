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
        "[Desktop Entry]\nType=Application\nName=AirBridge\nGenericName=Device bridge\nComment=Clipboard, files, one keyboard and mouse, and screens across your devices\nExec=\"{exec}\"\nIcon=airbridge\nTerminal=false\nCategories=Network;Utility;\nKeywords=phone;clipboard;mirror;share;keyboard;mouse;\nStartupNotify=true\nStartupWMClass=airbridge\nSingleMainWindow=true\n"
    )
}

/// Writes the entry and the app icon (`icon_png`, 256 px) under `data` when the entry is missing or names another program
/// path. True when written.
pub fn install(data: &Path, exec: &str, icon_png: &[u8]) -> io::Result<bool> {
    let apps = data.join("applications");
    let file = apps.join(FILE_NAME);
    let want = entry(exec);
    if fs::read_to_string(&file).ok().as_deref() == Some(want.as_str()) {
        return Ok(false);
    }
    fs::create_dir_all(&apps)?;
    fs::write(&file, want)?;
    let icons = data.join("icons/hicolor/256x256/apps");
    fs::create_dir_all(&icons)?;
    fs::write(icons.join("airbridge.png"), icon_png)?;
    // An older drawn icon would win over the PNG in the theme.
    let _ = fs::remove_file(data.join("icons/hicolor/scalable/apps/airbridge.svg"));
    // The desktop's icon cache, so menus pick the icon up now (missing tool: they rescan on their own).
    let _ = std::process::Command::new("gtk-update-icon-cache").args(["-f", "-t"]).arg(data.join("icons/hicolor")).output();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_once_and_again_when_moved() {
        let d = tempfile::tempdir().unwrap();
        assert!(install(d.path(), "/opt/AirBridge/airbridge", b"png").unwrap());
        assert!(!install(d.path(), "/opt/AirBridge/airbridge", b"png").unwrap(), "unchanged: not written again");
        let text = fs::read_to_string(d.path().join("applications/airbridge.desktop")).unwrap();
        assert!(text.contains("Exec=\"/opt/AirBridge/airbridge\"\n") && text.contains("Icon=airbridge"));
        assert!(d.path().join("icons/hicolor/256x256/apps/airbridge.png").exists());
        assert!(install(d.path(), "/home/me/airbridge", b"png").unwrap(), "moved: written again");
    }
}
