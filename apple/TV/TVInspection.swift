import SwiftUI

/// Die komplette Oberfläche ist ein einziges Fokusziel. Beim Ablesen bleibt
/// die Fernbedienung am Chart, ein Klick oder Zurück beendet den Modus.
struct TVInspection: View {
    @Environment(Reader.self) private var reader
    let series: Series
    let plot: PlotType
    var close: () -> Void
    @State private var window = ChartWindow(count: 112)
    @FocusState private var active: Bool

    var body: some View {
        let bar = window.readingTime(in: series.bars)
        Button(action: close) {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .firstTextBaseline, spacing: TVSpace.group) {
                    Text(series.title).font(TVFont.title)
                    if let candle = series.bars.last(where: { $0.time == bar }) {
                        Text(series.prices.text(candle.close)).font(TVFont.price(64))
                    }
                    Text(series.interval.title).font(TVFont.body).foregroundStyle(Ink.muted)
                }
                .frame(height: TVSpace.header)
                HStack(spacing: TVSpace.group) {
                    TVReadout(series: series, time: bar)
                    ConnectionLabel(compact: true)
                }
                PriceChart(series: series, window: window, type: plot)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                HStack(spacing: 48) {
                    hint("Kerze wählen", "arrow.left.and.right")
                    hint("Zoomen", "arrow.up.and.down")
                    hint("Zum letzten Kurs", "playpause.fill")
                    Spacer()
                    hint("Ablesen beenden", "button.programmable")
                }
                .font(TVFont.caption).foregroundStyle(Ink.muted)
            }
            .foregroundStyle(Ink.bright)
            .lineLimit(1).minimumScaleFactor(0.65)
            .contentShape(Rectangle())
        }
        .buttonStyle(InspectionStyle())
        .focused($active)
        .accessibilityLabel("Kerzen ablesen")
        .accessibilityValue(series.bars.last(where: { $0.time == bar }).map {
            "\(series.timestamp($0)), Schluss \(series.prices.text($0.close)), \(window.count) Kerzen"
        } ?? "")
        .accessibilityIdentifier("tv.crosshair")
        .onAppear { active = true; latest() }
        .onChange(of: series.bars.first?.time) {
            if let time = window.inspection, !series.bars.contains(where: { $0.time == time }) { latest() }
        }
        .onMoveCommand { direction in
            switch direction {
            case .left: window.stepInspection(by: -1, in: series.bars)
            case .right: window.stepInspection(by: 1, in: series.bars)
            case .up, .down:
                let shown = window.range(in: series.bars)
                guard let time = window.readingTime(in: series.bars),
                      let i = shown.first(where: { series.bars[$0].time == time }) else { return }
                let pivot = (Double(i - shown.lowerBound) + 0.5) / Double(shown.count)
                window.zoom(to: direction == .up ? shown.count / 2 : shown.count * 2,
                            anchor: pivot, in: series.bars)
                window.inspection = time
            default: break
            }
        }
        .onPlayPauseCommand { latest() }
        .onExitCommand { close() }
    }

    private func hint(_ title: String, _ icon: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon)
            Text(title)
        }
    }

    /// tvOS färbt bei einem Standardbutton die gesamte fokussierte Fläche
    /// weiß. Hier zeigt das Fadenkreuz, was die Fernbedienung bewegt.
    private struct InspectionStyle: ButtonStyle {
        func makeBody(configuration: Configuration) -> some View {
            configuration.label.opacity(configuration.isPressed ? 0.8 : 1)
        }
    }

    private func latest() {
        window.through = nil
        window.inspection = series.bars.last?.time
    }
}
