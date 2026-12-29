import SwiftUI

/// Weiß bezeichnet immer den Fokus, Blau die gewählte Ansicht.
/// Die feste Umrandung lässt auch in der 4×4-Ansicht alle Nachbarn sichtbar.
struct TVButtonStyle: ButtonStyle {
    var selected = false
    var card = false
    var compact = false

    func makeBody(configuration: Configuration) -> some View {
        Surface(label: configuration.label, selected: selected, card: card,
                compact: compact, pressed: configuration.isPressed)
    }

    private struct Surface: View {
        @Environment(\.isFocused) private var focused
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        let label: ButtonStyleConfiguration.Label
        let selected: Bool
        let card: Bool
        let compact: Bool
        let pressed: Bool

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: card ? 18 : 15, style: .continuous)
            let fill = selected ? Ink.selected : focused ? Ink.line : Ink.panel
            label
                .font(.system(size: compact ? 24 : 27, weight: .semibold, design: .rounded))
                .lineLimit(1).minimumScaleFactor(0.65)
                .foregroundStyle(selected && !card ? Ink.accent : Ink.bright)
                .padding(.horizontal, card ? 0 : compact ? 17 : 22)
                .frame(minHeight: card ? nil : compact ? 54 : 62)
                .background(fill, in: shape)
                .overlay {
                    shape.strokeBorder(focused ? Ink.bright : selected ? Ink.accent : Ink.line.opacity(0.7),
                                       lineWidth: focused ? 4 : selected ? 2 : 1)
                }
                .contentShape(shape)
                .scaleEffect(pressed ? 0.975 : 1)
                .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: pressed)
        }
    }
}

struct TVAction: View {
    let title: String
    var icon: String?
    var iconOnly = false
    var selected = false
    var compact = true
    let id: String
    var run: () -> Void

    var body: some View {
        Button(action: run) {
            HStack(spacing: 10) {
                if let icon {
                    Image(systemName: icon)
                        .frame(minWidth: iconOnly ? 27 : 0)
                }
                if !iconOnly { Text(title) }
            }
        }
        .buttonStyle(TVButtonStyle(selected: selected, compact: compact))
        .accessibilityLabel(title)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(id)
    }
}

struct TVQuote: View {
    let quote: Quote
    var size: CGFloat = 40
    var compact = false

    var body: some View {
        HStack(spacing: compact ? 10 : 18) {
            Text(quote.priceText)
                .font(.system(size: size, weight: .semibold, design: .rounded))
                .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
            TVChange(quote: quote, size: compact ? max(21, size * 0.8) : 29)
        }
        .lineLimit(1).monospacedDigit().minimumScaleFactor(0.64)
    }
}

struct TVChange: View {
    let quote: Quote
    let size: CGFloat
    var pill = true

    private var color: Color {
        quote.stale || quote.delayed ? .orange : Ink.change(quote.change)
    }

    var body: some View {
        if quote.stale || quote.delayed || !quote.change.isEmpty {
            HStack(spacing: 4) {
                if quote.stale || quote.delayed { Image(systemName: "clock") }
                Text(quote.stale ? "veraltet" : quote.delayed ? "verz." : quote.change)
            }
            .font(.system(size: size, weight: .semibold, design: .rounded)).monospacedDigit()
            .lineLimit(1).minimumScaleFactor(0.69)
            .foregroundStyle(color)
            .padding(.horizontal, pill ? 10 : 0).padding(.vertical, pill ? 4 : 0)
            .background(color.opacity(pill ? 0.115 : 0), in: Capsule())
        }
    }
}

struct TVReadout: View {
    let series: Series
    var time: Int64?

    var body: some View {
        HStack(spacing: 20) {
            if let bar = series.bars.last(where: { $0.time == time }) ?? series.bars.last {
                Text(series.timestamp(bar) + " " + (series.clock.abbreviation(for: bar.date) ?? series.zone))
                    .foregroundStyle(Ink.muted)
                ForEach(Array(zip(["O", "H", "L", "C"], [bar.open, bar.high, bar.low, bar.close])), id: \.0) { name, value in
                    HStack(spacing: 5) {
                        Text(name).foregroundStyle(Ink.muted)
                        Text(series.prices.text(value)).foregroundStyle(Ink.bright)
                    }
                }
            }
            Spacer(minLength: 0)
            if series.status != "live" {
                Text(series.status).foregroundStyle(.orange)
            }
        }
        .font(.system(size: 23, weight: .medium)).monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.72)
        .accessibilityElement(children: .combine)
    }
}
