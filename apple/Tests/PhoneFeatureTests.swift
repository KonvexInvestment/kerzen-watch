import Foundation
import Testing
@testable import KerzenCore

struct PhoneFeatureTests {
    private func quote(_ id: String, _ change: String, stale: Bool = false,
                       performance: [Double?] = []) -> Quote {
        Quote(id: id, name: id, price: "100", change: change, stale: stale, spark: [],
              performance: performance, open: [])
    }

    private func chart(_ symbol: String, interval: Interval = .five, at: Int64 = 10) -> SavedChart {
        let bars = (0..<80).map { i in
            Candle(time: Int64(i), open: 100, high: 180, low: 98, close: 100 + Double(i), volume: 0)
        }
        let series = Series(id: symbol, name: symbol, interval: interval, tick: 0.01,
                            zone: "UTC", status: "live", extended: false, continuous: false,
                            weekendFrom: nil, bars: bars, studies: [])
        return SavedChart(at: at, series: series)
    }

    @Test func remoteInspectionStepsAcrossTheWindowAndStopsAtTheEnds() {
        let bars = chart("Test").series.bars
        var window = ChartWindow(count: 12)
        window.stepInspection(by: -1, in: bars)
        #expect(window.inspection == 78 && window.through == nil)
        window.stepInspection(by: -15, in: bars)
        #expect(window.inspection == 63 && window.range(in: bars).lowerBound == 63)
        window.stepInspection(by: .min, in: bars)
        #expect(window.inspection == 0 && window.range(in: bars) == 0..<12)
        window.stepInspection(by: .max, in: bars)
        #expect(window.inspection == 79 && window.through == nil)
        window.stepInspection(by: 1, in: [])
        #expect(window.inspection == 79)
    }

    @Test func symbolsSearchPrefersExactMatchThenPrefixAndKeepsMacOrder() {
        let rows = ["EPSILON","PSIX","PSI","PSIA","BETA"].map { quote($0, "+2.3%") }
        let source = Snapshot(version: 1, at: 1, groups: [], rows: rows, chart: nil, note: nil)
        #expect(source.matchingSymbols("  psi ").map(\.name) == ["PSI","PSIX","PSIA","EPSILON"])
        #expect(source.matchingSymbols("").map(\.name) == rows.map(\.name))
        #expect(source.matchingSymbols("xzy").isEmpty)
    }

    @Test func deviceAccessIsOptionalAndDoesNotTravelInWatchContext() throws {
        var list = Snapshot(version: 1, at: 1, groups: [], rows: [quote("Test","+2.3%")], chart: nil, note: nil)
        #expect(try list.checked(for: nil).device == nil)
        list.device = DeviceInfo(number: 2, depot: true)
        #expect(try list.checked(for: nil).withoutChart.device?.number == 2)
        #expect(list.compactList().device == nil)
        list.device = DeviceInfo(number: 0, depot: true)
        #expect(throws: ConnectionError.invalidData) { _ = try list.checked(for: nil) }
    }

    @Test func breadthSeparatesStaleMissingAndNonPercentageQuotes() {
        let rows = [quote("A", "+3.22%", performance: [4, nil, -0.003, -3]),
                    quote("B", "-4,90%"), quote("C", "0.00%"), quote("D", "+12.00"),
                    quote("E", "verz.", performance: [9]), quote("F", "+4%", stale: true),
                    quote("G", "nan%"), quote("H", "")]
        let day = MarketBreadth(rows, period: .day)
        #expect(day.total == 8)
        #expect(day.up == 1 && day.down == 1 && day.unchanged == 1 && day.unavailable == 5)
        #expect(MarketBreadth(rows, period: .week).comparable == 1)
        #expect(MarketBreadth(rows, period: .year).unchanged == 1)
        #expect(ReturnPeriod.high.value(for: rows[0]) == -3)
        #expect(ReturnPeriod.percent(-0.003) == "0.00%")
        #expect(ReturnPeriod.percent(1.234) == "+1.23%")
        #expect(WatchOrder.weakest.sorted(rows).map(\.name) == ["B","C","A","D","E","F","G","H"])
        #expect(WatchOrder.strongest.sorted(rows).map(\.name) == ["A","C","B","D","E","F","G","H"])
    }

