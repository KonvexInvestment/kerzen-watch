import Foundation
import Testing
@testable import KerzenCore

struct MarketTests {
    private let host = "mac.example.ts.net"
    private let id = "=SPY+QQQ/#123"
    private let candle = Candle(time: 1_767_243_600, open: -1, high: 5, low: -2, close: 1, volume: 0)

    @Test func pairingOnlyAcceptsExplicitTailnetHostsAndEightDigits() throws {
        #expect(try Pairing.address(" https://MAC.example.ts.net:8443/ ") == host)
        for value in ["http://\(host)", "mac.local", "a..ts.net", "\(host):443", "https://user@\(host)",
                      "m.x.ts.net.example.org", "\(host)?x", "\(host)/v1", "m.x.ts.net#x", "-abc.d.ts.net"] {
            #expect(throws: ConnectionError.address) { _ = try Pairing.address(value) }
        }
        let url = try #require(URL(string: "kerzenwatch://pair?host=\(host)&code=00452310"))
        #expect(Pairing(url: url)?.code == "00452310")
        #expect(Pairing(url: URL(string: "\(url)&code=00345678")!) == nil)
        #expect(!Pairing.validCode("123X2344"))
        #expect(!Pairing.validCode("1234567"))
        #expect(!Pairing.validCode("１２３４５６７８"))
    }

    @Test func macRequestsAreReadOnlyAndKeepFormulaOperators() throws {
        let selection = Selection(symbol: id, interval: .week)
        let request = try MacClient.request(host: host, selection: selection, compact: true)
        #expect(request.httpMethod == "GET")
        #expect(request.url?.scheme == "https")
        #expect(request.url?.port == 8443)
        #expect(request.url?.path == "/v1/snapshot")
        #expect(request.url?.query?.contains("%2B") == true)
        #expect(request.url?.query?.contains("%23") == true)
        #expect(request.url?.query?.contains("interval=1w") == true)
        let pair = try MacClient.request(host: host, pairing: true)
        #expect(pair.url?.query == nil)
        #expect(pair.httpMethod == "POST")
    }

    @Test func connectionErrorsExplainWhichStepFailed() {
        #expect(ConnectionError.transport(URLError(.cannotFindHost)) == .dns)
        #expect(ConnectionError.transport(URLError(.timedOut)) == .timeout)
        #expect(ConnectionError.timeout.localizedDescription.contains("8443"))
        #expect(ConnectionError.transport(URLError(.cannotConnectToHost)) == .unavailable)
        #expect(ConnectionError.transport(URLError(.serverCertificateUntrusted)) == .tls)
        #expect(ConnectionError.transport(URLError(.notConnectedToInternet)) == .offline)
        #expect(ConnectionError.transport(URLError(.networkConnectionLost)) == .network)
    }

    @Test func tickAndOffTickPrecision() {
        #expect(PriceFormat(tick: 0.01).text(1.1) == "1.10")
        #expect(PriceFormat(tick: 0.01).text(-2.125) == "-2.125")
        #expect(PriceFormat(tick: 0.25).text(321.25) == "321.25")
        #expect(PriceFormat(tick: 1.0 / 64).text(112.515625) == "112'16.5")
        #expect(PriceFormat(tick: 1.0 / 32).text(112.5) == "112'16")
        #expect(PriceFormat(tick: 1.0 / 256).text(112.00390625) == "112'00.125")
        #expect(PriceFormat(tick: 1).text(0) == "0")
    }

    private func sample(bars: [Candle] = []) -> Snapshot {
        let quote = Quote(id: id, name: "TEST", price: "1.25", change: "+1.20%", stale: false,
                          spark: [1, 1.2], performance: [1,2,3,nil], open: [.five])
        let chart = Series(id: id, name: "TEST", interval: .five, tick: 0.01, zone: "America/New_York",
                           status: "verzögert", extended: false, continuous: false, weekendFrom: nil,
                           bars: bars, studies: [])
        return Snapshot(version: 1, at: 1_767_243_600, groups: [Group(title: "Test", symbols: [id])],
                        rows: [quote], chart: chart, note: nil)
    }

