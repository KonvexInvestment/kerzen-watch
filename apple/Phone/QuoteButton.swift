import SwiftUI

struct QuoteButton: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize
    @AppStorage("showSparks") private var sparks = true
    let quote: Quote
    var wide = false
    var route: SymbolRoute?
    var didOpen: (() -> Void)?

    private var selected: Bool { wide && reader.selection?.symbol == quote.id }

    var body: some View {
        Button {
            reader.route = route
            reader.selection = reader.choice(for: quote)
            didOpen?()
        } label: {
            HStack(spacing: 10) {
                symbol
                    .frame(maxWidth: .infinity, alignment: .leading)
                if sparks, !typeSize.isAccessibilitySize, quote.spark.count > 1 {
                    Sparkline(values: quote.spark, color: quote.stale ? Ink.muted : Ink.change(quote.change))
                        .frame(minWidth: 42, idealWidth: wide ? 72 : 94, maxWidth: wide ? 72 : 94,
                               minHeight: 34, maxHeight: 34)
                }
                VStack(alignment: .trailing, spacing: 4) {
                    Text(quote.priceText)
                        .font(.system(.body, design: .rounded, weight: .semibold))
                        .monospacedDigit()
                        .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
                        .lineLimit(1)
                        .minimumScaleFactor(0.65)
                    ChangeBadge(quote: quote)
                }
                .frame(minWidth: wide ? 76 : 88, alignment: .trailing)
                .layoutPriority(1)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .frame(minHeight: 64)
            .background(selected ? Ink.selected : Color.clear, in: .rect(cornerRadius: 16))
            .contentShape(Rectangle())
            .accessibilityElement(children: .combine)
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 0, leading: 8, bottom: 0, trailing: 8))
        .listRowBackground(Color.clear)
        .listRowSeparatorTint(Ink.line.opacity(0.7))
        .accessibilityIdentifier(didOpen == nil ? "watchlist.\(quote.id)" : "search.result.\(quote.id)")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .swipeActions(edge: .leading) {
            FavoriteAction(row: quote).tint(.orange)
        }
        .contextMenu {
            FavoriteAction(row: quote)
            Menu("Intervall öffnen", systemImage: "clock") {
                ForEach(Interval.allCases, id: \.self) { interval in
                    Button(interval.title) {
                        reader.route = route
                        reader.selection = Selection(symbol: quote.id, interval: interval)
                        didOpen?()
                    }
                }
            }
        }
    }

    private var symbol: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 5) {
                if reader.favorites.contains(quote.id) {
                    Image(systemName: "star.fill").font(.caption2).foregroundStyle(Ink.star)
                        .accessibilityLabel("Favorit")
                }
                Text(quote.name).font(.system(.headline, design: .rounded))
                    .foregroundStyle(Ink.bright)
                    .lineLimit(2).minimumScaleFactor(0.72)
            }
            SwiftUI.Group {
                if quote.stale {
                    HStack(spacing: 4) {
                        Image(systemName: "clock")
                        Text("Veraltet")
                    }
                    .foregroundStyle(Ink.warning)
                } else if quote.weekend {
                    Text("Wochenende").foregroundStyle(Ink.muted)
                } else if !quote.open.isEmpty {
                    HStack(spacing: 5) {
                        Image(systemName: "desktopcomputer")
                        Text(quote.open.map(\.title).joined(separator: " · "))
                    }
                    .foregroundStyle(Ink.accent)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Am Mac geöffnet, " + quote.open.map(\.title).joined(separator: ", "))
                }
            }
            .font(.caption.weight(.medium)).lineLimit(1).minimumScaleFactor(0.75)
        }
    }
}

struct SymbolSearch: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @FocusState private var focused: Bool
    @State private var query = ""

    var body: some View {
        NavigationStack {
            VStack(spacing: 8) {
                HStack(spacing: 10) {
                    Image(systemName: "magnifyingglass").foregroundStyle(Ink.muted)
                    TextField("Symbol suchen", text: $query)
                        .focused($focused)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.characters)
                        .submitLabel(.search)
                        .onSubmit {
                            if let first = results.first {
                                reader.route = nil
                                reader.selection = reader.choice(for: first)
                                dismiss()
                            }
                        }
                        .accessibilityIdentifier("search.field")
                    if !query.isEmpty {
                        Button { query = "" } label: { Image(systemName: "xmark.circle.fill") }
                            .accessibilityLabel("Suche löschen")
                    }
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 48)
                .panel(radius: 16)
                .padding(.horizontal, 16)

                List(results) { quote in
                    QuoteButton(quote: quote) { dismiss() }
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .scrollDismissesKeyboard(.interactively)
                .overlay {
                    if results.isEmpty {
                        ContentUnavailableView("Kein Treffer", systemImage: "magnifyingglass",
                                               description: Text("Durchsucht werden die freigegebenen Symbole vom Mac."))
                    }
                }
            }
            .background(PhoneBackground())
            .navigationTitle("Alle Symbole")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Schließen", systemImage: "xmark") { dismiss() }
                        .accessibilityIdentifier("search.close")
                }
            }
            .onAppear { focused = true }
        }
    }

    private var results: [Quote] { reader.snapshot?.matchingSymbols(query) ?? [] }
}
