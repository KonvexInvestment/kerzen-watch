import Foundation

/// Eine Seite braucht nur einen Abruf. Die Reihenfolge folgt der ausgewählten
/// Gruppe. Die Auswahl beschränkt sich auf bereits freigegebene IDs.
struct GridRequest: Hashable, Sendable {
    let symbols: [String]
    let interval: Interval

    var valid: Bool {
        (1...16).contains(symbols.count) && Set(symbols).count == symbols.count
            && symbols.allSatisfy { (1...128).contains($0.utf8.count) }
    }

    var encodedIDs: String {
        get throws {
            guard valid else { throw ConnectionError.invalidData }
            let encoder = JSONEncoder()
            encoder.outputFormatting = .withoutEscapingSlashes
            return String(decoding: try encoder.encode(symbols), as: UTF8.self)
        }
    }

    func accepts(_ series: [Series], in snapshot: Snapshot) -> Bool {
        guard valid, series.count <= symbols.count, Set(series.map(\.id)).count == series.count else { return false }
        return series.allSatisfy { tile in
            tile.interval == interval && symbols.contains(tile.id) && snapshot.quote(for: tile.id) != nil
                && tile.bars.count <= 56 && tile.valid && tile.studies.isEmpty
        }
    }
}

enum ChartGridSize: Int, CaseIterable, Sendable {
    case two = 2, three = 3, four = 4
    static let television: [Self] = [.three, .four]

    /// Auch in einem schmalen iPad-Fenster bleiben die Kurswerte lesbar.
    static func supported(width: Double, height: Double, pad: Bool) -> [Self] {
        guard pad else { return [.two] }
        let maxColumns = min(width / 176, height / 145)
        return allCases.filter { $0 == .two || Double($0.rawValue) <= maxColumns }
    }
    var capacity: Int { rawValue * rawValue }
    var title: String { "\(rawValue)×\(rawValue)" }
}

/// Das fokussierte Symbol bestimmt beim Größenwechsel die neue Seite.
/// Nach Änderungen der Watchlist landet eine ungültige Seite auf der letzten.
struct ChartPage: Sendable {
    let size: ChartGridSize
    let index: Int
    let total: Int
    let rows: [Quote]

    init(rows: [Quote], size: ChartGridSize, index: Int, anchor: String? = nil) {
        self.size = size
        var seen = Set<String>()
        let unique = rows.filter { seen.insert($0.id).inserted }
        total = max(1, (unique.count + size.capacity - 1) / size.capacity)
        let anchored = anchor.flatMap { id in unique.firstIndex { $0.id == id } }
        self.index = anchored.map { $0 / size.capacity } ?? min(max(index, 0), total - 1)
        self.rows = Array(unique.dropFirst(self.index * size.capacity).prefix(size.capacity))
    }

    /// Die gewählte Größe ist die Kapazität einer Seite. Eine kurze
    /// letzte Seite nutzt größere Zellen, statt leere Rahmen zu zeichnen.
    var columns: Int {
        min(size.rawValue, max(1, Int(Double(rows.count).squareRoot().rounded(.up))))
    }

    var rowCount: Int { max(1, (rows.count + columns - 1) / columns) }

    func request(_ interval: Interval) -> GridRequest? {
        guard !rows.isEmpty else { return nil }
        return GridRequest(symbols: rows.map(\.id), interval: interval)
    }
}

/// Angezeigte Seite und Abfrage haben dieselbe Quelle. Das gilt auch nach
/// dem Aufwecken des Fernsehers, wenn keine Änderung der Ansicht eintritt.
struct TVLayout: Equatable, Sendable {
    var size: ChartGridSize?
    var pageIndex = 0
    var scope = WatchScope.all
    var expanded = false
    /// Das Raster steht ohne Leiste.
    var clean = false

    var fullscreen: Bool { expanded || (size != nil && clean) }

    func page(in snapshot: Snapshot?, favorites: Set<String>) -> ChartPage? {
        guard let size, let snapshot else { return nil }
        let rows = snapshot.browse(scope: scope, favorites: favorites).flatMap(\.rows)
        return ChartPage(rows: rows, size: size, index: pageIndex)
    }

    func request(in snapshot: Snapshot?, favorites: Set<String>, interval: Interval) -> GridRequest? {
        guard !expanded, snapshot?.grid != nil else { return nil }
        return page(in: snapshot, favorites: favorites)?.request(interval)
    }
}

/// tvOS beendet Apps im Hintergrund ohne Nachricht. Danach steht wieder
/// dieselbe Chartwand. Gemerkt wird nur die Ansicht, keine Liste, keine Kurse.
struct TVMemory: Codable, Equatable, Sendable {
    private static let key = "tv.layout"

    let size: Int?
    let page: Int
    let group: String?
    let favorites: Bool
    let expanded: Bool
    let clean: Bool
    let symbol: String
    let interval: Interval

    /// Ohne Titel in der Gruppe gibt es nichts zu merken. Der letzte Stand
    /// bleibt dann stehen, etwa bis der Mac nach seinem Neustart das Depot kennt.
    init?(_ layout: TVLayout, selection: Selection?, snapshot: Snapshot?, favorites stars: Set<String>) {
        guard let selection,
              snapshot?.browse(scope: layout.scope, favorites: stars).isEmpty == false else { return nil }
        size = layout.size?.rawValue
        page = layout.pageIndex
        group = layout.scope.group
        favorites = layout.scope == .favorites
        expanded = layout.expanded
        clean = layout.clean
        symbol = selection.symbol
        interval = selection.interval
    }

