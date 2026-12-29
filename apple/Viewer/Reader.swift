import Foundation
import Observation

@MainActor @Observable
final class Reader {
    private(set) var snapshot: Snapshot?
    private(set) var error: ConnectionError?
    private(set) var cached = true
    private(set) var fetching = false
    private(set) var loaded = false
    private(set) var revision = 0
    private(set) var lastChart: SavedChart?
    var selection: Selection?
    #if os(tvOS)
    var television = TVLayout()
    var grid: GridRequest? {
        television.request(in: snapshot, favorites: favorites, interval: interval)
    }
    @ObservationIgnored private var savedGrid: GridProgress?
    #elseif os(iOS)
    var grid: GridRequest? {
        didSet { if grid != oldValue { retry() } }
    }
    #endif

    @ObservationIgnored private let cache = SnapshotCache()
    @ObservationIgnored private var source: UUID?
    @ObservationIgnored private var lastSave: Date?
    @ObservationIgnored private var savedSelection: Selection?
    @ObservationIgnored private var generation = 0

    #if os(iOS)
    @ObservationIgnored private let library = DeviceLibrary()
    private(set) var history = ChartHistory()
    private(set) var drawings = DrawingBook()
    @ObservationIgnored private var drawingsLoaded = false
    var route: SymbolRoute?
    @ObservationIgnored private var refreshEnd: AsyncStream<Void>.Continuation?
    #elseif os(tvOS)
    @ObservationIgnored private let library = DeviceLibrary(support: .cachesDirectory)
    #endif

    #if !os(watchOS)
    private(set) var favorites: Set<String> = []
    var storageWarning = false
    private(set) var link: Link?
    var pairing: Pairing?
    #endif

    var current: Quote? { snapshot?.quote(for: selection?.symbol) }
    func choice(for quote: Quote) -> Selection {
        #if os(iOS)
        if let recent = history.latest(symbol: quote.id) { return recent.id }
        #endif
        #if os(watchOS)
        if let lastChart, lastChart.series.id == quote.id { return lastChart.series.selection }
        #else
        if cached, let lastChart, lastChart.series.id == quote.id { return lastChart.series.selection }
        #endif
        return quote.initial
    }
    var defaultSelection: Selection? {
        guard selection == nil else { return nil }
        #if os(iOS)
        if cached, let saved = history.entries.first, snapshot?.quote(for: saved.id.symbol) != nil { return saved.id }
        #endif
        if cached, let lastChart { return lastChart.series.selection }
        return snapshot?.rows.first?.initial
    }
    private var fallback: SavedChart? {
        #if os(iOS)
        if !cached, snapshot?.grid?.contains(where: { $0.selection == selection && !$0.bars.isEmpty }) == true {
            return nil
        }
        if let saved = history.chart(for: selection),
           cached || snapshot?.chart?.selection != selection || snapshot?.chart?.bars.isEmpty == true {
            return saved
        }
        #endif
        guard cached, let lastChart, lastChart.series.selection == selection else { return nil }
        return lastChart
    }
    var showingSavedChart: Bool { fallback != nil }

    var displayDate: Date? {
        if let fallback { return Date(timeIntervalSince1970: Double(fallback.at)) }
        return snapshot?.date
    }
    var chart: Series? {
        if let fallback { return fallback.series }
        #if !os(watchOS)
        // Sofort ein passendes Vorschaubild, während der Mac die bis zu 360
        // Kerzen für die Einzelansicht lädt.
        if let tile = snapshot?.grid?.first(where: { $0.selection == selection }) { return tile }
        #endif
        guard let chart = snapshot?.chart, chart.selection == selection else { return nil }
        return chart
    }

    var interval: Interval {
        get { selection?.interval ?? .five }
        set { selection?.interval = newValue }
    }

    func retry() { revision &+= 1 }

