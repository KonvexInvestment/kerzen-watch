import SwiftUI

struct QuoteHeading: View {
    let quote: Quote
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(quote.priceText)
                .font(.system(.largeTitle, design: .rounded, weight: .semibold))
            if !quote.change.isEmpty {
                let color = quote.delayed ? Color.orange : Ink.change(quote.change)
                Text(quote.delayed ? "verzögert" : quote.change)
                    .font(.headline).foregroundStyle(color)
                    .padding(.horizontal, 10).padding(.vertical, 5)
                    .background(color.opacity(0.12), in: Capsule())
            }
            if quote.stale {
                Label("Veraltet", systemImage: "clock").font(.caption).foregroundStyle(.orange)
            } else if quote.weekend {
                Text("Wochenende").font(.caption).foregroundStyle(Ink.accent)
            }
        }
        .lineLimit(1)
        .monospacedDigit()
        .minimumScaleFactor(0.55)
        .accessibilityElement(children: .combine)
    }
}

struct Readings: View {
    let series: Series
    let time: Int64?
    var compact = false

    var body: some View {
        if let bar = series.bars.first(where: { $0.time == time }) ?? series.bars.last {
            let prices = series.prices
            VStack(alignment: .leading, spacing: 7) {
                HStack(spacing: 7) {
                    Text(series.timestamp(bar))
                    Text(series.clock.abbreviation(for: bar.date) ?? series.zone)
                    if series.status != "live" {
                        Text("· \(series.status)").foregroundStyle(.orange)
                    }
                    Spacer(minLength: 0)
                }
                .font(.caption)
                .foregroundStyle(Ink.muted)
                .lineLimit(2)
                HStack(spacing: 8) {
                    ForEach(Array(zip(["O", "H", "L", "C"], [bar.open, bar.high, bar.low, bar.close])), id: \.0) { name, value in
                        if compact {
                            HStack(spacing: 3) {
                                Text(name).foregroundStyle(Ink.muted)
                                Text(prices.text(value))
                            }
                        } else {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(name).foregroundStyle(Ink.muted)
                                Text(prices.text(value))
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                .monospacedDigit()
                .font(.subheadline)
                .lineLimit(1)
                .minimumScaleFactor(0.5)
            }
            .accessibilityElement(children: .combine)
        } else {
            Text(series.status).foregroundStyle(Ink.muted)
        }
    }
}

struct MarketStats: View {
    let quote: Quote
    var body: some View {
        if quote.performance.contains(where: { $0 != nil }) {
            HStack(spacing: 4) {
                ForEach(Array(zip(["1 Woche", "1 Monat", "1 Jahr", "52W-Hoch"], quote.performance)), id: \.0) { name, value in
                    VStack(alignment: .leading, spacing: 5) {
                        Text(name).foregroundStyle(Ink.muted).font(.caption)
                        if let value {
                            let text = String(format: "%+.2f%%", value)
                            Text(text).foregroundStyle(Ink.change(text)).monospacedDigit().font(.subheadline)
                        } else {
                            Text("–").font(.subheadline)
                        }
                    }
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.vertical, 10)
        }
    }
}

struct StudyReadings: View {
    let series: Series
    let time: Int64?

    var body: some View {
        if let i = series.bars.firstIndex(where: { $0.time == time }) ?? series.bars.indices.last {
            ForEach(Array(series.studies.enumerated()), id: \.offset) { index, study in
                let color = Ink.studies[index % Ink.studies.count]
                HStack {
                    Image(systemName: study.overlay ? "waveform.path.ecg" : "chart.xyaxis.line")
                        .foregroundStyle(color)
                    Text(study.label).foregroundStyle(Ink.muted)
                    Spacer(minLength: 6)
                    Text(study.lines.map { values in
                        guard let point = values[i] else { return "–" }
                        return String(format: "%.2f", point)
                    }.joined(separator: "  ·  "))
                    .monospacedDigit()
                }
                .font(.footnote).lineLimit(1).minimumScaleFactor(0.7)
            }
        }
    }
}

struct Unavailable: View {
    @Environment(Reader.self) private var reader

    var body: some View {
        VStack(spacing: 16) {
            if let message = reader.error?.localizedDescription ?? reader.snapshot?.note {
                Image(systemName: "desktopcomputer.trianglebadge.exclamationmark")
                    .font(.largeTitle)
                    .foregroundStyle(.orange)
                Text(message).multilineTextAlignment(.center).foregroundStyle(Ink.muted)
                Button("Erneut versuchen") { reader.retry() }.buttonStyle(.bordered)
            } else if reader.snapshot?.rows.isEmpty == true {
                Text("Watchlist am Mac ist leer").foregroundStyle(Ink.muted)
            } else {
                ProgressView()
                Text("Vom Mac laden …").foregroundStyle(Ink.muted)
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
