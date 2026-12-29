import Foundation

/// Gemeinsame Abbildung für die Kerzen und die Berührungspunkte. Die Zeitachse
/// überspringt Börsenpausen. Die Höhe enthält weder Achsen noch Volumen.
struct PlotScale: Sendable {
    let indices: Range<Int>
    let minimum: Double
    let maximum: Double
    let maxVolume: Double
    let size: CGSize
    let step: CGFloat
    let tick: Double

    init?(series: Series, window: ChartWindow, area: CGSize, volume: Bool) {
        indices = window.range(in: series.bars)
        let visible = series.bars[indices]
        guard let low = visible.map(\.low).min(), let high = visible.map(\.high).max(),
              area.width > 4, area.height > 8, area.width.isFinite, area.height.isFinite,
              series.tick.isFinite, series.tick > 0 else { return nil }
        tick = series.tick
        let span = max(high - low, tick * 4)
        maximum = (high + low) / 2 + span * 0.57
        minimum = (high + low) / 2 - span * 0.57
        guard maximum > minimum, (maximum - minimum).isFinite else { return nil }
        maxVolume = volume ? visible.map(\.volume).max() ?? 0 : 0
        size = CGSize(width: area.width, height: area.height * (maxVolume > 0 ? 0.84 : 1))
        step = size.width / CGFloat(visible.count)
    }

    func x(_ index: Int) -> CGFloat { (CGFloat(index - indices.lowerBound) + 0.5) * step }
    func y(_ price: Double) -> CGFloat { CGFloat((maximum - price) / (maximum - minimum)) * size.height }

    func anchor(at point: CGPoint, in bars: [Candle], close: Bool) -> DrawingPoint? {
        guard point.x >= 0, point.x < size.width, point.y >= 0, point.y <= size.height,
              bars.count >= indices.upperBound else { return nil }
        let i = min(indices.upperBound - 1, indices.lowerBound + Int(point.x / step))
        let price = maximum - Double(point.y / size.height) * (maximum - minimum)
        let value = close ? bars[i].close : (price / tick).rounded() * tick
        guard value.isFinite else { return nil }
        return DrawingPoint(time: bars[i].time, price: value)
    }
}

struct DrawingPoint: Codable, Equatable, Sendable {
    let time: Int64
    let price: Double
}

/// Eine Waagerechte bleibt sichtbar, auch wenn ihre ursprüngliche Kerze
/// die vom Mac gelieferte Historie verlassen hat.
struct ChartDrawing: Codable, Identifiable, Equatable, Sendable {
    let id: UUID
    let selection: Selection
    let start: DrawingPoint
    let end: DrawingPoint?

    init(selection: Selection, start: DrawingPoint, end: DrawingPoint? = nil) {
        id = UUID()
        self.selection = selection
        self.start = start
        self.end = end
    }

    var valid: Bool {
        (1...128).contains(selection.symbol.utf8.count) && start.price.isFinite &&
            (end.map { $0.time != start.time && $0.price.isFinite } ?? true)
    }
}

struct DrawingBook: Sendable {
    private(set) var items: [ChartDrawing] = []

    init(_ entries: [ChartDrawing] = []) {
        for entry in entries { add(entry) }
    }

    func drawings(for selection: Selection) -> [ChartDrawing] {
        items.filter { $0.selection == selection }
    }

    @discardableResult
    mutating func add(_ entry: ChartDrawing) -> Bool {
        guard entry.valid, !items.contains(where: { $0.id == entry.id }) else { return false }
        items.append(entry)
        return true
    }

    mutating func remove(_ id: UUID) { items.removeAll { $0.id == id } }

    @discardableResult
    mutating func retain(_ available: Set<String>) -> Bool {
        let before = items.count
        items.removeAll { !available.contains($0.selection.symbol) }
        return items.count != before
    }
}

/// Gemessen wird zwischen zwei Schlusskursen in Tippreihenfolge. Für
/// nicht positive Ausgangskurse wäre eine Rendite missverständlich.
struct PriceMeasurement: Equatable, Sendable {
    let from: DrawingPoint
    let to: DrawingPoint
    let intervals: Int

    init?(from: DrawingPoint, to: DrawingPoint, bars: [Candle]) {
        guard let a = bars.firstIndex(where: { $0.time == from.time }),
              let b = bars.firstIndex(where: { $0.time == to.time }), a != b,
              (to.price - from.price).isFinite else { return nil }
        self.from = from
        self.to = to
        intervals = abs(b - a)
    }

    var difference: Double { to.price - from.price }
    var percent: Double? {
        let value = difference / from.price * 100
        return from.price > 0 && value.isFinite ? value : nil
    }
}

enum DrawingTool: String, CaseIterable, Sendable {
    case measure, level, trend
}

/// Der erste Tipp wird erst mit dem zweiten zu einer Linie. Eine temporäre
/// Messung gehört ausdrücklich nicht zum gespeicherten Zeichnungsbuch.
struct DrawingSession: Equatable, Sendable {
    var tool: DrawingTool?
    private(set) var first: DrawingPoint?
    private(set) var measurement: PriceMeasurement?
    private(set) var needsDifferentBar = false

    mutating func place(_ point: DrawingPoint, on series: Series) -> ChartDrawing? {
        guard let tool, point.price.isFinite, series.bars.contains(where: { $0.time == point.time }) else { return nil }
        if tool == .level {
            self = DrawingSession()
            return ChartDrawing(selection: series.selection, start: point)
        }
        guard let first, measurement == nil, series.bars.contains(where: { $0.time == first.time }) else {
            self.first = point
            measurement = nil
            needsDifferentBar = false
            return nil
        }
        guard first.time != point.time else {
            needsDifferentBar = true
            return nil
        }
        needsDifferentBar = false
        if tool == .measure {
            measurement = PriceMeasurement(from: first, to: point, bars: series.bars)
            return nil
        }
        self = DrawingSession()
        return ChartDrawing(selection: series.selection, start: first, end: point)
    }
}
