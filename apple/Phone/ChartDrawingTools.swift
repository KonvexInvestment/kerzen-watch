import SwiftUI

private extension DrawingTool {
    var title: String {
        switch self {
        case .measure: "Kursänderung messen"
        case .level: "Preislinie"
        case .trend: "Trendlinie"
        }
    }

    var icon: String {
        switch self {
        case .measure: "ruler"
        case .level: "minus"
        case .trend: "line.diagonal"
        }
    }
}

struct DrawingMenu: View {
    @Environment(Reader.self) private var reader
    let series: Series
    @Binding var window: ChartWindow
    @Binding var drawing: DrawingSession
    @State private var managing = false

    var body: some View {
        let saved = reader.drawings.drawings(for: series.selection)
        Menu {
            ForEach(DrawingTool.allCases, id: \.self) { tool in
                Button(tool.title, systemImage: tool.icon) {
                    window.inspection = nil
                    drawing = DrawingSession(tool: tool)
                }
                .disabled(tool != .level && series.bars.count < 2)
                .accessibilityIdentifier("drawing." + tool.rawValue)
            }
            if let last = saved.last {
                Divider()
                Button("Zeichnungen (\(saved.count))", systemImage: "list.bullet") { managing = true }
                    .accessibilityIdentifier("drawing.manage")
                Button("Letzte Linie entfernen", systemImage: "arrow.uturn.backward") {
                    Task { await reader.editDrawings { $0.remove(last.id) } }
                }
                .accessibilityIdentifier("drawing.undo")
            }
        } label: {
            Image(systemName: drawing.tool?.icon ?? "pencil.and.ruler").chartTool(active: drawing.tool != nil)
        }
        .accessibilityLabel("Messen und zeichnen")
        .accessibilityValue("\(saved.count) Linien")
        .accessibilityIdentifier("chart.tools")
        .sheet(isPresented: $managing) {
            DrawingList(series: series).driveLinkTarget()
        }
    }
}

private struct DrawingList: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    let series: Series

    var body: some View {
        let lines = reader.drawings.drawings(for: series.selection)
        NavigationStack {
            List {
                Section {
                    ForEach(lines.reversed()) { item in
                        let tool: DrawingTool = item.end == nil ? .level : .trend
                        HStack(spacing: 12) {
                            Image(systemName: tool.icon).foregroundStyle(Ink.muted).frame(width: 24)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(tool.title).font(.subheadline)
                                Text(series.prices.text(item.start.price) + (item.end.map {
                                    " → " + series.prices.text($0.price)
                                } ?? "")).monospacedDigit()
                                if let end = item.end,
                                   !series.bars.contains(where: { $0.time == item.start.time }) ||
                                   !series.bars.contains(where: { $0.time == end.time }) {
                                    Text("Außerhalb der geladenen Historie").font(.caption).foregroundStyle(Ink.muted)
                                }
                            }
                            Spacer()
                            Button("Entfernen", systemImage: "trash", role: .destructive) {
                                Task { await reader.editDrawings { $0.remove(item.id) } }
                            }
                            .buttonStyle(.borderless)
                            .labelStyle(.iconOnly)
                            .foregroundStyle(Ink.muted)
                            .frame(width: 44, height: 44)
                            .accessibilityIdentifier("drawing.delete")
                        }
                    }
                    .listRowBackground(Ink.panel)
                } header: {
                    Text("\(series.title) · \(series.interval.title)")
                } footer: {
                    Text("Diese Linien bleiben auf diesem Gerät und sind nur in diesem Intervall sichtbar.")
                }
            }
            .scrollContentBackground(.hidden)
            .background(PhoneBackground())
            .navigationTitle("Zeichnungen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { dismiss() }.accessibilityIdentifier("drawing.done")
                }
            }
            .onChange(of: lines.isEmpty) { if lines.isEmpty { dismiss() } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .sheetSurface()
    }
}

struct DrawingReadout: View {
    let series: Series
    @Binding var drawing: DrawingSession

