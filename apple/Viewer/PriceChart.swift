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
    /// Achsentexte stehen damit in 23 pt, aus der Entfernung noch lesbar.
    nonisolated static let unit: CGFloat = 2.1
    private static let axisWeight = Font.Weight.medium
    #else
    nonisolated static let unit: CGFloat = 1.0
    private static let axisWeight = Font.Weight.regular
    #endif
    /// Höhe der Zeitachse. Die Berührungspunkte rechnen mit demselben Wert.
    static let footer: CGFloat = 25 * unit

    /// Breite der Preisachse für den breitesten Preis der Reihe. So springt
    /// die Fläche nicht, wenn der Kurs eine Stelle gewinnt.
    static func margin(width: CGFloat, series: Series) -> CGFloat {
        #if os(watchOS)
        0
        #else
        let prices = [series.bars.last?.close, series.bars.map(\.high).max(), series.bars.map(\.low).min()]
        let widest = prices.compactMap { $0 }.map { price in
            series.prices.text(price).reduce(CGFloat(0)) { $0 + ($1.isNumber ? 7.2 : 4) }
        }.max() ?? 36
        return min(width * 0.32, max(50, widest + 15) * unit)
        #endif
    }

    /// Höhen der Schilder für den letzten und den abgelesenen Kurs. Nahe
    /// Kurse rücken auseinander, der höhere Kurs bleibt dabei immer oben.
    private static func tagCenters(last: CGFloat, reading: CGFloat?, height: CGFloat) -> (CGFloat, CGFloat?) {
        let gap = 19 * unit, edge = 9 * unit
        guard let reading, abs(last - reading) < gap else { return (last, reading) }
        if last < reading {
            let top = max(edge, reading - gap)
            return (top, max(reading, top + gap))
        }
        let bottom = min(height - edge, reading + gap)
        return (bottom, min(reading, bottom - gap))
    }

    var body: some View {
        Canvas { canvas, size in
            let axis = showsAxes ? Self.margin(width: size.width, series: series) : 0
            let footer = axis == 0 ? 0 : Self.footer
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
            let font = Font.system(size: 11 * Self.unit, weight: Self.axisWeight).monospacedDigit()
            let hairline = StrokeStyle(lineWidth: 0.5 * Self.unit)
            let inspected = window.inspection.flatMap { time in visible.firstIndex { $0.time == time } }
            // Schilder für den letzten und den abgelesenen Kurs verdecken die Achse.
            let (lastTag, reading) = Self.tagCenters(
                last: y(last.close),
                reading: inspected.flatMap { $0 == visible.indices.last ? nil : y(visible[$0].close) },
                height: plot.height)
            let tags = [lastTag, reading].compactMap { $0 }
            func tag(_ value: Double, at center: CGFloat, fill: Color, text: Color) {
                let box = CGRect(x: plot.width + 3 * Self.unit, y: center - 9 * Self.unit,
                                 width: axis - 3 * Self.unit, height: 18 * Self.unit)
                canvas.fill(Path(roundedRect: box, cornerRadius: 3 * Self.unit), with: .color(fill))
                // Zweiunddreißigstel mit Bruchteil sind breiter als die Achse.
                let room = box.width - 9 * Self.unit
                func label(_ points: CGFloat) -> GraphicsContext.ResolvedText {
                    let font = Font.system(size: points, weight: .semibold).monospacedDigit()
                    return canvas.resolve(Text(price.text(value)).font(font).foregroundStyle(text))
                }
                let points = 11 * Self.unit
                let width = label(points).measure(in: size).width
                canvas.draw(label(width > room ? points * room / width : points),
                            at: CGPoint(x: size.width - 6 * Self.unit, y: box.midY), anchor: .trailing)
            }
            if let from = series.weekendFrom, let i = visible.firstIndex(where: { $0.time >= from }) {
                let start = x(i) - step / 2
                // Als Schleier, damit er auch auf den Karten des Verlaufs zu sehen ist.
                canvas.fill(Path(CGRect(x: start, y: 0, width: plot.width - start, height: area.height)),
                            with: .color(Ink.bright.opacity(0.07)))
            }
            if axis > 0 {
                let grid = ChartWindow.grid(minimum: minPrice, maximum: maxPrice, tick: series.tick,
                                            target: max(3, Int(plot.height / (40 * Self.unit))))
                for value in grid {
                    let cy = y(value)
                    canvas.stroke(Path { path in
                        path.move(to: CGPoint(x: 0, y: cy))
                        path.addLine(to: CGPoint(x: plot.width, y: cy))
                    }, with: .color(Ink.line), style: hairline)
                    if tags.allSatisfy({ abs(cy - $0) > 16 * Self.unit }) && cy >= 7 && cy < plot.height - 7 {
                        canvas.draw(Text(price.text(value)).font(font).foregroundStyle(Ink.muted),
                                    at: CGPoint(x: size.width - 6 * Self.unit, y: cy), anchor: .trailing)
                    }
                }
                let spacing = max(62 * Self.unit, plot.width / 7)
                let marks = TimeMark.marks(series: series, visible: indices, step: step, spacing: spacing)
                for mark in marks {
                    let cx = x(mark.index)
                    let label = canvas.resolve(Text(mark.label).font(font).foregroundStyle(Ink.muted))
                    let half = label.measure(in: size).width / 2
                    guard cx >= half || marks.count == 1 else { continue }
                    canvas.stroke(Path { path in
                        path.move(to: CGPoint(x: cx, y: 0))
                        path.addLine(to: CGPoint(x: cx, y: area.height))
                    }, with: .color(Ink.line.opacity(0.6)), style: hairline)
                    canvas.draw(label, at: CGPoint(x: max(half, cx), y: area.height + footer / 2))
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
                    canvas.fill(Path(rect), with: .color(color.opacity(0.26)))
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
                    }, with: .color(color.opacity(0.7)), style: StrokeStyle(lineWidth: 0.75 * Self.unit, dash: [2, 3]))
                }
                tag(last.close, at: lastTag, fill: color, text: Ink.base)
            }
            if let i = inspected {
                let center = CGPoint(x: x(i), y: y(visible[i].close))
                canvas.stroke(Path { p in
                    p.move(to: CGPoint(x: center.x, y: 0))
                    p.addLine(to: CGPoint(x: center.x, y: area.height))
                    p.move(to: CGPoint(x: 0, y: center.y))
                    p.addLine(to: CGPoint(x: plot.width, y: center.y))
                }, with: .color(Ink.muted), style: StrokeStyle(lineWidth: 0.75 * Self.unit))
                let r = 3.5 * Self.unit
                let dot = Path(ellipseIn: CGRect(x: center.x - r, y: center.y - r, width: 2 * r, height: 2 * r))
                canvas.fill(dot, with: .color(Ink.bright))
                canvas.stroke(dot, with: .color(Ink.base), lineWidth: 1.5 * Self.unit)
                if axis > 0, let reading {
                    tag(visible[i].close, at: reading, fill: Ink.selected, text: Ink.bright)
                }
            }
        }
        .accessibilityLabel("Kurschart \(series.name), \(series.interval.title)")
        .accessibilityValue(series.bars.last.map { series.prices.text($0.close) } ?? "Keine Kerzen")
    }
}

