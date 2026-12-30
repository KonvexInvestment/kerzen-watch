import Foundation

/// Die Widget-Timeline bekommt nur den einen gewählten Anzeigewert. Sie
/// enthält weder andere Kurse noch die Kopplung oder die Depotzugehörigkeit.
struct DriveQuote: Equatable, Sendable {
    enum Status: Equatable, Sendable {
        case regular, estimated, delayed, stale, unavailable

        var hint: String? {
            switch self {
            case .regular: nil
            case .estimated: "Schätzung"
            case .delayed: "Verzögert"
            case .stale: "Veraltet"
            case .unavailable: "Kein Kurs"
            }
        }
    }

    let name: String
    let price: String?
    let percent: Double?
    let status: Status

    init(_ quote: Quote) {
        name = DriveSelection.alias(quote.name)
        let raw = quote.weekend ? String(quote.price.dropFirst()) : quote.price
        let validPrice = raw.utf8.count <= 30 && (raw.wholeMatch(of: /^-?[0-9]{1,16}([.][0-9]{1,10})?$/) != nil
            || raw.wholeMatch(of: /^-?[0-9]{1,12}'([0-2][0-9]|3[01])([.][0-9]{1,4})?$/) != nil)
        if quote.stale { status = .stale }
        else if !validPrice { status = .unavailable }
        else if quote.delayed { status = .delayed }
        else if quote.weekend { status = .estimated }
        else { status = .regular }
        price = validPrice && !quote.stale ? raw.replacingOccurrences(of: ".", with: ",") : nil
        percent = status == .regular ? ReturnPeriod.day.value(for: quote) : nil
    }

    var delta: String? {
        guard let percent else { return nil }
        return ReturnPeriod.percent(percent).replacingOccurrences(of: ".", with: ",")
    }

    private var spokenPrice: String? {
        guard let price else { return nil }
        let sign = price.hasPrefix("-") ? "minus " : ""
        let digits = price.hasPrefix("-") ? String(price.dropFirst()) : price
        let parts = digits.split(separator: "'")
        if parts.count == 2 {
            return "\(sign)\(parts[0]) und \(parts[1]) Zweiunddreißigstel"
        }
        return sign + digits
    }

    private var spokenChange: String? {
        guard let percent else { return nil }
        if abs(percent) < 0.005 { return "unverändert" }
        let value = abs(percent).formatted(.number.locale(Locale(identifier: "de_DE"))
            .grouping(.never).precision(.fractionLength(0...2)))
        return "\(percent < 0 ? "minus" : "plus") \(value) Prozent"
    }

    func sentence(alias: String?, detail: DriveSelection.Detail) -> String {
        let title = alias ?? name
        guard !title.isEmpty else { return "Ein Titel hat keinen Namen." }
        if status == .stale { return "\(title) hat keinen aktuellen Kurs." }
        guard let price = spokenPrice else { return "\(title) ist derzeit nicht verfügbar." }
        if detail == .changes {
            if status == .delayed { return "\(title), verzögerte Daten." }
            if status == .estimated { return "\(title), nur eine Wochenendschätzung." }
            return spokenChange.map { "\(title), \($0)." } ?? "Für \(title) fehlt die Tagesänderung."
        }
        if status == .delayed { return "\(title), verzögert bei \(price)." }
        if status == .estimated { return "\(title), Wochenendschätzung \(price)." }
        guard detail == .both, let change = spokenChange else { return "\(title) bei \(price)." }
        if change == "unverändert" { return "\(title) unverändert bei \(price)." }
        return "\(title) bei \(price), \(change)."
    }
}

enum DriveBriefing {
    static func report(_ request: DriveRequest, authorization: DriveAuthorization, in snapshot: Snapshot,
                       now: Date, zone: TimeZone = .current) throws -> String {
        guard request != .widget else { throw DriveProblem.disabled }
        let quotes = try authorization.resolve(request, in: snapshot, now: now)
        let options = authorization.options
        let detail = request == .movers ? DriveSelection.Detail.changes : options.detail
        let sentences = quotes.map { DriveQuote($0).sentence(alias: options.aliases[$0.id], detail: detail) }
        var clock = Calendar(identifier: .gregorian)
        clock.timeZone = zone
        let hour = clock.component(.hour, from: snapshot.date)
        let minute = clock.component(.minute, from: snapshot.date)
        let stamp = minute == 0 ? "\(hour) Uhr" : "\(hour) Uhr \(minute)"
        let heading = request == .movers ? "Stärkste Bewegungen" : "Abruf"
        return "\(heading) um \(stamp). " + sentences.joined(separator: " ")
    }
}

enum DriveCard: Equatable, Sendable {
    case setup, unavailable(DriveProblem), quote(DriveQuote, Date, aged: Bool)

    /// Auch wenn das System keine neue Abfrage zuteilt, wird eine alte Zahl
    /// kenntlich gemacht und später aus der geplanten Ansicht entfernt.
    static let warnAfter: TimeInterval = 5 * 60
    static let hideAfter: TimeInterval = 30 * 60

    static func timeline(quote: DriveQuote, fetched: Date, now: Date) -> [(Date, Self)] {
        let warn = fetched.addingTimeInterval(warnAfter)
        let expire = fetched.addingTimeInterval(hideAfter)
        let age = now.timeIntervalSince(fetched)
        guard (-60..<hideAfter).contains(age) else { return [(now, .unavailable(.old))] }
        var entries: [(Date, Self)] = [(now, .quote(quote, fetched, aged: age >= warnAfter))]
        if age < warnAfter { entries.append((warn, .quote(quote, fetched, aged: true))) }
        entries.append((expire, .unavailable(.old)))
        return entries
    }
}
