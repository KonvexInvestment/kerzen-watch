import AppIntents
import SwiftUI

struct DriveAnnouncement: View {
    @Environment(Reader.self) private var reader
    @Binding var selection: DriveSelection
    @State private var confirmDepot = false

    private var shared: Bool { reader.snapshot?.device?.depot == true }

    var body: some View {
        Form {
            SwiftUI.Group {
                Section {
                    Stepper(value: $selection.count, in: 1...5) {
                        LabeledContent("Titel je Ansage") {
                            Text("\(selection.count)").monospacedDigit().foregroundStyle(Ink.muted)
                        }
                    }
                    .accessibilityIdentifier("drive.count")
                    Picker("Vorlesen", selection: $selection.detail) {
                        ForEach(DriveSelection.Detail.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                    }
                    .tint(Ink.muted)
                    .accessibilityIdentifier("drive.detail")
                    if reader.snapshot.map({ !selection.rows(in: $0).isEmpty }) == true {
                        NavigationLink("Aussprache anpassen") { DriveAliases(selection: $selection) }
                            .accessibilityIdentifier("drive.aliases")
                    }
                }
                Section {
                    Toggle("Depot vorlesen", isOn: Binding(get: { selection.holdings }, set: { enabled in
                        if enabled { confirmDepot = true }
                        else { selection.holdings = false }
                    }))
                    .disabled(!selection.voice || (!selection.holdings && !shared))
                    .accessibilityIdentifier("drive.holdings")
                } footer: {
                    SettingsNote(shared
                                 ? "Nur auf den Befehl „Lies mein Depot mit Kerzen Watch“. Die normale Ansage bleibt bei deiner Auswahl."
                                 : "Gib das Depot zuerst am Mac unter „Mobilgeräte verbinden“ für dieses Gerät frei.")
                }
                Section {} footer: {
                    VStack(alignment: .leading, spacing: Space.medium) {
                        SettingsNote("In der App „Kurzbefehle“ kannst du den Ansagen eigene Namen geben.")
                        ShortcutsLink().shortcutsLinkStyle(.automaticOutline)
                    }
                }
            }
            .settingsRows()
        }
        .settingsForm("Ansage anpassen")
        .confirmationDialog("Depot vorlesen?", isPresented: $confirmDepot, titleVisibility: .visible) {
            Button("Depotansage erlauben") { if shared { selection.holdings = true } }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Wer Siri bei gesperrtem iPhone verwenden darf, kann die ersten Depotwerte und Kurse hören. Stückzahlen, Gewinn und Verlust bleiben am Mac.")
        }
    }
}

struct DriveListEditor: View {
    @Environment(Reader.self) private var reader
    @Binding var selection: DriveSelection
    @State private var search = ""

    private var groups: [String] {
        let titles = (reader.snapshot?.groups ?? []).map(\.title).filter { $0 != "Depot" && !$0.isEmpty }
        let unique = titles.filter { title in titles.filter { $0 == title }.count == 1 }
        if let old = selection.group, !unique.contains(old) { return [old] + unique }
        return unique
    }

    var body: some View {
        List {
            SwiftUI.Group { content }.settingsRows()
        }
        .environment(\.editMode, .constant(selection.group == nil && search.isEmpty ? .active : .inactive))
        .searchable(text: $search, prompt: "Symbol suchen")
        .onChange(of: selection.group) { search = "" }
        .settingsForm("Titel für Siri")
    }

