//! Keys typed here reaching another computer's screen so shortcuts keep their meaning (the same rules as the Mac and
//! Windows apps' KeyChords): from Linux to a Mac, Ctrl+C is ⌘C, Alt+Tab is ⌘Tab, Alt+F4 is ⌘Q and the Super key alone
//! opens Spotlight; between PCs keys go as they are. Pure, tested.

use std::collections::{BTreeSet, HashMap};

pub const L_CTRL: u32 = 0xE0;
pub const L_SHIFT: u32 = 0xE1;
pub const L_ALT: u32 = 0xE2;
pub const L_GUI: u32 = 0xE3;
pub const R_CTRL: u32 = 0xE4;
pub const R_SHIFT: u32 = 0xE5;
pub const R_ALT: u32 = 0xE6;
pub const R_GUI: u32 = 0xE7;
pub const TAB: u32 = 0x2B;
pub const SPACE: u32 = 0x2C;
pub const Q: u32 = 0x14;
pub const F4: u32 = 0x3D;

#[derive(Debug, Clone, PartialEq)]
pub enum Chord {
    /// Hold this modifier (none) and press this key instead.
    Hold(Option<u32>, u32),
    /// Press and release these keys once.
    Tap(Vec<u32>),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub keys: Vec<u32>,
    pub modifier: u32,
    pub alone: Option<Vec<u32>>,
    pub chords: HashMap<u32, Chord>,
}

/// Keys typed on Linux reaching `to` ("macos", "windows", "linux"); None when they go as they are.
pub fn rules(to: &str, home: bool) -> Option<Vec<Rule>> {
    if !home || to != "macos" {
        return None;
    }
    Some(vec![
        Rule { keys: vec![L_CTRL, R_CTRL], modifier: L_GUI, alone: None, chords: HashMap::from([(TAB, Chord::Hold(Some(L_CTRL), TAB))]) },
        Rule {
            keys: vec![L_ALT, R_ALT],
            modifier: L_ALT,
            alone: None,
            chords: HashMap::from([(TAB, Chord::Hold(Some(L_GUI), TAB)), (F4, Chord::Hold(Some(L_GUI), Q))]),
        },
        Rule { keys: vec![L_GUI, R_GUI], modifier: L_CTRL, alone: Some(vec![L_GUI, SPACE]), chords: HashMap::new() },
    ])
}

/// One key event out: HID usage, down.
pub type Out = (u32, bool);

pub struct KeyChords {
    rules: Vec<Rule>,
    held: Vec<bool>,
    used: Vec<bool>,
    holding: Vec<Option<u32>>,
    pressed: HashMap<u32, Option<u32>>,
    down: BTreeSet<u32>,
}

impl KeyChords {
    pub fn new(rules: Vec<Rule>) -> KeyChords {
        let n = rules.len();
        KeyChords { rules, held: vec![false; n], used: vec![false; n], holding: vec![None; n], pressed: HashMap::new(), down: BTreeSet::new() }
    }

    pub fn for_target(to: &str, home: bool) -> Option<KeyChords> {
        rules(to, home).map(KeyChords::new)
    }

    pub fn key(&mut self, hid: u32, is_down: bool) -> Vec<Out> {
        let mut o = Vec::new();
        if let Some(i) = self.rules.iter().position(|r| r.keys.contains(&hid)) {
            if is_down {
                if !self.held[i] {
                    self.held[i] = true;
                    self.used[i] = false;
                }
            } else if self.held[i] {
                self.held[i] = false;
                if let Some(m) = self.holding[i].take() {
                    self.up(m, &mut o);
                } else if !self.used[i] {
                    if let Some(taps) = self.rules[i].alone.clone() {
                        self.tap(&taps, &mut o);
                    }
                }
            }
            return o;
        }
        if !is_down {
            if let Some(Some(k)) = self.pressed.remove(&hid) {
                self.up(k, &mut o);
            }
            return o;
        }
        if let Some(again) = self.pressed.get(&hid).copied() {
            if let Some(k) = again {
                self.press(k, &mut o);
            }
            return o;
        }
        let newest = self.held.iter().rposition(|h| *h);
        let Some(i) = newest.filter(|_| !(0xE0..=0xE7).contains(&hid)) else {
            self.pressed.insert(hid, Some(hid));
            self.press(hid, &mut o);
            return o;
        };
        self.used[i] = true;
        let chord = self.rules[i].chords.get(&hid).cloned().unwrap_or(Chord::Hold(Some(self.rules[i].modifier), hid));
        match chord {
            Chord::Tap(taps) => {
                if let Some(m) = self.holding[i].take() {
                    self.up(m, &mut o);
                }
                self.tap(&taps, &mut o);
                self.pressed.insert(hid, None);
            }
            Chord::Hold(m, k) => {
                if self.holding[i] != m {
                    if let Some(old) = self.holding[i] {
                        self.up(old, &mut o);
                    }
                    self.holding[i] = m;
                    if let Some(nm) = m {
                        self.press(nm, &mut o);
                    }
                }
                self.pressed.insert(hid, Some(k));
                self.press(k, &mut o);
            }
        }
        o
    }

