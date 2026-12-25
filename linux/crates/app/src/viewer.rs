//! Another device's screen in a window (protocol.md §8.7, this computer as `mirror_sink`): a phone, a Mac or a PC.
//! One window per device. Frames are decoded off the UI thread and only the newest picture is drawn; every frame is
//! acked so the source keeps the picture live. Clicks, scrolling and keys go back as ordinary control traffic; to a
//! computer, shortcuts keep their meaning (features::chords) and full screen can capture the whole keyboard.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use features::chords::KeyChords;
use features::view::{self, Phase, View};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use tokio::sync::mpsc::UnboundedSender;

use crate::service::Command;
use crate::ui::{MirrorDisplay, ViewerWindow};

enum In {
    Message(Value),
    Frame(Vec<u8>, Instant),
    Gone,
}

/// The open viewers, by device id: where the service hands their messages and frames.
static OPEN: Mutex<Option<HashMap<String, mpsc::Sender<In>>>> = Mutex::new(None);

fn with_open<R>(f: impl FnOnce(&mut HashMap<String, mpsc::Sender<In>>) -> R) -> R {
    f(OPEN.lock().unwrap().get_or_insert_with(HashMap::new))
}

/// A message from `peer` for its viewer; false when no viewer is open for it.
pub fn message(peer: &str, m: &Value) -> bool {
    with_open(|o| o.get(peer).map(|tx| tx.send(In::Message(m.clone())).is_ok())).unwrap_or(false)
}

/// A binary frame from `peer`; false when no viewer is open for it.
pub fn frame(peer: &str, f: Vec<u8>) -> bool {
    with_open(|o| o.get(peer).map(|tx| tx.send(In::Frame(f, Instant::now())).is_ok())).unwrap_or(false)
}

/// `peer`'s session ended.
pub fn gone(peer: &str) {
    with_open(|o| {
        if let Some(tx) = o.get(peer) {
            let _ = tx.send(In::Gone);
        }
    });
}

/// The source messages a viewer takes.
pub fn is_view_message(t: &str) -> bool {
    matches!(t, "mirror_info" | "mirror_wait" | "mirror_state" | "mirror_cursor" | "mirror_stop" | "error")
}

thread_local! {
    static WINDOWS: std::cell::RefCell<HashMap<String, ViewerWindow>> = std::cell::RefCell::new(HashMap::new());
}

/// Updates the Unlock button visibility on an open mirror window for `peer` (callable from any thread).
pub fn set_can_unlock(peer: &str, can: bool) {
    let peer = peer.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        WINDOWS.with(|ws| {
            if let Some(w) = ws.borrow().get(&peer) {
                w.set_can_unlock(can);
            }
        });
    });
}

/// Flashes a short notice in an open mirror window for `peer` (callable from any thread).
pub fn flash_hint(peer: &str, text: &str) {
    let (peer, text) = (peer.to_string(), text.to_string());
    let _ = slint::invoke_from_event_loop(move || {
        WINDOWS.with(|ws| {
            if let Some(w) = ws.borrow().get(&peer) {
                flash(w, &text);
            }
        });
    });
}

#[derive(Default)]
struct WantInner {
    w: u32,
    h: u32,
    hz: u32,
    display_id: Option<String>,
}

/// The size and display asked for: what the picture takes on this screen, in real pixels, that screen's refresh rate
/// (0 = not known), and the chosen display id on multi-display sources. Any thread.
#[derive(Clone, Default)]
struct Want(Arc<std::sync::Mutex<WantInner>>);

/// The refresh rate of the screen the window is on, in Hz; 0 when the desktop doesn't say. UI thread.
fn refresh_hz(win: &ViewerWindow) -> u32 {
    use slint::winit_030::WinitWindowAccessor;
    win.window()
        .with_winit_window(|w| w.current_monitor().and_then(|m| m.refresh_rate_millihertz()))
        .flatten()
        .map_or(0, |mhz| (mhz + 500) / 1000)
}

