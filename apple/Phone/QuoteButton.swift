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
            HStack(spacing: Space.medium) {
                symbol
                    .frame(maxWidth: .infinity, alignment: .leading)
                if sparks, !typeSize.isAccessibilitySize, quote.spark.count > 1 {
                    Sparkline(values: quote.spark, color: color)
                        .opacity(quote.stale ? 0.6 : 1)
                        .frame(width: wide ? 64 : 80, height: 26)
                }
                VStack(alignment: .trailing, spacing: 2) {
                    Text(quote.priceText)
                        .font(.body.weight(.semibold))
                        .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
                    // „Verzögert“ steht wie „Veraltet“ unter dem Namen.
                    Text(quote.delayed || quote.change.isEmpty ? "–" : quote.change)
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(color)
                }
                .monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.65)
                .frame(minWidth: wide ? 72 : 80, alignment: .trailing)
                .layoutPriority(1)
            }
            .padding(.horizontal, Space.small)
            .padding(.vertical, Space.small)
            .frame(minHeight: 60)
            .background(selected ? Ink.selected : Color.clear, in: .rect(cornerRadius: Space.controlRadius))
            .contentShape(Rectangle())
            .accessibilityElement(children: .combine)
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 0, leading: Space.small, bottom: 0, trailing: Space.small))
        .listRowBackground(Color.clear)
        .listRowSeparatorTint(Ink.line)
        .listRowSeparator(.hidden, edges: .top)
        .listRowSeparator(selected ? .hidden : .visible, edges: .bottom)
        .alignmentGuide(.listRowSeparatorLeading) { _ in Space.small }
        .alignmentGuide(.listRowSeparatorTrailing) { $0.width - Space.small }
        .accessibilityIdentifier(didOpen == nil ? "watchlist.\(quote.id)" : "search.result.\(quote.id)")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .swipeActions(edge: .leading) {
            FavoriteAction(row: quote).tint(Ink.faint)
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

    private var color: Color {
        quote.stale || quote.delayed ? Ink.muted : Ink.change(quote.change)
    }

    private var symbol: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(quote.name).font(.body.weight(.semibold))
                    .foregroundStyle(Ink.bright)
                    .lineLimit(2).minimumScaleFactor(0.72)
                if reader.favorites.contains(quote.id) {
                    Image(systemName: "star.fill").font(.caption2).foregroundStyle(Ink.star)
                        .accessibilityLabel("Favorit")
                }
            }
            SwiftUI.Group {
                if quote.stale || quote.delayed {
                    let both = quote.stale && quote.delayed
                    note(both ? "Veraltet, verzögert" : quote.stale ? "Veraltet" : "Verzögert",
                         icon: "clock", color: Ink.warning)
                        .accessibilityLabel(both ? "Kurs veraltet und verzögert"
                            : quote.stale ? "Kurs veraltet" : "Kurs verzögert")
                } else if quote.weekend {
                    note("Wochenende", icon: "moon", color: Ink.muted)
                        .accessibilityLabel("Impliziter Wochenendkurs")
                } else if !quote.open.isEmpty {
                    note(quote.open.map(\.title).joined(separator: ", "), icon: "desktopcomputer", color: Ink.muted)
                        .accessibilityLabel("Am Mac geöffnet, " + quote.open.map(\.title).joined(separator: ", "))
                }
            }
            .font(.footnote).lineLimit(1).minimumScaleFactor(0.75)
        }
    }

    private func note(_ text: String, icon: String, color: Color) -> some View {
        HStack(spacing: Space.tight) {
            Image(systemName: icon).imageScale(.small)
            Text(text)
        }
        .foregroundStyle(color)
        .accessibilityElement(children: .ignore)
    }
}

struct SymbolSearch: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @FocusState private var focused: Bool
    @State private var query = ""

    var body: some View {
        NavigationStack {
            VStack(spacing: Space.small) {
                HStack(spacing: Space.small) {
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
                        Button { query = "" } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(Ink.muted)
                                .frame(width: 44, height: 44).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .padding(.trailing, -Space.medium)
                        .accessibilityLabel("Suche löschen")
                    }
                }
                .padding(.horizontal, Space.medium)
                .frame(minHeight: 44)
                .panel(radius: Space.controlRadius)
                .padding(.horizontal, Space.edge)

                List(results) { quote in
                    QuoteButton(quote: quote) { dismiss() }
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .scrollDismissesKeyboard(.interactively)
                .overlay {
                    if results.isEmpty {
                        ContentUnavailableView("Kein Treffer", systemImage: "magnifyingglass",
                                               description: Text("Die Suche umfasst die Symbole, die dein Mac für dieses Gerät freigibt."))
                    }
                }
            }
            .background(PhoneBackground())
            .navigationTitle("Alle Symbole")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Schließen", systemImage: "xmark") { dismiss() }
                        .tint(Ink.bright)
                        .accessibilityIdentifier("search.close")
                }
            }
            .onAppear { focused = true }
        }
        .sheetSurface()
    }

    private var results: [Quote] { reader.snapshot?.matchingSymbols(query) ?? [] }
}