    func prepare() async {
        guard !loaded else { return }
        #if DEBUG && targetEnvironment(simulator) && os(watchOS)
        if WatchPreview.enabled {
            if CommandLine.arguments.contains("-PreviewFullChart") || CommandLine.arguments.contains("-PreviewDetail") {
                selection = Selection(symbol: "ALFA", interval: .five)
            }
            snapshot = WatchPreview.snapshot(for: selection)
            loaded = true
            return
        }
        #endif
        #if !os(watchOS)
        do {
            link = try Vault.load()
            source = link?.id
        } catch { self.error = .keychain }
        if link == nil {
            loaded = true
            return
        }
        #endif
        if let saved = await cache.read(source: source), snapshot == nil {
            snapshot = saved.snapshot
            lastChart = saved.lastChart
            source = saved.source
        }
        #if os(iOS)
        if let source {
            (favorites, history) = await library.load(source: source)
            await loadDrawings(source: source)
            // Übernahme des letzten Charts aus älteren App-Versionen.
            let migrated = lastChart != nil
            if let lastChart, history.chart(for: lastChart.id) == nil { history.record(lastChart) }
            let removed = snapshot.map { history.retain(Set($0.rows.map(\.id))) } ?? false
            if migrated || removed {
                do { try await library.save(history, source: source) } catch { storageWarning = true }
            }
            self.lastChart = history.entries.first
        }
        #elseif os(tvOS)
        if let source { favorites = await library.loadFavorites(source: source) ?? [] }
        // Optionaler Start direkt in einem Raster. Es werden ausschließlich
        // bereits freigegebene Zeilen derselben Kopplung verwendet.
        let defaults = UserDefaults.standard
        if let size = ChartGridSize(rawValue: defaults.integer(forKey: "tv.startGrid")),
           ChartGridSize.television.contains(size), let snapshot, snapshot.grid != nil,
           let first = snapshot.sections().first?.rows.first {
            let period = defaults.string(forKey: "tv.startInterval").flatMap(Interval.init(rawValue:))
            selection = Selection(symbol: first.id, interval: period ?? first.initial.interval)
            television.size = size
        }
        #endif
        #if os(watchOS)
        guard !loaded else { return }
        PhoneBridge.shared.onContext = { [weak self] packet in await self?.receive(packet) }
        PhoneBridge.shared.onReachable = { [weak self] in self?.retry() }
        PhoneBridge.shared.activate()
        #endif
        loaded = true
    }

    #if os(watchOS)
    private func receive(_ packet: WatchPacket) async {
        if packet.error == .needsPairing {
            guard packet.source == nil || packet.source == source else { return }
            await forget()
            return
        }
        guard let (id, incoming) = try? packet.checked(for: nil),
              selection == nil || snapshot == nil || source != id else { return }
        let value = incoming.retainingFavorites(from: source == id ? snapshot : nil)
        if let snapshot, source == id {
            guard value.at > snapshot.at ||
                    (value.at == snapshot.at && value.watchFavorites != snapshot.watchFavorites) else { return }
            if value.at == snapshot.at {
                self.snapshot?.watchFavorites = value.watchFavorites
                if let updated = self.snapshot { await cache.save(updated, source: id, previous: lastChart) }
                return
            }
        }
        // Anwendungskontext ist kein Beleg für eine aktuelle Verbindung.
        if source != id {
            generation &+= 1
            fetching = false
            selection = nil
            lastChart = nil
            lastSave = nil
            error = nil
            retry()
        }
        source = id
        lastChart = SavedChart.latest(in: value, previous: lastChart)
        snapshot = value
        cached = true
        await cache.save(value, source: id, previous: lastChart)
    }

    private func forget() async {
        generation &+= 1
        fetching = false
        lastSave = nil
        savedSelection = nil
        snapshot = nil
        lastChart = nil
        source = nil
        selection = nil
        error = .needsPairing
        cached = true
        await cache.clear()
    }
    #else
    func connect(_ pairing: Pairing) async throws {
        let next = try await MacClient.pair(pairing)
        try Task.checkCancellation()
        try Vault.save(next)
        reset()
        source = next.id
        link = next
        self.pairing = nil
        await cache.clear()
        do { try await library.clear() } catch { storageWarning = true }
    }

    func disconnect() async {
        do { try Vault.clear() } catch {
            self.error = .keychain
            return
        }
        reset()
        link = nil
        pairing = nil
        await cache.clear()
        do { try await library.clear() } catch { storageWarning = true }
    }

