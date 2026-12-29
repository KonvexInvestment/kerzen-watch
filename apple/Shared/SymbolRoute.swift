import Foundation

/// Eine beim Öffnen eingefrorene Reihenfolge verhindert, dass sich bei jeder
/// Kursänderung der nächste Titel unter dem Finger ändert.
struct SymbolRoute: Sendable {
    let title: String
    private let symbols: [String]

    init(title: String, rows: [Quote]) {
        self.title = title
        var seen = Set<String>()
        symbols = rows.map(\.id).filter { seen.insert($0).inserted }
    }

    struct Position {
        let title: String
        let index: Int
        let total: Int
        let previous: Quote?
        let next: Quote?
    }

    func position(_ id: String, in snapshot: Snapshot) -> Position? {
        let lookup = Dictionary(snapshot.rows.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let rows = symbols.compactMap { lookup[$0] }
        guard let i = rows.firstIndex(where: { $0.id == id }) else { return nil }
        return Position(title: title, index: i, total: rows.count,
                        previous: i > 0 ? rows[i - 1] : nil,
                        next: i + 1 < rows.count ? rows[i + 1] : nil)
    }
}