    var body: some View {
        if let tool = drawing.tool {
            HStack(spacing: 10) {
                Image(systemName: tool.icon).foregroundStyle(Ink.muted)
                VStack(alignment: .leading, spacing: 2) {
                    if let result = drawing.measurement {
                        let amount = (result.difference > 0 ? "+" : "") + series.prices.text(result.difference)
                        Text(amount + (result.percent.map { "   " + ReturnPeriod.percent($0) } ?? ""))
                            .foregroundStyle(result.difference < 0 ? Ink.down : result.difference > 0 ? Ink.up : Ink.bright)
                            .accessibilityIdentifier("drawing.result")
                        let count = result.intervals == 1 ? "1 Intervall" : "\(result.intervals) Intervalle"
                        Text("\(series.prices.text(result.from.price)) → \(series.prices.text(result.to.price)), \(count)")
                            .font(.caption).foregroundStyle(Ink.muted)
                    } else {
                        Text(tool.title)
                        Text(instruction(tool))
                            .font(.caption).foregroundStyle(Ink.muted)
                            .accessibilityIdentifier("drawing.instruction")
                    }
                }
                .monospacedDigit()
                .font(.subheadline.weight(.semibold))
                .lineLimit(1).minimumScaleFactor(0.67)
                Spacer(minLength: 0)
                Button(drawing.measurement == nil ? "Abbrechen" : "Fertig") { drawing = DrawingSession() }
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Ink.accent)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("drawing.finish")
            }
        }
    }

    private func instruction(_ tool: DrawingTool) -> String {
        if drawing.needsDifferentBar { return "Eine andere Kerze wählen" }
        switch tool {
        case .measure: return drawing.first == nil ? "Erste Kerze antippen" : "Zweite Kerze für den Vergleich antippen"
        case .level: return "Im Chart auf die gewünschte Höhe tippen"
        case .trend: return drawing.first == nil ? "Anfangspunkt antippen" : "Endpunkt antippen"
        }
    }
}

/// Identische Achsen und Kerzenmitten wie im zugrunde liegenden PriceChart.
struct DrawingOverlay: View {
    let series: Series
    let scale: PlotScale
    let saved: [ChartDrawing]
    let draft: DrawingSession

    var body: some View {
        Canvas { context, _ in
            context.clip(to: Path(CGRect(origin: .zero, size: scale.size)))
            func position(_ point: DrawingPoint) -> CGPoint? {
                guard let i = series.bars.firstIndex(where: { $0.time == point.time }) else { return nil }
                let y = scale.y(point.price)
                guard y.isFinite else { return nil }
                return CGPoint(x: scale.x(i), y: y)
            }
            func dot(_ p: CGPoint, color: Color) {
                let rect = CGRect(x: p.x - 3.5, y: p.y - 3.5, width: 7, height: 7)
                context.fill(Path(ellipseIn: rect), with: .color(color))
                context.stroke(Path(ellipseIn: rect), with: .color(Ink.base), lineWidth: 1)
            }
            func segment(_ from: CGPoint, _ to: CGPoint, color: Color) {
                context.stroke(Path { path in
                    path.move(to: from)
                    path.addLine(to: to)
                }, with: .color(color), lineWidth: 1.5)
                dot(from, color: color)
                dot(to, color: color)
            }
            var labeled: [CGFloat] = []
            for item in saved.reversed() {
                if let end = item.end {
                    if let a = position(item.start), let b = position(end) {
                        segment(a, b, color: Ink.accent)
                    }
                } else {
                    let y = scale.y(item.start.price)
                    guard (0...scale.size.height).contains(y) else { continue }
                    context.stroke(Path { path in
                        path.move(to: CGPoint(x: 0, y: y))
                        path.addLine(to: CGPoint(x: scale.size.width, y: y))
                    }, with: .color(Ink.accent), lineWidth: 1)
                    let cy = min(scale.size.height - 10, max(10, y))
                    guard !labeled.contains(where: { abs($0 - cy) < 20 }) else { continue }
                    labeled.append(cy)
                    let label = context.resolve(Text(series.prices.text(item.start.price))
                        .font(.system(size: 11, weight: .semibold).monospacedDigit()).foregroundStyle(Ink.accent))
                    let width = label.measure(in: scale.size).width + 10
                    let box = CGRect(x: 0, y: cy - 9, width: width, height: 18)
                    context.fill(Path(box), with: .color(Ink.base))
                    context.draw(label, at: CGPoint(x: box.midX, y: box.midY))
                }
            }
            if let first = draft.first, let a = position(first) {
                if let result = draft.measurement, let b = position(result.to) {
                    let color = result.difference == 0 ? Ink.accent : result.difference > 0 ? Ink.up : Ink.down
                    let box = CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
                    context.fill(Path(box), with: .color(color.opacity(0.1)))
                    context.stroke(Path(box), with: .color(color), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                    segment(a, b, color: color)
                } else {
                    dot(a, color: Ink.accent)
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
