import SwiftUI

struct PhoneSettings: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @AppStorage("appearance") private var appearance = Appearance.dark
    @AppStorage("showSparks") private var sparks = true
    @AppStorage("watch.order") private var order = WatchOrder.original
    @State private var confirm = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack(spacing: 12) {
                        Image(systemName: "desktopcomputer")
                            .font(.title2).foregroundStyle(Ink.accent)
                            .frame(width: 46, height: 46).background(Ink.selected, in: .rect(cornerRadius: 13))
                        VStack(alignment: .leading, spacing: 5) {
                            Text(reader.link?.host ?? "Mac")
                                .font(.subheadline.weight(.semibold))
                                .lineLimit(3).minimumScaleFactor(0.75)
                                .privacySensitive()
                            SourceLabel(list: true)
                        }
                    }
                    if let info = reader.snapshot?.device {
                        Label(info.title, systemImage: "briefcase")
                            .font(.subheadline)
                            .accessibilityIdentifier("settings.device")
                    }
                    if let error = reader.error {
                        Text(error.localizedDescription).font(.footnote).foregroundStyle(Ink.warning)
                    }
                    Button {
                        reader.retry()
                    } label: {
                        HStack {
                            Label("Jetzt aktualisieren", systemImage: "arrow.clockwise")
                            Spacer()
                            if reader.fetching { ProgressView() }
                        }
                    }
                    .accessibilityIdentifier("settings.refresh")
                } header: {
                    Text("Mac-Verbindung")
                } footer: {
                    Text("Die Uhrzeit zeigt den letzten Abruf vom Mac. Die Depot-Watchlist gibst du dort unter „Mobilgeräte verbinden“ für diese Gerätenummer frei.")
                }
                Section {
                    NavigationLink {
                        DrivePanel()
                    } label: {
                        Label("Siri & CarPlay", systemImage: "car.side")
                    }
                    .accessibilityIdentifier("settings.drive")
                }
                Section("Darstellung") {
                    Picker("Erscheinungsbild", selection: $appearance) {
                        ForEach(Appearance.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                    }
                    .accessibilityIdentifier("settings.appearance")
                    Toggle("Tagesverläufe", isOn: $sparks)
                        .accessibilityIdentifier("settings.sparks")
                    Picker("Sortierung", selection: $order) {
                        ForEach(WatchOrder.allCases, id: \.self) { Text($0.title).tag($0) }
                    }
                }
                ChartPreferences()
                Section {
                    NavigationLink {
                        PairView(pairing: Pairing(host: reader.link?.host ?? ""))
                    } label: {
                        Label("Neu koppeln", systemImage: "qrcode.viewfinder")
                    }
                    Button("Von diesem Mac trennen", role: .destructive) { confirm = true }
                        .accessibilityIdentifier("settings.disconnect")
                } header: {
                    Text("Verbindung")
                } footer: {
                    Text("Kurse und Charts kommen über Tailscale vom Mac. Die Watch übernimmt Kurse und Favoriten vom iPhone. Chartverlauf und Zeichnungen bleiben auf diesem Gerät.")
                }
                Section {
                    HStack {
                        Brand().frame(width: 32, height: 32)
                            .background(Ink.selected, in: .rect(cornerRadius: 9))
                        Text("kerzen-watch").font(.headline)
                        Spacer()
                        let info = Bundle.main.infoDictionary
                        let version = info?["CFBundleShortVersionString"] as? String ?? ""
                        let build = info?["CFBundleVersion"] as? String ?? ""
                        Text("\(version) (\(build))").foregroundStyle(Ink.muted)
                    }
                }
            }
            .navigationTitle("Einstellungen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { dismiss() }
                        .accessibilityIdentifier("settings.done")
                }
            }
            .scrollContentBackground(.hidden)
            .background(PhoneBackground())
            .alert("Verbindung löschen?", isPresented: $confirm) {
                Button("Verbindung und Kurse löschen", role: .destructive) {
                    Task { await reader.disconnect() }
                }
                Button("Abbrechen", role: .cancel) {}
            } message: {
                Text("Favoriten, Zeichnungen und Chartverlauf werden auf diesem Gerät gelöscht. Für die nächste Kopplung brauchst du einen neuen Code vom Mac.")
            }
        }
        .preferredColorScheme(appearance.scheme)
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
        Section("Chart") {
            Picker("Darstellung", selection: $plot) {
                ForEach(PlotType.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("chart.style")
            Toggle("Volumen", isOn: $volume).accessibilityIdentifier("chart.volume")
            Toggle("Indikatoren vom Mac", isOn: $studies).accessibilityIdentifier("chart.studies")
        }
        Section {
            Toggle("EMA 20", isOn: $ema20).accessibilityIdentifier("chart.ema20")
            Toggle("SMA 50", isOn: $sma50).accessibilityIdentifier("chart.sma50")
            Toggle("RSI 14", isOn: $rsi14).accessibilityIdentifier("chart.rsi14")
        } header: {
            Text("Zusätzliche Indikatoren")
        } footer: {
            Text("Dieses Gerät berechnet die Indikatoren aus den gelieferten Schlusskursen. Dafür sind je nach Indikator mindestens 20, 50 oder 15 Kerzen nötig.")
        }
    }
}
