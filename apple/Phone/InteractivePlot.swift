import SwiftUI

struct InteractivePlot: View {
    @Environment(Reader.self) private var reader
    let series: Series
    @Binding var drawing: DrawingSession
    @Binding var window: ChartWindow
    let plot: PlotType
    let volume: Bool
    let initialCount: Int

    @State private var dragStart: ChartWindow?
    @State private var zoomStart: ChartWindow?

    var body: some View {
        GeometryReader { geo in
            let axis = PriceChart.margin(width: geo.size.width, series: series)
            let width = max(1, geo.size.width - axis)
            let saved = reader.drawings.drawings(for: series.selection)
            let area = CGSize(width: width, height: geo.size.height - PriceChart.footer)
            PriceChart(series: series, window: window, type: plot, showVolume: volume)
                .overlay {
                    if !saved.isEmpty || drawing.first != nil,
                       let scale = PlotScale(series: series, window: window, area: area, volume: volume) {
                        DrawingOverlay(series: series, scale: scale, saved: saved, draft: drawing)
                    }
                }
                .contentShape(Rectangle())
                .gesture(taps(area: area))
                .modifier(HorizontalDrag(changed: { move(to: $0, width: width) }, ended: { dragStart = nil }))
                .simultaneousGesture(pinch(width: width))
                .sensoryFeedback(.selection, trigger: window.inspection) { _, value in value != nil }
                .sensoryFeedback(.selection, trigger: drawing.first)
                .sensoryFeedback(.success, trigger: saved.count) { old, new in new > old }
                .accessibilityHint(drawing.tool == nil
                    ? "Tippen zeigt Kerzenwerte, Ziehen verschiebt den Chart. Doppeltippen setzt die Ansicht zurück."
                    : "Kerze auswählen und die Aktion zum Setzen des Punkts verwenden.")
                .accessibilityActions {
                    if drawing.tool != nil {
                        Button("Punkt am Schlusskurs setzen") {
                            guard let time = window.readingTime(in: series.bars),
                                  let bar = series.bars.first(where: { $0.time == time }) else { return }
                            place(DrawingPoint(time: time, price: bar.close))
                        }
                    }
                }
                .accessibilityValue(reading)
                .accessibilityIdentifier("chart.surface")
                .accessibilityAdjustableAction { direction in
                    window.stepInspection(by: direction == .increment ? 1 : -1, in: series.bars)
                }
        }
        .onChange(of: series.selection) {
            dragStart = nil
            zoomStart = nil
        }
    }

    private var reading: String {
        guard let time = window.readingTime(in: series.bars), let bar = series.bars.first(where: { $0.time == time })
        else { return "Keine Kerzen" }
        return "\(series.timestamp(bar)), Schluss \(series.prices.text(bar.close))"
    }

    private func place(_ point: DrawingPoint) {
        window.inspection = nil
        if let item = drawing.place(point, on: series) {
            Task { await reader.editDrawings { $0.add(item) } }
        }
    }

    private func taps(area: CGSize) -> some Gesture {
        SpatialTapGesture(count: 2)
            .exclusively(before: SpatialTapGesture())
            .onEnded { outcome in
                switch outcome {
                case .first: window = ChartWindow(count: initialCount)
                case .second(let tap):
                    if let tool = drawing.tool {
                        let scale = PlotScale(series: series, window: window, area: area, volume: volume)
                        if let point = scale?.anchor(at: tap.location, in: series.bars, close: tool == .measure) {
                            place(point)
                        }
                    } else {
                        window.inspect(at: tap.location.x / area.width, in: series.bars)
                    }
                }
            }
    }

    /// Mit Markierung wandert die Ablesung, sonst der Ausschnitt.
    private func move(to drag: HorizontalDrag.Value, width: CGFloat) {
        guard zoomStart == nil else { return }
        let start = dragStart ?? window
        dragStart = start
        var next = start
        if start.inspection != nil {
            next.inspection = nil
            next.inspect(at: drag.x / width, in: series.bars)
        } else {
            let bars = CGFloat(start.range(in: series.bars).count)
            next.move(by: Int((-drag.distance / width * bars).rounded()), in: series.bars)
        }
        if next != window { window = next }
    }

