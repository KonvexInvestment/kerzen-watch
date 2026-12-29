import SwiftUI

struct TVBoard: View {
    @Environment(Reader.self) private var reader
    @FocusState private var hovered: String?
    @FocusState private var tileFocus: String?
    @State private var selectedTile: String?
    @State private var clean = false
    @State private var search = false
    @State private var inspecting = false
    @State private var chooseGroup = false
    @State private var chooseInterval = false
    @State private var window = ChartWindow(count: 110)
    @AppStorage("tv.plot") private var plot = PlotType.candles

    private var sections: [QuoteSection] {
        reader.snapshot?.browse(scope: reader.television.scope, favorites: reader.favorites) ?? []
    }

    private var quotes: [Quote] { sections.flatMap(\.rows) }
    private var groupTitle: String { reader.television.scope == .all ? "Alle Symbole" : reader.television.scope.title }
    private var hasFavorites: Bool {
        reader.snapshot?.rows.contains(where: { reader.favorites.contains($0.id) }) == true
    }

    private var page: ChartPage? {
        reader.television.page(in: reader.snapshot, favorites: reader.favorites)
    }

    var body: some View {
        @Bindable var reader = reader
        SwiftUI.Group {
            if inspecting, let series = reader.chart, !series.bars.isEmpty {
                TVInspection(series: series, plot: plot) { inspecting = false }
            } else {
                board
            }
        }
        .onChange(of: reader.chart?.selection) { if reader.chart == nil { inspecting = false } }
        .alert("Favoriten konnten nicht gespeichert werden", isPresented: $reader.storageWarning) {
            Button("OK") {}
        }
        .fullScreenCover(isPresented: $search) {
            TVSearch { row in
                if !quotes.contains(where: { $0.id == row.id }) { reader.television.scope = .all }
                reader.selection = Selection(symbol: row.id, interval: reader.interval)
                hovered = row.id
            }
        }
    }

    private var board: some View {
        VStack(spacing: 18) {
            if let snapshot = reader.snapshot, !snapshot.rows.isEmpty {
                if reader.television.expanded {
                    singleChart
                } else if let page {
                    wall(page, snapshot)
                } else {
                    overview
                }
            } else {
                topBar
                Unavailable()
            }
        }
        .onChange(of: reader.defaultSelection, initial: true) {
            if let choice = reader.defaultSelection {
                // Beim Start ist die freigegebene Depotgruppe direkt im Blick.
                let first = quotes.first.map { reader.choice(for: $0) } ?? choice
                reader.selection = first
                hovered = first.symbol
            }
        }
        .onChange(of: reader.selection) { resetWindow() }
        .onChange(of: reader.television.expanded) { resetWindow() }
        .onChange(of: tileFocus) { if let tileFocus { selectedTile = tileFocus } }
        .onChange(of: reader.snapshot?.groups.map(\.title)) {
            if let group = reader.television.scope.group, reader.snapshot?.groups.contains(where: { $0.title == group }) != true {
                reader.television.scope = .all
                reader.television.pageIndex = 0
            }
        }
        .onChange(of: quotes.map(\.id)) {
            // Der aktive Wert kann aus einer Gruppe oder aus den Favoriten
            // verschwinden, ohne aus der Mac-Watchlist gelöscht zu werden.
            guard reader.television.scope != .all else { return }
            if quotes.isEmpty {
                changeGroup(.all)
            } else if !quotes.contains(where: { $0.id == reader.selection?.symbol }) {
                changeGroup(reader.television.scope)
            }
        }
        .onChange(of: page?.index) {
            if let page { reader.television.pageIndex = page.index }
        }
        .onPlayPauseCommand {
            if reader.television.expanded { back() }
            else if reader.television.size != nil { clean.toggle() }
            else if reader.current != nil { reader.television.expanded = true }
        }
        .onExitCommand(perform: reader.television.expanded || reader.television.size != nil ? { back() } : nil)
        .confirmationDialog("Watchlist wählen", isPresented: $chooseGroup, titleVisibility: .visible) {
            Button("Alle Symbole") { changeGroup(.all) }
            if hasFavorites {
                Button("Favoriten") { changeGroup(.favorites) }
            }
            ForEach(Array((reader.snapshot?.groups ?? []).enumerated()), id: \.offset) { _, item in
                Button(item.title) { changeGroup(.group(item.title)) }
            }
        }
        .confirmationDialog("Intervall wählen", isPresented: $chooseInterval, titleVisibility: .visible) {
            ForEach(Interval.allCases, id: \.self) { interval in
                Button(interval.title) { reader.interval = interval }
                    .accessibilityIdentifier("grid.interval." + interval.rawValue)
            }
        }
    }

