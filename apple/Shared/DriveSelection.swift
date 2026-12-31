import Foundation

/// Nur eine bewusst aktivierte Auswahl darf bei gesperrtem iPhone sichtbar
/// oder hörbar sein. Die Favoritendatei selbst bleibt vollständig geschützt.
struct DriveSelection: Codable, Equatable, Sendable {
    enum Detail: String, Codable, CaseIterable, Sendable {
        case both = "Kurs und Änderung"
        case prices = "Nur Kurs"
        case changes = "Nur Tagesänderung"
    }

    static let maximum = 12
    let source: UUID
    var voice = false
    var holdings = false
    var widget = false
    var widgetID: String?
    var group: String?
    var symbols: [String] = []
    var aliases: [String: String] = [:]
    var count = 3
    var detail = Detail.both

    /// Die Vorschau im entsperrten Telefon erteilt keine Berechtigung.
    static func suggestion(for source: UUID, snapshot: Snapshot?) -> Self {
        var result = Self(source: source)
        guard let snapshot else { return result }
        if snapshot.groups.contains(where: { $0.title == "Auto" }) {
            result.group = "Auto"
        } else {
            let holdings = Set(snapshot.depotSymbols)
            result.symbols = snapshot.rows.lazy.filter { !holdings.contains($0.id) }.prefix(3).map(\.id)
        }
        result.widgetID = result.rows(in: snapshot).first?.id
        return result
    }

    var valid: Bool {
        guard (1...5).contains(count), symbols.count <= Self.maximum,
              Set(symbols).count == symbols.count, group != "Depot", group?.isEmpty != true,
              (group?.utf8.count ?? 0) <= 256, aliases.count <= 64,
              !widget || widgetID != nil, !holdings || voice else { return false }
        let ids = symbols + Array(aliases.keys) + [widgetID].compactMap { $0 }
        return ids.allSatisfy { (1...128).contains($0.utf8.count) }
            && aliases.values.allSatisfy { $0 == Self.alias($0) && !$0.isEmpty }
    }

