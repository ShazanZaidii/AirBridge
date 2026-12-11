//! What's being used on a Wayland desktop, for this computer's screen time (§15). Wayland gives apps no window list, so
//! this takes what each kind of desktop offers:
//! - the app in front: the wlr foreign-toplevel protocol (Sway, Hyprland, labwc, river, Wayfire, niri…), on KDE Plasma a
//!   small KWin script that tells AirBridge over D-Bus whenever another window comes to the front ([`kwin`]). GNOME
//!   tells no app which window is in front: there the time is counted without the apps.
//! - idle time: the ext-idle-notify protocol (most compositors, KDE included), on GNOME Mutter's IdleMonitor.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use wayland_backend::client::ObjectId;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1, ext_idle_notifier_v1};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{zwlr_foreign_toplevel_handle_v1, zwlr_foreign_toplevel_manager_v1};

#[derive(Default)]
struct Top {
    app_id: String,
    activated: bool,
    pending_app_id: Option<String>,
    pending_activated: Option<bool>,
}

#[derive(Default)]
struct Shared {
    tops: HashMap<ObjectId, Top>,
    /// Idle past each threshold (ext-idle-notify), in the order given.
    idle: Vec<bool>,
}

struct State {
    shared: Arc<Mutex<Shared>>,
}

/// The Wayland compositor's own sources: which of the two it has, and what they say.
pub struct WaylandActivity {
    shared: Arc<Mutex<Shared>>,
    pub has_front: bool,
    pub has_idle: bool,
    thresholds: Vec<u64>,
}

impl WaylandActivity {
    /// Connects and binds what the compositor offers; `None` when it offers neither.
    pub fn open(idle_secs: u64) -> Option<WaylandActivity> {
        Self::open_with(&[idle_secs], true)
    }

