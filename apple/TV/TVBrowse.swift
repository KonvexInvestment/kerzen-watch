import SwiftUI

struct TVSymbolRow: View {
    let quote: Quote
    var favorite: Bool

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    if favorite {
                        Image(systemName: "star.fill").font(.system(size: 21)).foregroundStyle(.yellow)
                            .accessibilityLabel("Favorit")
                    }
                    Text(quote.name).font(.system(size: 31, weight: .bold, design: .rounded))
                }
                if !quote.open.isEmpty {
                    Text("Mac  ·  " + quote.open.map(\.title).joined(separator: " "))
                        .font(.system(size: 21, weight: .medium)).foregroundStyle(Ink.muted)
                }
            }
            Spacer(minLength: 5)
            VStack(alignment: .trailing, spacing: 4) {
                Text(quote.priceText)
                    .font(.system(size: 28, weight: .medium, design: .rounded)).monospacedDigit()
                TVChange(quote: quote, size: 23, pill: false)
            }
        }
        .lineLimit(1).minimumScaleFactor(0.55)
        .padding(.horizontal, 22)
        .frame(height: 89)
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
        HStack(alignment: .top, spacing: 95) {
            VStack(alignment: .leading, spacing: 28) {
                Label("Symbol suchen", systemImage: "magnifyingglass")
                    .font(.system(size: 48, weight: .bold, design: .rounded))
                TextField("Name oder Symbol", text: $query)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.characters)
                    .focused($focus, equals: "field")
                    .accessibilityIdentifier("tv.searchField")
                    .onSubmit { if let first = results.first { focus = "symbol." + first.id } }
                Text("Durchsucht alle freigegebenen Gruppen des Macs. Du kannst auch mit der iPhone-Tastatur eingeben.")
                    .font(.system(size: 29)).foregroundStyle(Ink.muted)
                    .fixedSize(horizontal: false, vertical: true)
                TVAction(title: "Zurück", icon: "chevron.left", id: "tv.searchBack") { dismiss() }
            }
            .frame(width: 615)
            .focusSection()
            VStack(alignment: .leading, spacing: 18) {
                Text("\(results.count) Treffer").font(.headline).foregroundStyle(Ink.muted)
                if results.isEmpty {
                    Text("Kein passendes Symbol").font(.title3)
                } else {
                    ScrollViewReader { proxy in
                        ScrollView {
                            LazyVStack(spacing: 11) {
                                ForEach(results) { row in
                                    Button {
                                        choose(row)
                                        dismiss()
                                    } label: {
                                        TVSymbolRow(quote: row, favorite: reader.favorites.contains(row.id))
                                    }
                                    .buttonStyle(TVButtonStyle(card: true))
                                    .focused($focus, equals: "symbol." + row.id)
                                    .accessibilityIdentifier("tv.result." + row.id)
                                    .id(row.id)
                                }
                            }
                        }
                        .onChange(of: query) { if let first = results.first { proxy.scrollTo(first.id, anchor: .top) } }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .focusSection()
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.vertical, 40)
        .padding(.horizontal, 65)
        .background(Ink.base.ignoresSafeArea())
        .privacySensitive()
        .onAppear { focus = "field" }
        .onExitCommand { dismiss() }
    }
}

struct TVFavorite: View {
    @Environment(Reader.self) private var reader
    let row: Quote

    var body: some View {
        let active = reader.favorites.contains(row.id)
        TVAction(title: active ? "Aus Favoriten entfernen" : "Zu Favoriten",
                 icon: active ? "star.fill" : "star", iconOnly: true, selected: active, id: "tv.star") {
            Task { await reader.toggleFavorite(row.id) }
        }
    }
}