    /// Everything up (focus lost, capture released, window closing).
    pub fn release_all(&mut self) -> Vec<Out> {
        let o = self.down.iter().map(|k| (*k, false)).collect();
        self.down.clear();
        self.pressed.clear();
        self.held.iter_mut().for_each(|h| *h = false);
        self.used.iter_mut().for_each(|h| *h = false);
        self.holding.iter_mut().for_each(|h| *h = None);
        o
    }

    /// §8.4 `mods` of what is down there (1 shift, 2 ctrl, 4 alt, 8 gui).
    pub fn mods(&self) -> u32 {
        let has = |a: u32, b: u32| self.down.contains(&a) || self.down.contains(&b);
        (has(L_SHIFT, R_SHIFT) as u32) | (has(L_CTRL, R_CTRL) as u32) << 1 | (has(L_ALT, R_ALT) as u32) << 2 | (has(L_GUI, R_GUI) as u32) << 3
    }

    fn press(&mut self, k: u32, o: &mut Vec<Out>) {
        self.down.insert(k);
        o.push((k, true));
    }
    fn up(&mut self, k: u32, o: &mut Vec<Out>) {
        if self.down.remove(&k) {
            o.push((k, false));
        }
    }
    fn tap(&mut self, keys: &[u32], o: &mut Vec<Out>) {
        for &k in keys {
            if !self.down.contains(&k) {
                self.press(k, o);
            }
        }
        for &k in keys.iter().rev() {
            self.up(k, o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const C: u32 = 0x06;

    fn run(m: &mut KeyChords, steps: &[(u32, bool)]) -> Vec<Out> {
        steps.iter().flat_map(|&(h, d)| m.key(h, d)).collect()
    }

    #[test]
    fn linux_keys_on_a_mac() {
        let mut m = KeyChords::for_target("macos", true).unwrap();
        assert_eq!(run(&mut m, &[(L_CTRL, true), (C, true), (C, false), (L_CTRL, false)]), vec![(L_GUI, true), (C, true), (C, false), (L_GUI, false)]);
        assert_eq!(run(&mut m, &[(L_CTRL, true), (TAB, true), (TAB, false), (L_CTRL, false)]), vec![(L_CTRL, true), (TAB, true), (TAB, false), (L_CTRL, false)], "Ctrl+Tab stays");
        assert_eq!(
            run(&mut m, &[(L_ALT, true), (TAB, true), (TAB, false), (TAB, true), (TAB, false), (L_ALT, false)]),
            vec![(L_GUI, true), (TAB, true), (TAB, false), (TAB, true), (TAB, false), (L_GUI, false)],
            "Alt+Tab holds ⌘ so the switcher stays open"
        );
        assert_eq!(run(&mut m, &[(L_ALT, true), (F4, true), (F4, false), (L_ALT, false)]), vec![(L_GUI, true), (Q, true), (Q, false), (L_GUI, false)]);
        assert_eq!(run(&mut m, &[(L_GUI, true), (L_GUI, false)]), vec![(L_GUI, true), (SPACE, true), (SPACE, false), (L_GUI, false)], "Super alone: Spotlight");
        assert_eq!(
            run(&mut m, &[(L_CTRL, true), (L_SHIFT, true), (C, true), (C, false), (L_SHIFT, false), (L_CTRL, false)]),
            vec![(L_SHIFT, true), (L_GUI, true), (C, true), (C, false), (L_SHIFT, false), (L_GUI, false)],
            "Shift passes through"
        );
        m.key(L_CTRL, true);
        m.key(C, true);
        assert_eq!(m.release_all(), vec![(C, false), (L_GUI, false)]);
        assert_eq!(m.mods(), 0);
    }

    #[test]
    fn between_pcs_and_as_printed_keys_go_as_they_are() {
        assert!(KeyChords::for_target("windows", true).is_none());
        assert!(KeyChords::for_target("macos", false).is_none());
    }
}
