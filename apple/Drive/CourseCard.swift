import SwiftUI
import WidgetKit

/// Farbrollen des Kurswidgets, Werte wie in docs/design.md. Die
/// Widget-Erweiterung enthält apple/Viewer und damit `Ink` nicht.
struct CardInk: ShapeStyle {
    private let dark: UInt32
    private let light: UInt32

    static let ground = CardInk(dark: 0x000000, light: 0xFFFFFF)
    static let bright = CardInk(dark: 0xF5F6F8, light: 0x111318)
    static let muted = CardInk(dark: 0x9AA0A9, light: 0x59616D)
    static let up = CardInk(dark: 0x33D3AA, light: 0x00755A)
    static let down = CardInk(dark: 0xFF687F, light: 0xBC2447)
    static let warning = CardInk(dark: 0xFFB74D, light: 0x944B00)

    func resolve(in environment: EnvironmentValues) -> Color.Resolved {
        let rgb = environment.colorScheme == .dark ? dark : light
        return Color(.sRGB, red: Double(rgb >> 16) / 255, green: Double((rgb >> 8) & 255) / 255,
                     blue: Double(rgb & 255) / 255).resolve(in: environment)
    }
}

/// Dieselbe Ansicht in der Widget-Erweiterung und in der iPhone-Vorschau.
/// In CarPlay kann das System Hintergrund und Farben entfernen. Richtung und
/// Zustand stehen deshalb immer auch als Vorzeichen, Wort oder Symbol da.
struct CourseCard<Refresh: View>: View {
    let card: DriveCard
    var example = false
    @ViewBuilder var refresh: () -> Refresh

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch card {
            case .quote(let quote, let time, let aged):
                title(quote.name)
                Spacer(minLength: 0)
                Text(quote.price ?? "–")
                    .font(.system(size: 36, weight: .semibold)).monospacedDigit()
                    .foregroundStyle(CardInk.bright)
                    .minimumScaleFactor(0.4)
                change(quote).font(.system(size: 17, weight: .medium)).minimumScaleFactor(0.65)
                    .padding(.top, 2)
                Spacer(minLength: 0)
                stamp(time, aged: aged)
            case .setup:
                message("Keine Auswahl", "In der App unter „Siri & CarPlay“ wählen", icon: "plus.circle")
            case .unavailable(let problem):
                switch problem {
                case .expired, .noHoldings: message("Kein Zugriff", "Freigabe am Mac prüfen", icon: "lock")
                case .storage: message("Gesperrt", "Gerät einmal entsperren", icon: "lock")
                case .missing, .noList: message("Titel fehlt", "In der App neu wählen", icon: "questionmark.circle")
                case .pending: message("Noch kein Kurs", "Wartet auf die TWS", icon: "hourglass")
                case .old: message("Kein neuer Stand", "Der letzte Abruf ist zu alt", icon: "clock.badge.exclamationmark")
                case .unreadable: message("Kein neuer Stand", "Beide Apps aktualisieren", icon: "arrow.triangle.2.circlepath")
                default: message("Mac offline", "Mac und Tailscale prüfen", icon: "wifi.slash")
                }
            }
        }
        .lineLimit(1)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .overlay(alignment: .topTrailing) { refresh().foregroundStyle(CardInk.muted) }
    }

    /// Rechts bleibt Platz für den Kreispfeil.
    private func title(_ name: String) -> some View {
        Text(name).font(.system(size: 17, weight: .semibold))
            .foregroundStyle(CardInk.bright)
            .minimumScaleFactor(0.6)
            .padding(.trailing, 28)
            .widgetAccentable()
    }

    @ViewBuilder private func change(_ quote: DriveQuote) -> some View {
        if let hint = quote.status.hint {
            Label(hint, systemImage: quote.status == .estimated ? "moon.stars" : "clock")
                .labelStyle(CardHint())
                .foregroundStyle(CardInk.warning)
        } else if let value = quote.delta {
            let percent = quote.percent ?? 0
            Text(value).monospacedDigit()
                .foregroundStyle(percent > 0 ? CardInk.up : percent < 0 ? .down : .muted)
        } else {
            Text("Letzter Kurs").foregroundStyle(CardInk.muted)
        }
    }

    private func stamp(_ time: Date, aged: Bool) -> some View {
        HStack(spacing: 4) {
            if aged { Image(systemName: "clock.badge.exclamationmark") }
            Text(example ? "Beispiel" : aged ? "Älter" : "Abruf")
            if !example { Text(time, style: .time).monospacedDigit() }
        }
        .font(.system(size: 13))
        .foregroundStyle(aged ? CardInk.warning : .muted)
        .minimumScaleFactor(0.65)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func message(_ title: String, _ detail: String, icon: String) -> some View {
        Image(systemName: icon).font(.system(size: 20, weight: .medium))
            .foregroundStyle(CardInk.muted)
            .accessibilityHidden(true)
        Spacer(minLength: 0)
        Text(title).font(.system(size: 17, weight: .semibold))
            .foregroundStyle(CardInk.bright)
            .minimumScaleFactor(0.65)
            .widgetAccentable()
        Text(detail).font(.system(size: 13))
            .foregroundStyle(CardInk.muted)
            .lineLimit(3).minimumScaleFactor(0.8)
            .padding(.top, 2)
    }
}

private struct CardHint: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon.imageScale(.small)
            configuration.title
        }
    }
}

struct CardReloadGlyph: View {
    var body: some View {
        Image(systemName: "arrow.clockwise")
            .font(.system(size: 15, weight: .medium))
            .padding(.top, 1)
            .frame(width: 44, height: 44, alignment: .topTrailing)
            .contentShape(Rectangle())
    }
}
