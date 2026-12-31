import Foundation
import Testing
@testable import KerzenCore

/// Der Mac startet ohne TWS: Das Depot ist freigegeben, aber noch unbekannt.
struct DepotTests {
    private let source = UUID()
    private let held = Selection(symbol: "depot:1", interval: .five)

    private func quote(_ id: String) -> Quote {
        Quote(id: id, name: id, price: "10.00", change: "+1.00%", stale: false, spark: [], performance: [], open: [])
    }

    private func chart(_ id: String) -> Series {
        Series(id: id, name: id, interval: .five, tick: 0.01, zone: "UTC", status: "live", extended: false,
               continuous: false, weekendFrom: nil,
               bars: [Candle(time: 60, open: 10, high: 12, low: 9, close: 11, volume: 1)], studies: [])
    }

    /// Antwort des Macs, `rows` ohne die ausstehenden Depotwerte.
    private func answer(depot: [String], device: DeviceInfo?, note: String? = nil, at: Int64 = 100) -> Snapshot {
        Snapshot(version: 1, at: at,
                 groups: (depot.isEmpty ? [] : [Group(title: "Depot", symbols: depot)])
                    + [Group(title: "Eigene", symbols: ["ALFA"])],
                 rows: (depot + ["ALFA"]).map(quote), chart: nil, note: note, device: device)
    }

    private var pending: DeviceInfo { DeviceInfo(number: 1, depot: true, depotPending: true) }

    @Test func theFieldIsOptionalInBothDirections() throws {
        func device(_ json: String) throws -> DeviceInfo {
            try JSONDecoder().decode(DeviceInfo.self, from: Data(json.utf8))
        }
        #expect(try device(#"{"number":1,"depot":true}"#).depotPending == nil)
        #expect(try device(#"{"number":1,"depot":true,"depotPending":true}"#).depotPending == true)
        let old = String(decoding: try JSONEncoder().encode(DeviceInfo(number: 1, depot: true)), as: UTF8.self)
        #expect(!old.contains("depotPending"))
    }

    @Test func aMissingDepotKeepsGroupSelectionAndSavedCharts() throws {
        let waiting = try answer(depot: [], device: pending, note: "Symbol am Mac nicht mehr verfügbar.")
            .checked(for: held)
        #expect(waiting.depotPending && waiting.keeps(held.symbol))
        #expect(waiting.groups.map(\.title) == ["Depot", "Eigene"])
        #expect(waiting.note == Snapshot.depotWaits)
        #expect(waiting.browse(scope: .group("Depot"), favorites: []).isEmpty)
        #expect(waiting.browse(scope: .all, favorites: []).flatMap(\.rows).map(\.id) == ["ALFA"])

        var history = ChartHistory([SavedChart(at: 90, series: chart(held.symbol))])
        let removed = history.retain(in: waiting)
        #expect(!removed && history.chart(for: held)?.at == 90)
        #expect(SavedChart.latest(in: waiting, previous: history.entries.first)?.id == held)

        // Meldet der Mac schon einen Teil und wartet noch auf den Rest, gilt dasselbe.
        let partial = try answer(depot: ["depot:2"], device: pending).checked(for: held)
        let removedEarly = history.retain(in: partial)
        #expect(partial.keeps(held.symbol) && partial.depotSymbols == ["depot:2"] && !removedEarly)

        // Mit den Positionen geht es ohne Zutun weiter.
        let back = try answer(depot: [held.symbol], device: DeviceInfo(number: 1, depot: true)).checked(for: held)
        let removedOnReturn = history.retain(in: back)
        #expect(!back.depotPending && back.note == nil && !removedOnReturn)
        #expect(back.groups.map(\.title) == waiting.groups.map(\.title))
    }

    @Test func revokedOrSoldHoldingsAreStillRemovedAtOnce() throws {
        // Ein Entzug gilt auch dann, wenn der Mac das Feld dabei noch mitschickte.
        for device in [DeviceInfo(number: 1, depot: false), DeviceInfo(number: 1, depot: true),
                       DeviceInfo(number: 1, depot: false, depotPending: true), nil] {
            let value = try answer(depot: [], device: device).checked(for: held)
            var history = ChartHistory([SavedChart(at: 90, series: chart(held.symbol))])
            let removed = history.retain(in: value)
            #expect(removed && history.entries.isEmpty)
            #expect(!value.keeps(held.symbol) && value.groups.map(\.title) == ["Eigene"])
            #expect(SavedChart.latest(in: value, previous: SavedChart(at: 90, series: chart(held.symbol))) == nil)
        }
    }

