import SwiftUI

enum PlotType: String, CaseIterable {
    case candles = "Kerzen"
    case line = "Linie"
}

/// Alle Koordinaten beziehen sich auf die Kerzennummer. Börsenpausen
/// erzeugen keine künstlichen Kerzen oder Preissprünge auf der Zeitachse.
struct PriceChart: View {
    let series: Series
    var window: ChartWindow
    var type: PlotType = .candles
    var showVolume = true
    var showStudies = true
    var showsAxes = true

    #if os(tvOS)
    static let unit: CGFloat = 2.0
    #else
    static let unit: CGFloat = 1.0
    #endif

    static func margin(width: CGFloat, series: Series) -> CGFloat {
        #if os(watchOS)
        0
        #else
        let chars = series.bars.last.map { series.prices.text($0.close).count } ?? 5
        return min(width * 0.32, max(52, CGFloat(chars) * 7.1 + 16) * unit)
        #endif
    }

    var body: some View {
        Canvas { canvas, size in
            let axis = showsAxes ? Self.margin(width: size.width, series: series) : 0
            let footer: CGFloat = axis == 0 ? 0 : 25 * Self.unit
            let area = CGRect(x: 0, y: 0, width: size.width - axis, height: size.height - footer)
            guard let scale = PlotScale(series: series, window: window, area: area.size, volume: showVolume) else { return }
            let indices = scale.indices
            let visible = series.bars[indices]
            guard let first = visible.first, let last = visible.last else { return }
            let maxVolume = scale.maxVolume
            let plot = CGRect(origin: .zero, size: scale.size)
            let volumeHeight = area.height - plot.height
            let step = scale.step
            let maxPrice = scale.maximum
            let minPrice = scale.minimum
            let x = scale.x
            let y = scale.y
            let price = series.prices
            let font = Font.system(size: 11 * Self.unit, weight: .medium, design: .monospaced)
            if let from = series.weekendFrom, let i = visible.firstIndex(where: { $0.time >= from }) {
                let start = x(i) - step / 2
                canvas.fill(Path(CGRect(x: start, y: 0, width: plot.width - start, height: area.height)),
                            with: .color(Ink.accent.opacity(0.08)))
            }
            if axis > 0 {
                let grid = ChartWindow.grid(minimum: minPrice, maximum: maxPrice, tick: series.tick,
                                            target: max(3, Int(plot.height / (40 * Self.unit))))
                for value in grid {
                    let cy = y(value)
                    canvas.stroke(Path { path in
                        path.move(to: CGPoint(x: 0, y: cy))
                        path.addLine(to: CGPoint(x: plot.width, y: cy))
                    }, with: .color(Ink.line.opacity(0.8)), lineWidth: 0.65 * Self.unit)
                    if abs(cy - y(last.close)) > 19 * Self.unit && cy >= 7 && cy < plot.height - 7 {
                        canvas.draw(Text(price.text(value)).font(font).foregroundStyle(Ink.muted),
                                    at: CGPoint(x: size.width - 6, y: cy), anchor: .trailing)
                    }
                }
                let multiDay = !series.interval.dated && last.date.timeIntervalSince(first.date) >= 86400
                let labelWidth: CGFloat = multiDay ? 138 : series.interval.dated ? 100 : 80
                let labels = min(7, max(2, Int(plot.width / (labelWidth * Self.unit))))
                for i in 0..<labels {
                    let index = indices.lowerBound + i * (visible.count - 1) / (labels - 1)
                    let cx = x(index)
                    if i != 0 && i < labels - 1 {
                        canvas.stroke(Path { path in
                            path.move(to: CGPoint(x: cx, y: 0))
                            path.addLine(to: CGPoint(x: cx, y: area.height))
                        }, with: .color(Ink.line.opacity(0.6)), lineWidth: 0.6 * Self.unit)
                    }
                    let anchor: UnitPoint = i == 0 ? .leading : i == labels - 1 ? .trailing : .center
                    let label = series.timestamp(series.bars[index], axis: true, multiDay: multiDay)
                    canvas.draw(Text(label).font(font).foregroundStyle(Ink.muted),
                                at: CGPoint(x: cx, y: area.height + footer / 2), anchor: anchor)
                    if visible.count == 1 { break }
                }
            }

            var layer = canvas
            layer.clip(to: Path(plot))
            let width = min(22 * Self.unit, max(0.65, step * 0.68))
            var line = Path()
            for i in indices {
                let bar = series.bars[i]
                let color = bar.rising ? Ink.up : Ink.down
                let cx = x(i)
                if showVolume, maxVolume > 0, bar.volume > 0 {
                    let height = CGFloat(bar.volume / maxVolume) * volumeHeight
                    let rect = CGRect(x: cx - width / 2, y: area.height - height, width: width, height: height)
                    canvas.fill(Path(rect), with: .color(color.opacity(0.42)))
                }
                if type == .candles {
                    var wick = Path()
                    wick.move(to: CGPoint(x: cx, y: y(bar.high)))
                    wick.addLine(to: CGPoint(x: cx, y: y(bar.low)))
                    layer.stroke(wick, with: .color(color), lineWidth: max(0.8, min(Self.unit, step)))
                    let top = y(max(bar.open, bar.close))
                    let height = max(1, abs(y(bar.open) - y(bar.close)))
                    layer.fill(Path(CGRect(x: cx - width / 2, y: top, width: width, height: height)),
                               with: .color(color))
                } else {
                    let point = CGPoint(x: cx, y: y(bar.close))
                    if i == indices.first { line.move(to: point) } else { line.addLine(to: point) }
                }
            }
            if type == .line {
                if visible.count == 1 {
                    let r = 2.5 * Self.unit
                    let point = CGRect(x: x(indices.lowerBound) - r, y: y(first.close) - r, width: 2 * r, height: 2 * r)
                    layer.fill(Path(ellipseIn: point), with: .color(Ink.accent))
                }
                layer.stroke(line, with: .color(Ink.accent),
                             style: StrokeStyle(lineWidth: 1.8 * Self.unit, lineCap: .round, lineJoin: .round))
            }
            if showStudies {
                for (n, study) in series.studies.enumerated() where study.overlay {
                    for samples in study.lines where samples.count == series.bars.count {
                        var path = Path()
                        var resume = true
                        for i in indices {
                            guard let value = samples[i] else { resume = true; continue }
                            let point = CGPoint(x: x(i), y: y(value))
                            if resume { path.move(to: point) } else { path.addLine(to: point) }
                            resume = false
                        }
                        layer.stroke(path, with: .color(Ink.studies[n % Ink.studies.count]), lineWidth: 1.2 * Self.unit)
                    }
                }
            }
            if axis > 0 {
                let cy = y(last.close)
                let color = last.rising ? Ink.up : Ink.down
                if window.through == nil {
                    canvas.stroke(Path { p in
                        p.move(to: CGPoint(x: 0, y: cy))
                        p.addLine(to: CGPoint(x: plot.width, y: cy))
                    }, with: .color(color.opacity(0.72)), style: StrokeStyle(lineWidth: Self.unit, dash: [3, 4]))
                }
                let pill = CGRect(x: plot.width, y: cy - 10 * Self.unit, width: axis, height: 20 * Self.unit)
                canvas.fill(Path(roundedRect: pill, cornerRadius: 4 * Self.unit), with: .color(color))
                canvas.draw(Text(price.text(last.close)).font(font).bold().foregroundStyle(Ink.base),
                            at: CGPoint(x: pill.midX, y: pill.midY))
            }
            if let time = window.inspection, let i = visible.firstIndex(where: { $0.time == time }) {
                let center = CGPoint(x: x(i), y: y(visible[i].close))
                canvas.stroke(Path { p in
                    p.move(to: CGPoint(x: center.x, y: 0))
                    p.addLine(to: CGPoint(x: center.x, y: area.height))
                    p.move(to: CGPoint(x: 0, y: center.y))
                    p.addLine(to: CGPoint(x: plot.width, y: center.y))
                }, with: .color(Ink.bright), style: StrokeStyle(lineWidth: 1, dash: [2, 3]))
                canvas.fill(Path(ellipseIn: CGRect(x: center.x - 4, y: center.y - 4, width: 8, height: 8)),
                            with: .color(Ink.bright))
            }
        }
        .accessibilityLabel("Kurschart \(series.name), \(series.interval.title)")
        .accessibilityValue(series.bars.last.map { series.prices.text($0.close) } ?? "Keine Kerzen")
    }
}
