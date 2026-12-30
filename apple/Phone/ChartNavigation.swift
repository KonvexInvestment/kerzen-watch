import SwiftUI

struct ChartNavigation: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dynamicTypeSize) private var typeSize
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
                    Text((typeSize.isAccessibilitySize ? "" : position.title + ", ") + "\(position.index + 1) von \(position.total)")
                        .font(.footnote).monospacedDigit()
                        .foregroundStyle(Ink.muted)
                        .layoutPriority(1)
                }
                move(position.next, forward: true)
            }
            .font(.subheadline)
            .lineLimit(1).minimumScaleFactor(0.7)
            .buttonStyle(.plain)
            .sensoryFeedback(.selection, trigger: position.index)
        }
    }

    private func move(_ row: Quote?, forward: Bool) -> some View {
        Button {
            if let row {
                reader.selection = Selection(symbol: row.id, interval: reader.interval)
            }
        } label: {
            HStack(spacing: 8) {
                if !forward { Image(systemName: "chevron.left").font(.footnote.weight(.semibold)) }
                if !compact, let row { Text(row.name) }
                if forward { Image(systemName: "chevron.right").font(.footnote.weight(.semibold)) }
            }
            .foregroundStyle(row == nil ? Ink.faint : Ink.bright)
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
