import Foundation
import Testing
@testable import KerzenCore

struct ChartGridTests {
    private let host = "mac.example.ts.net"
    private func quotes(_ count: Int) -> [Quote] {
        (0..<count).map { n in
            Quote(id: "X\(n)", name: "Test \(n)", price: "100.00", change: "+1.10%", stale: false,
                  spark: [99, 100], performance: [], open: [])
        }
    }

    private func tile(_ id: String, interval: Interval = .hour, count: Int = 56) -> Series {
        let bars = (0..<count).map { i in
            Candle(time: Int64(i), open: 10, high: 12, low: 8, close: 11, volume: 5)
        }
        return Series(id: id, name: id, interval: interval, tick: 0.01, zone: "UTC", status: "live",
                      extended: false, continuous: false, weekendFrom: nil, bars: bars, studies: [])
    }

    @Test func dailyTelevisionGridOwnsTheRequestAcrossRefreshAndDetail() throws {
        var list = Snapshot(version: 1, at: 9, groups: [Group(title: "Depot", symbols: ["X0", "X1"])],
                            rows: quotes(21), chart: tile("X2", interval: .day), note: nil, grid: [])
        var mode = TVLayout(size: .four)
        let first = try #require(mode.request(in: list, favorites: [], interval: .day))
        #expect(first.symbols.count == 16 && first.interval == .day)
        let request = try MacClient.request(host: host, grid: first)
        #expect(request.url?.query?.contains("interval=1d") == true)
        #expect(request.url?.query?.contains("symbol=") == false)
        #expect(GridProgress(first, snapshot: list)?.ready == 0)
        list = Snapshot(version: 1, at: 10, groups: list.groups, rows: list.rows, chart: nil, note: nil,
                        grid: first.symbols.map { tile($0, interval: .day) })
        #expect(GridProgress(first, snapshot: list)?.ready == 16)
        mode.expanded = true
        #expect(mode.request(in: list, favorites: [], interval: .day) == nil)
        mode.expanded = false
        #expect(mode.request(in: list, favorites: [], interval: .day) == first)
        mode.pageIndex = 1
        #expect(mode.request(in: list, favorites: [], interval: .day)?.symbols.count == 5)
        mode.scope = .group("Depot")
        #expect(mode.request(in: list, favorites: [], interval: .day)?.symbols == ["X0", "X1"])
        #expect(mode.request(in: list, favorites: [], interval: .five)?.interval == .five)
        list.grid = nil
        #expect(mode.request(in: list, favorites: [], interval: .day) == nil)
    }

    /// Eigener Bereich je Test, die Einstellungen des Macs bleiben unberührt.
    private func withStore(_ body: (UserDefaults) throws -> Void) throws {
        let name = "kerzen-test-" + UUID().uuidString
        let store = try #require(UserDefaults(suiteName: name))
        defer { store.removePersistentDomain(forName: name) }
        try body(store)
    }

    private func list(_ count: Int, groups: [Group] = [], device: DeviceInfo? = nil) -> Snapshot {
        Snapshot(version: 1, at: 9, groups: groups, rows: quotes(count), chart: nil, note: nil, grid: [], device: device)
    }

    @Test func televisionReturnsToItsWallAfterRelaunch() throws {
        let list = list(21, groups: [Group(title: "Eigene", symbols: ["X3", "X4"])])
        try withStore { store in
            #expect(TVMemory.load(from: store) == nil)
            let wall = TVLayout(size: .four, pageIndex: 1, clean: true)
            let chosen = Selection(symbol: "X17", interval: .day)
            try #require(TVMemory(wall, selection: chosen, snapshot: list, favorites: [])).save(to: store)
            var saved = try #require(TVMemory.load(from: store))
            #expect(saved.layout(in: list, favorites: []) == wall)
            #expect(saved.selection(for: wall, in: list) == chosen)
            #expect(wall.request(in: list, favorites: [], interval: saved.interval)?.symbols.first == "X16")

            // Einzelchart über dem Raster einer eigenen Gruppe.
            let single = TVLayout(size: .three, scope: .group("Eigene"), expanded: true)
            try #require(TVMemory(single, selection: Selection(symbol: "X4", interval: .hour),
                                  snapshot: list, favorites: [])).save(to: store)
            saved = try #require(TVMemory.load(from: store))
            #expect(saved.layout(in: list, favorites: []) == single)
            // Ohne gespeicherte Liste entscheidet erst der erste Abruf.
            #expect(saved.layout(in: nil, favorites: []) == single)
            #expect(saved.selection(for: single, in: nil) == nil)

