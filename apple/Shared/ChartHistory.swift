import Foundation

extension SavedChart: Identifiable {
    var id: Selection { series.selection }
}

/// Zuletzt geladene Kombinationen aus Symbol und Intervall. Andere
/// Zeiträume werden niemals aus den vorhandenen Kerzen erfunden.
struct ChartHistory: Sendable {
    static let limit = 12
    private(set) var entries: [SavedChart] = []

    init(_ saved: [SavedChart] = []) {
        var seen = Set<Selection>()
        for chart in saved where !chart.series.bars.isEmpty && chart.series.valid {
            if seen.insert(chart.id).inserted { entries.append(chart) }
            if entries.count == Self.limit { break }
        }
    }

    func latest(symbol: String) -> SavedChart? {
        entries.first { $0.id.symbol == symbol }
    }

    func chart(for selection: Selection?) -> SavedChart? {
        entries.first { $0.id == selection }
    }

    /// Die Reihenfolge folgt der letzten erfolgreichen Abfrage.
    mutating func record(_ chart: SavedChart) {
        guard !chart.series.bars.isEmpty else { return }
        entries.removeAll { $0.id == chart.id }
        entries.insert(chart, at: 0)
        if entries.count > Self.limit { entries.removeLast() }
    }

    /// Charts, die vor dem Lesen des Archivs dazukamen, sind neuer als dieses.
    mutating func add(older saved: ChartHistory) {
        self = ChartHistory(entries + saved.entries)
    }

    @discardableResult
    mutating func retain(_ available: Set<String>) -> Bool {
        let before = entries.count
        entries.removeAll { !available.contains($0.id.symbol) }
        return before != entries.count
    }

    @discardableResult
    mutating func retain(in snapshot: Snapshot) -> Bool {
        !snapshot.depotPending && retain(Set(snapshot.rows.map(\.id)))
    }

    mutating func remove(_ selection: Selection) {
        entries.removeAll { $0.id == selection }
    }
}

/// Favoriten und Zeichnungen bleiben bei einer Cache-Bereinigung erhalten.
/// Die Dateien gehören nur zu einer Kopplung, enthalten keine Schlüssel und sind
/// von Backups ausgeschlossen.
///
/// Bei gesperrtem iPhone sind sie nicht lesbar. Das ist ein eigener Zustand und
/// nie eine leere Liste: Eine Datei, die sich zuletzt nicht lesen ließ, wird erst
/// nach einem gelungenen Lesen wieder ersetzt.
actor DeviceLibrary {
    private struct Pins: Codable {
        let source: UUID
        let symbols: Set<String>
    }
    private struct Archive: Codable {
        let source: UUID
        let charts: [SavedChart]
    }

    private struct Annotations: Codable {
        let source: UUID
        let drawings: [ChartDrawing]
    }

    private let annotations: URL
    private let pins: URL
    private let archive: URL
    private var locked = Set<URL>()

    init(support: URL = .applicationSupportDirectory, cache: URL = .cachesDirectory) {
        annotations = support.appending(path: "kerzen-drawings-v1.json")
        pins = support.appending(path: "kerzen-favorites-v1.json")
        archive = cache.appending(path: "kerzen-charts-v1.json")
    }

    /// `nil` heißt gesperrt, also unbekannt.
    func loadFavorites(source: UUID) -> Set<String>? {
        do {
            guard let saved = try read(Pins.self, from: pins, limit: 256_000),
                  saved.source == source else { return [] }
            return saved.symbols
        } catch {
            return nil
        }
    }

    /// `nil` heißt gesperrt, also unbekannt.
    func loadHistory(source: UUID) -> ChartHistory? {
        do {
            guard let saved = try read(Archive.self, from: archive, limit: 12_000_000),
                  saved.source == source else { return ChartHistory() }
            return ChartHistory(saved.charts)
        } catch {
            return nil
        }
    }

    /// Der Verlauf läuft bei jedem Abruf mit. Solange das Archiv gesperrt ist,
    /// bleibt er im Speicher und kommt nach dem Entsperren dazu; das ist kein Fehler.
    func save(_ history: ChartHistory, source: UUID) throws {
        guard !locked.contains(archive) else { return }
        if history.entries.isEmpty {
            try remove(archive)
        } else {
            try write(Archive(source: source, charts: history.entries), to: archive)
        }
    }

    func save(_ favorites: Set<String>, source: UUID) throws {
        try requireRead(pins)
        if favorites.isEmpty {
            try remove(pins)
        } else {
            try write(Pins(source: source, symbols: favorites), to: pins)
        }
    }

    /// Wirft nur, solange die Datei gesperrt ist.
    func loadDrawings(source: UUID) throws -> DrawingBook {
        guard let saved = try read(Annotations.self, from: annotations),
              saved.source == source else { return DrawingBook() }
        return DrawingBook(saved.drawings)
    }

    func save(_ book: DrawingBook, source: UUID) throws {
        try requireRead(annotations)
        if book.items.isEmpty {
            try remove(annotations)
        } else {
            try write(Annotations(source: source, drawings: book.items), to: annotations)
        }
    }

    func clear() throws {
        var failure: Error?
        locked = []
        for file in [archive, pins, annotations] {
            do { try remove(file) } catch { failure = error }
        }
        if let failure { throw failure }
    }

    /// Fehlende und kaputte Dateien ergeben `nil`: Dort ist nichts mehr zu holen,
    /// und Warten würde das Speichern für immer sperren. Jeder andere Fehler kommt
    /// vom Lesen selbst, in der Regel vom Dateischutz, und der Inhalt ist noch da.
    private func read<Value: Decodable>(_ type: Value.Type, from file: URL, limit: Int = .max) throws -> Value? {
        do {
            let data = try Data(contentsOf: file)
            locked.remove(file)
            return data.count <= limit ? try? JSONDecoder().decode(type, from: data) : nil
        } catch CocoaError.fileReadNoSuchFile {
            locked.remove(file)
            return nil
        } catch {
            locked.insert(file)
            throw error
        }
    }

    private func requireRead(_ file: URL) throws {
        if locked.contains(file) { throw CocoaError(.fileWriteNoPermission) }
    }

    private func remove(_ file: URL) throws {
        if FileManager.default.fileExists(atPath: file.path) {
            try FileManager.default.removeItem(at: file)
        }
    }

    private func write(_ value: some Encodable, to file: URL) throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let data = try JSONEncoder().encode(value)
        #if os(iOS)
        try data.write(to: file, options: [.atomic, .completeFileProtection])
        #else
        try data.write(to: file, options: .atomic)
        #endif
        var target = file
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try target.setResourceValues(values)
    }
}
