import Foundation
#if os(iOS)
import UIKit
#endif

enum ConnectionError: String, Error, LocalizedError, Codable, Sendable {
    case address, code, denied, expired, identity, network, invalidData, keychain, needsPhone, needsPairing
    case timeout, dns, unavailable, offline, tls, service

    static func transport(_ error: URLError) -> Self {
        switch error.code {
        case .timedOut: .timeout
        case .cannotFindHost, .dnsLookupFailed: .dns
        case .cannotConnectToHost: .unavailable
        case .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff: .offline
        case .secureConnectionFailed, .serverCertificateHasBadDate, .serverCertificateUntrusted,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid: .tls
        default: .network
        }
    }

    var errorDescription: String? {
        switch self {
        case .address: "Bitte die vollständige Mac-Adresse mit der Endung .ts.net eingeben."
        case .code: "Der Einmalcode hat acht Ziffern."
        case .denied: "Code ungültig oder abgelaufen. Am Mac einen neuen Code erzeugen."
        case .expired: "Zugriff widerrufen. Bitte erneut mit dem Mac koppeln."
        case .identity: "Bitte auf beiden Geräten dasselbe persönliche Tailscale-Konto verwenden."
        case .network: "Mac nicht erreichbar. Läuft kerzen-watch und ist Tailscale verbunden?"
        case .timeout: "Zeitüberschreitung. Ist der Mac wach und erlaubt Tailscale den Zugriff von diesem Gerät auf TCP-Port 8443 des Macs?"
        case .dns: "Mac-Adresse nicht gefunden. Bitte Tailscale verbinden und MagicDNS sowie die Adresse prüfen."
        case .unavailable: "Am Mac antwortet kein Dienst auf Port 8443. Bitte die Freigabe prüfen und beim Koppeln einen neuen Code anfordern."
        case .offline: "Keine Datenverbindung. Bitte WLAN oder mobile Daten und Tailscale prüfen."
        case .tls: "Das HTTPS-Zertifikat konnte nicht geprüft werden. Bitte Mac-Adresse, Uhrzeit und Tailscale-HTTPS prüfen."
        case .service: "Tailscale antwortet, aber die Mac-App ist gerade nicht verfügbar. Bitte die Freigabe am Mac prüfen."
        case .invalidData: "Unbekanntes Datenformat. Bitte die App auf beiden Geräten aktualisieren."
        case .keychain: "Kein Zugriff auf den Schlüsselbund. Bitte das Gerät entsperren."
        case .needsPhone: "iPhone nicht erreichbar. kerzen-watch auf dem iPhone öffnen."
        case .needsPairing: "Erst das iPhone mit dem Mac koppeln."
        }
    }
}

struct Link: Codable, Equatable, Sendable {
    let host: String
    let token: String
    let id: UUID
}

struct Pairing: Identifiable, Sendable {
    let id = UUID()
    var host = ""
    var code = ""

    init(host: String = "", code: String = "") {
        self.host = host
        self.code = code
    }

    init?(url: URL) {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme == "kerzenwatch", components.host == "pair",
              components.path.isEmpty, components.fragment == nil, components.user == nil,
              components.password == nil, components.port == nil,
              let items = components.queryItems, items.count == 2,
              let address = items.first(where: { $0.name == "host" })?.value,
              let digits = items.first(where: { $0.name == "code" })?.value,
              let host = try? Self.address(address), Self.validCode(digits) else { return nil }
        self.init(host: host, code: digits)
    }

    static func validCode(_ code: String) -> Bool {
        code.utf8.count == 8 && code.utf8.allSatisfy { (48...57).contains($0) }
    }

    static func address(_ input: String) throws -> String {
        var host = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if host.hasPrefix("https://") { host.removeFirst(8) }
        if host.hasSuffix("/") { host.removeLast() }
        if host.hasSuffix(":8443") { host.removeLast(5) }
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard host.utf8.count <= 253, labels.count >= 4, host.hasSuffix(".ts.net"),
              labels.allSatisfy({ part in
                  (1...63).contains(part.utf8.count) && part.first != "-" && part.last != "-"
                      && part.utf8.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 }
              }) else { throw ConnectionError.address }
        return host
    }
}

#if !os(watchOS)
private final class NoRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

