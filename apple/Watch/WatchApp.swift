import SwiftUI

@main
struct KerzenWatchApp: App {
    @State private var reader = Reader()

    var body: some Scene {
        WindowGroup {
            WatchList()
                .modifier(ReadLifecycle())
                .environment(reader)
        }
        .backgroundTask(.watchConnectivity) {
            await reader.prepare()
            await PhoneBridge.shared.finishTransfer()
        }
    }
}

private struct WatchList: View {
    @Environment(Reader.self) private var reader
    @State private var choosing = false
    @State private var scope = WatchScope.all
    @State private var selected: String?
    @AppStorage("watch.order") private var order = WatchOrder.original
    private var path: Binding<[String]> {
        Binding(get: { reader.selection.map { [$0.symbol] } ?? [] },
                set: { ids in reader.selection = reader.snapshot?.quote(for: ids.last).map { reader.choice(for: $0) } })
    }

    var body: some View {
        NavigationStack(path: path) {
            List {
                if let snapshot = reader.snapshot, !snapshot.rows.isEmpty {
                    let stars = Set(snapshot.watchFavorites ?? [])
                    let sections = snapshot.browse(scope: scope, favorites: stars, order: order)
                    if sections.isEmpty {
                        Text(scope == .favorites ? "Tippe am iPhone auf den Stern im Chart, um hier Favoriten zu sehen."
                             : "Diese Gruppe ist leer.").font(.footnote)
                        Button("Alle Symbole") { scope = .all }
                    }
                    ForEach(sections) { section in
                        Section {
                            ForEach(section.rows) { row in
                                NavigationLink(value: row.id) { WatchQuote(row: row, starred: stars.contains(row.id)) }
                                    .listRowBackground(RoundedRectangle(cornerRadius: 16).fill(Ink.panel))
                                    .accessibilityIdentifier("watch.row." + row.id)
                            }
                        } header: {
                            VStack(alignment: .leading, spacing: 5) {
                                if section.id == sections.first?.id {
                                    ConnectionLabel(compact: true, list: true)
                                    if let error = reader.error {
                                        Text(error.localizedDescription).font(.caption2).foregroundStyle(.orange)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    if snapshot.note == "Gekürzte Watchlist" {
                                        Text("Liste gekürzt").font(.caption2).foregroundStyle(.orange)
                                    }
                                }
                                if !section.title.isEmpty {
                                    HStack {
                                        Text(section.title).bold()
                                        Text("\(section.rows.count)").monospacedDigit().foregroundStyle(Ink.muted)
                                    }
                                    .foregroundStyle(section.title == "Depot" ? Ink.accent : Ink.bright)
                                }
                            }
                            .textCase(nil)
                        }
                    }
                } else if let error = reader.error {
                    Text(error.localizedDescription).font(.footnote).foregroundStyle(.orange)
                } else if reader.snapshot == nil {
                    ProgressView("iPhone …")
                } else {
                    Text("Watchlist am Mac ist leer.")
                }
                Button { reader.retry() } label: { Label("Aktualisieren", systemImage: "arrow.clockwise") }
            }
            .id(scope)
            .navigationTitle(scope == .all ? "Kerzen" : scope.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if reader.snapshot?.rows.isEmpty == false {
                    ToolbarItem(placement: .topBarLeading) {
                        Button { choosing = true } label: {
                            Image(systemName: scope == .all ? "line.3.horizontal.decrease" : "line.3.horizontal.decrease.circle.fill")
                        }
                        .accessibilityLabel("Suchen und filtern")
                        .accessibilityIdentifier("watch.filter")
                    }
                }
            }
            .navigationDestination(for: String.self) { _ in WatchDetail() }
            .sheet(isPresented: $choosing, onDismiss: {
                if let row = reader.snapshot?.quote(for: selected) { reader.selection = reader.choice(for: row) }
                selected = nil
            }) {
                WatchPicker(scope: $scope, order: $order, selected: $selected)
            }
            .onChange(of: reader.snapshot?.groups.map(\.title)) {
                if let group = scope.group, reader.snapshot?.groups.contains(where: { $0.title == group }) != true {
                    scope = .all
                }
            }
            #if DEBUG && targetEnvironment(simulator)
            .onAppear {
                if WatchPreview.enabled && CommandLine.arguments.contains("-PreviewPicker") { choosing = true }
            }
            #endif
        }
    }
}

struct WatchQuote: View {
    let row: Quote
    var starred = false

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 4) {
                if starred {
                    Image(systemName: "star.fill").font(.caption2).foregroundStyle(.yellow)
                        .accessibilityLabel("Favorit")
                }
                Text(row.name).font(.headline)
                if row.stale {
                    Image(systemName: "clock").font(.caption2).foregroundStyle(.orange)
                        .accessibilityLabel("Kurs veraltet")
                }
            }
            HStack(spacing: 4) {
                Text(row.priceText)
                Spacer(minLength: 0)
                Text(row.delayed ? "verzögert" : row.change)
                    .foregroundStyle(row.delayed ? .orange : row.stale ? Ink.muted : Ink.change(row.change))
            }
            .font(.footnote.monospacedDigit())
        }
        .lineLimit(1).minimumScaleFactor(0.7)
        .accessibilityElement(children: .combine)
    }
}