    static func alias(_ raw: String) -> String {
        String(raw.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(32))
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func displayName(_ quote: Quote) -> String {
        aliases[quote.id] ?? quote.name
    }

    /// Bei einer verlorenen Freigabe, fehlenden oder mehrdeutigen Gruppe
    /// niemals stillschweigend die übrige Watchlist verwenden.
    func rows(in snapshot: Snapshot) -> [Quote] {
        let ids: [String]
        if let group {
            guard group != "Depot", let selection = Self.groupIDs(group, in: snapshot) else { return [] }
            ids = selection
        } else {
            ids = symbols
        }
        return Self.lookup(ids, in: snapshot)
    }

    static func holdings(in snapshot: Snapshot) -> [Quote] {
        guard snapshot.device?.depot == true, let ids = groupIDs("Depot", in: snapshot) else { return [] }
        return lookup(ids, in: snapshot)
    }

    private static func groupIDs(_ title: String, in snapshot: Snapshot) -> [String]? {
        let matches = snapshot.groups.filter { $0.title == title }
        return matches.count == 1 ? matches.first?.symbols : nil
    }

    private static func lookup(_ ids: [String], in snapshot: Snapshot) -> [Quote] {
        var seen = Set<String>()
        let index = Dictionary(snapshot.rows.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return ids.compactMap { seen.insert($0).inserted ? index[$0] : nil }
    }
}

enum DriveRequest: Hashable, Sendable {
    case overview, holdings, movers, single(String), widget

    static func samples(rows: Int, depot: Bool) -> [Self] {
        var list = [Self]()
        if rows > 0 { list.append(.overview) }
        if rows > 1 { list.append(.movers) }
        if depot { list.append(.holdings) }
        return list
    }
}

enum DriveProblem: Error, Equatable, Sendable {
    case notPaired, disabled, noHoldings, noList, missing, pending, expired, old, offline, unreadable, storage, noChanges

    var message: String {
        switch self {
        case .notPaired: "Die Verbindung zum Mac ist noch nicht eingerichtet."
        case .disabled: "Die Kursansage ist in kerzen-watch ausgeschaltet."
        case .noHoldings: "Die Depotansage ist nicht freigegeben."
        case .noList: "Für die Kursansage sind gerade keine Titel verfügbar."
        case .missing: "Dieser Titel ist für die Abfrage nicht verfügbar."
        case .pending: "Der Mac wartet noch auf die Positionen aus der TWS."
        case .expired: "Der Mac hat den Zugriff beendet."
        case .old: "Der Kursabruf vom Mac ist nicht aktuell."
        case .offline: "Ich kann gerade keine Kurse vom Mac abrufen."
        case .unreadable: "Die Antwort vom Mac ist nicht lesbar. Bitte die App auf beiden Geräten aktualisieren."
        case .storage: "Die Einstellungen für die Kursansage sind gerade nicht verfügbar."
        case .noChanges: "Es gibt gerade keine vergleichbaren Tagesänderungen."
        }
    }

    init(_ error: Error) {
        if let problem = error as? Self { self = problem; return }
        switch error as? ConnectionError {
        case .expired, .identity, .denied: self = .expired
        case .needsPairing: self = .notPaired
        case .keychain: self = .storage
        case .invalidData: self = .unreadable
        default: self = .offline
        }
    }
}

/// Die endgültige Prüfung geschieht nach der Netzwerkantwort. Auch eine
/// mittlerweile deaktivierte Ansage darf keine alten Ergebnisse ausgeben.
struct DriveAuthorization: Equatable, Sendable {
    let source: UUID
    let options: DriveSelection

    init(source: UUID, options: DriveSelection?, request: DriveRequest) throws {
        guard let options, options.source == source, options.valid else { throw DriveProblem.disabled }
        if request == .widget {
            guard options.widget, options.widgetID != nil else { throw DriveProblem.disabled }
        } else {
            guard options.voice else { throw DriveProblem.disabled }
            if request == .holdings && !options.holdings { throw DriveProblem.noHoldings }
        }
        self.source = source
        self.options = options
    }

    func check(source: UUID?, options: DriveSelection?) throws {
        guard self.source == source, self.options == options else { throw DriveProblem.expired }
    }

    func resolve(_ request: DriveRequest, in snapshot: Snapshot, now: Date) throws -> [Quote] {
        _ = try DriveAuthorization(source: source, options: options, request: request)
        guard abs(now.timeIntervalSince(snapshot.date)) <= 60 else { throw DriveProblem.old }
        if request == .widget {
            guard let id = options.widgetID, let row = snapshot.quote(for: id) else {
                // Nach einem Neustart des Macs fehlen reine Depottitel, bis die
                // TWS Positionen meldet. Neu wählen wäre dann der falsche Rat.
                throw snapshot.device?.depotPending == true ? DriveProblem.pending : .missing
            }
            return [row]
        }
        if request == .holdings {
            guard snapshot.device?.depot == true else { throw DriveProblem.noHoldings }
            let rows = DriveSelection.holdings(in: snapshot)
            guard !rows.isEmpty else { throw DriveProblem.noList }
            return Array(rows.prefix(options.count))
        }
        let rows = options.rows(in: snapshot)
        guard !rows.isEmpty else { throw DriveProblem.noList }
        switch request {
        case .single(let id):
            guard let row = rows.first(where: { $0.id == id }) else { throw DriveProblem.missing }
            return [row]
        case .movers:
            let sorted = rows.enumerated().compactMap { index, row -> (Int, Quote, Double)? in
                guard !row.weekend, let change = ReturnPeriod.day.value(for: row),
                      DriveQuote(row).price != nil else { return nil }
                return (index, row, abs(change))
            }.sorted { $0.2 == $1.2 ? $0.0 < $1.0 : $0.2 > $1.2 }
            guard !sorted.isEmpty else { throw DriveProblem.noChanges }
            return sorted.prefix(min(3, options.count)).map(\.1)
        case .overview: return Array(rows.prefix(options.count))
        case .widget, .holdings: throw DriveProblem.disabled
        }
    }
}

enum DriveSearch {
    static func symbol(in id: String, source: UUID) -> String? {
        let prefix = source.uuidString + "/"
        guard id.hasPrefix(prefix) else { return nil }
        let symbol = String(id.dropFirst(prefix.count))
        guard (1...128).contains(symbol.utf8.count) else { return nil }
        return symbol
    }

    static func key(_ raw: String) -> String {
        raw.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "de_DE"))
            .filter { $0.isLetter || $0.isNumber }
    }

    static func matches(_ needle: String, name: String, alias: String?, exact: Bool) -> Bool {
        [name, alias].compactMap { $0 }.map(key).contains { exact ? $0 == needle : $0.contains(needle) }
    }
}