struct MacClient: Sendable {
    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 8
        config.timeoutIntervalForResource = 12
        return URLSession(configuration: config, delegate: NoRedirect(), delegateQueue: nil)
    }()

    static func request(host: String, selection: Selection? = nil, compact: Bool = false,
                        pairing: Bool = false, grid: GridRequest? = nil) throws -> URLRequest {
        if grid != nil && (selection != nil || pairing || compact) { throw ConnectionError.invalidData }
        var url = URLComponents()
        url.scheme = "https"
        url.host = try Pairing.address(host)
        url.port = 8443
        url.path = pairing ? "/v1/pair" : "/v1/snapshot"
        if !pairing {
            var items: [URLQueryItem] = []
            if let selection {
                items.append(.init(name: "symbol", value: selection.symbol))
                items.append(.init(name: "interval", value: selection.interval.rawValue))
            }
            if let grid {
                items.append(.init(name: "grid", value: try grid.encodedIDs))
                items.append(.init(name: "interval", value: grid.interval.rawValue))
            }
            if compact { items.append(.init(name: "compact", value: "true")) }
            if !items.isEmpty {
                url.queryItems = items
                // Bei Formeln darf ein Plus im Query nicht als Leerzeichen ankommen.
                url.percentEncodedQuery = url.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
            }
        }
        #if DEBUG && targetEnvironment(simulator)
        #if KW_WIDGET_TEST
        let localTest = host == "simulator.test.ts.net"
        #else
        let localTest = host == "simulator.test.ts.net" &&
            ProcessInfo.processInfo.arguments.contains("-LocalMacTest")
        #endif
        if localTest {
            url.scheme = "http"
            url.host = "127.0.0.1"
            url.port = 39182
        }
        #endif
        guard let endpoint = url.url else { throw ConnectionError.address }
        var request = URLRequest(url: endpoint)
        #if DEBUG && targetEnvironment(simulator)
        if localTest { request.setValue("simulator", forHTTPHeaderField: "Tailscale-User-Login") }
        #endif
        request.httpMethod = pairing ? "POST" : "GET"
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.cachePolicy = .reloadIgnoringLocalCacheData
        return request
    }

    private static func read<Value: Decodable>(_ type: Value.Type, _ request: URLRequest) async throws -> Value {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch let error as URLError {
            if error.code == .cancelled { throw CancellationError() }
            throw ConnectionError.transport(error)
        }
        guard let response = response as? HTTPURLResponse else { throw ConnectionError.network }
        switch response.statusCode {
        case 200: break
        case 401: throw request.httpMethod == "POST" ? ConnectionError.denied : ConnectionError.expired
        case 403: throw ConnectionError.identity
        case 502...504: throw ConnectionError.service
        default: throw ConnectionError.network
        }
        guard response.mimeType == "application/json", data.count <= 1_000_000,
              let value = try? JSONDecoder().decode(type, from: data)
        else { throw ConnectionError.invalidData }
        return value
    }

    /// Der Dienst beantwortet einen Abruf ohne Schlüssel mit HTTP 401.
    /// So kann man den Netzweg prüfen, ohne einen Einmalcode zu verbrauchen.
    static func verifyService(host: String) async throws {
        let request = try request(host: host)
        do {
            _ = try await read(Snapshot.self, request)
            throw ConnectionError.invalidData
        } catch ConnectionError.expired {
            return
        }
    }

    static func pair(_ pairing: Pairing) async throws -> Link {
        struct Auth: Decodable { let token: String }
        let host = try Pairing.address(pairing.host)
        let code = pairing.code.filter { !$0.isWhitespace }
        guard Pairing.validCode(code) else { throw ConnectionError.code }
        var request = try request(host: host, pairing: true)
        request.setValue("Pair \(code)", forHTTPHeaderField: "Authorization")
        let answer = try await read(Auth.self, request)
        guard answer.token.count == 64, answer.token.allSatisfy(\.isHexDigit) else {
            throw ConnectionError.invalidData
        }
        return Link(host: host, token: answer.token, id: UUID())
    }

    static func snapshot(link: Link, selection: Selection?, compact: Bool = false,
                         grid: GridRequest? = nil) async throws -> Snapshot {
        var request = try request(host: link.host, selection: selection, compact: compact, grid: grid)
        #if os(tvOS)
        request.setValue("tv", forHTTPHeaderField: "X-Kerzen-Device")
        #elseif os(iOS)
        let platform = await MainActor.run { UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone" }
        request.setValue(platform, forHTTPHeaderField: "X-Kerzen-Device")
        #endif
        request.setValue("Bearer \(link.token)", forHTTPHeaderField: "Authorization")
        let snapshot = try await read(Snapshot.self, request)
        return try snapshot.checked(for: selection, grid: grid)
    }
}
#endif
