import SwiftUI

struct TVSymbolRow: View {
    let quote: Quote
    var favorite: Bool

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 8) {
                    Text(quote.name).font(.system(size: 30, weight: .semibold))
                    if favorite {
                        Image(systemName: "star.fill").font(.system(size: 20)).foregroundStyle(Ink.star)
                            .accessibilityLabel("Favorit")
                    }
                }
                if !quote.open.isEmpty {
                    Text("Am Mac: " + quote.open.map(\.title).joined(separator: ", "))
                        .font(.system(size: 23)).foregroundStyle(Ink.muted)
                }
            }
            Spacer(minLength: 5)
            VStack(alignment: .trailing, spacing: 3) {
                Text(quote.priceText)
                    .font(.system(size: 30, weight: .medium)).monospacedDigit()
                    .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
                TVChange(quote: quote, size: 24)
            }
        }
        .lineLimit(1).minimumScaleFactor(0.6)
        .padding(.horizontal, TVSpace.inset)
        .frame(height: 88)
    }
}

struct TVSearch: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    var choose: (Quote) -> Void
    @State private var query = ""
    @FocusState private var focus: String?

    private var results: [Quote] { reader.snapshot?.matchingSymbols(query) ?? [] }

    var body: some View {
        HStack(alignment: .top, spacing: 100) {
            VStack(alignment: .leading, spacing: 28) {
                Text("Symbol suchen").font(TVFont.title).foregroundStyle(Ink.bright)
                TVField(prompt: "Name oder Symbol", text: query, focused: focus == "field") {
                    TextField("Name oder Symbol", text: $query)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.characters)
                        .focused($focus, equals: "field")
                        .accessibilityIdentifier("tv.searchField")
                        .onSubmit { if let first = results.first { focus = "symbol." + first.id } }
                }
                Text("Sucht in allen freigegebenen Gruppen des Macs. Die Eingabe geht auch mit der iPhone-Tastatur.")
                    .font(TVFont.control).foregroundStyle(Ink.muted)
                    .fixedSize(horizontal: false, vertical: true)
                TVAction(title: "Zurück", icon: "chevron.left", id: "tv.searchBack") { dismiss() }
                    .padding(.leading, -TVSpace.inset)
            }
            .frame(width: 680)
            .focusSection()
            VStack(alignment: .leading, spacing: 16) {
                Text(results.isEmpty ? "Kein passendes Symbol" : "\(results.count) Treffer")
                    .font(TVFont.control).foregroundStyle(Ink.muted)
                    .frame(height: 48)
                    .padding(.horizontal, TVSpace.inset)
                if !results.isEmpty {
                    ScrollViewReader { proxy in
                        ScrollView {
                            LazyVStack(spacing: 4) {
                                ForEach(results) { row in
                                    Button {
                                        choose(row)
                                        dismiss()
                                    } label: {
                                        TVSymbolRow(quote: row, favorite: reader.favorites.contains(row.id))
                                    }
                                    .buttonStyle(TVButtonStyle(kind: .row))
                                    .focused($focus, equals: "symbol." + row.id)
                                    .accessibilityIdentifier("tv.result." + row.id)
                                    .id(row.id)
                                }
                            }
                        }
                        .scrollIndicators(.hidden)
                        .modifier(TVFade())
                        .onChange(of: query) { if let first = results.first { proxy.scrollTo(first.id, anchor: .top) } }
                    }
                }
            }
            .padding(.trailing, -TVSpace.inset)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .focusSection()
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .background(Ink.base.ignoresSafeArea())
        .privacySensitive()
        .onAppear { focus = "field" }
        .onExitCommand { dismiss() }
    }
}

/// Listen laufen am unteren Bildrand aus, statt mitten in einer Zeile zu enden.
struct TVFade: ViewModifier {
    func body(content: Content) -> some View {
        content.mask {
            VStack(spacing: 0) {
                Rectangle()
                LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 60)
            }
            .padding(.bottom, -60)
        }
    }
}

struct TVFavorite: View {
    @Environment(Reader.self) private var reader
    let row: Quote

    var body: some View {
        let active = reader.favorites.contains(row.id)
        TVAction(title: active ? "Aus Favoriten entfernen" : "Zu Favoriten",
                 icon: active ? "star.fill" : "star", iconOnly: true, tint: active ? Ink.star : nil, id: "tv.star") {
            Task { await reader.toggleFavorite(row.id) }
        }
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}
