import Foundation
import Testing
@testable import KerzenCore

struct DrawingTests {
    private let series = Series(id: "A", name: "Test", interval: .five, tick: 0.25, zone: "UTC",
                                status: "live", extended: false, continuous: false, weekendFrom: nil,
                                bars: [
                                    Candle(time: 1, open: 100, high: 102, low: 99, close: 100, volume: 0),
                                    Candle(time: 301, open: 100, high: 104, low: 100, close: 103, volume: 9),
                                    Candle(time: 50_001, open: 103, high: 106, low: 101, close: 105, volume: 4)
                                ], studies: [])

    @Test func scaleAlignsCandlesWithTouchesAndExcludesTheAxes() throws {
        let area = CGSize(width: 300, height: 200)
        let scale = try #require(PlotScale(series: series, window: ChartWindow(), area: area, volume: true))
        #expect(scale.size.height == 168)
        #expect(scale.x(2) == 250)
        let tap = CGPoint(x: scale.x(1), y: scale.y(101.38))
        let point = try #require(scale.anchor(at: tap, in: series.bars, close: false))
        #expect(point.time == 301 && point.price == 101.5)
        #expect(scale.anchor(at: tap, in: series.bars, close: true)?.price == 103)
        for bad in [CGPoint(x: 0, y: 170), CGPoint(x: 300, y: 4), CGPoint(x: -1, y: 5), CGPoint(x: CGFloat.nan, y: 1)] {
            #expect(scale.anchor(at: bad, in: series.bars, close: true) == nil)
        }
        let pan = ChartWindow(count: 2, through: 301)
        let old = try #require(PlotScale(series: series, window: pan, area: area, volume: false))
        #expect(old.size.height == 200)
        #expect(old.anchor(at: CGPoint(x: 299, y: 199), in: series.bars, close: true)?.time == 301)
        #expect(PlotScale(series: series, window: pan, area: CGSize(width: 0, height: 0), volume: false) == nil)
    }

    @Test func measurementUsesBarDistanceAndTapOrder() throws {
        let a = DrawingPoint(time: 1, price: 100)
        let b = DrawingPoint(time: 50_001, price: 105)
        var session = DrawingSession(tool: .measure)
        #expect(session.place(a, on: series) == nil)
        #expect(session.place(a, on: series) == nil)
        #expect(session.needsDifferentBar)
        #expect(session.place(b, on: series) == nil)
        let measure = try #require(session.measurement)
        #expect(measure.difference == 5 && measure.percent == 5 && measure.intervals == 2)
        #expect(session.place(b, on: series) == nil)
        #expect(session.measurement == nil)
        #expect(session.place(a, on: series) == nil)
        #expect(session.measurement?.difference == -5)
        for price in [0.0, -20.0] {
            let from = DrawingPoint(time: a.time, price: price)
            let result = try #require(PriceMeasurement(from: from, to: b, bars: series.bars))
            #expect(result.percent == nil)
        }
    }

    @Test func drawingsStayOnTheirOwnChartAndDevice() async throws {
        var trend = DrawingSession(tool: .trend)
        let a = DrawingPoint(time: 1, price: 100)
        let b = DrawingPoint(time: 301, price: 102)
        #expect(trend.place(a, on: series) == nil)
        let proposed = trend.place(b, on: series)
        let segment = try #require(proposed)
        #expect(trend.tool == nil && segment.end == b)
        var level = DrawingSession(tool: .level)
        let placed = level.place(a, on: series)
        let line = try #require(placed)
        #expect(line.end == nil && level.tool == nil)
        var book = DrawingBook([line, segment, segment])
        #expect(book.drawings(for: series.selection) == [line, segment])
        #expect(book.drawings(for: Selection(symbol: "A", interval: .day)).isEmpty)
        #expect(book.drawings(for: Selection(symbol: "B", interval: .five)).isEmpty)
        let duplicate = book.add(ChartDrawing(selection: series.selection, start: a, end: a))
        let invalid = book.add(ChartDrawing(selection: series.selection, start: DrawingPoint(time: 0, price: .nan)))
        #expect(!duplicate && !invalid)
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let library = DeviceLibrary(support: folder, cache: folder)
        let source = UUID()
        try await library.save(book, source: source)
        let saved = try await library.loadDrawings(source: source)
        #expect(saved.items == [line, segment])
        let other = try await library.loadDrawings(source: UUID())
        #expect(other.items.isEmpty)
        book.remove(line.id)
        #expect(book.items == [segment])
        #expect(book.retain(["B"]) && book.items.isEmpty)
        try await library.clear()
        let removed = try await library.loadDrawings(source: source)
        #expect(removed.items.isEmpty)
    }
}
