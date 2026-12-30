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
        // Ohne Kasten trennt der Innenabstand der Kacheln die Kerzen; die
        // Lücke hält nur den Fokusrahmen vom Nachbarn fern.
        let gap: CGFloat = 6
        let tiles = Dictionary(uniqueKeysWithValues: (snapshot.grid ?? [])
            .filter { $0.interval == interval }
            .map { ($0.id, $0) })
        GeometryReader { geometry in
            let width = max(1, (geometry.size.width - gap * CGFloat(n - 1)) / CGFloat(n))
            let height = max(1, (geometry.size.height - gap * CGFloat(lines - 1)) / CGFloat(lines))
            VStack(alignment: .leading, spacing: gap) {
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
                                .buttonStyle(TVButtonStyle(kind: .tile))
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
        VStack(spacing: large ? 16 : 10) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(quote.name)
                    .font(.system(size: large ? 32 : 28, weight: .semibold))
                    .lineLimit(1).minimumScaleFactor(0.6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                TVQuote(quote: quote, size: large ? 32 : 28, change: large ? 28 : 25)
                    .frame(maxWidth: large ? 330 : 256, alignment: .trailing)
                    .fixedSize(horizontal: false, vertical: true)
                    .layoutPriority(1)
            }
            if let series, !series.bars.isEmpty {
                PriceChart(series: series, window: ChartWindow(count: large ? 56 : 42),
                           type: plot, showVolume: false, showStudies: false, showsAxes: false)
                    .overlay(alignment: .bottomLeading) {
                        if !["live", "Testdaten"].contains(series.status) {
                            Text(series.status)
                                .font(TVFont.caption)
                                .foregroundStyle(Ink.warning).lineLimit(1)
                                .padding(.trailing, 8)
                                .background(Ink.base.opacity(0.9))
                        }
                    }
                    .opacity(quote.stale || offline ? 0.62 : 1)
            } else if legacy && quote.spark.count > 1 {
                Sparkline(values: quote.spark, color: Ink.change(quote.change))
            } else {
                Text(legacy ? "Kein Tagesverlauf" : status ?? "Keine Kerzen")
                    .font(TVFont.caption)
                    .foregroundStyle(Ink.muted)
                    .lineLimit(2).multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(.horizontal, TVSpace.inset)
        .padding(.vertical, large ? 18 : 14)
    }
}
