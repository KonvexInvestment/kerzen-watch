import SwiftUI

/// Farben aller Apple-Ansichten, siehe docs/design.md. Dunkel ist echtes
/// Schwarz; Farbe tragen nur Kurs, Fokus und Warnung. Kerzen, Akzent und
/// Indikatoren entsprechen den sRGB-Werten von kw-render.
enum Ink {
    private static func adaptive(_ dark: UInt32, _ light: UInt32) -> Color {
        #if os(iOS)
        Color(uiColor: UIColor { traits in
            let rgb = traits.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                           blue: CGFloat(rgb & 255) / 255, alpha: 1)
        })
        #else
        Color(.sRGB, red: Double(dark >> 16) / 255, green: Double((dark >> 8) & 255) / 255,
              blue: Double(dark & 255) / 255)
        #endif
    }

    /// Grund jeder Ansicht.
    static let base = adaptive(0x000000, 0xFFFFFF)
    /// Bedienelemente, Eingabefelder und die wenigen echten Karten.
    static let panel = adaptive(0x121316, 0xF3F4F6)
    /// Gewählter Reiter, aktive Zeile.
    static let selected = adaptive(0x24272C, 0xE6E9EE)
    /// Haarlinien zwischen Zeilen und Bereichen.
    static let line = adaptive(0x25272C, 0xDFE2E7)
    /// Fokus, eingeschaltete Schalter und die eine Hauptaktion.
    static let accent = adaptive(0x8BB1FF, 0x1F5FD0)
    static let up = adaptive(0x33D3AA, 0x00755A)
    static let down = adaptive(0xFF687F, 0xBC2447)
    static let bright = adaptive(0xF5F6F8, 0x111318)
    static let muted = adaptive(0x9AA0A9, 0x59616D)
    /// Hinweise und Gesperrtes, nie für Kurse.
    static let faint = adaptive(0x6B7079, 0x858C97)
    static let star = adaptive(0xFFD54F, 0x8A6100)
    static let warning = adaptive(0xFFB74D, 0x944B00)
    static let studies = [adaptive(0xFF9800, 0xA85407), adaptive(0x2996F3, 0x0068A8),
                          adaptive(0xE040FB, 0x8F2BB0), adaptive(0x00BCD4, 0x00717F),
                          adaptive(0xFFEB3B, 0x7A6500), adaptive(0x8BC34A, 0x4B7A12),
                          adaptive(0xF06292, 0xB32A5E), adaptive(0xBDBDBD, 0x555B66)]

    static func change(_ value: String) -> Color {
        if value.hasPrefix("-") { return down }
        if value.hasPrefix("+") { return up }
        return muted
    }
}

/// Abstände und Radien aller Apple-Ansichten.
enum Space {
    static let tight: CGFloat = 4
    static let small: CGFloat = 8
    static let medium: CGFloat = 12
    static let edge: CGFloat = 16
    static let section: CGFloat = 24
    static let controlRadius: CGFloat = 10
    static let cardRadius: CGFloat = 14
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
                    .foregroundStyle(stale ? Ink.warning : Ink.up)
                Text(state)
                if let date {
                    if !Calendar.current.isDate(date, inSameDayAs: time.date) {
                        Text(date, format: .dateTime.day().month(.twoDigits))
                    }
                    Text(date, format: .dateTime.hour().minute().second()).monospacedDigit()
                }
            }
            .font(compact ? .caption2 : .caption)
            .foregroundStyle(stale ? Ink.warning : Ink.muted)
            .lineLimit(1)
            .minimumScaleFactor(0.75)
            .accessibilityElement(children: .combine)
        }
    }
}
