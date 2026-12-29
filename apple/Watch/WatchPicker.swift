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
            List {
                if let snapshot = reader.snapshot {
                    if search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        let scopes = [WatchScope.all, .favorites] + snapshot.groups.map { .group($0.title) }
                        let stars = Set(snapshot.watchFavorites ?? [])
                        ForEach(scopes, id: \.self) { item in
                            let count = snapshot.browse(scope: item, favorites: stars).reduce(0) { $0 + $1.rows.count }
                            Button {
                                scope = item
                                dismiss()
                            } label: {
                                HStack(spacing: 5) {
                                    Image(systemName: icon(item))
                                        .font(.footnote.weight(.medium))
                                        .foregroundStyle(item == .favorites ? Color.yellow : Ink.accent)
                                        .frame(width: 20)
                                    Text(item.title).font(.body.weight(.medium))
                                        .lineLimit(2).minimumScaleFactor(0.8)
                                    Spacer(minLength: 0)
                                    if scope == item {
                                        Image(systemName: "checkmark").foregroundStyle(Ink.accent)
                                    } else {
                                        Text("\(count)").font(.footnote.monospacedDigit()).foregroundStyle(Ink.muted)
                                    }
                                }
                            }
                            .accessibilityAddTraits(item == scope ? .isSelected : [])
                            .accessibilityIdentifier("watch.scope." + item.title)
                        }
                        Section {
                            Picker("Sortieren", selection: $order) {
                                ForEach(WatchOrder.allCases, id: \.self) { Text($0.title).tag($0) }
                            }
                            .pickerStyle(.navigationLink)
                            Button {
                                reader.retry()
                                dismiss()
                            } label: { Label("Aktualisieren", systemImage: "arrow.clockwise") }
                        }
                    } else {
                        let rows = snapshot.matchingSymbols(search)
                        if rows.isEmpty { Text("Kein Treffer").foregroundStyle(Ink.muted) }
                        ForEach(rows) { row in
                            Button {
                                selected = row.id
                                dismiss()
                            } label: { WatchQuote(row: row) }
                        }
                    }
                }
            }
            .searchable(text: $search, prompt: "Symbol suchen")
            .navigationTitle("Auswahl")
            .navigationBarTitleDisplayMode(.inline)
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

struct WatchIntervals: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List(Interval.allCases, id: \.self) { option in
                Button {
                    reader.interval = option
                    dismiss()
                } label: {
                    HStack {
                        Text(option.title).font(.body.monospacedDigit().weight(.medium))
                        Spacer()
                        if reader.interval == option {
                            Image(systemName: "checkmark").foregroundStyle(Ink.accent)
                        }
                    }
                }
                .accessibilityAddTraits(reader.interval == option ? .isSelected : [])
                .accessibilityIdentifier("watch.interval." + option.rawValue)
            }
            .navigationTitle("Intervall")
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}
