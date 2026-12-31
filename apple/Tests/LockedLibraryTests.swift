import Foundation
import Security
import Testing
@testable import KerzenCore

/// Wie beim Dateischutz eines gesperrten iPhones ist eine Datei ohne Leserecht
/// vorhanden, scheitert aber beim Lesen. So geht der Test ohne Gerät.
struct LockedLibraryTests {
    private struct Folder: ~Copyable {
        let url = URL.temporaryDirectory.appending(path: UUID().uuidString)
        var favorites: URL { url.appending(path: "kerzen-favorites-v1.json") }
        var history: URL { url.appending(path: "kerzen-charts-v1.json") }
        var drawings: URL { url.appending(path: "kerzen-drawings-v1.json") }
        var files: [URL] { [favorites, history, drawings] }

        /// Jede Instanz steht für einen neuen Start der App.
        func start() -> DeviceLibrary { DeviceLibrary(support: url, cache: url) }

        func protect(_ on: Bool) throws {
            for file in files {
                try FileManager.default.setAttributes([.posixPermissions: on ? 0 : 0o600], ofItemAtPath: file.path)
            }
        }

        deinit { try? FileManager.default.removeItem(at: url) }
    }

    private let source = UUID()

    private func chart(_ symbol: String, at: Int64 = 10) -> SavedChart {
        let bar = Candle(time: 1, open: 100, high: 102, low: 98, close: 101, volume: 0)
        return SavedChart(at: at, series: Series(id: symbol, name: symbol, interval: .five, tick: 0.01, zone: "UTC",
                                                 status: "live", extended: false, continuous: false,
                                                 weekendFrom: nil, bars: [bar], studies: []))
    }

    private func line(_ price: Double) -> ChartDrawing {
        ChartDrawing(selection: Selection(symbol: "ALFA", interval: .five), start: DrawingPoint(time: 1, price: price))
    }

    private func fill(_ folder: borrowing Folder) async throws {
        let library = folder.start()
        try await library.save(["ALFA", "BETA"], source: source)
        try await library.save(ChartHistory([chart("ALFA"), chart("BETA")]), source: source)
        try await library.save(DrawingBook([line(100)]), source: source)
    }

