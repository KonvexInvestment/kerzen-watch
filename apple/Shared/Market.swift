import Foundation

enum Interval: String, Codable, Hashable, CaseIterable, Sendable {
    case minute = "1m", five = "5m", fifteen = "15m", thirty = "30m"
    case hour = "1h", fourHours = "4h", day = "1d", week = "1w"

    var dated: Bool { self == .day || self == .week }
    var title: String { dated ? rawValue.uppercased() : rawValue }
}

struct Selection: Hashable, Codable, Sendable {
    let symbol: String
    var interval: Interval
}

struct Candle: Codable, Sendable, Equatable {
    let time: Int64
    let open, high, low, close, volume: Double
    var date: Date { Date(timeIntervalSince1970: Double(time)) }
    var rising: Bool { close >= open }

    var valid: Bool {
        low <= min(open, close) && high >= max(open, close) && volume >= 0
            && [open, high, low, close, volume].allSatisfy { $0.isFinite }
    }
}

struct Study: Codable, Sendable {
    let label: String
    let overlay: Bool
    let lines: [[Double?]]
}

struct Series: Codable, Sendable {
    let id, name: String
    let interval: Interval
    let tick: Double
    let zone, status: String
    let extended, continuous: Bool
    let weekendFrom: Int64?
    let bars: [Candle]
    let studies: [Study]

    var selection: Selection { Selection(symbol: id, interval: interval) }
    var clock: TimeZone { TimeZone(identifier: zone) ?? .gmt }
    var prices: PriceFormat { PriceFormat(tick: tick) }
    var title: String {
        [name, continuous ? "fortl." : nil, extended ? "ETH" : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }

    var valid: Bool {
        tick.isFinite && tick > 0 && bars.count <= 360 && bars.allSatisfy(\.valid)
            && zip(bars, bars.dropFirst()).allSatisfy { $0.time < $1.time }
            && studies.count <= 8 && studies.allSatisfy { study in
                study.lines.count <= 5 && study.lines.allSatisfy { $0.count == bars.count }
            }
    }

    func timestamp(_ bar: Candle, axis: Bool = false, multiDay: Bool = false) -> String {
        var style = Date.FormatStyle(date: .omitted, time: .omitted, locale: Locale(identifier: "de_DE"),
                                     calendar: Calendar(identifier: .gregorian), timeZone: clock)
        if interval.dated || !axis || multiDay { style = style.day(.twoDigits).month(.twoDigits) }
        if interval.dated { style = style.year(.twoDigits) }
        else { style = style.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits) }
        return bar.date.formatted(style)
    }
}

struct Quote: Identifiable, Codable, Sendable {
    let id, name, price, change: String
    let stale: Bool
    let spark: [Double]
    /// Prozent gegenüber einer Woche, einem Monat, einem Jahr und dem 52-Wochen-Hoch.
    let performance: [Double?]
    let open: [Interval]

    var initial: Selection { Selection(symbol: id, interval: open.first ?? .five) }
    var delayed: Bool { change == "verz." }
    var weekend: Bool { price.hasPrefix("~") }
    var priceText: String { price == "..." ? "…" : price }
    /// Der Mac schickt hier auch „...“, „kein Abo“ oder „n. def.“.
    var hasPrice: Bool { price.contains(where: \.isNumber) }

    func compact() -> Quote {
        Quote(id: id, name: name, price: price, change: change, stale: stale, spark: [],
              performance: [], open: open)
    }
}

struct Group: Codable, Sendable {
    let title: String
    let symbols: [String]
}

struct QuoteSection: Identifiable, Sendable {
    let title: String
    let rows: [Quote]
    var id: String { title }
}

/// Die Nummer steht nur für den Platz in der Mac-Geräteliste.
/// Sie enthält keinen Schlüssel und erteilt selbst keinerlei Rechte.
struct DeviceInfo: Codable, Sendable {
    let number: Int
    let depot: Bool
    /// Der Mac hat das Depot seit seinem Start noch nicht vollständig geladen.
    /// Ältere Macs lassen das Feld aus.
    var depotPending: Bool? = nil