impl Want {
    /// Before anything is drawn: the window's own size, room left for either shape.
    fn fit(&self, win: &ViewerWindow) {
        let (sw, sh) = platform::window::screen_size().map_or((1920, 1200), |(w, h)| (w as u32, h as u32));
        let size = win.window().size();
        let mut n = self.0.lock().unwrap();
        n.w = size.width.clamp(640, sw.max(640));
        n.h = size.height.clamp(640, sh.max(640));
        n.hz = refresh_hz(win);
    }
    /// The window moved to another screen, maybe with another refresh rate. UI thread.
    fn screen(&self, win: &ViewerWindow) {
        self.0.lock().unwrap().hz = refresh_hz(win);
    }
    /// Pictures a second to ask for, as chosen (features::quality).
    fn fps(&self) -> u32 {
        let s = crate::settings::load(&net::store::default_dir());
        features::quality::fps(features::quality::rate(s.mirror_fps), self.0.lock().unwrap().hz)
    }
    /// True when it is another size (a pixel or two of rounding is the same one).
    fn set(&self, w: u32, h: u32) -> bool {
        let mut n = self.0.lock().unwrap();
        if w < 50 || h < 50 || (n.w.abs_diff(w) <= 3 && n.h.abs_diff(h) <= 3) {
            return false;
        }
        n.w = w;
        n.h = h;
        true
    }
    fn set_display(&self, id: Option<String>) {
        self.0.lock().unwrap().display_id = id.filter(|s| !s.is_empty());
    }
    /// Keeps the requested display across resizes/quality changes, clearing it if that display was unplugged.
    fn sync_display(&self, displays: &[view::DisplayInfo], current: Option<&str>) {
        let mut n = self.0.lock().unwrap();
        if let Some(req) = n.display_id.as_deref() {
            let present = if !displays.is_empty() {
                displays.iter().any(|d| d.id == req)
            } else {
                current == Some(req)
            };
            if !present {
                n.display_id = None;
            }
        }
    }
    fn start(&self) -> Value {
        let (nw, nh, display_id) = {
            let n = self.0.lock().unwrap();
            (n.w, n.h, n.display_id.clone())
        };
        let s = crate::settings::load(&net::store::default_dir());
        let (w, h) = features::quality::fit(nw, nh, features::quality::resolution(&s.mirror_resolution));
        view::start(w, h, self.fps(), display_id.as_deref())
    }
}

/// A device offers its screen (`mirror_offer`): its window opens, or starts over when it is still open from before.
pub fn offered(peer: &str, name: &str, plat: &str, commands: UnboundedSender<Command>) {
    let was_open = WINDOWS.with(|ws| ws.borrow().get(peer).map(|w| w.as_weak()));
    open(peer, name, plat, commands);
    if let Some(w) = was_open.and_then(|w| w.upgrade()) {
        w.invoke_retry();
    }
}

