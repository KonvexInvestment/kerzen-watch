import SwiftUI

struct LibraryPanel: View {
    @Environment(Reader.self) private var reader
    let snapshot: Snapshot
    let wide: Bool
    var openGrid: () -> Void
    var search: () -> Void
    @State private var confirmClear = false
    @AppStorage("chart.style") private var plot = PlotType.candles

    var body: some View {
        let saved = reader.history.entries
        let opened = snapshot.rows.filter { !$0.open.isEmpty }
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Button(action: openGrid) {
                    HStack {
                        Label("Mehrere Charts", systemImage: "square.grid.2x2")
                            .font(.headline)
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption.weight(.bold))
                    }
                    .padding(.horizontal, 16).frame(minHeight: 54)
                    .panel(radius: 16)
                }
                .accessibilityIdentifier("library.grid")
                if !saved.isEmpty {
                    HStack {
                        Text("Zuletzt geöffnet").font(.headline)
                        Spacer()
                        Button { confirmClear = true } label: {
                            Image(systemName: "trash").frame(width: 44, height: 44)
                        }
                        .accessibilityLabel("Verlauf leeren")
                        .accessibilityIdentifier("library.clear")
                    }
                    .padding(.bottom, -6)
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 252), spacing: 14)], spacing: 14) {
                        ForEach(saved) { chart in
                            Button {
                                reader.route = nil
                                reader.selection = chart.id
                            } label: {
                                HistoryCard(chart: chart, plot: plot,
                                            selected: wide && reader.selection == chart.id)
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
                    Text("Bis zu \(ChartHistory.limit) Charts bleiben zur Offline-Ansicht im Zwischenspeicher. Beim Öffnen fragt die App den aktuellen Stand beim Mac ab.")
                        .font(.footnote).foregroundStyle(Ink.muted)
                } else {
                    VStack(alignment: .leading, spacing: 14) {
                        Brand().frame(width: 46, height: 46)
                            .background(Ink.selected, in: .rect(cornerRadius: 13))
                        Text("Deine letzten Charts")
                            .font(.system(.title2, design: .rounded, weight: .bold))
                        Text("Öffne einen Wert aus der Watchlist. Die letzten \(ChartHistory.limit) Charts findest du hier auch offline mit dem zuletzt geladenen Intervall.")
                            .foregroundStyle(Ink.muted).font(.subheadline)
                        Button(action: search) {
                            Label("Symbol suchen", systemImage: "magnifyingglass")
                        }
                        .buttonStyle(.bordered)
                        .accessibilityIdentifier("library.search")
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(20).panel()
                }
                if !opened.isEmpty {
                    Label("Am Mac geöffnet", systemImage: "desktopcomputer")
                        .font(.headline).padding(.top, 8)
                    ForEach(opened) { row in
                        ForEach(row.open, id: \.self) { interval in
                            Button {
                                reader.route = SymbolRoute(title: "Am Mac geöffnet", rows: opened)
                                reader.selection = Selection(symbol: row.id, interval: interval)
                            } label: {
                                HStack {
                                    Text(row.name).font(.headline)
                                    Text(interval.title).font(.subheadline.weight(.medium)).foregroundStyle(Ink.accent)
                                    Spacer()
                                    Text(row.priceText).monospacedDigit()
                                    Image(systemName: "chevron.right").font(.caption).foregroundStyle(Ink.muted)
                                }
                                .lineLimit(1).minimumScaleFactor(0.7)
                                .padding(14).panel(radius: 14)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(.horizontal, 16).padding(.top, 6).padding(.bottom, 24)
        }
        .refreshable { await reader.refresh() }
        .confirmationDialog("Lokalen Chartverlauf leeren?", isPresented: $confirmClear, titleVisibility: .visible) {
            Button("Verlauf leeren", role: .destructive) { Task { await reader.removeSaved(nil) } }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Deine Favoriten und die Daten auf dem Mac bleiben erhalten. Offene Charts können beim nächsten Abruf wieder gespeichert werden.")
        }
    }
}

private struct HistoryCard: View {
    let chart: SavedChart
    let plot: PlotType
    let selected: Bool

    var body: some View {
        let series = chart.series
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 7) {
                Text(series.name).font(.system(.headline, design: .rounded, weight: .bold))
                Text(series.interval.title)
                    .font(.caption.weight(.bold)).foregroundStyle(Ink.accent)
                    .padding(.horizontal, 7).padding(.vertical, 4)
                    .background(Ink.accent.opacity(0.12), in: Capsule())
                Spacer(minLength: 4)
                if let bar = series.bars.last {
                    Text(series.prices.text(bar.close)).font(.headline).monospacedDigit()
                }
            }
            .lineLimit(1).minimumScaleFactor(0.65)
            PriceChart(series: series, window: ChartWindow(count: 54), type: plot, showVolume: false,
                       showStudies: false, showsAxes: false)
                .frame(height: 88)
                .accessibilityHidden(true)
            HStack {
                Image(systemName: "clock.arrow.circlepath")
                Text("Stand")
                Text(Date(timeIntervalSince1970: Double(chart.at)), format: .dateTime.day().month().hour().minute())
                Spacer()
                Image(systemName: "arrow.up.right")
            }
            .font(.caption.weight(.medium)).foregroundStyle(Ink.muted)
        }
        .padding(16).panel()
        .overlay {
            if selected { RoundedRectangle(cornerRadius: 20).strokeBorder(Ink.accent, lineWidth: 1.5) }
        }
        .accessibilityElement(children: .combine)
    }
}