    var title: String { "Gerät \(number) · Depot \(depot ? "freigegeben" : "aus")" }
}

struct Snapshot: Codable, Sendable {
    let version: Int
    let at: Int64
    var groups: [Group]
    let rows: [Quote]
    let chart: Series?
    var note: String?
    // Ältere Macs lassen das Feld aus. Ein leeres Array kündigt Raster-Unterstützung an.
    var grid: [Series]? = nil
    // Nur in der kompakten Übertragung vom iPhone zur gekoppelten Watch.
    // nil lässt ältere iPhones und vorübergehend gesperrte Daten erkennen.
    var watchFavorites: [String]? = nil
    /// Ebenso, weil die Uhr dabei keine Geräteangaben bekommt.
    var watchDepotPending: Bool? = nil
    var device: DeviceInfo? = nil

    var date: Date { Date(timeIntervalSince1970: Double(at)) }

    func quote(for id: String?) -> Quote? {
        rows.first { $0.id == id }
    }

    var depotSymbols: [String] {
        groups.first(where: { $0.title == "Depot" })?.symbols ?? []
    }

    /// Das Depot ist freigegeben, aber der Mac wartet noch auf die TWS. Der Mac
    /// lässt leere Gruppen weg; ein leeres „Depot“ setzt nur `checked` ein. So
    /// behalten alle Ansichten die gewählte Gruppe.
    var depotPending: Bool {
        device?.depot == true && device?.depotPending == true || watchDepotPending == true
            || groups.contains { $0.title == "Depot" && $0.symbols.isEmpty }
    }

    /// Ob Auswahl und Gespeichertes zu einem Symbol bleiben dürfen. Solange
    /// das Depot aussteht, belegt eine fehlende Zeile keinen Entzug.
    func keeps(_ symbol: String) -> Bool {
        depotPending || quote(for: symbol) != nil
    }

    /// Ist die Ansicht nur leer, weil das Depot aussteht?
    func awaitsDepot(_ scope: WatchScope, favorites: Set<String>) -> Bool {
        guard depotPending else { return false }
        if scope == .favorites { return favorites.contains { quote(for: $0) == nil } }
        return scope.group == "Depot"
    }

    static let depotWaits = "Depot wartet auf die TWS"
    static let depotHint = "Sobald die TWS am Mac verbunden ist, erscheinen deine Depotwerte hier von selbst."

    /// Depot zuerst, übrige Titel in der gewohnten Reihenfolge. In einer
    /// ausgewählten eigenen Gruppe bleiben auch deren Depotwerte sichtbar.
    func sections(group title: String? = nil, search: String = "") -> [QuoteSection] {
        let index = title.flatMap { name in groups.firstIndex { $0.title == name } }
        let quotes = visible(group: index, search: search)
        guard !quotes.isEmpty else { return [] }
        let depot = Set(depotSymbols)
        if index != nil || depot.isEmpty {
            return [QuoteSection(title: "", rows: quotes)]
        }
        let held = quotes.filter { depot.contains($0.id) }
        let rest = quotes.filter { !depot.contains($0.id) }
        return [QuoteSection(title: "Depot", rows: held), QuoteSection(title: "Watchlist", rows: rest)]
            .filter { !$0.rows.isEmpty }
    }

    var withoutChart: Snapshot {
        Snapshot(version: version, at: at, groups: groups, rows: rows, chart: nil, note: nil, grid: grid.map { _ in [] }, device: device)
    }

    func compactList() -> Snapshot {
        Snapshot(version: version, at: at, groups: groups, rows: rows.map { $0.compact() },
                 chart: nil, note: nil, watchDepotPending: depotPending ? true : nil)
    }

    /// Falls iOS bei gesperrtem Telefon die Sterne nicht lesen konnte,
    /// dürfen nur noch vorhandene IDs derselben Kopplung übernommen werden.
    func retainingFavorites(from previous: Snapshot?) -> Snapshot {
        guard watchFavorites == nil, let saved = previous?.watchFavorites else { return self }
        var copy = self
        let available = Set(rows.map(\.id))
        copy.watchFavorites = saved.filter { available.contains($0) }
        return copy
    }

