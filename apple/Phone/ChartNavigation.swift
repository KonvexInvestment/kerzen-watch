import SwiftUI

struct ChartNavigation: View {
    @Environment(Reader.self) private var reader
    var compact = false

    private var position: SymbolRoute.Position? {
        guard let snapshot = reader.snapshot, let current = reader.selection?.symbol else { return nil }
        if let position = reader.route?.position(current, in: snapshot) { return position }
        return SymbolRoute(title: "Alle", rows: snapshot.sections().flatMap(\.rows))
            .position(current, in: snapshot)
    }

    var body: some View {
        if let position, position.total > 1 {
            HStack(spacing: compact ? 0 : 6) {
                move(position.previous, forward: false)
                if !compact {
                    VStack(spacing: 1) {
                        Text(position.title).font(.caption.weight(.medium))
                        Text("\(position.index + 1) von \(position.total)")
                            .font(.caption2.monospacedDigit())
                    }
                    .foregroundStyle(Ink.muted)
                    .frame(maxWidth: .infinity)
                    .accessibilityElement(children: .combine)
                }
                move(position.next, forward: true)
            }
            .font(.subheadline.weight(.semibold))
            .lineLimit(1).minimumScaleFactor(0.7)
            .padding(.horizontal, compact ? 0 : 8)
            .panel(radius: compact ? 22 : 14)
            .sensoryFeedback(.selection, trigger: position.index)
        }
    }

    private func move(_ row: Quote?, forward: Bool) -> some View {
        Button {
            if let row {
                reader.selection = Selection(symbol: row.id, interval: reader.interval)
            }
        } label: {
            HStack(spacing: 6) {
                if !forward { Image(systemName: "chevron.left") }
                if !compact, let row { Text(row.name) }
                if forward { Image(systemName: "chevron.right") }
            }
            .frame(minWidth: 44, maxWidth: compact ? 44 : .infinity, minHeight: 44,
                   alignment: compact ? .center : forward ? .trailing : .leading)
            .contentShape(Rectangle())
        }
        .disabled(row == nil)
        .accessibilityLabel((forward ? "Nächster Titel" : "Voriger Titel") + (row.map { ", " + $0.name } ?? ""))
        .accessibilityIdentifier(forward ? "chart.next" : "chart.previous")
        .keyboardShortcut(forward ? .rightArrow : .leftArrow, modifiers: .command)
    }
}
