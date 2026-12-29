import SwiftUI

/// Datum und Kerzenwerte als leise Angabe. Sie wird hell, solange eine Kerze
/// ausgewählt ist. Die Aufteilung richtet sich nach den breitesten Werten der
/// Reihe, damit der Chart beim Ablesen nicht in der Höhe springt.
struct ChartReadout: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let series: Series
    let time: Int64?
    let inspecting: Bool
    var compact = false

    var body: some View {
        if let bar = series.bars.first(where: { $0.time == time }) ?? series.bars.last {
            ViewThatFits(in: .horizontal) {
                sized { line(for: $0, words: true) }
                sized { line(for: $0, words: false) }
                if compact {
                    line(for: bar, words: false)
                } else if typeSize.isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 4) {
                        moment(bar)
                        ForEach([0, 2], id: \.self) { first in
                            HStack(spacing: 16) {
                                ForEach(prices(bar, words: true)[first..<first + 2], id: \.0) { item($0.0, $0.1) }
                            }
                        }
                        HStack(spacing: 16) { turnover(bar) }
                    }
                } else {
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(spacing: 10) { moment(bar); turnover(bar) }
                        HStack(spacing: 12) { values(bar, words: false) }
                    }
                }
            }
            .font(.caption).monospacedDigit()
            .lineLimit(1)
            .minimumScaleFactor(0.55)
            .frame(maxWidth: .infinity, minHeight: compact ? 0 : 44, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(spoken(bar))
        }
    }

    /// Reserviert die Breite der größten Werte und zeigt darin die Kerze.
    private func sized(@ViewBuilder _ content: (Candle) -> some View) -> some View {
        let bar = series.bars.first(where: { $0.time == time }) ?? series.bars.last
        let widest = Candle(time: bar?.time ?? 0, open: high, high: high, low: high, close: high, volume: volume)
        return content(widest).hidden()
            .overlay(alignment: .leading) { if let bar { content(bar) } }
    }

    private var high: Double { series.bars.map(\.high).max() ?? 0 }
    private var volume: Double { series.bars.map(\.volume).max() ?? 0 }

    private func line(for bar: Candle, words: Bool) -> some View {
        HStack(spacing: 14) {
            moment(bar)
            values(bar, words: words)
            turnover(bar)
        }
    }

    private func moment(_ bar: Candle) -> some View {
        HStack(spacing: 5) {
            Text(series.timestamp(bar)).foregroundStyle(inspecting ? Ink.bright : Ink.muted)
            Text(series.clock.abbreviation(for: bar.date) ?? series.zone).foregroundStyle(Ink.faint)
        }
    }

    @ViewBuilder private func turnover(_ bar: Candle) -> some View {
        if bar.volume > 0 {
            item("Volumen", bar.volume.formatted(.number.notation(.compactName)))
        }
        if series.status != "live" {
            Text(series.status).foregroundStyle(Ink.warning)
        }
    }

    private func prices(_ bar: Candle, words: Bool) -> [(String, String)] {
        zip(words ? ["Eröffnung", "Hoch", "Tief", "Schluss"] : ["O", "H", "L", "C"],
            [bar.open, bar.high, bar.low, bar.close]).map { ($0, series.prices.text($1)) }
    }

    private func values(_ bar: Candle, words: Bool) -> some View {
        ForEach(prices(bar, words: words), id: \.0) { item($0.0, $0.1) }
    }

    private func item(_ label: String, _ value: String) -> some View {
        HStack(spacing: 4) {
            Text(label).foregroundStyle(Ink.faint)
            Text(value).foregroundStyle(inspecting ? Ink.bright : Ink.muted)
        }
    }

    private func spoken(_ bar: Candle) -> String {
        var parts = [series.timestamp(bar), series.clock.abbreviation(for: bar.date) ?? series.zone]
            + prices(bar, words: true).map { "\($0) \($1)" }
        if bar.volume > 0 { parts.append("Volumen \(bar.volume.formatted(.number.notation(.compactName)))") }
        if series.status != "live" { parts.append(series.status) }
        return parts.joined(separator: ", ")
    }
}

struct StudyPanel: View {
    let series: Series
    let window: ChartWindow
    let time: Int64?

    var body: some View {
        let barIndex = series.bars.firstIndex(where: { $0.time == time }) ?? series.bars.indices.last
        VStack(alignment: .leading, spacing: 0) {
            ForEach(series.studies.indices, id: \.self) { i in
                let study = series.studies[i]
                if i > 0 { ChartRule() }
                HStack(spacing: 8) {
                    Capsule().fill(Ink.studies[i % Ink.studies.count]).frame(width: 12, height: 2)
                    Text(study.label).foregroundStyle(Ink.muted)
                    Spacer(minLength: 4)
                    if let barIndex {
                        HStack(spacing: 12) {
                            ForEach(study.lines.indices, id: \.self) { n in
                                Text(study.lines[n][barIndex].map { String(format: "%.2f", $0) } ?? "–")
                            }
                        }
                        .monospacedDigit()
                    }
                }
                .font(.subheadline)
                .lineLimit(1).minimumScaleFactor(0.65)
                .frame(minHeight: 40)
                .accessibilityElement(children: .combine)
                if !study.overlay {
                    Oscillator(series: series, index: i, window: window)
                        .frame(height: 72)
                        .padding(.bottom, Space.medium)
                }
            }
        }
    }
}

