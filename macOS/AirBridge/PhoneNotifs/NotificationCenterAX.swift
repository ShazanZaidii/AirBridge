import AppKit
import ApplicationServices

/// Reaches macOS's own notification banners through Accessibility (the permission AirBridge already has for remote
/// control): finds a shown notification by its title and body and presses its Close or Reply, the way a person would.
/// Only notifications Notification Center is drawing right now can be reached (a banner on screen, an alert, or the
/// open Notification Center list).
enum NotificationCenterAX {
    static let bundleId = "com.apple.notificationcenterui"

    static func app() -> AXUIElement? {
        guard AXIsProcessTrusted(),
              let pid = NSRunningApplication.runningApplications(withBundleIdentifier: bundleId).first?.processIdentifier else { return nil }
        let a = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(a, 1.0)
        return a
    }

    static func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
        var v: AnyObject?
        return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
    }

    static func children(_ e: AXUIElement) -> [AXUIElement] { attr(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] }

    static func actions(_ e: AXUIElement) -> [String] {
        var names: CFArray?
        guard AXUIElementCopyActionNames(e, &names) == .success else { return [] }
        return names as? [String] ?? []
    }

    /// Custom actions read "Name:Close\nTarget:0x0\nSelector:(null)"; this gives "Close".
    static func actionTitle(_ raw: String) -> String {
        guard raw.hasPrefix("Name:") else { return raw }
        return String(raw.dropFirst(5).prefix { $0 != "\n" })
    }

    /// Every text a notification element shows (title, subtitle, body) joined, for matching.
    static func texts(_ e: AXUIElement, depth: Int = 0) -> [String] {
        var out: [String] = []
        for key in [kAXValueAttribute, kAXTitleAttribute, kAXDescriptionAttribute] {
            if let s = attr(e, key) as? String, !s.isEmpty { out.append(s) }
        }
        if depth < 4 { for c in children(e) { out += texts(c, depth: depth + 1) } }
        return out
    }

    /// One shown notification: the element that carries its actions, and what it says.
    struct Shown { let element: AXUIElement; let text: String; let actions: [String] }

    /// The notifications on screen right now, outermost element with a Close action per notification.
    static func shown() -> [Shown] {
        guard let a = app() else { return [] }
        var out: [Shown] = []
        func walk(_ e: AXUIElement, _ depth: Int) {
            let acts = actions(e)
            if acts.contains(where: { actionTitle($0) == "Close" || actionTitle($0) == "Clear" }) {
                out.append(Shown(element: e, text: texts(e).joined(separator: "\n"), actions: acts))
                return
            }
            if depth < 12 { for c in children(e) { walk(c, depth + 1) } }
        }
        for w in attr(a, kAXWindowsAttribute) as? [AXUIElement] ?? [] { walk(w, 0) }
        return out
    }

    /// Pure rule (checks): does this shown notification carry this title and body?
    static func matches(shownText: String, title: String, body: String) -> Bool {
        func norm(_ s: String) -> String { s.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
        let t = norm(shownText), want = [norm(title), norm(body)].filter { !$0.isEmpty }
        guard !want.isEmpty else { return false }
        return want.allSatisfy { w in t.contains(w) || (w.count > 60 && t.contains(String(w.prefix(60)))) }
    }

    static func find(title: String, body: String) -> Shown? {
        shown().first { matches(shownText: $0.text, title: title, body: body) }
    }

    static func perform(_ s: Shown, named title: String) -> Bool {
        guard let raw = s.actions.first(where: { actionTitle($0) == title }) else { return false }
        return AXUIElementPerformAction(s.element, raw as CFString) == .success
    }

    /// Close (or Clear) a shown notification. False when it isn't on screen.
    static func dismiss(title: String, body: String) -> Bool {
        if let s = find(title: title, body: body) { return closeIt(s, title: title, body: body) }
        // Tucked into the list: open it for a moment, close the notification there, close the list.
        return withListOpen { findInList(title: title, body: body).map { closeIt($0, title: title, body: body) } ?? false } ?? false
    }

    /// In the open list: a notification may sit inside a stack; open stacks (their "Show") until it shows by itself.
    static func findInList(title: String, body: String) -> Shown? {
        if let s = find(title: title, body: body) { return s }
        guard let a = app() else { return nil }
        var stacks: [AXUIElement] = []
        func walk(_ e: AXUIElement, _ d: Int) {
            if attr(e, kAXSubroleAttribute) as? String == "AXNotificationCenterBannerStack" {
                if matches(shownText: texts(e).joined(separator: "\n"), title: title, body: body) { stacks.insert(e, at: 0) } else { stacks.append(e) }
                return
            }
            if d < 10 { for c in children(e) { walk(c, d + 1) } }
        }
        for w in attr(a, kAXWindowsAttribute) as? [AXUIElement] ?? [] { walk(w, 0) }
        for st in stacks.prefix(8) {
            if let raw = actions(st).first(where: { actionTitle($0) == "Show" }) {
                _ = AXUIElementPerformAction(st, raw as CFString)
                usleep(350_000)
                if let s = find(title: title, body: body) { return s }
            }
        }
        return nil
    }

    /// Notification Center may answer with an error although it closed it: gone afterwards is what counts.
    private static func closeIt(_ s: Shown, title: String, body: String) -> Bool {
        let before = shown().filter { matches(shownText: $0.text, title: title, body: body) }.count
        _ = perform(s, named: "Close") || perform(s, named: "Clear")
        for _ in 0..<8 {
            usleep(150_000)
            var role: AnyObject?
            if AXUIElementCopyAttributeValue(s.element, kAXRoleAttribute as CFString, &role) == .invalidUIElement { return true }
            if shown().filter({ matches(shownText: $0.text, title: title, body: body) }).count < before { return true }
        }
        return false
    }

    /// Press Reply, type into the field that opens, and press Send. False when it can't.
    nonisolated(unsafe) static var steps: [String] = []
    static func reply(title: String, body: String, text: String) -> Bool {
        if find(title: title, body: body) != nil { return replyShown(title: title, body: body, text: text) }
        return withListOpen { findInList(title: title, body: body) != nil && replyShown(title: title, body: body, text: text) } ?? false
    }

    private static func replyShown(title: String, body: String, text: String) -> Bool {
        steps = []
        guard let s = find(title: title, body: body) else { steps.append("not found"); return false }
        // Notification Center often answers this press with an error although it opens the reply box: check the box.
        guard s.actions.contains(where: { actionTitle($0) == "Reply" }) else { steps.append("no Reply action"); return false }
        _ = perform(s, named: "Reply")
        // The banner grows a text area and a Send button; they take a moment to appear.
        for _ in 0..<30 {
            usleep(100_000)
            guard let again = find(title: title, body: body) else { steps.append("lost"); continue }
            guard let field = textField(in: again.element) else { steps.append("no field"); continue }
            steps.append("field")
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            if AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, text as CFString) != .success
                || (attr(field, kAXValueAttribute) as? String ?? "") != text {
                usleep(150_000)
                typeText(text)
                steps.append("typed")
            }
            steps.append("value=\(attr(field, kAXValueAttribute) as? String ?? "nil")")
            usleep(150_000)
            if let send = button(in: again.element, titled: ["Send"]) {
                _ = AXUIElementPerformAction(send, kAXPressAction as CFString)
                usleep(300_000)
                // Sent when the box is gone (the banner closes or collapses).
                if find(title: title, body: body).map({ textField(in: $0.element) == nil }) ?? true { return true }
            }
            _ = perform(again, named: "Send")
            usleep(300_000)
            return find(title: title, body: body).map { textField(in: $0.element) == nil } ?? true
        }
        return false
    }

    /// Types into the focused field as Unicode key events (no layout mapping needed).
    private static func typeText(_ text: String) {
        let src = CGEventSource(stateID: .hidSystemState)
        let units = Array(text.utf16)
        var i = 0
        while i < units.count {
            let chunk = Array(units[i..<min(i + 16, units.count)])
            for down in [true, false] {
                guard let e = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: down) else { continue }
                e.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
                e.post(tap: .cghidEventTap)
            }
            usleep(8_000)
            i += 16
        }
    }

    private static func textField(in e: AXUIElement, depth: Int = 0) -> AXUIElement? {
        let role = attr(e, kAXRoleAttribute) as? String
        if role == kAXTextFieldRole || role == kAXTextAreaRole { return e }
        guard depth < 8 else { return nil }
        for c in children(e) { if let f = textField(in: c, depth: depth + 1) { return f } }
        return nil
    }

    private static func button(in e: AXUIElement, titled: [String], depth: Int = 0) -> AXUIElement? {
        if attr(e, kAXRoleAttribute) as? String == kAXButtonRole,
           let t = (attr(e, kAXTitleAttribute) as? String) ?? (attr(e, kAXDescriptionAttribute) as? String), titled.contains(t) { return e }
        guard depth < 8 else { return nil }
        for c in children(e) { if let b = button(in: c, titled: titled, depth: depth + 1) { return b } }
        return nil
    }


    // MARK: the Notification Center list

    /// The menu bar clock (Control Center's extra), which opens and closes the Notification Center list.
    private static func clock() -> AXUIElement? {
        guard AXIsProcessTrusted(),
              let pid = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.controlcenter").first?.processIdentifier else { return nil }
        let cc = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(cc, 1.0)
        var bars: [AXUIElement] = []
        if let b = attr(cc, kAXExtrasMenuBarAttribute) { bars.append(b as! AXUIElement) }
        bars += children(cc)
        for bar in bars {
            for item in children(bar) where (attr(item, kAXIdentifierAttribute) as? String) == "com.apple.menuextra.clock" { return item }
        }
        return nil
    }

    static var listOpen: Bool {
        guard let a = app() else { return false }
        return (attr(a, kAXWindowsAttribute) as? [AXUIElement] ?? []).contains { w in
            children(w).contains { !children($0).isEmpty } && shownIn(w).count > 0
        }
    }

    private static func shownIn(_ w: AXUIElement) -> [Shown] {
        var out: [Shown] = []
        func walk(_ e: AXUIElement, _ d: Int) {
            if actions(e).contains(where: { actionTitle($0) == "Close" || actionTitle($0) == "Clear" }) {
                out.append(Shown(element: e, text: texts(e).joined(separator: "\n"), actions: actions(e))); return
            }
            if d < 12 { for c in children(e) { walk(c, d + 1) } }
        }
        walk(w, 0)
        return out
    }

    /// Opens the list for a moment, runs `body` while it shows, and closes it again (only if we opened it).
    static func withListOpen<T>(_ body: () -> T) -> T? {
        guard let c = clock() else { return nil }
        _ = AXUIElementPerformAction(c, kAXPressAction as CFString)
        usleep(700_000)
        let r = body()
        usleep(250_000)
        if let c2 = clock() { _ = AXUIElementPerformAction(c2, kAXPressAction as CFString) }
        return r
    }

    /// Debug: the tree as text (roles, texts, actions).
    static func dump() -> String {
        guard let a = app() else { return "no access (Accessibility off or Notification Center not running)" }
        var lines: [String] = []
        func walk(_ e: AXUIElement, _ depth: Int) {
            let role = attr(e, kAXRoleAttribute) as? String ?? "?"
            let sub = attr(e, kAXSubroleAttribute) as? String ?? ""
            let own = [kAXTitleAttribute, kAXValueAttribute, kAXDescriptionAttribute].compactMap { attr(e, $0) as? String }.filter { !$0.isEmpty }
            let acts = actions(e).map(actionTitle)
            lines.append(String(repeating: "  ", count: depth) + "\(role) \(sub) \(own) \(acts)")
            if depth < 14 { for c in children(e) { walk(c, depth + 1) } }
        }
        for w in attr(a, kAXWindowsAttribute) as? [AXUIElement] ?? [] { walk(w, 0) }
        return lines.joined(separator: "\n")
    }
}
