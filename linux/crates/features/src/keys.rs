//! USB HID usage IDs (page 0x07, protocol.md §8.4) to Linux evdev key codes (`linux/input-event-codes.h`). The kernel's
//! HID driver uses the same table, so this is exact on every distribution. X11 key codes are evdev + 8.

/// The evdev code for a HID usage, `None` for keys Linux has no code for.
pub fn hid_to_evdev(hid: u32) -> Option<u16> {
    let code = match hid {
        0x04..=0x1D => LETTERS[(hid - 0x04) as usize],
        0x1E..=0x26 => 2 + (hid - 0x1E) as u16, // 1..9
        0x27 => 11,                              // 0
        0x28 => 28,                              // Enter
        0x29 => 1,                               // Esc
        0x2A => 14,                              // Backspace
        0x2B => 15,                              // Tab
        0x2C => 57,                              // Space
        0x2D => 12,
        0x2E => 13,
        0x2F => 26,
        0x30 => 27,
        0x31 => 43,
        0x33 => 39,
        0x34 => 40,
        0x35 => 41,
        0x36 => 51,
        0x37 => 52,
        0x38 => 53,
        0x39 => 58, // Caps Lock
        0x3A..=0x43 => 59 + (hid - 0x3A) as u16, // F1..F10
        0x44 => 87,                              // F11
        0x45 => 88,                              // F12
        0x46 => 99,                              // PrintScreen (SysRq)
        0x47 => 70,                              // ScrollLock
        0x48 => 119,                             // Pause
        0x49 => 110,                             // Insert
        0x4A => 102,                             // Home
        0x4B => 104,                             // PageUp
        0x4C => 111,                             // Delete
        0x4D => 107,                             // End
        0x4E => 109,                             // PageDown
        0x4F => 106,                             // Right
        0x50 => 105,                             // Left
        0x51 => 108,                             // Down
        0x52 => 103,                             // Up
        0x53 => 69,                              // NumLock
        0x54 => 98,                              // KP /
        0x55 => 55,                              // KP *
        0x56 => 74,                              // KP -
        0x57 => 78,                              // KP +
        0x58 => 96,                              // KP Enter
        0x59..=0x61 => KEYPAD[(hid - 0x59) as usize],
        0x62 => 82, // KP 0
        0x63 => 83, // KP .
        0x64 => 86, // non-US \
        0x65 => 127, // Menu (Compose)
        0x68..=0x73 => 183 + (hid - 0x68) as u16, // F13..F24
        0xE0 => 29,  // LCtrl
        0xE1 => 42,  // LShift
        0xE2 => 56,  // LAlt
        0xE3 => 125, // LMeta
        0xE4 => 97,  // RCtrl
        0xE5 => 54,  // RShift
        0xE6 => 100, // RAlt
        0xE7 => 126, // RMeta
        _ => return None,
    };
    Some(code)
}

const LETTERS: [u16; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
const KEYPAD: [u16; 9] = [79, 80, 81, 75, 76, 77, 71, 72, 73]; // KP 1..9

/// A Linux key code to its HID usage (the reverse of [`hid_to_evdev`]).
pub fn evdev_to_hid(code: u16) -> Option<u32> {
    (0u32..=0xE7).find(|h| hid_to_evdev(*h) == Some(code))
}

/// §8.3 `mods` for the HID usages held down: 1 shift · 2 ctrl · 4 alt · 8 super.
pub fn mods_of(down: &[u32]) -> u32 {
    let has = |a, b| down.contains(&a) || down.contains(&b);
    (has(0xE1, 0xE5) as u32) | (has(0xE0, 0xE4) as u32) << 1 | (has(0xE2, 0xE6) as u32) << 2 | (has(0xE3, 0xE7) as u32) << 3
}

/// The character a key types on a US keyboard (for a phone, which types `text`), `None` for keys that type nothing.
pub fn us_text(hid: u32, shift: bool) -> Option<String> {
    const PLAIN: &str = "1234567890";
    const SHIFTED: &str = "!@#$%^&*()";
    let c = match hid {
        0x04..=0x1D => {
            let c = (b'a' + (hid - 0x04) as u8) as char;
            if shift { c.to_ascii_uppercase() } else { c }
        }
        0x1E..=0x27 => (if shift { SHIFTED } else { PLAIN }).as_bytes()[(hid - 0x1E) as usize] as char,
        0x2C => ' ',
        _ => {
            let (a, b) = match hid {
                0x2D => ('-', '_'),
                0x2E => ('=', '+'),
                0x2F => ('[', '{'),
                0x30 => (']', '}'),
                0x31 => ('\\', '|'),
                0x33 => (';', ':'),
                0x34 => ('\'', '"'),
                0x35 => ('`', '~'),
                0x36 => (',', '<'),
                0x37 => ('.', '>'),
                0x38 => ('/', '?'),
                _ => return None,
            };
            if shift { b } else { a }
        }
    };
    Some(c.to_string())
}

/// evdev mouse buttons.
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;

/// §8.2 `b` (0 left, 1 right, 2 middle) to an evdev button.
pub fn button(b: u64) -> Option<u16> {
    match b {
        0 => Some(BTN_LEFT),
        1 => Some(BTN_RIGHT),
        2 => Some(BTN_MIDDLE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_keys() {
        // Values from linux/input-event-codes.h.
        assert_eq!(hid_to_evdev(0x04), Some(30)); // A
        assert_eq!(hid_to_evdev(0x1D), Some(44)); // Z
        assert_eq!(hid_to_evdev(0x1E), Some(2)); // 1
        assert_eq!(hid_to_evdev(0x27), Some(11)); // 0
        assert_eq!(hid_to_evdev(0x28), Some(28)); // Enter
        assert_eq!(hid_to_evdev(0x3A), Some(59)); // F1
        assert_eq!(hid_to_evdev(0x45), Some(88)); // F12
        assert_eq!(hid_to_evdev(0x52), Some(103)); // Up
        assert_eq!(hid_to_evdev(0x59), Some(79)); // KP1
        assert_eq!(hid_to_evdev(0x61), Some(73)); // KP9
        assert_eq!(hid_to_evdev(0x73), Some(194)); // F24
        assert_eq!(hid_to_evdev(0xE3), Some(125)); // Cmd / Win = Super
        assert_eq!(hid_to_evdev(0x32), None);
    }

    #[test]
    fn every_letter_and_digit_is_distinct() {
        let mut seen = std::collections::HashSet::new();
        for hid in (0x04..=0x27).chain(0xE0..=0xE7) {
            assert!(seen.insert(hid_to_evdev(hid).unwrap()), "duplicate for {hid:#x}");
        }
    }

    #[test]
    fn reverse_mods_and_text() {
        assert_eq!(evdev_to_hid(30), Some(0x04));
        assert_eq!(evdev_to_hid(125), Some(0xE3));
        assert_eq!(mods_of(&[0xE1, 0xE4]), 3);
        assert_eq!(us_text(0x04, true).as_deref(), Some("A"));
        assert_eq!(us_text(0x1E, true).as_deref(), Some("!"));
        assert_eq!(us_text(0x34, false).as_deref(), Some("'"));
        assert_eq!(us_text(0x28, false), None);
    }

    #[test]
    fn buttons() {
        assert_eq!(button(0), Some(BTN_LEFT));
        assert_eq!(button(2), Some(BTN_MIDDLE));
        assert_eq!(button(7), None);
    }
}
