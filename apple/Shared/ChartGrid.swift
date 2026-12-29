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
