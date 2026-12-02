//! "Start when you log in": the freedesktop autostart standard, honoured by GNOME, KDE, Xfce, Cinnamon, MATE, LXQt
//! and the rest. One file in `$XDG_CONFIG_HOME/autostart` (else `~/.config/autostart`).

use std::io;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "airbridge.desktop";

pub fn default_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("autostart")
}

/// The desktop entry that starts `exec` at login, in the background.
pub fn entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=AirBridge\nComment=Clipboard, files, one keyboard and mouse, and screens across your devices\nExec=\"{}\" --background\nIcon=airbridge\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec.replace('"', "\\\"")
    )
}

pub fn enabled(dir: &Path) -> bool {
    dir.join(FILE_NAME).is_file()
}

pub fn set(dir: &Path, on: bool, exec: &str) -> io::Result<()> {
    let path = dir.join(FILE_NAME);
    if on {
        std::fs::create_dir_all(dir)?;
        std::fs::write(path, entry(exec))
    } else {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_and_off() {
        let d = tempfile::tempdir().unwrap();
        assert!(!enabled(d.path()));
        set(d.path(), true, "/opt/AirBridge/airbridge").unwrap();
        assert!(enabled(d.path()));
        let text = std::fs::read_to_string(d.path().join(FILE_NAME)).unwrap();
        assert!(text.contains("Exec=\"/opt/AirBridge/airbridge\" --background"));
        set(d.path(), false, "").unwrap();
        set(d.path(), false, "").unwrap();
        assert!(!enabled(d.path()), "turning off twice is fine");
    }
}
