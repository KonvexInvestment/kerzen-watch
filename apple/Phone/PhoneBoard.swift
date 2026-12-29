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
        case .market: "square.grid.2x2.fill"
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
                        .navigationSplitViewColumnWidth(min: 308, ideal: 364, max: 480)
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
                                .tabItem { Label(tab.rawValue, systemImage: tab.icon) }
                                .tag(tab)
                        }
                    }
                    .toolbar(.hidden, for: .navigationBar)
                    .navigationDestination(for: String.self) { _ in PhoneChart(wide: false) }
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

    private var sidebar: some View {
        VStack(spacing: 0) {
            BoardHeader(title: page.rawValue, sheet: $sheet)
            Picker("Bereich", selection: $page) {
                ForEach(Page.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal, 16).padding(.bottom, 8)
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
            RetryNotice().padding(.horizontal, 14)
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
                HStack(spacing: 7) {
                    ForEach(scopes, id: \.self) { item in
                        let selected = item == scope
                        Button {
                            withAnimation(reduceMotion ? nil : .snappy(duration: 0.22)) {
                                scope = item
                                proxy.scrollTo(item, anchor: .center)
                            }
                        } label: {
                            HStack(spacing: 5) {
                                if item == .favorites { Image(systemName: "star.fill").font(.caption) }
                                Text(item.title)
                            }
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(selected ? Ink.base : Ink.bright)
                            .padding(.horizontal, 13).padding(.vertical, 8)
                            .background(selected ? Ink.accent : Ink.panel, in: Capsule())
                            .frame(minHeight: 44).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("scope." + item.title)
                        .id(item)
                    }
                }
                .padding(.horizontal, 16)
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
                HStack(spacing: 7) {
                    let title = section.title.isEmpty ? scope == .all ? "Symbole" : scope.title : section.title
                    if title == "Depot" {
                        Image(systemName: "briefcase.fill").font(.subheadline)
                    }
                    Text(title).font(.headline)
                    Text("\(section.rows.count)")
                        .font(.caption.monospacedDigit().weight(.medium))
                        .foregroundStyle(Ink.muted)
                    Spacer(minLength: 0)
                    if section.id == sections.first?.id {
                        OrderMenu(order: $order)
                        Button(action: openGrid) {
                            Label("Raster", systemImage: "square.grid.2x2")
                                .font(.subheadline.weight(.semibold))
                                .frame(minWidth: 44, minHeight: 44)
                        }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Mehrere Charts im Raster")
                        .accessibilityIdentifier("watchlist.grid")
                        .keyboardShortcut("g", modifiers: .command)
                    }
                }
                .lineLimit(1)
                .minimumScaleFactor(0.75)
                .textCase(nil)
                .foregroundStyle(section.title == "Depot" ? Ink.accent : Ink.bright)
                .frame(minHeight: 42)
                .listRowInsets(EdgeInsets(top: section.id == sections.first?.id ? 0 : 6,
                                          leading: 18, bottom: 0, trailing: 18))
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
                let route = SymbolRoute(title: section.title.isEmpty ? scope.title : section.title, rows: section.rows)
                ForEach(section.rows) { quote in
                    QuoteButton(quote: quote, wide: wide, route: route)
                }
            }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .refreshable { await reader.refresh() }
        .id(scope)
        .overlay {
            if sections.isEmpty { EmptyFavorites() }
        }
    }
}

struct OrderMenu: View {
    @Binding var order: WatchOrder
    var orderLabel = "Kurs / Tag"
    var body: some View {
        Menu {
            Picker("Sortierung", selection: $order) {
                ForEach(WatchOrder.allCases, id: \.self) { Text($0.title).tag($0) }
            }
        } label: {
            HStack(spacing: 6) {
                Text(order == .original ? orderLabel : order.title)
                Image(systemName: "arrow.up.arrow.down")
            }
            .foregroundStyle(order == .original ? Ink.muted : Ink.accent)
            .font(.caption.weight(.medium)).frame(minHeight: 42)
        }
        .accessibilityLabel("Sortieren")
        .accessibilityValue(order.title)
        .accessibilityIdentifier("watchlist.sort")
    }
}

struct EmptyFavorites: View {
    var body: some View {
        ContentUnavailableView {
            Label("Keine Favoriten", systemImage: "star")
        } description: {
            Text("Öffne einen Wert und tippe auf den Stern. Du kannst auch in der Watchlist eine Zeile nach rechts wischen.")
        }
    }
}
