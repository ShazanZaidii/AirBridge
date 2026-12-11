//! The first-run guide, as plain data: a short intro, then one page per thing to set up (what it is for, what happens
//! without it, a button, and a tick once done), then pairing. The same flow as the Mac and Windows guides.

/// The intro slides: (title, text).
pub const SLIDES: [(&str, &str); 4] = [
    ("Your computer and phone, one desk", "Copy on one, paste on the other. Drop files across at full Wi-Fi speed. No cables, no accounts."),
    ("One keyboard and mouse", "Push the cursor off the edge of the screen and it carries on on your phone or another computer, typing included."),
    ("Calls and notifications", "Your phone's notifications and calls show up here, to answer, reply or clear."),
    ("Screens in a window", "See and control your phone or another computer in a window, use AirWeb for any browser, and see batteries and screen time in the desktop widgets."),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Firewall,
    /// Wayland: the desktop's permission for remote input (RemoteDesktop portal).
    Control,
    Autostart,
    /// The Batteries and Screen Time widgets on the desktop (optional: it doesn't keep "Set up" showing).
    Widgets,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub title: &'static str,
    pub why: &'static str,
    pub without: &'static str,
    pub action: &'static str,
}

/// The steps that apply to this computer: the firewall only when one is installed, control only on Wayland
/// (X11 needs no permission).
pub fn steps(has_firewall: bool, wayland: bool) -> Vec<Step> {
    let mut v = Vec::new();
    if has_firewall {
        v.push(Step {
            kind: StepKind::Firewall,
            title: "Firewall",
            why: "Lets your phone and other computers find this computer and connect to it.",
            without: "Devices on this network can't reach this computer.",
            action: "Allow AirBridge",
        });
    }
    if wayland {
        v.push(Step {
            kind: StepKind::Control,
            title: "Let your devices control this computer",
            why: "Your Mac, PC or phone can move the pointer and type here, from its own keyboard and mouse or as a trackpad. Your desktop asks once.",
            without: "Other devices see this computer but can't control it.",
            action: "Allow",
        });
    }
    v.push(Step {
        kind: StepKind::Autostart,
        title: "Start when you log in",
        why: "AirBridge starts with your computer, so devices reconnect by themselves.",
        without: "Nothing connects until you open AirBridge.",
        action: "Turn On",
    });
    v.push(Step {
        kind: StepKind::Widgets,
        title: "Desktop widgets",
        why: "Batteries and Screen Time on the desktop, under your windows: your phone's battery and today's screen time across your devices at a glance. Drag them where you like.",
        without: "Nothing breaks; you see them in AirBridge's panel instead.",
        action: "Turn On",
    });
    v
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Slide(usize),
    /// A step and its number (1-based) of how many.
    Step(usize, usize),
    Pair,
}

/// Where the guide is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guide {
    pub index: usize,
    pub steps: usize,
}

impl Guide {
    pub fn new(steps: usize) -> Guide {
        Guide { index: 0, steps }
    }
    pub fn total(&self) -> usize {
        SLIDES.len() + self.steps + 1
    }
    pub fn page(&self) -> Page {
        match self.index {
            i if i < SLIDES.len() => Page::Slide(i),
            i if i < SLIDES.len() + self.steps => Page::Step(i - SLIDES.len(), self.steps),
            _ => Page::Pair,
        }
    }
    pub fn next(&mut self) {
        self.index = (self.index + 1).min(self.total() - 1);
    }
    pub fn back(&mut self) {
        self.index = self.index.saturating_sub(1);
    }
    pub fn skip_intro(&mut self) {
        self.index = SLIDES.len();
    }
    pub fn is_last(&self) -> bool {
        self.index == self.total() - 1
    }
    /// The main button's label on this page.
    pub fn next_label(&self) -> &'static str {
        match self.page() {
            Page::Slide(i) if i == SLIDES.len() - 1 => "Set up AirBridge",
            Page::Slide(_) | Page::Step(..) => "Next",
            Page::Pair => "Done",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_slides_steps_then_pairing() {
        let mut g = Guide::new(steps(true, false).len());
        assert_eq!(g.page(), Page::Slide(0));
        assert_eq!(g.next_label(), "Next");
        for _ in 0..3 {
            g.next();
        }
        assert_eq!(g.next_label(), "Set up AirBridge");
        g.next();
        assert_eq!(g.page(), Page::Step(0, 3));
        g.next();
        assert_eq!(g.page(), Page::Step(1, 3));
        g.next();
        assert_eq!(g.page(), Page::Step(2, 3));
        g.next();
        assert_eq!(g.page(), Page::Pair);
        assert!(g.is_last());
        assert_eq!(g.next_label(), "Done");
        g.next();
        assert_eq!(g.page(), Page::Pair, "stays on the last page");
        g.back();
        assert_eq!(g.page(), Page::Step(2, 3));
    }

    #[test]
    fn skip_intro_and_no_firewall() {
        assert_eq!(steps(true, true).iter().map(|s| s.kind).collect::<Vec<_>>(), vec![StepKind::Firewall, StepKind::Control, StepKind::Autostart, StepKind::Widgets]);
        let s = steps(false, false);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].kind, StepKind::Autostart);
        let mut g = Guide::new(s.len());
        g.skip_intro();
        assert_eq!(g.page(), Page::Step(0, 2));
        g.back();
        g.back();
        assert_eq!(g.page(), Page::Slide(2));
    }
}
