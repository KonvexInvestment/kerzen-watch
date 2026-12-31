import SwiftUI

struct PhoneSettings: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @AppStorage("appearance") private var appearance = Appearance.dark
    @AppStorage("showSparks") private var sparks = true
    @AppStorage("watch.order") private var order = WatchOrder.original
    @AppStorage(KeepsScreenOn.key) private var awake = false
    @AppStorage("chart.style") private var plot = PlotType.candles
    @State private var confirm = false
    @State private var refreshing = false

    var body: some View {
        NavigationStack {
            Form {
                SwiftUI.Group {
                    display
                    areas
                    connection
                    about
                    Section {
                        Button("Von diesem Mac trennen", role: .destructive) { confirm = true }
                            .foregroundStyle(Ink.down)
                            .accessibilityIdentifier("settings.disconnect")
                    }
                }
                .settingsRows()
            }
            .settingsForm("Einstellungen")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { dismiss() }
                        .accessibilityIdentifier("settings.done")
                }
            }
            .alert("Von diesem Mac trennen?", isPresented: $confirm) {
                Button("Trennen", role: .destructive) {
                    Task { await reader.disconnect() }
                }
                Button("Abbrechen", role: .cancel) {}
            } message: {
                Text("Zeichnungen, Favoriten, Verlauf und die Siri-Auswahl werden auf diesem Gerät gelöscht. Für die nächste Kopplung brauchst du einen neuen Code vom Mac.")
            }
        }
        .preferredColorScheme(appearance.scheme)
        .sheetSurface()
    }

    private var display: some View {
        Section {
            AppearancePicker(selection: $appearance)
                .accessibilityIdentifier("settings.appearance")
            Toggle("Tagesverläufe in der Liste", isOn: $sparks)
                .accessibilityIdentifier("settings.sparks")
            Picker("Sortierung", selection: $order) {
                ForEach(WatchOrder.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            .tint(Ink.muted)
            Toggle(isOn: $awake) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Bildschirm anlassen")
                    Text("Gilt im Raster und im Vollbild. Das kostet Akku.")
                        .font(.footnote).foregroundStyle(Ink.muted)
                }
            }
            .accessibilityIdentifier("settings.awake")
        } header: {
            SettingsTitle("Darstellung")
        }
    }

    private var areas: some View {
        Section {
            NavigationLink {
                ChartSettings()
            } label: {
                LabeledContent("Chart") { Text(plot.rawValue).foregroundStyle(Ink.muted) }
            }
            .accessibilityIdentifier("settings.chart")
            NavigationLink("Siri & CarPlay") { DrivePanel() }
                .accessibilityIdentifier("settings.drive")
        }
    }

    private var connection: some View {
        Section {
            HStack(spacing: Space.medium) {
                VStack(alignment: .leading, spacing: Space.tight) {
                    Text(reader.link?.host ?? "Mac")
                        .lineLimit(3).minimumScaleFactor(0.75)
                        .privacySensitive()
                    SourceLabel(list: true)
                }
                Spacer(minLength: 0)
                Button(action: refresh) {
                    ZStack {
                        if refreshing { ProgressView() }
                        else { Image(systemName: "arrow.clockwise").fontWeight(.medium) }
                    }
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Ink.bright)
                .padding(.trailing, -Space.medium)
                .accessibilityLabel("Jetzt aktualisieren")
                .accessibilityIdentifier("settings.refresh")
            }
            if let error = reader.error {
                Label(error.localizedDescription, systemImage: "exclamationmark.circle")
                    .font(.subheadline).foregroundStyle(Ink.warning)
            }
            if let info = reader.snapshot?.device {
                LabeledContent("Gerät \(info.number)") {
                    Text(info.depot ? "Depot freigegeben" : "Depot nicht freigegeben")
                        .foregroundStyle(Ink.muted)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(info.title)
                .accessibilityIdentifier("settings.device")
            }
            NavigationLink("Neu koppeln") {
                PairView(pairing: Pairing(host: reader.link?.host ?? ""))
            }
            .accessibilityIdentifier("settings.pair")
        } header: {
            SettingsTitle("Mac-Verbindung")
        } footer: {
            if let info = reader.snapshot?.device, !info.depot {
                SettingsNote("Dein Depot gibst du am Mac unter „Mobilgeräte verbinden“ für Gerät \(info.number) frei.")
            }
        }
    }

    private var about: some View {
        Section {
            let info = Bundle.main.infoDictionary
            let version = info?["CFBundleShortVersionString"] as? String ?? ""
            let build = info?["CFBundleVersion"] as? String ?? ""
            LabeledContent("Version") {
                Text("\(version) (\(build))").monospacedDigit().foregroundStyle(Ink.muted)
            }
        } header: {
            SettingsTitle("Über kerzen-watch")
        } footer: {
            SettingsNote("Kurse kommen über Tailscale vom Mac. Die Apple Watch übernimmt sie samt Favoriten vom iPhone. Chartverlauf und Zeichnungen bleiben auf diesem Gerät.")
        }
    }

    /// Der Reader fragt laufend ab. Das Rad dreht deshalb nur nach einem Tipp.
    private func refresh() {
        guard !refreshing else { return }
        refreshing = true
        reader.retry()
        Task {
            repeat { try? await Task.sleep(for: .milliseconds(500)) } while reader.fetching
            refreshing = false
        }
    }
}