    func checked(for selection: Selection?, grid request: GridRequest? = nil) throws -> Snapshot {
        if let request {
            guard selection == nil, chart == nil, let grid, request.accepts(grid, in: self) else {
                throw ConnectionError.invalidData
            }
        } else if grid?.isEmpty == false {
            throw ConnectionError.invalidData
        }
        if let device, !(1...16).contains(device.number) { throw ConnectionError.invalidData }
        if let watchFavorites {
            guard watchFavorites.count <= rows.count, Set(watchFavorites).isSubset(of: Set(rows.map(\.id))) else {
                throw ConnectionError.invalidData
            }
        }
        guard version == 1, groups.count <= 14, rows.count <= 1024,
              rows.allSatisfy({ !$0.id.isEmpty && $0.id.utf8.count <= 128 && $0.spark.count <= 36 }),
              Set(rows.map(\.id)).count == rows.count,
              chart.map({ $0.valid && $0.selection == selection && quote(for: $0.id) != nil }) ?? true
        else { throw ConnectionError.invalidData }
        return waitingForDepot(selection)
    }

    private func waitingForDepot(_ selection: Selection?) -> Snapshot {
        guard depotPending else { return self }
        var copy = self
        if !groups.contains(where: { $0.title == "Depot" }) {
            copy.groups.insert(Group(title: "Depot", symbols: []), at: 0)
        }
        // Der Mac meldet den Titel sonst als nicht mehr verfügbar.
        if selection.map({ quote(for: $0.symbol) == nil }) ?? rows.isEmpty { copy.note = Self.depotWaits }
        return copy
    }

    /// Exakte Treffer vor Präfixen und Teiltreffern, bei Gleichstand Mac-Reihenfolge.
    func matchingSymbols(_ input: String) -> [Quote] {
        let term = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rows = visible(group: nil, search: term)
        guard !term.isEmpty else { return rows }
        func score(_ row: Quote) -> Int {
            let name = row.name.lowercased()
            return name == term ? 0 : name.hasPrefix(term) ? 1 : 2
        }
        return rows.sorted { score($0) < score($1) }
    }

    /// Die Sammlung „Alle“ enthält jedes Symbol genau einmal, in Mac-Reihenfolge.
    func visible(group index: Int?, search: String) -> [Quote] {
        let list: [Quote]
        if let index, groups.indices.contains(index) {
            let lookup = Dictionary(rows.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            list = groups[index].symbols.compactMap { lookup[$0] }
        } else {
            list = rows
        }
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return query.isEmpty ? list : list.filter {
            $0.name.localizedCaseInsensitiveContains(query) || $0.id.localizedCaseInsensitiveContains(query)
        }
    }
}

/// Gleiche Schreibweise der US-Anleihe-Futures wie am Mac (z. B. 112'16.5).
struct PriceFormat: Sendable {
    private let places: Int
    private let parts: Int?

    init(tick: Double) {
        parts = [1, 2, 4, 8].first { tick == 1.0 / Double(32 * $0) }
        places = (0...8).first { n in
            let scaled = tick * pow(10.0, Double(n))
            return scaled >= 1 && abs(scaled - scaled.rounded()) < 0.0000001
        } ?? 8
    }

    func text(_ value: Double) -> String {
        guard value.isFinite else { return "–" }
        if let parts {
            let n = abs(value) * Double(32 * parts)
            if n < 9_007_199_254_740_992 && n == n.rounded() {
                let whole = Int64(n) / Int64(32 * parts)
                let rest = Int(Int64(n) % Int64(32 * parts))
                let fraction = Double(rest % parts) / Double(parts)
                let suffix = fraction == 0 ? "" : String(String(fraction).dropFirst())
                let sign = value < 0 && n > 0 ? "-" : ""
                return "\(sign)\(whole)'" + String(format: "%02d", rest / parts) + suffix
            }
        }
        let exact = (places...8).first { decimals in
            let scaled = value * pow(10.0, Double(decimals))
            return abs(scaled - scaled.rounded()) <= max(0.00000001, scaled.ulp)
        } ?? 8
        return String(format: "%.*f", exact, value == 0 ? 0 : value)
    }
}
