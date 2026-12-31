import Foundation

/// Der große Kurs im Vollbild der Watch.
struct WatchPrice: Equatable, Sendable {
    let text: String
    /// Die Kerze, deren Schluss gezeigt wird. Ohne sie ist es der Kurs der Liste.
    let bar: Candle?

    /// Vorbörsliche Kurse stehen am Mac nur in der Liste, nicht in den Kerzen.
    /// Der Kerzenschluss gilt deshalb erst beim Ablesen oder Zurückschieben,
    /// oder wenn die Liste noch keinen Kurs hat.
    init?(quote: Quote?, series: Series?, window: ChartWindow) {
        if window.followsLatest(in: series?.bars ?? []), let quote, quote.hasPrice {
            text = quote.priceText
            bar = nil
            return
        }
        guard let series, let time = window.readingTime(in: series.bars),
              let shown = series.bars.last(where: { $0.time == time }) else { return nil }
        text = series.prices.text(shown.close)
        bar = shown
    }

    /// Kurzer Hinweis, wenn Kurs oder Kerzen nicht live sind. Vom Zustand des
    /// Charts passt nur der Anfang, etwa „IB Vorbörse“ ohne den Kurs dahinter.
    static func note(quote: Quote?, status: String) -> String? {
        if quote?.stale == true { return "Veraltet" }
        if quote?.delayed == true { return "Verzögert" }
        guard status != "live" else { return nil }
        return status.split(whereSeparator: { $0 == "·" || $0.isNewline }).first?
            .trimmingCharacters(in: .whitespaces)
    }
}

extension ChartWindow {
    /// Weder abgelesen noch zu älteren Kerzen verschoben. Der Zoom zählt nicht,
    /// eine abgelesene Kerze, die aus dem Bild gewandert ist, auch nicht mehr.
    func followsLatest(in bars: [Candle]) -> Bool {
        through == nil && !bars[range(in: bars)].contains { $0.time == inspection }
    }
}
