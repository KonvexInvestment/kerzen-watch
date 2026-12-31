import SwiftUI

enum BoardSheet: String, Identifiable {
    case search, settings
    var id: String { rawValue }
}

private enum Page: String, CaseIterable {
    case list = "Watchlist"
    case market = "Markt"
    case charts = "Charts"

    var icon: String {
        switch self {
        case .list: "list.bullet"
        case .market: "chart.bar.fill"
        case .charts: "chart.xyaxis.line"
        }
    }
}

struct PhoneBoard: View {
    @Environment(Reader.self) private var reader
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var page: Page = .list
    @State private var sheet: BoardSheet?
    @State private var showingGrid = false
    @State private var scope = WatchScope.all
    @State private var columns: NavigationSplitViewVisibility = .all

    private var wide: Bool { UIDevice.current.userInterfaceIdiom == .pad && sizeClass == .regular }

    private var path: Binding<[String]> {
        // Ein Symbolwechsel innerhalb des Charts ersetzt keine Navigationsebene.
        Binding(get: { reader.selection == nil || showingGrid ? [] : ["chart"] },
                set: { if $0.isEmpty && !showingGrid { reader.selection = nil } })
    }

    var body: some View {
        @Bindable var reader = reader
        SwiftUI.Group {
            if wide {
                NavigationSplitView(columnVisibility: $columns) {
                    sidebar
                        .navigationSplitViewColumnWidth(min: 320, ideal: 364, max: 480)
                        .toolbar(.hidden, for: .navigationBar)
                } detail: {
                    NavigationStack {
                        if reader.selection != nil {
                            PhoneChart(wide: true) {
                                withAnimation { columns = columns == .detailOnly ? .all : .detailOnly }
                            }
                        } else {
                            Unavailable().background(PhoneBackground())
                        }
                    }
                }
                .navigationSplitViewStyle(.balanced)
                .onChange(of: reader.defaultSelection, initial: true) {
                    if let choice = reader.defaultSelection { reader.selection = choice }
                }
            } else {
                NavigationStack(path: path) {
                    TabView(selection: $page) {
                        ForEach(Page.allCases, id: \.self) { tab in
                            panel(tab)
                                .tint(Ink.accent)
                                .tabItem { Label(tab.rawValue, systemImage: tab.icon) }
                                .tag(tab)
                        }
                    }
                    // Der gewählte Reiter ist hell auf Grau, nicht im Akzent.
                    .tint(Ink.bright)
                    .toolbar(.hidden, for: .navigationBar)
                    .navigationDestination(for: String.self) { _ in PhoneChart(wide: false).tint(Ink.accent) }
                }
            }
        }
        .accessibilityHidden(showingGrid)
        .fullScreenCover(isPresented: $showingGrid, onDismiss: { reader.grid = nil }) {
            PhoneWall(scope: scope) {
                if !wide { reader.selection = nil }
                showingGrid = false
            }
            .driveLinkTarget()
        }
        .sheet(item: $sheet) { item in
            switch item {
            case .settings: PhoneSettings().driveLinkTarget()
            case .search: SymbolSearch().driveLinkTarget()
            }
        }
        .driveLinkTarget()
        .alert("Speichern fehlgeschlagen", isPresented: $reader.storageWarning) {
            Button("OK") {}
        } message: {
            Text("Der lokale Speicher war nicht verfügbar. Änderungen an Favoriten, Zeichnungen oder Charts könnten verloren gehen.")
        }
    }

    /// Auf dem iPad benennt schon die Bereichswahl die Seite, und die Uhrzeit
    /// steht neben dem Kurs. Beides wiederholt die Spalte nicht.
    private var sidebar: some View {
        VStack(spacing: 0) {
            HStack(spacing: Space.small) {
                Picker("Bereich", selection: $page) {
                    ForEach(Page.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                BoardActions(sheet: $sheet)
            }
            .padding(.horizontal, Space.edge)
            .frame(minHeight: 52)
            // Zeigt der Chart einen gespeicherten Stand, ist die Liste neuer.
            if reader.showingSavedChart, reader.error == nil {
                SourceLabel(list: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, Space.edge).padding(.bottom, Space.small)
            }
            content(page)
        }
        .background(PhoneBackground())
    }

    private func panel(_ tab: Page) -> some View {
        VStack(spacing: 0) {
            BoardHeader(title: tab.rawValue, sheet: $sheet)
            content(tab)
        }
        .background(PhoneBackground())
    }

    @ViewBuilder private func content(_ tab: Page) -> some View {
        if let snapshot = reader.snapshot, !snapshot.rows.isEmpty {
            RetryNotice(list: true).padding(.horizontal, Space.edge).padding(.bottom, Space.tight)
            switch tab {
            case .list:
                WatchlistPanel(snapshot: snapshot, wide: wide, scope: $scope) { showingGrid = true }
            case .market: MarketPanel(snapshot: snapshot, wide: wide)
            case .charts:
                LibraryPanel(snapshot: snapshot, wide: wide, openGrid: { showingGrid = true }) { sheet = .search }
            }
        } else {
            Unavailable()
        }
    }
}

struct ScopePicker: View {
    let groups: [Group]
    @Binding var scope: WatchScope
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var scopes: [WatchScope] {
        [.all, .favorites] + groups.map { WatchScope.group($0.title) }
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal) {
                HStack(spacing: 0) {
                    ForEach(scopes, id: \.self) { item in
                        let selected = item == scope
                        Button {
                            withAnimation(reduceMotion ? nil : .snappy(duration: 0.22)) {
                                scope = item
                                proxy.scrollTo(item, anchor: .center)
                            }
                        } label: {
                            Text(item.title)
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(selected ? Ink.bright : Ink.muted)
                                .padding(.horizontal, Space.medium).padding(.vertical, 7)
                                .background(selected ? Ink.selected : .clear,
                                            in: .rect(cornerRadius: Space.controlRadius))
                                .frame(minHeight: 44).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("scope." + item.title)
                        .id(item)
                    }
                }
                .padding(.horizontal, Space.edge)
            }
            .scrollIndicators(.hidden)
            .onChange(of: scopes) {
                if !scopes.contains(scope) { scope = .all }
            }
        }
    }
}

struct WatchlistPanel: View {
    @Environment(Reader.self) private var reader
    let snapshot: Snapshot
    let wide: Bool
    @Binding var scope: WatchScope
    var openGrid: () -> Void
    @AppStorage("watch.order") private var order = WatchOrder.original

