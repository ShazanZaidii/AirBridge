//! The first-run guide window (ui/setup.slint) driven by `crate::setup`.

use super::{qr, MainWindow, SetupWindow};
use crate::settings;
use crate::setup::{steps, Guide, Page, Step, StepKind, SLIDES};
use crate::state::AppState;
use platform::{autostart, firewall};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Cheap to clone: every clone is the same window.
#[derive(Clone)]
pub struct GuideWindow(Rc<Inner>);

pub struct Inner {
    win: SetupWindow,
    guide: RefCell<Guide>,
    steps: Vec<Step>,
    fw: firewall::Firewall,
    state: Arc<Mutex<AppState>>,
}

impl std::ops::Deref for GuideWindow {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

thread_local! {
    /// The guide, for work that finishes on another thread and comes back to the UI thread.
    static CURRENT: RefCell<Option<GuideWindow>> = const { RefCell::new(None) };
    static TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

fn exe() -> String {
    std::env::var("APPIMAGE").ok().or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())).unwrap_or_else(|| "airbridge".into())
}

fn step_done(kind: StepKind) -> bool {
    match kind {
        StepKind::Firewall => settings::load(&net::store::default_dir()).firewall_opened,
        StepKind::Autostart => autostart::enabled(&autostart::default_dir()),
        StepKind::Control => platform::input::portal_allowed(),
        StepKind::Widgets => settings::load(&net::store::default_dir()).desktop_widgets,
    }
}

fn finish() {
    let dir = net::store::default_dir();
    let mut s = settings::load(&dir);
    s.setup_shown = true;
    settings::save(&dir, &s);
}

impl GuideWindow {
    pub fn new(state: Arc<Mutex<AppState>>) -> Result<GuideWindow, slint::PlatformError> {
        let fw = firewall::detect();
        let steps = steps(fw != firewall::Firewall::None, platform::input::portal_possible());
        let g = GuideWindow(Rc::new(Inner { win: SetupWindow::new()?, guide: RefCell::new(Guide::new(steps.len())), steps, fw, state }));
        CURRENT.with(|c| *c.borrow_mut() = Some(g.clone()));
        let me = g.clone();
        g.win.on_next(move || {
            if me.guide.borrow().is_last() {
                finish();
                let _ = me.win.hide();
                return;
            }
            me.guide.borrow_mut().next();
            me.draw();
        });
        let me = g.clone();
        g.win.on_back(move || {
            me.guide.borrow_mut().back();
            me.draw();
        });
        let me = g.clone();
        g.win.on_skip(move || {
            me.guide.borrow_mut().skip_intro();
            me.draw();
        });
        let me = g.clone();
        g.win.on_act(move || me.act());
        g.win.window().on_close_requested(|| {
            finish();
            slint::CloseRequestResponse::HideWindow
        });
        Ok(g)
    }

    pub fn show(&self) {
        *self.guide.borrow_mut() = Guide::new(self.steps.len());
        self.draw();
        let _ = self.win.show();
    }

    /// Every setup step is done (the main window then hides its Set up button).
    pub fn complete(&self) -> bool {
        self.steps.iter().filter(|s| s.kind != StepKind::Widgets).all(|s| step_done(s.kind))
    }

    /// Redraws the pairing page when a device connects while the guide is open.
    pub fn watch(&self, main: &MainWindow) {
        let me = self.clone();
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(1), move || {
            if me.win.window().is_visible() && me.guide.borrow().page() == Page::Pair {
                me.draw();
            }
        });
        // Lives as long as the app.
        let _ = main;
        TIMER.with(|t| *t.borrow_mut() = Some(timer));
    }

    fn act(&self) {
        let Page::Step(i, _) = self.guide.borrow().page() else { return };
        match self.steps[i].kind {
            StepKind::Firewall => {
                // pkexec shows the desktop's password dialog; wait for it off the UI thread.
                let fw = self.fw;
                std::thread::spawn(move || {
                    let ok = firewall::open(fw);
                    let _ = slint::invoke_from_event_loop(move || {
                        if ok {
                            let dir = net::store::default_dir();
                            let mut s = settings::load(&dir);
                            s.firewall_opened = true;
                            settings::save(&dir, &s);
                        }
                        CURRENT.with(|c| {
                            if let Some(g) = c.borrow().as_ref() {
                                g.draw();
                            }
                        });
                    });
                });
            }
            StepKind::Control => {
                // The portal shows the desktop's own dialog; its answer is saved as a token the service picks up.
                std::thread::spawn(move || {
                    if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        if let Err(e) = rt.block_on(platform::input::Injector::open()) {
                            eprintln!("airbridge: control not allowed: {e}");
                        }
                    }
                    let _ = slint::invoke_from_event_loop(|| {
                        CURRENT.with(|c| {
                            if let Some(g) = c.borrow().as_ref() {
                                g.draw();
                            }
                        });
                    });
                });
            }
            StepKind::Autostart => {
                if let Err(e) = autostart::set(&autostart::default_dir(), true, &exe()) {
                    eprintln!("airbridge: start at login: {e}");
                }
                self.draw();
            }
            StepKind::Widgets => {
                let dir = net::store::default_dir();
                let mut s = settings::load(&dir);
                s.desktop_widgets = true;
                settings::save(&dir, &s);
                #[cfg(target_os = "linux")]
                crate::widgets::set_shown(true);
                self.draw();
            }
        }
    }

    fn draw(&self) {
        let g = self.guide.borrow();
        let w = &self.win;
        w.set_current(g.index as i32);
        w.set_total(g.total() as i32);
        w.set_show_back(g.index > 0);
        w.set_next_label(g.next_label().into());
        w.set_show_skip(matches!(g.page(), Page::Slide(_)));
        w.set_note("".into());
        w.set_show_qr(false);
        match g.page() {
            Page::Slide(i) => {
                w.set_kind(0);
                w.set_eyebrow("WELCOME TO AIRBRIDGE".into());
                w.set_heading(SLIDES[i].0.into());
                w.set_body(SLIDES[i].1.into());
            }
            Page::Step(i, n) => {
                let s = &self.steps[i];
                w.set_kind(1);
                w.set_eyebrow(format!("STEP {} OF {n}", i + 1).into());
                w.set_heading(s.title.into());
                w.set_body(s.why.into());
                w.set_note(format!("Without it: {}", s.without).into());
                w.set_action(s.action.into());
                w.set_done(step_done(s.kind));
            }
            Page::Pair => {
                let st = self.state.lock().unwrap().clone();
                let phones: Vec<String> = st.devices.iter().filter(|d| d.plat == "android" || d.plat == "ios").map(|d| d.name.clone()).collect();
                w.set_kind(2);
                w.set_eyebrow("LAST STEP".into());
                if phones.is_empty() {
                    w.set_heading("Pair your phone".into());
                    w.set_body("Open AirBridge on your phone, tap Add device and scan this code. On a Mac or PC, open the link from AirBridge's main window, or pick this computer from its list and compare the six digits.".into());
                    if let Some(img) = qr::image(&st.link) {
                        w.set_qr(img);
                        w.set_show_qr(true);
                    }
                } else {
                    w.set_heading(format!("Paired with {}", phones.join(", ")).into());
                    w.set_body("You're all set. Everything here is also in AirBridge's main window.".into());
                }
            }
        }
    }
}
