import Foundation
import Testing
@testable import KerzenCore

struct DriveTests {
    private let source = UUID()
    private let time: Int64 = 12 * 3600 + 34 * 60
    private var now: Date { Date(timeIntervalSince1970: Double(time)) }

    private func row(_ name: String, _ price: String = "12.30", _ change: String = "+1.20%",
                     stale: Bool = false) -> Quote {
        Quote(id: name, name: name, price: price, change: change, stale: stale, spark: [], performance: [], open: [])
    }

    private func list(_ custom: [Group] = [], depot: Bool = true) -> Snapshot {
        let groups = [Group(title: "Depot", symbols: ["PRIVATE"])] + custom
        return Snapshot(version: 1, at: time, groups: groups, rows: [
            row("PRIVATE", "56.65", "+2.32%"), row("Alpha", "124.50"), row("Beta", "85.25", "-4.60%"),
            row("Gamma", "48.10", "verz."), row("Delta", "47.33", "0.00%"),
            row("Expired", "50.00", "+7.00%", stale: true), row("Estimate", "~49.40", "+20.00%"),
            row("Error", "...", "+8.00%"), row("Bond", "112'16.5", "-0.10%")
        ], chart: nil, note: nil, device: .init(number: 1, depot: depot))
    }

    private var selection: DriveSelection {
        DriveSelection(source: source, voice: true, widget: true, widgetID: "Beta", symbols: ["Alpha", "Beta", "Gamma", "Delta"])
    }
    private func authorize(_ options: DriveSelection, _ request: DriveRequest = .overview) throws -> DriveAuthorization {
        try .init(source: source, options: options, request: request)
    }
    private func speak(_ request: DriveRequest, _ options: DriveSelection, _ value: Snapshot) throws -> String {
        try DriveBriefing.report(request, authorization: authorize(options, request), in: value, now: now, zone: .gmt)
    }

