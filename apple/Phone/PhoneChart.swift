import SwiftUI

struct PhoneChart: View {
    @Environment(Reader.self) private var reader
    @Environment(\.verticalSizeClass) private var heightClass
    let wide: Bool
    var toggleSidebar: (() -> Void)?
    @State private var window = ChartWindow()
    @State private var drawing = DrawingSession()
    @State private var expanded = false
    @State private var settings = false
    @State private var search = false
    @State private var fullscreenSearch = false
    @AppStorage("chart.style") private var plot = PlotType.candles
    @AppStorage("chart.volume") private var volume = true
    @AppStorage("chart.studies") private var studies = true
    @AppStorage("chart.ema20") private var ema20 = false
    @AppStorage("chart.sma50") private var sma50 = false
    @AppStorage("chart.rsi14") private var rsi14 = false

    private var chart: Series? {
        var local: [LocalStudy] = []
        if ema20 { local.append(.ema20) }
        if sma50 { local.append(.sma50) }
        if rsi14 { local.append(.rsi14) }
        return reader.chart?.displaying(mac: studies, local: local)
    }

    @State private var initialCount = 52
    private var landscape: Bool { heightClass == .compact }

    var body: some View {
        GeometryReader { geo in
            if landscape {
                immersive(height: geo.size.height, compact: true, covers: false)
            } else {
                detail(height: geo.size.height)
            }
        }
        .onGeometryChange(for: Int.self) { proxy in
            let width = proxy.size.width
            return width < 450 ? 52 : max(64, min(160, Int((width - 100) / 5.5)))
        } action: { count in
            let automatic = window.count == initialCount && window.through == nil && window.inspection == nil
            initialCount = count
            if automatic { window = ChartWindow(count: count) }
        }
        .background(PhoneBackground())
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if let toggleSidebar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Seitenleiste umschalten", systemImage: "sidebar.left", action: toggleSidebar)
                        .tint(Ink.bright)
                        .accessibilityIdentifier("chart.sidebar")
                        .keyboardShortcut("s", modifiers: [.control, .command])
                }
            }
            ToolbarItem(placement: .principal) {
                HStack(spacing: 10) {
                    Button { search = true } label: {
                        HStack(spacing: 5) {
                            Text(reader.chart?.title ?? reader.current?.name ?? "Chart").font(.headline)
                            Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
                                .foregroundStyle(Ink.muted)
                        }
                        .foregroundStyle(Ink.bright)
                    }
                    .accessibilityLabel("Symbol wechseln")
                    .accessibilityIdentifier("chart.symbol")
                    .keyboardShortcut("f", modifiers: .command)
                    // Quer fehlt der große Kurs, dort steht er neben dem Titel.
                    if landscape, let row = reader.current {
                        Text(row.priceText).font(.headline).monospacedDigit()
                            .foregroundStyle(row.stale ? Ink.warning : Ink.bright)
                        ChangeBadge(quote: row)
                    }
                }
                .lineLimit(1).minimumScaleFactor(0.65)
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                if let row = reader.current {
                    FavoriteAction(row: row)
                        .labelStyle(.iconOnly)
                        .tint(reader.favorites.contains(row.id) ? Ink.star : Ink.bright)
                }
                Button("Chart einstellen", systemImage: "slider.horizontal.3") { settings = true }
                    .tint(Ink.bright)
                    .accessibilityIdentifier("chart.settings")
            }
        }
        .onChange(of: reader.selection, initial: true) {
            drawing = DrawingSession()
            window = ChartWindow(count: initialCount)
        }
        .sheet(isPresented: $settings) { ChartOptions().driveLinkTarget() }
        .sheet(isPresented: $search) { SymbolSearch().driveLinkTarget() }
        .fullScreenCover(isPresented: $expanded) {
            GeometryReader { geo in
                immersive(height: geo.size.height, compact: geo.size.height < 500, covers: true)
            }
            .background(Ink.base.ignoresSafeArea())
            .keepsScreenOn()
            .privacySensitive()
            .sheet(isPresented: $fullscreenSearch) { SymbolSearch().driveLinkTarget() }
            .driveLinkTarget()
        }
    }

    private func detail(height: CGFloat) -> some View {
        let series = chart
        return ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                let offline = reader.error != nil && series != nil
                if let quote = reader.current {
                    QuoteHeader(quote: quote, showsSource: !offline)
                } else if !offline, series != nil, let note = reader.snapshot?.note {
                    // Ohne Kurszeile fehlte dem gespeicherten Chart sein Stand.
                    HStack(spacing: 10) {
                        SourceLabel()
                        Text(note).font(.caption).foregroundStyle(Ink.muted)
                    }
                }
                if offline {
                    RetryNotice().padding(.vertical, Space.small)
                }
                IntervalStrip().padding(.top, Space.small)
                if let series, !series.bars.isEmpty {
                    let time = window.readingTime(in: series.bars)
                    readout(series, time: time)
                    InteractivePlot(series: series, drawing: $drawing, window: $window, plot: plot,
                                    volume: volume, initialCount: initialCount)
                        .frame(height: max(265, height * (wide ? 0.58 : 0.46)))
                        .padding(.top, Space.small)
                    PlotControls(series: series, drawing: $drawing, window: $window, plot: $plot) { expanded = true }
                        .padding(.vertical, Space.tight)
                    ChartRule()
                    ChartNavigation()
                    ChartRule()
                    if !series.studies.isEmpty {
                        StudyPanel(series: series, window: window, time: time)
                            .padding(.top, Space.small)
                        ChartRule()
                    }
                    if let row = reader.current {
                        QuoteAnalysis(row: row, series: series, window: window)
                    }
                } else {
                    EmptyChart()
                    ChartNavigation()
                }
            }
            .padding(.horizontal, wide ? 24 : 16)
            .padding(.top, 4).padding(.bottom, 28)
        }
        .scrollBounceBehavior(.basedOnSize)
        .refreshable { await reader.refresh() }
    }

    @ViewBuilder private func readout(_ series: Series, time: Int64?, compact: Bool = false) -> some View {
        if drawing.tool == nil {
            ChartReadout(series: series, time: time, inspecting: window.inspection != nil, compact: compact)
        } else {
            DrawingReadout(series: series, drawing: $drawing)
        }
    }

    /// `covers` steht für das Vollbild. Der Zustand `expanded` taugt dafür nicht:
    /// Beim Öffnen kann er hier noch alt sein, dann fehlte der Schließen-Knopf.
    private func immersive(height: CGFloat, compact: Bool, covers: Bool) -> some View {
        let series = chart
        return VStack(spacing: compact ? 2 : 4) {
            if covers {
                HStack(spacing: 8) {
                    Button { expanded = false } label: {
                        Image(systemName: "xmark").font(.body.weight(.medium))
                            .frame(width: 44, height: 44).contentShape(Rectangle())
                    }
                    .padding(.leading, -14)
                    .accessibilityLabel("Vollbild schließen")
                    .accessibilityIdentifier("chart.close")
                    .keyboardShortcut(.cancelAction)
                    Button { fullscreenSearch = true } label: {
                        HStack(spacing: 5) {
                            Text(reader.current?.name ?? reader.chart?.title ?? "Chart").font(.headline)
                            Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
                                .foregroundStyle(Ink.muted)
                        }
                        .frame(minHeight: 44).contentShape(Rectangle())
                    }
                    .accessibilityLabel("Symbol wechseln")
                    .accessibilityIdentifier("chart.fullSearch")
                    if let row = reader.current {
                        Text(row.priceText).font(.title3.weight(.semibold)).monospacedDigit()
                            .padding(.leading, Space.tight)
                            .foregroundStyle(row.stale ? Ink.warning : Ink.bright)
                        ChangeBadge(quote: row)
                    }
                    Spacer(minLength: 0)
                    if compact { ChartNavigation(compact: true) }
                    SourceLabel()
                }
                .buttonStyle(.plain)
                .lineLimit(1).minimumScaleFactor(0.65)
            }
            if compact {
                HStack(spacing: 4) {
                    IntervalStrip()
                    if !covers { SourceLabel().padding(.trailing, Space.small) }
                    if let series, !series.bars.isEmpty {
                        DrawingMenu(series: series, window: $window, drawing: $drawing)
                    }
                    PlotStyleButton(plot: $plot)
                    if !covers {
                        Button { expanded = true } label: {
                            Image(systemName: "arrow.up.left.and.arrow.down.right").chartTool()
                        }
                        .accessibilityLabel("Vollbild")
                    }
                    if window.through != nil || window.inspection != nil {
                        LatestButton(window: $window)
                    }
                }
                .buttonStyle(.plain)
            } else {
                IntervalStrip()
            }
            if let series, !series.bars.isEmpty {
                let time = window.readingTime(in: series.bars)
                readout(series, time: time, compact: compact)
                InteractivePlot(series: series, drawing: $drawing, window: $window, plot: plot,
                                volume: volume, initialCount: initialCount)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                if !compact {
                    if height > 650, let oscillator = series.studies.firstIndex(where: { !$0.overlay }) {
                        HStack(spacing: 6) {
                            Capsule().fill(Ink.studies[oscillator % Ink.studies.count]).frame(width: 12, height: 2)
                            Text(series.studies[oscillator].label).foregroundStyle(Ink.muted)
                            if let bar = series.bars.firstIndex(where: { $0.time == time }),
                               let value = series.studies[oscillator].lines.first?[bar] {
                                Text(String(format: "%.2f", value)).monospacedDigit()
                            }
                            Spacer()
                        }
                        .font(.caption)
                        Oscillator(series: series, index: oscillator, window: window)
                            .frame(height: 74)
                    }
                    PlotControls(series: series, drawing: $drawing, window: $window, plot: $plot)
                    if height > 560 {
                        ChartRule()
                        ChartNavigation()
                    }
                }
            } else {
                EmptyChart()
            }
        }
        .padding(.horizontal, wide ? 22 : 12)
        .padding(.bottom, compact ? 0 : 6)
        // Quer braucht der Chart die Höhe, sehr große Schrift ließe ihm keine.
        .dynamicTypeSize(...(compact ? DynamicTypeSize.xxLarge : .accessibility5))
    }
}

