import AppIntents
import SwiftUI
import WidgetKit

struct RefreshQuote: AppIntent {
    static let title: LocalizedStringResource = "Kurs aktualisieren"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        // WidgetKit fordert nach einem interaktiven Intent eine neue Timeline
        // an. Kein zweiter Netzwerkabruf oder Rücksprung zur Haupt-App.
        .result()
    }
}

private struct Entry: TimelineEntry {
    let date: Date
    let card: DriveCard
    var example = false
}

private struct KursProvider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { example() }

    private func example() -> Entry {
        let quote = Quote(id: "ALFA", name: "ALFA", price: "124.50", change: "+1.20%",
                          stale: false, spark: [], performance: [], open: [])
        return Entry(date: .now, card: .quote(DriveQuote(quote), .now, aged: false), example: true)
    }

    func getSnapshot(in context: Context, completion: @escaping @Sendable (Entry) -> Void) {
        if context.isPreview { completion(example()); return }
        Task {
            let card = await DriveAccess.card()
            completion(Entry(date: .now, card: card))
        }
    }

    func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<Entry>) -> Void) {
        Task {
            let card = await DriveAccess.card()
            let now = Date()
            switch card {
            case .setup:
                completion(Timeline(entries: [Entry(date: now, card: card)], policy: .never))
            case .unavailable:
                completion(Timeline(entries: [Entry(date: now, card: card)], policy: .after(now.addingTimeInterval(300))))
            case .quote(let quote, let date, _):
                let entries = DriveCard.timeline(quote: quote, fetched: date, now: now)
                    .map { Entry(date: $0.0, card: $0.1) }
                completion(Timeline(entries: entries, policy: .after(now.addingTimeInterval(900))))
            }
        }
    }
}

@main
struct KursWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: DriveStore.kind, provider: KursProvider()) { entry in
            CourseCard(card: entry.card, example: entry.example) {
                if entry.card != .setup {
                    Button(intent: RefreshQuote()) { CardReloadGlyph() }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Kurs aktualisieren")
                }
            }
            .containerBackground(for: .widget) { Color(uiColor: .secondarySystemGroupedBackground) }
            .widgetURL(DriveStore.settingsURL)
        }
        .configurationDisplayName("Kurs im Blick")
        .description("Ein Titel vom Mac mit Tagesänderung und Abrufzeit. Auswahl in kerzen-watch unter „Siri & CarPlay“.")
        .supportedFamilies([.systemSmall])
    }
}