/// Opens (or brings forward) the window showing `peer`'s screen. UI thread.
pub fn open(peer: &str, name: &str, plat: &str, commands: UnboundedSender<Command>) {
    if let Some(w) = WINDOWS.with(|ws| ws.borrow().get(peer).map(|w| w.as_weak())) {
        if let Some(w) = w.upgrade() {
            let _ = w.show();
            platform::window::activate_own(name);
            return;
        }
    }
    let Ok(win) = ViewerWindow::new() else { return };
    words!(win);
    let computer = !matches!(plat, "android" | "ios");
    win.set_device_name(name.into());
    win.set_computer(computer);
    win.set_view_only(plat == "ios");
    win.set_can_unlock(crate::unlock::can_unlock(peer));
    win.set_aspect(if computer { 1.6 } else { 0.46 });
    fit_window(&win);
    let _ = commands.send(Command::MirrorViewing { peer: peer.to_string(), name: name.to_string(), open: true });
    let (tx, rx) = mpsc::channel();
    with_open(|o| o.insert(peer.to_string(), tx));
    let device = if computer { name.to_string() } else { "the phone".to_string() };
    let send = {
        let (c, p) = (commands.clone(), peer.to_string());
        move |m: Value| {
            // A Pro mirroring session takes the window's input, acks and stop (§8.9); otherwise the phone app does.
            #[cfg(target_os = "linux")]
            if crate::promirror::input(&p, &m) {
                return;
            }
            let _ = c.send(Command::Send { peer: p.clone(), msg: m });
        }
    };
    let want = Want::default();
    want.fit(&win);
    {
        let s = crate::settings::load(&net::store::default_dir());
        win.set_quality_res(features::quality::resolution(&s.mirror_resolution).into());
        win.set_quality_fps(features::quality::rate(s.mirror_fps) as i32);
        win.set_own_fps(features::quality::fps(0, refresh_hz(&win)) as i32);
    }
    #[cfg(target_os = "linux")]
    let pro = plat == "android" && crate::promirror::wanted(peer);
    #[cfg(not(target_os = "linux"))]
    let pro = false;
    if pro {
        #[cfg(target_os = "linux")]
        {
            let (c, p, want) = (commands.clone(), peer.to_string(), want.clone());
            let quality = (crate::settings::load(&net::store::default_dir()).mirror_resolution, want.fps());
            crate::promirror::start(peer, name, crate::promirror::ip_of(peer), quality, move || {
                // adb couldn't reach the phone: normal mirroring instead.
                let _ = c.send(Command::Send { peer: p, msg: want.start() });
            });
        }
    } else {
        send(want.start());
    }
    spawn_decoder(win.as_weak(), rx, send.clone(), want.clone(), device.clone(), computer);

    let input = Rc::new(std::cell::RefCell::new(Input::new(plat, computer)));
    {
        let (s, i) = (send.clone(), input.clone());
        win.on_pointer(move |kind, button, x, y| {
            let mut i = i.borrow_mut();
            let (x, y) = (x.clamp(0.0, 1.0) as f64, y.clamp(0.0, 1.0) as f64);
            if kind == 0 {
                i.held = true;
                s(json!({"t":"ptr_abs","x":x,"y":y}));
                s(json!({"t":"ptr_btn","b":button,"down":true}));
            } else {
                i.held = false;
                s(json!({"t":"ptr_abs","x":x,"y":y}));
                s(json!({"t":"ptr_btn","b":button,"down":false}));
            }
        });
    }
    {
        let (s, i) = (send.clone(), input.clone());
        win.on_moved(move |x, y| {
            let mut i = i.borrow_mut();
            // A computer's pointer follows the mouse (hover, cursor shapes); a phone's only while pressed. ≤ 120/s.
            if !(i.computer || i.held) || i.last_move.elapsed() < Duration::from_millis(8) {
                return;
            }
            i.last_move = Instant::now();
            s(json!({"t":"ptr_abs","x":x.clamp(0.0, 1.0),"y":y.clamp(0.0, 1.0)}));
        });
    }
    {
        let s = send.clone();
        // Slint: positive delta-y = content down (wheel up); the protocol: positive dy = scroll down.
        win.on_scroll(move |dx, dy| s(json!({"t":"ptr_scroll","dx":-dx,"dy":-dy,"px":true})));
    }
    let grab: Rc<std::cell::RefCell<Option<Capture>>> = Rc::default();
    let wayland_release = Rc::new(std::cell::RefCell::new(CtrlAlt::default()));
    let wl_escapes = std::cell::RefCell::new(Escapes::default());
    {
        let (s, i) = (send.clone(), input.clone());
        let (wl_grab, wl_release, wl_win) = (grab.clone(), wayland_release.clone(), win.as_weak());
        win.on_key(move |text, down, repeat| {
            let Some(hid) = keys::hid(&text) else { return };
            // Out of full screen, with or without the keyboard captured. (X11's capture takes the keys before they get here.)
            if !repeat && wl_escapes.borrow_mut().key(hid, down) {
                if let Some(w) = wl_win.upgrade().filter(|w| w.get_full()) {
                    for m in i.borrow_mut().release_all() {
                        s(m);
                    }
                    w.invoke_toggle_full();
                    return;
                }
            }
            if wl_grab.borrow().as_ref().is_some_and(|c| c.is_wayland()) && wl_release.borrow_mut().key(hid, down) {
                if let Some(w) = wl_win.upgrade() {
                    for m in i.borrow_mut().release_all() {
                        s(m);
                    }
                    w.invoke_release_keyboard();
                }
                return;
            }
            let printable = keys::printable(&text);
            for m in i.borrow_mut().key(hid, down, repeat, printable) {
                s(m);
            }
        });
    }
    let suspended = Rc::new(std::cell::Cell::new(false));
    // Full screen on a computer: capture the whole keyboard (when switched on in Settings); Ctrl+Alt gives it back.
    let update_capture = {
        let (w, grab, suspended, s, i, name) = (win.as_weak(), grab.clone(), suspended.clone(), send.clone(), input.clone(), name.to_string());
        Rc::new(move || {
            let Some(w) = w.upgrade() else { return };
            let want = computer && w.get_full() && !suspended.get() && crate::settings::load(&net::store::default_dir()).capture_keyboard;
            let have = grab.borrow().is_some();
            if want && !have {
                for m in i.borrow_mut().release_all() {
                    s(m);
                }
                // Wayland: ask the compositor for the shortcuts; the keys keep coming through the window.
                #[cfg(target_os = "linux")]
                if let Some(c) = wayland_inhibit(&w) {
                    *grab.borrow_mut() = Some(c);
                    flash(&w, &tr!("Keyboard captured: every shortcut goes there. Esc three times leaves full screen"));
                    return;
                }
                let (s2, weak) = (s.clone(), w.as_weak());
                let mut chords = Input::new_chords(&i.borrow().plat);
                let (mut ctrl_alt, mut escapes) = (CtrlAlt::default(), Escapes::default());
                let g = platform::window::KeyboardGrab::start(&name, move |evdev, down| {
                    let Some(hid) = keys::from_evdev(evdev) else { return };
                    if escapes.key(hid, down) {
                        let _ = weak.upgrade_in_event_loop(|w| if w.get_full() { w.invoke_toggle_full() });
                        return;
                    }
                    let out = match &mut chords {
                        Some(c) => c.key(hid, down).into_iter().map(|(h, d)| json!({"t":"key","hid":h,"down":d,"mods":c.mods()})).collect(),
                        None => vec![json!({"t":"key","hid":hid,"down":down,"mods":0})],
                    };
                    for m in out {
                        s2(m);
                    }
                    if ctrl_alt.key(hid, down) {
                        if let Some(c) = &mut chords {
                            for (h, _) in c.release_all() {
                                s2(json!({"t":"key","hid":h,"down":false,"mods":0}));
                            }
                        }
                        let _ = weak.upgrade_in_event_loop(|w| w.invoke_release_keyboard());
                    }
                });
                match g {
                    Some(g) => {
                        *grab.borrow_mut() = Some(Capture::X11(g));
                        flash(&w, &tr!("Keyboard captured: every shortcut goes there. Esc three times leaves full screen"));
                    }
                    None => {
                        eprintln!("airbridge: no keyboard capture on this desktop");
                        flash(&w, &tr!("This desktop doesn't let apps capture the keyboard; shortcuts stay here"))
                    }
                }
            } else if !want && have {
                grab.borrow_mut().take();
            }
        })
    };
    {
        let (u, suspended, w) = (update_capture.clone(), suspended.clone(), win.as_weak());
        win.on_release_keyboard(move || {
            suspended.set(true);
            u();
            if let Some(w) = w.upgrade() {
                flash(&w, &tr!("Keyboard given back. Click the screen to capture it again"));
            }
        });
    }
    {
        let (w, u, suspended) = (win.as_weak(), update_capture.clone(), suspended.clone());
        win.on_toggle_full(move || {
            if let Some(w) = w.upgrade() {
                w.set_full(!w.get_full());
                suspended.set(false);
                u();
            }
        });
    }
    {
        // A click takes the keyboard again after Ctrl+Alt gave it back.
        let (u, suspended) = (update_capture.clone(), suspended.clone());
        win.on_clicked(move || {
            if suspended.get() {
                suspended.set(false);
                u();
            }
        });
    }
    {
        let (s, want) = (send.clone(), want.clone());
        win.on_retry(move || s(want.start()));
    }
    {
        let (s, want, w) = (send.clone(), want.clone(), win.as_weak());
        win.on_select_display(move |id| {
            want.set_display(Some(id.to_string()));
            if let Some(w) = w.upgrade() {
                w.set_quality_open(false);
            }
            s(want.start());
        });
    }
    {
        let (c, p) = (commands.clone(), peer.to_string());
        win.on_unlock(move || {
            let _ = c.send(Command::Unlock { peer: p.clone() });
        });
    }
    {
        // Resolution or frame rate chosen: kept for every window, and this one asks again (Pro mirroring starts over).
        let (s, want, w, peer_id, name_s, c) = (send.clone(), want.clone(), win.as_weak(), peer.to_string(), name.to_string(), commands.clone());
        win.on_set_quality(move |res, fps| {
            let dir = net::store::default_dir();
            let mut st = crate::settings::load(&dir);
            st.mirror_resolution = features::quality::resolution(&res).to_string();
            st.mirror_fps = features::quality::rate(fps.max(0) as u32);
            crate::settings::save(&dir, &st);
            let Some(w) = w.upgrade() else { return };
            w.set_quality_res(st.mirror_resolution.as_str().into());
            w.set_quality_fps(st.mirror_fps as i32);
            w.set_quality_open(false);
            want.screen(&w);
            w.set_own_fps(features::quality::fps(0, want.0.lock().unwrap().hz) as i32);
            if pro {
                #[cfg(target_os = "linux")]
                {
                    let (c, p, want2) = (c.clone(), peer_id.clone(), want.clone());
                    let quality = (st.mirror_resolution.clone(), want.fps());
                    crate::promirror::restart(&peer_id, &name_s, crate::promirror::ip_of(&peer_id), quality, move || {
                        let _ = c.send(Command::Send { peer: p, msg: want2.start() });
                    });
                }
                let _ = (&c, &name_s, &peer_id);
            } else {
                s(want.start());
            }
        });
    }
    // The picture exactly as large as it is shown, pixel for pixel: asked for again once a new size has settled.
    {
        let (s, want, w) = (send.clone(), want.clone(), win.as_weak());
        let settle = Rc::new(slint::Timer::default());
        win.on_resized(move || {
            let (s, want, w) = (s.clone(), want.clone(), w.clone());
            settle.start(slint::TimerMode::SingleShot, Duration::from_millis(350), move || {
                let Some(w) = w.upgrade() else { return };
                let sf = w.window().scale_factor();
                let (pw, ph) = ((w.get_pic_width() * sf).round() as u32, (w.get_pic_height() * sf).round() as u32);
                if want.set(pw, ph) && w.get_streaming() && !pro {
                    s(want.start());
                }
            });
        });
    }
    // Closing (the bar's button or the desktop): stop the stream, give every key back.
    let close = {
        let (s, i, p, name_s, c, grab) = (send.clone(), input.clone(), peer.to_string(), name.to_string(), commands.clone(), grab.clone());
        Rc::new(move || {
            grab.borrow_mut().take();
            for m in i.borrow_mut().release_all() {
                s(m);
            }
            s(view::stop());
            let _ = c.send(Command::MirrorViewing { peer: p.clone(), name: name_s.clone(), open: false });
            with_open(|o| o.remove(&p));
            WINDOWS.with(|ws| ws.borrow_mut().remove(&p));
        })
    };
    {
        let c = close.clone();
        win.window().on_close_requested(move || {
            c();
            slint::CloseRequestResponse::HideWindow
        });
        let (c, w) = (close.clone(), win.as_weak());
        win.on_close_window(move || {
            c();
            if let Some(w) = w.upgrade() {
                let _ = w.hide();
            }
        });
    }
    {
        let w = win.as_weak();
        win.on_minimize(move || {
            if let Some(w) = w.upgrade() {
                w.window().set_minimized(true);
            }
        });
        // The bar moves the window (no title bar).
        let w = win.as_weak();
        win.on_start_drag(move || {
            use slint::winit_030::WinitWindowAccessor;
            if let Some(w) = w.upgrade() {
                w.window().with_winit_window(|ww| {
                    let _ = ww.drag_window();
                });
            }
        });
        // Maximise: a computer goes full screen; a phone grows to the largest size at its own shape, and back.
        let w = win.as_weak();
        win.on_maximize(move || {
            let Some(w) = w.upgrade() else { return };
            if w.get_computer() {
                w.invoke_toggle_full();
            } else {
                w.set_big(!w.get_big());
                fit_window(&w);
            }
        });
        let s = send.clone();
        win.on_action(move |name| s(json!({"t":"action","name":name.as_str()})));
    }
    let _ = win.show();
    WINDOWS.with(|ws| ws.borrow_mut().insert(peer.to_string(), win));
}

