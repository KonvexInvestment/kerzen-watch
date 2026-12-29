import SwiftUI
import WidgetKit

/// Dieselbe Ansicht in der Widget-Erweiterung und in der iPhone-Vorschau.
/// In CarPlay kann das System Hintergrund und Farben entfernen.
struct CourseCard<Refresh: View>: View {
    let card: DriveCard
    var example = false
    @ViewBuilder var refresh: () -> Refresh
    @Environment(\.colorScheme) private var scheme

    private var blue: Color { scheme == .dark ? Color(red: 0.61, green: 0.75, blue: 1) : .indigo }
    private var warning: Color { scheme == .dark ? .orange : Color(red: 0.66, green: 0.28, blue: 0) }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            switch card {
            case .quote(let quote, let time, let aged):
                header(quote.name)
                Spacer(minLength: 0)
                Text(quote.price ?? "—")
                    .font(.system(size: 36, weight: .bold, design: .rounded))
                    .monospacedDigit().minimumScaleFactor(0.39)
                if let hint = quote.status.hint {
                    Label(hint, systemImage: quote.status == .estimated ? "moon.stars" : "clock")
                        .foregroundStyle(warning).minimumScaleFactor(0.64)
                } else if let value = quote.delta {
                    let change = quote.percent ?? 0
                    Label(value, systemImage: change > 0 ? "arrow.up.right" : change < 0 ? "arrow.down.right" : "minus")
                        .monospacedDigit().minimumScaleFactor(0.63)
                        .foregroundStyle(changeColor(change))
                } else {
                    Text("Letzter Kurs").foregroundStyle(.secondary).minimumScaleFactor(0.65)
                }
                Spacer(minLength: 1)
                HStack(spacing: 5) {
                    Image(systemName: aged ? "clock.badge.exclamationmark" : "clock")
                    Text(example ? "Beispiel" : aged ? "Älter" : "Mac")
                    if !example { Text(time, style: .time).monospacedDigit() }
                }
                .font(.system(size: 14, weight: .medium, design: .rounded))
                .foregroundStyle(aged ? warning : Color.secondary)
                .minimumScaleFactor(0.65)
                .accessibilityElement(children: .combine)
            case .setup:
                header("Kurse")
                message("Keine Auswahl", "Siri & CarPlay", icon: "car.side")
            case .unavailable(let problem):
                header("Kurse")
                switch problem {
                case .expired, .noHoldings: message("Kein Zugriff", "Mac-Freigabe", icon: "lock")
                case .storage: message("Gesperrt", "Kein Zugriff", icon: "lock")
                case .missing, .noList: message("Titel fehlt", "Keine Daten", icon: "list.bullet")
                case .old: message("Kein neuer Stand", "Abruf zu alt", icon: "clock.badge.exclamationmark")
                default: message("Mac offline", "Kein Abruf", icon: "wifi.slash")
                }
            }
        }
        .font(.system(size: 19, weight: .semibold, design: .rounded))
        .lineLimit(1)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }

    private func header(_ title: String) -> some View {
        HStack(spacing: 2) {
            Text(title)
                .font(.system(size: 20, weight: .bold, design: .rounded))
                .minimumScaleFactor(0.55)
                .widgetAccentable()
            Spacer(minLength: 1)
            refresh().foregroundStyle(blue)
        }
    }

    private func message(_ title: String, _ detail: String, icon: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Spacer(minLength: 1)
            Image(systemName: icon).foregroundStyle(blue)
            Text(title).minimumScaleFactor(0.65)
            Text(detail).font(.system(size: 14, weight: .medium))
                .foregroundStyle(.secondary).minimumScaleFactor(0.7)
            Spacer(minLength: 1)
        }
    }

    private func changeColor(_ change: Double) -> Color {
        if change == 0 { return .secondary }
        if scheme == .light { return change > 0 ? Color(red: 0, green: 0.44, blue: 0.31) : Color(red: 0.74, green: 0.13, blue: 0.24) }
        return change > 0 ? Color(red: 0.28, green: 0.9, blue: 0.7) : Color(red: 1, green: 0.5, blue: 0.57)
    }
}

struct CardReloadGlyph: View {
    var body: some View {
        Image(systemName: "arrow.clockwise")
            .font(.system(size: 16, weight: .semibold))
            .frame(width: 34, height: 34)
            .background(.secondary.opacity(0.12), in: Circle())
            .contentShape(Circle())
    }
}
