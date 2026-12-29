import SwiftUI

struct WatchFullChart: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @Binding var plot: PlotType
    @State private var window = ChartWindow(count: 32)
    @State private var startWindow: ChartWindow?
    @State private var zoom = 32.0
    @State private var choosing = false
    @State private var reading: WatchReading?

    private var chart: Series? {
        guard let series = reader.chart, !series.bars.isEmpty else { return nil }
        return series
    }

    private var bar: Candle? {
        guard let chart else { return nil }
        let time = window.readingTime(in: chart.bars)
        return chart.bars.last { $0.time == time }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let chart {
                surface(chart)
                footer(chart)
            } else {
                if let message = reader.error?.localizedDescription ?? reader.snapshot?.note ??
                    (reader.chart?.status == "lädt" ? nil : reader.chart?.status) {
                    ScrollView {
                        Text(message).font(.footnote).foregroundStyle(.orange)
                            .lineLimit(nil).multilineTextAlignment(.center)
                        Button("Neu laden") { reader.retry() }.foregroundStyle(Ink.accent)
                            .frame(minHeight: 40)
                    }
                    .padding(.horizontal)
                } else {
                    ProgressView("Lädt …").frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .lineLimit(1)
        .minimumScaleFactor(0.65)
        .buttonStyle(.plain)
        .padding(.top, 12)
        .padding(.bottom, 5)
        .padding(.horizontal, 4)
        .ignoresSafeArea(.container)
        .toolbar(.hidden, for: .navigationBar)
        .background(Color.black.ignoresSafeArea())
        .privacySensitive()
        .focusable()
        .digitalCrownRotation($zoom, from: 12, through: 56, by: 1, sensitivity: .medium,
                              isContinuous: false, isHapticFeedbackEnabled: true)
        .onChange(of: zoom) { window.zoom(to: Int(zoom.rounded())) }
        .onChange(of: reader.selection) {
            if reader.selection == nil { dismiss() }
            reset()
        }
        .sheet(isPresented: $choosing) { WatchIntervals() }
        .sheet(item: $reading) { value in WatchOHLC(reading: value) }
        #if DEBUG && targetEnvironment(simulator)
        .onAppear {
            guard WatchPreview.enabled else { return }
            if CommandLine.arguments.contains("-PreviewIntervals") { choosing = true }
            if CommandLine.arguments.contains("-PreviewReading"), let chart, let bar {
                reading = WatchReading(series: chart, bar: bar)
            }
        }
        #endif
    }

    private var header: some View {
        HStack(spacing: 3) {
            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .frame(width: 32, height: 32)
                    .background(Ink.panel, in: Circle())
                    .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .accessibilityLabel("Vollbild schließen")
            .accessibilityIdentifier("watch.close")
            Button { choosing = true } label: {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 3) {
                        Text(reader.current?.name ?? "Chart").bold().layoutPriority(0.5)
                        Text(reader.interval.title).foregroundStyle(Ink.accent)
                        Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold))
                            .foregroundStyle(Ink.accent)
                    }
                    .font(.caption2)
                    if let chart, let bar {
                        HStack(spacing: 3) {
                            Text(chart.prices.text(bar.close))
                                .font(.headline.monospacedDigit())
                                .foregroundStyle(bar.rising ? Ink.up : Ink.down)
                            if reader.cached || reader.showingSavedChart || reader.current?.stale == true
                                || reader.current?.delayed == true || chart.status != "live" {
                                Image(systemName: "clock").font(.caption2).foregroundStyle(.orange)
                                    .accessibilityLabel(reader.cached ? "Gespeichert" : chart.status == "live" ? "Kurs veraltet" : chart.status)
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
                .contentShape(Rectangle())
            }
            .accessibilityHint("Intervall ändern")
            .accessibilityIdentifier("watch.fullInterval")
        }
        .padding(.leading, 7)
        .padding(.trailing, 46)
    }

    private func surface(_ chart: Series) -> some View {
        GeometryReader { geo in
            let width = max(1, geo.size.width)
            PriceChart(series: chart, window: window, type: plot)
                .contentShape(Rectangle())
                .gesture(drag(width: width, bars: chart.bars))
                .simultaneousGesture(SpatialTapGesture().onEnded { tap in
                    window.inspect(at: tap.location.x / width, in: chart.bars)
                })
                .accessibilityElement(children: .ignore)
                .accessibilityIdentifier("watch.surface")
                .accessibilityLabel("Chart mit \(window.range(in: chart.bars).count) Kerzen")
                .accessibilityValue(bar.map { "\(chart.timestamp($0)), Schluss \(chart.prices.text($0.close))" } ?? "")
                .accessibilityHint("Krone zum Zoomen drehen. Wischen zum Verschieben. Tippen zum Ablesen.")
                .accessibilityAdjustableAction { direction in
                    window.stepInspection(by: direction == .increment ? 1 : -1, in: chart.bars)
                }
        }
        .padding(.horizontal, 3)
    }

    private func footer(_ chart: Series) -> some View {
        HStack(spacing: 0) {
            Button {
                plot = plot == .candles ? .line : .candles
            } label: {
                Image(systemName: plot == .candles ? "chart.xyaxis.line" : "chart.bar.xaxis")
                    .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .accessibilityLabel(plot == .candles ? "Linie anzeigen" : "Kerzen anzeigen")
            .accessibilityIdentifier("watch.style")
            if let bar {
                Button { reading = WatchReading(series: chart, bar: bar) } label: {
                    Text(chart.timestamp(bar))
                        .font(.caption2.monospacedDigit())
                        .frame(maxWidth: .infinity, minHeight: 40)
                        .foregroundStyle(window.inspection == nil ? Ink.muted : Ink.bright)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Kerzenwerte, " + chart.timestamp(bar))
                .accessibilityIdentifier("watch.reading")
            }
            Button { reset() } label: {
                Image(systemName: "arrow.right.to.line")
                    .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .accessibilityLabel("Zur neuesten Kerze und Standardzoom")
            .accessibilityIdentifier("watch.latest")
        }
        .foregroundStyle(Ink.accent)
        .padding(.horizontal, 5)
    }

    private func reset() {
        window = ChartWindow(count: 32)
        startWindow = nil
        zoom = 32
    }

    private func drag(width: CGFloat, bars: [Candle]) -> some Gesture {
        DragGesture(minimumDistance: 6)
            .onChanged { value in
                if startWindow == nil { startWindow = window }
                guard var shifted = startWindow else { return }
                if shifted.inspection != nil {
                    shifted.inspection = nil
                    shifted.inspect(at: value.location.x / width, in: bars)
                } else {
                    let visible = shifted.range(in: bars).count
                    let steps = -value.translation.width / width * CGFloat(visible)
                    shifted.move(by: Int(steps.rounded()), in: bars)
                }
                window = shifted
            }
            .onEnded { _ in startWindow = nil }
    }
}

private struct WatchReading: Identifiable {
    let series: Series
    let bar: Candle
    var id: Int64 { bar.time }
}

private struct WatchOHLC: View {
    let reading: WatchReading

    var body: some View {
        let series = reading.series
        let bar = reading.bar
        NavigationStack {
            ScrollView {
                VStack(spacing: 6) {
                    Text("\(series.timestamp(bar)) · \(series.clock.abbreviation(for: bar.date) ?? series.zone)")
                        .font(.caption2).foregroundStyle(Ink.muted)
                    Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 6) {
                        value("Eröffnung", series.prices.text(bar.open))
                        value("Hoch", series.prices.text(bar.high))
                        value("Tief", series.prices.text(bar.low))
                        value("Schluss", series.prices.text(bar.close))
                        value("Volumen", bar.volume.formatted(.number.precision(.fractionLength(0...2))))
                    }
                    .font(.footnote).monospacedDigit().lineLimit(1).minimumScaleFactor(0.68)
                    .padding(9).background(Ink.panel, in: .rect(cornerRadius: 16))
                    if series.status != "live" {
                        Text(series.status).font(.caption2).foregroundStyle(.orange)
                    }
                }
            }
            .navigationTitle("\(series.name) · \(series.interval.title)")
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    private func value(_ label: String, _ amount: String) -> some View {
        GridRow {
            Text(label).foregroundStyle(Ink.muted)
            Text(amount).gridColumnAlignment(.trailing)
        }
        .accessibilityElement(children: .combine)
    }
}
