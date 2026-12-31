import SwiftUI

@main
struct KerzenWatchApp: App {
    @State private var reader = Reader()

    var body: some Scene {
        WindowGroup {
            WatchList()
                .modifier(ReadLifecycle())
                .environment(reader)
                #if DEBUG && targetEnvironment(simulator)
                .transformEnvironment(\.redactionReasons) { if WatchPreview.lowered { $0 = .privacy } }
                #endif
        }
        .backgroundTask(.watchConnectivity) {
            await reader.prepare()
            await PhoneBridge.shared.finishTransfer()
        }
    }
}

private struct WatchList: View {
    @Environment(Reader.self) private var reader
    @Environment(\.redactionReasons) private var redacted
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
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let snapshot = reader.snapshot, !snapshot.rows.isEmpty {
                        quotes(snapshot)
                    } else if let error = reader.error {
                        WatchNotice(text: error.localizedDescription)
                    } else if reader.snapshot == nil {
                        ProgressView("Verbinde mit iPhone …")
                            .font(.footnote).foregroundStyle(Ink.muted)
                            .frame(maxWidth: .infinity, minHeight: 110)
                    } else {
                        hint("Noch keine Titel. Füge am Mac welche zur Watchlist hinzu.")
                        WatchRefresh()
                    }
                }
                .padding(.horizontal, Space.tight)
            }
            .id(scope)
            .navigationTitle(scope == .all || (scope.group == "Depot" && redacted.contains(.privacy))
                             ? "Kerzen" : scope.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if reader.snapshot?.rows.isEmpty == false {
                    ToolbarItem(placement: .topBarLeading) {
                        Button { choosing = true } label: {
                            Image(systemName: "line.3.horizontal.decrease")
                                .foregroundStyle(scope == .all ? Ink.bright : Ink.accent)
                        }
                        .tint(Ink.selected)
                        .accessibilityLabel("Suchen und filtern")
                        .accessibilityValue(scope.title)
                        .accessibilityIdentifier("watch.filter")
                    }
                }
            }
            .navigationDestination(for: String.self) { _ in WatchDetail(scope: scope) }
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

    @ViewBuilder private func quotes(_ snapshot: Snapshot) -> some View {
        let stars = Set(snapshot.watchFavorites ?? [])
        let sections = snapshot.browse(scope: scope, favorites: stars, order: order)
        if let error = reader.error { WatchNotice(text: error.localizedDescription) }
        if sections.isEmpty {
            hint(scope == .favorites ? "Tippe am iPhone auf den Stern im Chart, um hier Favoriten zu sehen."
                 : snapshot.depotPending ? Snapshot.depotWaits + "." : "Diese Gruppe ist leer.")
            Button("Alle Symbole") { scope = .all }.buttonStyle(WatchRowStyle())
        }
        ForEach(sections) { section in
            HStack(alignment: .firstTextBaseline, spacing: Space.small) {
                if !section.title.isEmpty {
                    Text(section.title).font(.footnote.weight(.medium)).foregroundStyle(Ink.muted)
                        .lineLimit(1).accessibilityAddTraits(.isHeader)
                        .privacySensitive(section.title == "Depot")
                }
                Spacer(minLength: 0)
                if section.id == sections.first?.id { WatchConnection(place: .top, list: true) }
            }
            .padding(.horizontal, Space.small)
            .padding(.top, section.id == sections.first?.id ? 0 : Space.medium)
            ForEach(section.rows) { row in
                NavigationLink(value: row.id) {
                    WatchQuote(row: row, starred: scope != .favorites && stars.contains(row.id))
                }
                .buttonStyle(WatchRowStyle())
                .accessibilityIdentifier("watch.row." + row.id)
                .privacySensitive(snapshot.revealsDepot(row.id, in: scope))
                if row.id != section.rows.last?.id { WatchLine() }
            }
        }
        VStack(alignment: .leading, spacing: 0) {
            if snapshot.note == Snapshot.shortened { hint("Liste gekürzt. Alle Titel siehst du am iPhone.") }
            WatchConnection(place: .end, list: true).padding(.horizontal, Space.small)
            if reader.error == nil { WatchRefresh() }
        }
        .padding(.top, Space.medium)
    }

    private func hint(_ text: String) -> some View {
        Text(text).font(.footnote).foregroundStyle(Ink.muted)
            .fixedSize(horizontal: false, vertical: true)
            .padding(Space.small)
    }
}

extension Snapshot {
    /// Vermerk aus `WatchPacket.encoded()`. Er betrifft nur die Liste, nie den Chart.
    static let shortened = "Gekürzte Watchlist"
    var chartNote: String? { note == Self.shortened ? nil : note }
}

