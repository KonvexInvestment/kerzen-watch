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

    @discardableResult
    mutating func retain(_ available: Set<String>) -> Bool {
        let before = entries.count
        entries.removeAll { !available.contains($0.id.symbol) }
        return before != entries.count
    }

    mutating func remove(_ selection: Selection) {
        entries.removeAll { $0.id == selection }
    }
}

/// Favoriten und Zeichnungen bleiben bei einer Cache-Bereinigung erhalten.
/// Die Dateien gehören nur zu einer Kopplung, enthalten keine Schlüssel und sind
/// von Backups ausgeschlossen.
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

    init(support: URL = .applicationSupportDirectory, cache: URL = .cachesDirectory) {
        annotations = support.appending(path: "kerzen-drawings-v1.json")
        pins = support.appending(path: "kerzen-favorites-v1.json")
        archive = cache.appending(path: "kerzen-charts-v1.json")
    }

    func loadFavorites(source: UUID) -> Set<String>? {
        do {
            let data = try Data(contentsOf: pins)
            guard data.count <= 256_000, let saved = try? JSONDecoder().decode(Pins.self, from: data),
                  saved.source == source else { return [] }
            return saved.symbols
        } catch CocoaError.fileReadNoSuchFile {
            return []
        } catch {
            return nil
        }
    }

    func load(source: UUID) -> (Set<String>, ChartHistory) {
        let stars = loadFavorites(source: source) ?? []
        var history = ChartHistory()
        if let data = try? Data(contentsOf: archive), data.count <= 12_000_000,
           let saved = try? JSONDecoder().decode(Archive.self, from: data), saved.source == source {
            history = ChartHistory(saved.charts)
        }
        return (stars, history)
    }

    func save(_ history: ChartHistory, source: UUID) throws {
        if history.entries.isEmpty {
            try remove(archive)
        } else {
            try write(Archive(source: source, charts: history.entries), to: archive)
        }
    }

    func save(_ favorites: Set<String>, source: UUID) throws {
        if favorites.isEmpty {
            try remove(pins)
        } else {
            try write(Pins(source: source, symbols: favorites), to: pins)
        }
    }

    func loadDrawings(source: UUID) throws -> DrawingBook {
        do {
            let data = try Data(contentsOf: annotations)
            let saved = try JSONDecoder().decode(Annotations.self, from: data)
            guard saved.source == source else { return DrawingBook() }
            return DrawingBook(saved.drawings)
        } catch CocoaError.fileReadNoSuchFile {
            return DrawingBook()
        }
    }

    func save(_ book: DrawingBook, source: UUID) throws {
        if book.items.isEmpty {
            try remove(annotations)
        } else {
            try write(Annotations(source: source, drawings: book.items), to: annotations)
        }
    }

    func clear() throws {
        var failure: Error?
        for file in [archive, pins, annotations] {
            do { try remove(file) } catch { failure = error }
        }
        if let failure { throw failure }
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
