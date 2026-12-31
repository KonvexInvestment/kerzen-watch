import Foundation
import Testing
@testable import KerzenCore

struct WatchPrivacyTests {
    @Test func onlyWhatRevealsTheDepotIsHiddenOnALoweredWrist() {
        let rows = ["ALFA", "BETA", "GAMMA"].map {
            Quote(id: $0, name: $0, price: "100", change: "+1.25%", stale: false, spark: [], performance: [], open: [])
        }
        let depot = Group(title: "Depot", symbols: ["ALFA", "BETA"])
        let others = [Group(title: "Am Mac geöffnet", symbols: ["ALFA", "GAMMA"]),
                      Group(title: "Technik", symbols: ["BETA", "GAMMA"])]
        let shared = Snapshot(version: 1, at: 1, groups: [depot] + others, rows: rows, chart: nil, note: nil)
        func hidden(_ scope: WatchScope) -> [String] {
            rows.map(\.id).filter { shared.revealsDepot($0, in: scope) }
        }
        #expect(hidden(.all) == ["ALFA", "BETA"])
        #expect(hidden(.group("Depot")) == rows.map(\.id))
        // BETA steht auch in einer eigenen Gruppe, ALFA nur im Depot.
        #expect(hidden(.group("Technik")) == ["ALFA"])
        #expect(hidden(.favorites) == ["ALFA"])
        #expect(!shared.revealsDepot(nil, in: .all))

        let without = Snapshot(version: 1, at: 1, groups: others, rows: rows, chart: nil, note: nil)
        #expect(!without.revealsDepot("ALFA", in: .all))

        // Nach einem Neustart des Macs fehlen Depotwerte noch in der Liste.
        let waiting = Snapshot(version: 1, at: 1, groups: [Group(title: "Depot", symbols: [])] + others,
                               rows: [rows[1], rows[2]], chart: nil, note: nil)
        #expect(waiting.revealsDepot("ALFA", in: .favorites))
        #expect(!waiting.revealsDepot("GAMMA", in: .all))
        // BETA ist über „Technik“ schon da, der Chart stammt trotzdem aus dem Depot.
        #expect(waiting.revealsDepot("BETA", in: .group("Depot")) && !waiting.revealsDepot("BETA", in: .group("Technik")))
    }
}
