import SwiftUI

struct QuoteHeading: View {
    let quote: Quote
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.medium) {
            Text(quote.priceText).font(.largeTitle.weight(.semibold))
            if !quote.change.isEmpty {
                Text(quote.delayed ? "Verzögert" : quote.change)
                    .font(.headline)
                    .foregroundStyle(quote.delayed ? Ink.warning : Ink.change(quote.change))
            }
            if quote.stale {
                Label("Veraltet", systemImage: "clock").font(.caption).foregroundStyle(Ink.warning)
            } else if quote.weekend {
                Text("Wochenende").font(.caption).foregroundStyle(Ink.muted)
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
                        Text(series.status).foregroundStyle(Ink.warning)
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
    #if os(tvOS)
    private static let textWidth: CGFloat = 1100
    #else
    private static let textWidth: CGFloat = 480
    #endif
    @Environment(Reader.self) private var reader

    var body: some View {
        VStack(spacing: Space.edge) {
            if let error = reader.error {
                message("Keine Verbindung zum Mac", error.localizedDescription)
                retry
            } else if let note = reader.snapshot?.note {
                message("Keine Daten", note)
                retry
            } else if reader.snapshot?.rows.isEmpty == true {
                message("Watchlist ist leer", "Nimm am Mac Symbole in die Watchlist auf. Sie erscheinen dann auch hier.")
            } else {
                ProgressView()
                Text("Kurse vom Mac laden …").foregroundStyle(Ink.muted)
            }
        }
        .multilineTextAlignment(.center)
        .padding(Space.section)
        .frame(maxWidth: Self.textWidth)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var retry: some View {
        Button("Erneut versuchen") { reader.retry() }.buttonStyle(.bordered)
    }

    private func message(_ title: String, _ text: String) -> some View {
        VStack(spacing: Space.small) {
            Text(title).font(.headline)
            Text(text).font(.subheadline).foregroundStyle(Ink.muted)
        }
        .accessibilityElement(children: .combine)
    }
}