    @ViewBuilder private var content: some View {
        if search.isEmpty {
            Section {
                Picker("Quelle", selection: $selection.group) {
                    Text("Eigene Auswahl").tag(nil as String?)
                    ForEach(groups, id: \.self) { name in Text("Mac-Liste „\(name)“").tag(Optional(name)) }
                }
                .tint(Ink.muted)
                .accessibilityIdentifier("drive.source")
                if selection.group == nil {
                    Button {
                        let picks = (reader.snapshot?.rows ?? []).filter { reader.favorites.contains($0.id) }
                        selection.symbols = picks.prefix(DriveSelection.maximum).map(\.id)
                    } label: { Text("Favoriten übernehmen") }
                    .disabled(reader.snapshot?.rows.contains(where: { reader.favorites.contains($0.id) }) != true)
                    .accessibilityIdentifier("drive.import")
                }
            } footer: {
                SettingsNote(selection.group == nil
                             ? "Bis zu zwölf Titel. Siri liest sie in dieser Reihenfolge, zum Ändern die Zeilen ziehen."
                             : "Die Ansage folgt der Gruppe am Mac, auch wenn dort Titel dazukommen.")
            }
        }
        if let data = reader.snapshot {
            if selection.group == nil {
                if search.isEmpty && !selection.symbols.isEmpty {
                    Section {
                        ForEach(selection.symbols, id: \.self) { symbol in
                            HStack(spacing: Space.medium) {
                                Button {
                                    selection.symbols.removeAll { $0 == symbol }
                                } label: {
                                    Image(systemName: "minus.circle")
                                        .foregroundStyle(Ink.down).font(.title3)
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Entfernen")
                                .accessibilityIdentifier("drive.remove." + symbol)
                                Text(data.quote(for: symbol)?.name ?? "Nicht mehr verfügbar")
                                Spacer()
                            }
                        }
                        .onMove { from, to in
                            var ids = selection.symbols
                            ids.move(fromOffsets: from, toOffset: to)
                            selection.symbols = ids
                        }
                    } header: {
                        SettingsTitle("Ausgewählt, \(selection.symbols.count) von \(DriveSelection.maximum)")
                    }
                }
                let quotes = data.matchingSymbols(search)
                Section {
                    ForEach(quotes) { quote in
                        let on = selection.symbols.contains(quote.id)
                        Button {
                            if on { selection.symbols.removeAll { $0 == quote.id } }
                            else if selection.symbols.count < DriveSelection.maximum { selection.symbols.append(quote.id) }
                        } label: {
                            DrivePickerRow(quote: quote, selected: on, favorite: reader.favorites.contains(quote.id))
                        }
                        .disabled(!on && selection.symbols.count >= DriveSelection.maximum)
                        .accessibilityIdentifier("drive.item." + quote.id)
                    }
                    if quotes.isEmpty { Text("Keine Treffer").foregroundStyle(Ink.muted) }
                } header: {
                    SettingsTitle(search.isEmpty ? "Watchlist" : "Treffer")
                }
            } else {
                let rows = selection.rows(in: data).filter {
                    search.isEmpty || $0.name.localizedCaseInsensitiveContains(search)
                }
                Section {
                    ForEach(rows) { row in
                        LabeledContent(row.name) {
                            Text(row.priceText).monospacedDigit().foregroundStyle(Ink.muted)
                        }
                    }
                    if rows.isEmpty { Text(search.isEmpty ? "Die Gruppe ist leer oder am Mac nicht mehr vorhanden." : "Keine Treffer").foregroundStyle(Ink.muted) }
                } header: {
                    SettingsTitle(rows.count == 1 ? "1 Titel vom Mac" : "\(rows.count) Titel vom Mac")
                }
            }
        }
    }
}

struct DriveWidgetPicker: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @Binding var selection: DriveSelection
    @State private var search = ""

    var body: some View {
        List {
            let quotes = reader.snapshot?.matchingSymbols(search) ?? []
            Section {
                ForEach(quotes) { row in
                    Button {
                        selection.widgetID = row.id
                        dismiss()
                    } label: {
                        DrivePickerRow(quote: row, selected: row.id == selection.widgetID,
                                       favorite: reader.favorites.contains(row.id))
                    }
                    .accessibilityIdentifier("drive.pick." + row.id)
                }
                if quotes.isEmpty { Text("Keine Treffer").foregroundStyle(Ink.muted) }
            } footer: {
                SettingsNote("Das Widget bleibt bei diesem Titel. Verschwindet er aus der Watchlist, zeigt es keinen anderen.")
            }
            .settingsRows()
        }
        .searchable(text: $search, prompt: "Symbol suchen")
        .settingsForm("Widget-Titel")
    }
}

private struct DrivePickerRow: View {
    let quote: Quote
    let selected: Bool
    let favorite: Bool

    var body: some View {
        HStack(spacing: Space.medium) {
            Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(selected ? Ink.accent : Ink.faint)
                .font(.title3)
            Text(quote.name).foregroundStyle(Ink.bright).lineLimit(1)
            if favorite { Image(systemName: "star.fill").font(.caption).foregroundStyle(Ink.star) }
            Spacer()
            Text(quote.priceText).foregroundStyle(Ink.muted).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.65)
        }
        .frame(minHeight: 32)
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct DriveAliases: View {
    @Environment(Reader.self) private var reader
    @Binding var selection: DriveSelection
    @State private var edited: Quote?
    @State private var name = ""
    @State private var search = ""

    var body: some View {
        List {
            let rows = reader.snapshot.map { selection.rows(in: $0) } ?? []
            Section {
                ForEach(rows.filter { row in
                    search.isEmpty || row.name.localizedCaseInsensitiveContains(search)
                       || selection.displayName(row).localizedCaseInsensitiveContains(search)
                }) { row in
                    Button {
                        name = selection.aliases[row.id] ?? ""
                        edited = row
                    } label: {
                        LabeledContent {
                            Text(selection.aliases[row.id] ?? "Standard").foregroundStyle(Ink.muted)
                        } label: {
                            Text(row.name).foregroundStyle(Ink.bright)
                        }
                    }
                    .accessibilityIdentifier("drive.alias." + row.id)
                }
            } footer: {
                SettingsNote("Gib einem Kürzel einen Namen, den Siri spricht und versteht. Das Widget zeigt weiter das Kürzel.")
            }
            .settingsRows()
        }
        .searchable(text: $search, prompt: "Symbol oder Name")
        .settingsForm("Aussprache anpassen")
        .alert("Sprechname für \(edited?.name ?? "")", isPresented: Binding(
            get: { edited != nil }, set: { if !$0 { edited = nil } }
        ), presenting: edited) { row in
            TextField("Gesprochener Name", text: $name)
            Button("Speichern") {
                let value = DriveSelection.alias(name)
                var names = selection.aliases
                names[row.id] = value.isEmpty ? nil : value
                selection.aliases = names
            }
            Button("Standard") { selection.aliases[row.id] = nil }
            Button("Abbrechen", role: .cancel) {}
        } message: { _ in
            Text("Bis zu 32 Zeichen, zum Beispiel „Gold“.")
        }
    }
}