    /// Idle past each of `thresholds` (seconds), and the app in front when `front`.
    pub fn open_with(thresholds: &[u64], front: bool) -> Option<WaylandActivity> {
        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let shared = Arc::new(Mutex::new(Shared { idle: vec![false; thresholds.len()], ..Default::default() }));
        let manager = if front { globals.bind::<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, ()).ok() } else { None };
        let notifier = globals.bind::<ext_idle_notifier_v1::ExtIdleNotifierV1, _, _>(&qh, 1..=1, ()).ok();
        let seat = globals.bind::<wl_seat::WlSeat, _, _>(&qh, 1..=1, ()).ok();
        let has_idle = match (&notifier, &seat) {
            (Some(n), Some(s)) if !thresholds.is_empty() => {
                for (i, t) in thresholds.iter().enumerate() {
                    n.get_idle_notification((t * 1000).min(u32::MAX as u64) as u32, s, &qh, i);
                }
                true
            }
            _ => false,
        };
        let has_front = manager.is_some();
        if !has_front && !has_idle {
            return None;
        }
        let mut state = State { shared: shared.clone() };
        queue.roundtrip(&mut state).ok()?;
        std::thread::Builder::new()
            .name("wayland-activity".into())
            .spawn(move || {
                let _keep = (manager, notifier, seat);
                while queue.blocking_dispatch(&mut state).is_ok() {}
            })
            .ok()?;
        Some(WaylandActivity { shared, has_front, has_idle, thresholds: thresholds.to_vec() })
    }

    /// Seconds idle as far as the thresholds go: 0 while in use, else the longest threshold passed.
    pub fn idle_secs(&self) -> Option<u64> {
        let s = self.shared.lock().unwrap();
        self.has_idle.then(|| self.thresholds.iter().zip(&s.idle).filter(|(_, i)| **i).map(|(t, _)| *t).max().unwrap_or(0))
    }

    /// The app id of the window in front.
    pub fn front(&self) -> Option<String> {
        let s = self.shared.lock().unwrap();
        s.tops.values().find(|t| t.activated && !t.app_id.is_empty()).map(|t| t.app_id.clone())
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ext_idle_notifier_v1::ExtIdleNotifierV1, ()> for State {
    fn event(_: &mut Self, _: &ext_idle_notifier_v1::ExtIdleNotifierV1, _: ext_idle_notifier_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, usize> for State {
    fn event(state: &mut Self, _: &ext_idle_notification_v1::ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
        let idle = match event {
            ext_idle_notification_v1::Event::Idled => true,
            ext_idle_notification_v1::Event::Resumed => false,
            _ => return,
        };
        if let Some(slot) = state.shared.lock().unwrap().idle.get_mut(*i) {
            *slot = idle;
        }
    }
}

impl Dispatch<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(state: &mut Self, _: &zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, event: zwlr_foreign_toplevel_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.shared.lock().unwrap().tops.insert(toplevel.id(), Top::default());
        }
    }

    event_created_child!(State, zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(state: &mut Self, handle: &zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, event: zwlr_foreign_toplevel_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let mut s = state.shared.lock().unwrap();
        match event {
            Event::Closed => {
                s.tops.remove(&handle.id());
                handle.destroy();
            }
            e => {
                let top = s.tops.entry(handle.id()).or_default();
                match e {
                    Event::AppId { app_id } => top.pending_app_id = Some(app_id),
                    Event::State { state } => top.pending_activated = Some(activated(&state)),
                    Event::Done => {
                        if let Some(a) = top.pending_app_id.take() {
                            top.app_id = a;
                        }
                        if let Some(a) = top.pending_activated.take() {
                            top.activated = a;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The toplevel's state array (native-endian u32s) holds "activated" (2).
pub fn activated(state: &[u8]) -> bool {
    state.chunks_exact(4).any(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == 2)
}

/// An app id (Wayland's, or a window class) → (id, a name to show): the name from the app's .desktop file when there is
/// one ("org.gnome.Nautilus" → "Files"), else the id made readable ("org.mozilla.firefox" → "Firefox").
pub fn app_of_id(app_id: &str) -> Option<(String, String)> {
    let id = app_id.trim();
    if id.is_empty() {
        return None;
    }
    let name = desktop_name(id).unwrap_or_else(|| readable(id));
    Some((id.to_lowercase(), name))
}

/// "org.mozilla.firefox" → "Firefox", "code-oss" → "Code Oss".
pub fn readable(id: &str) -> String {
    let last = if id.matches('.').count() >= 2 { id.rsplit('.').next().unwrap_or(id) } else { id };
    last.split(['-', '_', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn desktop_name(id: &str) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(n) = map.get(id) {
        return n.clone();
    }
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    let user = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")));
    if let Some(user) = user {
        dirs.push(user.join("applications"));
        dirs.push(user.join("flatpak/exports/share/applications"));
    }
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(data.split(':').filter(|d| !d.is_empty()).map(|d| std::path::Path::new(d).join("applications")));
    dirs.push("/var/lib/flatpak/exports/share/applications".into());
    let found = dirs.iter().find_map(|d| {
        [format!("{id}.desktop"), format!("{}.desktop", id.to_lowercase())]
            .iter()
            .find_map(|f| std::fs::read_to_string(d.join(f)).ok())
            .and_then(|text| desktop_entry_name(&text))
    });
    map.insert(id.to_string(), found.clone());
    found
}

/// The `Name=` of a .desktop file's [Desktop Entry] group.
pub fn desktop_entry_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry {
            if let Some(v) = line.strip_prefix("Name=") {
                let v = v.trim();
                return (!v.is_empty()).then(|| v.to_string());
            }
        }
    }
    None
}

/// KDE Plasma: KWin runs a tiny script that calls AirBridge over D-Bus with the window class whenever another window
/// comes to the front (the way window-tracking tools do it on Plasma; Plasma 5 and 6).
/// The desktop shell tells AirBridge what it won't tell apps: KWin through a script, GNOME Shell through AirBridge's
/// own small extension (assets/gnome-extension). Both call [`kwin::BUS_NAME`]: `Front(app)` for the app in front
/// (screen time) and, from GNOME, `Drag(on)` when a drag begins and ends anywhere (the drop dock).
pub mod kwin {
    use std::sync::{Arc, Mutex, OnceLock};

    pub const BUS_NAME: &str = "dev.airbridge.ScreenTime";
    const PLUGIN: &str = "airbridge-screen-time";
    pub const GNOME_UUID: &str = "airbridge@shazanzaidi.com";
    const GNOME_META: &str = include_str!("../assets/gnome-extension/metadata.json");
    const GNOME_JS: &str = include_str!("../assets/gnome-extension/extension.js");

    type DragFn = Box<dyn Fn(bool) + Send + Sync>;
    static DRAG: OnceLock<Mutex<Vec<DragFn>>> = OnceLock::new();
    static STARTED: OnceLock<Option<Arc<Mutex<String>>>> = OnceLock::new();

    /// Called with true when a drag begins anywhere on the desktop and false when it ends (GNOME, via the extension).
    pub fn on_drag(f: impl Fn(bool) + Send + Sync + 'static) {
        DRAG.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push(Box::new(f));
    }

    /// The script, calling back to [`BUS_NAME`].
    pub fn script() -> String {
        format!(
            r#"function tell(w) {{
    if (!w) return;
    callDBus("{BUS_NAME}", "/", "{BUS_NAME}", "Front", String(w.resourceClass || ""));
}}
var activated = workspace.windowActivated || workspace.clientActivated;
activated.connect(tell);
tell(workspace.activeWindow || workspace.activeClient);
"#
        )
    }

    struct Front(Arc<Mutex<String>>);

    #[zbus::interface(name = "dev.airbridge.ScreenTime")]
    impl Front {
        #[zbus(name = "Front")]
        fn front(&self, class: String) {
            *self.0.lock().unwrap() = class;
        }
        #[zbus(name = "Drag")]
        fn drag(&self, on: bool) {
            if let Some(fs) = DRAG.get() {
                for f in fs.lock().unwrap().iter() {
                    f(on);
                }
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Shell {
        Kde,
        Gnome,
    }

    fn shell() -> Option<Shell> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase();
        let parts: Vec<&str> = desktop.split(':').collect();
        if parts.contains(&"KDE") {
            Some(Shell::Kde)
        } else if parts.contains(&"GNOME") {
            Some(Shell::Gnome)
        } else {
            None
        }
    }

    /// Serves the callback and hooks the desktop shell in (once per process); the window class or app id in front
    /// from then on. None on desktops without either shell.
    pub fn start() -> Option<Arc<Mutex<String>>> {
        STARTED.get_or_init(start_once).clone()
    }

    fn start_once() -> Option<Arc<Mutex<String>>> {
        let sh = shell()?;
        let front = Arc::new(Mutex::new(String::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = front.clone();
        std::thread::Builder::new()
            .name("shell-front".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                    let _ = tx.send(false);
                    return;
                };
                rt.block_on(async move {
                    let ok = serve(shared, sh).await;
                    let _ = tx.send(ok.is_some());
                    if let Some(_conn) = ok {
                        std::future::pending::<()>().await;
                    }
                });
            })
            .ok()?;
        rx.recv_timeout(std::time::Duration::from_secs(10)).ok()?.then_some(front)
    }

    async fn serve(front: Arc<Mutex<String>>, sh: Shell) -> Option<zbus::Connection> {
        let conn = zbus::connection::Builder::session().ok()?.name(BUS_NAME).ok()?.serve_at("/", Front(front)).ok()?.build().await.ok()?;
        match sh {
            Shell::Kde => {
                let path = std::env::temp_dir().join(format!("airbridge-kwin-{}.js", std::process::id()));
                std::fs::write(&path, script()).ok()?;
                let scripting = zbus::Proxy::new(&conn, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting").await.ok()?;
                let _: Result<bool, _> = scripting.call("unloadScript", &(PLUGIN,)).await;
                let id: i32 = scripting.call("loadScript", &(path.to_string_lossy().to_string(), PLUGIN)).await.ok()?;
                let _: Result<(), _> = scripting.call("start", &()).await;
                let _ = std::fs::remove_file(&path);
                (id >= 0).then_some(conn)
            }
            Shell::Gnome => {
                install_gnome_extension();
                // Turns it on; GNOME loads a newly installed extension only at the next login on Wayland.
                if let Ok(ext) = zbus::Proxy::new(&conn, "org.gnome.Shell.Extensions", "/org/gnome/Shell/Extensions", "org.gnome.Shell.Extensions").await {
                    let _: Result<bool, _> = ext.call("EnableExtension", &(GNOME_UUID,)).await;
                }
                Some(conn)
            }
        }
    }

    /// Where GNOME looks for this user's extensions.
    pub fn gnome_extension_dir() -> Option<std::path::PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")))?;
        Some(base.join("gnome-shell/extensions").join(GNOME_UUID))
    }

    /// Writes (or updates) the extension's two files.
    pub fn install_gnome_extension() -> bool {
        let Some(dir) = gnome_extension_dir() else { return false };
        if std::fs::create_dir_all(&dir).is_err() {
            return false;
        }
        let write = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::read_to_string(&p).ok().as_deref() == Some(body) || std::fs::write(&p, body).is_ok()
        };
        write("metadata.json", GNOME_META) && write("extension.js", GNOME_JS)
    }
}

/// GNOME: Mutter's idle time over D-Bus (GNOME has no ext-idle-notify).
pub mod gnome {
    pub struct IdleMonitor {
        rt: tokio::runtime::Runtime,
        proxy: zbus::Proxy<'static>,
    }

    impl IdleMonitor {
        pub fn open() -> Option<IdleMonitor> {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            let proxy = rt.block_on(async {
                let conn = zbus::Connection::session().await.ok()?;
                let p = zbus::Proxy::new(&conn, "org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core", "org.gnome.Mutter.IdleMonitor").await.ok()?;
                let _: u64 = p.call("GetIdletime", &()).await.ok()?;
                Some(p)
            })?;
            Some(IdleMonitor { rt, proxy })
        }

        pub fn idle_secs(&self) -> Option<u64> {
            let ms: u64 = self.rt.block_on(self.proxy.call("GetIdletime", &())).ok()?;
            Some(ms / 1000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activated_state() {
        let mut v = Vec::new();
        for s in [0u32, 2] {
            v.extend_from_slice(&s.to_ne_bytes());
        }
        assert!(activated(&v));
        assert!(!activated(&1u32.to_ne_bytes()));
        assert!(!activated(&[]));
    }

    #[test]
    fn ids_become_names() {
        assert_eq!(readable("org.mozilla.firefox"), "Firefox");
        assert_eq!(readable("code-oss"), "Code Oss");
        assert_eq!(readable("foot"), "Foot");
        assert_eq!(readable("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(app_of_id("  "), None);
    }

    #[test]
    fn desktop_file_names() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n[Desktop Action new]\nName=New Window\n";
        assert_eq!(desktop_entry_name(text), Some("Files".into()));
        assert_eq!(desktop_entry_name("[Desktop Action x]\nName=Nope\n"), None);
    }

    #[test]
    fn kwin_script_calls_back() {
        let s = kwin::script();
        assert!(s.contains("callDBus(\"dev.airbridge.ScreenTime\""));
        assert!(s.contains("windowActivated || workspace.clientActivated"));
    }
}
