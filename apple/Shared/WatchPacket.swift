import Foundation

struct WatchRequest: Codable, Sendable {
    let selection: Selection?
}

/// Nur Lesedaten. Eine Watch bekommt weder die Mac-Adresse noch das Token.
struct WatchPacket: Codable, Sendable {
    let source: UUID?
    let snapshot: Snapshot?
    let error: ConnectionError?

    init(source: UUID, snapshot: Snapshot, favorites: Set<String>? = nil) {
        self.source = source
        var value = snapshot
        if let favorites { value.watchFavorites = snapshot.rows.map(\.id).filter { favorites.contains($0) } }
        self.snapshot = value
        error = nil
    }

    init(error: ConnectionError, source: UUID? = nil) {
        self.error = error
        self.source = source
        snapshot = nil
    }

    func encoded() -> Data {
        let encoder = JSONEncoder()
        if let data = try? encoder.encode(self), data.count < 56_000 { return data }
        // Große Listen: ausgewählter Chart, Depot und Favoriten haben Vorrang.
        // Gruppen und Reihenfolge innerhalb der gekürzten Liste bleiben erhalten.
        guard let source, let snapshot else { return Data() }
        var priority = [snapshot.chart?.id].compactMap { $0 }
        priority += snapshot.depotSymbols
        priority += snapshot.watchFavorites ?? []
        priority += snapshot.rows.map(\.id)
        let available = Set(snapshot.rows.map(\.id))
        var seen = Set<String>()
        let ids = priority.filter { available.contains($0) && seen.insert($0).inserted }
        var count = min(80, ids.count)
        while count > 0 {
            let visible = Set(ids.prefix(count))
            let rows = snapshot.rows.filter { visible.contains($0.id) }.map { $0.compact() }
            let groups = snapshot.groups.compactMap { group -> Group? in
                let members = group.symbols.filter { visible.contains($0) }
                // Leer ankommen darf nur das Depot, das noch auf die TWS wartet.
                return members.isEmpty && !group.symbols.isEmpty ? nil : Group(title: group.title, symbols: members)
            }
            let small = Snapshot(version: snapshot.version, at: snapshot.at, groups: groups,
                                 rows: rows, chart: snapshot.chart, note: "Gekürzte Watchlist",
                                 watchFavorites: snapshot.watchFavorites?.filter { visible.contains($0) },
                                 watchDepotPending: snapshot.watchDepotPending, device: snapshot.device)
            if let data = try? encoder.encode(WatchPacket(source: source, snapshot: small)),
               data.count < 56_000 { return data }
            count /= 2
        }
        return (try? encoder.encode(WatchPacket(error: .invalidData))) ?? Data()
    }

    func checked(for selection: Selection?) throws -> (UUID, Snapshot) {
        if let error { throw error }
        guard let source, let snapshot else { throw ConnectionError.invalidData }
        return (source, try snapshot.checked(for: selection))
    }
}
