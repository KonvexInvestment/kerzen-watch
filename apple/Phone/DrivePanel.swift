import AppIntents
import SwiftUI
import WidgetKit

/// Ein Widget-Link gehört zum gerade sichtbaren Fenster. Die oberste
/// Präsentation zeigt das Blatt, damit z. B. ein Vollbildchart samt
/// Intervall und Fadenkreuz beim Zurückkehren erhalten bleibt.
@MainActor @Observable
final class DriveLinks {
    @ObservationIgnored private var levels: [(id: UUID, shown: Binding<Bool>)] = []
    @ObservationIgnored private var pending = ProcessInfo.processInfo.arguments.contains("-OpenDriveSettings")

    func open() {
        guard let level = levels.last else { pending = true; return }
        pending = false
        level.shown.wrappedValue = true
    }

    fileprivate func attach(_ id: UUID, shown: Binding<Bool>) {
        detach(id)
        levels.append((id, shown))
        if pending { open() }
    }

    fileprivate func detach(_ id: UUID) {
        levels.removeAll { $0.id == id }
    }
}

private struct DriveLinkTarget: ViewModifier {
    @Environment(DriveLinks.self) private var links
    @State private var id = UUID()
    @State private var showing = false

    func body(content: Content) -> some View {
        content
            .onAppear { links.attach(id, shown: $showing) }
            .onDisappear { links.detach(id) }
            .sheet(isPresented: $showing) { DriveSheet() }
    }
}

extension View {
    func driveLinkTarget() -> some View { modifier(DriveLinkTarget()) }
}

struct DriveSheet: View {
    @Environment(\.dismiss) private var dismiss
    @AppStorage("appearance") private var appearance = Appearance.dark

    var body: some View {
        NavigationStack {
            DrivePanel()
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Fertig") { dismiss() }.accessibilityIdentifier("drive.done")
                    }
                }
        }
        .preferredColorScheme(appearance.scheme)
    }
}

struct DrivePanel: View {
    @Environment(Reader.self) private var reader
    @Environment(\.scenePhase) private var phase
    @State private var choices: DriveSelection?
    @State private var player = DrivePlayer()
    @State private var loadFailure = false
    @State private var confirmReset = false
    @State private var saveFailure = false
    @State private var confirmDepot = false
    @State private var sample = DriveRequest.overview