            store.set(4, forKey: "tv.startGrid")
            #expect(TVMemory.load(from: store) == nil)
            store.removeObject(forKey: "tv.startGrid")
            store.set("line", forKey: "tv.plot")
            TVMemory.clear(in: store)
            #expect(TVMemory.load(from: store) == nil && store.object(forKey: "tv.plot") == nil)
        }
    }

    @Test func televisionOnlyRestoresWhatTheMacStillShares() throws {
        let before = list(21, groups: [Group(title: "Eigene", symbols: ["X20"])])
        let single = TVLayout(size: .three, pageIndex: 2, scope: .group("Eigene"), expanded: true)
        let saved = try #require(TVMemory(single, selection: Selection(symbol: "X20", interval: .week),
                                          snapshot: before, favorites: []))
        // Gruppe und Titel sind am Mac verschwunden.
        let after = list(5)
        let layout = saved.layout(in: after, favorites: [])
        #expect(layout == TVLayout(size: .three))
        #expect(saved.selection(for: layout, in: after) == nil)
        #expect(layout.request(in: after, favorites: [], interval: saved.interval)?.symbols == after.rows.map(\.id))

        let stars = try #require(TVMemory(TVLayout(size: .four, scope: .favorites), selection: Selection(symbol: "X1", interval: .five),
                                          snapshot: after, favorites: ["X1"]))
        #expect(stars.layout(in: after, favorites: ["X1"]).scope == .favorites)
        #expect(stars.layout(in: after, favorites: []).scope == .all)
        #expect(stars.layout(in: nil, favorites: []).scope == .all)

        // Die Übersicht beginnt beim ersten Titel, nur das Intervall bleibt.
        let overview = try #require(TVMemory(TVLayout(), selection: Selection(symbol: "X2", interval: .day),
                                             snapshot: after, favorites: []))
        #expect(overview.selection(for: overview.layout(in: after, favorites: []), in: after) == nil)
    }

    @Test func televisionKeepsTheDepotUntilTheMacHasLoadedIt() throws {
        let depot = Group(title: "Depot", symbols: ["X0", "X1"])
        let wall = TVLayout(size: .three, scope: .group("Depot"), clean: true)
        let chosen = Selection(symbol: "X0", interval: .hour)
        let saved = try #require(TVMemory(wall, selection: chosen, snapshot: list(9, groups: [depot]), favorites: []))
        let shared = list(9, device: DeviceInfo(number: 1, depot: true))
        #expect(saved.layout(in: shared, favorites: []) == wall)
        #expect(saved.selection(for: wall, in: shared) == chosen)
        // Auch der Einzelchart eines Depotwerts wartet.
        let single = TVLayout(expanded: true)
        let held = try #require(TVMemory(single, selection: Selection(symbol: "D1", interval: .hour),
                                         snapshot: shared, favorites: []))
        #expect(held.layout(in: shared, favorites: []) == single)
        #expect(held.layout(in: list(9), favorites: []) == TVLayout())
        // Die leere Gruppe überschreibt den letzten Stand nicht.
        #expect(TVMemory(wall, selection: chosen, snapshot: shared, favorites: []) == nil)
        #expect(TVMemory(wall, selection: nil, snapshot: list(9, groups: [depot]), favorites: []) == nil)
        let revoked = list(9, device: DeviceInfo(number: 1, depot: false))
        #expect(saved.layout(in: revoked, favorites: []).scope == .all)
    }

    @Test func screenSaverStaysAwayOnlyWhileSomeoneWatchesLiveCharts() {
        let start = ContinuousClock.now
        let hold = ScreenHold(fullscreen: true, live: true, active: true, lastPress: start)
        #expect(hold.remaining(at: start) == .seconds(14_400))
        #expect(hold.remaining(at: start + .seconds(14_399)) == .seconds(1))
        #expect(hold.remaining(at: start + .seconds(14_400)) == nil)
        #expect(hold.remaining(at: start + .seconds(90_000)) == nil)
        var pressed = hold
        pressed.lastPress = start + .seconds(14_000)
        #expect(pressed.remaining(at: start + .seconds(14_400)) == .seconds(14_000))
        for change in [\ScreenHold.fullscreen, \.live, \.active] {
            var other = hold
            other[keyPath: change] = false
            #expect(other.remaining(at: start) == nil)
        }
        // Nur ein Fehlabruf bekommt Aufschub, Verlassen und Zeitablauf nicht.
        #expect(ScreenHold(fullscreen: true, live: false, active: true, lastPress: start).grace == .seconds(60))
        #expect(hold.grace == .zero)
        #expect(ScreenHold(fullscreen: false, live: false, active: true, lastPress: start).grace == .zero)
        #expect(ScreenHold(fullscreen: true, live: false, active: false, lastPress: start).grace == .zero)
        #expect(!TVLayout().fullscreen && !TVLayout(size: .four).fullscreen && !TVLayout(clean: true).fullscreen)
        #expect(TVLayout(size: .four, clean: true).fullscreen && TVLayout(expanded: true).fullscreen)
    }

    @Test func changingTheSymbolKeepsTheInterval() {
        let quote = Quote(id: "X1", name: "Test", price: "1.00", change: "", stale: false, spark: [],
                          performance: [], open: [.day, .five])
        #expect(quote.choice(keeping: .fifteen) == Selection(symbol: "X1", interval: .fifteen))
        #expect(quote.choice(keeping: nil) == quote.initial)
        #expect(quote.choice(keeping: .fifteen, saved: Selection(symbol: "X1", interval: .hour)).interval == .hour)
        #expect(quote.choice(keeping: .fifteen, saved: Selection(symbol: "X2", interval: .hour)).interval == .fifteen)
    }

    @Test func gridCacheReportsPartialProgressWithoutKeepingTileHistory() async throws {
        let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let cache = SnapshotCache(folder: folder)
        let source = UUID()
        let rows = quotes(16)
        let list = Snapshot(version: 1, at: 20, groups: [], rows: rows, chart: nil,
                            note: "Raster wird geladen", grid: [tile("X0"), tile("X1", count: 0)])
        let request = GridRequest(symbols: rows.map(\.id), interval: .hour)
        let progress = try #require(GridProgress(request, snapshot: list))
        #expect(progress.requested == 16 && progress.received == 2 && progress.ready == 1)
        await cache.save(list, source: source, progress: progress)
        let result = await cache.read(source: source)
        #expect(result?.progress == progress)
        #expect(result?.snapshot.grid?.isEmpty == true)
        #expect(await cache.read(source: UUID()) == nil)
        #expect(GridProgress(nil, snapshot: list) == nil)
        await cache.save(list.withoutChart, source: source)
        #expect(await cache.read(source: source)?.progress == nil)
    }

    @Test func followsMacOrderAndKeepsSelectionAcrossLayouts() {
        let list = quotes(21)
        let page = ChartPage(rows: [list[0]] + list, size: .three, index: 0, anchor: "X14")
        #expect(page.total == 3 && page.index == 1 && page.rows.count == 9)
        #expect(page.rows[0].id == "X9")
        let larger = ChartPage(rows: list, size: .four, index: 1, anchor: "X14")
        #expect(larger.total == 2 && larger.index == 0 && larger.rows.count == 16)
        #expect(larger.request(.minute)?.symbols == Array(list.prefix(16)).map(\.id))
        let end = ChartPage(rows: list, size: .four, index: .max)
        #expect(end.index == 1 && end.rows.map(\.id) == ["X16", "X17", "X18", "X19", "X20"])
        #expect(page.columns == 3 && page.rowCount == 3)
        #expect(larger.columns == 4 && larger.rowCount == 4)
        #expect(end.columns == 3 && end.rowCount == 2)
        let four = ChartPage(rows: quotes(20), size: .four, index: 1)
        #expect(four.columns == 2 && four.rowCount == 2)
        let empty = ChartPage(rows: [], size: .three, index: -1)
        #expect(empty.index == 0 && empty.request(.hour) == nil)
    }

    @Test func smallGridAndSplitWindowHaveReadableTiles() {
        #expect(ChartGridSize.supported(width: 940, height: 390, pad: false) == [.two])
        #expect(ChartGridSize.supported(width: 375, height: 850, pad: true) == [.two])
        #expect(ChartGridSize.supported(width: 640, height: 680, pad: true) == [.two, .three])
        #expect(ChartGridSize.supported(width: 834, height: 960, pad: true) == [.two, .three, .four])
        let page = ChartPage(rows: quotes(21), size: .two, index: 0, anchor: "X17")
        #expect(page.total == 6 && page.index == 4 && page.rows.map(\.id) == ["X16", "X17", "X18", "X19"])
        #expect(page.request(.hour)?.valid == true)
        let short = ChartPage(rows: quotes(21), size: .two, index: 5)
        #expect(short.columns == 1 && short.rowCount == 1)
        let supported = Snapshot(version: 1, at: 1, groups: [], rows: quotes(2), chart: nil,
                                 note: nil, grid: [tile("X0")])
        #expect(supported.withoutChart.grid?.isEmpty == true)
        #expect(supported.compactList().grid == nil)
    }

    @Test func chartRouteRetainsOrderButDropsNoLongerAvailableSymbols() throws {
        let rows = quotes(5)
        let route = SymbolRoute(title: "Depot", rows: [rows[3], rows[3], rows[0], rows[2], rows[1]])
        let snapshot = Snapshot(version: 1, at: 1, groups: [], rows: rows.filter { $0.id != "X2" },
                                chart: nil, note: nil)
        let item = try #require(route.position("X0", in: snapshot))
        #expect(item.title == "Depot" && item.total == 3 && item.index == 1)
        #expect(item.previous?.id == "X3" && item.next?.id == "X1")
        #expect(route.position("X2", in: snapshot) == nil)
        #expect(route.position("X4", in: snapshot) == nil)
        #expect(route.position("X1", in: snapshot)?.next == nil)
    }

    @Test func gridIsOneBoundedReadWithNoFormulaRewriting() throws {
        let ids = ["=A+B/C", "D E", "F&Q", "=G#1", "T,1", "Ä"]
        let page = GridRequest(symbols: ids, interval: .day)
        let req = try MacClient.request(host: host, grid: page)
        #expect(req.httpMethod == "GET" && req.url?.port == 8443)
        let url = try #require(req.url)
        #expect(url.query?.contains("%2B") == true && url.query?.contains("interval=1d") == true)
        let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        let raw = try #require(query?.first { $0.name == "grid" }?.value)
        #expect(try JSONDecoder().decode([String].self, from: Data(raw.utf8)) == ids)
        #expect(throws: ConnectionError.invalidData) {
            _ = try MacClient.request(host: self.host, compact: true, grid: page)
        }
        for invalid in [[], ["A", "A"], [""], [String(repeating: "A", count: 129)], quotes(17).map(\.id)] {
            #expect(throws: ConnectionError.invalidData) {
                _ = try MacClient.request(host: self.host, grid: GridRequest(symbols: invalid, interval: .five))
            }
        }
    }

    @Test func onlyAcceptsVisibleTilesInTheChosenInterval() throws {
        let rows = quotes(17)
        let request = GridRequest(symbols: rows.prefix(16).map(\.id), interval: .hour)
        var snapshot = Snapshot(version: 1, at: 9, groups: [], rows: rows, chart: nil, note: nil)
        #expect(try snapshot.checked(for: nil).grid == nil)
        snapshot.grid = request.symbols.map { tile($0) }
        #expect(try snapshot.checked(for: nil, grid: request).grid?.count == 16)
        #expect(throws: ConnectionError.invalidData) { _ = try snapshot.checked(for: nil) }
        for bad in [[tile("X16")], [tile("X0"), tile("X0")], [tile("X0", interval: .five)],
                    [tile("X0", count: 57)], [tile("Wrong")]] {
            snapshot.grid = bad
            #expect(throws: ConnectionError.invalidData) { _ = try snapshot.checked(for: nil, grid: request) }
        }
        snapshot.grid = [tile("X1", count: 0)]
        #expect(try snapshot.checked(for: nil, grid: request).grid?.count == 1)
    }
}
