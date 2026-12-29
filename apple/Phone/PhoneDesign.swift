import SwiftUI

enum Appearance: String, CaseIterable {
    case system = "System"
    case dark = "Dunkel"
    case light = "Hell"

    var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .dark: .dark
        case .light: .light
        }
    }
}

struct PhoneBackground: View {
    var body: some View {
        Ink.base.overlay(alignment: .top) {
            LinearGradient(colors: [Ink.accent.opacity(0.095), .clear],
                           startPoint: .top, endPoint: .bottom)
                .frame(height: 235)
        }
        .ignoresSafeArea()
    }
}

extension View {
    func panel(radius: CGFloat = 20) -> some View {
        background(Ink.panel, in: .rect(cornerRadius: radius))
            .overlay {
                RoundedRectangle(cornerRadius: radius)
                    .strokeBorder(Ink.line.opacity(0.48), lineWidth: 0.6)
                    .allowsHitTesting(false)
            }
    }

    /// Glas ist auf die Bedienleiste beschränkt. Kursflächen bleiben deckend.
    @ViewBuilder func floatingControls() -> some View {
        if #available(iOS 26, *) {
            glassEffect(.regular, in: .capsule)
        } else {
            background(.regularMaterial, in: Capsule())
        }
    }
}

struct BoardHeader: View {
    let title: String
    @Binding var sheet: BoardSheet?

    var body: some View {
        HStack(spacing: 10) {
            Brand()
                .frame(width: 43, height: 48)
                .background(Ink.selected, in: .rect(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Ink.accent.opacity(0.16)))
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(.largeTitle, design: .rounded, weight: .bold))
                    .tracking(-0.7)
                    .lineLimit(1).minimumScaleFactor(0.68)
                    .accessibilityAddTraits(.isHeader)
                SourceLabel(list: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 0) {
                Button { sheet = .search } label: {
                    Image(systemName: "magnifyingglass").frame(width: 46, height: 46)
                }
                .accessibilityLabel("Symbol suchen")
                .accessibilityIdentifier("board.search")
                .keyboardShortcut("f", modifiers: .command)
                Button { sheet = .settings } label: {
                    Image(systemName: "gearshape").frame(width: 46, height: 46)
                }
                .accessibilityLabel("Einstellungen")
                .accessibilityIdentifier("board.settings")
                .keyboardShortcut(",", modifiers: .command)
            }
            .buttonStyle(.plain)
            .font(.system(.body, weight: .semibold))
            .floatingControls()
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 11)
    }
}

/// Die Uhrzeit bezeichnet den Abruf, nicht die letzte Kursänderung.
struct SourceLabel: View {
    @Environment(Reader.self) private var reader
    var list = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 10)) { time in
            let date = list ? reader.snapshot?.date : reader.displayDate
            let old = date.map { abs(time.date.timeIntervalSince($0)) > 30 } ?? false
            let stored = old || reader.cached || (!list && reader.showingSavedChart)
            let state = reader.error != nil ? "Offline" : date == nil ? "Verbinden …" : stored ? "Gespeichert" : "Mac"
            HStack(spacing: 6) {
                Circle()
                    .fill(stored || reader.error != nil ? Ink.warning : Ink.up)
                    .frame(width: 7, height: 7)
                Text(state)
                if let date {
                    if !Calendar.current.isDate(date, inSameDayAs: time.date) {
                        Text(date, format: .dateTime.day().month(.twoDigits))
                    }
                    Text(date, format: .dateTime.hour().minute().second()).monospacedDigit()
                }
            }
            .font(.caption.weight(.medium))
            .foregroundStyle(stored && date != nil ? Ink.warning : Ink.muted)
            .lineLimit(1).minimumScaleFactor(0.72)
            .accessibilityElement(children: .combine)
        }
    }
}

struct RetryNotice: View {
    @Environment(Reader.self) private var reader
    @State private var details = false

    var body: some View {
        if let message = reader.error?.localizedDescription {
            HStack(spacing: 4) {
                Button { details = true } label: {
                    HStack(spacing: 7) {
                        Image(systemName: "wifi.exclamationmark")
                        Text("Gespeicherter Stand").font(.footnote.weight(.medium))
                        Image(systemName: "info.circle").font(.footnote)
                    }
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                }
                .accessibilityLabel("Offline, Verbindungsdetails")
                Button { reader.retry() } label: {
                    Image(systemName: "arrow.clockwise").frame(width: 44, height: 44)
                }
                .accessibilityLabel("Erneut versuchen")
            }
            .foregroundStyle(Ink.warning)
            .padding(.leading, 14)
            .background(Ink.warning.opacity(0.08), in: .rect(cornerRadius: 16))
            .alert("Keine Verbindung zum Mac", isPresented: $details) {
                Button("Erneut versuchen") { reader.retry() }
                Button("Schließen", role: .cancel) {}
            } message: { Text(message) }
        }
    }
}

struct FavoriteAction: View {
    @Environment(Reader.self) private var reader
    let row: Quote

    var body: some View {
        let active = reader.favorites.contains(row.id)
        Button {
            Task { await reader.toggleFavorite(row.id) }
        } label: {
            Label(active ? "Aus Favoriten entfernen" : "Zu Favoriten",
                  systemImage: active ? "star.fill" : "star")
        }
        .accessibilityIdentifier("favorite.toggle")
        .sensoryFeedback(.selection, trigger: active)
    }
}

struct ChangeBadge: View {
    let quote: Quote
    var large = false
    var color: Color { quote.delayed ? Ink.warning : quote.stale ? Ink.muted : Ink.change(quote.change) }
    var body: some View {
        Text(quote.delayed ? "verzögert" : quote.change.isEmpty ? "–" : quote.change)
            .font(large ? .headline : .subheadline.weight(.semibold))
            .monospacedDigit()
            .foregroundStyle(color)
            .lineLimit(1).minimumScaleFactor(0.69)
            .padding(.vertical, large ? 6 : 3)
            .padding(.horizontal, large ? 11 : 7)
            .background(color.opacity(0.12), in: .rect(cornerRadius: large ? 11 : 7))
    }
}
