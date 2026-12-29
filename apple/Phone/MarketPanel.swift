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
            EmptyFavorites()
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Picker("Zeitraum", selection: $period) {
                        ForEach(ReturnPeriod.allCases.filter { $0 != .high }, id: \.self) {
                            Text($0.title).tag($0)
                        }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("market.period")

                    BreadthSummary(breadth: breadth)
                    HStack {
                        Text("Kursbewegungen").font(.headline)
                        Spacer(minLength: 4)
                        OrderMenu(order: $order, orderLabel: "Wie am Mac")
                    }
                    .lineLimit(1).minimumScaleFactor(0.7)
                    .padding(.bottom, -7)
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 175 : 120),
                                                    spacing: 9)], spacing: 9) {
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
                    if breadth.unavailable > 0 {
                        Text("Werte ohne vergleichbare Änderung bleiben grau. Das gilt auch für verzögerte und veraltete Kurse.")
                            .font(.footnote).foregroundStyle(Ink.muted)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 10)
                .padding(.bottom, 22)
            }
            .refreshable { await reader.refresh() }
        }
    }
}

private struct BreadthSummary: View {
    let breadth: MarketBreadth

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text("Marktbreite").font(.headline)
                Spacer(minLength: 1)
                Text("\(breadth.comparable) von \(breadth.total)")
                    .font(.caption.weight(.medium).monospacedDigit()).foregroundStyle(Ink.muted)
            }
            if breadth.comparable == 0 {
                Text("Für diesen Zeitraum fehlen vergleichbare Kurse.")
                    .foregroundStyle(Ink.muted).font(.subheadline)
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    metric("Gestiegen", count: breadth.up, icon: "arrow.up.right", color: Ink.up)
                    Spacer(minLength: 0)
                    metric("Gleich", count: breadth.unchanged, icon: "minus", color: Ink.muted)
                    Spacer(minLength: 0)
                    metric("Gefallen", count: breadth.down, icon: "arrow.down.right", color: Ink.down)
                }
                Canvas { context, size in
                    let step = size.width / CGFloat(breadth.comparable)
                    var left: CGFloat = 0
                    for (n, color) in [(breadth.up, Ink.up), (breadth.unchanged, Ink.muted), (breadth.down, Ink.down)] where n > 0 {
                        let width = CGFloat(n) * step
                        let gap = min(width * 0.1, 1)
                        let bar = CGRect(x: left + gap, y: 0, width: width - 2 * gap, height: size.height)
                        context.fill(Path(roundedRect: bar, cornerRadius: 2), with: .color(color))
                        left += width
                    }
                }
                .frame(height: 8)
                .clipShape(Capsule())
                .accessibilityHidden(true)
            }
        }
        .padding(16)
        .panel()
        .accessibilityElement(children: .combine)
    }

    private func metric(_ label: String, count: Int, icon: String, color: Color) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 4) {
                Image(systemName: icon).font(.subheadline.weight(.bold)).accessibilityHidden(true)
                Text("\(count)").font(.system(.title2, design: .rounded, weight: .bold)).monospacedDigit()
            }
            .foregroundStyle(color)
            Text(label).font(.caption).foregroundStyle(Ink.muted)
        }
        .lineLimit(1).minimumScaleFactor(0.65)
    }
}

private struct HeatTile: View {
    let row: Quote
    let period: ReturnPeriod
    let selected: Bool

    var body: some View {
        let change = period.value(for: row)
        let value = change.map(ReturnPeriod.percent)
        let tint = value.map(Ink.change) ?? Ink.muted
        let strength = min(1, abs(change ?? 0) / period.saturationAt)
        VStack(alignment: .leading, spacing: 6) {
            Text(row.name).font(.system(.headline, design: .rounded)).foregroundStyle(Ink.bright)
            Text(value ?? (row.delayed ? "verzögert" : row.stale ? "veraltet" : "–"))
                .font(.system(change == nil ? .subheadline : .title3, design: .rounded, weight: .bold))
                .foregroundStyle(tint)
            HStack(spacing: 4) {
                Text(row.priceText).font(.caption.weight(.medium)).foregroundStyle(Ink.muted)
                Spacer(minLength: 0)
                if period == .day, row.spark.count > 1, change != nil {
                    Sparkline(values: row.spark, color: tint).frame(maxWidth: 54, minHeight: 18, maxHeight: 18)
                        .layoutPriority(-1)
                }
            }
        }
        .monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.65)
        .frame(maxWidth: .infinity, minHeight: 73, alignment: .leading)
        .padding(13)
        .background {
            RoundedRectangle(cornerRadius: 17)
                .fill(LinearGradient(colors: [tint.opacity(0.1 + strength * 0.23), tint.opacity(0.035)],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
        }
        .background(Ink.panel, in: .rect(cornerRadius: 17))
        .overlay {
            RoundedRectangle(cornerRadius: 17)
                .strokeBorder(selected ? Ink.accent : tint.opacity(0.19), lineWidth: selected ? 2 : 0.6)
        }
        .accessibilityElement(children: .combine)
    }
}