use std::rc::Rc;

/// How the whole keyboard is held for a full-screen view of a computer.
enum Capture {
    /// X11: an active keyboard grab (keys come from the grab, as physical keys).
    X11(#[allow(dead_code)] platform::window::KeyboardGrab),
    /// Wayland: the compositor passes its shortcuts to the window (keys keep coming through it).
    #[cfg(target_os = "linux")]
    Wayland(#[allow(dead_code)] platform::wayland_keys::ShortcutsInhibit),
}

impl Capture {
    fn is_wayland(&self) -> bool {
        #[cfg(target_os = "linux")]
        return matches!(self, Capture::Wayland(_));
        #[cfg(not(target_os = "linux"))]
        false
    }
}

/// The compositor's shortcut inhibitor for this window, when it runs on Wayland and the compositor offers it.
#[cfg(target_os = "linux")]
fn wayland_inhibit(w: &ViewerWindow) -> Option<Capture> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let handle = w.window().window_handle();
    let (win, disp) = match (handle.window_handle(), handle.display_handle()) {
        (Ok(win), Ok(disp)) => (win.as_raw(), disp.as_raw()),
        _ => {
            eprintln!("airbridge: no native window handle for keyboard capture");
            return None;
        }
    };
    let (RawWindowHandle::Wayland(win), RawDisplayHandle::Wayland(disp)) = (win, disp) else {
        return None; // X11: the keyboard grab instead
    };
    // SAFETY: the window's own live Wayland display and surface; the inhibitor is dropped before the window closes.
    match unsafe { platform::wayland_keys::ShortcutsInhibit::start(disp.display.as_ptr(), win.surface.as_ptr()) } {
        Ok(i) => {
            eprintln!("airbridge: asked the compositor for every shortcut (keyboard-shortcuts-inhibit)");
            Some(Capture::Wayland(i))
        }
        Err(e) => {
            eprintln!("airbridge: shortcuts stay with the desktop: {e}");
            None
        }
    }
}

/// The window at the picture's shape plus the bar: a phone about as tall as a Pixel 9 Pro shows (most of the screen's
/// height, "big" = all of it), a computer about two thirds of the screen wide. Kept on screen.
fn fit_window(w: &ViewerWindow) {
    if w.get_full() {
        return;
    }
    let sf = w.window().scale_factor();
    let (sw, sh) = platform::window::screen_size().map_or((1920.0, 1080.0), |(x, y)| (x as f32 / sf, y as f32 / sf));
    let aspect = w.get_aspect().max(0.1);
    let bar = 46.0;
    let (pw, ph) = if w.get_computer() {
        let pw = (sw * 0.66).min(1280.0);
        let ph = (pw / aspect).min(sh - bar - 80.0);
        (ph * aspect, ph)
    } else {
        let ph = if w.get_big() { sh - bar - 40.0 } else { (sh * 0.8 - bar).min(880.0) };
        let pw = (ph * aspect).min(sw - 40.0);
        (pw, pw / aspect)
    };
    w.window().set_size(slint::LogicalSize::new(pw.round(), (ph + bar).round()));
}

fn flash(w: &ViewerWindow, text: &str) {
    w.set_hint(text.into());
    let weak = w.as_weak();
    let shown = text.to_string();
    slint::Timer::single_shot(Duration::from_secs(4), move || {
        if let Some(w) = weak.upgrade() {
            if w.get_hint() == shown.as_str() {
                w.set_hint("".into());
            }
        }
    });
}

/// Esc three times within a second: out of full screen, keyboard and mouse back here. The first two still go over.
#[derive(Default)]
struct Escapes(Vec<Instant>);

impl Escapes {
    fn key(&mut self, hid: u32, down: bool) -> bool {
        if hid != 0x29 || !down {
            return false;
        }
        self.0.retain(|t| t.elapsed() < Duration::from_millis(900));
        self.0.push(Instant::now());
        let out = self.0.len() >= 3;
        if out {
            self.0.clear();
        }
        out
    }
}

/// Ctrl+Alt pressed and released with nothing else: give the keyboard back.
#[derive(Default)]
struct CtrlAlt {
    ctrl: bool,
    alt: bool,
    armed: bool,
}

impl CtrlAlt {
    fn key(&mut self, hid: u32, down: bool) -> bool {
        let (is_ctrl, is_alt) = (matches!(hid, 0xE0 | 0xE4), matches!(hid, 0xE2 | 0xE6));
        if down {
            if is_ctrl {
                self.ctrl = true;
            } else if is_alt {
                self.alt = true;
            } else {
                self.armed = false;
            }
            if self.ctrl && self.alt && (is_ctrl || is_alt) {
                self.armed = true;
            }
            return false;
        }
        if is_ctrl {
            self.ctrl = false;
        } else if is_alt {
            self.alt = false;
        }
        if self.armed && !self.ctrl && !self.alt {
            self.armed = false;
            return true;
        }
        false
    }
}

/// Keys from the window (not captured): through the mapping to a computer, as they are to a phone.
struct Input {
    plat: String,
    computer: bool,
    held: bool,
    last_move: Instant,
    chords: Option<KeyChords>,
    down: Vec<u32>,
}

impl Input {
    fn new(plat: &str, computer: bool) -> Input {
        Input { plat: plat.into(), computer, held: false, last_move: Instant::now(), chords: Self::new_chords(plat), down: Vec::new() }
    }

