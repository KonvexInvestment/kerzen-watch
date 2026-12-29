import SwiftUI

struct TVWall: View {
    let page: ChartPage
    let snapshot: Snapshot
    let interval: Interval
    let plot: PlotType
    let offline: Bool
    @FocusState.Binding var focus: String?
    let open: (Quote) -> Void

    var body: some View {
        let n = page.columns
        let lines = page.rowCount
        let gap: CGFloat = n == 4 ? 14 : 18
        let tiles = Dictionary(uniqueKeysWithValues: (snapshot.grid ?? [])
            .filter { $0.interval == interval }
            .map { ($0.id, $0) })
        GeometryReader { geometry in
            let width = max(1, (geometry.size.width - gap * CGFloat(n - 1)) / CGFloat(n))
            let height = max(1, (geometry.size.height - gap * CGFloat(lines - 1)) / CGFloat(lines))
            VStack(spacing: gap) {
                ForEach(0..<lines, id: \.self) { row in
                    HStack(spacing: gap) {
                        ForEach(0..<n, id: \.self) { column in
                            let i = row * n + column
                            if page.rows.indices.contains(i) {
                                let quote = page.rows[i]
                                let tile = tiles[quote.id]
                                Button { open(quote) } label: {
                                    TVTile(quote: quote, series: tile, legacy: snapshot.grid == nil,
                                           plot: plot, large: n <= 3, offline: offline, note: snapshot.note)
                                        .frame(width: width, height: height)
                                }
                                .buttonStyle(TVButtonStyle(card: true))
                                .focused($focus, equals: quote.id)
                                .accessibilityLabel("\(quote.name), \(quote.priceText), \(quote.change)")
                                .accessibilityValue(tile?.bars.isEmpty == false ? "\(interval.title), \(tile?.bars.count ?? 0) Kerzen" : snapshot.grid == nil ? "Tagesverlauf" : "Ohne Kerzen")
                                .accessibilityIdentifier("grid.tile." + quote.id)
                            }
                        }
                    }
                }
            }
        }
        .focusSection()
    }
}

private struct TVTile: View {
    let quote: Quote
    let series: Series?
    let legacy: Bool
    let plot: PlotType
    let large: Bool
    let offline: Bool
    let note: String?

    private var status: String? {
        guard let series else {
            if offline { return "Offline" }
            if note == "Raster wird geladen" || note == nil { return "Wird geladen …" }
            return note
        }
        if series.bars.isEmpty {
            return series.status == "lädt" ? "Wird geladen …" : series.status
        }
        return nil
    }

    var body: some View {
        VStack(spacing: large ? 14 : 9) {
            HStack(spacing: 10) {
                Text(quote.name)
                    .font(.system(size: large ? 34 : 29, weight: .bold, design: .rounded))
                    .lineLimit(1).minimumScaleFactor(0.57)
                    .frame(maxWidth: .infinity, alignment: .leading)
                TVQuote(quote: quote, size: large ? 31 : 26, compact: true)
                    .frame(maxWidth: large ? 315 : 235, alignment: .trailing)
                    .fixedSize(horizontal: false, vertical: true)
                    .layoutPriority(1)
            }
            if let series, !series.bars.isEmpty {
                PriceChart(series: series, window: ChartWindow(count: large ? 56 : 42),
                           type: plot, showVolume: false, showStudies: false, showsAxes: false)
                    .overlay(alignment: .bottomLeading) {
                        if !["live", "Testdaten"].contains(series.status) {
                            Text(series.status)
                                .font(.system(size: 20, weight: .medium))
                                .foregroundStyle(.orange).lineLimit(1)
                                .padding(.horizontal, 8).padding(.vertical, 3)
                                .background(Ink.base.opacity(0.9), in: .capsule)
                        }
                    }
                    .opacity(quote.stale || offline ? 0.62 : 1)
            } else if legacy && quote.spark.count > 1 {
                Sparkline(values: quote.spark, color: Ink.change(quote.change))
            } else {
                Text(legacy ? "Kein Tagesverlauf" : status ?? "Keine Kerzen")
                    .font(.system(size: large ? 25 : 21, weight: .medium))
                    .foregroundStyle(Ink.muted)
                    .lineLimit(2).multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(.horizontal, large ? 21 : 16)
        .padding(.vertical, large ? 17 : 13)
    }
}
