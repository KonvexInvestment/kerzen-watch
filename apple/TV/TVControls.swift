import SwiftUI

/// Text, Kurse und Kerzen beginnen in jeder Ansicht auf derselben Kante.
/// Nur Auswahlfläche und Fokusrahmen ragen um `inset` darüber hinaus.
enum TVSpace {
    static let inset: CGFloat = 20
    /// Zwischen Gruppen von Bedienelementen; innerhalb stehen sie dicht.
    static let group: CGFloat = 28
    static let control: CGFloat = 56
    /// Kopf von Einzelchart und Ablesen, damit der Chart beim Wechsel stehen bleibt.
    static let header: CGFloat = 76
}

/// Aus drei Metern lesbar: Bedienung 26, Angaben 24, nichts unter 23.
enum TVFont {
    static let title = Font.system(size: 40, weight: .semibold)
    static let body = Font.system(size: 30, weight: .regular)
    static let control = Font.system(size: 26, weight: .medium)
    static let caption = Font.system(size: 24, weight: .regular)

    static func price(_ size: CGFloat) -> Font {
        .system(size: size, weight: .semibold).monospacedDigit()
    }
}

/// Der blaue Rahmen ist überall das Fokuszeichen, eine graue Fläche die
/// Auswahl. Eine helle Füllung würde in den Kacheln die Kerzen und in den
/// Zeilen die Kursfarben überstrahlen.
struct TVFocusMark: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let focused: Bool
    var fill = Color.clear
    var radius: CGFloat = 14

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background(fill, in: shape)
            .overlay { shape.strokeBorder(Ink.accent, lineWidth: 5).opacity(focused ? 1 : 0) }
            .contentShape(shape)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: focused)
    }
}

struct TVButtonStyle: ButtonStyle {
    enum Kind { case control, field, row, tile }
    var kind = Kind.control
    var selected = false

    func makeBody(configuration: Configuration) -> some View {
        Surface(label: configuration.label, kind: kind, selected: selected, pressed: configuration.isPressed)
    }

    private struct Surface: View {
        @Environment(\.isFocused) private var focused
        @Environment(\.isEnabled) private var enabled
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        let label: ButtonStyleConfiguration.Label
        let kind: Kind
        let selected: Bool
        let pressed: Bool

        private var ink: Color {
            if !enabled { return Ink.faint }
            return kind != .control || selected || focused ? Ink.bright : Ink.muted
        }

        var body: some View {
            content
                .foregroundStyle(ink)
                .modifier(TVFocusMark(focused: focused,
                                      fill: selected ? Ink.selected : kind == .field ? Ink.panel : .clear,
                                      radius: kind == .tile ? 18 : 14))
                .scaleEffect(pressed ? 0.975 : 1)
                .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: pressed)
        }

        @ViewBuilder private var content: some View {
            switch kind {
            case .control, .field:
                label
                    .font(TVFont.control)
                    .lineLimit(1).minimumScaleFactor(0.88)
                    .padding(.horizontal, TVSpace.inset)
                    .frame(height: kind == .field ? 68 : TVSpace.control)
            case .row, .tile:
                label
            }
        }
    }
}

/// Eingabefeld mit demselben Fokuszeichen wie alle anderen Elemente. tvOS
/// legt unter jedes fokussierte Textfeld eine weiße Fläche. Das Systemfeld
/// liegt deshalb kaum sichtbar obenauf; ganz ausgeblendet oder maskiert
/// wäre es mit der Fernbedienung nicht mehr erreichbar.
struct TVField<Input: View>: View {
    let prompt: String
    let text: String
    var secure = false
    let focused: Bool
    @ViewBuilder let input: Input

    var body: some View {
        input
            .font(TVFont.body)
            .foregroundStyle(.clear)
            .opacity(0.02)
            .frame(maxWidth: .infinity).frame(height: 72)
            .background(alignment: .leading) {
                Text(text.isEmpty ? prompt : secure ? String(repeating: "•", count: text.count) : text)
                    .font(TVFont.body)
                    .foregroundStyle(text.isEmpty ? Ink.muted : Ink.bright)
                    .lineLimit(1).truncationMode(.head)
                    .padding(.horizontal, TVSpace.inset)
                    .accessibilityHidden(true)
            }
            .modifier(TVFocusMark(focused: focused, fill: Ink.panel))
    }
}

struct TVAction: View {
    let title: String
    var icon: String?
    var iconOnly = false
    /// Öffnet eine Auswahl; der Pfeil steht hinter dem Text.
    var menu = false
    var selected = false
    var tint: Color?
    let id: String
    var run: () -> Void

    var body: some View {
        Button(action: run) {
            HStack(spacing: 12) {
                if let icon {
                    SwiftUI.Group {
                        if let tint { Image(systemName: icon).foregroundStyle(tint) }
                        else { Image(systemName: icon) }
                    }
                    .frame(minWidth: iconOnly ? 30 : 0)
                }
                if !iconOnly { Text(title) }
                if menu { Image(systemName: "chevron.down").font(.system(size: 20, weight: .semibold)) }
            }
        }
        .buttonStyle(TVButtonStyle(selected: selected))
        .accessibilityLabel(title)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(id)
    }
}

struct TVQuote: View {
    let quote: Quote
    let size: CGFloat
    let change: CGFloat

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: size * 0.3) {
            Text(quote.priceText)
                .font(TVFont.price(size))
                .foregroundStyle(quote.stale ? Ink.muted : Ink.bright)
            TVChange(quote: quote, size: change)
        }
        .lineLimit(1).minimumScaleFactor(0.6)
    }
}

struct TVChange: View {
    let quote: Quote
    let size: CGFloat

    var body: some View {
        let warning = quote.stale || quote.delayed
        if warning || !quote.change.isEmpty {
            Text(quote.stale ? "veraltet" : quote.delayed ? "verzögert" : quote.change)
                .font(.system(size: size, weight: .medium)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.7)
                .foregroundStyle(warning ? Ink.warning : Ink.change(quote.change))
        }
    }
}

/// Die Werte einer Kerze in einer leisen Zeile über dem Chart.
struct TVReadout: View {
    let series: Series
    var time: Int64?

    var body: some View {
        HStack(spacing: TVSpace.group) {
            if let bar = series.bars.last(where: { $0.time == time }) ?? series.bars.last {
                Text(series.timestamp(bar) + " " + (series.clock.abbreviation(for: bar.date) ?? series.zone))
                    .foregroundStyle(Ink.muted)
                ForEach(Array(zip(["Eröffnung", "Hoch", "Tief", "Schluss"],
                                  [bar.open, bar.high, bar.low, bar.close])), id: \.0) { name, value in
                    HStack(spacing: 8) {
                        Text(name).foregroundStyle(Ink.muted)
                        Text(series.prices.text(value)).foregroundStyle(Ink.bright)
                    }
                }
            }
            Spacer(minLength: 0)
            if series.status != "live" {
                Text(series.status).foregroundStyle(Ink.warning)
            }
        }
        .font(TVFont.caption).monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.8)
        .accessibilityElement(children: .combine)
    }
}
