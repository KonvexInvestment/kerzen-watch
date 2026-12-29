import Foundation
import Security
import WidgetKit

/// Der Schlüsselbund ist für diesen App-Verbund die einzige gemeinsame
/// Ablage. Das Widget hat keine eigenen Kopplungsdaten und liest nur.
enum DriveStore {
    static let kind = "KerzenKurs"
    static let settingsURL = URL(string: "kerzenwatch://auto")!

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: Vault.service,
         kSecAttrAccount as String: "drive-v1"]
    }

    static func read(source: UUID) throws -> DriveSelection? {
        var request = query
        request[kSecReturnData as String] = true
        request[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data, data.count <= 64_000,
              let value = try? JSONDecoder().decode(DriveSelection.self, from: data), value.valid
        else { throw DriveProblem.storage }
        return value.source == source ? value : nil
    }

    #if !KW_WIDGET
    @MainActor static func save(_ selection: DriveSelection) throws {
        guard selection.valid, try Vault.load()?.id == selection.source else { throw DriveProblem.expired }
        let data = try JSONEncoder().encode(selection)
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
        changed()
    }

    @MainActor static func clear() throws {
        defer { changed() }
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw DriveProblem.storage }
    }

    @MainActor static func changed() {
        WidgetCenter.shared.reloadTimelines(ofKind: kind)
        DriveShortcuts.updateAppShortcutParameters()
    }
    #endif
}

/// Der vollständige Snapshot bleibt nur für die Dauer der Abfrage im
/// Speicher. Ein Siri-Aufruf startet weder eine Ansicht noch Chart-Streams.
enum DriveAccess {
    private static func fetch(_ request: DriveRequest) async throws -> (DriveAuthorization, Snapshot) {
        try Task.checkCancellation()
        guard let link = try Vault.load() else { throw DriveProblem.notPaired }
        let access = try DriveAuthorization(source: link.id, options: DriveStore.read(source: link.id), request: request)
        let value = try await MacClient.snapshot(link: link, selection: nil, compact: true)
        try Task.checkCancellation()
        try access.check(source: Vault.load()?.id, options: DriveStore.read(source: link.id))
        return (access, value)
    }

    #if KW_WIDGET
    static func card() async -> DriveCard {
        do {
            let (access, value) = try await fetch(.widget)
            let rows = try access.resolve(.widget, in: value, now: .now)
            guard let row = rows.first else { throw DriveProblem.missing }
            return .quote(DriveQuote(row), value.date, aged: false)
        } catch {
            let problem = DriveProblem(error)
            return problem == .disabled || problem == .notPaired ? .setup : .unavailable(problem)
        }
    }
    #else
    static func report(_ request: DriveRequest, source: UUID? = nil) async throws -> String {
        let (access, value) = try await fetch(request)
        if let source, source != access.source { throw DriveProblem.expired }
        return try DriveBriefing.report(request, authorization: access, in: value, now: .now)
    }
    #endif
}
