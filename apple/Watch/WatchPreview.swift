#if DEBUG && targetEnvironment(simulator)
import Foundation

/// Lokale Vorschau auf einem Watch-Simulator ohne gekoppeltes iPhone.
enum WatchPreview {
    static let enabled = has("-LocalWatchTest")
    /// Zeigt die Ansichten wie bei gesenktem Handgelenk.
    static let lowered = has("-PreviewWristDown")

    static func has(_ argument: String) -> Bool { CommandLine.arguments.contains(argument) }

    /// Lange Namen und fünfstellige Kurse für die kleinste Watch.
    private static let long = ["ALFA": "SPX 6900P 18.12.27", "GAMMA": "(AAPL+MSFT)/2", "BETA": "ESZ6"]

    static func snapshot(for selection: Selection?) -> Snapshot {
        let now = Int64(Date.now.timeIntervalSince1970) - (has("-PreviewSaved") ? 4200 : 0)
        let base = has("-PreviewLong") ? 12345.75 : 92
        let names = ["ALFA", "GAMMA", "BETA", "DELTA", "EPSILON", "ZETA"]
        let interval = selection?.interval ?? .five
        let seconds: Int64 = switch interval {
        case .minute: 60
        case .five: 300
        case .fifteen: 900
        case .thirty: 1800
        case .hour: 3600
        case .fourHours: 14400
        case .day: 86400
        case .week: 604800
        }
        let data = names.indices.map { n -> [Candle] in
            var previous = base + 0.15 + Double(n) * 28
            return (0..<56).map { index in
                let i = Double(index)
                let delta = i * 0.11 + 0.85 * sin(i * 0.46) + 0.47 * cos(i * 2.6)
                let close = base + Double(n) * 28 + (n.isMultiple(of: 2) ? delta : -delta)
                let price = (close * 100).rounded() / 100
                defer { previous = price }
                return Candle(time: now - Int64(55 - index) * seconds, open: previous,
                              high: max(previous, price) + 0.25, low: min(previous, price) - 0.32,
                              close: price, volume: (420 + 280 * sin(i * 0.7)).rounded())
            }
        }
        let rows = names.enumerated().map { n, name in
            // ALFA hat einen Vorbörsenkurs, der nicht in den Kerzen steht.
            Quote(id: name, name: has("-PreviewLong") ? long[name] ?? name : name,
                  price: PriceFormat(tick: 0.01).text((data[n].last?.close ?? 0) + (n == 0 ? 1.5 : 0)),
                  change: n == 4 ? "verz." : n.isMultiple(of: 2) ? "+1.25%" : "-0.81%",
                  stale: n == 5, spark: [], performance: [], open: n == 0 ? [.five] : [])
        }
        let chart = selection.map {
            Series(id: $0.symbol, name: $0.symbol, interval: $0.interval, tick: 0.01, zone: "Europe/Berlin",
                   status: "live", extended: false, continuous: false, weekendFrom: nil,
                   bars: data[names.firstIndex(of: $0.symbol) ?? 0], studies: [])
        }
        return Snapshot(version: 1, at: now,
                        groups: [Group(title: "Depot", symbols: ["ALFA", "GAMMA"]),
                                 Group(title: "Am Mac geöffnet", symbols: ["ALFA"]),
                                 Group(title: "Weitere", symbols: Array(names.suffix(4)))],
                        rows: rows, chart: chart, note: nil, watchFavorites: ["ALFA", "BETA"])
    }
}
#endif
