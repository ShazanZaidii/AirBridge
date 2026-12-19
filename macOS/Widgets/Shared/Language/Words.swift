import Foundation
import SwiftUI
import Combine
import WidgetKit
#if os(macOS)
import AppKit
#endif

/// The app in the user's language. English is the key; the other languages are in Words.json, made from i18n/*.json, the same lists
/// for every system (tools/i18n/build.py). What has no translation yet stays English.
nonisolated func tr(_ english: String, _ with: Any?...) -> String {
    var s = Words.find(english)
    for (i, v) in with.enumerated() { s = s.replacingOccurrences(of: "{\(i)}", with: v.map { "\($0)" } ?? "") }
    return s
}

@MainActor
final class Language: ObservableObject {
    static let shared = Language()
    /// Code and own name, in the order the list shows them; "" = as the system is set.
    nonisolated static let choices: [(code: String, name: String)] = [
        ("", ""), ("en", "English"), ("hi", "हिन्दी"), ("bn", "বাংলা"), ("ta", "தமிழ்"), ("te", "తెలుగు"),
        ("mr", "मराठी"), ("gu", "ગુજરાતી"), ("kn", "ಕನ್ನಡ"), ("de", "Deutsch"), ("fr", "Français"), ("es", "Español"), ("ru", "Русский"), ("ko", "한국어"),
    ]
    @Published var chosen: String = UserDefaults.standard.string(forKey: Words.chosenKey) ?? "" {
        didSet {
            #if os(macOS)
            let titles = NSApp.windows.compactMap { w in Words.key(w.title).map { (w, $0) } }
            #endif
            UserDefaults.standard.set(chosen, forKey: Words.chosenKey)
            Words.reload()
            #if os(macOS)
            for (w, key) in titles { w.title = tr(key) } // the open windows' titles change along
            #endif
            Words.tellWidget()
        }
    }
    static func name(_ code: String) -> String { code.isEmpty ? tr("Same as the system") : choices.first { $0.code == code }?.name ?? code }
}

nonisolated enum Words {
    static let chosenKey = "AirBridge.language"
    private static let isWidget = Bundle.main.bundlePath.hasSuffix(".appex")
    /// The widget can't read the app's settings: the app leaves the choice beside the widget's data.
    private static var file: URL? { ScreenTimeShared.folder()?.appendingPathComponent("language") }
    static func tellWidget() {
        guard !isWidget, let file else { return }
        let now = UserDefaults.standard.string(forKey: chosenKey) ?? ""
        guard now != (try? String(contentsOf: file, encoding: .utf8)) ?? "" else { return }
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? now.write(to: file, atomically: true, encoding: .utf8)
        WidgetCenter.shared.reloadAllTimelines()
    }
    private static let lock = NSLock()
    nonisolated(unsafe) private static var list: [String: String]?

    static var code: String {
        let c = (isWidget ? file.flatMap { try? String(contentsOf: $0, encoding: .utf8) } : UserDefaults.standard.string(forKey: chosenKey)) ?? ""
        let want = c.isEmpty ? String((Locale.preferredLanguages.first ?? "en").prefix(2)) : c
        return Language.choices.contains { $0.code == want } ? want : "en"
    }

    static func reload() { lock.lock(); list = nil; lock.unlock() }

    private static func words() -> [String: String] {
        lock.lock(); defer { lock.unlock() }
        if let list { return list }
        var d: [String: String] = [:]
        if code != "en", let u = Bundle.main.url(forResource: "Words", withExtension: "json"), let raw = try? Data(contentsOf: u),
           let all = try? JSONSerialization.jsonObject(with: raw) as? [String: [String: String]] { d = all[code] ?? [:] }
        list = d
        return d
    }

    /// The English for a text shown now (a window's title), nil when it is none of ours.
    static func key(_ shown: String) -> String? {
        let d = words()
        return d.isEmpty ? (shown.isEmpty ? nil : shown) : d.first { bare($0.value) == bare(shown) }?.key.capitalizedFirst
    }

    private static func bare(_ s: String) -> String {
        var t = s[...]
        while let c = t.last, ".…।".contains(c) { t = t.dropLast() }
        return String(t)
    }

    static func find(_ english: String) -> String {
        let d = words()
        if d.isEmpty { return english }
        // One translation for "this PC" and "this Mac", for "Send Files…" and "Send files".
        var same = english
        for a in ["PC", "Mac", "iPhone"] { same = same.replacingOccurrences(of: "his \(a)", with: "his computer") }
        guard let t = d[bare(same).trimmingCharacters(in: .whitespaces).lowercased()] else { return english }
        if english.hasSuffix("…") { return bare(t) + "…" }
        if english.hasSuffix(".") { return t != bare(t) && !t.hasSuffix("…") ? t : bare(t) + (code == "hi" || code == "bn" ? "।" : ".") }
        return bare(t)
    }
}

private extension String { nonisolated var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() } }

/// Draws what is in it again when the language changes.
struct LanguageRoot<Content: View>: View {
    @ObservedObject private var language = Language.shared
    @ViewBuilder let content: () -> Content
    var body: some View { content().id(language.chosen) }
}
