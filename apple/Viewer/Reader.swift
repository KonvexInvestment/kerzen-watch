import Foundation
import Observation
#if os(iOS)
import UIKit
#endif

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
    @ObservationIgnored private var unsaved = false
    @ObservationIgnored private var generation = 0

    #if os(iOS)
    @ObservationIgnored private let library = DeviceLibrary()
    private(set) var history = ChartHistory()
    @ObservationIgnored private var historyUnsaved = false
    private(set) var drawings = DrawingBook()
    @ObservationIgnored private var historyLoaded = false
    @ObservationIgnored private var drawingsLoaded = false
    /// Der Start hat bei gesperrtem Gerät angehalten und läuft nach dem Entsperren neu.
    @ObservationIgnored private var waiting = false
    var route: SymbolRoute?
    @ObservationIgnored private var refreshEnd: AsyncStream<Void>.Continuation?
    #elseif os(tvOS)
    @ObservationIgnored private let library = DeviceLibrary(support: .cachesDirectory)
    #endif

    #if !os(watchOS)
    private(set) var favorites: Set<String> = []
    @ObservationIgnored private var favoritesLoaded = false
    var storageWarning = false
    private(set) var link: Link?
    var pairing: Pairing?
    #endif

    #if os(iOS)
    init() {
        // Eine angehaltene App erfährt vom Entsperren nichts. Dann holt das
        // Aktivwerden alles nach.
        for name in [UIApplication.protectedDataDidBecomeAvailableNotification,
                     UIApplication.didBecomeActiveNotification] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in await self?.unlocked() }
            }
        }
    }
    #endif

    var current: Quote? { snapshot?.quote(for: selection?.symbol) }
    func choice(for quote: Quote) -> Selection {
        #if os(iOS)
        if let recent = history.latest(symbol: quote.id) { return recent.id }
        #endif
        #if os(watchOS)
        let chosen = UserDefaults.standard.string(forKey: "watch.interval").flatMap(Interval.init(rawValue:))
        return quote.choice(keeping: chosen, saved: lastChart?.series.selection)
        #else
        #if os(tvOS)
        if let chosen = selection?.interval ?? TVMemory.load()?.interval { return quote.choice(keeping: chosen) }
        #endif
        if cached, let lastChart, lastChart.series.id == quote.id { return lastChart.series.selection }
        return quote.initial
        #endif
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
        guard let lastChart, lastChart.series.selection == selection,
              cached || (snapshot?.depotPending == true && current == nil) else { return nil }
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
        set {
            selection?.interval = newValue
            #if os(watchOS)
            UserDefaults.standard.set(newValue.rawValue, forKey: "watch.interval")
            #endif
        }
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
            error = nil
        } catch {
            self.error = .keychain
            #if os(iOS)
            if waitForUnlock() { return }
            #endif
        }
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
            await loadLibrary(source: source)
            if !(favoritesLoaded && historyLoaded && drawingsLoaded) {
                if waitForUnlock() { return }
                // Während des Ladens entsperrt.
                await loadLibrary(source: source)
            }
        }
        #elseif os(tvOS)
        if let source { await loadFavorites(source: source) }
        // Optionaler Start direkt in einem Raster. Es werden ausschließlich
        // bereits freigegebene Zeilen derselben Kopplung verwendet.
        let defaults = UserDefaults.standard
        if let saved = TVMemory.load() {
            // Ohne Startargument steht wieder die letzte Chartwand.
            television = saved.layout(in: snapshot, favorites: favorites)
            selection = saved.selection(for: television, in: snapshot)
        } else if let size = ChartGridSize(rawValue: defaults.integer(forKey: "tv.startGrid")),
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
        TVMemory.clear()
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
        favoritesLoaded = false
        #if os(iOS)
        refreshEnd?.finish()
        do { try DriveStore.clear() } catch { storageWarning = true }
        route = nil
        history = ChartHistory()
        historyLoaded = false
        drawings = DrawingBook()
        drawingsLoaded = false
        if let link { PhoneBridge.shared.publish(nil, from: link) }
        #endif
        retry()
    }
    #endif

    private func remember(_ value: Snapshot) async {
        // Ein neuer Chart zählt erst mit Kerzen, sonst fehlte er bis zum
        // nächsten regulären Speichern.
        let opened = value.chart.flatMap { $0.bars.isEmpty ? nil : $0.selection }
        var due = SavePlan.due(opened, saved: savedSelection, at: lastSave)
        #if os(iOS)
        let removed = history.retain(in: value)
        if let series = value.chart, opened != nil {
            due = due || history.entries.first?.id != opened
            history.record(SavedChart(at: value.at, series: series))
        }
        due = due || removed
        historyUnsaved = historyUnsaved || opened != nil || removed
        #elseif os(tvOS)
        let progress = GridProgress(grid, snapshot: value)
        due = due || savedGrid != progress
        savedGrid = progress
        #endif
        unsaved = true
        guard due else { return }
        savedSelection = opened
        lastSave = .now
        await store()
    }

    private func store() async {
        guard unsaved, let source, let snapshot else { return }
        unsaved = false
        #if os(iOS)
        // Kein zweites Archiv in der Listendatei. Beim Listenabruf allein
        // muss das wesentlich größere Chartarchiv nicht neu geschrieben werden.
        if historyUnsaved {
            historyUnsaved = false
            do { try await library.save(history, source: source) } catch {
                historyUnsaved = true
                storageWarning = true
            }
        }
        guard self.source == source, self.snapshot?.at == snapshot.at else { return }
        await cache.save(snapshot.withoutChart, source: source)
        #elseif os(tvOS)
        await cache.save(snapshot, source: source, previous: lastChart, progress: savedGrid)
        #else
        await cache.save(snapshot, source: source, previous: lastChart)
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
    private func loadFavorites(source: UUID) async {
        let saved = await library.loadFavorites(source: source)
        guard source == self.source, !favoritesLoaded, let saved else { return }
        favorites = saved
        favoritesLoaded = true
    }

    func toggleFavorite(_ id: String) async {
        guard let source, snapshot?.quote(for: id) != nil else { return }
        // Es gilt der sichtbare Stern: Kommt die Liste erst jetzt dazu, darf
        // das Setzen keinen gespeicherten entfernen.
        let add = !favorites.contains(id)
        if !favoritesLoaded { await loadFavorites(source: source) }
        guard source == self.source else { return }
        guard favoritesLoaded else { storageWarning = true; return }
        if add { favorites.insert(id) } else { favorites.remove(id) }
        do { try await library.save(favorites, source: source) } catch { storageWarning = true }
        #if os(iOS)
        guard link?.id == source else { return }
        PhoneBridge.shared.publish(snapshot, from: link, favorites: favorites, force: true)
        #endif
    }
    #endif

    #if os(iOS)
    /// Wecken Watch oder Siri die App bei gesperrtem iPhone, sind die Dateien nicht
    /// lesbar. Was fehlt, bleibt unbekannt und wird nach dem Entsperren geladen.
    private func loadLibrary(source: UUID) async {
        if !favoritesLoaded {
            await loadFavorites(source: source)
            // Bis hierher bekam die Uhr eine Liste ohne Angabe zu den Sternen.
            if loaded, favoritesLoaded, source == self.source, let snapshot {
                PhoneBridge.shared.publish(snapshot, from: link, favorites: favorites, force: true)
            }
        }
        if !historyLoaded { await loadHistory(source: source) }
        if !drawingsLoaded { await loadDrawings(source: source) }
    }

    private func loadHistory(source: UUID) async {
        let saved = await library.loadHistory(source: source)
        guard source == self.source, !historyLoaded, let saved else { return }
        // Übernahme des letzten Charts aus älteren App-Versionen.
        let added = lastChart != nil || !history.entries.isEmpty
        history.add(older: saved)
        historyLoaded = true
        if let lastChart, history.chart(for: lastChart.id) == nil { history.record(lastChart) }
        let removed = snapshot.map { history.retain(in: $0) } ?? false
        lastChart = history.entries.first
        if added || removed {
            do { try await library.save(history, source: source) } catch { storageWarning = true }
        }
    }

    /// Solange das Gerät gesperrt ist, sieht niemand die App. Dann wartet der Start,
    /// statt leere Listen oder den Kopplungsbildschirm bereitzulegen.
    private func waitForUnlock() -> Bool {
        waiting = !UIApplication.shared.isProtectedDataAvailable
        return waiting
    }

    private func unlocked() async {
        if waiting {
            waiting = false
            await prepare()
        } else if loaded, link == nil, error == .keychain, (try? Vault.load()) != nil {
            loaded = false
            await prepare()
        } else if loaded, let source {
            await loadLibrary(source: source)
        }
    }

    /// Gesperrt ist kein Speicherfehler. Erst eine Änderung, die deshalb
    /// verfällt, braucht einen Hinweis.
    private func loadDrawings(source: UUID) async {
        guard let saved = try? await library.loadDrawings(source: source),
              source == self.source, !drawingsLoaded else { return }
        drawings = saved
        drawingsLoaded = true
    }

    func editDrawings(_ edit: (inout DrawingBook) -> Void) async {
        guard let source else { return }
        // Auch beim Start über die Watch unter Gerätesperre darf eine
        // vorübergehend unlesbare Datei nicht überschrieben werden.
        if !drawingsLoaded { await loadDrawings(source: source) }
        guard source == self.source else { return }
        guard drawingsLoaded else { storageWarning = true; return }
        edit(&drawings)
        do { try await library.save(drawings, source: source) } catch { storageWarning = true }
    }

    func removeSaved(_ selection: Selection?) async {
        guard let source else { return }
        if !historyLoaded { await loadHistory(source: source) }
        guard source == self.source else { return }
        guard historyLoaded else { storageWarning = true; return }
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
        // Im Hintergrund kann das System die App jederzeit beenden.
        Task { await store() }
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
                PhoneBridge.shared.publish(value, from: link, favorites: favoritesLoaded ? favorites : nil, force: depotRevoked)
                if depotRevoked {
                    let allowed = Set(value.rows.map(\.id))
                    await editDrawings { $0.retain(allowed) }
                    guard cycle == generation, source == id else { return }
                }
                #endif
                if let wanted, !value.keeps(wanted.symbol) {
                    selection = nil
                }
                await remember(value)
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