    var body: some View {
        let sections = snapshot.browse(scope: scope, favorites: reader.favorites, order: order)
        ScopePicker(groups: snapshot.groups, scope: $scope)
        List {
            ForEach(sections) { section in
                let first = section.id == sections.first?.id
                SectionLine(title: section.title.isEmpty ? "Symbole" : section.title, count: section.rows.count) {
                    if first {
                        OrderMenu(order: $order)
                        GridButton(action: openGrid)
                    }
                }
                .listRowInsets(EdgeInsets(top: first ? 0 : Space.medium, leading: Space.edge,
                                          bottom: 0, trailing: Space.edge))
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
                let route = SymbolRoute(title: section.title.isEmpty ? scope.title : section.title, rows: section.rows)
                ForEach(section.rows) { quote in
                    QuoteButton(quote: quote, wide: wide, route: route)
                }
            }
        }
        .listStyle(.plain)
        .environment(\.defaultMinListRowHeight, 36)
        .scrollContentBackground(.hidden)
        .refreshable { await reader.refresh() }
        .id(scope)
        // Beim Gruppenwechsel nicht zwei Listen übereinander blenden.
        .transition(.identity)
        .overlay {
            if sections.isEmpty { EmptyScope(scope: scope) }
        }
    }
}

/// Überschrift einer Gruppe, rechts daneben ihre Werkzeuge. Reicht die Breite
/// nicht (große Schrift, lange Namen), rücken die Werkzeuge in eine eigene Zeile.
struct SectionLine<Tools: View>: View {
    let title: String
    var count: Int?
    @ViewBuilder var tools: Tools

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Space.edge) {
                heading
                Spacer(minLength: 0)
                tools
            }
            VStack(alignment: .leading, spacing: 0) {
                heading
                HStack(spacing: Space.edge) {
                    tools
                    Spacer(minLength: 0)
                }
            }
        }
        .frame(minHeight: 36)
    }

    private var heading: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(Ink.bright)
                .accessibilityAddTraits(.isHeader)
            if let count {
                Text("\(count)").font(.subheadline.monospacedDigit()).foregroundStyle(Ink.muted)
                    .accessibilityLabel("\(count) Symbole")
            }
        }
        .lineLimit(1)
    }
}

struct GridButton: View {
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Image(systemName: "square.grid.2x2")
                Text("Raster")
            }
            .font(.subheadline.weight(.medium))
            .foregroundStyle(Ink.bright)
            .lineLimit(1)
            .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("Mehrere Charts im Raster")
        .accessibilityIdentifier("watchlist.grid")
        .keyboardShortcut("g", modifiers: .command)
    }
}

struct OrderMenu: View {
    @Binding var order: WatchOrder
    var standard = WatchOrder.original

    var body: some View {
        Menu {
            Picker("Sortierung", selection: $order) {
                ForEach(WatchOrder.allCases, id: \.self) { Text($0.title).tag($0) }
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "arrow.up.arrow.down").imageScale(.small)
                Text(order.title)
            }
            .font(.subheadline)
            .foregroundStyle(order == standard ? Ink.muted : Ink.bright)
            .lineLimit(1).minimumScaleFactor(0.75)
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .accessibilityLabel("Sortieren")
        .accessibilityValue(order.title)
        .accessibilityIdentifier("watchlist.sort")
    }
}

struct EmptyScope: View {
    @Environment(Reader.self) private var reader
    let scope: WatchScope

    var body: some View {
        if reader.snapshot?.awaitsDepot(scope, favorites: reader.favorites) == true {
            ContentUnavailableView {
                Label(Snapshot.depotWaits, systemImage: "clock")
            } description: {
                Text(Snapshot.depotHint)
            }
        } else if scope == .favorites {
            ContentUnavailableView {
                Label("Keine Favoriten", systemImage: "star")
            } description: {
                Text("Wische in der Watchlist eine Zeile nach rechts oder tippe im Chart auf den Stern.")
            }
        } else {
            ContentUnavailableView {
                Label("Gruppe ist leer", systemImage: "list.bullet")
            } description: {
                Text("Nimm am Mac Symbole in diese Gruppe auf. Sie erscheinen dann auch hier.")
            }
        }
    }
}
