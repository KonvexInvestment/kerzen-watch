import Foundation
import Security
import WidgetKit

/// Der Schlüsselbund ist für diesen App-Verbund die einzige gemeinsame
/// Ablage. Das Widget hat keine eigenen Kopplungsdaten. Es schreibt nur den
/// zuletzt gezeigten Kurs, und zwar hierher, damit die App ihn beim Abschalten,
/// Zurücksetzen und Trennen selbst löschen kann.
enum DriveStore {
    static let kind = "KerzenKurs"
    static let settingsURL = URL(string: "kerzenwatch://auto")!

    private enum Item: String {
        case selection = "drive-v1", memory = "drive-quote-v1"

        var query: [String: Any] {
            [kSecClass as String: kSecClassGenericPassword,
             kSecAttrService as String: Vault.service,
             kSecAttrAccount as String: rawValue]
        }

        func load() throws -> Data? {
            var request = query
            request[kSecReturnData as String] = true
            request[kSecMatchLimit as String] = kSecMatchLimitOne
            var item: CFTypeRef?
            let status = SecItemCopyMatching(request as CFDictionary, &item)
            if status == errSecItemNotFound { return nil }
            guard status == errSecSuccess, let data = item as? Data, data.count <= 64_000
            else { throw DriveProblem.storage }
            return data
        }

        func save(_ data: Data) throws {
            guard data.count <= 64_000 else { throw DriveProblem.storage }
            let fields: [String: Any] = [
                kSecValueData as String: data,
                kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            ]
            let status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
            if status == errSecItemNotFound {
                let item = query.merging(fields) { _, rhs in rhs }
                guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { throw DriveProblem.storage }
            } else if status != errSecSuccess {
                throw DriveProblem.storage
            }
        }

        func erase() throws {
            let status = SecItemDelete(query as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else { throw DriveProblem.storage }
        }
    }

    static func read(source: UUID) throws -> DriveSelection? {
        guard let data = try Item.selection.load() else { return nil }
        guard let value = try? JSONDecoder().decode(DriveSelection.self, from: data), value.valid
        else { throw DriveProblem.storage }
        return value.source == source ? value : nil
    }

    /// Ein unlesbarer letzter Kurs ist kein Fehler, dann gibt es eben keinen.
    static func memory() -> DriveMemory? {
        (try? Item.memory.load()).flatMap { try? JSONDecoder().decode(DriveMemory.self, from: $0) }
    }

    static func remember(_ memory: DriveMemory?) {
        guard let memory, let data = try? JSONEncoder().encode(memory) else {
            try? Item.memory.erase()
            return
        }
        try? Item.memory.save(data)
    }

    #if !KW_WIDGET
    @MainActor static func save(_ selection: DriveSelection) throws {
        guard selection.valid, try Vault.load()?.id == selection.source else { throw DriveProblem.expired }
        try Item.selection.save(JSONEncoder().encode(selection))
        changed()
    }

    @MainActor static func clear() throws {
        defer { changed() }
        try Item.selection.erase()
        try Item.memory.erase()
    }

    /// Auch ein entzogenes Depot kommt hier an. Der letzte Kurs geht deshalb
    /// immer mit weg und kann nicht als „Älter“ zurückkehren, falls der Mac
    /// gleich danach nicht erreichbar ist.
    @MainActor static func changed() {
        remember(nil)
        WidgetCenter.shared.reloadTimelines(ofKind: kind)
        DriveShortcuts.updateAppShortcutParameters()
    }
    #endif
}

/// Der vollständige Snapshot bleibt nur für die Dauer der Abfrage im
/// Speicher. Ein Siri-Aufruf startet weder eine Ansicht noch Chart-Streams.
enum DriveAccess {
    private static func authorize(_ request: DriveRequest) throws -> (Link, DriveAuthorization) {
        guard let link = try Vault.load() else { throw DriveProblem.notPaired }
        return (link, try DriveAuthorization(source: link.id, options: DriveStore.read(source: link.id), request: request))
    }

    private static func fetch(_ request: DriveRequest) async throws -> (DriveAuthorization, Snapshot) {
        try Task.checkCancellation()
        let (link, access) = try authorize(request)
        let value = try await MacClient.snapshot(link: link, selection: nil, compact: true)
        try Task.checkCancellation()
        try access.check(source: Vault.load()?.id, options: DriveStore.read(source: link.id))
        return (access, value)
    }

    #if KW_WIDGET
    static func load() async -> DriveOutcome {
        let outcome: DriveOutcome
        do {
            let (access, value) = try await fetch(.widget)
            guard let row = try access.resolve(.widget, in: value, now: .now).first else { throw DriveProblem.missing }
            outcome = DriveOutcome(.init(quote: DriveQuote(row), date: value.date), access: access, now: .now)
        } catch {
            outcome = failure(DriveProblem(error))
        }
        DriveStore.remember(outcome.memory)
        return outcome
    }

    /// Während der Sekunden bis zur Zeitüberschreitung kann das Widget
    /// abgeschaltet oder neu gekoppelt worden sein. Vor dem letzten Kurs zählt
    /// deshalb die Freigabe von jetzt.
    private static func failure(_ problem: DriveProblem) -> DriveOutcome {
        do {
            let (_, access) = try authorize(.widget)
            return DriveOutcome(problem, access: access, known: DriveStore.memory(), now: .now)
        } catch {
            return DriveOutcome(DriveProblem(error), access: nil, known: nil, now: .now)
        }
    }
    #else
    static func report(_ request: DriveRequest, source: UUID? = nil) async throws -> String {
        let (access, value) = try await fetch(request)
        if let source, source != access.source { throw DriveProblem.expired }
        return try DriveBriefing.report(request, authorization: access, in: value, now: .now)
    }

    /// Das Widget fragt nach dem Neuladen selbst beim Mac an. Der übergebene
    /// Kurs hilft nur, falls die Verbindung genau dann abreißt.
    @MainActor static func leave(_ snapshot: Snapshot?, source: UUID?) {
        guard let snapshot, let source,
              let access = try? DriveAuthorization(source: source, options: DriveStore.read(source: source), request: .widget),
              let memory = DriveMemory.handover(snapshot, access: access, known: DriveStore.memory(), now: .now)
        else { return }
        DriveStore.remember(memory)
        WidgetCenter.shared.reloadTimelines(ofKind: DriveStore.kind)
    }
    #endif
}
