import SwiftUI

struct ChartReadout: View {
    let series: Series
    let time: Int64?
    let inspecting: Bool
    var compact = false

    var body: some View {
        if let bar = series.bars.first(where: { $0.time == time }) ?? series.bars.last {
            let layout = compact ? AnyLayout(HStackLayout(spacing: 10)) : AnyLayout(VStackLayout(alignment: .leading, spacing: 9))
            layout {
                HStack(spacing: 5) {
                    if inspecting { Image(systemName: "scope") }
                    Text(series.timestamp(bar))
                    Text(series.clock.abbreviation(for: bar.date) ?? series.zone)
                    if series.status != "live" {
                        Text(series.status).foregroundStyle(Ink.warning)
                    }
                    if !compact {
                        Spacer(minLength: 0)
                        if bar.volume > 0 {
                            Text("Vol \(bar.volume.formatted(.number.notation(.compactName)))")
                        }
                    }
                }
                .font(.caption.weight(.medium))
                .foregroundStyle(inspecting ? Ink.accent : Ink.muted)
                HStack(spacing: 5) {
                    ForEach(Array(zip(["O", "H", "L", "C"], [bar.open, bar.high, bar.low, bar.close])), id: \.0) { label, value in
                        HStack(spacing: 4) {
                            Text(label).font(.caption).foregroundStyle(Ink.muted)
                            Text(series.prices.text(value))
                                .font(.system(.footnote, design: .rounded, weight: .semibold))
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .monospacedDigit()
            .lineLimit(1)
            .minimumScaleFactor(0.55)
            .accessibilityElement(children: .combine)
        }
    }
}

struct StudyPanel: View {
    let series: Series
    let window: ChartWindow
    let time: Int64?

    var body: some View {
        let barIndex = series.bars.firstIndex(where: { $0.time == time }) ?? series.bars.indices.last
        VStack(alignment: .leading, spacing: 10) {
            ForEach(series.studies.indices, id: \.self) { i in
                let study = series.studies[i]
                let color = Ink.studies[i % Ink.studies.count]
                HStack(spacing: 8) {
                    Capsule().fill(color).frame(width: 14, height: 3)
                    Text(study.label).foregroundStyle(Ink.muted)
                    Spacer(minLength: 4)
                    if let barIndex {
                        Text(study.lines.map { line in
                            guard let value = line[barIndex] else { return "–" }
                            return String(format: "%.2f", value)
                        }.joined(separator: "  ·  "))
                        .monospacedDigit()
                    }
                }
                .font(.subheadline.weight(.medium))
                .lineLimit(1).minimumScaleFactor(0.65)
                .accessibilityElement(children: .combine)
                if !study.overlay {
                    Oscillator(series: series, index: i, window: window)
                        .frame(height: 75)
                }
            }
        }
        .padding(.vertical, 4)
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
                }, with: .color(Ink.line), style: StrokeStyle(lineWidth: 0.8, dash: [3, 3]))
                let label = level.formatted(.number.precision(.significantDigits(1...4)).notation(.compactName))
                context.draw(Text(label).font(.caption2).foregroundStyle(Ink.muted),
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
                context.stroke(path, with: .color(color), lineWidth: 1.5)
            }
            if let time = window.inspection, let i = series.bars[visible].firstIndex(where: { $0.time == time }) {
                context.stroke(Path { path in
                    path.move(to: CGPoint(x: x(i), y: 0))
                    path.addLine(to: CGPoint(x: x(i), y: size.height))
                }, with: .color(Ink.bright), style: StrokeStyle(lineWidth: 1, dash: [2, 3]))
            }
        }
        .accessibilityHidden(true)
    }
}

struct QuoteAnalysis: View {
    let row: Quote
    let series: Series
    let window: ChartWindow

    var body: some View {
        let bars = series.bars[window.range(in: series.bars)]
        VStack(alignment: .leading, spacing: 14) {
            if let low = bars.map(\.low).min(), let high = bars.map(\.high).max(), let last = bars.last {
                HStack {
                    Text("Kursspanne").font(.headline)
                    Spacer()
                    Text("\(bars.count) Kerzen").font(.caption).foregroundStyle(Ink.muted)
                }
                GeometryReader { geo in
                    let fraction = high > low ? (last.close - low) / (high - low) : 0.5
                    ZStack(alignment: .leading) {
                        Capsule().fill(Ink.line).frame(height: 5)
                        Capsule().fill(Ink.accent.opacity(0.6))
                            .frame(width: geo.size.width * fraction, height: 5)
                        Circle().fill(Ink.accent).frame(width: 12, height: 12)
                            .offset(x: (geo.size.width - 12) * fraction)
                    }
                }
                .frame(height: 12)
                .accessibilityHidden(true)
                HStack(spacing: 8) {
                    Text("Tief \(series.prices.text(low))")
                    Spacer()
                    Text("Hoch \(series.prices.text(high))")
                }
                .monospacedDigit().font(.footnote).foregroundStyle(Ink.muted)
                .lineLimit(1).minimumScaleFactor(0.68)
            }
            if row.performance.contains(where: { $0 != nil }), !row.stale, !row.delayed {
                Divider()
                MarketStats(quote: row)
            }
        }
        .padding(16).panel()
    }
}