/// Der Kurs steht groß und allein, die Änderung daneben. Verbindung und
/// Hinweise folgen klein darunter.
private struct QuoteHeader: View {
    @ScaledMetric(relativeTo: .largeTitle) private var size = 44
    let quote: Quote
    /// Der Hinweis „Offline“ darunter nennt den Stand schon.
    let showsSource: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(quote.priceText)
                    .font(.system(size: size, weight: .semibold)).monospacedDigit()
                    .tracking(-0.6)
                    .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
                ChangeBadge(quote: quote, large: true)
                Spacer(minLength: 0)
            }
            .minimumScaleFactor(0.5)
            HStack(spacing: 10) {
                if showsSource { SourceLabel() }
                if quote.stale || quote.weekend {
                    Label(quote.stale ? "Kurs veraltet" : "Impliziter Wochenendkurs",
                          systemImage: quote.stale ? "clock" : "moon.stars")
                        .font(.caption).foregroundStyle(quote.stale ? Ink.warning : Ink.muted)
                }
            }
            .minimumScaleFactor(0.7)
        }
        .lineLimit(1)
        .accessibilityElement(children: .combine)
    }
}

private struct EmptyChart: View {
    @Environment(Reader.self) private var reader
    var body: some View {
        if let message = reader.chart?.status, reader.error == nil {
            if message == "lädt" {
                ProgressView("Kurs wird geladen …")
                    .frame(maxWidth: .infinity, minHeight: 220)
            } else {
                ContentUnavailableView {
                    Label("Keine Kerzen", systemImage: "chart.xyaxis.line")
                } description: {
                    Text(message)
                } actions: {
                    Button("Neu laden") { reader.retry() }
                }
            }
        } else {
            Unavailable().frame(minHeight: 240)
        }
    }
}

private struct ChartOptions: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                ChartPreferences().settingsRows()
                Section {
                    Label("Eine Kerze antippen und zum Ablesen über den Chart streichen.", systemImage: "hand.point.up.left")
                    Label("Ohne Auswahl horizontal wischen, um ältere Kurse anzusehen.", systemImage: "arrow.left.and.right")
                    Label("Mit dem Lineal zwei Schlusskurse vergleichen. Preis- und Trendlinien bleiben auf diesem Gerät.", systemImage: "pencil.and.ruler")
                    Label("Mit zwei Fingern zoomen. Doppeltippen setzt die Ansicht zurück.", systemImage: "plus.magnifyingglass")
                } header: {
                    SettingsTitle("Bedienung")
                }
                .font(.subheadline)
                .tint(Ink.muted)
                .settingsRows()
            }
            .scrollContentBackground(.hidden)
            .background(PhoneBackground())
            .navigationTitle("Chart einstellen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { dismiss() }.accessibilityIdentifier("chart.done")
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .sheetSurface()
    }
}