    private func pinch(width: CGFloat) -> some Gesture {
        MagnifyGesture().onChanged { gesture in
            let start = zoomStart ?? window
            zoomStart = start
            dragStart = nil
            var next = start
            let shown = start.range(in: series.bars).count
            let size = Int((CGFloat(shown) / max(0.1, gesture.magnification)).rounded())
            next.zoom(to: size, anchor: gesture.startLocation.x / width, in: series.bars)
            if window != next { window = next }
        }.onEnded { _ in zoomStart = nil }
    }
}

/// Waagrechtes Ziehen gehört dem Chart, senkrechtes scrollt die Seite.
private struct HorizontalDrag: ViewModifier {
    struct Value {
        let x: CGFloat
        let distance: CGFloat
    }

    let changed: (Value) -> Void
    let ended: () -> Void

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content.gesture(HorizontalPan(changed: changed, ended: ended))
        } else {
            content.simultaneousGesture(DragGesture(minimumDistance: 7)
                .onChanged { drag in
                    guard abs(drag.translation.width) > abs(drag.translation.height) else { return }
                    changed(Value(x: drag.location.x, distance: drag.translation.width))
                }
                .onEnded { _ in ended() })
        }
    }
}

/// Beginnt nur bei waagrechter Bewegung. Eine `DragGesture` hielte auch
/// senkrechte Wische fest, die Seite ließe sich über dem Chart nicht scrollen.
@available(iOS 18, *)
private struct HorizontalPan: UIGestureRecognizerRepresentable {
    let changed: (HorizontalDrag.Value) -> Void
    let ended: () -> Void

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            guard let pan = recognizer as? UIPanGestureRecognizer else { return false }
            let velocity = pan.velocity(in: pan.view)
            return abs(velocity.x) > abs(velocity.y)
        }
    }

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let pan = UIPanGestureRecognizer()
        pan.maximumNumberOfTouches = 1
        pan.delegate = context.coordinator
        return pan
    }

    func handleUIGestureRecognizerAction(_ pan: UIPanGestureRecognizer, context: Context) {
        switch pan.state {
        case .began, .changed:
            changed(.init(x: context.converter.localLocation.x, distance: pan.translation(in: pan.view).x))
        case .ended, .cancelled, .failed:
            ended()
        default:
            break
        }
    }
}

/// Schlichte Reiter. Die graue Fläche ist kleiner als die Trefferfläche,
/// damit die Zeile leicht wirkt und trotzdem sicher zu treffen ist.
struct IntervalStrip: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        ViewThatFits(in: .horizontal) {
            strip(minWidth: typeSize.isAccessibilitySize ? 86 : 37)
            ScrollViewReader { proxy in
                ScrollView(.horizontal) { strip(minWidth: typeSize.isAccessibilitySize ? 86 : 43) }
                    .scrollIndicators(.hidden)
                    .onChange(of: reader.interval, initial: true) { proxy.scrollTo(reader.interval, anchor: .center) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .sensoryFeedback(.selection, trigger: reader.interval)
    }

    private func strip(minWidth: CGFloat) -> some View {
        HStack(spacing: 0) {
            ForEach(Interval.allCases, id: \.self) { interval in
                let selected = reader.interval == interval
                Button { reader.interval = interval } label: {
                    Text(interval.title)
                        .font(.subheadline.weight(selected ? .semibold : .regular))
                        .lineLimit(1).minimumScaleFactor(0.72)
                        .foregroundStyle(selected ? Ink.bright : Ink.muted)
                        .frame(minWidth: minWidth, maxWidth: max(72, minWidth), minHeight: 32)
                        .background(selected ? Ink.selected : .clear, in: .rect(cornerRadius: Space.controlRadius))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("interval.\(interval.rawValue)")
                .id(interval)
            }
        }
    }
}

struct PlotStyleButton: View {
    @Binding var plot: PlotType

    var body: some View {
        Button {
            plot = plot == .candles ? .line : .candles
        } label: {
            SwiftUI.Group {
                if plot == .candles { Image(systemName: "chart.xyaxis.line") }
                else { CandleGlyph().frame(width: 18, height: 18) }
            }
            .chartTool()
        }
        .accessibilityLabel(plot == .candles ? "Linie anzeigen" : "Kerzen anzeigen")
        .accessibilityIdentifier("chart.plot")
    }
}

struct LatestButton: View {
    @Binding var window: ChartWindow

    var body: some View {
        Button {
            window.through = nil
            window.inspection = nil
        } label: {
            Image(systemName: "forward.end").chartTool()
        }
        .accessibilityLabel("Zur neuesten Kerze")
        .accessibilityIdentifier("chart.latest")
    }
}

/// Zwei Kerzen als Gegenstück zum Liniensymbol, einfarbig wie die Nachbarn.
private struct CandleGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        for (x, top, bottom) in [(0.28, 0.24, 0.80), (0.72, 0.12, 0.62)] {
            let center = rect.minX + x * rect.width
            let y = rect.minY + top * rect.height
            let height = (bottom - top) * rect.height
            path.addRoundedRect(in: CGRect(x: center - 0.14 * rect.width, y: y, width: 0.28 * rect.width, height: height),
                                cornerSize: CGSize(width: 1.5, height: 1.5))
            path.addRect(CGRect(x: center - 0.035 * rect.width, y: y - 0.12 * rect.height,
                                width: 0.07 * rect.width, height: 0.12 * rect.height))
            path.addRect(CGRect(x: center - 0.035 * rect.width, y: y + height,
                                width: 0.07 * rect.width, height: 0.14 * rect.height))
        }
        return path
    }
}