    @Test func rejectsMismatchedOrBrokenSeries() throws {
        let selection = Selection(symbol: id, interval: .five)
        let good = sample(bars: [candle])
        #expect(try good.checked(for: selection).chart?.status == "verzögert")
        #expect(throws: ConnectionError.invalidData) { _ = try good.checked(for: nil) }
        #expect(throws: ConnectionError.invalidData) {
            _ = try self.sample(bars: [self.candle,self.candle]).checked(for: selection)
        }
        let broken = Candle(time: 10, open: 1, high: 2, low: 0, close: 3, volume: 1)
        #expect(!broken.valid)
        #expect(good.visible(group: 0, search: "test").first?.id == id)
        #expect(good.visible(group: nil, search: "nothing").isEmpty)
    }

    @Test func cacheIsIsolatedByPairingAndCanBeErased() async throws {
        let path = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: path, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: path) }
        let cache = SnapshotCache(folder: path)
        let source = UUID()
        await cache.save(sample(bars: [candle]), source: source)
        #expect(await cache.read(source: source)?.snapshot.chart?.bars == [candle])
        #expect(await cache.read(source: UUID()) == nil)
        await cache.clear()
        #expect(await cache.read(source: source) == nil)
    }

    @Test func depotLeadsTheListAndSurvivesWatchTruncation() throws {
        let rows = (0..<450).map { Quote(id: "ID\($0)", name: "Test\($0)", price: "101.25",
                                         change: "+1,25%", stale: false, spark: [], performance: [nil,nil,nil,nil], open: []) }
        let groups = [Group(title: "Depot", symbols: ["ID0","ID1"]), Group(title: "Technik", symbols: ["ID1","ID2"])]
        let s = Snapshot(version: 1, at: 100, groups: groups, rows: rows, chart: nil, note: nil)
        #expect(s.sections().map(\.title) == ["Depot","Watchlist"])
        #expect(s.sections().flatMap(\.rows).count == rows.count)
        #expect(s.sections(group: "Technik").first?.rows.map(\.id) == ["ID1","ID2"])
        #expect(s.sections(search: "Test0").map(\.title) == ["Depot"])
        let data = WatchPacket(source: UUID(), snapshot: s).encoded()
        #expect(data.count < 56_000)
        let (_, watch) = try JSONDecoder().decode(WatchPacket.self, from: data).checked(for: nil)
        #expect(watch.depotSymbols == ["ID0","ID1"])
        #expect(watch.sections().first?.rows.count == 2)
        #expect(watch.sections().last?.rows.first?.id == "ID2")
    }

    @Test func compactWatchListKeepsFavoritesDepotAndSelectionEvenUnderByteLimit() throws {
        let rows = (0..<500).map { n in
            Quote(id: "X\(n)" + String(repeating: "A", count: 100), name: "Test \(n)", price: "99.5",
                  change: "+1.25%", stale: false, spark: [], performance: [], open: [])
        }
        let groups = [Group(title: "Depot", symbols: [rows[490].id]),
                      Group(title: "Eigene", symbols: [rows[1].id, rows[444].id])]
        let symbol = rows[499].id
        let series = Series(id: symbol, name: "Test", interval: .five, tick: 0.01, zone: "UTC", status: "live",
                            extended: false, continuous: false, weekendFrom: nil, bars: [candle], studies: [])
        let list = Snapshot(version: 1, at: 123, groups: groups, rows: rows, chart: series, note: nil)
        let packet = WatchPacket(source: UUID(), snapshot: list, favorites: [rows[444].id, "Removed"]).encoded()
        #expect(!packet.isEmpty && packet.count < 56_000)
        let (_, watch) = try JSONDecoder().decode(WatchPacket.self, from: packet).checked(for: series.selection)
        #expect(watch.depotSymbols == [rows[490].id])
        #expect(watch.watchFavorites == [rows[444].id])
        #expect(watch.sections(group: "Eigene").first?.rows.map(\.id) == [rows[1].id, rows[444].id])
        #expect(watch.note == "Gekürzte Watchlist" && watch.chart?.id == symbol)
        let fresh = list.retainingFavorites(from: watch)
        #expect(fresh.watchFavorites == watch.watchFavorites)
        var cleared = list
        cleared.watchFavorites = []
        #expect(cleared.retainingFavorites(from: watch).watchFavorites?.isEmpty == true)
        cleared.watchFavorites = ["Removed"]
        #expect(throws: ConnectionError.invalidData) { _ = try cleared.checked(for: series.selection) }
    }

    @Test func watchPayloadDoesNotContainCredentials() throws {
        let list = sample(bars: [candle]).compactList()
        let packet = WatchPacket(source: UUID(), snapshot: list).encoded()
        let text = String(decoding: packet, as: UTF8.self)
        #expect(!text.contains("token") && !text.contains("host"))
        let (_, value) = try JSONDecoder().decode(WatchPacket.self, from: packet).checked(for: nil)
        #expect(value.rows.count == 1)
        #expect(value.rows[0].spark.isEmpty)
        #expect(value.chart == nil)
    }

    @Test func returningToTheListKeepsChartTimeAndClearsRemovedSymbols() async throws {
        let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = UUID()
        let cache = SnapshotCache(folder: folder)
        let chart = sample(bars: [candle])
        let list = Snapshot(version: 1, at: chart.at + 60, groups: chart.groups, rows: chart.rows,
                            chart: nil, note: nil)
        let previous = SavedChart.latest(in: chart, previous: nil)
        await cache.save(list, source: source, previous: previous)
        let saved = await cache.read(source: source)
        #expect(saved?.lastChart?.at == chart.at)
        #expect(saved?.snapshot.at == chart.at + 60)
        #expect(saved?.lastChart?.series.bars == [candle])
        let empty = Snapshot(version: 1, at: chart.at + 120, groups: [], rows: [], chart: nil, note: nil)
        await cache.save(empty, source: source, previous: previous)
        #expect(await cache.read(source: source)?.lastChart == nil)
    }

    @Test func chartWindowAnchorsAcrossUpdatesAndBoundsZoom() {
        var bars = (0..<40).map { Candle(time: Int64($0), open: 1, high: 1, low: 0, close: 1, volume: 5) }
        var window = ChartWindow(count: 12)
        #expect(window.range(in: bars) == 28..<40)
        window.move(by: -6, in: bars)
        bars.append(candle)
        #expect(window.range(in: bars) == 22..<34)
        #expect(window.readingTime(in: bars) == 33)
        window.inspect(at: -0.02, in: bars)
        #expect(window.inspection == 22)
        window.inspect(at: 1, in: bars)
        #expect(window.inspection == 33)
        window.inspect(at: 1, in: bars)
        #expect(window.inspection == nil)
        window.inspect(at: 0.25, in: bars)
        #expect(window.readingTime(in: bars) == 25)
        window.move(by: -90, in: bars)
        #expect(window.range(in: bars) == 0..<12)
        #expect(window.readingTime(in: bars) == 11)
        window.move(by: 100, in: bars)
        #expect(window.through == nil)
        #expect(window.range(in: bars).upperBound == 41)
        window.zoom(to: 0)
        #expect(window.count == 12)
        window.zoom(to: 800)
        #expect(window.count == 360)
        window.move(by: -1, in: [])
        #expect(window.range(in: []).isEmpty)
        let grid = ChartWindow.grid(minimum: -1.02, maximum: 3.2, tick: 0.25, target: 7)
        #expect(!grid.isEmpty)
        #expect(grid.allSatisfy { ($0 * 4).rounded() == $0 * 4 && (-1.02...3.2).contains($0) })
    }
}
