import Foundation
#if !os(watchOS)
import Security

/// Auch bei einer vom Handgelenk geweckten iPhone-App lesbar. Keine
/// Synchronisation in iCloud und keine Übernahme auf andere Geräte.
enum Vault {
    /// Das Widget verwendet denselben Schlüsselbundeintrag wie die Haupt-App.
    /// Es gibt keine Kopie des Zugangs in App-Gruppen, Einstellungen oder Timelines.
    static var service: String {
        #if KW_WIDGET
        Bundle.main.object(forInfoDictionaryKey: "KerzenHostID") as? String ?? "invalid.kerzen-widget"
        #else
        Bundle.main.bundleIdentifier ?? "kerzen-watch"
        #endif
    }

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: "mac-v1"]
    }

    static func load() throws -> Link? {
        var request = query
        request[kSecReturnData as String] = true
        request[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data,
              let link = try? JSONDecoder().decode(Link.self, from: data)
        else { throw ConnectionError.keychain }
        return link
    }

    #if !KW_WIDGET
    static func save(_ link: Link) throws {
        let attributes: [String: Any] = [
            kSecValueData as String: try JSONEncoder().encode(link),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        let status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecSuccess { return }
        guard status == errSecItemNotFound,
              SecItemAdd(query.merging(attributes) { _, rhs in rhs } as CFDictionary, nil) == errSecSuccess
        else { throw ConnectionError.keychain }
    }

    static func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw ConnectionError.keychain }
    }
    #endif
}
#endif

/// Der letzte geladene Chart bleibt auch beim Wechsel zurück zur Liste
/// verfügbar. Ein Listenabruf darf das Alter der Kerzen nicht zurücksetzen.
struct SavedChart: Codable, Sendable {
    let at: Int64
    let series: Series

    static func latest(in snapshot: Snapshot, previous: SavedChart?) -> SavedChart? {
        if let chart = snapshot.chart, !chart.bars.isEmpty {
            return SavedChart(at: snapshot.at, series: chart)
        }
        guard let previous, snapshot.quote(for: previous.series.id) != nil else { return nil }
        return previous
    }
}

/// Nur der letzte Stand, ausdrücklich mit Zeitstempel und ohne Schlüssel.
/// Caches wird nicht gesichert und kann vom System jederzeit geleert werden.
actor SnapshotCache {
    private let file: URL

    struct Saved: Codable, Sendable {
        let source: UUID
        let snapshot: Snapshot
        let previous: SavedChart?
        var progress: GridProgress? = nil

        var lastChart: SavedChart? { SavedChart.latest(in: snapshot, previous: previous) }
    }

    init(folder: URL = URL.cachesDirectory) {
        file = folder.appending(path: "kerzen-v1.json")
    }

    func read(source: UUID?) -> Saved? {
        guard let data = try? Data(contentsOf: file), data.count <= 1_000_000,
              let saved = try? JSONDecoder().decode(Saved.self, from: data),
              source == nil || source == saved.source,
              saved.previous?.series.valid != false,
              (try? saved.snapshot.checked(for: saved.snapshot.chart?.selection)) != nil
        else { return nil }
        return saved
    }

    func save(_ snapshot: Snapshot, source: UUID, previous: SavedChart? = nil,
              progress: GridProgress? = nil) {
        let keep = snapshot.chart?.bars.isEmpty == false ? nil : SavedChart.latest(in: snapshot, previous: previous)
        // Die Rasterkacheln gehören zur aktuell angezeigten Seite. Nur die Liste
        // und der letzte Einzelchart kommen in den dauerhaften Zwischenspeicher.
        var list = snapshot
        if list.grid != nil { list.grid = [] }
        let entry = Saved(source: source, snapshot: list, previous: keep, progress: progress)
        guard let data = try? JSONEncoder().encode(entry), data.count <= 1_000_000 else { return }
        #if os(iOS) || os(watchOS)
        try? data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        #else
        try? data.write(to: file, options: .atomic)
        #endif
    }

    func clear() { try? FileManager.default.removeItem(at: file) }
}
