/// Entscheidet, ob der Bildschirm anbleibt. Beim Übergang zwischen Raster und
/// Vollbild stehen kurz beide Ansichten im Fenster, und das iPad kann mehrere
/// Fenster zeigen. Deshalb zählt jede Ansicht für sich, und erst die letzte
/// gibt den Bildschirm wieder frei.
struct ScreenAwake<Owner: Hashable> {
    private var owners: Set<Owner> = []

    var isOn: Bool { !owners.isEmpty }

    /// Fällt eine der drei Bedingungen weg, endet der Anspruch dieser Ansicht.
    mutating func update(_ owner: Owner, enabled: Bool, visible: Bool, active: Bool) {
        if enabled && visible && active { owners.insert(owner) }
        else { owners.remove(owner) }
    }
}