/// Beschriftungen liegen auf runden Zeiten der Börsenuhr. Der Beginn eines
/// Tages steht als Datum, dazwischen genügt die Uhrzeit.
struct TimeMark {
    let index: Int
    let label: String

    private enum Unit {
        case minutes(Int), days(Int), weeks(Int), months(Int)
    }

    private static let units: [Unit] = [1, 2, 5, 10, 15, 30, 60, 120, 180, 240, 360, 720].map(Unit.minutes)
        + [.days(1), .days(2), .weeks(1), .weeks(2)] + [1, 2, 3, 6, 12, 24, 60, 120].map(Unit.months)

    static func marks(series: Series, visible: Range<Int>, step: CGFloat, spacing: CGFloat) -> [TimeMark] {
        guard !visible.isEmpty, step > 0, spacing > 0 else { return [] }
        let clock = series.clock
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = clock
        // Eine Kerze vor dem Ausschnitt, damit auch der linke Rand eine Grenze sein kann.
        let start = max(0, visible.lowerBound - 1)
        let bars = series.bars[start..<visible.upperBound]
        let local = bars.map { Int($0.time) + clock.secondsFromGMT(for: $0.date) }
        let day = local.map { Int((Double($0) / 86400).rounded(.down)) }
        lazy var month = bars.map { bar in
            let parts = calendar.dateComponents([.year, .month], from: bar.date)
            return (parts.year ?? 0) * 12 + (parts.month ?? 1) - 1
        }
        let limit = CGFloat(visible.count) * step / spacing
        for unit in units {
            let keys: [Int] = switch unit {
            case .minutes(let n): local.map { Int((Double($0) / Double(n * 60)).rounded(.down)) }
            case .days(let n): day.map { $0 / n }
            // Der 1.1.1970 war ein Donnerstag, Wochen beginnen am Montag.
            case .weeks(let n): day.map { ($0 + 3) / 7 / n }
            case .months(let n): month.map { $0 / n }
            }
            let hits = keys.indices.dropFirst().filter { keys[$0] != keys[$0 - 1] }
            guard !hits.isEmpty, CGFloat(hits.count) <= limit else { continue }
            var kept: [Int] = []
            for hit in hits {
                // Nach einer Börsenpause drängen sich Marken; der Tagesbeginn gewinnt.
                if let previous = kept.last, CGFloat(hit - previous) * step < spacing * 0.8 {
                    guard day[hit] != day[hit - 1], day[previous] == day[previous - 1] else { continue }
                    kept.removeLast()
                }
                kept.append(hit)
            }
            return kept.map { i in
                let date = series.bars[start + i].date
                var style = Date.FormatStyle(date: .omitted, time: .omitted, locale: Locale(identifier: "de_DE"),
                                             calendar: calendar, timeZone: clock)
                switch unit {
                case .minutes where day[i] == day[i - 1]:
                    style = style.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits)
                case .months where month[i] / 12 != month[i - 1] / 12:
                    style = style.year()
                case .months:
                    style = style.month(.abbreviated)
                default:
                    style = style.day(.twoDigits).month(.twoDigits)
                }
                return TimeMark(index: start + i, label: date.formatted(style))
            }
        }
        let first = visible.lowerBound
        return [TimeMark(index: first, label: series.timestamp(series.bars[first], axis: true))]
    }
}