    @Test func deviceSortingDoesNotHideTheDepotOrDuplicateFavorites() {
        let rows = [quote("A","-2%"), quote("B","+1%"), quote("C","+12%"), quote("D","-3%")]
        let s = Snapshot(version: 1, at: 1, groups: [
            Group(title: "Depot", symbols: ["A","B"]),
            Group(title: "Gruppe", symbols: ["A","C"])
        ], rows: rows, chart: nil, note: nil)
        let stars: Set<String> = ["B","D","Removed"]
        let sections = s.browse(scope: .all, favorites: stars, order: .strongest)
        #expect(sections.map(\.title) == ["Depot","Watchlist"])
        #expect(sections.flatMap(\.rows).map(\.id) == ["B","A","C","D"])
        #expect(s.browse(scope: .favorites, favorites: stars).flatMap(\.rows).map(\.id) == ["B","D"])
        #expect(s.browse(scope: .group("Gruppe"), favorites: stars).flatMap(\.rows).map(\.id) == ["A","C"])
        #expect(s.browse(scope: .group("Entfernt"), favorites: stars).isEmpty)
    }

    @Test func recentChartsKeepIntervalsSeparateAndEvictOldData() {
        var history = ChartHistory()
        for i in 0..<18 { history.record(chart("S\(i)")) }
        #expect(history.entries.count == 12)
        #expect(history.entries.last?.id.symbol == "S6")
        history.record(chart("S8", interval: .hour))
        history.record(chart("S8", at: 32))
        #expect(history.latest(symbol: "S8")?.at == 32)
        #expect(history.entries.filter { $0.id.symbol == "S8" }.count == 2)
        let removed = history.retain(["S8"])
        let removedAgain = history.retain(["S8"])
        #expect(removed && !removedAgain)
        #expect(history.entries.count == 2)
        history.remove(Selection(symbol: "S8", interval: .five))
        #expect(history.latest(symbol: "S8")?.id.interval == .hour)
        let cleared = history.retain([])
        #expect(cleared && history.entries.isEmpty)
    }

    @Test func localLibraryIsPairingBoundAndErasable() async throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let library = DeviceLibrary(support: root.appending(path: "app"), cache: root.appending(path: "cache"))
        let source = UUID()
        let favorites: Set<String> = ["ALFA","BETA"]
        let history = ChartHistory([chart("ALFA"),chart("ALFA"),chart("BETA")])
        try await library.save(favorites, source: source)
        try await library.save(history, source: source)
        #expect(await library.loadFavorites(source: source) == favorites)
        #expect(await library.loadHistory(source: source)?.entries.map(\.id.symbol) == ["ALFA","BETA"])
        #expect(await library.loadFavorites(source: UUID()) == [])
        #expect(await library.loadHistory(source: UUID())?.entries.isEmpty == true)
        try await library.save(ChartHistory(), source: source)
        #expect(await library.loadFavorites(source: source) == favorites)
        #expect(await library.loadHistory(source: source)?.entries.isEmpty == true)
        try await library.clear()
        #expect(await library.loadFavorites(source: source) == [])
    }

    @Test func indicatorsAlignWithTheMacAndNeverDuplicateStudies() throws {
        let values = [10.0,12,11,15,14]
        #expect(LocalStudy.sma(values, length: 3) == [nil,nil,11,38.0/3,40.0/3])
        #expect(LocalStudy.ema(values, length: 3) == [nil,nil,11,13,13.5])
        let rsi = LocalStudy.rsi(values, length: 3)
        #expect(rsi.prefix(3).allSatisfy { $0 == nil })
        let initial = try #require(rsi[3])
        let next = try #require(rsi[4])
        #expect(abs(initial - 600.0/7) < 0.00001)
        #expect(abs(next - 1200.0/17) < 0.00001)
        #expect(LocalStudy.rsi([1,1,1], length: 2) == [nil,nil,100])
        #expect(LocalStudy.rsi([3,2,1], length: 2) == [nil,nil,0])
        let s = chart("TEST").series.displaying(mac: false, local: [.ema20])
        let derived = s.displaying(mac: true, local: LocalStudy.allCases)
        #expect(derived.studies.map(\.label) == ["EMA 20","SMA 50","RSI 14"])
        #expect(derived.studies.allSatisfy { $0.lines.first?.count == s.bars.count })
        #expect(s.displaying(mac: false, local: []).studies.isEmpty)
    }

    @Test func zoomAroundTouchPreservesPivotAndBounds() {
        let bars = chart("TEST").series.bars
        var viewport = ChartWindow(count: 40)
        #expect(viewport.range(in: bars) == 40..<80)
        viewport.zoom(to: 20, anchor: 0.25, in: bars)
        #expect(viewport.range(in: bars) == 45..<65)
        viewport.zoom(to: 40, anchor: 0.25, in: bars)
        #expect(viewport.through == nil)
        viewport.zoom(to: 100, anchor: -1, in: bars)
        #expect(viewport.range(in: bars) == 0..<80)
        viewport.zoom(to: 2, anchor: 1, in: bars)
        #expect(viewport.range(in: bars) == 68..<80)
        viewport.zoom(to: 5, anchor: 0.5, in: [])
        #expect(viewport.through == nil)
    }
}