    @Test func noPermissionBySuggestionOrOnOtherPhone() throws {
        let proposal = DriveSelection.suggestion(for: source, snapshot: list())
        #expect(proposal.symbols == ["Alpha", "Beta", "Gamma"])
        #expect(proposal.widgetID == "Alpha")
        for request: DriveRequest in [.overview, .widget, .movers, .holdings, .single("Alpha")] {
            #expect(throws: DriveProblem.disabled) { _ = try authorize(proposal, request) }
            #expect(throws: DriveProblem.disabled) {
                _ = try DriveAuthorization(source: UUID(), options: selection, request: request)
            }
        }
        let dynamic = DriveSelection.suggestion(for: source, snapshot: list([Group(title: "Auto", symbols: ["Delta"])]))
        #expect(dynamic.group == "Auto" && dynamic.widgetID == "Delta" && !dynamic.widget && !dynamic.voice)
    }

    @Test func protectedGroupNeverFallsBackWhenMissingEmptyOrAmbiguous() throws {
        var settings = selection
        settings.group = "Auto"
        let group = Group(title: "Auto", symbols: ["Beta", "Alpha", "Beta", "REMOVED", "Delta"])
        for bad in [list(), list([Group(title: "Auto", symbols: [])]), list([group, group])] {
            #expect(throws: DriveProblem.noList) { _ = try speak(.overview, settings, bad) }
        }
        #expect(settings.rows(in: list([group])).map(\.id) == ["Beta", "Alpha", "Delta"])
        settings.group = "Depot"
        #expect(!settings.valid)
        #expect(settings.rows(in: list()).isEmpty)
    }

    @Test func pairedMacAndExplicitDepotPermissionBothRequired() throws {
        var config = selection
        #expect(throws: DriveProblem.noHoldings) { _ = try speak(.holdings, config, list()) }
        config.holdings = true
        #expect(throws: DriveProblem.noHoldings) { _ = try speak(.holdings, config, list(depot: false)) }
        let spoken = try speak(.holdings, config, list())
        #expect(spoken.contains("PRIVATE") && !spoken.contains("Beta"))
        #expect(try !speak(.overview, config, list()).contains("PRIVATE"))
        #expect(throws: DriveProblem.missing) { _ = try speak(.single("PRIVATE"), config, list()) }
    }

    @Test func staleOrChangedAuthorizationInvalidatesResponse() throws {
        let access = try authorize(selection)
        try access.check(source: source, options: selection)
        var off = selection
        off.voice = false
        #expect(throws: DriveProblem.expired) { try access.check(source: source, options: off) }
        #expect(throws: DriveProblem.expired) { try access.check(source: UUID(), options: selection) }
        #expect(throws: DriveProblem.expired) { try access.check(source: nil, options: nil) }
        for offset in [-1_000.0, -61, 61, 300] {
            #expect(throws: DriveProblem.old) {
                _ = try access.resolve(.overview, in: list(), now: now.addingTimeInterval(offset))
            }
        }
    }

    @Test func widgetAndVoiceAreIndependentAndOnlyShowOneSymbol() throws {
        var config = selection
        config.voice = false
        let widget = try authorize(config, .widget)
        #expect(try widget.resolve(.widget, in: list(), now: now).map(\.id) == ["Beta"])
        #expect(throws: DriveProblem.disabled) { _ = try widget.resolve(.overview, in: list(), now: now) }
        config.widgetID = "missing"
        #expect(throws: DriveProblem.missing) {
            _ = try authorize(config, .widget).resolve(.widget, in: list(), now: now)
        }
        config = selection
        config.widget = false
        #expect(throws: DriveProblem.disabled) { _ = try authorize(config, .widget) }
        #expect(try speak(.single("Alpha"), config, list()).contains("124,50"))
    }

    @Test func reportUsesMacTimeSelectedOrderAndNoMadeUpCurrency() throws {
        let message = try speak(.overview, selection, list().compactList())
        #expect(message == "Abruf um 12 Uhr 34. Alpha bei 124,50, plus 1,2 Prozent. Beta bei 85,25, minus 4,6 Prozent. Gamma, verzögert bei 48,10.")
        var config = selection
        config.count = 1
        config.aliases = ["Alpha": "Meine Aktie"]
        config.detail = .prices
        #expect(try speak(.overview, config, list()) == "Abruf um 12 Uhr 34. Meine Aktie bei 124,50.")
        config.detail = .changes
        #expect(try speak(.single("Delta"), config, list()) == "Abruf um 12 Uhr 34. Delta, unverändert.")
    }

    @Test func changesOnlyDoesNotReadPricesOrImplyMissingChangeIsZero() {
        for data in [row("X", "124.00", "verz."), row("X", "~124.00"), row("X", "124.00", "—")] {
            let text = DriveQuote(data).sentence(alias: nil, detail: .changes)
            #expect(!text.contains("124") && !text.contains("unverändert") && !text.contains("ohne Tagesänderung"))
        }
        #expect(DriveQuote(row("X", "123", "0.00%")).sentence(alias: nil, detail: .changes) == "X, unverändert.")
    }

    @Test func chooseSampleAccordingToAvailableTitles() {
        #expect(DriveRequest.samples(rows: 0, depot: true) == [.holdings])
        #expect(DriveRequest.samples(rows: 0, depot: false).isEmpty)
        #expect(DriveRequest.samples(rows: 1, depot: true) == [.overview, .holdings])
        #expect(DriveRequest.samples(rows: 3, depot: false) == [.overview, .movers])
    }

    @Test func ranksOnlyValidFreshPercentages() throws {
        var config = selection
        config.symbols += ["Expired", "Estimate", "Error", "Bond"]
        let ranks = try authorize(config).resolve(.movers, in: list(), now: now)
        #expect(ranks.map(\.id) == ["Beta", "Alpha", "Bond"])
        config.symbols = ["Expired", "Estimate", "Gamma", "Error"]
        #expect(throws: DriveProblem.noChanges) { _ = try speak(.movers, config, list()) }
    }

    @Test func specialPricesAndFeedStates() {
        let delayed = DriveQuote(row("Alpha", "100.00", "verz."))
        #expect(delayed.status == .delayed && delayed.percent == nil)
        #expect(DriveQuote(row("Test", "~12.20")).status == .estimated)
        let stale = DriveQuote(row("Test", "55.40", stale: true))
        #expect(stale.status == .stale && stale.price == nil)
        let fixed = DriveQuote(row("Test", "1.08455", "-0.75"))
        #expect(fixed.price == "1,08455" && fixed.delta == nil)
        #expect(DriveQuote(row("Test", "-1.0", "0.00%")).delta == "0,00%")
        let bond = DriveQuote(row("Test", "112'16.5"))
        #expect(bond.sentence(alias: nil, detail: .prices).contains("112 und 16,5 Zweiunddreißigstel"))
        for bad in ["...", "NaN", "Fehler", "unbekannt", "1'32", "1,000.00", ""] {
            let item = DriveQuote(row("Test", bad))
            #expect(item.price == nil && item.percent == nil)
        }
    }

    @Test func cardAgesAndExpiresEvenWithoutFurtherNetworkRequests() {
        let quote = DriveQuote(row("Alpha"))
        let sequence = DriveCard.timeline(quote: quote, fetched: now, now: now)
        #expect(sequence.map(\.0) == [now, now.addingTimeInterval(300), now.addingTimeInterval(1800)])
        #expect(sequence.map(\.1) == [.quote(quote, now, aged: false), .quote(quote, now, aged: true), .unavailable(.old)])
        let expired = DriveCard.timeline(quote: quote, fetched: now, now: now.addingTimeInterval(1800))
        #expect(expired.map(\.1) == [.unavailable(.old)])
    }

    private func seen(_ date: Date) -> DriveMemory.Seen { .init(quote: DriveQuote(row("Beta", "85.25")), date: date) }

    @Test func unreachableMacKeepsLastQuoteForThirtyMinutes() throws {
        let access = try authorize(selection, .widget)
        let good = DriveOutcome(seen(now), access: access, now: now)
        #expect(good.memory == DriveMemory(access, seen: seen(now)))
        #expect(good.next == now.addingTimeInterval(900))
        let end = now.addingTimeInterval(1800)
        var memory = good.memory
        for (minute, wait) in [(15.0, 5.0), (20, 15)] {
            let at = now.addingTimeInterval(minute * 60)
            let miss = DriveOutcome(.offline, access: access, known: memory, now: at)
            #expect(miss.entries.map(\.0) == [at, end])
            #expect(miss.entries.map(\.1) == [.quote(seen(now).quote, now, aged: true), .unavailable(.offline)])
            #expect(miss.next == at.addingTimeInterval(wait * 60))
            #expect(miss.memory == DriveMemory(access, seen: seen(now), failing: now.addingTimeInterval(900)))
            memory = miss.memory
        }
        let over = DriveOutcome(.offline, access: access, known: memory, now: end)
        #expect(over.entries.map(\.1) == [.unavailable(.offline)])
        #expect(over.memory?.seen == nil && over.memory?.failing == now.addingTimeInterval(900))
        // Auch gleich nach dem Abruf ist ein nicht prüfbarer Kurs gekennzeichnet.
        #expect(DriveCard.offline(quote: seen(now).quote, fetched: now, now: now).first?.1
            == .quote(seen(now).quote, now, aged: true))
        #expect(DriveOutcome(seen(end), access: access, now: end).memory?.failing == nil)
    }

    @Test func everyOtherAnswerRemovesTheLastQuoteAtOnce() throws {
        let access = try authorize(selection, .widget)
        let known = DriveMemory(access, seen: seen(now))
        for problem: DriveProblem in [.missing, .pending, .expired, .old, .storage, .noHoldings, .unreadable] {
            let outcome = DriveOutcome(problem, access: access, known: known, now: now)
            #expect(outcome.entries.map(\.1) == [.unavailable(problem)])
            #expect(outcome.memory?.seen == nil && outcome.next != nil && outcome.memory?.refused == now)
        }
        for problem: DriveProblem in [.disabled, .notPaired] {
            let outcome = DriveOutcome(problem, access: nil, known: known, now: now)
            #expect(outcome.entries.map(\.1) == [.setup])
            #expect(outcome.memory == nil && outcome.next == nil)
        }
        var other = selection
        other.widgetID = "Alpha"
        let moved = DriveSelection(source: UUID(), widget: true, widgetID: "Beta")
        for access in [try authorize(other, .widget),
                       try DriveAuthorization(source: moved.source, options: moved, request: .widget)] {
            let outcome = DriveOutcome(.offline, access: access, known: known, now: now)
            #expect(outcome.entries.map(\.1) == [.unavailable(.offline)])
            #expect(outcome.memory == DriveMemory(access, seen: nil, failing: now))
        }
    }

    @Test func storedQuoteContainsOnlyTheChosenTitle() throws {
        let access = try authorize(selection, .widget)
        let memory = DriveMemory(access, seen: seen(now), failing: now)
        let data = try JSONEncoder().encode(memory)
        #expect(try JSONDecoder().decode(DriveMemory.self, from: data) == memory)
        let fields = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(Set(fields.keys) == ["source", "symbol", "seen", "failing"])
        let text = String(decoding: data, as: UTF8.self)
        for hidden in ["Alpha", "Gamma", "PRIVATE", "depot", "token", "host"] { #expect(!text.contains(hidden)) }
    }

    @Test func leavingTheAppHandsOverOnlyFreshAndNewQuotes() throws {
        let access = try authorize(selection, .widget)
        func hand(_ known: DriveMemory?, after seconds: Double = 5) -> DriveMemory? {
            DriveMemory.handover(list(), access: access, known: known, now: now.addingTimeInterval(seconds))
        }
        let fresh = hand(nil)
        #expect(fresh?.seen == .init(quote: DriveQuote(row("Beta", "85.25", "-4.60%")), date: now))
        #expect(hand(fresh) == nil)
        #expect(hand(DriveMemory(access, seen: seen(now.addingTimeInterval(-59)))) == nil)
        #expect(hand(DriveMemory(access, seen: seen(now.addingTimeInterval(-60)))) == fresh)
        #expect(hand(DriveMemory(access, seen: seen(now), failing: now)) == fresh)
        #expect(hand(nil, after: 61) == nil)
        // Entzogen und danach offline: Der Stand von davor kommt nicht zurück.
        let refused = DriveOutcome(.expired, access: access, known: fresh, now: now).memory
        let later = DriveOutcome(.offline, access: access, known: refused, now: now.addingTimeInterval(3)).memory
        #expect(hand(refused) == nil && hand(later) == nil)
        #expect(hand(DriveMemory(access, seen: nil, failing: now, refused: now.addingTimeInterval(-1))) == fresh)
        #expect(DriveProblem(ConnectionError.invalidData) == .unreadable && DriveProblem(ConnectionError.service) == .offline)
        var other = selection
        other.widgetID = "REMOVED"
        #expect(DriveMemory.handover(list(), access: try authorize(other, .widget), known: nil, now: now) == nil)
    }

    @Test func missingTitleWaitsForPositionsAfterMacRestart() throws {
        var config = selection
        config.widgetID = "REMOVED"
        let access = try authorize(config, .widget)
        var value = list()
        for (pending, problem): (Bool?, DriveProblem) in [(nil, .missing), (false, .missing), (true, .pending)] {
            value.device?.depotPending = pending
            #expect(throws: problem) { _ = try access.resolve(.widget, in: value, now: now) }
        }
        #expect(try authorize(selection, .widget).resolve(.widget, in: value, now: now).map(\.id) == ["Beta"])
        let old = try JSONDecoder().decode(DeviceInfo.self, from: Data(#"{"number":1,"depot":true}"#.utf8))
        #expect(old.depotPending == nil)
    }

    private func newYork(_ text: String) throws -> Date {
        var style = Date.ISO8601FormatStyle(timeZone: try #require(TimeZone(identifier: "America/New_York")))
        style = style.year().month().day().time(includingFractionalSeconds: false)
        return try style.parse(text)
    }

    @Test func widgetRhythmFollowsFuturesHoursInNewYork() throws {
        // 9. Januar und 10. Juli 2026 sind Freitage, vor und nach der Zeitumstellung.
        for (text, minutes) in [
            ("2026-01-08T03:59:59", 30), ("2026-01-08T04:00:00", 15), ("2026-01-08T15:59:59", 15),
            ("2026-01-08T16:00:00", 30), ("2026-01-08T17:00:00", 60), ("2026-01-08T18:00:00", 30),
            ("2026-01-09T16:59:59", 30), ("2026-01-09T17:00:00", 60), ("2026-01-09T18:00:00", 60),
            ("2026-01-10T12:00:00", 60), ("2026-01-11T17:59:59", 60), ("2026-01-11T18:00:00", 30),
            ("2026-07-10T04:00:00", 15), ("2026-07-10T17:00:00", 60), ("2026-07-12T18:00:00", 30)
        ] {
            #expect(DriveRhythm.pause(at: try newYork(text)) == Double(minutes * 60), "\(text)")
        }
    }

    @Test func widgetStaysWithinTheDailyBudget() throws {
        let start = try newYork("2026-01-05T00:00:00")
        for offset in stride(from: 0.0, to: 3600, by: 300) {
            var visits = [Int](repeating: 0, count: 7)
            var at = start.addingTimeInterval(offset)
            while at < start.addingTimeInterval(7 * 86_400) {
                visits[Int(at.timeIntervalSince(start) / 86_400)] += 1
                at.addTimeInterval(DriveRhythm.pause(at: at))
            }
            #expect(visits.max() ?? 0 <= 72, "\(visits)")
        }
        var waits = [Double]()
        var down = 0.0
        for _ in 0..<6 {
            waits.append(DriveRhythm.retry(failingFor: down) / 60)
            down += waits.last! * 60
        }
        #expect(waits == [5, 15, 30, 60, 60, 60])
        #expect(DriveRhythm.retry(failingFor: 20) == 300)
    }

    @Test func closedMarketKeepsTheQuoteUntilTheNextPlannedRequest() throws {
        let access = try authorize(selection, .widget)
        let saturday = try newYork("2026-01-10T12:00:00")
        let outcome = DriveOutcome(seen(saturday), access: access, now: saturday)
        #expect(outcome.next == saturday.addingTimeInterval(3600))
        #expect(outcome.entries.map(\.0) == [0, 300, 3600].map(saturday.addingTimeInterval))
        let open = DriveOutcome(seen(now), access: access, now: now)
        #expect(open.entries.last?.0 == now.addingTimeInterval(1800))
    }

    @Test func shortcutIDsNeverCrossPairingsOrSplitFormulas() {
        let id = source.uuidString + "/A/B"
        #expect(DriveSearch.symbol(in: id, source: source) == "A/B")
        #expect(DriveSearch.symbol(in: id, source: UUID()) == nil)
        #expect(DriveSearch.symbol(in: source.uuidString + "/", source: source) == nil)
        #expect(DriveSearch.symbol(in: id + String(repeating: "x", count: 126), source: source) == nil)
        #expect(DriveSearch.symbol(in: "BETA", source: source) == nil)
    }

    @Test func aliasAtWordBoundaryCanBeSaved() {
        let letters = String(repeating: "a", count: 31)
        let value = DriveSelection.alias(letters + " Rest")
        #expect(value == letters)
        #expect(DriveSelection.alias(value) == value)
        var config = selection
        config.aliases = ["Alpha": value]
        #expect(config.valid)
    }

    @Test func aliasesSearchAndSettingsBounds() throws {
        #expect(DriveSearch.key("S. P. Y.") == DriveSearch.key("spy"))
        #expect(DriveSearch.matches("gold", name: "GLD", alias: "Gold", exact: true))
        #expect(!DriveSearch.matches("go", name: "GOOGL", alias: nil, exact: true))
        #expect(DriveSelection.alias("  Test\n Name  ") == "Test Name")
        var copy = try JSONDecoder().decode(DriveSelection.self, from: JSONEncoder().encode(selection))
        #expect(copy == selection && copy.valid)
        copy.count = 7
        #expect(!copy.valid)
    }
}
