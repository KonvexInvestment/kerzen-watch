import Foundation

extension Snapshot {
    /// Ob ein Titel auf der Watch das Depot erkennen lässt. Bei gesenktem
    /// Handgelenk bleibt sonst alles lesbar, nur solche Zeilen und Charts nicht.
    /// `scope` ist die Ansicht, aus der der Titel stammt: „Alle“ führt jeden
    /// Depotwert unter der Überschrift „Depot“. In einer eigenen Gruppe verrät
    /// er nichts. „Am Mac geöffnet“ zählt nicht als eigene Gruppe.
    func revealsDepot(_ symbol: String?, in scope: WatchScope) -> Bool {
        guard let symbol else { return false }
        if scope.group == "Depot" { return true }
        // Solange der Mac das Depot noch lädt, kann ein fehlender Titel daraus stammen.
        if depotPending, quote(for: symbol) == nil { return true }
        guard depotSymbols.contains(symbol) else { return false }
        if scope == .all { return true }
        return !groups.contains { group in
            !["Depot", "Am Mac geöffnet"].contains(group.title) && group.symbols.contains(symbol)
        }
    }
}