    private func resetWindow() { window = ChartWindow(count: reader.television.expanded ? 160 : 110) }

    private func focusTile(_ preferred: String?) {
        guard let page else { return }
        let next = page.rows.first(where: { $0.id == preferred }) ?? page.rows.first
        selectedTile = next?.id
        tileFocus = next?.id
    }

    private func changeGroup(_ newScope: WatchScope) {
        reader.television.scope = newScope
        reader.television.pageIndex = 0
        if let first = quotes.first {
            reader.selection = Selection(symbol: first.id, interval: reader.interval)
            if reader.television.size != nil { focusTile(first.id) } else { hovered = first.id }
        }
    }

    private func showGrid(_ newSize: ChartGridSize) {
        let anchor = reader.television.size != nil && !reader.television.expanded ? selectedTile : reader.selection?.symbol
        let requested = ChartPage(rows: quotes, size: newSize, index: reader.television.pageIndex, anchor: anchor)
        reader.television.expanded = false
        clean = false
        reader.television.pageIndex = requested.index
        reader.television.size = newSize
        focusTile(anchor)
    }

    private func changePage(_ index: Int) {
        reader.television.pageIndex = index
        focusTile(nil)
    }

    private func inspect(_ quote: Quote) {
        selectedTile = quote.id
        reader.selection = Selection(symbol: quote.id, interval: reader.interval)
        reader.television.expanded = true
    }

    private func showList() {
        reader.television.expanded = false
        clean = false
        reader.television.size = nil
        reader.television.pageIndex = 0
        hovered = reader.selection?.symbol
    }

    private func back() {
        if reader.television.expanded && reader.television.size != nil {
            reader.television.expanded = false
            focusTile(selectedTile)
        } else if !reader.television.expanded && clean {
            clean = false
        } else {
            showList()
        }
    }

    // MARK: - Watchlist

    private var topBar: some View {
        HStack(spacing: 14) {
            Brand().frame(width: 50, height: 54)
            Text("kerzen-watch")
                .font(.system(size: 38, weight: .bold, design: .rounded))
                .foregroundStyle(Ink.bright)
            Spacer()
            Label("Vollbild", systemImage: "playpause.fill")
                .font(.system(size: 23, weight: .medium)).foregroundStyle(Ink.muted)
            ConnectionLabel(list: true)
                .padding(.trailing, 10)
            TVAction(title: "Aktualisieren", icon: "arrow.clockwise", iconOnly: true, id: "tv.refresh") {
                reader.retry()
            }
            TVAction(title: "Mac-Verbindung", icon: "desktopcomputer", iconOnly: true, id: "tv.pair") {
                reader.pairing = Pairing()
            }
        }
        .focusSection()
    }

