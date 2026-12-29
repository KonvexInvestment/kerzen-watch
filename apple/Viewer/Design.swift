import SwiftUI

enum Ink {
    #if os(iOS)
    private static func adaptive(_ dark: UInt32, _ light: UInt32) -> Color {
        Color(uiColor: UIColor { traits in
            let rgb = traits.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                           blue: CGFloat(rgb & 255) / 255, alpha: 1)
        })
    }

    static let base = adaptive(0x0A0E16, 0xF2F5FB)
    static let panel = adaptive(0x141C2B, 0xFFFFFF)
    static let line = adaptive(0x2A3548, 0xD6DFED)
    static let selected = adaptive(0x1B3153, 0xD9E7FF)
    static let accent = adaptive(0x91B9FF, 0x1257C7)
    static let up = adaptive(0x47E1B1, 0x00775D)
    static let down = adaptive(0xFF788C, 0xBC2447)
    static let muted = adaptive(0x9FAEC5, 0x526581)
    static let bright = adaptive(0xEFF5FF, 0x101E35)
    static let star = adaptive(0xFFCD71, 0x98590A)
    static let warning = adaptive(0xFFB968, 0x994B00)
    static let studies = [adaptive(0xFFBE6A, 0xA85407), adaptive(0x63D6FF, 0x006A9A),
                          adaptive(0xCA9FFF, 0x823BCA), up, star, accent, down]
    #else
    // Entspricht den sRGB-Farben von kw-render.
    static let base = Color(red: 0.047, green: 0.059, blue: 0.086)
    static let panel = Color(red: 0.075, green: 0.094, blue: 0.133)
    static let line = Color(red: 0.157, green: 0.184, blue: 0.251)
    static let selected = Color(red: 0.137, green: 0.20, blue: 0.337)
    static let accent = Color(red: 0.545, green: 0.694, blue: 1)
    static let up = Color(red: 0.20, green: 0.827, blue: 0.667)
    static let down = Color(red: 1, green: 0.408, blue: 0.498)
    static let muted = Color(red: 0.627, green: 0.675, blue: 0.757)
    static let bright = Color(red: 0.929, green: 0.949, blue: 0.988)
    static let studies: [Color] = [.orange, .cyan, .purple, .mint, .yellow, .indigo, .pink, .gray]
    #endif

    static func change(_ value: String) -> Color {
        if value.hasPrefix("-") { return down }
        if value.hasPrefix("+") { return up }
        return muted
    }
}

struct Brand: View {
    var body: some View {
        Canvas { context, size in
            let side = min(size.width, size.height)
            for i in 0..<3 {
                let x = size.width / 2 + CGFloat(i - 1) * 0.21 * side
                let y = size.height / 2 + [0.09, -0.10, 0.0][i] * side
                let color = i == 1 ? Ink.bright : Ink.accent
                for (width, height) in [(0.042, 0.52), (0.139, 0.31)] {
                    let rect = CGRect(x: x - width * side / 2, y: y - height * side / 2,
                                      width: width * side, height: height * side)
                    context.fill(Path(roundedRect: rect, cornerRadius: 0.028 * side), with: .color(color))
                }
            }
        }
        .accessibilityHidden(true)
    }
}

struct Sparkline: View {
    let values: [Double]
    let color: Color
    var body: some View {
        Canvas { context, size in
            guard let low = values.min(), let high = values.max(), values.count > 1 else { return }
            var path = Path()
            for (i, value) in values.enumerated() {
                let x = size.width * Double(i) / Double(values.count - 1)
                let y = high > low ? (high - value) / (high - low) : 0.5
                let point = CGPoint(x: x, y: 1 + y * (size.height - 2))
                if i == 0 { path.move(to: point) } else { path.addLine(to: point) }
            }
            context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
            path.addLine(to: CGPoint(x: size.width, y: size.height))
            path.addLine(to: CGPoint(x: 0, y: size.height))
            path.closeSubpath()
            context.fill(path, with: .linearGradient(Gradient(colors: [color.opacity(0.18), .clear]),
                                                    startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
        }
        .accessibilityHidden(true)
    }
}

struct ReadLifecycle: ViewModifier {
    @Environment(Reader.self) private var reader
    @Environment(\.scenePhase) private var phase

    private struct Activity: Hashable {
        let active: Bool
        let loaded: Bool
        let revision: Int
        let selection: Selection?
        let grid: GridRequest?
    }

    func body(content: Content) -> some View {
        #if os(tvOS)
        let grid = reader.grid
        #else
        let grid: GridRequest? = nil
        #endif
        let key = Activity(active: phase == .active, loaded: reader.loaded,
                           revision: reader.revision, selection: reader.selection, grid: grid)
        content
            #if !os(tvOS)
            .foregroundStyle(Ink.bright)
            #endif
            .tint(Ink.accent)
            #if !os(iOS)
            .preferredColorScheme(.dark)
            #endif
            .privacySensitive()
            .task { await reader.prepare() }
            .task(id: key) {
                if key.active { await reader.follow() } else { reader.pause() }
            }
    }
}

struct ConnectionLabel: View {
    @Environment(Reader.self) private var reader
    var compact = false
    var list = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 10)) { time in
            let snapshot = reader.snapshot
            let date = list ? snapshot?.date : reader.displayDate
            let outdated = date.map { abs(time.date.timeIntervalSince($0)) > 30 } ?? false
            let stale = reader.cached || outdated || (!list && reader.showingSavedChart)
            let state = snapshot == nil
                ? (reader.error == nil ? "Verbinden …" : "Offline")
                : stale ? (reader.error == nil ? "Gespeichert" : "Offline") : "Mac"
            HStack(spacing: 6) {
                Image(systemName: stale ? "clock.arrow.circlepath" : "checkmark.circle.fill")
                    .foregroundStyle(stale ? .orange : Ink.up)
                Text(state)
                if let date {
                    if !Calendar.current.isDate(date, inSameDayAs: time.date) {
                        Text(date, format: .dateTime.day().month(.twoDigits))
                    }
                    Text(date, format: .dateTime.hour().minute().second()).monospacedDigit()
                }
            }
            .font(compact ? .caption2 : .caption)
            .foregroundStyle(stale ? Color.orange : Ink.muted)
            .lineLimit(1)
            .minimumScaleFactor(0.75)
            .accessibilityElement(children: .combine)
        }
    }
}
