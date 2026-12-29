import SwiftUI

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
            if search.isEmpty {
                Section {
                    Picker("Quelle", selection: $selection.group) {
                        Text("Eigene Auswahl").tag(nil as String?)
                        ForEach(groups, id: \.self) { name in Text("Mac · " + name).tag(Optional(name)) }
                    }
                    .accessibilityIdentifier("drive.source")
                    if selection.group == nil {
                        Button {
                            let picks = (reader.snapshot?.rows ?? []).filter { reader.favorites.contains($0.id) }
                            selection.symbols = picks.prefix(DriveSelection.maximum).map(\.id)
                        } label: { Label("Favoriten übernehmen", systemImage: "star") }
                        .disabled(reader.snapshot?.rows.contains(where: { reader.favorites.contains($0.id) }) != true)
                        .accessibilityIdentifier("drive.import")
                    }
                } footer: {
                    Text(selection.group == nil
                         ? "Übernimm bis zu zwölf Sterne einmalig oder wähle Titel einzeln. Ziehe die Zeilen in die gewünschte Reihenfolge."
                         : "Diese Ansage folgt der Gruppe auf dem Mac, auch wenn dort später neue Titel dazukommen.")
                }
            }
            if let data = reader.snapshot {
                if selection.group == nil {
                    if search.isEmpty && !selection.symbols.isEmpty {
                        Section("Reihenfolge · \(selection.symbols.count) von \(DriveSelection.maximum)") {
                            ForEach(selection.symbols, id: \.self) { symbol in
                                HStack(spacing: 12) {
                                    Button {
                                        selection.symbols.removeAll { $0 == symbol }
                                    } label: {
                                        Image(systemName: "minus.circle.fill")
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
                        }
                    }
                    let quotes = data.matchingSymbols(search)
                    Section(search.isEmpty ? "Weitere Titel" : "Suchergebnisse") {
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
                    }
                } else {
                    let rows = selection.rows(in: data).filter {
                        search.isEmpty || $0.name.localizedCaseInsensitiveContains(search)
                    }
                    Section("Vom Mac · \(rows.count) Titel") {
                        ForEach(rows) { row in
                            LabeledContent(row.name, value: row.priceText)
                        }
                        if rows.isEmpty { Text(search.isEmpty ? "Gruppe leer oder nicht mehr verfügbar." : "Keine Treffer").foregroundStyle(Ink.muted) }
                    }
                }
            }
        }
        .environment(\.editMode, .constant(selection.group == nil && search.isEmpty ? .active : .inactive))
        .searchable(text: $search, prompt: "Symbol suchen")
        .onChange(of: selection.group) { search = "" }
        .navigationTitle("Siri-Auswahl")
        .navigationBarTitleDisplayMode(.inline)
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
                Text("Das Widget bleibt bei diesem Symbol. Verschwindet es aus der Watchlist, zeigt es keine anderen Titel an.")
            }
        }
        .searchable(text: $search, prompt: "Symbol suchen")
        .navigationTitle("Widget-Titel")
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct DrivePickerRow: View {
    let quote: Quote
    let selected: Bool
    let favorite: Bool

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(selected ? Ink.accent : Ink.muted)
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
                        LabeledContent(row.name, value: selection.aliases[row.id] ?? "Standard")
                    }
                    .accessibilityIdentifier("drive.alias." + row.id)
                }
            } footer: {
                Text("Gib schwer verständlichen Kürzeln einen gesprochenen Namen. Siri kann ihn auch bei der Einzelabfrage verwenden. Das Widget zeigt weiter das Originalsymbol.")
            }
        }
        .searchable(text: $search, prompt: "Symbol oder Name")
        .navigationTitle("Aussprache")
        .navigationBarTitleDisplayMode(.inline)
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
