import Foundation

/// Die Widget-Timeline bekommt nur den einen gewählten Anzeigewert. Sie
/// enthält weder andere Kurse noch die Kopplung oder die Depotzugehörigkeit.
struct DriveQuote: Codable, Equatable, Sendable {
    enum Status: String, Codable, Sendable {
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

    static func timeline(quote: DriveQuote, fetched: Date, now: Date,
                         hideAfter: TimeInterval = hideAfter) -> [(Date, Self)] {
        let warn = fetched.addingTimeInterval(warnAfter)
        let expire = fetched.addingTimeInterval(hideAfter)
        let age = now.timeIntervalSince(fetched)
        guard (-60..<hideAfter).contains(age) else { return [(now, .unavailable(.old))] }
        var entries: [(Date, Self)] = [(now, .quote(quote, fetched, aged: age >= warnAfter))]
        if age < warnAfter { entries.append((warn, .quote(quote, fetched, aged: true))) }
        entries.append((expire, .unavailable(.old)))
        return entries
    }

    /// Antwortet der Mac nicht, gilt auch ein eben erst geladener Kurs als
    /// älter: Ob er noch stimmt, lässt sich gerade nicht prüfen.
    static func offline(quote: DriveQuote, fetched: Date, now: Date) -> [(Date, Self)] {
        guard (-60..<hideAfter).contains(now.timeIntervalSince(fetched)) else { return [(now, .unavailable(.offline))] }
        return [(now, .quote(quote, fetched, aged: true)),
                (fetched.addingTimeInterval(hideAfter), .unavailable(.offline))]
    }
}

/// iOS teilt einem Widget etwa 40 bis 70 Abrufe am Tag zu. Wer mehr einplant,
/// bekommt sie irgendwann nicht mehr, auch nicht zur Handelszeit.
enum DriveRhythm {
    /// Volle Folge vom Beginn der US-Vorbörse bis zum Aktienschluss, sonst halb
    /// so oft. Können US-Futures nicht handeln, genügt eine Abfrage je Stunde.
    /// Feiertage kennt die Regel nicht, sie kosten nur ein paar Abrufe.
    static func pause(at now: Date) -> TimeInterval {
        var clock = Calendar(identifier: .gregorian)
        clock.timeZone = TimeZone(identifier: "America/New_York") ?? .gmt
        let hour = clock.component(.hour, from: now)
        let closed = switch clock.component(.weekday, from: now) {
        case 1: hour < 18
        case 6: hour >= 17
        case 7: true
        default: hour == 17
        }
        if closed { return 60 * 60 }
        return (4..<16).contains(hour) ? 15 * 60 : 30 * 60
    }

    /// 5, 15, 30, dann 60 Minuten. Es zählt die Dauer der Störung, nicht die
    /// Zahl der Versuche: Wer im Funkloch mehrmals auf den Kreispfeil tippt,
    /// soll danach nicht länger warten.
    static func retry(failingFor duration: TimeInterval) -> TimeInterval {
        switch duration / 60 {
        case ..<5: 5 * 60
        case ..<20: 15 * 60
        case ..<50: 30 * 60
        default: 60 * 60
        }
    }
}

/// Zwischen zwei Abrufen läuft das Widget nicht. Damit ein Funkloch den Kurs
/// nicht löscht, behält es den einen angezeigten Wert und den Beginn der
/// Störung. Kopplung und Titel stehen dabei, damit ein Wechsel den Wert auch
/// dann ungültig macht, wenn das Löschen einmal misslingt.
struct DriveMemory: Codable, Equatable, Sendable {
    struct Seen: Codable, Equatable, Sendable {
        let quote: DriveQuote
        let date: Date
    }

    let source: UUID
    let symbol: String?
    let seen: Seen?
    let failing: Date?
    /// Zuletzt nahm eine Antwort des Macs den Kurs weg, etwa nach einem Entzug.
    let refused: Date?

    init(_ access: DriveAuthorization, seen: Seen?, failing: Date? = nil, refused: Date? = nil) {
        source = access.source
        symbol = access.options.widgetID
        self.seen = seen
        self.failing = failing
        self.refused = refused
    }

    func belongs(to access: DriveAuthorization) -> Bool {
        source == access.source && symbol == access.options.widgetID
    }

    /// Beim Verlassen der App bekommt das Widget den dort eben gezeigten Kurs.
    /// Ohne frischen Abruf in der App oder wenn es kaum etwas Neueres gäbe,
    /// bleibt es, wie es ist. Ein Stand von vor einem Entzug holt den Kurs nicht zurück.
    static func handover(_ snapshot: Snapshot, access: DriveAuthorization, known: Self?, now: Date) -> Self? {
        guard let row = try? access.resolve(.widget, in: snapshot, now: now).first else { return nil }
        if let known, known.belongs(to: access) {
            if let refused = known.refused, snapshot.date <= refused { return nil }
            if known.failing == nil, let seen = known.seen,
               snapshot.date.timeIntervalSince(seen.date) < 60 { return nil }
        }
        return Self(access, seen: Seen(quote: DriveQuote(row), date: snapshot.date))
    }
}

/// Folge eines Abrufs: was das Widget zeigt, wann es wieder fragt und was es
/// bis dahin behält. Ohne `next` wartet es auf die App.
struct DriveOutcome: Sendable {
    let entries: [(Date, DriveCard)]
    let next: Date?
    let memory: DriveMemory?

    init(_ seen: DriveMemory.Seen, access: DriveAuthorization, now: Date) {
        let pause = DriveRhythm.pause(at: now)
        // Fragt das Widget nur stündlich, stünde sonst bei erreichbarem Mac jede
        // zweite halbe Stunde „Kein neuer Stand“ statt des Kurses da.
        entries = DriveCard.timeline(quote: seen.quote, fetched: seen.date, now: now,
                                     hideAfter: max(DriveCard.hideAfter, pause))
        next = now.addingTimeInterval(pause)
        memory = DriveMemory(access, seen: seen)
    }

    /// `access` ist die Freigabe nach dem Fehlversuch, nicht die davor.
    init(_ problem: DriveProblem, access: DriveAuthorization?, known: DriveMemory?, now: Date) {
        guard problem != .disabled, problem != .notPaired else {
            entries = [(now, .setup)]
            next = nil
            memory = nil
            return
        }
        let known = known.flatMap { memory in access.map(memory.belongs) == true ? memory : nil }
        let failing = min(known?.failing ?? now, now)
        // Der Beginn der Störung liegt im selben Schlüsselbund. Ist der nicht
        // lesbar, bliebe es sonst dauerhaft bei fünf Minuten.
        let pause = problem == .storage ? 30 * 60 : DriveRhythm.retry(failingFor: now.timeIntervalSince(failing))
        next = now.addingTimeInterval(pause)
        // Nur ein nicht erreichbarer Mac lässt den Kurs stehen. Jede andere
        // Antwort nimmt ihn sofort weg, auch aus der Ablage.
        if problem == .offline, let seen = known?.seen {
            entries = DriveCard.offline(quote: seen.quote, fetched: seen.date, now: now)
        } else {
            entries = [(now, .unavailable(problem))]
        }
        let kept = entries.count > 1 ? known?.seen : nil
        let refused = problem == .offline ? known?.refused : now
        memory = access.map { DriveMemory($0, seen: kept, failing: failing, refused: refused) }
    }
}
