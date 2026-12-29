import AppIntents
import Foundation

/// Der App-Name in der Phrase bindet die Abfrage an unseren Mac.
struct DriveShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: ReadCourses(), phrases: [
            "Lies meine Kurse mit \(.applicationName)",
            "Meine Kurse mit \(.applicationName)",
            "Lies meine Watchlist mit \(.applicationName)"
        ], shortTitle: "Kurse vorlesen", systemImageName: "speaker.wave.2")
        AppShortcut(intent: ReadCourse(), phrases: [
            "Kurs von \(\.$instrument) mit \(.applicationName)",
            "Wie steht \(\.$instrument) bei \(.applicationName)",
            "Einzelkurs mit \(.applicationName)"
        ], shortTitle: "Einzelkurs", systemImageName: "chart.xyaxis.line")
        AppShortcut(intent: ReadMovers(), phrases: [
            "Was bewegt sich bei \(.applicationName)",
            "Größte Bewegungen mit \(.applicationName)"
        ], shortTitle: "Tagesbewegungen", systemImageName: "arrow.up.arrow.down")
        AppShortcut(intent: ReadHoldings(), phrases: [
            "Lies mein Depot mit \(.applicationName)",
            "Depotkurse mit \(.applicationName)"
        ], shortTitle: "Depot vorlesen", systemImageName: "briefcase")
    }
}

private func speak(_ request: DriveRequest, source: UUID? = nil) async throws -> String {
    let line: String
    do {
        line = try await DriveAccess.report(request, source: source)
    } catch {
        if error is CancellationError || Task.isCancelled { throw CancellationError() }
        line = DriveProblem(error).message
    }
    try Task.checkCancellation()
    return line
}

struct ReadCourses: AppIntent {
    static let title: LocalizedStringResource = "Kurse vorlesen"
    static let description = IntentDescription("Liest die freigegebene Liste mit bis zu fünf Kursen vom Mac vor.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .alwaysAllowed

    func perform() async throws -> some IntentResult & ProvidesDialog & ReturnsValue<String> {
        let message = try await speak(.overview)
        return .result(value: message, dialog: "\(message)")
    }
}

struct ReadMovers: AppIntent {
    static let title: LocalizedStringResource = "Größte Tagesbewegungen vorlesen"
    static let description = IntentDescription("Nennt die Titel deiner Auswahl, die heute am stärksten gestiegen oder gefallen sind.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .alwaysAllowed

    func perform() async throws -> some IntentResult & ProvidesDialog & ReturnsValue<String> {
        let message = try await speak(.movers)
        return .result(value: message, dialog: "\(message)")
    }
}

struct ReadHoldings: AppIntent {
    static let title: LocalizedStringResource = "Depotkurse vorlesen"
    static let description = IntentDescription("Liest die ersten Depotkurse vor. Dafür muss das Depot am Mac und in kerzen-watch unter „Siri & CarPlay“ freigegeben sein.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .alwaysAllowed

    func perform() async throws -> some IntentResult & ProvidesDialog & ReturnsValue<String> {
        let message = try await speak(.holdings)
        return .result(value: message, dialog: "\(message)")
    }
}

struct ReadCourse: AppIntent {
    static let title: LocalizedStringResource = "Einzelkurs vorlesen"
    static let description = IntentDescription("Liest den Kurs eines Titels aus deiner Auswahl für Siri vor.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .alwaysAllowed

    @Parameter(title: "Symbol", requestValueDialog: "Welchen Titel soll ich vorlesen?")
    var instrument: DriveInstrument

    func perform() async throws -> some IntentResult & ProvidesDialog & ReturnsValue<String> {
        let message = try await speak(.single(instrument.symbol), source: instrument.source)
        return .result(value: message, dialog: "\(message)")
    }
}

struct DriveInstrument: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Symbol"
    static let defaultQuery = DriveQuery()

    let source: UUID
    let symbol: String
    let name: String
    let alias: String?
    var id: String { source.uuidString + "/" + symbol }
    var displayRepresentation: DisplayRepresentation {
        if let alias {
            return DisplayRepresentation(title: "\(alias)", subtitle: "\(name)", synonyms: ["\(name)"])
        }
        return DisplayRepresentation(title: "\(name)")
    }
}

struct DriveQuery: EntityStringQuery {
    /// Die Titelsuche darf bei unterbrochener Verbindung weiterhin bekannte
    /// Namen liefern. Kurse werden ausschließlich in perform() frisch geladen.
    private func selection(matching key: String = "") async throws -> [DriveInstrument] {
        guard let link = try Vault.load(),
              let options = try DriveStore.read(source: link.id), options.voice else { return [] }
        let cached = await SnapshotCache().read(source: link.id)?.snapshot
        let known = cached.map { options.rows(in: $0) } ?? []
        let lookUp = cached == nil || (!key.isEmpty && !known.contains {
            DriveSearch.matches(key, name: $0.name, alias: options.aliases[$0.id], exact: true)
        })
        var rows = known
        if lookUp {
            do {
                let fresh = try await MacClient.snapshot(link: link, selection: nil, compact: true)
                guard abs(Date.now.timeIntervalSince(fresh.date)) <= 60 else { return [] }
                rows = options.rows(in: fresh)
            } catch {
                if error is CancellationError || Task.isCancelled { throw CancellationError() }
                guard DriveProblem(error) == .offline else { return [] }
            }
        }
        try Task.checkCancellation()
        guard try Vault.load()?.id == link.id,
              try DriveStore.read(source: link.id) == options else { return [] }
        return rows.map {
            DriveInstrument(source: link.id, symbol: $0.id, name: $0.name, alias: options.aliases[$0.id])
        }
    }

    /// Gespeicherte Kurzbefehle müssen auch ohne Netz oder nach dem
    /// Abschalten von Siri bis zur Freigabeprüfung in perform() gelangen.
    /// Bei fehlender Freigabe erscheinen dabei weder Namen noch Aliasse.
    func entities(for identifiers: [String]) async throws -> [DriveInstrument] {
        guard let link = try Vault.load() else { return [] }
        let settings = try DriveStore.read(source: link.id)
        var known = [String: Quote]()
        if let settings, settings.voice, let cached = await SnapshotCache().read(source: link.id)?.snapshot {
            known = Dictionary(uniqueKeysWithValues: settings.rows(in: cached).map { ($0.id, $0) })
        }
        try Task.checkCancellation()
        guard try Vault.load()?.id == link.id,
              try DriveStore.read(source: link.id) == settings else { return [] }
        return identifiers.compactMap { id in
            guard let symbol = DriveSearch.symbol(in: id, source: link.id) else { return nil }
            let quote = known[symbol]
            return DriveInstrument(source: link.id, symbol: symbol, name: quote?.name ?? "Einzelkurs",
                                   alias: quote == nil ? nil : settings?.aliases[symbol])
        }
    }

    func suggestedEntities() async throws -> [DriveInstrument] { try await selection() }

    func entities(matching string: String) async throws -> [DriveInstrument] {
        let key = DriveSearch.key(string)
        let items = try await selection(matching: key)
        if key.isEmpty { return items }
        let exact = items.filter { DriveSearch.matches(key, name: $0.name, alias: $0.alias, exact: true) }
        return exact.isEmpty ? items.filter { DriveSearch.matches(key, name: $0.name, alias: $0.alias, exact: false) } : exact
    }
}