    fn new_chords(plat: &str) -> Option<KeyChords> {
        KeyChords::for_target(plat, crate::settings::load(&net::store::default_dir()).home_shortcuts)
    }

    fn key(&mut self, hid: u32, down: bool, repeat: bool, printable: Option<String>) -> Vec<Value> {
        if down && !repeat {
            if !self.down.contains(&hid) {
                self.down.push(hid);
            }
        } else if !down {
            self.down.retain(|h| *h != hid);
        }
        let pairs: Vec<(u32, bool)> = match &mut self.chords {
            Some(c) => c.key(hid, down),
            None => vec![(hid, down)],
        };
        let mods = match &self.chords {
            Some(c) => c.mods(),
            None => mods_of(&self.down),
        };
        pairs
            .into_iter()
            .map(|(h, d)| {
                let mut m = json!({"t":"key","hid":h,"down":d,"mods":mods});
                if repeat && h == hid {
                    m["rep"] = json!(true);
                }
                if !self.computer {
                    m["mirror"] = json!(true);
                    // A phone types the character (no Ctrl/Super held).
                    if d && h == hid && mods & (2 | 8) == 0 {
                        if let Some(t) = &printable {
                            m["text"] = json!(t);
                        }
                    }
                }
                m
            })
            .collect()
    }

