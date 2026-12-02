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
    match UnixStream::connect(socket_path()) {
        Ok(mut s) => s.write_all(b"show\n").is_ok(),
        Err(_) => false,
    }
}

/// Listens for later starts; `show` runs (on a background thread) for each.
pub fn listen(show: impl Fn() + Send + 'static) {
    let path = socket_path();
    let _ = std::fs::remove_file(&path); // left by a crash: nobody answered it
    let Ok(listener) = UnixListener::bind(&path) else { return };
    let _ = std::thread::Builder::new().name("instance".into()).spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut buf = [0u8; 16];
            if s.read(&mut buf).is_ok_and(|n| buf[..n].starts_with(b"show")) {
                show();
            }
        }
    });
}