    /// Die Startargumente der Tests haben Vorrang vor dem letzten Stand.
    static func load(from store: UserDefaults = .standard) -> TVMemory? {
        guard store.object(forKey: "tv.startGrid") == nil, let data = store.data(forKey: key) else { return nil }
        return try? JSONDecoder().decode(TVMemory.self, from: data)
    }

    func save(to store: UserDefaults = .standard) {
        if let data = try? JSONEncoder().encode(self) { store.set(data, forKey: Self.key) }
    }

    /// Die Darstellung liegt als eigene Einstellung daneben.
    static func clear(in store: UserDefaults = .standard) {
        store.removeObject(forKey: key)
        store.removeObject(forKey: "tv.plot")
    }

    /// Zurück kommt nur, was in der letzten Liste des Macs steht. Fehlt sie, weil
    /// tvOS den Zwischenspeicher geleert hat, entscheidet der erste Abruf.
    func layout(in snapshot: Snapshot?, favorites stars: Set<String>) -> TVLayout {
        var layout = TVLayout(size: ChartGridSize.television.first { $0.rawValue == size }, pageIndex: page,
                              scope: favorites ? .favorites : group.map(WatchScope.group) ?? .all,
                              expanded: expanded, clean: clean)
        let empty = snapshot?.browse(scope: layout.scope, favorites: stars).isEmpty ?? (favorites && stars.isEmpty)
        let waiting = snapshot.map(awaitsDepot) ?? false
        if empty, !(waiting && (group == "Depot" || favorites && !stars.isEmpty)) {
            layout.scope = .all
            layout.pageIndex = 0
        }
        if let snapshot, !available(in: snapshot) { layout.expanded = false }
        return layout
    }

    /// Mit freigegebenem Depot kann der Mac Fehlendes noch nachreichen, solange
    /// er auf die TWS wartet. Ob es dabei bleibt, klärt der erste Abruf.
    private func awaitsDepot(_ snapshot: Snapshot) -> Bool { snapshot.device?.depot == true }

    private func available(in snapshot: Snapshot) -> Bool {
        snapshot.quote(for: symbol) != nil || awaitsDepot(snapshot)
    }

    /// Raster und Einzelchart fragen so vom ersten Abruf an im gemerkten
    /// Intervall. Die Übersicht beginnt weiter beim ersten Titel ihrer Gruppe.
    func selection(for layout: TVLayout, in snapshot: Snapshot?) -> Selection? {
        guard layout.size != nil || layout.expanded, let snapshot, available(in: snapshot) else { return nil }
        return Selection(symbol: symbol, interval: interval)
    }
}

/// Namen und Rahmen der Chartwand stehen fest und würden auf OLED einbrennen.
/// Der Bildschirmschoner bleibt deshalb nur fern, solange jemand zusieht.
struct ScreenHold: Equatable, Sendable {
    static let limit = Duration.seconds(4 * 60 * 60)

    /// Raster oder Einzelchart ohne Liste und Leiste.
    var fullscreen: Bool
    /// Der letzte Abruf hat geklappt, es steht kein gespeicherter Stand da.
    var live: Bool
    /// Die App ist im Vordergrund.
    var active: Bool
    var lastPress: ContinuousClock.Instant

    /// Wie lange der Bildschirmschoner noch fernbleibt, nil gibt ihn frei.
    func remaining(at now: ContinuousClock.Instant) -> Duration? {
        guard fullscreen, live, active else { return nil }
        let left = Self.limit - lastPress.duration(to: now)
        return left > .zero ? left : nil
    }

    /// Ein einzelner Fehlabruf gibt den Bildschirmschoner noch nicht frei. Nach
    /// Stunden ohne Tastendruck stünde er sonst sofort da.
    var grace: Duration { fullscreen && active && !live ? .seconds(60) : .zero }
}

extension Quote {
    /// Fernseher und Watch behalten beim Wechsel des Titels das eingestellte
    /// Intervall. Ein gespeicherter Chart desselben Titels geht vor.
    func choice(keeping interval: Interval?, saved: Selection? = nil) -> Selection {
        if let saved, saved.symbol == id { return saved }
        return Selection(symbol: id, interval: interval ?? initial.interval)
    }
}

/// Nur Umfang und Intervall, keine Symbole oder Kurse. Damit lässt sich der
/// Stand eines großen Rasters vom Stand eines Einzelcharts unterscheiden.
struct GridProgress: Codable, Equatable, Sendable {
    let interval: Interval
    let requested: Int
    let ready: Int
    let received: Int

    init?(_ request: GridRequest?, snapshot: Snapshot) {
        guard let request, let series = snapshot.grid else { return nil }
        interval = request.interval
        requested = request.symbols.count
        let tiles = series.filter { $0.interval == request.interval && request.symbols.contains($0.id) }
        received = tiles.count
        ready = tiles.filter { !$0.bars.isEmpty }.count
    }
}