    fn release_all(&mut self) -> Vec<Value> {
        let mut out: Vec<Value> = match &mut self.chords {
            Some(c) => c.release_all().into_iter().map(|(h, _)| json!({"t":"key","hid":h,"down":false,"mods":0})).collect(),
            None => self.down.iter().map(|h| json!({"t":"key","hid":h,"down":false,"mods":0})).collect(),
        };
        if self.chords.is_some() {
            out.dedup();
        }
        self.down.clear();
        out
    }
}

fn mods_of(down: &[u32]) -> u32 {
    let has = |a, b| down.contains(&a) || down.contains(&b);
    (has(0xE1, 0xE5) as u32) | (has(0xE0, 0xE4) as u32) << 1 | (has(0xE2, 0xE6) as u32) << 2 | (has(0xE3, 0xE7) as u32) << 3
}

/// Decodes frames and keeps the window's status current. Only the newest picture is drawn.
fn spawn_decoder(win: slint::Weak<ViewerWindow>, rx: mpsc::Receiver<In>, send: impl Fn(Value) + Send + Clone + 'static, want: Want, device: String, computer: bool) {
    let _ = std::thread::Builder::new().name("viewer".into()).spawn(move || {
        let mut dec = match media::decode::H264Decoder::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("airbridge: no video decoder: {e}");
                return;
            }
        };
        let mut v = View::new(computer);
        let latest: Arc<Mutex<Option<media::decode::Picture>>> = Arc::default();
        let mut broken = false;
        // Pictures are shown one refresh apart, not the instant a Wi-Fi burst delivers them.
        let (t0, mut pacer) = (Instant::now(), view::Pacer::default());
        let push_state = |v: &View| {
            let v = v.clone();
            let _ = win.upgrade_in_event_loop(move |w| apply_view(&w, &v));
        };
        while let Ok(m) = rx.recv() {
            match m {
                In::Message(msg) => {
                    if msg.get("t").and_then(|t| t.as_str()) == Some("mirror_info") {
                        if let Some(fps) = msg.get("fps").and_then(|f| f.as_u64()) {
                            pacer.set_fps(fps as u32); // 120 a second shows one picture every 8 ms, not every 16
                        }
                    }
                    v.apply(&msg, &device);
                    if msg.get("t").and_then(|t| t.as_str()) == Some("mirror_info") {
                        want.sync_display(&v.displays, v.display_id.as_deref());
                    }
                    push_state(&v);
                    if matches!(v.phase, Phase::Stopped(_)) {
                        broken = true;
                    }
                }
                In::Gone => {
                    v.gone(&device);
                    push_state(&v);
                }
                In::Frame(f, arrived) => {
                    let Some(fr) = view::parse_frame(&f) else { continue };
                    send(view::ack(fr.pts));
                    if broken && !fr.key {
                        continue; // wait for a keyframe
                    }
                    match dec.decode(fr.annex_b) {
                        Ok(Some(pic)) => {
                            broken = false;
                            let at = pacer.show_at(arrived.duration_since(t0).as_secs_f64());
                            if let Some(wait) = Duration::try_from_secs_f64(at).ok().and_then(|d| (t0 + d).checked_duration_since(Instant::now())) {
                                std::thread::sleep(wait);
                            }
                            // Only the newest picture is drawn; older ones are replaced before the UI gets to them.
                            let first = latest.lock().unwrap().replace(pic).is_none();
                            if first {
                                let l = latest.clone();
                                let _ = win.upgrade_in_event_loop(move |w| {
                                    if let Some(p) = l.lock().unwrap().take() {
                                        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&p.rgba, p.w, p.h);
                                        w.set_frame(slint::Image::from_rgba8(buf));
                                        let a = p.w as f32 / p.h.max(1) as f32;
                                        if (a - w.get_aspect()).abs() > 0.01 {
                                            w.set_aspect(a);
                                            fit_window(&w); // first picture, or the phone turned
                                        }
                                        w.set_streaming(true);
                                    }
                                });
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            broken = true;
                            send(view::want_key());
                        }
                    }
                }
            }
        }
    });
}

