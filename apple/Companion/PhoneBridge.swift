import Foundation
@preconcurrency import WatchConnectivity

/// Die Uhr fragt interaktiv an. iOS darf dafür die Begleit-App wecken.
/// Ein separater, kompakter Anwendungskontext dient nur als letzter Stand.
final class PhoneBridge: NSObject, WCSessionDelegate, Sendable {
    static let shared = PhoneBridge()

    func activate() {
        guard WCSession.isSupported() else { return }
        let session = WCSession.default
        session.delegate = self
        session.activate()
    }

    func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState,
                 error: Error?) {
        #if os(watchOS)
        if state == .activated {
            receive(session.receivedApplicationContext)
            sessionReachabilityDidChange(session)
        }
        #elseif os(iOS)
        if state == .activated {
            Task { @MainActor in self.flush() }
        }
        #endif
    }

    #if os(iOS)
    @MainActor private var pending: WatchPacket?
    @MainActor private var lastSent: (UUID, Date)?

    func sessionDidBecomeInactive(_ session: WCSession) {}
    func sessionDidDeactivate(_ session: WCSession) { session.activate() }

    func sessionWatchStateDidChange(_ session: WCSession) {
        Task { @MainActor in self.flush() }
    }

    /// Ohne `favorites` sind die Sterne unbekannt, und die Uhr behält ihre.
    @MainActor
    func publish(_ snapshot: Snapshot?, from link: Link?, favorites: Set<String>? = nil, force: Bool = false) {
        guard WCSession.isSupported() else { return }
        if let snapshot, let link {
            if !force, let (id, when) = lastSent, id == link.id,
               Date.now.timeIntervalSince(when) < 60 { return }
            pending = WatchPacket(source: link.id, snapshot: snapshot.compactList(), favorites: favorites)
        } else {
            pending = WatchPacket(error: .needsPairing, source: link?.id)
            lastSent = nil
        }
        flush()
    }

    @MainActor
    private func flush() {
        let session = WCSession.default
        guard let packet = pending, session.activationState == .activated,
              session.isPaired, session.isWatchAppInstalled else { return }
        do {
            try session.updateApplicationContext(["snapshot": packet.encoded()])
            pending = nil
            if packet.snapshot != nil, let id = packet.source { lastSent = (id, .now) }
        } catch { /* Beim nächsten Stand erneut versuchen. */ }
    }

    /// Die Antwortfunktion wird vom System auf einer seriellen Queue zugestellt.
    private struct Reply: @unchecked Sendable {
        let send: (Data) -> Void
    }

    func session(_ session: WCSession, didReceiveMessageData data: Data,
                 replyHandler: @escaping (Data) -> Void) {
        let reply = Reply(send: replyHandler)
        Task {
            let result = await Self.read(data)
            reply.send(result.encoded())
        }
    }

    private static func read(_ data: Data) async -> WatchPacket {
        guard data.count < 1024, let request = try? JSONDecoder().decode(WatchRequest.self, from: data)
        else { return WatchPacket(error: .invalidData) }
        do {
            guard let link = try Vault.load() else { return WatchPacket(error: .needsPairing) }
            let value = try await MacClient.snapshot(link: link, selection: request.selection, compact: true)
            // Bei gesperrtem iPhone `nil`: Die Uhr behält dann ihre Favoriten.
            let stars = await DeviceLibrary().loadFavorites(source: link.id)
            guard try Vault.load()?.id == link.id else { return WatchPacket(error: .needsPairing) }
            return WatchPacket(source: link.id, snapshot: value, favorites: stars)
        } catch let error as ConnectionError {
            return WatchPacket(error: error)
        } catch {
            return WatchPacket(error: .network)
        }
    }
    #elseif os(watchOS)
    @MainActor var onContext: ((WatchPacket) async -> Void)?
    @MainActor var onReachable: (() -> Void)?

    func sessionReachabilityDidChange(_ session: WCSession) {
        if session.isReachable { Task { @MainActor in self.onReachable?() } }
    }

    func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) {
        receive(context)
    }

    private func receive(_ context: [String: Any]) {
        guard let packet = packet(in: context) else { return }
        Task { @MainActor in await self.onContext?(packet) }
    }

    private func packet(in context: [String: Any]) -> WatchPacket? {
        guard let data = context["snapshot"] as? Data else { return nil }
        return try? JSONDecoder().decode(WatchPacket.self, from: data)
    }

    /// Hintergrundzustellung abschließen, auch wenn keine View aktiv ist.
    /// Keine Netzwerkabfrage und kein unbeschränktes Warten auf das iPhone.
    @MainActor
    func finishTransfer() async {
        guard WCSession.isSupported() else { return }
        let session = WCSession.default
        for _ in 0..<25 {
            if session.activationState == .activated && !session.hasContentPending {
                if let packet = packet(in: session.receivedApplicationContext) {
                    await onContext?(packet)
                }
                return
            }
            do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
        }
    }

    func read(selection: Selection?) async throws -> (UUID, Snapshot) {
        let session = WCSession.default
        // Beim Start setzt das System die Erreichbarkeit kurz nach der
        // Aktivierung. Erst dann einen Offline-Hinweis zeigen.
        for _ in 0..<15 {
            if session.activationState == .activated && session.isReachable { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        guard session.activationState == .activated, session.isReachable else {
            throw ConnectionError.needsPhone
        }
        let request = try JSONEncoder().encode(WatchRequest(selection: selection))
        let replies = AsyncThrowingStream<Data, Error> { continuation in
            session.sendMessageData(request) { data in
                continuation.yield(data)
                continuation.finish()
            } errorHandler: { _ in
                continuation.finish(throwing: ConnectionError.needsPhone)
            }
        }
        for try await data in replies {
            return try JSONDecoder().decode(WatchPacket.self, from: data).checked(for: selection)
        }
        throw ConnectionError.needsPhone
    }
    #endif
}
