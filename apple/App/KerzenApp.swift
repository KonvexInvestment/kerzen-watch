import SwiftUI

@main
struct KerzenApp: App {
    @State private var reader = Reader()
    #if os(iOS)
    @AppStorage("appearance") private var appearance = Appearance.dark
    #endif

    init() {
        #if os(iOS)
        PhoneBridge.shared.activate()
        #endif
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .modifier(ReadLifecycle())
                .environment(reader)
                #if os(iOS)
                .preferredColorScheme(appearance.scheme)
                #endif
        }
    }
}

private struct RootView: View {
    @Environment(Reader.self) private var reader
    @State private var invite = Pairing()
    @State private var pendingInvite: Pairing?
    #if os(iOS)
    @Environment(\.scenePhase) private var phase
    @State private var driveLinks = DriveLinks()
    #endif

    var body: some View {
        @Bindable var reader = reader
        ZStack {
            Ink.base.ignoresSafeArea()
            if !reader.loaded {
                ProgressView()
            } else if reader.link == nil {
                PairView(pairing: invite).id(invite.id)
            } else {
                #if os(iOS)
                PhoneBoard().id(reader.link?.id).environment(driveLinks)
                #else
                TVBoard().id(reader.link?.id)
                #endif
            }
        }
        .sheet(item: $reader.pairing) { pairing in
            PairView(pairing: pairing)
                #if os(iOS)
                .sheetSurface()
                #else
                .presentationBackground(Ink.base)
                #endif
        }
        #if os(iOS)
        .onOpenURL { url in
            if url == DriveStore.settingsURL {
                driveLinks.open()
                return
            }
            guard let pairing = Pairing(url: url) else { return }
            if reader.loaded { show(pairing) }
            else { pendingInvite = pairing }
        }
        .onChange(of: reader.loaded) {
            if reader.loaded, let pendingInvite {
                show(pendingInvite)
                self.pendingInvite = nil
            }
        }
        .onChange(of: reader.link?.id) {
            if reader.link != nil { invite = Pairing() }
        }
        // Schon beim ersten Schritt aus dem Vordergrund: Solange die App noch
        // vorn ist, zählt das Neuladen nicht gegen das Tagesbudget des Widgets.
        .onChange(of: phase) { old, _ in
            if old == .active { DriveAccess.leave(reader.snapshot, source: reader.link?.id) }
        }
        #endif
    }

    private func show(_ pairing: Pairing) {
        if reader.link == nil { invite = pairing }
        else { reader.pairing = pairing }
    }
}