fn apply_view(w: &ViewerWindow, v: &View) {
    w.set_cursor_shape(v.cursor.as_str().into());
    let rows: Vec<MirrorDisplay> = v
        .displays
        .iter()
        .map(|d| {
            let label = if d.w > 0 && d.h > 0 { format!("{} ({}×{})", d.name, d.w, d.h) } else { d.name.clone() };
            MirrorDisplay {
                id: d.id.as_str().into(),
                label: label.into(),
                active: v.display_id.as_deref() == Some(d.id.as_str()),
            }
        })
        .collect();
    w.set_displays(ModelRc::from(Rc::new(VecModel::from(rows))));
    match &v.phase {
        Phase::Connecting => {
            w.set_streaming(false);
            w.set_status_title(tr!("Connecting…").into());
            w.set_status_sub("".into());
            w.set_can_retry(false);
        }
        Phase::Waiting => {
            w.set_streaming(false);
            w.set_status_title(tr!("Allow on your phone").into());
            w.set_status_sub(tr!("Tap Start now on the phone to show its screen here.").into());
            w.set_can_retry(false);
        }
        Phase::Streaming => {
            if v.w > 0 && v.h > 0 {
                let a = v.w as f32 / v.h as f32;
                if (a - w.get_aspect()).abs() > 0.01 {
                    w.set_aspect(a);
                    fit_window(w);
                }
            }
            if !v.control && !w.get_view_only() {
                flash(w, &tr!("View only: turn on AirBridge Universal Control on the phone to control it"));
            }
        }
        Phase::Stopped(text) => {
            w.set_streaming(false);
            w.set_status_title(crate::words::said(text).into());
            w.set_status_sub("".into());
            w.set_can_retry(true);
        }
    }
}

