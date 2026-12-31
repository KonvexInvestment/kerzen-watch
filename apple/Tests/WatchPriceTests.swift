import Foundation
import Testing
@testable import KerzenCore

struct WatchPriceTests {
    private let series = Series(id: "ALFA", name: "ALFA", interval: .day, tick: 0.01, zone: "UTC", status: "live",
                                extended: false, continuous: false, weekendFrom: nil,
                                bars: (0..<40).map { i in
                                    Candle(time: Int64(i), open: 100, high: 180, low: 90,
                                           close: 100 + Double(i), volume: 0)
                                }, studies: [])

    private func quote(_ price: String, change: String = "+1.25%", stale: Bool = false) -> Quote {
        Quote(id: "ALFA", name: "ALFA", price: price, change: change, stale: stale, spark: [],
              performance: [], open: [])
    }

    @Test func fullChartShowsTheListPriceUntilACandleIsRead() {
        var window = ChartWindow(count: 32)
        let premarket = quote("142.75")
        #expect(WatchPrice(quote: premarket, series: series, window: window) ==
                WatchPrice(quote: premarket, series: nil, window: window))
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.text == "142.75")
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.bar == nil)

        // Zoomen allein ist kein Ablesen.
        window.zoom(to: 12)
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.bar == nil)

        // Auch die neueste Kerze zeigt beim Antippen ihren eigenen Schluss.
        window.inspect(at: 1, in: series.bars)
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.text == "139.00")
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.bar == series.bars[39])

        // Links aus dem Bild gewandert, aber noch in der Reihe.
        window.inspection = series.bars[27].time
        #expect(window.count == 12 && WatchPrice(quote: premarket, series: series, window: window)?.bar == nil)
        window.inspection = series.bars[28].time
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.bar == series.bars[28])

        // Ist die abgelesene Kerze aus der Reihe gefallen, fehlt auch das Fadenkreuz.
        window.inspection = -1
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.bar == nil)

        window = ChartWindow(count: 32)
        window.move(by: -5, in: series.bars)
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.text == "134.00")
        window.move(by: 5, in: series.bars)
        #expect(WatchPrice(quote: premarket, series: series, window: window)?.text == "142.75")
    }

    @Test func withoutAListPriceTheCandleCloseIsMarkedAsSuch() {
        let window = ChartWindow(count: 32)
        let waiting = WatchPrice(quote: quote("..."), series: series, window: window)
        #expect(waiting?.text == "139.00" && waiting?.bar == series.bars[39])
        #expect(WatchPrice(quote: nil, series: series, window: window)?.bar == series.bars[39])
        #expect(WatchPrice(quote: quote("..."), series: nil, window: window) == nil)
        for text in ["kein Kurs", "kein Abo", "Linien voll", "n. def."] {
            #expect(WatchPrice(quote: quote(text), series: series, window: window)?.bar == series.bars[39])
        }
        for text in ["112'16.5", "~6050.25", "-3.25"] {
            #expect(WatchPrice(quote: quote(text), series: series, window: window)?.text == text)
        }
    }

    @Test func noteNamesTheReasonInOneShortLine() {
        #expect(WatchPrice.note(quote: quote("1"), status: "live") == nil)
        #expect(WatchPrice.note(quote: quote("1"), status: "IB Vorbörse · 142.75") == "IB Vorbörse")
        #expect(WatchPrice.note(quote: quote("1"), status: "IBKR offline\nLetzte Kerze 01.02.2026") == "IBKR offline")
        #expect(WatchPrice.note(quote: quote("1", stale: true), status: "live") == "Veraltet")
        #expect(WatchPrice.note(quote: quote("1", change: "verz."), status: "live") == "Verzögert")
    }
}
