//! One AirBridge per user: a second start (the app menu, a double click) asks the running one to show its window and
//! exits, instead of fighting it for the network ports. A Unix socket in `$XDG_RUNTIME_DIR` carries the request.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

fn socket_path() -> PathBuf {
    // $XDG_RUNTIME_DIR is this user's own (0700); without it, a per-user name in the temp directory.
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()) {
        Some(dir) => dir.join("airbridge.sock"),
        None => std::env::temp_dir().join(format!("airbridge-{}.sock", std::env::var("USER").unwrap_or_default())),
    }
}

/// Another AirBridge is running: it was asked to show its window. Call before starting anything.
pub fn already_running() -> bool {
    tell("show\n")
}

/// Asks the running AirBridge to send `paths` to the device `peer`. False when none is running.
pub fn send_files(peer: &str, paths: &[String]) -> bool {
    let mut line = format!("send\t{peer}");
    for p in paths {
        let abs = std::fs::canonicalize(p).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| p.clone());
        line.push('\t');
        line.push_str(&abs);
    }
    line.push('\n');
    tell(&line)
}

fn tell(line: &str) -> bool {
    match UnixStream::connect(socket_path()) {
        Ok(mut s) => s.write_all(line.as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// Listens for later starts; `show` runs (on a background thread) for each, `send(peer, paths)` for `--send-to`.
pub fn listen(show: impl Fn() + Send + 'static, send: impl Fn(String, Vec<std::path::PathBuf>) + Send + 'static) {
    let path = socket_path();
    let _ = std::fs::remove_file(&path); // left by a crash: nobody answered it
    let Ok(listener) = UnixListener::bind(&path) else { return };
    let _ = std::thread::Builder::new().name("instance".into()).spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut text = String::new();
            if s.read_to_string(&mut text).is_err() {
                continue;
            }
            let line = text.lines().next().unwrap_or("");
            if line == "show" {
                show();
            } else if let Some(rest) = line.strip_prefix("send\t") {
                let mut parts = rest.split('\t');
                if let Some(peer) = parts.next() {
                    send(peer.to_string(), parts.map(std::path::PathBuf::from).collect());
                }
            }
        }
    });
}
