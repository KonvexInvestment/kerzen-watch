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
                immersive(height: geo.size.height, compact: true)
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
                        .accessibilityIdentifier("chart.sidebar")
                        .keyboardShortcut("s", modifiers: [.control, .command])
                }
            }
            ToolbarItem(placement: .principal) {
                Button { search = true } label: {
                    HStack(spacing: 5) {
                        Text(reader.chart?.title ?? reader.current?.name ?? "Chart")
                            .font(.system(.headline, design: .rounded, weight: .bold))
                        Image(systemName: "chevron.down").font(.caption2.weight(.heavy))
                            .foregroundStyle(Ink.accent)
                    }
                    .foregroundStyle(Ink.bright)
                    .lineLimit(1).minimumScaleFactor(0.65)
                }
                .accessibilityLabel("Symbol wechseln")
                .accessibilityIdentifier("chart.symbol")
                .keyboardShortcut("f", modifiers: .command)
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                if let row = reader.current {
                    FavoriteAction(row: row)
                        .labelStyle(.iconOnly)
                        .tint(reader.favorites.contains(row.id) ? Ink.star : Ink.bright)
                }
                Button("Chart einstellen", systemImage: "slider.horizontal.3") { settings = true }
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
                immersive(height: geo.size.height, compact: geo.size.height < 500)
            }
            .background(Ink.base.ignoresSafeArea())
            .privacySensitive()
            .sheet(isPresented: $fullscreenSearch) { SymbolSearch().driveLinkTarget() }
            .driveLinkTarget()
        }
    }

    private func detail(height: CGFloat) -> some View {
        let series = chart
        return ScrollView {
            VStack(alignment: .leading, spacing: 13) {
                if let quote = reader.current {
                    HStack(spacing: 8) {
                        Text(quote.priceText)
                            .font(.system(.largeTitle, design: .rounded, weight: .bold))
                            .monospacedDigit()
                        ChangeBadge(quote: quote, large: true)
                        Spacer(minLength: 0)
                        SourceLabel()
                    }
                    .lineLimit(1).minimumScaleFactor(0.6)
                    .accessibilityElement(children: .combine)
                    if quote.stale || quote.weekend {
                        Label(quote.stale ? "Kurs veraltet" : "Impliziter Wochenendkurs",
                              systemImage: quote.stale ? "clock" : "moon.stars")
                            .font(.caption).foregroundStyle(quote.stale ? Ink.warning : Ink.accent)
                    }
                }
                if reader.error != nil, series != nil { RetryNotice() }
                IntervalStrip()
                if let series, !series.bars.isEmpty {
                    let time = window.readingTime(in: series.bars)
                    readout(series, time: time)
                    InteractivePlot(series: series, drawing: $drawing, window: $window, plot: plot,
                                    volume: volume, initialCount: initialCount)
                        .frame(height: max(265, height * (wide ? 0.53 : 0.43)))
                    PlotControls(series: series, drawing: $drawing, window: $window, plot: $plot) { expanded = true }
                    ChartNavigation()
                    if !series.studies.isEmpty {
                        StudyPanel(series: series, window: window, time: time)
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
            .padding(.top, 8).padding(.bottom, 28)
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

    private func immersive(height: CGFloat, compact: Bool) -> some View {
        let series = chart
        return VStack(spacing: compact ? 3 : 10) {
            if expanded {
                HStack(spacing: 10) {
                    Button { expanded = false } label: {
                        Image(systemName: "xmark").frame(width: 44, height: 44)
                    }
                    .floatingControls()
                    .accessibilityLabel("Vollbild schließen")
                    .accessibilityIdentifier("chart.close")
                    .keyboardShortcut(.cancelAction)
                    Button { fullscreenSearch = true } label: {
                        HStack(spacing: 4) {
                            Text(reader.current?.name ?? "Chart")
                                .font(.system(.headline, design: .rounded))
                            Image(systemName: "chevron.down").font(.caption2.weight(.bold))
                        }
                        .frame(minHeight: 44)
                    }
                    .accessibilityLabel("Symbol wechseln")
                    .accessibilityIdentifier("chart.fullSearch")
                    if let row = reader.current {
                        Text(row.priceText).monospacedDigit()
                            .foregroundStyle(row.stale ? Ink.warning : Ink.bright)
                    }
                    Spacer(minLength: 0)
                    if compact { ChartNavigation(compact: true) }
                    SourceLabel()
                }
                .lineLimit(1).minimumScaleFactor(0.65)
            }
            if compact {
                HStack(spacing: 10) {
                    IntervalStrip()
                    if !expanded { SourceLabel() }
                    if let series, !series.bars.isEmpty {
                        DrawingMenu(series: series, window: $window, drawing: $drawing)
                    }
                    PlotStyleButton(plot: $plot)
                    if !expanded {
                        Button { expanded = true } label: {
                            Image(systemName: "arrow.up.left.and.arrow.down.right").frame(width: 44, height: 44)
                        }
                        .accessibilityLabel("Vollbild")
                    }
                    if window.through != nil || window.inspection != nil {
                        LatestButton(window: $window)
                    }
                }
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
                            Text(series.studies[oscillator].label)
                                .foregroundStyle(Ink.studies[oscillator % Ink.studies.count])
                            if let bar = series.bars.firstIndex(where: { $0.time == time }),
                               let value = series.studies[oscillator].lines.first?[bar] {
                                Text(String(format: "%.2f", value)).monospacedDigit()
                            }
                            Spacer()
                        }
                        .font(.caption.weight(.medium))
                        Oscillator(series: series, index: oscillator, window: window)
                            .frame(height: 74)
                    }
                    PlotControls(series: series, drawing: $drawing, window: $window, plot: $plot)
                    if height > 560 { ChartNavigation() }
                }
            } else {
                EmptyChart()
            }
        }
        .padding(.horizontal, wide ? 22 : 12)
        .padding(.bottom, compact ? 0 : 6)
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
                ChartPreferences()
                Section("Bedienung") {
                    Label("Eine Kerze antippen und zum Ablesen über den Chart streichen.", systemImage: "hand.point.up.left")
                    Label("Ohne Auswahl horizontal wischen, um ältere Kurse anzusehen.", systemImage: "arrow.left.and.right")
                    Label("Mit dem Lineal zwei Schlusskurse vergleichen. Preis- und Trendlinien bleiben auf diesem Gerät.", systemImage: "pencil.and.ruler")
                    Label("Mit zwei Fingern zoomen. Doppeltippen setzt die Ansicht zurück.", systemImage: "plus.magnifyingglass")
                }
                .font(.subheadline)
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
    }
}
