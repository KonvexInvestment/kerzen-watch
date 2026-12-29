import SwiftUI

/// Eine gemeinsame Mac-Abfrage pro Seite. Beim Öffnen einer einzelnen Kachel
/// übernimmt die normale Chartansicht den Abruf, inklusive größerer Historie.
struct PhoneWall: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("chart.grid.size") private var preferredSize = ChartGridSize.three
    @AppStorage("chart.grid.interval") private var interval = Interval.five
    @AppStorage("chart.style") private var plot = PlotType.candles
    @State var scope: WatchScope
    var close: () -> Void
    @State private var anchor: String?
    @State private var detail = false

    var body: some View {
        NavigationStack {
            GeometryReader { geo in
                if let snapshot = reader.snapshot {
                    wall(snapshot, in: geo.size)
                } else {
                    Unavailable()
                }
            }
            .background(PhoneBackground())
            .toolbar(.hidden, for: .navigationBar)
            .navigationDestination(isPresented: $detail) {
                PhoneChart(wide: UIDevice.current.userInterfaceIdiom == .pad)
            }
        }
        .onChange(of: reader.selection) {
            if reader.selection == nil { detail = false }
        }
        .onChange(of: detail) {
            if !detail, let selection = reader.selection { anchor = selection.symbol }
        }
        .privacySensitive()
    }

    private func wall(_ snapshot: Snapshot, in bounds: CGSize) -> some View {
        let compact = bounds.height < 460
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let available = ChartGridSize.supported(width: bounds.width, height: bounds.height - 126,
                                                pad: isPad && !typeSize.isAccessibilitySize)
        let size = available.contains(preferredSize) ? preferredSize : available.last ?? .two
        let rows = snapshot.browse(scope: scope, favorites: reader.favorites).flatMap(\.rows)
        let page = ChartPage(rows: rows, size: size, index: 0, anchor: anchor)
        let legacy = snapshot.grid == nil
        let request = detail || legacy ? nil : page.request(interval)
        let scopes = [WatchScope.all, .favorites] + snapshot.groups.map { .group($0.title) }
        return VStack(spacing: compact ? 4 : 10) {
            HStack(spacing: 8) {
                Button(action: close) {
                    Image(systemName: "xmark").frame(width: 44, height: 44)
                }
                .accessibilityLabel("Raster schließen")
                .accessibilityIdentifier("wall.close")
                .keyboardShortcut(.cancelAction)
                .floatingControls()
                Menu {
                    Picker("Gruppe", selection: $scope) {
                        ForEach(scopes, id: \.self) { Text($0.title).tag($0) }
                    }
                } label: {
                    HStack(spacing: 5) {
                        Text(scope.title).font(.system(.headline, design: .rounded))
                        Image(systemName: "chevron.down").font(.caption.bold())
                    }
                    .frame(minHeight: 44)
                }
                .accessibilityLabel("Gruppe")
                .accessibilityValue(scope.title)
                .accessibilityIdentifier("wall.scope")
                Spacer(minLength: 0)
                if compact { SourceLabel(list: true) }
                HStack(spacing: 2) {
                    if !legacy {
                        Menu {
                            Picker("Intervall", selection: $interval) {
                                ForEach(Interval.allCases, id: \.self) { Text($0.title).tag($0) }
                            }
                        } label: {
                            menuLabel(interval.title)
                        }
                        .accessibilityLabel("Intervall")
                        .accessibilityValue(interval.title)
                        .accessibilityIdentifier("wall.interval")
                        PlotStyleButton(plot: $plot)
                    }
                    if available.count > 1 {
                        Menu {
                            Picker("Raster", selection: $preferredSize) {
                                ForEach(available, id: \.self) { Text($0.title).tag($0) }
                            }
                        } label: {
                            menuLabel(size.title)
                        }
                        .accessibilityLabel("Rastergröße")
                        .accessibilityValue(size.title)
                        .accessibilityIdentifier("wall.size")
                    }
                }
                .padding(.horizontal, 6)
                .floatingControls()
                if compact { paging(page, rows) }
            }
            .font(.body.weight(.medium))
            .lineLimit(1).minimumScaleFactor(0.7)
            if legacy {
                Label("Tagesverläufe · Kerzen ab Mac-Build 6", systemImage: "info.circle")
                    .font(.footnote).foregroundStyle(Ink.warning)
            }
            if reader.error != nil { RetryNotice() }
            if page.rows.isEmpty {
                ContentUnavailableView {
                    Label(scope == .favorites ? "Keine Favoriten" : "Gruppe ist leer",
                          systemImage: scope == .favorites ? "star" : "square.grid.2x2")
                } description: {
                    Text("Wähle oben eine Gruppe oder markiere Titel in der Watchlist mit dem Stern.")
                } actions: {
                    Button("Alle Symbole") { scope = .all }
                }
            } else {
                tiles(page, snapshot, rows)
                    .contentShape(Rectangle())
                    .simultaneousGesture(DragGesture(minimumDistance: 24).onEnded { drag in
                        let x = drag.translation.width
                        guard abs(x) > max(45, abs(drag.translation.height) * 1.4) else { return }
                        turn(page, rows, by: x < 0 ? 1 : -1)
                    })
            }
            if !compact {
                HStack {
                    SourceLabel(list: true)
                    Spacer(minLength: 4)
                    paging(page, rows)
                }
            }
        }
        .padding(.horizontal, isPad ? 18 : 10)
        .padding(.vertical, compact ? 2 : 8)
        .onChange(of: scope) { anchor = nil }
        .onChange(of: scopes) { if !scopes.contains(scope) { scope = .all } }
        .onChange(of: request, initial: true) { reader.grid = request }
        .sensoryFeedback(.selection, trigger: page.index)
    }

    private func menuLabel(_ text: String) -> some View {
        HStack(spacing: 3) {
            Text(text)
            Image(systemName: "chevron.down").font(.caption2.weight(.bold))
        }
        .frame(minWidth: 48, minHeight: 44)
        .padding(.horizontal, 4)
    }

    private func paging(_ page: ChartPage, _ rows: [Quote]) -> some View {
        HStack(spacing: 0) {
            Button { turn(page, rows, by: -1) } label: {
                Image(systemName: "chevron.left").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Vorige Seite")
            .accessibilityIdentifier("wall.previous")
            .keyboardShortcut(.leftArrow, modifiers: .command)
            .disabled(page.index == 0)
            Text("\(page.index + 1) / \(page.total)")
                .font(.subheadline.monospacedDigit().weight(.medium))
                .lineLimit(1).minimumScaleFactor(0.65)
                .accessibilityLabel("Seite \(page.index + 1) von \(page.total)")
                .accessibilityIdentifier("wall.page")
            Button { turn(page, rows, by: 1) } label: {
                Image(systemName: "chevron.right").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Nächste Seite")
            .accessibilityIdentifier("wall.next")
            .keyboardShortcut(.rightArrow, modifiers: .command)
            .disabled(page.index + 1 >= page.total)
        }
        .floatingControls()
    }

    private func turn(_ page: ChartPage, _ rows: [Quote], by delta: Int) {
        let index = page.index + delta
        guard (0..<page.total).contains(index) else { return }
        let next = ChartPage(rows: rows, size: page.size, index: index)
        withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) {
            anchor = next.rows.first?.id
        }
    }

    private func tiles(_ page: ChartPage, _ snapshot: Snapshot, _ rows: [Quote]) -> some View {
        let charts = Dictionary(uniqueKeysWithValues: (snapshot.grid ?? [])
            .filter { $0.interval == interval }.map { ($0.id, $0) })
        let gap: CGFloat = 9
        return GeometryReader { geo in
            let width = max(1, (geo.size.width + gap) / CGFloat(page.columns) - gap)
            let height = max(1, (geo.size.height + gap) / CGFloat(page.rowCount) - gap)
            VStack(spacing: gap) {
                ForEach(0..<page.rowCount, id: \.self) { row in
                    HStack(spacing: gap) {
                        ForEach(0..<page.columns, id: \.self) { column in
                            let i = row * page.columns + column
                            if page.rows.indices.contains(i) {
                                let quote = page.rows[i]
                                let chart = charts[quote.id]
                                Button {
                                    anchor = quote.id
                                    reader.grid = nil
                                    reader.route = SymbolRoute(title: scope.title, rows: rows)
                                    reader.selection = Selection(symbol: quote.id, interval: interval)
                                    detail = true
                                } label: {
                                    PhoneTile(quote: quote, series: chart, plot: plot,
                                              legacy: snapshot.grid == nil, note: snapshot.note,
                                              offline: reader.cached, compact: height < 147,
                                              width: width)
                                        .frame(width: width, height: height)
                                        .panel(radius: 16)
                                        .contentShape(.rect(cornerRadius: 16))
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("\(quote.name), \(quote.priceText), \(quote.change)")
                                .accessibilityValue(chart?.bars.isEmpty == false
                                    ? "\(interval.title), \(chart?.bars.count ?? 0) Kerzen"
                                    : snapshot.grid == nil ? "Tagesverlauf" : "Ohne Kerzen")
                                .accessibilityHint("Einzelchart öffnen")
                                .accessibilityIdentifier("wall.tile." + quote.id)
                                .contextMenu { FavoriteAction(row: quote) }
                            }
                        }
                    }
                }
            }
            .frame(width: geo.size.width, height: geo.size.height)
        }
    }
}

private struct PhoneTile: View {
    let quote: Quote
    let series: Series?
    let plot: PlotType
    let legacy: Bool
    let note: String?
    let offline: Bool
    let compact: Bool
    let width: CGFloat

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? 3 : 8) {
            HStack(spacing: 5) {
                Text(quote.name).font(.system(.headline, design: .rounded))
                Spacer(minLength: 0)
                if quote.stale {
                    Image(systemName: "clock").foregroundStyle(Ink.warning)
                        .accessibilityLabel("Kurs veraltet")
                }
                if compact || width > 300 { price }
                ChangeBadge(quote: quote)
            }
            if !compact && width <= 300 { price }
            if let series, !series.bars.isEmpty {
                PriceChart(series: series, window: ChartWindow(count: width < 220 ? 34 : 56),
                           type: plot, showVolume: false, showStudies: false, showsAxes: false)
                    .opacity(quote.stale || offline ? 0.6 : 1)
                    .overlay(alignment: .bottomLeading) {
                        if !["live", "Testdaten"].contains(series.status) {
                            Text(series.status).font(.caption2.weight(.medium))
                                .foregroundStyle(Ink.warning)
                                .padding(.horizontal, 5).padding(.vertical, 2)
                                .background(Ink.base.opacity(0.85), in: Capsule())
                        }
                    }
            } else if legacy && quote.spark.count > 1 {
                Sparkline(values: quote.spark, color: Ink.change(quote.change))
            } else if !legacy && !offline && (series?.status == "lädt" ||
                                               (series == nil && (note == nil || note == "Raster wird geladen"))) {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Text(offline ? "Offline" : series?.status ?? note ?? "Kein Tagesverlauf")
                    .font(.caption).foregroundStyle(Ink.muted)
                    .lineLimit(2).multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .lineLimit(1).minimumScaleFactor(0.63)
        .padding(compact ? 7 : 12)
    }

    private var price: some View {
        Text(quote.priceText)
            .font(.system(compact ? .subheadline : .title3, design: .rounded, weight: .semibold))
            .monospacedDigit()
            .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
    }
}
