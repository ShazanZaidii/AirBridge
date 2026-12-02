import Foundation

/// How the keys of one computer reach another computer's screen in the cast window.
nonisolated enum KeyStyle: String, Sendable {
    /// Shortcuts work the way this computer's own do: on a Mac, ⌘C copies on Windows and Linux too (it is sent as
    /// Ctrl+C), ⌘Tab switches windows, ⌘Space opens the Start menu or launcher. On a PC, Ctrl+C copies on a Mac.
    case home
    /// Every key is sent as itself: ⌘ is the Windows/Super key, ⌥ is Alt.
    case printed
}

/// One key going up or down on the other computer (USB HID usage, page 7).
nonisolated struct HIDKey: Equatable, Sendable, CustomStringConvertible {
    let hid: Int
    let down: Bool
    var description: String { String(format: "%02X%@", hid, down ? "↓" : "↑") }
}

/// Turns the keys pressed here into the keys sent to another computer, so shortcuts keep their meaning across
/// systems (KeyStyle.home). Each "home" modifier (⌘ on a Mac, Ctrl/Alt/Win on a PC) stands for the other system's
/// modifier with the same meaning; a few chords mean something else there (⌘Tab is Alt+Tab, ⌘Q is Alt+F4), and some
/// modifiers do something when pressed alone (⌘ alone opens the Start menu). Pure: no AppKit, tested.
nonisolated struct KeyChords: Sendable {
    /// What a chord of a home modifier and one key becomes.
    enum Chord: Sendable, Equatable {
        /// Hold `mod` (nil: no modifier) and press `key` instead.
        case hold(mod: Int?, key: Int)
        /// Press and release these keys in order, once (nothing happens when the key comes up).
        case tap([Int])
    }

    struct Rule: Sendable {
        /// The modifier keys here (left and right).
        let keys: Set<Int>
        /// What they stand for in an ordinary chord (⌘ + C → Ctrl + C).
        let mod: Int
        /// Pressed and released with no other key: these keys are tapped (⌘ alone → Super). nil: nothing.
        let alone: [Int]?
        /// Chords that mean something else on the other system.
        let chords: [Int: Chord]
    }

    let rules: [Rule]

    // HID usages.
    static let lCtrl = 0xE0, lShift = 0xE1, lAlt = 0xE2, lGui = 0xE3, rCtrl = 0xE4, rShift = 0xE5, rAlt = 0xE6, rGui = 0xE7
    static let tab = 0x2B, space = 0x2C, q = 0x14, f4 = 0x3D, home = 0x4A, end = 0x4D
    static let right = 0x4F, left = 0x50, down = 0x51, up = 0x52

    /// The rules for keys typed on `from` reaching `to` ("macos", "windows", "linux"), or nil when keys go as they are.
    static func rules(from: String, to: String, style: KeyStyle) -> [Rule]? {
        guard style == .home else { return nil }
        let pc: Set<String> = ["windows", "linux"]
        if from == "macos", pc.contains(to) {
            return [Rule(keys: [lGui, rGui], mod: lCtrl, alone: [lGui], chords: [
                tab: .hold(mod: lAlt, key: tab),          // window switcher (stays open while ⌘ is held)
                space: .tap([lGui]),                     // Start menu / app launcher
                q: .hold(mod: lAlt, key: f4),            // quit
                left: .hold(mod: nil, key: home),        // line start / end
                right: .hold(mod: nil, key: end),
                up: .hold(mod: lCtrl, key: home),        // document start / end
                down: .hold(mod: lCtrl, key: end),
            ])]
        }
        if pc.contains(from), to == "macos" {
            return [
                Rule(keys: [lCtrl, rCtrl], mod: lGui, alone: nil, chords: [
                    tab: .hold(mod: lCtrl, key: tab),    // next tab in a browser stays Ctrl+Tab
                ]),
                Rule(keys: [lAlt, rAlt], mod: lAlt, alone: nil, chords: [
                    tab: .hold(mod: lGui, key: tab),     // window switcher
                    f4: .hold(mod: lGui, key: q),        // quit
                ]),
                Rule(keys: [lGui, rGui], mod: lCtrl, alone: [lGui, space], chords: [:]), // Win alone → Spotlight
            ]
        }
        return nil
    }

    init?(from: String, to: String, style: KeyStyle) {
        guard let r = Self.rules(from: from, to: to, style: style) else { return nil }
        rules = r
    }

    init(rules: [Rule]) { self.rules = rules }

    // MARK: state

    /// Per rule: is one of its keys held, did a chord use it, which modifier it currently holds down on the other side.
    private var held: [Bool] = []
    private var used: [Bool] = []
    private var holding: [Int?] = []
    /// What each held ordinary key was sent as (so its release matches), or nil when it was a tap.
    private var pressed: [Int: Int?] = [:]
    /// Keys down on the other computer.
    private(set) var down: Set<Int> = []

    private mutating func ensure() {
        if held.count != rules.count {
            held = Array(repeating: false, count: rules.count)
            used = held
            holding = Array(repeating: nil, count: rules.count)
        }
    }

    /// One key here going down or up: the keys to send there, in order.
    mutating func key(_ hid: Int, down isDown: Bool) -> [HIDKey] {
        ensure()
        var out: [HIDKey] = []
        if let i = rules.firstIndex(where: { $0.keys.contains(hid) }) {
            if isDown {
                if !held[i] { held[i] = true; used[i] = false }
            } else if held[i] {
                held[i] = false
                if let m = holding[i] { holding[i] = nil; up(m, &out) }
                else if !used[i], let taps = rules[i].alone { tap(taps, &out) }
            }
            return out
        }
        if !isDown {
            guard let sent = pressed.removeValue(forKey: hid) else { return [] }
            if let k = sent { up(k, &out) }
            return out
        }
        if pressed[hid] != nil, let k = pressed[hid]! { press(k, &out); return out } // auto-repeat
        // The newest held home modifier decides what this key means (other modifiers, like Shift, go as they are).
        guard let i = held.lastIndex(of: true), !(0xE0...0xE7).contains(hid) else {
            pressed[hid] = .some(hid)
            press(hid, &out)
            return out
        }
        used[i] = true
        switch rules[i].chords[hid] ?? .hold(mod: rules[i].mod, key: hid) {
        case .tap(let taps):
            if let m = holding[i] { holding[i] = nil; up(m, &out) }
            tap(taps, &out)
            pressed[hid] = .some(nil)
        case .hold(let mod, let k):
            if holding[i] != mod {
                if let m = holding[i] { up(m, &out) }
                holding[i] = mod
                if let m = mod { press(m, &out) }
            }
            pressed[hid] = .some(k)
            press(k, &out)
        }
        return out
    }

    /// The held home modifiers were used by this Mac itself (⌘W closing the window): pressing them alone did nothing.
    mutating func consumeModifiers() {
        ensure()
        for i in held.indices where held[i] { used[i] = true }
    }

    /// Everything up (focus lost, capture released, window closing).
    mutating func releaseAll() -> [HIDKey] {
        ensure()
        let out = down.sorted().map { HIDKey(hid: $0, down: false) }
        down.removeAll()
        pressed.removeAll()
        held = Array(repeating: false, count: rules.count)
        used = held
        holding = Array(repeating: nil, count: rules.count)
        return out
    }

    /// The §8.4 `mods` bits of what is down there now (1 shift, 2 ctrl, 4 alt, 8 gui).
    var mods: Int {
        var m = 0
        if down.contains(Self.lShift) || down.contains(Self.rShift) { m |= 1 }
        if down.contains(Self.lCtrl) || down.contains(Self.rCtrl) { m |= 2 }
        if down.contains(Self.lAlt) || down.contains(Self.rAlt) { m |= 4 }
        if down.contains(Self.lGui) || down.contains(Self.rGui) { m |= 8 }
        return m
    }

    private mutating func press(_ k: Int, _ out: inout [HIDKey]) {
        down.insert(k)
        out.append(HIDKey(hid: k, down: true))
    }

    private mutating func up(_ k: Int, _ out: inout [HIDKey]) {
        guard down.remove(k) != nil else { return }
        out.append(HIDKey(hid: k, down: false))
    }

    private mutating func tap(_ keys: [Int], _ out: inout [HIDKey]) {
        for k in keys where !down.contains(k) { press(k, &out) }
        for k in keys.reversed() { up(k, &out) }
    }
}

