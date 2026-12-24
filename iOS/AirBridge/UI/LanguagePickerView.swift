import SwiftUI

/// Settings › Language: every language AirBridge has, with iOS's own search bar on top. Search goes by any name a language has,
/// in English, in its own script or in any of the app's languages (Chinese, 中文, zhongwen, Chinesisch): see LanguageSearch.
struct LanguagePickerView: View {
    @ObservedObject private var language = Language.shared
    @Environment(\.dismiss) private var dismiss
    @State var query = ""

    var body: some View {
        let codes = LanguageSearch.filter(Language.choices.map(\.code), query: query, systemLabel: Language.name(""))
        List {
            ForEach(codes, id: \.self) { c in
                Button { pick(c) } label: { LanguagePickRow(code: c, chosen: c == language.chosen) }
                    .foregroundStyle(Ink.text)
            }
        }
        .overlay {
            if codes.isEmpty {
                ContentUnavailableView(tr("No language matches “{0}”", query.trimmingCharacters(in: .whitespaces)), systemImage: "magnifyingglass")
            }
        }
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: tr("Search languages"))
        .autocorrectionDisabled()
        .textInputAutocapitalization(.never)
        .onSubmit(of: .search) { if codes.count == 1 { pick(codes[0]) } }
        .navigationTitle(tr("Language"))
        .navigationBarTitleDisplayMode(.inline)
    }

    private func pick(_ code: String) {
        dismiss()
        if code != language.chosen { language.chosen = code }
    }
}

/// One language: its own name, and under it its name in the language the app is shown in now (left out when they're the same).
private struct LanguagePickRow: View {
    let code: String
    let chosen: Bool

    var body: some View {
        let own = code.isEmpty ? Language.name("") : Language.choices.first { $0.code == code }?.name ?? code
        // Every language has its second line, also the one whose name is the same in it (#69): the rows stay alike.
        let sub = code.isEmpty ? nil : LanguageSearch.nameIn(code, ui: Words.code)
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(own).font(.body.weight(chosen ? .semibold : .regular))
                if let sub { Text(sub).font(.subheadline).foregroundStyle(.secondary) }
            }
            Spacer()
            if chosen { Image(systemName: "checkmark").font(.body.weight(.semibold)) }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(chosen ? [.isSelected] : [])
    }
}