    private var overview: some View {
        VStack(spacing: 22) {
            topBar
            HStack(alignment: .top, spacing: 40) {
                sidebar
                VStack(alignment: .leading, spacing: 17) {
                    if let quote = reader.current {
                        HStack(spacing: 24) {
                            title(quote, size: 53)
                            Spacer(minLength: 10)
                            TVQuote(quote: quote, size: 49)
                        }
                        intervals
                        detail
                        if reader.chart?.bars.isEmpty == false { MarketStats(quote: quote) }
                        HStack(spacing: 14) {
                            zoom
                            styleButton
                            inspectButton
                            TVFavorite(row: quote)
                            Spacer(minLength: 10)
                            sizes
                            TVAction(title: "Vollbild", icon: "arrow.up.left.and.arrow.down.right", id: "tv.full") {
                                reader.television.expanded = true
                            }
                        }
                    } else { Unavailable() }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .focusSection()
            }
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                Button { chooseGroup = true } label: {
                    HStack {
                        Text(groupTitle)
                        Spacer()
                        Image(systemName: "chevron.down")
                    }
                }
                .buttonStyle(TVButtonStyle())
                .accessibilityIdentifier("tv.group")
                TVAction(title: "Symbol suchen", icon: "magnifyingglass", iconOnly: true, compact: false,
                         id: "tv.search") { search = true }
            }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 10) {
                        ForEach(sections) { section in
                            if !section.title.isEmpty {
                                HStack(spacing: 10) {
                                    if section.title == "Depot" { Image(systemName: "briefcase.fill") }
                                    Text(section.title)
                                    Text("\(section.rows.count)").monospacedDigit().foregroundStyle(Ink.muted)
                                    Spacer()
                                }
                                .font(.system(size: 26, weight: .semibold))
                                .foregroundStyle(section.title == "Depot" ? Ink.accent : Ink.bright)
                                .padding(.horizontal, 10)
                                .padding(.top, 8)
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(.isHeader)
                                .accessibilityIdentifier("tv.section." + section.title)
                            }
                            ForEach(section.rows) { quote in
                                let chosen = reader.selection?.symbol == quote.id
                                Button { reader.selection = reader.choice(for: quote) } label: {
                                    TVSymbolRow(quote: quote, favorite: reader.favorites.contains(quote.id))
                                }
                                .buttonStyle(TVButtonStyle(selected: chosen, card: true))
                                .focused($hovered, equals: quote.id)
                                .accessibilityAddTraits(chosen ? .isSelected : [])
                                .accessibilityIdentifier("watchlist.\(quote.id)")
                                .id(quote.id)
                            }
                        }
                    }
                }
                .scrollIndicators(.hidden)
                .onChange(of: reader.selection?.symbol) {
                    if let id = reader.selection?.symbol { proxy.scrollTo(id) }
                }
            }
        }
        .frame(width: 430)
        .defaultFocus($hovered, reader.selection?.symbol)
        .focusSection()
    }

    private var intervals: some View {
        HStack(spacing: 12) {
            ForEach(Interval.allCases, id: \.self) { interval in
                let selected = reader.interval == interval
                Button { reader.interval = interval } label: {
                    Text(interval.title).frame(maxWidth: .infinity)
                }
                .buttonStyle(TVButtonStyle(selected: selected, compact: true))
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("interval.\(interval.rawValue)")
            }
        }
    }

    // MARK: - Einzelchart

    private func title(_ quote: Quote, size: CGFloat) -> some View {
        Text(reader.chart?.title ?? quote.name)
            .font(.system(size: size, weight: .bold, design: .rounded))
            .foregroundStyle(Ink.bright)
            .lineLimit(1).minimumScaleFactor(0.52)
    }

    private var singleChart: some View {
        VStack(spacing: 16) {
            HStack(spacing: 13) {
                TVAction(title: reader.television.size == nil ? "Watchlist" : "Zum Raster", icon: "chevron.left",
                         iconOnly: true, id: "tv.back") { back() }
                if let quote = reader.current {
                    title(quote, size: 43)
                    TVQuote(quote: quote, size: 37)
                }
                Spacer(minLength: 8)
                ConnectionLabel(compact: true).padding(.trailing, 8)
                intervalMenu
                zoom
                styleButton
                inspectButton
                sizes
            }
            detail
        }
    }

    @ViewBuilder private var detail: some View {
        if let chart = reader.chart {
            TVReadout(series: chart)
            if !chart.bars.isEmpty {
                PriceChart(series: chart, window: window, type: plot)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityIdentifier("tv.plot")
            } else if chart.status == "lädt" {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Spacer()
            }
        } else {
            Unavailable()
        }
    }

    private var inspectButton: some View {
        TVAction(title: "Ablesen", icon: "scope", iconOnly: reader.television.expanded, id: "tv.inspect") { inspecting = true }
            .disabled(reader.chart?.bars.isEmpty != false)
    }

    private var zoom: some View {
        HStack(spacing: 12) {
            TVAction(title: "Hineinzoomen", icon: "plus.magnifyingglass", iconOnly: true, id: "tv.zoomIn") {
                window.zoom(to: window.count / 2)
            }
            TVAction(title: "Herauszoomen", icon: "minus.magnifyingglass", iconOnly: true, id: "tv.zoomOut") {
                window.zoom(to: window.count * 2)
            }
        }
    }

    private var styleButton: some View {
        let line = plot == .line
        return TVAction(title: line ? "Kerzen" : "Linie", icon: line ? "chart.bar.fill" : "chart.xyaxis.line",
                        id: "tv.style") { plot = line ? .candles : .line }
    }

    private var sizes: some View {
        HStack(spacing: 11) {
            ForEach(ChartGridSize.television, id: \.self) { option in
                TVAction(title: option.title, selected: !reader.television.expanded && option == reader.television.size,
                         id: "tv.grid.\(option.rawValue)") { showGrid(option) }
            }
        }
    }

    private var intervalMenu: some View {
        TVAction(title: reader.interval.title, icon: "clock", id: "grid.interval") { chooseInterval = true }
    }

    // MARK: - Vollbildraster

    private func wall(_ page: ChartPage, _ snapshot: Snapshot) -> some View {
        VStack(spacing: 14) {
            if !clean {
                HStack(spacing: 12) {
                    TVAction(title: "Watchlist", icon: "list.bullet", iconOnly: true, id: "grid.list") { showList() }
                    TVAction(title: groupTitle, icon: "chevron.down", id: "grid.group") { chooseGroup = true }
                        .frame(maxWidth: 320, alignment: .leading)
                    Spacer(minLength: 0)
                    if snapshot.grid != nil {
                        intervalMenu
                        styleButton
                    }
                    sizes
                    if page.total > 1 {
                        TVAction(title: "Vorige Seite", icon: "chevron.left", iconOnly: true, id: "grid.previous") {
                            changePage((page.index + page.total - 1) % page.total)
                        }
                        Text("\(page.index + 1) / \(page.total)")
                            .font(.system(size: 23, weight: .medium)).monospacedDigit()
                            .accessibilityIdentifier("grid.page")
                        TVAction(title: "Nächste Seite", icon: "chevron.right", iconOnly: true, id: "grid.next") {
                            changePage((page.index + 1) % page.total)
                        }
                    }
                    Spacer(minLength: 0)
                    if snapshot.grid?.first?.status == "Testdaten" {
                        Text("Testdaten").foregroundStyle(.orange).font(.caption2)
                    }
                    if reader.error == nil, !reader.cached, let progress = GridProgress(reader.grid, snapshot: snapshot), progress.ready < progress.requested {
                        Text("\(progress.ready)/\(progress.requested) Charts")
                            .font(.system(size: 23, weight: .semibold)).foregroundStyle(Ink.muted)
                            .monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
                            .accessibilityIdentifier("grid.progress")
                    } else {
                        ConnectionLabel(compact: true, list: true)
                    }
                    TVAction(title: "Raster aktualisieren", icon: "arrow.clockwise", iconOnly: true, id: "grid.refresh") {
                        reader.retry()
                    }
                    TVAction(title: "Leiste ausblenden", icon: "arrow.up.left.and.arrow.down.right",
                             iconOnly: true, id: "grid.clean") {
                        focusTile(selectedTile)
                        clean = true
                    }
                }
                .focusSection()
            }
            if snapshot.grid == nil {
                Text("Tagesverläufe · Für Kerzen im Raster die Mac-App aktualisieren.")
                    .foregroundStyle(.orange).font(.caption)
            } else if clean && (reader.cached || reader.error != nil) {
                ConnectionLabel(compact: true, list: true)
            }
            TVWall(page: page, snapshot: snapshot, interval: reader.interval,
                   plot: plot, offline: reader.cached, focus: $tileFocus, open: inspect)
                .defaultFocus($tileFocus, selectedTile ?? page.rows.first?.id)
                .onAppear { focusTile(selectedTile) }
        }
    }
}
