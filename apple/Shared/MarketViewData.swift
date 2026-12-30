import Foundation

/// Marktbewegungen werden je Instrument gezeigt. Keine Gewichtung mit
/// Depotbeständen, kein Mittelwert über ungleiche Wertpapiere.
enum ReturnPeriod: Int, Hashable, CaseIterable, Sendable {
    case day, week, month, year, high

    var title: String {
        switch self {
        case .day: "Tag"
        case .week: "Woche"
        case .month: "Monat"
        case .year: "Jahr"
        case .high: "52W-Hoch"
        }
    }

    /// Farbintensität der Kacheln. Sie ändert keine Zahlenwerte.
    var saturationAt: Double {
        switch self {
        case .day: 3
        case .week: 7
        case .month: 14
        case .year: 35
        case .high: 20
        }
    }

    func value(for quote: Quote) -> Double? {
        guard !quote.stale, !quote.delayed else { return nil }
        if self == .day {
            // Der Mac liefert bei manchen Formeln absolute Änderungen.
            // Diese lassen sich nicht mit Prozentwerten vergleichen.
            guard quote.change.hasSuffix("%"),
                  let change = Double(quote.change.dropLast().replacingOccurrences(of: ",", with: ".")),
                  change.isFinite else { return nil }
            return change
        }
        let index = rawValue - 1
        guard quote.performance.indices.contains(index),
              let value = quote.performance[index], value.isFinite else { return nil }
        return value
    }

    static func percent(_ value: Double) -> String {
        abs(value) < 0.005 ? "0.00%" : String(format: "%+.2f%%", value)
    }
}

enum WatchScope: Hashable, Sendable {
    case all
    case favorites
    case group(String)

    var title: String {
        switch self {
        case .all: "Alle"
        case .favorites: "Favoriten"
        case let .group(name): name
        }
    }

    var group: String? {
        if case let .group(name) = self { return name }
        return nil
    }
}

enum WatchOrder: String, CaseIterable, Sendable {
    case original, name, strongest, weakest

    var title: String {
        switch self {
        case .original: "Wie am Mac"
        case .name: "Symbol A–Z"
        case .strongest: "Größter Anstieg"
        case .weakest: "Größter Rückgang"
        }
    }

    func sorted(_ rows: [Quote], by period: ReturnPeriod = .day) -> [Quote] {
        switch self {
        case .original: return rows
        case .name: return rows.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        case .strongest, .weakest:
            // Fehlen Daten, bleiben die betreffenden Titel stabil am Ende.
            return rows.map { ($0, period.value(for: $0)) }.sorted { a, b in
                guard let lhs = a.1 else { return false }
                guard let rhs = b.1 else { return true }
                return self == .strongest ? lhs > rhs : lhs < rhs
            }.map(\.0)
        }
    }
}

extension Snapshot {
    func browse(scope: WatchScope, favorites: Set<String>, order: WatchOrder = .original,
                period: ReturnPeriod = .day) -> [QuoteSection] {
        if scope == .favorites {
            let quotes = rows.filter { favorites.contains($0.id) }
            return quotes.isEmpty ? [] : [QuoteSection(title: "", rows: order.sorted(quotes, by: period))]
        }
        if let name = scope.group, !groups.contains(where: { $0.title == name }) { return [] }
        return sections(group: scope.group).map {
            QuoteSection(title: $0.title, rows: order.sorted($0.rows, by: period))
        }
    }
}

struct MarketBreadth: Equatable, Sendable {
    var up = 0
    var unchanged = 0
    var down = 0
    var unavailable = 0
    var total: Int { up + unchanged + down + unavailable }
    var comparable: Int { up + unchanged + down }

    init(_ rows: [Quote], period: ReturnPeriod) {
        for quote in rows {
            guard let change = period.value(for: quote) else {
                unavailable += 1
                continue
            }
            if abs(change) < 0.005 { unchanged += 1 }
            else if change > 0 { up += 1 }
            else { down += 1 }
        }
    }
}