/// What the keyboard guide shows for a pair of systems: this computer's keys and what they do there.
nonisolated enum KeyGuide {
    static func rows(from: String, to: String, style: KeyStyle) -> [(here: String, there: String)] {
        let pc = to == "windows" ? "Windows" : "Linux"
        let superKey = to == "windows" ? "Windows key" : "Super key"
        switch (from, style) {
        case ("macos", .home) where to != "macos":
            return [
                ("⌘C  ⌘V  ⌘X  ⌘Z  ⌘S  ⌘A  ⌘F", "Ctrl+C  Ctrl+V  Ctrl+X  Ctrl+Z  Ctrl+S  Ctrl+A  Ctrl+F"),
                ("⌘Tab", "Alt+Tab: switch windows"),
                ("⌘Space", to == "windows" ? "Start menu" : "App launcher"),
                ("⌘ alone", superKey),
                ("⌘Q", "Alt+F4: close the window"),
                ("⌘←  ⌘→", "Home  End"),
                ("⌥", "Alt"),
                ("⌃", "Ctrl (⌃C still stops a program in a terminal)"),
            ]
        case ("macos", _):
            return [("⌘", superKey), ("⌥", "Alt"), ("⌃", "Ctrl"), ("⌘C, ⌘V…", "\(superKey)+C, +V… (use ⌃C, ⌃V to copy and paste on \(pc))")]
        case (_, .home) where to == "macos":
            return [
                ("Ctrl+C  Ctrl+V  Ctrl+Z  Ctrl+S", "⌘C  ⌘V  ⌘Z  ⌘S"),
                ("Alt+Tab", "⌘Tab: switch apps"),
                ("Alt+F4", "⌘Q: quit the app"),
                ("Windows key alone", "Spotlight"),
                ("Windows key + a key", "⌃ + that key (⌃↑ Mission Control)"),
                ("Alt", "⌥"),
            ]
        default:
            return [("Ctrl", to == "macos" ? "⌃" : "Ctrl"), ("Alt", to == "macos" ? "⌥" : "Alt"), ("Windows key", to == "macos" ? "⌘" : superKey)]
        }
    }
}
