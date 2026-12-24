import SwiftUI

/// Settings › Language, opened in place under its row: a search field that has the keyboard at once, and the list it narrows.
/// ↑ ↓ move, Return takes the language, Esc closes. Search goes by any name a language has (see LanguageSearch).
struct LanguagePicker: View {
    @ObservedObject private var language = Language.shared
    var onDone: () -> Void
    @State var query = ""
    @State private var highlight = 0
    @FocusState private var focused: Bool

    private var codes: [String] { LanguageSearch.filter(Language.choices.map(\.code), query: query, systemLabel: Language.name("")) }

    var body: some View {
        let codes = codes
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").font(.system(size: 11.5, weight: .medium)).foregroundStyle(.secondary)
                TextField(tr("Search languages"), text: $query)
                    .textFieldStyle(.plain)
                    .font(.callout)
                    .focused($focused)
                    .onSubmit { if codes.indices.contains(highlight) { pick(codes[highlight]) } }
                    .onKeyPress(.downArrow) { highlight = min(highlight + 1, max(codes.count - 1, 0)); return .handled }
                    .onKeyPress(.upArrow) { highlight = max(highlight - 1, 0); return .handled }
                    .onExitCommand(perform: onDone)
                    .accessibilityLabel(tr("Search languages"))
                if !query.isEmpty {
                    Button { query = ""; focused = true } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain).foregroundStyle(.tertiary).accessibilityLabel(tr("Clear"))
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 28)
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.primary.opacity(0.06)))
            .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Color.primary.opacity(focused ? 0.22 : 0.08)))

            if codes.isEmpty {
                Text(tr("No language matches “{0}”", query.trimmingCharacters(in: .whitespaces)))
                    .font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity).multilineTextAlignment(.center)
                    .padding(.vertical, 16)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 1) {
                            ForEach(Array(codes.enumerated()), id: \.element) { i, c in
                                LanguagePickRow(code: c, chosen: c == language.chosen, highlighted: i == highlight)
                                    .id(c)
                                    .onTapGesture { pick(c) }
                                    .onHover { if $0 { highlight = i } }
                            }
                        }
                    }
                    .scrollIndicators(.automatic)
                    .frame(height: min(CGFloat(codes.count) * 41, 246))
                    .onChange(of: highlight) { _, h in if codes.indices.contains(h) { proxy.scrollTo(codes[h]) } }
                }
            }
        }
        .padding(.top, 2)
        .padding(.bottom, Theme.xs)
        .onAppear {
            focused = true
            highlight = query.isEmpty ? (codes.firstIndex(of: language.chosen) ?? 0) : 0
        }
        .onChange(of: query) { highlight = 0 }
    }

    private func pick(_ code: String) {
        onDone()
        if code != language.chosen { language.chosen = code }
    }
}

/// One language: its own name, and under it its name in the language the app is shown in now (left out when they're the same).
private struct LanguagePickRow: View {
    let code: String
    let chosen: Bool
    let highlighted: Bool

    var body: some View {
        let own = code.isEmpty ? Language.name("") : Language.choices.first { $0.code == code }?.name ?? code
        // Every language has its second line, also the one whose name is the same in it (#69): the rows stay alike.
        let sub = code.isEmpty ? nil : LanguageSearch.nameIn(code, ui: Words.code)
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 0) {
                Text(own).font(.callout.weight(chosen ? .semibold : .regular)).lineLimit(1)
                if let sub { Text(sub).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
            }
            Spacer(minLength: 4)
            if chosen { Image(systemName: "checkmark").font(.system(size: 11, weight: .semibold)) }
        }
        .padding(.horizontal, 8)
        .frame(minHeight: 40)
        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color.primary.opacity(highlighted ? 0.08 : 0)))
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
    }
}
