import SwiftUI

struct WatchFullChart: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @Environment(\.isLuminanceReduced) private var dimmed
    @Environment(\.redactionReasons) private var redacted
    @Binding var plot: PlotType
    /// Der Chart lässt das Depot erkennen und bleibt bei gesenktem Handgelenk geschützt.
    let depot: Bool
    @State private var window = Self.latest
    @State private var startWindow: ChartWindow?
    @State private var zoom = 32.0
    @State private var choosing = false
    @State private var reading: WatchReading?

    private static let latest = ChartWindow(count: 32)

    private var chart: Series? {
        guard let series = reader.chart, !series.bars.isEmpty else { return nil }
        return series
    }

    private var bar: Candle? {
        guard let chart else { return nil }
        let time = window.readingTime(in: chart.bars)
        return chart.bars.last { $0.time == time }
    }

    private var price: WatchPrice? { WatchPrice(quote: reader.current, series: chart, window: window) }

    var body: some View {
        GeometryReader { geo in content(top: geo.safeAreaInsets.top) }
            .toolbar(.hidden, for: .navigationBar)
            .background(Ink.base.ignoresSafeArea())
            .privacySensitive(depot)
            .focusable()
            .digitalCrownRotation($zoom, from: 12, through: 56, by: 1, sensitivity: .medium,
                                  isContinuous: false, isHapticFeedbackEnabled: true)
            .onChange(of: zoom) { window.zoom(to: Int(zoom.rounded())) }
            .onChange(of: reader.selection) {
                if reader.selection == nil { dismiss() }
                reset()
            }
            .sheet(isPresented: $choosing) { WatchIntervals() }
            .sheet(item: $reading) { value in WatchOHLC(reading: value, depot: depot) }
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

    private func content(top: CGFloat) -> some View {
        VStack(spacing: 0) {
            header
            if let chart {
                surface(chart)
                footer(chart)
            } else {
                if let message = reader.error?.localizedDescription ?? reader.snapshot?.chartNote ??
                    (reader.chart?.status == "lädt" ? nil : reader.chart?.status) {
                    ScrollView {
                        Text(message).font(.footnote).foregroundStyle(Ink.warning)
                            .lineLimit(nil).multilineTextAlignment(.center)
                        Button("Erneut versuchen") { reader.retry() }.foregroundStyle(Ink.accent)
                            .frame(minHeight: 44)
                    }
                    .padding(.horizontal)
                } else {
                    ProgressView("Chart lädt …").font(.footnote).foregroundStyle(Ink.muted)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                // Der Kurs steht schon oben, sein Stand sonst erst unter dem Chart.
                if price != nil {
                    WatchConnection(place: .chart, note: WatchPrice.note(quote: reader.current, status: "live"))
                        .frame(minHeight: 20)
                }
            }
        }
        .lineLimit(1)
        .minimumScaleFactor(0.65)
        .buttonStyle(.plain)
        // Darüber verdrängt der Kopf den Chart. Details zeigen auch größere Schrift.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        // Kopf auf Höhe der Uhr: 5 pt bei 40 mm, 15 pt bei 46 mm.
        .padding(.top, max(4, top * 0.7 - 28))
        .padding(.bottom, 5)
        .padding(.horizontal, 4)
        .ignoresSafeArea(.container)
    }

    private var header: some View {
        HStack(spacing: Space.tight) {
            Button { dismiss() } label: {
                Image(systemName: "xmark").font(.footnote.weight(.semibold))
                    .frame(width: 30, height: 30)
                    .background(Ink.selected, in: Circle())
                    .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .opacity(dimmed ? 0 : 1)
            .accessibilityLabel("Vollbild schließen")
            .accessibilityIdentifier("watch.close")
            Button { choosing = true } label: {
                VStack(alignment: .leading, spacing: 0) {
                    // Nur neben der Uhr ist es eng, der Kurs darunter nutzt die ganze Breite.
                    caption.font(.caption2.weight(.semibold))
                        .padding(.trailing, 52)
                    HStack(alignment: .firstTextBaseline, spacing: Space.tight) {
                        if let price {
                            // Weiß wie in der Liste. Kerzenfarben trägt nur der Schluss einer Kerze.
                            Text(price.text)
                                .font(.headline.monospacedDigit()).minimumScaleFactor(0.5)
                                .foregroundStyle(price.bar.map { $0.rising ? Ink.up : Ink.down } ?? Ink.bright)
                        }
                        Spacer(minLength: 0)
                        HStack(alignment: .firstTextBaseline, spacing: 3) {
                            Text(reader.interval.title).font(.footnote)
                            Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold))
                        }
                        .foregroundStyle(Ink.muted).fixedSize()
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
                .contentShape(Rectangle())
            }
            .accessibilityHint("Intervall ändern")
            .accessibilityIdentifier("watch.fullInterval")
        }
        .padding(.leading, 7)
        .padding(.trailing, 10)
    }

    /// Über dem Schluss einer Kerze steht, dass es einer ist. Neben der Uhr
    /// weicht dafür notfalls der Name.
    private var caption: some View {
        let name = reader.current?.name ?? "Chart"
        let close = price?.bar != nil
        return ViewThatFits(in: .horizontal) {
            Text(close ? name + " · Schluss" : name)
            Text(close ? "Schluss" : name)
        }
        .accessibilityLabel(close ? name + ", Schluss" : name)
    }

    private func surface(_ chart: Series) -> some View {
        GeometryReader { geo in
            let width = max(1, geo.size.width)
            PriceChart(series: chart, window: window, type: plot)
                .opacity(depot && redacted.contains(.privacy) ? 0 : 1)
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
                SwiftUI.Group {
                    if plot == .candles {
                        Image(systemName: "chart.xyaxis.line")
                    } else {
                        CandleIcon().frame(width: 15, height: 17)
                    }
                }
                .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .opacity(dimmed ? 0 : 1)
            .accessibilityLabel(plot == .candles ? "Linie anzeigen" : "Kerzen anzeigen")
            .accessibilityIdentifier("watch.style")
            if let bar {
                Button { reading = WatchReading(series: chart, bar: bar) } label: {
                    VStack(spacing: 0) {
                        Text(chart.timestamp(bar))
                            .font(.caption2.monospacedDigit()).minimumScaleFactor(0.5)
                            .foregroundStyle(window.followsLatest(in: chart.bars) ? Ink.muted : Ink.bright)
                            .accessibilityLabel("Kerzenwerte, " + chart.timestamp(bar))
                        WatchConnection(place: .chart, note: WatchPrice.note(quote: reader.current, status: chart.status))
                            // Neben den Symbolen ist Luft, ein Stand mit Datum braucht sie.
                            .padding(.horizontal, -8)
                    }
                    .frame(maxWidth: .infinity, minHeight: 40)
                    .contentShape(Rectangle())
                }
                .accessibilityIdentifier("watch.reading")
            }
            Button { reset() } label: {
                Image(systemName: "arrow.right.to.line")
                    .frame(width: 40, height: 40).contentShape(Rectangle())
            }
            .disabled(window == Self.latest)
            .opacity(dimmed ? 0 : 1)
            .accessibilityLabel("Zur neuesten Kerze und Standardzoom")
            .accessibilityIdentifier("watch.latest")
        }
        .foregroundStyle(Ink.bright)
        .padding(.horizontal, 5)
    }

    private func reset() {
        window = Self.latest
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

/// Zwei Kerzen als Gegenstück zum Liniensymbol, SF Symbols kennt keine.
private struct CandleIcon: View {
    var body: some View {
        Canvas { context, size in
            for (x, top, bottom, high, low) in [(0.24, 0.30, 0.82, 0.12, 1.0), (0.76, 0.14, 0.62, 0.0, 0.80)] {
                let body = CGRect(x: (x - 0.17) * size.width, y: top * size.height,
                                  width: 0.34 * size.width, height: (bottom - top) * size.height)
                let wick = CGRect(x: x * size.width - 0.75, y: high * size.height,
                                  width: 1.5, height: (low - high) * size.height)
                context.fill(Path(roundedRect: body, cornerRadius: 1), with: .foreground)
                context.fill(Path(wick), with: .foreground)
            }
        }
        .accessibilityHidden(true)
    }
}

private struct WatchReading: Identifiable {
    let series: Series
    let bar: Candle
    var id: Int64 { bar.time }
}

private struct WatchOHLC: View {
    @Environment(\.redactionReasons) private var redacted
    let reading: WatchReading
    let depot: Bool

    var body: some View {
        let series = reading.series
        let bar = reading.bar
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Text("\(series.timestamp(bar)) \(series.clock.abbreviation(for: bar.date) ?? series.zone)")
                        .font(.footnote).foregroundStyle(Ink.muted)
                        .padding(.bottom, Space.tight)
                    if series.status != "live" {
                        Text(series.status).font(.footnote).foregroundStyle(Ink.warning)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    value("Eröffnung", series.prices.text(bar.open))
                    value("Hoch", series.prices.text(bar.high))
                    value("Tief", series.prices.text(bar.low))
                    value("Schluss", series.prices.text(bar.close))
                    value("Volumen", bar.volume.formatted(.number.precision(.fractionLength(0...2))), last: true)
                }
                .lineLimit(1).minimumScaleFactor(0.68)
                .padding(.horizontal, Space.small)
            }
            .navigationTitle(depot && redacted.contains(.privacy) ? series.interval.title
                             : "\(series.name) · \(series.interval.title)")
            .navigationBarTitleDisplayMode(.inline)
            .modifier(WatchSheet(hidden: depot))
        }
    }

    private func value(_ label: String, _ amount: String, last: Bool = false) -> some View {
        HStack(spacing: Space.small) {
            Text(label).font(.footnote).foregroundStyle(Ink.muted)
            Spacer(minLength: 0)
            Text(amount).font(.body.weight(.medium).monospacedDigit()).layoutPriority(1)
        }
        .padding(.vertical, Space.tight)
        .overlay(alignment: .bottom) {
            if !last { Rectangle().fill(Ink.line).frame(height: 0.5) }
        }
        .accessibilityElement(children: .combine)
    }
}