/// Zeile direkt auf dem Grund. Eine Fläche erscheint nur beim Antippen.
struct WatchRowStyle: ButtonStyle {
    var selected = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, Space.small)
            .padding(.vertical, Space.tight)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(selected || configuration.isPressed ? Ink.selected : .clear,
                        in: .rect(cornerRadius: Space.controlRadius))
            .contentShape(Rectangle())
    }
}

struct WatchLine: View {
    var body: some View {
        Rectangle().fill(Ink.line).frame(height: 0.5)
            .padding(.horizontal, Space.small)
            .accessibilityHidden(true)
    }
}

/// Datenstand: leise am Ende, solange alles stimmt, sonst oben. Im Vollbild
/// steht er unter dem Chart, sonst dort `note`.
struct WatchConnection: View {
    enum Place { case top, end, chart }

    @Environment(Reader.self) private var reader
    let place: Place
    var list = false
    var note: String?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 10)) { time in
            let date = list ? reader.snapshot?.date : reader.displayDate
            let outdated = date.map { abs(time.date.timeIntervalSince($0)) > 30 } ?? false
            let problem = reader.cached || outdated || (!list && reader.showingSavedChart)
            if problem, place != .end, let date {
                let today = Calendar.current.isDate(date, inSameDayAs: time.date)
                let stamp = date.formatted(today ? .dateTime.hour().minute()
                                           : .dateTime.day().month(.twoDigits).hour().minute())
                let state = reader.error == nil ? "Gespeichert" : "Offline"
                ViewThatFits(in: .horizontal) {
                    Text(state + " " + stamp)
                    Text("Stand " + stamp)
                    if place == .chart {
                        // Hier bleibt die Uhrzeit auch mit Datum stehen, nur kleiner.
                        Text("Stand " + stamp).minimumScaleFactor(0.6)
                    } else {
                        Label(stamp, systemImage: "clock.arrow.circlepath").labelStyle(.titleAndIcon)
                        Image(systemName: "clock.arrow.circlepath")
                    }
                }
                .font(.footnote.monospacedDigit()).foregroundStyle(Ink.warning)
                .lineLimit(1).minimumScaleFactor(1)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(state + ", Stand " + stamp)
            } else if !problem, place == .end {
                ConnectionLabel(compact: true, list: list)
            } else if place == .chart, let note {
                Text(note).font(.footnote).foregroundStyle(Ink.warning).minimumScaleFactor(0.6)
            }
        }
    }
}

/// Störung mit dem nächsten Schritt daneben.
private struct WatchNotice: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(text).font(.footnote).foregroundStyle(Ink.warning)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, Space.small)
            WatchRefresh(title: "Erneut versuchen")
        }
    }
}

private struct WatchRefresh: View {
    @Environment(Reader.self) private var reader
    var title = "Aktualisieren"

    var body: some View {
        Button { reader.retry() } label: {
            Label(title, systemImage: "arrow.clockwise").font(.footnote.weight(.medium))
        }
        .buttonStyle(WatchRowStyle())
    }
}

struct WatchQuote: View {
    let row: Quote
    var starred = false

    var body: some View {
        // Lange Namen bekommen die erste Zeile für sich, statt zu „SPX…“ zu schrumpfen.
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: Space.small) {
                VStack(alignment: .leading, spacing: 0) {
                    name
                    if row.stale { Text("Veraltet").font(.footnote).foregroundStyle(Ink.warning) }
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 0) {
                    price
                    WatchChange(row: row).font(.footnote)
                }
            }
            VStack(alignment: .leading, spacing: 0) {
                name
                HStack(alignment: .firstTextBaseline, spacing: Space.tight) {
                    WatchChange(row: row)
                    if row.stale {
                        Image(systemName: "clock").foregroundStyle(Ink.warning).accessibilityLabel("Veraltet")
                    }
                    Spacer(minLength: 0)
                    price.layoutPriority(1)
                }
                .font(.footnote)
            }
        }
        .monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
        .accessibilityElement(children: .combine)
    }

    private var name: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.tight) {
            Text(row.name).font(.headline)
            if starred {
                Image(systemName: "star.fill").font(.system(size: 9)).foregroundStyle(Ink.star)
                    .accessibilityLabel("Favorit")
            }
        }
    }

    private var price: some View { Text(row.priceText).font(.headline) }
}

/// Tagesänderung in Kursfarbe, bei verzögertem Kurs stattdessen der Hinweis.
private struct WatchChange: View {
    let row: Quote

