import SwiftUI

struct MarketPanel: View {
    @Environment(Reader.self) private var reader
    let snapshot: Snapshot
    let wide: Bool
    @State private var scope = WatchScope.all
    @State private var period = ReturnPeriod.day
    @State private var order = WatchOrder.strongest
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let universe = snapshot.browse(scope: scope, favorites: reader.favorites).flatMap(\.rows)
        let breadth = MarketBreadth(universe, period: period)
        let rows = order.sorted(universe, by: period)
        ScopePicker(groups: snapshot.groups, scope: $scope)
        if rows.isEmpty {
            EmptyScope(scope: scope)
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.edge) {
                    Picker("Zeitraum", selection: $period) {
                        ForEach(ReturnPeriod.allCases.filter { $0 != .high }, id: \.self) {
                            Text($0.title).tag($0)
                        }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("market.period")

                    BreadthLine(breadth: breadth)
                    VStack(spacing: 0) {
                        SectionLine(title: "Kursbewegungen") {
                            OrderMenu(order: $order, standard: .strongest)
                        }
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 156 : 100),
                                                     spacing: Space.tight)], spacing: Space.tight) {
                            ForEach(rows) { row in
                                Button {
                                    reader.route = SymbolRoute(title: scope.title, rows: rows)
                                    reader.selection = reader.choice(for: row)
                                } label: {
                                    HeatTile(row: row, period: period,
                                             selected: wide && reader.selection?.symbol == row.id)
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("market.\(row.id)")
                                .contextMenu { FavoriteAction(row: row) }
                            }
                        }
                    }
                    if breadth.unavailable > 0 {
                        Text("\(breadth.unavailable) von \(breadth.total) Symbolen ohne vergleichbare Änderung, etwa weil der Kurs verzögert oder veraltet ist.")
                            .font(.footnote).foregroundStyle(Ink.muted)
                    }
                }
                .padding(.horizontal, Space.edge)
                .padding(.top, Space.tight)
                .padding(.bottom, Space.section)
            }
            .refreshable { await reader.refresh() }
        }
    }
}

/// Marktbreite als eine Zeile: wie viele Symbole gestiegen und gefallen sind.
private struct BreadthLine: View {
    let breadth: MarketBreadth

    var body: some View {
        if breadth.comparable == 0 {
            Text("Für diesen Zeitraum fehlen vergleichbare Kurse.")
                .font(.subheadline).foregroundStyle(Ink.muted)
        } else {
            VStack(spacing: Space.small) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: Space.small) { counts }
                    VStack(alignment: .leading, spacing: 0) { counts }
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                bar
            }
            .accessibilityElement(children: .combine)
        }
    }

    @ViewBuilder private var counts: some View {
        count(breadth.up, "gestiegen", color: Ink.up)
        Spacer(minLength: 0)
        if breadth.unchanged > 0 {
            count(breadth.unchanged, "gleich", color: Ink.muted)
            Spacer(minLength: 0)
        }
        count(breadth.down, "gefallen", color: Ink.down)
    }

    private func count(_ n: Int, _ label: String, color: Color) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text("\(n)").font(.title2.weight(.semibold)).monospacedDigit()
                .foregroundStyle(n > 0 ? color : Ink.muted)
            Text(label).font(.subheadline).foregroundStyle(Ink.muted)
        }
        .lineLimit(1)
    }

    private var bar: some View {
        Canvas { context, size in
            let parts = [(breadth.up, Ink.up), (breadth.unchanged, Ink.faint), (breadth.down, Ink.down)].filter { $0.0 > 0 }
            let gap: CGFloat = 2
            let step = (size.width - gap * CGFloat(parts.count - 1)) / CGFloat(breadth.comparable)
            var left: CGFloat = 0
            for (n, color) in parts {
                let width = CGFloat(n) * step
                context.fill(Path(roundedRect: CGRect(x: left, y: 0, width: width, height: size.height),
                                  cornerRadius: size.height / 2), with: .color(color))
                left += width + gap
            }
        }
        .frame(height: 6)
        .accessibilityHidden(true)
    }
}

/// Flächige Tönung nach Stärke. Die Zahl bleibt in Textfarbe, damit sie auf
/// jeder Tönung lesbar ist; die Richtung zeigt neben der Farbe das Vorzeichen.
private struct HeatTile: View {
    let row: Quote
    let period: ReturnPeriod
    let selected: Bool

    var body: some View {
        let change = period.value(for: row)
        let value = change.map(ReturnPeriod.percent)
        let moved = abs(change ?? 0) >= 0.005
        let strength = min(1, abs(change ?? 0) / period.saturationAt)
        VStack(alignment: .leading, spacing: 2) {
            Text(row.name).font(.footnote.weight(.semibold)).opacity(0.85)
            Text(value ?? (row.stale ? "Veraltet" : row.delayed ? "Verzögert" : "–"))
                .font(value == nil ? .subheadline : .title3.weight(.semibold))
                .foregroundStyle(value == nil ? Ink.muted : Ink.bright)
                .frame(maxHeight: .infinity, alignment: .leading)
            Text(row.priceText).font(.caption).opacity(0.85)
        }
        .foregroundStyle(value == nil ? Ink.muted : Ink.bright)
        .monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.65)
        .padding(10)
        .frame(maxWidth: .infinity, minHeight: 80, alignment: .leading)
        .background {
            let shape = RoundedRectangle(cornerRadius: Space.controlRadius)
            if let value, moved {
                shape.fill(Ink.change(value).opacity(0.14 + strength * 0.36))
            } else {
                shape.fill(Ink.panel)
            }
        }
        .overlay {
            if selected {
                RoundedRectangle(cornerRadius: Space.controlRadius).strokeBorder(Ink.bright, lineWidth: 1.5)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