    private func reset() {
        #if os(tvOS)
        television = TVLayout()
        savedGrid = nil
        #else
        grid = nil
        #endif
        generation &+= 1
        selection = nil
        snapshot = nil
        lastChart = nil
        source = nil
        lastSave = nil
        savedSelection = nil
        error = nil
        cached = true
        fetching = false
        favorites = []
        #if os(iOS)
        refreshEnd?.finish()
        do { try DriveStore.clear() } catch { storageWarning = true }
        route = nil
        history = ChartHistory()
        drawings = DrawingBook()
        drawingsLoaded = false
        if let link { PhoneBridge.shared.publish(nil, from: link) }
        #endif
        retry()
    }
    #endif

    private func remember(_ value: Snapshot, id: UUID) async {
        let due = savedSelection != value.chart?.selection
            || lastSave.map({ Date.now.timeIntervalSince($0) >= 20 }) ?? true
        #if os(iOS)
        var shouldSave = due
        let removed = history.retain(Set(value.rows.map(\.id)))
        let chart = value.chart.flatMap { $0.bars.isEmpty ? nil : SavedChart(at: value.at, series: $0) }
        if let chart {
            shouldSave = shouldSave || history.entries.first?.id != chart.id
            history.record(chart)
        }
        shouldSave = shouldSave || removed
        #elseif os(tvOS)
        let progress = GridProgress(grid, snapshot: value)
        let shouldSave = due || savedGrid != progress
        savedGrid = progress
        #else
        let shouldSave = due
        #endif
        guard shouldSave else { return }
        savedSelection = value.chart?.selection
        lastSave = .now
        #if os(iOS)
        // Kein zweites Archiv in der Listendatei. Beim Listenabruf allein
        // muss das wesentlich größere Chartarchiv nicht neu geschrieben werden.
        if chart != nil || removed {
            do { try await library.save(history, source: id) } catch { storageWarning = true }
        }
        guard source == id, snapshot?.at == value.at else { return }
        await cache.save(value.withoutChart, source: id)
        #elseif os(tvOS)
        await cache.save(value, source: id, previous: lastChart, progress: progress)
        #else
        await cache.save(value, source: id, previous: lastChart)
        #endif
    }

    #if os(iOS)
    /// Der native Aktualisierungsindikator bleibt bis zur Antwort sichtbar.
    /// Alle Ansichten teilen sich den Abruf des aktiven ReadLifecycle.
    func refresh() async {
        guard link != nil else { return }
        let (events, end) = AsyncStream<Void>.makeStream()
        refreshEnd?.finish()
        refreshEnd = end
        retry()
        for await _ in events {}
    }

    #endif

    #if !os(watchOS)
    func toggleFavorite(_ id: String) async {
        guard let source, snapshot?.quote(for: id) != nil else { return }
        if !favorites.insert(id).inserted { favorites.remove(id) }
        do { try await library.save(favorites, source: source) } catch { storageWarning = true }
        #if os(iOS)
        guard link?.id == source else { return }
        PhoneBridge.shared.publish(snapshot, from: link, favorites: favorites, force: true)
        #endif
    }
    #endif

    #if os(iOS)
    private func loadDrawings(source: UUID) async {
        do {
            let saved = try await library.loadDrawings(source: source)
            guard source == self.source else { return }
            drawings = saved
            drawingsLoaded = true
        } catch { storageWarning = true }
    }

    func editDrawings(_ edit: (inout DrawingBook) -> Void) async {
        guard let source else { return }
        // Auch beim Start über die Watch unter Gerätesperre darf eine
        // vorübergehend unlesbare Datei nicht überschrieben werden.
        if !drawingsLoaded { await loadDrawings(source: source) }
        guard source == self.source, drawingsLoaded else { return }
        edit(&drawings)
        do { try await library.save(drawings, source: source) } catch { storageWarning = true }
    }

    func removeSaved(_ selection: Selection?) async {
        guard let source else { return }
        if let selection { history.remove(selection) }
        else { history = ChartHistory() }
        lastChart = history.entries.first
        do { try await library.save(history, source: source) } catch { storageWarning = true }
    }
    #endif