    var body: some View {
        Text(row.delayed ? "Verzögert" : row.change)
            .foregroundStyle(row.delayed ? Ink.warning : row.stale ? Ink.muted : Ink.change(row.change))
    }
}

private struct WatchDetail: View {
    @Environment(Reader.self) private var reader
    @Environment(\.redactionReasons) private var redacted
    let scope: WatchScope
    @State private var expanded = false
    @AppStorage("watch.style") private var plot = PlotType.candles
    @State private var choosingInterval = false
    private var depot: Bool { reader.snapshot?.revealsDepot(reader.selection?.symbol, in: scope) ?? false }
    /// SwiftUI ersetzt nur Texte und Symbole. Titel und Zeichnung des Charts blendet die Ansicht selbst aus.
    private var masked: Bool { depot && redacted.contains(.privacy) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                if let row = reader.current { price(row) }
                if let series = reader.chart {
                    if series.status != "live" { warning(series.status) }
                    if !series.bars.isEmpty { chart(series) }
                } else if reader.error == nil && reader.snapshot?.chartNote == nil {
                    ProgressView().frame(maxWidth: .infinity, minHeight: 84)
                }
                if let note = reader.snapshot?.chartNote, reader.error == nil { warning(note) }
                if let error = reader.error { WatchNotice(text: error.localizedDescription) }
                Button { choosingInterval = true } label: {
                    HStack(spacing: Space.tight) {
                        Text("Intervall")
                        Spacer()
                        Text(reader.interval.title).foregroundStyle(Ink.muted)
                        Image(systemName: "chevron.right").font(.caption2).foregroundStyle(Ink.faint)
                    }
                    .font(.body)
                }
                .buttonStyle(WatchRowStyle())
                .accessibilityIdentifier("watch.changeInterval")
                WatchLine()
                state
                if reader.error == nil { WatchRefresh() }
            }
            .padding(.horizontal, Space.tight)
            .privacySensitive(depot)
        }
        .navigationTitle(masked ? "Chart" : reader.current?.name ?? "Chart")
        .sheet(isPresented: $choosingInterval) { WatchIntervals() }
        .fullScreenCover(isPresented: $expanded) { WatchFullChart(plot: $plot, depot: depot) }
        #if DEBUG && targetEnvironment(simulator)
        .onAppear {
            if CommandLine.arguments.contains("-PreviewFullChart") { expanded = true }
        }
        #endif
    }

    private func price(_ row: Quote) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(row.priceText).font(.system(.title, weight: .semibold))
            HStack(alignment: .firstTextBaseline, spacing: Space.small) {
                WatchChange(row: row).font(.body.weight(.medium)).layoutPriority(1)
                if row.stale { Text("Veraltet").foregroundStyle(Ink.warning) }
                else if row.weekend { Text("Wochenendkurs").foregroundStyle(Ink.muted) }
                Spacer(minLength: 0)
                WatchConnection(place: .top)
            }
            .font(.footnote)
        }
        .monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
        .padding(.horizontal, Space.small)
        .accessibilityElement(children: .combine)
    }

    private func chart(_ series: Series) -> some View {
        Button { expanded = true } label: {
            PriceChart(series: series, window: ChartWindow(count: 32), type: plot, showVolume: false)
                .opacity(masked ? 0 : 1)
                .containerRelativeFrame(.vertical) { height, _ in max(60, height - 122) }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.vertical, Space.tight)
        .padding(.horizontal, -Space.tight)
        .accessibilityLabel("Chart im Vollbild öffnen")
        .accessibilityIdentifier("watch.expand")
    }

    private var state: some View {
        VStack(alignment: .leading, spacing: Space.tight) {
            if let series = reader.chart, let bar = series.bars.last {
                Text("Letzte Kerze \(series.timestamp(bar)) \(series.clock.abbreviation(for: bar.date) ?? series.zone)")
                    .lineLimit(1).minimumScaleFactor(0.7)
                if let current = reader.current, current.priceText != series.prices.text(bar.close) {
                    Text("Schluss \(series.prices.text(bar.close))")
                }
            }
            WatchConnection(place: .end)
            if reader.chart?.bars.isEmpty == false {
                Text("Im Vollbild zoomt die Krone, Wischen verschiebt, ein Tipp zeigt die Werte.")
            }
        }
        .font(.caption2).foregroundStyle(Ink.muted)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, Space.small)
        .padding(.top, Space.small)
    }

    private func warning(_ text: String) -> some View {
        Text(text).font(.footnote).foregroundStyle(Ink.warning)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, Space.small)
    }
}
