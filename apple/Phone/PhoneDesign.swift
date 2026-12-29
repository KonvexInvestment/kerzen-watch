import SwiftUI

/// Der gespeicherte Wert bleibt „Dunkel“, damit eine frühere Wahl gilt.
enum Appearance: String, CaseIterable {
    case dark = "Dunkel"
    case light = "Hell"
    case system = "System"

    var title: String {
        switch self {
        case .dark: "Schwarz"
        case .light: "Hell"
        case .system: "Wie iOS"
        }
    }

    var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .dark: .dark
        case .light: .light
        }
    }
}

struct PhoneBackground: View {
    var body: some View { Ink.base.ignoresSafeArea() }
}

/// Blätter sind so schwarz wie der Grund darunter. Eine feine Kante zeigt,
/// wo sie beginnen. Auf dem iPhone läuft sie nach unten aus, weil das Blatt
/// dort am Bildschirmrand endet.
private struct SheetSurface: ViewModifier {
    private static let radius: CGFloat = 38
    private var iPad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    func body(content: Content) -> some View {
        content
            .overlay {
                RoundedRectangle(cornerRadius: Self.radius, style: .continuous)
                    .strokeBorder(Ink.line, lineWidth: 1)
                    .mask {
                        LinearGradient(stops: [.init(color: .black, location: 0),
                                               .init(color: iPad ? .black : .clear, location: iPad ? 1 : 0.3)],
                                       startPoint: .top, endPoint: .bottom)
                    }
                    .ignoresSafeArea()
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
            .presentationCornerRadius(Self.radius)
            .presentationBackground(Ink.base)
    }
}

extension View {
    func sheetSurface() -> some View { modifier(SheetSurface()) }

    /// Ruhige Fläche für Bedienelemente und die wenigen echten Karten.
    /// Listen und Kurse liegen direkt auf dem Grund.
    func panel(radius: CGFloat = Space.cardRadius) -> some View {
        background(Ink.panel, in: .rect(cornerRadius: radius))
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

/// Suche und Einstellungen, auf iPhone und iPad an derselben Stelle.
struct BoardActions: View {
    @Binding var sheet: BoardSheet?

    var body: some View {
        HStack(spacing: 0) {
            Button { sheet = .search } label: {
                Image(systemName: "magnifyingglass").frame(width: 44, height: 44).contentShape(Rectangle())
            }
            .accessibilityLabel("Symbol suchen")
            .accessibilityIdentifier("board.search")
            .keyboardShortcut("f", modifiers: .command)
            Button { sheet = .settings } label: {
                Image(systemName: "gearshape").frame(width: 44, height: 44).contentShape(Rectangle())
            }
            .accessibilityLabel("Einstellungen")
            .accessibilityIdentifier("board.settings")
            .keyboardShortcut(",", modifiers: .command)
        }
        .buttonStyle(.plain)
        .font(.system(size: 19, weight: .medium))
        .foregroundStyle(Ink.bright)
        // Das Symbol sitzt mittig in 44 pt. So endet das Zahnrad bündig mit den Kursen.
        .padding(.trailing, -Space.medium)
    }
}

struct BoardHeader: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize
    let title: String
    @Binding var sheet: BoardSheet?

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 10))
        HStack(spacing: Space.small) {
            layout {
                Text(title)
                    .font(.title.weight(.semibold))
                    .lineLimit(1).minimumScaleFactor(0.6)
                    .layoutPriority(1)
                    .accessibilityAddTraits(.isHeader)
                // Bei einem Fehler steht der Stand schon im Hinweis darunter.
                if reader.error == nil { SourceLabel(list: true) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            BoardActions(sheet: $sheet)
        }
        .padding(.horizontal, Space.edge)
        .padding(.bottom, typeSize.isAccessibilitySize ? Space.small : 0)
        .frame(minHeight: 48)
    }
}

/// Die Uhrzeit bezeichnet den Abruf, nicht die letzte Kursänderung.
/// Farbe und Symbol erscheinen nur, wenn der Stand nicht aktuell ist.
struct SourceLabel: View {
    @Environment(Reader.self) private var reader
    var list = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 10)) { time in
            let date = list ? reader.snapshot?.date : reader.displayDate
            let old = date.map { abs(time.date.timeIntervalSince($0)) > 30 } ?? false
            let stored = old || reader.cached || (!list && reader.showingSavedChart)
            let offline = reader.error != nil
            let state = offline ? "Offline" : date == nil ? "Verbinden …" : stored ? "Gespeichert" : "Stand"
            let warns = offline || (stored && date != nil)
            HStack(spacing: Space.tight) {
                if warns { Image(systemName: offline ? "wifi.exclamationmark" : "clock") }
                Text(state)
                if let date {
                    if !Calendar.current.isDate(date, inSameDayAs: time.date) {
                        Text(date, format: .dateTime.day().month(.twoDigits))
                    }
                    Text(date, format: .dateTime.hour().minute().second()).monospacedDigit()
                }
            }
            .font(.caption)
            .foregroundStyle(warns ? Ink.warning : Ink.muted)
            .lineLimit(1).minimumScaleFactor(0.72)
            .accessibilityElement(children: .combine)
        }
    }
}

struct RetryNotice: View {
    @Environment(Reader.self) private var reader
    /// Liste und Raster nennen den Stand der Kurse, der Chart seinen eigenen.
    var list = false
    @State private var details = false

    var body: some View {
        if let message = reader.error?.localizedDescription {
            HStack(spacing: 0) {
                Button { details = true } label: {
                    HStack(spacing: Space.small) {
                        Image(systemName: "wifi.exclamationmark").foregroundStyle(Ink.warning)
                        Text(text).lineLimit(2).minimumScaleFactor(0.8)
                        Image(systemName: "info.circle").foregroundStyle(Ink.muted)
                    }
                    .font(.footnote.weight(.medium))
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .accessibilityLabel("\(text), Verbindungsdetails")
                .accessibilityIdentifier("connection.details")
                Button { reader.retry() } label: {
                    Image(systemName: "arrow.clockwise").font(.subheadline.weight(.semibold))
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .accessibilityLabel("Erneut versuchen")
            }
            .buttonStyle(.plain)
            .foregroundStyle(Ink.bright)
            .padding(.leading, Space.medium)
            .panel(radius: Space.controlRadius)
            .alert("Keine Verbindung zum Mac", isPresented: $details) {
                Button("Erneut versuchen") { reader.retry() }
                Button("Schließen", role: .cancel) {}
            } message: { Text(message) }
        }
    }

    private var text: String {
        guard let date = list ? reader.snapshot?.date : reader.displayDate else { return "Offline" }
        let time = date.formatted(.dateTime.hour().minute())
        return Calendar.current.isDateInToday(date)
            ? "Offline, Stand \(time)"
            : "Offline, Stand \(date.formatted(.dateTime.day().month(.twoDigits))) \(time)"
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

/// Änderung als Text in Kursfarbe. Verzögerte Kurse haben keine Änderung;
/// das Wort steht dann an ihrer Stelle.
struct ChangeBadge: View {
    let quote: Quote
    var large = false

    var body: some View {
        Text(quote.delayed ? "Verzögert" : quote.change.isEmpty ? "–" : quote.change)
            .font(large ? .headline : .subheadline.weight(.medium))
            .monospacedDigit()
            .foregroundStyle(quote.delayed ? Ink.warning : quote.stale ? Ink.muted : Ink.change(quote.change))
            .lineLimit(1).minimumScaleFactor(0.69)
    }
}
