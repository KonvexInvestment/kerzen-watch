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
        .sheetSurface()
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
    @State private var sample = DriveRequest.overview

    var body: some View {
        Form {
            SwiftUI.Group {
                if let choices, choices.source == reader.link?.id {
                    let binding = Binding(get: { self.choices ?? choices }, set: update)
                    let rows = reader.snapshot.map { choices.rows(in: $0) } ?? []
                    voice(binding, rows)
                    if choices.voice { trial(choices, rows) }
                    widget(binding)
                } else if loadFailure {
                    recovery
                } else {
                    ProgressView("Watchlist wird geladen …")
                }
            }
            .settingsRows()
        }
        .settingsForm("Siri & CarPlay")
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

    private var recovery: some View {
        Section {
            Label("Einstellungen nicht lesbar", systemImage: "lock.trianglebadge.exclamationmark")
                .foregroundStyle(Ink.warning)
            Text("Der Schlüsselbund konnte die Einstellungen für Siri und das Widget nicht laden. Die zuletzt gespeicherten Freigaben können weiterhin gelten.")
                .font(.subheadline).foregroundStyle(Ink.muted)
            Button("Einstellungen erneut laden") { load() }
                .foregroundStyle(Ink.accent)
                .accessibilityIdentifier("drive.retry")
            Button("Siri und Widget zurücksetzen", role: .destructive) { confirmReset = true }
                .foregroundStyle(Ink.down)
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
    }

    private func voice(_ value: Binding<DriveSelection>, _ rows: [Quote]) -> some View {
        let selection = value.wrappedValue
        return Section {
            Toggle("Kurse mit Siri", isOn: value.voice)
                .accessibilityIdentifier("drive.voice")
            NavigationLink {
                DriveListEditor(selection: value)
            } label: {
                DriveRow(title: selection.group.map { "Mac-Liste „\($0)“" } ?? "Meine Auswahl",
                         detail: rows.isEmpty ? "Titel wählen" : summary(rows, count: selection.count))
            }
            .accessibilityIdentifier("drive.list")
            if selection.voice {
                NavigationLink {
                    DriveAnnouncement(selection: value)
                } label: {
                    DriveRow(title: "Ansage anpassen",
                             detail: (selection.count == 1 ? "1 Titel, " : "Bis zu \(selection.count) Titel, ")
                                 + selection.detail.rawValue + (selection.holdings ? ", mit Depot" : ""))
                }
                .accessibilityIdentifier("drive.announcement")
            }
        } header: {
            SettingsTitle("Siri")
        } footer: {
            SettingsNote("Siri antwortet auch bei gesperrtem iPhone. Dann können andere in Hörweite die ausgewählten Kurse abfragen und mithören.")
        }
    }

    private func summary(_ rows: [Quote], count: Int) -> String {
        let titles = rows.prefix(count).map(\.name).joined(separator: ", ")
        return rows.count > count ? "\(titles) und \(rows.count - count) weitere" : titles
    }

    /// Satz und Hörprobe gehören zusammen: Der gewählte Befehl steht genau so
    /// da, wie Siri ihn versteht (siehe DriveShortcuts).
    @ViewBuilder private func trial(_ selection: DriveSelection, _ rows: [Quote]) -> some View {
        let samples = DriveRequest.samples(rows: rows.count, depot: selection.holdings && reader.snapshot?.device?.depot == true)
        if let first = samples.first {
            let current = samples.contains(sample) ? sample : first
            Section {
                if samples.count > 1 {
                    Picker("Hörprobe", selection: Binding(get: { current }, set: { sample = $0 })) {
                        Text("Liste").tag(DriveRequest.overview)
                        if samples.contains(.movers) { Text("Bewegung").tag(DriveRequest.movers) }
                        if samples.contains(.holdings) { Text("Depot").tag(DriveRequest.holdings) }
                    }
                    .pickerStyle(.segmented)
                }
                Text(phrase(current)).fontWeight(.medium)
                    .fixedSize(horizontal: false, vertical: true)
                Button {
                    if player.busy { player.stop() }
                    else { player.play(current, source: selection.source) }
                } label: {
                    Label(player.busy ? "Stoppen" : "Jetzt anhören",
                          systemImage: player.busy ? "stop.fill" : "play.fill")
                        .fontWeight(.medium).foregroundStyle(Ink.accent)
                }
                .alignmentGuide(.listRowSeparatorLeading) { _ in 0 }
                .onChange(of: current) { player.stop() }
                .accessibilityIdentifier("drive.listen")
                if let line = player.failure ?? player.line {
                    Text(line).font(.subheadline)
                        .foregroundStyle(player.failure == nil ? Ink.muted : Ink.warning)
                        .textSelection(.enabled).accessibilityIdentifier("drive.answer")
                }
            } header: {
                SettingsTitle("Ausprobieren")
            } footer: {
                if let row = rows.first {
                    SettingsNote("Einzelner Titel: „Siri, Kurs von \(selection.displayName(row)) mit Kerzen Watch.“")
                }
            }
        }
    }

    private func phrase(_ request: DriveRequest) -> String {
        switch request {
        case .movers: "„Siri, was bewegt sich bei Kerzen Watch?“"
        case .holdings: "„Siri, lies mein Depot mit Kerzen Watch.“"
        default: "„Siri, lies meine Kurse mit Kerzen Watch.“"
        }
    }

    private func widget(_ value: Binding<DriveSelection>) -> some View {
        let selected = value.wrappedValue
        let quote = reader.snapshot?.quote(for: selected.widgetID)
        return Section {
            Toggle("Kurs im Blick", isOn: value.widget)
                .disabled(quote == nil && !selected.widget)
                .accessibilityIdentifier("drive.widget")
            NavigationLink {
                DriveWidgetPicker(selection: value)
            } label: {
                LabeledContent("Widget-Titel") {
                    Text(quote?.name ?? "Auswählen").foregroundStyle(Ink.muted)
                }
            }
            .accessibilityIdentifier("drive.widgetPicker")
            if let quote, let snapshot = reader.snapshot {
                DriveCardExample(quote: quote, date: snapshot.date, offline: reader.cached)
            }
            NavigationLink("Widget hinzufügen") { DriveWidgetGuide() }
                .accessibilityIdentifier("drive.widgetGuide")
        } header: {
            SettingsTitle("Widget für Home-Bildschirm und CarPlay")
        } footer: {
            SettingsNote("Das Widget zeigt nur diesen Titel, auch bei gesperrtem Gerät. Wann es neue Kurse lädt, bestimmt iOS.")
        }
    }
}

private struct DriveWidgetGuide: View {
    var body: some View {
        Form {
            SwiftUI.Group {
                Section {
                    NumberedStep(1, "Eine freie Stelle auf dem Home-Bildschirm gedrückt halten.")
                    NumberedStep(2, "„Bearbeiten“ und dann „Widget hinzufügen“ antippen.")
                    NumberedStep(3, "Nach kerzen\u{2011}watch suchen und „Kurs im Blick“ hinzufügen.")
                } header: {
                    SettingsTitle("Home-Bildschirm")
                }
                Section {
                    NumberedStep(1, "Im Stand am iPhone „Einstellungen“ → „Allgemein“ → „CarPlay“ öffnen.")
                    NumberedStep(2, "Dein Auto wählen und „Widgets“ antippen.")
                    NumberedStep(3, "„Widgets hinzufügen“ antippen und kerzen\u{2011}watch wählen.")
                } header: {
                    SettingsTitle("CarPlay ab iOS 26")
                }
            }
            .settingsRows()
        }
        .settingsForm("Widget hinzufügen")
    }
}

/// Titel mit erklärender zweiter Zeile.
struct DriveRow: View {
    let title: String
    let detail: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).foregroundStyle(Ink.bright)
            Text(detail).font(.subheadline).foregroundStyle(Ink.muted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

private struct DriveCardExample: View {
    let quote: Quote
    let date: Date
    let offline: Bool
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.medium))
                                                : AnyLayout(HStackLayout(spacing: Space.edge))
        layout { card; note }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, Space.small)
            .alignmentGuide(.listRowSeparatorLeading) { _ in 0 }
    }

    private var card: some View {
        let entries = offline ? DriveCard.offline(quote: DriveQuote(quote), fetched: date, now: .now)
            : DriveCard.timeline(quote: DriveQuote(quote), fetched: date, now: .now)
        return CourseCard(card: entries.first?.1 ?? .unavailable(.old)) {
            Button { reader.retry() } label: { CardReloadGlyph() }
                .buttonStyle(.plain)
                .accessibilityLabel("Kurs aktualisieren")
                .accessibilityIdentifier("drive.refresh")
        }
        .padding(Space.edge).frame(width: 158, height: 158)
        .background(CardInk.ground, in: .rect(cornerRadius: 24))
        .overlay(RoundedRectangle(cornerRadius: 24).strokeBorder(Ink.line, lineWidth: 1))
    }

    private var note: some View {
        Text("„Abruf“ ist der letzte Stand vom Mac. Der Pfeil lädt den Kurs neu.")
            .font(.footnote).foregroundStyle(Ink.muted)
        .fixedSize(horizontal: false, vertical: true)
    }
}
