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
            let outcome = await DriveAccess.load()
            completion(entries(outcome).first ?? Entry(date: .now, card: .setup))
        }
    }

    func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<Entry>) -> Void) {
        Task {
            let outcome = await DriveAccess.load()
            completion(Timeline(entries: entries(outcome), policy: outcome.next.map { .after($0) } ?? .never))
        }
    }

    private func entries(_ outcome: DriveOutcome) -> [Entry] {
        outcome.entries.map { Entry(date: $0.0, card: $0.1) }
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
            .containerBackground(CardInk.ground, for: .widget)
            .widgetURL(DriveStore.settingsURL)
        }
        .configurationDisplayName("Kurs im Blick")
        .description("Ein Titel mit Tagesänderung und Abrufzeit vom Mac. Du wählst ihn in kerzen-watch unter „Siri & CarPlay“.")
        .supportedFamilies([.systemSmall])
    }
}
