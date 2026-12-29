import SwiftUI

struct LibraryPanel: View {
    @Environment(Reader.self) private var reader
    let snapshot: Snapshot
    let wide: Bool
    var openGrid: () -> Void
    var search: () -> Void
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var confirmClear = false
    @AppStorage("chart.style") private var plot = PlotType.candles

    var body: some View {
        let saved = reader.history.entries
        let opened = snapshot.rows.filter { !$0.open.isEmpty }
        ScrollView {
            VStack(alignment: .leading, spacing: Space.section) {
                Button(action: openGrid) {
                    HStack(spacing: Space.medium) {
                        Image(systemName: "square.grid.2x2").font(.title3)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Mehrere Charts").font(.body.weight(.semibold))
                            Text("Symbole im Raster vergleichen").font(.footnote).foregroundStyle(Ink.muted)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(Ink.faint)
                    }
                    .multilineTextAlignment(.leading)
                    .padding(.horizontal, Space.edge).padding(.vertical, Space.medium)
                    .panel()
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("library.grid")
                if saved.isEmpty { empty } else { recent(saved) }
                if !opened.isEmpty { onMac(opened) }
            }
            .padding(.horizontal, Space.edge).padding(.top, Space.tight).padding(.bottom, Space.section)
        }
        .refreshable { await reader.refresh() }
        .confirmationDialog("Lokalen Chartverlauf leeren?", isPresented: $confirmClear, titleVisibility: .visible) {
            Button("Verlauf leeren", role: .destructive) { Task { await reader.removeSaved(nil) } }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Deine Favoriten und die Daten auf dem Mac bleiben erhalten. Offene Charts können beim nächsten Abruf wieder gespeichert werden.")
        }
    }

    private func recent(_ saved: [SavedChart]) -> some View {
        VStack(alignment: .leading, spacing: Space.small) {
            SectionLine(title: "Zuletzt geöffnet") {
                Button("Leeren") { confirmClear = true }
                    .font(.subheadline).foregroundStyle(Ink.muted).buttonStyle(.plain)
                    .frame(minWidth: 44, minHeight: 44, alignment: .trailing).contentShape(Rectangle())
                    .accessibilityLabel("Verlauf leeren")
                    .accessibilityIdentifier("library.clear")
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 252 : 144),
                                         spacing: Space.small)], spacing: Space.small) {
                ForEach(saved) { chart in
                    Button {
                        reader.route = nil
                        reader.selection = chart.id
                    } label: {
                        HistoryCard(chart: chart, plot: plot, selected: wide && reader.selection == chart.id)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("history.\(chart.id.symbol).\(chart.id.interval.rawValue)")
                    .contextMenu {
                        if let row = snapshot.quote(for: chart.id.symbol) {
                            FavoriteAction(row: row)
                        }
                        Button("Aus Verlauf entfernen", systemImage: "trash", role: .destructive) {
                            Task { await reader.removeSaved(chart.id) }
                        }
                    }
                }
            }
            Text("Die letzten \(ChartHistory.limit) Charts bleiben auf diesem Gerät und öffnen auch offline. Mit Verbindung lädt die App den aktuellen Stand vom Mac.")
                .font(.footnote).foregroundStyle(Ink.muted)
                .padding(.top, Space.tight)
        }
    }

    private var empty: some View {
        VStack(alignment: .leading, spacing: Space.small) {
            Text("Noch kein Chart geöffnet").font(.body.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            Text("Tippe in der Watchlist auf ein Symbol. Die letzten \(ChartHistory.limit) Charts findest du dann hier, auch offline.")
                .font(.subheadline).foregroundStyle(Ink.muted)
            Button(action: search) {
                Label("Symbol suchen", systemImage: "magnifyingglass")
                    .font(.subheadline.weight(.medium)).foregroundStyle(Ink.accent)
                    .frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("library.search")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func onMac(_ opened: [Quote]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionLine(title: "Am Mac geöffnet") {}
            ForEach(opened) { row in
                ForEach(row.open, id: \.self) { interval in
                    Button {
                        reader.route = SymbolRoute(title: "Am Mac geöffnet", rows: opened)
                        reader.selection = Selection(symbol: row.id, interval: interval)
                    } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(row.name).font(.body.weight(.semibold))
                            Text(interval.title).font(.subheadline).foregroundStyle(Ink.muted)
                            Spacer(minLength: Space.small)
                            Text(row.priceText).font(.body.weight(.semibold)).monospacedDigit()
                                .foregroundStyle(row.stale ? Ink.muted : Ink.bright)
                        }
                        .lineLimit(1).minimumScaleFactor(0.7)
                        .frame(minHeight: 48).contentShape(Rectangle())
                        .accessibilityElement(children: .combine)
                    }
                    .buttonStyle(.plain)
                    Rectangle().fill(Ink.line).frame(height: 0.5)
                }
            }
        }
    }
}

private struct HistoryCard: View {
    let chart: SavedChart
    let plot: PlotType
    let selected: Bool

    var body: some View {
        let series = chart.series
        VStack(alignment: .leading, spacing: Space.small) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(series.name).font(.body.weight(.semibold))
                Text(series.interval.title).font(.subheadline).foregroundStyle(Ink.muted)
            }
            PriceChart(series: series, window: ChartWindow(count: 34), type: plot, showVolume: false,
                       showStudies: false, showsAxes: false)
                .frame(height: 64)
                .accessibilityHidden(true)
            HStack(alignment: .firstTextBaseline, spacing: Space.tight) {
                if let bar = series.bars.last {
                    Text(series.prices.text(bar.close)).font(.subheadline.weight(.semibold))
                        .layoutPriority(1)
                }
                Spacer(minLength: 0)
                Text(stamp).font(.caption).foregroundStyle(Ink.muted)
            }
            .monospacedDigit()
        }
        .lineLimit(1).minimumScaleFactor(0.65)
        .padding(Space.medium)
        .background(selected ? Ink.selected : Ink.panel, in: .rect(cornerRadius: Space.cardRadius))
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    /// Zeitpunkt des letzten Abrufs: heute die Uhrzeit, sonst der Tag.
    private var stamp: String {
        let date = Date(timeIntervalSince1970: Double(chart.at))
        return "Stand " + (Calendar.current.isDateInToday(date)
            ? date.formatted(.dateTime.hour().minute())
            : date.formatted(.dateTime.day().month(.twoDigits)))
    }
}