/// Slint key text to USB HID usages (Slint gives the character or a named key, not a key code).
pub mod keys {
    /// The HID usage of the key that typed `text` (shifted characters map to their key: Shift is sent separately).
    pub fn hid(text: &str) -> Option<u32> {
        let mut chars = text.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        Some(match c {
            'a'..='z' => 0x04 + (c as u32 - 'a' as u32),
            'A'..='Z' => 0x04 + (c as u32 - 'A' as u32),
            '1'..='9' => 0x1E + (c as u32 - '1' as u32),
            '0' => 0x27,
            '!' => 0x1E, '@' => 0x1F, '#' => 0x20, '$' => 0x21, '%' => 0x22, '^' => 0x23, '&' => 0x24, '*' => 0x25, '(' => 0x26, ')' => 0x27,
            '\n' | '\r' => 0x28,
            '\u{1b}' => 0x29,
            '\u{8}' => 0x2A,
            '\t' | '\u{19}' => 0x2B,
            ' ' => 0x2C,
            '-' | '_' => 0x2D, '=' | '+' => 0x2E, '[' | '{' => 0x2F, ']' | '}' => 0x30, '\\' | '|' => 0x31,
            ';' | ':' => 0x33, '\'' | '"' => 0x34, '`' | '~' => 0x35, ',' | '<' => 0x36, '.' | '>' => 0x37, '/' | '?' => 0x38,
            '\u{14}' => 0x39,
            '\u{F704}'..='\u{F70F}' => 0x3A + (c as u32 - 0xF704), // F1–F12
            '\u{F727}' => 0x49, '\u{F729}' => 0x4A, '\u{F72C}' => 0x4B, '\u{7f}' => 0x4C, '\u{F72B}' => 0x4D, '\u{F72D}' => 0x4E,
            '\u{F703}' => 0x4F, '\u{F702}' => 0x50, '\u{F701}' => 0x51, '\u{F700}' => 0x52,
            '\u{F735}' => 0x65,
            '\u{11}' => 0xE0, '\u{10}' => 0xE1, '\u{12}' => 0xE2, '\u{17}' => 0xE3,
            '\u{16}' => 0xE4, '\u{15}' => 0xE5, '\u{13}' => 0xE6, '\u{18}' => 0xE7,
            _ => return None,
        })
    }

    /// The character a key typed, when it is one (for a phone's text field).
    pub fn printable(text: &str) -> Option<String> {
        let c = text.chars().next()?;
        (text.chars().count() == 1 && !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c)).then(|| text.to_string())
    }

    /// A Linux key code (from the keyboard grab) to its HID usage.
    pub fn from_evdev(code: u16) -> Option<u32> {
        (0u32..=0xE7).find(|h| features::keys::hid_to_evdev(*h) == Some(code))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn keys_map() {
            assert_eq!(hid("a"), Some(0x04));
            assert_eq!(hid("A"), Some(0x04), "Shift is its own key");
            assert_eq!(hid("!"), Some(0x1E));
            assert_eq!(hid("\n"), Some(0x28));
            assert_eq!(hid("\u{F700}"), Some(0x52), "up arrow");
            assert_eq!(hid("\u{F70F}"), Some(0x45), "F12");
            assert_eq!(hid("\u{11}"), Some(0xE0), "Control");
            assert_eq!(hid("\u{17}"), Some(0xE3), "Super");
            assert_eq!(hid("ab"), None);
            assert_eq!(printable("é"), Some("é".into()));
            assert_eq!(printable("\u{F700}"), None);
            assert_eq!(from_evdev(30), Some(0x04), "KEY_A");
            assert_eq!(from_evdev(29), Some(0xE0), "KEY_LEFTCTRL");
        }

        #[test]
        fn ctrl_alt_alone_gives_the_keyboard_back() {
            let mut c = super::super::CtrlAlt::default();
            assert!(!c.key(0xE0, true) && !c.key(0xE2, true) && !c.key(0xE2, false));
            assert!(c.key(0xE0, false), "both released, nothing else pressed");
            assert!(!c.key(0xE0, true) && !c.key(0xE2, true) && !c.key(0x17, true) && !c.key(0x17, false) && !c.key(0xE2, false));
            assert!(!c.key(0xE0, false), "Ctrl+Alt+T is a shortcut, not a release");
        }
    }
}