/// Zeigt jede Wahl so, wie die Watchlist danach aussieht.
private struct AppearancePicker: View {
    @Binding var selection: Appearance
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let large = typeSize.isAccessibilitySize
        let layout = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.small))
                           : AnyLayout(HStackLayout(spacing: Space.medium))
        layout {
            ForEach(Appearance.allCases, id: \.self) { item in
                choice(item, large: large)
            }
        }
        .padding(.vertical, Space.small)
        .alignmentGuide(.listRowSeparatorLeading) { _ in 0 }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Erscheinungsbild")
        .sensoryFeedback(.selection, trigger: selection)
    }

    private func choice(_ item: Appearance, large: Bool) -> some View {
        let on = item == selection
        let layout = large ? AnyLayout(HStackLayout(spacing: Space.medium))
                           : AnyLayout(VStackLayout(spacing: Space.small))
        return Button { selection = item } label: {
            layout {
                AppearanceSample(item: item)
                    .frame(width: large ? 84 : nil, height: 64)
                    .frame(maxWidth: large ? nil : .infinity)
                    .overlay {
                        RoundedRectangle(cornerRadius: Space.controlRadius)
                            .strokeBorder(on ? Ink.bright : Ink.line, lineWidth: on ? 2 : 1)
                    }
                Text(item.title)
                    .font(.subheadline.weight(on ? .semibold : .regular))
                    .foregroundStyle(on ? Ink.bright : Ink.muted)
                    .lineLimit(1).minimumScaleFactor(0.7)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

private struct AppearanceSample: View {
    let item: Appearance

    var body: some View {
        SwiftUI.Group {
            switch item {
            case .dark: row.environment(\.colorScheme, .dark)
            case .light: row.environment(\.colorScheme, .light)
            case .system:
                row.environment(\.colorScheme, .light)
                    .overlay {
                        row.environment(\.colorScheme, .dark)
                            .mask(alignment: .trailing) {
                                GeometryReader { geo in
                                    Rectangle().frame(width: geo.size.width / 2)
                                        .frame(maxWidth: .infinity, alignment: .trailing)
                                }
                            }
                    }
            }
        }
        .clipShape(.rect(cornerRadius: Space.controlRadius))
        .accessibilityHidden(true)
    }

    private var row: some View {
        ZStack {
            Ink.base
            Sparkline(values: [3, 4.2, 3.6, 5, 4.6, 6.4, 6, 7.6], color: Ink.up)
                .padding(.horizontal, Space.medium).padding(.vertical, 18)
        }
    }
}

private struct ChartSettings: View {
    var body: some View {
        Form { ChartPreferences() }
            .settingsForm("Chart")
    }
}

struct ChartPreferences: View {
    @AppStorage("chart.style") private var plot = PlotType.candles
    @AppStorage("chart.volume") private var volume = true
    @AppStorage("chart.studies") private var studies = true
    @AppStorage("chart.ema20") private var ema20 = false
    @AppStorage("chart.sma50") private var sma50 = false
    @AppStorage("chart.rsi14") private var rsi14 = false

    var body: some View {
        SwiftUI.Group {
            Section {
                Picker("Darstellung", selection: $plot) {
                    ForEach(PlotType.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("chart.style")
                Toggle("Volumen", isOn: $volume).accessibilityIdentifier("chart.volume")
                Toggle("Indikatoren vom Mac", isOn: $studies).accessibilityIdentifier("chart.studies")
            } header: {
                SettingsTitle("Darstellung")
            }
            Section {
                indicator("Exponentieller Durchschnitt", "EMA 20", $ema20).accessibilityIdentifier("chart.ema20")
                indicator("Einfacher Durchschnitt", "SMA 50", $sma50).accessibilityIdentifier("chart.sma50")
                indicator("Relative Stärke", "RSI 14", $rsi14).accessibilityIdentifier("chart.rsi14")
            } header: {
                SettingsTitle("Zusätzliche Indikatoren")
            } footer: {
                SettingsNote("Dieses Gerät rechnet sie aus den Schlusskursen. Nötig sind mindestens 20, 50 oder 15 Kerzen.")
            }
        }
        .settingsRows()
    }

    private func indicator(_ title: String, _ short: String, _ value: Binding<Bool>) -> some View {
        Toggle(isOn: value) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(short).font(.footnote).foregroundStyle(Ink.muted)
            }
        }
    }
}

struct SettingsTitle: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.subheadline.weight(.medium)).foregroundStyle(Ink.muted).textCase(nil)
    }
}

struct SettingsNote: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.footnote).foregroundStyle(Ink.muted).padding(.bottom, Space.small)
    }
}

extension View {
    /// Ruhige Zeilenflächen statt der grauen Systemkästen.
    func settingsRows() -> some View {
        listRowBackground(Ink.panel).listRowSeparatorTint(Ink.line)
    }

    /// Formulare und Listen auf dem Grund der App.
    func settingsForm(_ title: String) -> some View {
        scrollContentBackground(.hidden)
            .background(PhoneBackground())
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
    }
}
