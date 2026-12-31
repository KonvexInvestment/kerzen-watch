import SwiftUI

struct TVBoard: View {
    @Environment(Reader.self) private var reader
    @FocusState private var hovered: String?
    @FocusState private var tileFocus: String?
    @State private var selectedTile: String?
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

    private var depotPending: Bool { reader.snapshot?.depotPending == true }
    private var single: Bool { inspecting || reader.television.expanded }

    private var page: ChartPage? {
        reader.television.page(in: reader.snapshot, favorites: reader.favorites)
    }

    private var memory: TVMemory? {
        TVMemory(reader.television, selection: reader.selection, snapshot: reader.snapshot, favorites: reader.favorites)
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
        .onChange(of: memory) { memory?.save() }
        .modifier(TVAwake(fullscreen: inspecting || (reader.television.fullscreen && page?.rows.isEmpty != true),
                          live: !reader.cached && reader.error == nil && !(single && reader.showingSavedChart)))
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
        // Das Blatt der Kopplung ist schwarz und kleiner als der Bildschirm.
        // Ohne leeren Grund dahinter hätte es keine erkennbare Kante.
        .overlay { if reader.pairing != nil { Ink.base.ignoresSafeArea() } }
        // Dialoge des Systems färben die fokussierte Zeile weiß; der helle
        // Akzent wäre darauf nicht lesbar.
        .tint(nil)
    }

