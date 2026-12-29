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
            VStack(alignment: .leading, spacing: 22) {
                HStack(spacing: 20) {
                    Image(systemName: "scope").foregroundStyle(Ink.accent)
                    Text(series.title).font(.system(size: 44, weight: .bold, design: .rounded))
                    Text(series.interval.title).foregroundStyle(Ink.accent)
                    Spacer(minLength: 10)
                    ConnectionLabel()
                    Text("Fertig").font(.headline)
                        .padding(.horizontal, 22).frame(height: 52)
                        .foregroundStyle(active ? Ink.base : Ink.bright)
                        .background(active ? Ink.accent : Ink.selected, in: .capsule)
                }
                TVReadout(series: series, time: bar)
                PriceChart(series: series, window: window, type: plot)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                HStack(spacing: 45) {
                    Label("Kerze wählen", systemImage: "arrow.left.and.right")
                    Label("Zoomen", systemImage: "arrow.up.and.down")
                    Label("Zum letzten Kurs", systemImage: "playpause.fill")
                    Spacer()
                    Label("Ablesen beenden", systemImage: "button.programmable")
                }
                .font(.system(size: 25, weight: .medium)).foregroundStyle(Ink.muted)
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

    /// tvOS färbt bei einem Standardbutton die gesamte fokussierte Fläche
    /// weiß. Nur „Fertig“ markiert den Fokus, der Chart behält seine Farben.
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