    @Test func lockedFilesAreUnknownAndSurviveEverySave() async throws {
        let folder = Folder()
        try await fill(folder)
        let before = try folder.files.map { try Data(contentsOf: $0) }
        try folder.protect(true)

        let library = folder.start()
        #expect(await library.loadFavorites(source: source) == nil)
        #expect(await library.loadHistory(source: source) == nil)
        await #expect(throws: CocoaError.self) { _ = try await library.loadDrawings(source: source) }

        // Auch nach dem Entsperren gilt: erst lesen, dann ersetzen oder löschen.
        for unlocked in [false, true] {
            if unlocked { try folder.protect(false) }
            for stars in [Set(["GAMMA"]), []] {
                await #expect(throws: CocoaError.self) { try await library.save(stars, source: source) }
            }
            for book in [DrawingBook([line(1)]), DrawingBook()] {
                await #expect(throws: CocoaError.self) { try await library.save(book, source: source) }
            }
            // Der Verlauf läuft beim Abruf mit und darf keinen Hinweis auslösen.
            try await library.save(ChartHistory([chart("GAMMA")]), source: source)
            try await library.save(ChartHistory(), source: source)
        }
        #expect(try folder.files.map { try Data(contentsOf: $0) } == before)

        var stars = try #require(await library.loadFavorites(source: source))
        #expect(stars == ["ALFA", "BETA"])
        stars.insert("GAMMA")
        try await library.save(stars, source: source)
        var history = ChartHistory([chart("GAMMA")])
        history.add(older: try #require(await library.loadHistory(source: source)))
        try await library.save(history, source: source)
        var book = try await library.loadDrawings(source: source)
        #expect(book.items.count == 1)
        book.add(line(101))
        try await library.save(book, source: source)

        let next = folder.start()
        #expect(await next.loadFavorites(source: source) == ["ALFA", "BETA", "GAMMA"])
        #expect(await next.loadHistory(source: source)?.entries.map(\.id.symbol) == ["GAMMA", "ALFA", "BETA"])
        #expect(try await next.loadDrawings(source: source).items.count == 2)
    }

    @Test func missingFilesAreEmptyAndWritable() async throws {
        let folder = Folder()
        let library = folder.start()
        #expect(await library.loadFavorites(source: source) == [])
        #expect(await library.loadHistory(source: source)?.entries.isEmpty == true)
        #expect(try await library.loadDrawings(source: source).items.isEmpty)
        try await library.save(["ALFA"], source: source)
        #expect(await folder.start().loadFavorites(source: source) == ["ALFA"])
    }

    @Test(arguments: ["", "{\"source\":", "{}", String(repeating: " ", count: 256_001)])
    func damagedFilesNeverCountAsLocked(content: String) async throws {
        let folder = Folder()
        try await fill(folder)
        for file in folder.files { try Data(content.utf8).write(to: file) }
        let library = folder.start()
        #expect(await library.loadFavorites(source: source) == [])
        #expect(await library.loadHistory(source: source)?.entries.isEmpty == true)
        #expect(try await library.loadDrawings(source: source).items.isEmpty)
        try await library.save(["GAMMA"], source: source)
        try await library.save(ChartHistory([chart("GAMMA")]), source: source)
        try await library.save(DrawingBook([line(1), line(2)]), source: source)
        let next = folder.start()
        #expect(await next.loadFavorites(source: source) == ["GAMMA"])
        #expect(await next.loadHistory(source: source)?.entries.map(\.id.symbol) == ["GAMMA"])
        #expect(try await next.loadDrawings(source: source).items.count == 2)
    }

    @Test func aNewPairingReplacesLockedFiles() async throws {
        let folder = Folder()
        try await fill(folder)
        try folder.protect(true)
        let library = folder.start()
        #expect(await library.loadFavorites(source: source) == nil)
        #expect(await library.loadHistory(source: source) == nil)
        try await library.clear()
        let next = UUID()
        try await library.save(["GAMMA"], source: next)
        try await library.save(ChartHistory([chart("GAMMA")]), source: next)
        #expect(await library.loadFavorites(source: next) == ["GAMMA"])
        #expect(await library.loadHistory(source: next)?.entries.count == 1)
        #expect(await library.loadFavorites(source: source) == [])
    }

    @Test func chartsLoadedWhileLockedPrecedeTheArchive() {
        var history = ChartHistory([chart("BETA", at: 50)])
        history.add(older: ChartHistory([chart("ALFA"), chart("BETA")] + (0..<10).map { chart("S\($0)") }))
        #expect(history.entries.prefix(2).map(\.id.symbol) == ["BETA", "ALFA"])
        #expect(history.latest(symbol: "BETA")?.at == 50)
        #expect(history.entries.count == ChartHistory.limit)
    }

    @Test func theWatchKeepsItsFavoritesWhileThePhoneIsLocked() async throws {
        let folder = Folder()
        try await fill(folder)
        let rows = ["ALFA", "BETA"].map {
            Quote(id: $0, name: $0, price: "100", change: "", stale: false, spark: [], performance: [], open: [])
        }
        let list = Snapshot(version: 1, at: 1, groups: [], rows: rows, chart: nil, note: nil)
        func watch(_ library: DeviceLibrary, previous: Snapshot?) async throws -> Snapshot {
            let packet = WatchPacket(source: source, snapshot: list, favorites: await library.loadFavorites(source: source))
            let (_, value) = try JSONDecoder().decode(WatchPacket.self, from: packet.encoded()).checked(for: nil)
            #expect(previous == nil || value.watchFavorites == nil)
            return value.retainingFavorites(from: previous)
        }
        let known = try await watch(folder.start(), previous: nil)
        #expect(known.watchFavorites == ["ALFA", "BETA"])
        try folder.protect(true)
        #expect(try await watch(folder.start(), previous: known).watchFavorites == ["ALFA", "BETA"])
    }

    @Test func aLockedKeyIsNotAMissingPairing() throws {
        let link = Link(host: "mac.beispiel.ts.net", token: String(repeating: "a", count: 64), id: source)
        #expect(try Vault.link(status: errSecSuccess, data: JSONEncoder().encode(link)) == link)
        #expect(try Vault.link(status: errSecItemNotFound, data: nil) == nil)
        #expect(try Vault.link(status: errSecSuccess, data: Data("{".utf8)) == nil)
        for status in [errSecInteractionNotAllowed, errSecNotAvailable] {
            #expect(throws: ConnectionError.keychain) { _ = try Vault.link(status: status, data: nil) }
        }
    }
}