    private var board: some View {
        VStack(spacing: 16) {
            if let snapshot = reader.snapshot, !snapshot.rows.isEmpty {
                if reader.television.expanded {
                    singleChart
                } else if let page {
                    wall(page, snapshot)
                } else {
                    overview
                }
            } else {
                HStack { Spacer(); status }.focusSection()
                Unavailable()
            }
        }
        .padding(.horizontal, -TVSpace.inset)
        .onChange(of: reader.defaultSelection, initial: true) {
            if let choice = reader.defaultSelection {
                // Beim Start ist die freigegebene Depotgruppe direkt im Blick. Nur
                // der Einzelchart im Vollbild zeigt wieder den letzten Titel.
                let last = reader.television.expanded ? TVMemory.load() : nil
                if depotPending, let last, reader.snapshot?.quote(for: last.symbol) == nil {
                    // Der Titel kann aus dem Depot stammen, das der Mac noch lädt.
                    reader.selection = Selection(symbol: last.symbol, interval: last.interval)
                    hovered = last.symbol
                    return
                }
                let row = quotes.first { $0.id == last?.symbol } ?? quotes.first ?? reader.snapshot?.rows.first
                let first = row.map { reader.choice(for: $0) } ?? choice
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
        .onChange(of: depotPending ? nil : quotes.map(\.id)) {
            // Der aktive Wert kann aus einer Gruppe oder aus den Favoriten
            // verschwinden, ohne aus der Mac-Watchlist gelöscht zu werden.
            // Solange das Depot aussteht, fehlt er nur vorübergehend.
            guard !depotPending, reader.television.scope != .all else { return }
            if quotes.isEmpty {
                changeGroup(.all)
            } else if !quotes.contains(where: { $0.id == reader.selection?.symbol }) {
                changeGroup(reader.television.scope)
            }
        }
        .onChange(of: depotPending ? nil : page?.index) {
            // Mit halbem Depot gibt es die gemerkte Seite nur vorübergehend nicht.
            if !depotPending, let page, !page.rows.isEmpty { reader.television.pageIndex = page.index }
        }
        .onPlayPauseCommand {
            if reader.television.expanded { back() }
            else if reader.television.size != nil { reader.television.clean.toggle() }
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
        reader.television.clean = false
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
        reader.television.clean = false
        reader.television.size = nil
        reader.television.pageIndex = 0
        hovered = reader.selection?.symbol
    }

    private func back() {
        if reader.television.expanded && reader.television.size != nil {
            reader.television.expanded = false
            focusTile(selectedTile ?? reader.selection?.symbol)
        } else if !reader.television.expanded && reader.television.clean {
            reader.television.clean = false
        } else {
            showList()
        }
    }

    // MARK: - Watchlist

    private var status: some View {
        HStack(spacing: 4) {
            ConnectionLabel(compact: true, list: true).padding(.trailing, 12)
            TVAction(title: "Aktualisieren", icon: "arrow.clockwise", iconOnly: true, id: "tv.refresh") {
                reader.retry()
            }
            TVAction(title: "Mac-Verbindung", icon: "desktopcomputer", iconOnly: true, id: "tv.pair") {
                reader.pairing = Pairing()
            }
        }
    }

    private var overview: some View {
        HStack(alignment: .top, spacing: 24) {
            sidebar
            VStack(alignment: .leading, spacing: 14) {
                if let quote = reader.current {
                    hero(quote)
                    intervals
                    detail
                    HStack(spacing: TVSpace.group) {
                        zoom
                        HStack(spacing: 4) {
                            styleButton
                            inspectButton
                        }
                        Spacer(minLength: 0)
                        sizes
                        // Das Zeichen nennt zugleich die Taste der Fernbedienung.
                        TVAction(title: "Vollbild", icon: "playpause.fill", id: "tv.full") {
                            reader.television.expanded = true
                        }
                    }
                    .focusSection()
                } else {
                    HStack { Spacer(); status }.focusSection()
                    Unavailable()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .focusSection()
        }
    }

    private func hero(_ quote: Quote) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                title(quote).padding(.leading, TVSpace.inset)
                TVFavorite(row: quote)
                Spacer(minLength: 10)
                status
            }
            .focusSection()
            HStack(alignment: .bottom, spacing: 40) {
                TVQuote(quote: quote, size: 84, change: 40)
                Spacer(minLength: 0)
                if reader.chart?.bars.isEmpty == false {
                    MarketStats(quote: quote).frame(width: 640)
                }
            }
            .padding(.horizontal, TVSpace.inset)
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 4) {
                TVAction(title: groupTitle, menu: true, id: "tv.group") { chooseGroup = true }
                Spacer(minLength: 0)
                TVAction(title: "Symbol suchen", icon: "magnifyingglass", iconOnly: true, id: "tv.search") { search = true }
            }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 4) {
                        if sections.isEmpty, depotPending {
                            Text(Snapshot.depotWaits)
                                .font(TVFont.caption).foregroundStyle(Ink.muted)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, TVSpace.inset)
                                .padding(.top, 14)
                                .accessibilityIdentifier("tv.depotWaits")
                        }
                        ForEach(sections) { section in
                            if !section.title.isEmpty {
                                HStack(spacing: 10) {
                                    Text(section.title)
                                    Text("\(section.rows.count)").monospacedDigit().foregroundStyle(Ink.faint)
                                    Spacer()
                                }
                                .font(TVFont.caption)
                                .foregroundStyle(Ink.muted)
                                .padding(.horizontal, TVSpace.inset)
                                .padding(.top, 14)
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(.isHeader)
                                .accessibilityIdentifier("tv.section." + section.title)
                            }
                            ForEach(section.rows) { quote in
                                let chosen = reader.selection?.symbol == quote.id
                                Button { reader.selection = reader.choice(for: quote) } label: {
                                    TVSymbolRow(quote: quote, favorite: reader.favorites.contains(quote.id))
                                }
                                .buttonStyle(TVButtonStyle(kind: .row, selected: chosen))
                                .focused($hovered, equals: quote.id)
                                .accessibilityAddTraits(chosen ? .isSelected : [])
                                .accessibilityIdentifier("watchlist.\(quote.id)")
                                .id(quote.id)
                            }
                        }
                    }
                }
                .scrollIndicators(.hidden)
                .modifier(TVFade())
                .onChange(of: reader.selection?.symbol) {
                    if let id = reader.selection?.symbol { proxy.scrollTo(id) }
                }
            }
        }
        .frame(width: 440)
        .defaultFocus($hovered, reader.selection?.symbol)
        .focusSection()
    }

    private var intervals: some View {
        HStack(spacing: 4) {
            ForEach(Interval.allCases, id: \.self) { interval in
                let selected = reader.interval == interval
                Button { reader.interval = interval } label: {
                    Text(interval.title)
                }
                .buttonStyle(TVButtonStyle(selected: selected))
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("interval.\(interval.rawValue)")
            }
            Spacer(minLength: 0)
        }
        .focusSection()
    }

    // MARK: - Einzelchart

    private func title(_ quote: Quote) -> some View {
        Text(reader.chart?.title ?? quote.name)
            .font(TVFont.title)
            .foregroundStyle(Ink.bright)
            .lineLimit(1).minimumScaleFactor(0.6)
    }

    private var singleChart: some View {
        VStack(spacing: 12) {
            HStack(spacing: TVSpace.group) {
                HStack(spacing: 16) {
                    TVAction(title: reader.television.size == nil ? "Watchlist" : "Zum Raster", icon: "chevron.left",
                             iconOnly: true, id: "tv.back") { back() }
                    if let quote = reader.current {
                        HStack(alignment: .firstTextBaseline, spacing: 24) {
                            title(quote)
                            TVQuote(quote: quote, size: 64, change: 34)
                        }
                    } else if let chart = reader.chart {
                        // Ohne Kurszeile stünde der gespeicherte Chart namenlos da.
                        HStack(alignment: .firstTextBaseline, spacing: 24) {
                            Text(chart.title).font(TVFont.title).foregroundStyle(Ink.bright)
                            if let note = reader.snapshot?.note {
                                Text(note).font(TVFont.caption).foregroundStyle(Ink.muted)
                            }
                        }
                        .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                intervalMenu
                zoom
                HStack(spacing: 4) {
                    styleButton
                    inspectButton
                }
                sizes
            }
            .frame(height: TVSpace.header)
            detail
        }
    }

    @ViewBuilder private var detail: some View {
        if let chart = reader.chart {
            SwiftUI.Group {
                HStack(spacing: TVSpace.group) {
                    TVReadout(series: chart)
                    if reader.television.expanded { ConnectionLabel(compact: true) }
                }
                if !chart.bars.isEmpty {
                    PriceChart(series: chart, window: window, type: plot)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityIdentifier("tv.plot")
                } else if chart.status == "lädt" {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    Spacer()
                }
            }
            .padding(.horizontal, TVSpace.inset)
        } else {
            // Der Kurs oben bleibt stehen, also auch sein Stand.
            if reader.television.expanded, reader.current != nil {
                ConnectionLabel(compact: true)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.horizontal, TVSpace.inset)
            }
            Unavailable()
        }
    }

    private var inspectButton: some View {
        TVAction(title: "Ablesen", icon: "scope", iconOnly: reader.television.expanded, id: "tv.inspect") { inspecting = true }
            .disabled(reader.chart?.bars.isEmpty != false)
    }

    private var zoom: some View {
        HStack(spacing: 4) {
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
        HStack(spacing: 4) {
            ForEach(ChartGridSize.television, id: \.self) { option in
                TVAction(title: option.title, selected: !reader.television.expanded && option == reader.television.size,
                         id: "tv.grid.\(option.rawValue)") { showGrid(option) }
            }
        }
    }

    private var intervalMenu: some View {
        TVAction(title: reader.interval.title, menu: true, id: "grid.interval") { chooseInterval = true }
    }

    // MARK: - Vollbildraster

    private func wall(_ page: ChartPage, _ snapshot: Snapshot) -> some View {
        // Ohne Kacheln hätte die Fernbedienung sonst kein Ziel.
        let clean = reader.television.clean && !page.rows.isEmpty
        return VStack(spacing: 10) {
            if !clean {
                HStack(spacing: TVSpace.group) {
                    HStack(spacing: 4) {
                        TVAction(title: "Watchlist", icon: "list.bullet", iconOnly: true, id: "grid.list") { showList() }
                        TVAction(title: groupTitle, menu: true, id: "grid.group") { chooseGroup = true }
                        if snapshot.grid != nil {
                            intervalMenu
                            styleButton
                        }
                    }
                    sizes
                    if page.total > 1 {
                        HStack(spacing: 4) {
                            TVAction(title: "Vorige Seite", icon: "chevron.left", iconOnly: true, id: "grid.previous") {
                                changePage((page.index + page.total - 1) % page.total)
                            }
                            Text("\(page.index + 1) / \(page.total)")
                                .font(TVFont.caption).monospacedDigit().foregroundStyle(Ink.muted)
                                .accessibilityLabel("Seite \(page.index + 1) von \(page.total)")
                                .accessibilityIdentifier("grid.page")
                            TVAction(title: "Nächste Seite", icon: "chevron.right", iconOnly: true, id: "grid.next") {
                                changePage((page.index + 1) % page.total)
                            }
                        }
                    }
                    Spacer(minLength: 0)
                    HStack(spacing: 4) {
                        SwiftUI.Group {
                            if snapshot.grid?.first?.status == "Testdaten" {
                                Text("Testdaten").foregroundStyle(Ink.warning).padding(.trailing, 12)
                            }
                            if reader.error == nil, !reader.cached, let progress = GridProgress(reader.grid, snapshot: snapshot), progress.ready < progress.requested {
                                Text("\(progress.ready) von \(progress.requested) Charts")
                                    .foregroundStyle(Ink.muted).monospacedDigit()
                                    .accessibilityIdentifier("grid.progress")
                            } else {
                                ConnectionLabel(compact: true, list: true)
                            }
                        }
                        .font(TVFont.caption).lineLimit(1).minimumScaleFactor(0.9)
                        TVAction(title: "Raster aktualisieren", icon: "arrow.clockwise", iconOnly: true, id: "grid.refresh") {
                            reader.retry()
                        }
                        .padding(.leading, 8)
                        TVAction(title: "Vollbild", icon: "playpause.fill", id: "grid.clean") {
                            focusTile(selectedTile)
                            reader.television.clean = true
                        }
                        .accessibilityHint("Blendet die Leiste aus")
                    }
                }
                .focusSection()
            }
            if snapshot.grid == nil {
                Text("Nur Tagesverläufe. Für Kerzen im Raster die Mac-App aktualisieren.")
                    .foregroundStyle(Ink.warning).font(TVFont.caption)
            } else if clean && (reader.cached || reader.error != nil) {
                ConnectionLabel(compact: true, list: true)
            }
            if page.rows.isEmpty, depotPending {
                VStack(spacing: 24) {
                    Text(Snapshot.depotWaits).font(TVFont.title)
                    Text(Snapshot.depotHint).foregroundStyle(Ink.muted)
                    // Ohne Kacheln und Leiste hätte die Fernbedienung sonst kein Ziel.
                    TVAction(title: "Alle Symbole", id: "grid.all") { changeGroup(.all) }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .focusSection()
            } else {
                TVWall(page: page, snapshot: snapshot, interval: reader.interval,
                       plot: plot, offline: reader.cached, focus: $tileFocus, open: inspect)
                    .defaultFocus($tileFocus, selectedTile ?? page.rows.first?.id)
                    .onAppear { focusTile(selectedTile) }
            }
        }
    }
}
