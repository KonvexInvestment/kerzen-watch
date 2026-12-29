import Foundation

/// Vom Rust-Integrationstest per stdin aufgerufen. Keine Zugangsdaten in
/// Prozessargumenten, Schlüsselbund, Cache oder Testprotokoll.
@main
struct Smoke {
    static func main() async {
        guard let host = readLine(), let code = readLine() else { exit(2) }
        do {
            let pairing = Pairing(host: host, code: code)
            let link = try await MacClient.pair(pairing)
            print("HTTPS und Tailscale-Identität bestätigt, Gerät gekoppelt.")
            do {
                _ = try await MacClient.pair(pairing)
                print("Einmalcode war wiederverwendbar.")
                exit(3)
            } catch ConnectionError.denied {}
            let selection = Selection(symbol: "ALFA", interval: .five)
            let snapshot = try await MacClient.snapshot(link: link, selection: selection)
            let compact = try await MacClient.snapshot(link: link, selection: selection, compact: true)
            let page = GridRequest(symbols: snapshot.rows.prefix(16).map(\.id), interval: .fifteen)
            let tiles = try await MacClient.snapshot(link: link, selection: nil, grid: page)
            guard tiles.grid?.count == 16, tiles.grid?.allSatisfy({ $0.bars.count == 56 }) == true,
                  snapshot.rows.count == 20, snapshot.chart?.bars.count == 360,
                  snapshot.chart?.status == "Testdaten", compact.chart?.bars.count == 56 else {
                print("Unerwartete Antwort.")
                exit(4)
            }
            print("Einmalcode verbraucht. Watchlist, 360 Kerzen, 16 TV-Charts und 56 Watch-Kerzen empfangen.")
        } catch let error as ConnectionError {
            print(error.localizedDescription)
            exit(5)
        } catch {
            print("Transportfehler", (error as NSError).code)
            exit(6)
        }
    }
}