    var body: some View {
        Form {
            if let choices, choices.source == reader.link?.id {
                let binding = Binding(get: { self.choices ?? choices }, set: update)
                let rows = reader.snapshot.map { choices.rows(in: $0) } ?? []
                voice(binding, rows)
                widget(binding)
                options(binding, rows)
                instructions(choices, rows)
            } else if loadFailure {
                Section {
                    Label("Einstellungen nicht lesbar", systemImage: "lock.trianglebadge.exclamationmark")
                        .foregroundStyle(Ink.warning)
                    Text("Der Schlüsselbund konnte die Einstellungen für Siri und das Widget nicht laden. Die zuletzt gespeicherten Freigaben können weiterhin gelten.")
                        .font(.callout)
                    Button("Einstellungen erneut laden") { load() }
                        .accessibilityIdentifier("drive.retry")
                    Button("Siri und Widget zurücksetzen", role: .destructive) { confirmReset = true }
                        .accessibilityIdentifier("drive.reset")
                }
                .confirmationDialog("Siri und Widget zurücksetzen?", isPresented: $confirmReset, titleVisibility: .visible) {
                    Button("Freigaben und Auswahl löschen", role: .destructive) {
                        do {
                            try DriveStore.clear()
                            sample = .overview
                            load()
                        } catch { saveFailure = true }
                    }
                    Button("Abbrechen", role: .cancel) {}
                } message: {
                    Text("Die Ansagen, Sprechnamen und die Widget-Auswahl auf diesem Gerät werden zurückgesetzt. Die Mac-Kopplung und deine Watchlist bleiben erhalten.")
                }
            } else {
                ProgressView("Watchlist wird geladen …")
            }
        }
        .scrollContentBackground(.hidden)
        .background(PhoneBackground())
        .navigationTitle("Siri & CarPlay")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: reader.link?.id, initial: true) { load() }
        .onChange(of: reader.snapshot == nil) { load() }
        .onChange(of: reader.error) { if choices == nil { load() } }
        .onChange(of: reader.snapshot?.device?.depot) {
            if reader.snapshot?.device?.depot != true {
                if sample == .holdings { sample = .overview }
                player.stop()
            }
        }
        .onChange(of: phase) {
            if phase == .active { load() }
            else { player.stop() }
        }
        .onDisappear { player.stop() }
        .confirmationDialog("Depot vorlesen?", isPresented: $confirmDepot, titleVisibility: .visible) {
            Button("Depotansage erlauben") {
                if var next = choices, reader.snapshot?.device?.depot == true {
                    next.holdings = true
                    update(next)
                }
            }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Wer Siri bei gesperrtem iPhone verwenden darf, kann die ersten Depotwerte und Kurse hören. Stückzahlen und GuV bleiben am Mac.")
        }
        .alert("Siri & CarPlay", isPresented: $saveFailure) {
            Button("Erneut versuchen") { load() }
        } message: {
            Text("Auf den Schlüsselbund konnte nicht zugegriffen werden. Es gelten weiterhin die zuletzt gespeicherten Freigaben.")
        }
    }

    private func load() {
        guard let id = reader.link?.id else { choices = nil; loadFailure = false; return }
        do {
            let stored = try DriveStore.read(source: id)
            loadFailure = false
            if let stored { choices = stored }
            else if let snapshot = reader.snapshot { choices = .suggestion(for: id, snapshot: snapshot) }
            else if reader.error != nil { choices = DriveSelection(source: id) }
            else { choices = nil }
        } catch {
            player.stop()
            choices = nil
            loadFailure = true
        }
    }

    private func update(_ draft: DriveSelection) {
        player.stop()
        var next = draft
        if !next.voice { next.holdings = false }
        do {
            try DriveStore.save(next)
            choices = next
            if !next.holdings && sample == .holdings { sample = .overview }
        } catch { saveFailure = true }
    }

    private func voice(_ value: Binding<DriveSelection>, _ rows: [Quote]) -> some View {
        let selection = value.wrappedValue
        return Section {
            Toggle(isOn: value.voice) {
                Label("Kurse mit Siri", systemImage: "waveform")
            }
            .accessibilityIdentifier("drive.voice")
            NavigationLink {
                DriveListEditor(selection: value)
            } label: {
                VStack(alignment: .leading, spacing: 5) {
                    Text(selection.group.map { "Mac-Liste · " + $0 } ?? "Meine Auswahl")
                        .foregroundStyle(Ink.bright)
                    Text(rows.isEmpty ? "Titel wählen" : summary(rows, count: selection.count))
                        .font(.subheadline).foregroundStyle(Ink.accent)
                        .lineLimit(2)
                }
                .padding(.vertical, 3)
            }
            .accessibilityIdentifier("drive.list")
            if selection.voice {
                let samples = DriveRequest.samples(rows: rows.count, depot: selection.holdings && reader.snapshot?.device?.depot == true)
                let current = samples.contains(sample) ? sample : samples.first ?? .overview
                if !rows.isEmpty {
                    Text("„Siri, lies meine Kurse mit Kerzen Watch.“")
                        .font(.body.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                } else if current == .holdings {
                    Text("„Siri, lies mein Depot mit Kerzen Watch.“")
                        .font(.body.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                }
                if samples.count > 1 {
                    Picker("Hörprobe", selection: Binding(get: { current }, set: { sample = $0 })) {
                        Text("Liste").tag(DriveRequest.overview)
                        if samples.contains(.movers) { Text("Bewegung").tag(DriveRequest.movers) }
                        if samples.contains(.holdings) { Text("Depot").tag(DriveRequest.holdings) }
                    }
                    .pickerStyle(.segmented)
                }
                Button {
                    if player.busy { player.stop() }
                    else { player.play(current, source: selection.source) }
                } label: {
                    Label(player.busy ? "Stoppen" : "Jetzt anhören",
                          systemImage: player.busy ? "stop.fill" : "play.fill")
                        .font(.headline)
                        .frame(maxWidth: .infinity, minHeight: 40)
                }
                .disabled(samples.isEmpty)
                .onChange(of: current) { player.stop() }
                .accessibilityIdentifier("drive.listen")
                if let line = player.failure ?? player.line {
                    Text(line).font(.callout)
                        .foregroundStyle(player.failure == nil ? Ink.bright : Ink.warning)
                        .textSelection(.enabled).accessibilityIdentifier("drive.answer")
                }
            }
        } header: {
            Text("Sprachsteuerung")
        } footer: {
            Text("Bei aktivierter Siri-Abfrage können auch andere Personen in Hörweite die ausgewählten Kurse hören, selbst wenn das iPhone gesperrt ist.")
        }
    }

    private func summary(_ rows: [Quote], count: Int) -> String {
        let titles = rows.prefix(count).map(\.name).joined(separator: "  ·  ")
        return rows.count > count ? "\(titles)  + \(rows.count - count) weitere" : titles
    }

    private func widget(_ value: Binding<DriveSelection>) -> some View {
        let selected = value.wrappedValue
        let quote = reader.snapshot?.quote(for: selected.widgetID)
        return Section {
            Toggle(isOn: value.widget) {
                Label("Kurs im Blick", systemImage: "car.side")
            }
            .disabled(quote == nil && !selected.widget)
            .accessibilityIdentifier("drive.widget")
            NavigationLink {
                DriveWidgetPicker(selection: value)
            } label: {
                LabeledContent("Widget-Titel", value: quote?.name ?? "Auswählen")
            }
            .accessibilityIdentifier("drive.widgetPicker")
            if let quote, let snapshot = reader.snapshot {
                DriveCardExample(quote: quote, date: snapshot.date, offline: reader.cached)
            }
            DisclosureGroup("Widget hinzufügen") {
                Text("Im Stand die iPhone-Einstellungen öffnen. Unter „Allgemein“ → „CarPlay“ dein Auto wählen. Unter „Widgets“ auf „Widgets hinzufügen“ tippen und kerzen-watch wählen.")
                Text("Auf dem iPhone kannst du das Widget auch direkt zum Home-Bildschirm hinzufügen.")
            }
            .font(.callout)
        } header: {
            Text("CarPlay & Home-Bildschirm")
        } footer: {
            Text("Das Widget zeigt nur den gewählten Titel, auch bei gesperrtem Gerät. iOS bestimmt die Aktualisierung. Die Uhrzeit ist der Abruf vom Mac. Ab iOS 26 auch in CarPlay.")
        }
    }

    private func options(_ value: Binding<DriveSelection>, _ rows: [Quote]) -> some View {
        let selected = value.wrappedValue
        return Section {
            Stepper(value: value.count, in: 1...5) {
                LabeledContent("Titel je Ansage", value: "\(selected.count)")
            }
            .accessibilityIdentifier("drive.count")
            Picker("Vorlesen", selection: value.detail) {
                ForEach(DriveSelection.Detail.allCases, id: \.self) { item in
                    Text(item.rawValue).tag(item)
                }
            }
            .accessibilityIdentifier("drive.detail")
            if !rows.isEmpty {
                NavigationLink("Aussprache anpassen") {
                    DriveAliases(selection: value)
                }
                .accessibilityIdentifier("drive.aliases")
            }
            Toggle(isOn: Binding(get: { selected.holdings }, set: { enabled in
                if enabled { confirmDepot = true }
                else { value.holdings.wrappedValue = false }
            })) {
                Label("Depot vorlesen", systemImage: "briefcase")
            }
            .disabled(!selected.voice || (!selected.holdings && reader.snapshot?.device?.depot != true))
            .accessibilityIdentifier("drive.holdings")
        } header: {
            Text("Ansage anpassen")
        } footer: {
            Text(reader.snapshot?.device?.depot == true
                 ? "Das Depot ist ein eigener Befehl. Die normale Ansage bleibt bei deiner Auswahl."
                 : "Für die Depotansage muss der Mac das Depot für dieses iPhone freigeben.")
        }
    }

    private func instructions(_ selected: DriveSelection, _ rows: [Quote]) -> some View {
        Section("Mit Siri ausprobieren") {
            Label("Lies meine Kurse mit Kerzen Watch", systemImage: "list.bullet")
            if let row = rows.first {
                Label("Kurs von \(selected.displayName(row)) mit Kerzen Watch", systemImage: "chart.xyaxis.line")
            }
            Label("Was bewegt sich bei Kerzen Watch?", systemImage: "arrow.up.arrow.down")
            if selected.holdings {
                Label("Lies mein Depot mit Kerzen Watch", systemImage: "briefcase")
            }
            ShortcutsLink()
        }
        .font(.callout)
    }
}

private struct DriveCardExample: View {
    let quote: Quote
    let date: Date
    let offline: Bool
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 12))
                                                : AnyLayout(HStackLayout(spacing: 17))
        layout { card; note }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 6)
    }

    private var card: some View {
        let state: DriveCard = offline ? .unavailable(.offline)
            : DriveCard.timeline(quote: DriveQuote(quote), fetched: date, now: .now).first?.1 ?? .unavailable(.old)
        return CourseCard(card: state) {
            Button { reader.retry() } label: { CardReloadGlyph() }
                .buttonStyle(.plain)
                .accessibilityLabel("Kurs aktualisieren")
                .accessibilityIdentifier("drive.refresh")
        }
        .padding(14).frame(width: 158, height: 158)
        .background(Ink.base, in: .rect(cornerRadius: 24))
        .overlay(RoundedRectangle(cornerRadius: 24).stroke(Ink.line, lineWidth: 0.6))
    }

    private var note: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Vorschau").font(.subheadline.weight(.semibold))
            Text("Der Kreispfeil ruft den Kurs erneut ab.")
                .font(.footnote).foregroundStyle(Ink.muted)
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}