private struct WatchDetail: View {
    @Environment(Reader.self) private var reader
    @State private var expanded = false
    @AppStorage("watch.style") private var plot = PlotType.candles
    @State private var choosingInterval = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                if let row = reader.current {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(row.priceText).font(.title3.bold())
                        Spacer(minLength: 0)
                        Text(row.delayed ? "verzögert" : row.change).font(.footnote)
                            .foregroundStyle(row.delayed ? .orange : row.stale ? Ink.muted : Ink.change(row.change))
                    }.monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
                    if row.stale { Text("Kurs veraltet").font(.caption2).foregroundStyle(.orange) }
                    else if row.weekend { Text("Wochenendkurs").font(.caption2).foregroundStyle(Ink.muted) }
                }
                if let series = reader.chart {
                    if !series.bars.isEmpty {
                        Button { expanded = true } label: {
                            VStack(spacing: 2) {
                                PriceChart(series: series, window: ChartWindow(count: 32), type: plot)
                                    .frame(height: 84)
                                Label("Vollbild", systemImage: "arrow.up.left.and.arrow.down.right")
                                    .font(.caption2.weight(.medium)).foregroundStyle(Ink.accent)
                            }
                            .padding(6)
                            .background(Ink.panel, in: RoundedRectangle(cornerRadius: 13))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Chart im Vollbild öffnen")
                        .accessibilityIdentifier("watch.expand")
                    }
                    if series.status != "live" {
                        Text(series.status).font(.caption2).foregroundStyle(.orange)
                    }
                    if let bar = series.bars.last {
                        Text("\(series.timestamp(bar)) \(series.clock.abbreviation(for: bar.date) ?? series.zone)")
                            .font(.caption2).foregroundStyle(Ink.muted)
                            .lineLimit(1).minimumScaleFactor(0.7)
                        if let current = reader.current, current.priceText != series.prices.text(bar.close) {
                            Text("Schluss \(series.prices.text(bar.close))")
                                .font(.caption2).foregroundStyle(Ink.muted)
                        }
                    }
                } else if reader.error == nil && reader.snapshot?.note == nil {
                    ProgressView().frame(maxWidth: .infinity, minHeight: 55)
                }
                ConnectionLabel(compact: true)
                if let message = reader.error?.localizedDescription ?? reader.snapshot?.note {
                    Text(message).font(.footnote).foregroundStyle(.orange)
                }
                Button { choosingInterval = true } label: {
                    HStack {
                        Text("Intervall")
                        Spacer()
                        Text(reader.interval.title).foregroundStyle(Ink.accent)
                        Image(systemName: "chevron.right").font(.caption2)
                    }
                }
                .accessibilityIdentifier("watch.changeInterval")
                if reader.chart?.bars.isEmpty == false {
                    Text("Oben das Intervall wechseln. Mit der Krone zoomen und zum Verschieben wischen. Kerze antippen, dann die Zeit für Details.")
                        .font(.caption2).foregroundStyle(Ink.muted)
                }
                Button { reader.retry() } label: { Label("Aktualisieren", systemImage: "arrow.clockwise") }
                    .font(.footnote)
            }
            .padding(.horizontal, 4)
        }
        .navigationTitle("\(reader.current?.name ?? "Chart") · \(reader.interval.title)")
        .sheet(isPresented: $choosingInterval) { WatchIntervals() }
        .fullScreenCover(isPresented: $expanded) { WatchFullChart(plot: $plot) }
        #if DEBUG && targetEnvironment(simulator)
        .onAppear {
            if CommandLine.arguments.contains("-PreviewFullChart") { expanded = true }
        }
        #endif
    }
}