/// Die untere Skala teilt den Zeitbereich und die Markierung des Preischarts.
struct Oscillator: View {
    let series: Series
    let index: Int
    let window: ChartWindow

    var body: some View {
        Canvas { context, size in
            let study = series.studies[index]
            let visible = window.range(in: series.bars)
            let values = study.lines.flatMap { $0[visible].compactMap { $0 } }
            guard !visible.isEmpty, let low = values.min(), let high = values.max() else { return }
            let width = size.width - PriceChart.margin(width: size.width, series: series)
            let step = width / CGFloat(visible.count)
            let bounded = study.label.hasPrefix("RSI ")
            let bottom = bounded ? 0 : low
            let top = bounded ? 100 : high
            let x: (Int) -> CGFloat = { (CGFloat($0 - visible.lowerBound) + 0.5) * step }
            let y: (Double) -> CGFloat = {
                guard top > bottom else { return size.height * 0.5 }
                return 4 + CGFloat((top - $0) / (top - bottom)) * (size.height - 8)
            }
            let levels = bounded ? [70.0, 30] : top == bottom ? [top] : [top, bottom]
            for level in levels {
                let cy = min(size.height - 7, max(7, y(level)))
                context.stroke(Path { path in
                    path.move(to: CGPoint(x: 0, y: y(level)))
                    path.addLine(to: CGPoint(x: width, y: y(level)))
                }, with: .color(Ink.line), style: StrokeStyle(lineWidth: 0.5))
                let label = level.formatted(.number.precision(.significantDigits(1...4)).notation(.compactName))
                context.draw(Text(label).font(.system(size: 11).monospacedDigit()).foregroundStyle(Ink.muted),
                             at: CGPoint(x: size.width - 6, y: cy), anchor: .trailing)
            }
            for (offset, line) in study.lines.enumerated() {
                let color = Ink.studies[(index + offset) % Ink.studies.count]
                var path = Path()
                var start = true
                for i in visible {
                    guard let value = line[i] else { start = true; continue }
                    let point = CGPoint(x: x(i), y: y(value))
                    if start { path.move(to: point) } else { path.addLine(to: point) }
                    start = false
                }
                context.stroke(path, with: .color(color), lineWidth: 1.2)
            }
            if let time = window.inspection, let i = series.bars[visible].firstIndex(where: { $0.time == time }) {
                context.stroke(Path { path in
                    path.move(to: CGPoint(x: x(i), y: 0))
                    path.addLine(to: CGPoint(x: x(i), y: size.height))
                }, with: .color(Ink.muted), style: StrokeStyle(lineWidth: 0.75))
            }
        }
        .accessibilityHidden(true)
    }
}

/// Kennzahlen direkt auf dem Grund, durch Haarlinien getrennt.
struct QuoteAnalysis: View {
    let row: Quote
    let series: Series
    let window: ChartWindow

    var body: some View {
        let bars = series.bars[window.range(in: series.bars)]
        VStack(alignment: .leading, spacing: 0) {
            if let low = bars.map(\.low).min(), let high = bars.map(\.high).max(), let last = bars.last {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Kursspanne im Ausschnitt").foregroundStyle(Ink.muted)
                    GeometryReader { geo in
                        let fraction = high > low ? (last.close - low) / (high - low) : 0.5
                        ZStack(alignment: .leading) {
                            Capsule().fill(Ink.selected).frame(height: 2)
                            Capsule().fill(Ink.bright).frame(width: 3, height: 12)
                                .offset(x: (geo.size.width - 3) * fraction)
                        }
                        .frame(height: 12)
                    }
                    .frame(height: 12)
                    .accessibilityHidden(true)
                    HStack(spacing: 8) {
                        value("Tief", series.prices.text(low))
                        Spacer()
                        value("Hoch", series.prices.text(high))
                    }
                    .monospacedDigit()
                }
                .font(.subheadline)
                .lineLimit(1).minimumScaleFactor(0.68)
                .padding(.vertical, Space.medium)
            }
            if row.performance.contains(where: { $0 != nil }), !row.stale, !row.delayed {
                ChartRule()
                MarketStats(quote: row)
            }
        }
    }

    private func value(_ label: String, _ text: String) -> some View {
        HStack(spacing: 6) {
            Text(label).foregroundStyle(Ink.muted)
            Text(text)
        }
        .accessibilityElement(children: .combine)
    }
}
