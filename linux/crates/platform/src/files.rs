//! Choosing files to send: the desktop's own file chooser through the XDG desktop portal (GNOME, KDE, Xfce, Flatpak
//! and the rest), then zenity or kdialog when no portal answers. Empty when the user cancels.

use std::path::PathBuf;

pub async fn pick(title: &str) -> Vec<PathBuf> {
    use ashpd::desktop::file_chooser::SelectedFiles;
    let portal = async {
        let req = match SelectedFiles::open_file().title(title).multiple(true).send().await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("airbridge: no file chooser portal ({e}); trying zenity or kdialog");
                return None;
            }
        };
        match req.response() {
            Ok(files) => Some(files.uris().iter().filter_map(|u| u.to_file_path().ok()).collect::<Vec<_>>()),
            Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Some(Vec::new()),
            Err(e) => {
                eprintln!("airbridge: file chooser portal failed ({e}); trying zenity or kdialog");
                None
            }
        }
    };
    if let Some(paths) = portal.await {
        return paths;
    }
    for (cmd, args) in [("zenity", vec!["--file-selection", "--multiple", "--separator=\n", "--title"]), ("kdialog", vec!["--multiple", "--separate-output", "--getopenfilename", "."])] {
        let mut c = tokio::process::Command::new(cmd);
        c.args(&args);
        if cmd == "zenity" {
            c.arg(title);
        }
        if let Ok(out) = c.output().await {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
            }
            return Vec::new(); // the chooser opened and the user cancelled
        }
    }
    Vec::new()
}
