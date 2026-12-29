import Foundation

/// Ergänzungen auf Basis der empfangenen Kerzen. Ein gleichnamiger
/// Mac-Indikator hat Vorrang, da der Mac eine längere Historie haben kann.
enum LocalStudy: String, CaseIterable, Sendable {
    case ema20 = "EMA 20"
    case sma50 = "SMA 50"
    case rsi14 = "RSI 14"

    func study(in bars: [Candle]) -> Study {
        let closes = bars.map(\.close)
        let values = switch self {
        case .ema20: Self.ema(closes, length: 20)
        case .sma50: Self.sma(closes, length: 50)
        case .rsi14: Self.rsi(closes, length: 14)
        }
        return Study(label: rawValue, overlay: self != .rsi14, lines: [values])
    }

    /// Wie in kw-core beginnt die Glättung mit dem ersten Schlusskurs.
    static func ema(_ closes: [Double], length: Int) -> [Double?] {
        let alpha = 2.0 / Double(length + 1)
        var previous = closes.first ?? 0
        return closes.enumerated().map { index, value in
            if previous != value { previous = alpha * value + (1 - alpha) * previous }
            return index + 1 >= length ? previous : nil
        }
    }

    static func sma(_ closes: [Double], length: Int) -> [Double?] {
        var sum = 0.0
        return closes.indices.map { index in
            sum += closes[index]
            if index >= length { sum -= closes[index - length] }
            return index + 1 >= length ? sum / Double(length) : nil
        }
    }

    /// Wilders Durchschnitt über die ersten n Differenzen, danach rekursiv.
    static func rsi(_ closes: [Double], length: Int) -> [Double?] {
        var points = [Double?](repeating: nil, count: closes.count)
        guard closes.count > length else { return points }
        var gain = 0.0
        var loss = 0.0
        let n = Double(length)
        for i in 1..<closes.count {
            let change = closes[i] - closes[i - 1]
            let up = max(change, 0)
            let down = max(-change, 0)
            if i <= length {
                gain += up
                loss += down
                if i < length { continue }
                gain /= n
                loss /= n
            } else {
                gain = (gain * (n - 1) + up) / n
                loss = (loss * (n - 1) + down) / n
            }
            points[i] = loss == 0 ? 100 : 100 - 100 / (1 + gain / loss)
        }
        return points
    }
}

extension Series {
    func displaying(mac: Bool, local: [LocalStudy]) -> Series {
        var visible = mac ? studies : []
        for study in local where !visible.contains(where: { $0.label == study.rawValue }) {
            visible.append(study.study(in: bars))
        }
        return Series(id: id, name: name, interval: interval, tick: tick, zone: zone, status: status,
                      extended: extended, continuous: continuous, weekendFrom: weekendFrom,
                      bars: bars, studies: visible)
    }
}

extension ChartWindow {
    /// Fixiert beim Spreizen die Kerze unter den Fingern. Wer am aktuellen
    /// Rand zoomt, folgt den neuen Kerzen weiterhin.
    mutating func zoom(to size: Int, anchor: Double, in bars: [Candle]) {
        guard !bars.isEmpty, anchor.isFinite else { return }
        let visible = range(in: bars)
        let fraction = min(1.0, max(0.0, anchor))
        let pivot = Double(visible.lowerBound) + fraction * Double(visible.count)
        zoom(to: min(size, bars.count))
        let width = min(count, bars.count)
        let nextEnd = Int((pivot + (1 - fraction) * Double(width)).rounded())
        let end = max(width, min(bars.count, nextEnd))
        through = end == bars.count ? nil : bars[end - 1].time
    }
}
