import SwiftUI

struct WatchPicker: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @Binding var scope: WatchScope
    @Binding var order: WatchOrder
    @Binding var selected: String?
    @State private var search = ""

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let snapshot = reader.snapshot {
                        if search.isEmpty {
                            TextFieldLink(prompt: Text("Symbol suchen")) {
                                row("magnifyingglass", "Symbol suchen")
                            } onSubmit: { search = $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                            .buttonStyle(WatchRowStyle())
                            .accessibilityIdentifier("watch.search")
                            scopes(snapshot)
                            NavigationLink { WatchOrders(order: $order) } label: {
                                row("arrow.up.arrow.down", "Sortieren", detail: order.title)
                            }
                            .buttonStyle(WatchRowStyle())
                            .accessibilityIdentifier("watch.order")
                        } else {
                            results(snapshot)
                        }
                    }
                }
                .padding(.horizontal, Space.tight)
            }
            .navigationTitle(search.isEmpty ? "Auswahl" : "Suche")
            .navigationBarTitleDisplayMode(.inline)
            .modifier(WatchSheet())
        }
    }

    private func row(_ icon: String, _ title: String, detail: String? = nil) -> some View {
        HStack(spacing: Space.small) {
            Image(systemName: icon).font(.footnote.weight(.medium)).foregroundStyle(Ink.muted)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 0) {
                Text(title).font(.body)
                if let detail { Text(detail).font(.footnote).foregroundStyle(Ink.muted) }
            }
            .lineLimit(1).minimumScaleFactor(0.8)
            Spacer(minLength: 0)
        }
    }

    @ViewBuilder private func results(_ snapshot: Snapshot) -> some View {
        let rows = snapshot.matchingSymbols(search)
        Button { search = "" } label: {
            HStack {
                Text("„\(search)“").foregroundStyle(Ink.muted).lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "xmark").font(.footnote.weight(.semibold))
            }
        }
        .buttonStyle(WatchRowStyle())
        .accessibilityLabel("Suche nach \(search) beenden")
        WatchLine()
        if rows.isEmpty {
            Text("Kein Treffer in deiner Watchlist.").font(.footnote).foregroundStyle(Ink.muted)
                .padding(Space.small)
        }
        ForEach(rows) { row in
            Button {
                selected = row.id
                dismiss()
            } label: { WatchQuote(row: row) }
            .buttonStyle(WatchRowStyle())
            if row.id != rows.last?.id { WatchLine() }
        }
    }

    private func scopes(_ snapshot: Snapshot) -> some View {
        let scopes = [WatchScope.all, .favorites] + snapshot.groups.map { .group($0.title) }
        let stars = Set(snapshot.watchFavorites ?? [])
        return ForEach(scopes, id: \.self) { item in
            let count = snapshot.browse(scope: item, favorites: stars).reduce(0) { $0 + $1.rows.count }
            Button {
                scope = item
                dismiss()
            } label: {
                HStack(spacing: Space.small) {
                    Image(systemName: icon(item))
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(item == .favorites ? Ink.star : Ink.muted)
                        .frame(width: 20)
                    Text(item.title).font(.body)
                        .lineLimit(2).minimumScaleFactor(0.8)
                    Spacer(minLength: 0)
                    if scope == item {
                        Image(systemName: "checkmark").font(.footnote.weight(.semibold))
                    } else {
                        Text("\(count)").font(.footnote.monospacedDigit()).foregroundStyle(Ink.muted)
                    }
                }
            }
            .buttonStyle(WatchRowStyle(selected: scope == item))
            .accessibilityAddTraits(item == scope ? .isSelected : [])
            .accessibilityIdentifier("watch.scope." + item.title)
        }
    }

    private func icon(_ item: WatchScope) -> String {
        switch item {
        case .all: "list.bullet"
        case .favorites: "star.fill"
        case .group("Depot"): "briefcase.fill"
        case .group("Am Mac geöffnet"): "desktopcomputer"
        case .group: "folder"
        }
    }
}

private struct WatchOrders: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var order: WatchOrder

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                ForEach(WatchOrder.allCases, id: \.self) { option in
                    Button {
                        order = option
                        dismiss()
                    } label: {
                        HStack(spacing: Space.small) {
                            Text(option.title).font(.body).lineLimit(1).minimumScaleFactor(0.8)
                            Spacer(minLength: 0)
                            if order == option {
                                Image(systemName: "checkmark").font(.footnote.weight(.semibold))
                            }
                        }
                    }
                    .buttonStyle(WatchRowStyle(selected: order == option))
                    .accessibilityAddTraits(order == option ? .isSelected : [])
                }
            }
            .padding(.horizontal, Space.tight)
        }
        .navigationTitle("Sortieren")
        .navigationBarTitleDisplayMode(.inline)
        .containerBackground(Ink.base, for: .navigation)
    }
}

/// Blatt auf dem Grund mit ruhigem Knopf zum Schließen. Der Systemknopf wäre
/// in der Akzentfarbe gefüllt und damit lauter als der Inhalt.
struct WatchSheet: ViewModifier {
    @Environment(\.dismiss) private var dismiss
    /// Bei gesenktem Handgelenk unkenntlich, etwa Gruppennamen und Suche.
    var hidden = true

    func body(content: Content) -> some View {
        content
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: {
                        Image(systemName: "xmark").foregroundStyle(Ink.bright)
                    }
                    .tint(Ink.selected)
                    .accessibilityLabel("Schließen")
                }
            }
            .containerBackground(Ink.base, for: .navigation)
            .privacySensitive(hidden)
    }
}

struct WatchIntervals: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(spacing: Space.tight), count: 3), spacing: Space.tight) {
                    ForEach(Interval.allCases, id: \.self) { option in
                        let active = reader.interval == option
                        Button {
                            reader.interval = option
                            dismiss()
                        } label: {
                            Text(option.title).font(.title3.weight(active ? .semibold : .regular))
                                .lineLimit(1).minimumScaleFactor(0.6)
                                .foregroundStyle(active ? Ink.bright : Ink.muted)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .background(active ? Ink.selected : .clear, in: .rect(cornerRadius: Space.controlRadius))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(option.spoken)
                        .accessibilityAddTraits(active ? .isSelected : [])
                        .accessibilityIdentifier("watch.interval." + option.rawValue)
                    }
                }
                .padding(.horizontal, Space.tight)
            }
            .navigationTitle("Intervall")
            .navigationBarTitleDisplayMode(.inline)
            .modifier(WatchSheet())
        }
    }
}

private extension Interval {
    var spoken: String {
        switch self {
        case .minute: "1 Minute"
        case .five: "5 Minuten"
        case .fifteen: "15 Minuten"
        case .thirty: "30 Minuten"
        case .hour: "1 Stunde"
        case .fourHours: "4 Stunden"
        case .day: "1 Tag"
        case .week: "1 Woche"
        }
    }
}
