import Foundation

/// Bei neuen Kerzen bleibt ein zurückgeschobener Ausschnitt verankert.
/// Ohne Anker folgt er der letzten Kerze.
struct ChartWindow: Equatable, Sendable {
    var count: Int = 72
    var through: Int64?
    var inspection: Int64?

    func range(in bars: [Candle]) -> Range<Int> {
        let width = min(max(count, 1), bars.count)
        let end = through.map { time in
            max(width, bars.firstIndex { $0.time > time } ?? bars.count)
        } ?? bars.count
        return (end - width)..<end
    }

    mutating func move(by steps: Int, in bars: [Candle]) {
        let shown = range(in: bars)
        let end = min(max(shown.count, shown.upperBound + steps), bars.count)
        through = end == bars.count ? nil : bars[end - 1].time
        inspection = nil
    }

    mutating func zoom(to size: Int) {
        count = min(max(12, size), 360)
        inspection = nil
    }

    /// Die Fernbedienung und VoiceOver ziehen das Fadenkreuz kerzenweise.
    /// Am Rand wandert der Ausschnitt mit, ohne die Auswahl zu verlieren.
    mutating func stepInspection(by delta: Int, in bars: [Candle]) {
        guard !bars.isEmpty else { return }
        let visible = range(in: bars)
        let current = inspection.flatMap { time in bars.firstIndex { $0.time == time } } ?? visible.upperBound - 1
        let target = current + min(max(-current, delta), bars.count - 1 - current)
        if target < visible.lowerBound {
            move(by: target - visible.lowerBound, in: bars)
        } else if target >= visible.upperBound {
            move(by: target - visible.upperBound + 1, in: bars)
        }
        inspection = bars[target].time
    }

    mutating func inspect(at fraction: Double, in bars: [Candle]) {
        let visible = bars[range(in: bars)]
        guard !visible.isEmpty, fraction.isFinite else { return }
        let offset = min(visible.count - 1, Int(max(0, min(1, fraction)) * Double(visible.count)))
        let time = visible[visible.startIndex + offset].time
        inspection = inspection == time ? nil : time
    }

    func readingTime(in bars: [Candle]) -> Int64? {
        let visible = bars[range(in: bars)]
        if let inspection, visible.contains(where: { $0.time == inspection }) { return inspection }
        return visible.last?.time
    }

    /// Die Preisachse rundet auf den Tick, OHLC bleibt unverändert.
    static func grid(minimum: Double, maximum: Double, tick: Double, target: Int) -> [Double] {
        let span = maximum - minimum
        guard span > 0, span.isFinite, tick > 0 else { return [] }
        let raw = span / Double(max(1, target))
        let base = pow(10, floor(log10(raw)))
        let step = [1.0, 2, 2.5, 5, 10].map { $0 * base }.first { $0 >= raw } ?? raw
        let delta = max(1, (step / tick).rounded()) * tick
        let low = (minimum / delta).rounded(.up)
        return (0...max(3, target * 2)).map { i in
            ((low + Double(i)) * delta / tick).rounded() * tick
        }.filter { $0 >= minimum && $0 <= maximum }
    }
}