    @Test func emptyViewsNameTheReason() throws {
        let waiting = try answer(depot: [], device: pending).checked(for: nil)
        #expect(waiting.note == nil)
        #expect(waiting.awaitsDepot(.group("Depot"), favorites: []))
        #expect(waiting.awaitsDepot(.favorites, favorites: [held.symbol]))
        #expect(!waiting.awaitsDepot(.favorites, favorites: []))
        #expect(!waiting.awaitsDepot(.group("Eigene"), favorites: []) && !waiting.awaitsDepot(.all, favorites: []))
        let known = try answer(depot: [], device: DeviceInfo(number: 1, depot: true)).checked(for: nil)
        #expect(!known.awaitsDepot(.group("Depot"), favorites: []))
        let nothing = Snapshot(version: 1, at: 1, groups: [], rows: [], chart: nil, note: nil, device: pending)
        #expect(try nothing.checked(for: nil).note == Snapshot.depotWaits)
    }

    @Test func theWatchLearnsItFromEveryPacket() throws {
        let waiting = try answer(depot: [], device: pending).checked(for: nil)
        for sent in [waiting, waiting.compactList()] {
            let data = WatchPacket(source: source, snapshot: sent).encoded()
            let (_, value) = try JSONDecoder().decode(WatchPacket.self, from: data).checked(for: held)
            #expect(value.depotPending && value.note == Snapshot.depotWaits)
            #expect(value.groups.map(\.title) == ["Depot", "Eigene"])
        }
        // Ein Teil des Depots ist schon da, der gewählte Titel noch nicht.
        let partly = try answer(depot: ["depot:erste"], device: pending).checked(for: held).compactList()
        #expect(partly.device == nil && partly.keeps(held.symbol))
        #expect(SavedChart.latest(in: partly, previous: SavedChart(at: 90, series: chart(held.symbol))) != nil)
        #expect(try !answer(depot: ["depot:erste"], device: DeviceInfo(number: 1, depot: true)).compactList().depotPending)
        let rows = (0..<500).map { quote("X\($0)" + String(repeating: "A", count: 100)) }
        let long = try Snapshot(version: 1, at: 1, groups: [Group(title: "Weit hinten", symbols: [rows[499].id])],
                                rows: rows, chart: nil, note: nil, device: pending).checked(for: nil)
        for sent in [long, long.compactList()] {
            let data = WatchPacket(source: source, snapshot: sent).encoded()
            let (_, short) = try JSONDecoder().decode(WatchPacket.self, from: data).checked(for: nil)
            #expect(short.rows.count < rows.count && short.depotPending)
            #expect(short.groups.map(\.title) == ["Depot"])
        }
    }

    @Test func theChartSurvivesARestartOfTheAppToo() async throws {
        let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let cache = SnapshotCache(folder: folder)
        let waiting = try answer(depot: [], device: pending).checked(for: held)
        let previous = SavedChart(at: 90, series: chart(held.symbol))
        await cache.save(waiting, source: source, previous: previous)
        #expect(await cache.read(source: source)?.lastChart?.id == held)
        await cache.save(waiting.withoutChart, source: source, previous: previous)
        #expect(await cache.read(source: source)?.snapshot.depotPending == true)
        await cache.save(try answer(depot: [], device: DeviceInfo(number: 1, depot: false)).checked(for: nil),
                         source: source, previous: previous)
        #expect(await cache.read(source: source)?.lastChart == nil)
    }

    @Test func theTelevisionReturnsToItsDepotPage() throws {
        let depot = (0..<12).map { "depot:\($0)" }
        let full = answer(depot: depot, device: DeviceInfo(number: 1, depot: true))
        var list = full
        list.grid = []
        let layout = TVLayout(size: .three, pageIndex: 1, scope: .group("Depot"))
        #expect(layout.page(in: list, favorites: [])?.rows.count == 3)
        var waiting = try answer(depot: [], device: pending).checked(for: nil)
        waiting.grid = []
        #expect(layout.page(in: waiting, favorites: [])?.rows.isEmpty == true)
        #expect(layout.request(in: waiting, favorites: [], interval: .five) == nil)
        #expect(layout.request(in: list, favorites: [], interval: .five)?.symbols == Array(depot.suffix(3)))
    }

    @Test func chartsAreSavedOnChangeAndOtherwiseEveryFiveMinutes() {
        let start = Date(timeIntervalSince1970: 1_000_000)
        #expect(SavePlan.due(held, saved: held, at: nil, now: start))
        #expect(!SavePlan.due(held, saved: held, at: start, now: start.addingTimeInterval(299)))
        #expect(SavePlan.due(held, saved: held, at: start, now: start.addingTimeInterval(300)))
        #expect(SavePlan.due(held, saved: held, at: start, now: start.addingTimeInterval(-3600)))
        let hour = Selection(symbol: held.symbol, interval: .hour)
        #expect(SavePlan.due(hour, saved: held, at: start, now: start))
        #expect(SavePlan.due(nil, saved: held, at: start, now: start))
        #expect(!SavePlan.due(nil, saved: nil, at: start, now: start.addingTimeInterval(20)))
    }
}