    func pause() {
        #if os(iOS)
        refreshEnd?.finish()
        #endif
        generation &+= 1
        fetching = false
        cached = true
    }

    /// Die View bindet den Task an Szene, Auswahl und Wiederholungswunsch.
    /// Verspätete Antworten dürfen nie einen neuen Chart überschreiben.
    func follow() async {
        guard loaded, !Task.isCancelled else { return }
        #if DEBUG && targetEnvironment(simulator) && os(watchOS)
        if WatchPreview.enabled {
            snapshot = WatchPreview.snapshot(for: selection)
            cached = false
            return
        }
        #endif
        #if !os(watchOS)
        guard let link else { return }
        #endif
        generation &+= 1
        let cycle = generation
        let wanted = selection
        #if !os(watchOS)
        let page = grid
        #endif
        var failures = 0
        while !Task.isCancelled, cycle == generation, wanted == selection {
            fetching = true
            do {
                #if os(watchOS)
                let (id, received) = try await PhoneBridge.shared.read(selection: wanted)
                let value = received.retainingFavorites(from: source == id ? snapshot : nil)
                #else
                let id = link.id
                let value = try await MacClient.snapshot(link: link, selection: page == nil ? wanted : nil, grid: page)
                guard page == grid else { return }
                #endif
                guard !Task.isCancelled, cycle == generation, selection == wanted else { return }
                error = nil
                cached = false
                fetching = false
                if source != id || snapshot?.device?.depot != value.device?.depot ||
                    snapshot?.depotSymbols != value.depotSymbols {
                    lastSave = nil
                }
                #if os(iOS)
                let depotRevoked = snapshot?.device?.depot == true && value.device?.depot == false
                let titlesChanged = snapshot.map { old in
                    !old.rows.elementsEqual(value.rows, by: { $0.id == $1.id && $0.name == $1.name })
                        || !old.groups.elementsEqual(value.groups, by: { $0.title == $1.title && $0.symbols == $1.symbols })
                } ?? false
                if titlesChanged { lastSave = nil }
                #endif
                lastChart = SavedChart.latest(in: value, previous: source == id ? lastChart : nil)
                source = id
                snapshot = value
                failures = 0
                #if os(iOS)
                refreshEnd?.finish()
                PhoneBridge.shared.publish(value, from: link, favorites: favorites, force: depotRevoked)
                if depotRevoked {
                    let allowed = Set(value.rows.map(\.id))
                    await editDrawings { $0.retain(allowed) }
                    guard cycle == generation, source == id else { return }
                }
                #endif
                if let wanted, value.quote(for: wanted.symbol) == nil {
                    selection = nil
                }
                await remember(value, id: id)
                #if os(iOS)
                if (depotRevoked || titlesChanged) && source == id { DriveStore.changed() }
                #endif
            } catch {
                #if !os(watchOS)
                guard page == grid else { return }
                #endif
                guard !Task.isCancelled, cycle == generation, selection == wanted else { return }
                fetching = false
                cached = true
                #if os(iOS)
                refreshEnd?.finish()
                #endif
                failures += 1
                self.error = error as? ConnectionError ?? .network
                #if os(watchOS)
                if self.error == .needsPairing || self.error == .expired { await forget() }
                #else
                if self.error == .expired {
                    await disconnect()
                    self.error = .expired
                    return
                }
                #endif
            }
            #if os(watchOS)
            let seconds = 10
            #else
            let pending = snapshot?.chart
            let waiting = pending?.bars.isEmpty == true && pending?.status == "lädt"
            let loadingPage = page != nil && (snapshot?.note == "Raster wird geladen"
                || snapshot?.grid?.contains { $0.bars.isEmpty && $0.status == "lädt" } == true)
            let seconds = (waiting || loadingPage) ? 1 : 4

            #endif
            let delay = failures == 0 ? seconds : min(30, 3 * (1 << min(4, failures - 1)))
            do { try await Task.sleep(for: .seconds(delay)) } catch { return }
        }
    }
}