extension View {
    /// Ein Werkzeug des Charts: ohne Fläche in Ruhe, grau hinterlegt, solange es wirkt.
    func chartTool(active: Bool = false) -> some View {
        modifier(ChartToolStyle(active: active))
    }
}

private struct ChartToolStyle: ViewModifier {
    @Environment(\.isEnabled) private var enabled
    let active: Bool

    func body(content: Content) -> some View {
        content
            .font(.body)
            // Größere Symbole würden aus der Trefferfläche ragen.
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
            .foregroundStyle(!enabled ? Ink.faint : Ink.bright)
            .frame(width: 36, height: 32)
            .background(active ? Ink.selected : .clear, in: .rect(cornerRadius: Space.controlRadius))
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
    }
}

/// Eine Zeile ohne Flächen: links der Ausschnitt, rechts die Werkzeuge.
struct PlotControls: View {
    let series: Series
    @Binding var drawing: DrawingSession
    @Binding var window: ChartWindow
    @Binding var plot: PlotType
    var expand: (() -> Void)?

    var body: some View {
        let count = window.range(in: series.bars).count
        HStack(spacing: 0) {
            Button { window.zoom(to: min(series.bars.count, count * 2)) } label: {
                Image(systemName: "minus").chartTool()
            }
            .disabled(count >= series.bars.count)
            .accessibilityLabel("Herauszoomen")
            .accessibilityIdentifier("chart.out")
            Text("\(count) Kerzen")
                .font(.subheadline).monospacedDigit().foregroundStyle(Ink.muted)
                .lineLimit(1).minimumScaleFactor(0.7)
                .accessibilityIdentifier("chart.count")
            Button { window.zoom(to: count / 2) } label: {
                Image(systemName: "plus").chartTool()
            }
            .disabled(count <= 12)
            .accessibilityLabel("Hineinzoomen")
            .accessibilityIdentifier("chart.in")
            Spacer(minLength: 0)
            if window.inspection != nil || window.through != nil {
                LatestButton(window: $window)
            }
            DrawingMenu(series: series, window: $window, drawing: $drawing)
            PlotStyleButton(plot: $plot)
            if let expand {
                Button(action: expand) {
                    Image(systemName: "arrow.up.left.and.arrow.down.right").chartTool()
                }
                .accessibilityLabel("Vollbild")
                .accessibilityIdentifier("chart.expand")
            }
        }
        .buttonStyle(.plain)
        // Die Symbole schließen optisch mit dem Chart ab, ihre Trefferflächen ragen in den Rand.
        .padding(.horizontal, -12)
    }
}

/// Haarlinie zwischen den Bereichen der Chartansicht.
struct ChartRule: View {
    @Environment(\.displayScale) private var scale
    var vertical = false

    var body: some View {
        Rectangle().fill(Ink.line)
            .frame(width: vertical ? 1 / scale : nil, height: vertical ? nil : 1 / scale)
            .accessibilityHidden(true)
    }
}
