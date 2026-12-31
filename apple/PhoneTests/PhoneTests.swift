import XCTest
#if canImport(AppIntentsTesting)
import AppIntentsTesting
#endif

/// Ausschließlich mit dem lokalen Rust-Simulatorserver und Testdaten starten.
@MainActor
final class PhoneTests: XCTestCase {
    private let app = XCUIApplication()
    private let device = XCUIDevice.shared
    private var iPad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    private func start() throws {
        #if targetEnvironment(simulator)
        guard let code = ProcessInfo.processInfo.environment["KW_SIMULATOR_CODE"],
              code.count == 8, code.allSatisfy(\.isNumber) else {
            throw XCTSkip("Für diesen Test den lokalen Simulator-Testserver starten.")
        }
        continueAfterFailure = false
        device.orientation = .portrait
        app.launchArguments = ["-LocalMacTest", "-SilentDriveTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()

        let host = app.textFields["pair.host"]
        if host.waitForExistence(timeout: 4) {
            capture("Pairing")
            host.tap()
            host.typeText("simulator.test.ts.net")
            let field = app.textFields["pair.code"]
            field.tap()
            field.typeText(code)
            button("pair.submit").tap()
        }
        _ = button("watchlist.ALFA")
        #else
        throw XCTSkip("Nur im Simulator.")
        #endif
    }

    private func button(_ name: String) -> XCUIElement {
        let item = app.buttons[name].firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 8), name)
        return item
    }
    /// Listen legen ihre Zeilen erst beim Blättern an.
    private func reach(_ name: String) -> XCUIElement {
        let item = app.descendants(matching: .any)[name].firstMatch
        // In kleinen Schritten ohne Schwung: Im niedrigen Blatt des iPads
        // liefe ein Wischen über die gesuchte Zeile hinweg.
        let middle = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        for _ in 0..<12 where !(item.exists && item.isHittable) {
            middle.press(forDuration: 0.05, thenDragTo: middle.withOffset(CGVector(dx: 0, dy: -200)),
                         withVelocity: .default, thenHoldForDuration: 0.1)
        }
        XCTAssertTrue(item.waitForExistence(timeout: 8), name)
        return item
    }
    private func tab(_ name: String) {
        if iPad { app.segmentedControls.buttons[name].firstMatch.tap() }
        else { app.tabBars.buttons[name].firstMatch.tap() }
    }

    /// Stellt den Testserver um. Er liest seine Betriebsart aus der
    /// Markierungsdatei, denn die Schnittstelle nimmt keine Änderungen an.
    private func serve(_ mode: String) throws {
        guard let path = ProcessInfo.processInfo.environment["KW_SIMULATOR_FLAG"] else {
            throw XCTSkip("Dafür die Markierungsdatei des Testservers angeben.")
        }
        try mode.write(toFile: path, atomically: true, encoding: .utf8)
        // Auch nach einem Fehlschlag, sonst liefe der nächste Test darin weiter.
        addTeardownBlock { try? "".write(toFile: path, atomically: true, encoding: .utf8) }
    }

    private func capture(_ name: String) {
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_SHOTS"] == "1" else { return }
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = (iPad ? "pad" : "phone") + name + "7"
        image.lifetime = .keepAlways
        add(image)
    }

    private func verifyTiles(_ count: Int, interval: String = "5m") {
        let tiles = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'wall.tile.'"))
        let ready = tiles.matching(NSPredicate(format: "value == %@", "\(interval), 56 Kerzen"))
        if !ready.element(boundBy: count - 1).waitForExistence(timeout: 10) {
            capture("GridError")
            XCTFail("Nur \(ready.count) von \(count) Kacheln zeigen \(interval)-Kerzen.")
        }
        XCTAssertEqual(tiles.count, count)
    }

    /// SwiftUI meldet die gesamte Formularzeile als Switch. Direkt den
    /// eigentlichen Schalter darin antippen, auch bei anderer Fensterbreite.
    private func setDriveSwitch(_ id: String, on: Bool) {
        let row = app.switches[id].firstMatch
        if !row.exists || !row.isHittable { app.swipeUp() }
        XCTAssertTrue(row.waitForExistence(timeout: 8), id)
        let mark = on ? "1" : "0"
        guard row.value as? String != mark else { return }
        let control = row.switches.firstMatch
        XCTAssertTrue(row.isEnabled, id)
        if control.exists { control.tap() }
        else { row.tap() }
        if id == "drive.holdings" && on {
            button("Depotansage erlauben").tap()
        }
        let expected = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", mark), object: row)
        if XCTWaiter.wait(for: [expected], timeout: 6) != .completed {
            capture("DriveSwitchError")
            XCTFail("Schalter änderte seinen Zustand nicht: " + id)
        }
    }

    func testCarPlay() throws {
        try start()
        let hasDepot = app.buttons["scope.Depot"].exists
        let settings = button("board.settings")
        settings.tap()
        button("settings.drive").tap()

        let title = app.navigationBars["Siri & CarPlay"]
        XCTAssertTrue(title.waitForExistence(timeout: 4))
        capture("DriveStart")
        setDriveSwitch("drive.voice", on: true)
        button("drive.list").tap()
        let betaRemove = app.buttons["drive.remove.BETA"].firstMatch
        XCTAssertTrue(betaRemove.waitForExistence(timeout: 4))
        let beta = reach("drive.item.BETA")
        beta.tap()
        XCTAssertTrue(betaRemove.waitForNonExistence(timeout: 4))
        beta.tap()
        XCTAssertTrue(betaRemove.waitForExistence(timeout: 4))
        capture("DriveList")
        app.navigationBars.buttons.firstMatch.tap()
        button("drive.listen").tap()
        let answer = app.staticTexts["drive.answer"].firstMatch
        if !answer.waitForExistence(timeout: 6) { capture("DriveError"); XCTFail("Text der Sprachprobe fehlt.") }
        XCTAssertTrue(answer.label.contains("Abruf"), answer.label)
        if hasDepot {
            XCTAssertFalse(answer.label.contains("ALFA"))
            XCTAssertFalse(answer.label.contains("GAMMA"))
        }
        capture("DriveSpeech")
        app.segmentedControls.buttons["Bewegung"].firstMatch.tap()
        button("drive.listen").tap()
        XCTAssertTrue(answer.waitForExistence(timeout: 6))
        XCTAssertTrue(answer.label.contains("Bewegungen"), answer.label)
        reach("drive.widgetPicker").tap()
        button("drive.pick.DELTA").tap()
        setDriveSwitch("drive.widget", on: true)
        XCTAssertTrue(reach("drive.refresh").exists)
        capture("DriveWidget")
        app.terminate()
        app.launchArguments += ["-OpenDriveSettings"]
        app.launch()
        XCTAssertTrue(title.waitForExistence(timeout: 8))
        XCTAssertTrue(app.switches["drive.voice"].firstMatch.waitForExistence(timeout: 6))
        capture("DriveActive")
        for id in ["drive.voice", "drive.widget"] {
            _ = reach(id)
            XCTAssertEqual(app.switches[id].firstMatch.value as? String, "1")
        }
        _ = reach("drive.widgetPicker")
        let choice = button("drive.widgetPicker")
        XCTAssertTrue([choice.label, choice.value as? String ?? ""].joined().contains("DELTA"))
        button("drive.done").tap()
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
    }

    /// Echte App-Intents-Ausführung über die Systemgrenze, ohne Mikrofon.
    /// Der Test erzeugt und verändert ausschließlich Simulator-Freigaben.
    func testSpokenIntents() async throws {
        #if canImport(AppIntentsTesting) && targetEnvironment(simulator)
        guard #available(iOS 27, *) else { throw XCTSkip("App Intents Testing erfordert iOS 27.") }
        try start()
        let id = try XCTUnwrap(Bundle(for: PhoneTests.self).bundleIdentifier?.components(separatedBy: ".phone.tests").first)
        let definitions = IntentDefinitions(bundleIdentifier: id)
        func ask(_ name: String) async throws -> String {
            let response = try await definitions.intents[name].makeIntent().run()
            return try response.value
        }
        let depot = app.buttons["scope.Depot"].exists
        button("board.settings").tap()
        button("settings.drive").tap()

        setDriveSwitch("drive.voice", on: false)
        let off = try await ask("ReadCourses")
        XCTAssertTrue(off.contains("ausgeschaltet"), off)
        setDriveSwitch("drive.voice", on: true)
        let result = try await ask("ReadCourses")
        XCTAssertTrue(result.contains("Abruf"), result)
        let moves = try await ask("ReadMovers")
        XCTAssertTrue(moves.contains("Bewegungen"), moves)
        let entities = definitions.entities["DriveInstrument"]
        let single = try await entities.entities(matching: "B E T A")
        let title = try XCTUnwrap(single.first)
        let one = try await definitions.intents["ReadCourse"].makeIntent(instrument: title).run()
        let line: String = try one.value
        XCTAssertTrue(line.contains("BETA") && !line.contains("DELTA"), line)
        let savedID = title.identifier.instanceIdentifier
        setDriveSwitch("drive.voice", on: false)
        let hidden = try await entities.entities(matching: "BETA")
        XCTAssertTrue(hidden.isEmpty)
        let existing = try await entities.entities(identifiers: [savedID])
        let reference = try XCTUnwrap(existing.first)
        let disabled = try await definitions.intents["ReadCourse"].makeIntent(instrument: reference).run()
        let unavailable: String = try disabled.value
        XCTAssertTrue(unavailable.contains("ausgeschaltet") && !unavailable.contains("BETA"), unavailable)
        setDriveSwitch("drive.voice", on: true)
        let denied = try await ask("ReadHoldings")
        XCTAssertTrue(denied.contains("nicht freigegeben"), denied)
        if depot {
            XCTAssertFalse(result.contains("ALFA") || result.contains("GAMMA"))
            let hidden = try await entities.entities(matching: "ALFA")
            XCTAssertTrue(hidden.isEmpty)
            button("drive.announcement").tap()
            setDriveSwitch("drive.holdings", on: true)
            capture("DriveAnnouncement")
            let allowed = try await ask("ReadHoldings")
            XCTAssertTrue(allowed.contains("ALFA") && allowed.contains("GAMMA") && !allowed.contains("BETA"), allowed)
            setDriveSwitch("drive.holdings", on: false)
            let after = try await ask("ReadHoldings")
            XCTAssertTrue(after.contains("nicht freigegeben"))
        }
        #else
        throw XCTSkip("App Intents Testing benötigt den Simulator und Xcode 27.")
        #endif
    }

    /// Die Testkopplung bleibt erhalten, die App selbst muss nicht geöffnet
    /// sein. Änderungen an der Sprachwahl gelten auch für Kurzbefehle.
    func testSpokenNames() async throws {
        #if canImport(AppIntentsTesting) && targetEnvironment(simulator)
        guard #available(iOS 27, *) else { throw XCTSkip("App Intents Testing erfordert iOS 27.") }
        try start()
        let id = try XCTUnwrap(Bundle(for: PhoneTests.self).bundleIdentifier?.components(separatedBy: ".phone.tests").first)
        let definitions = IntentDefinitions(bundleIdentifier: id)
        button("board.settings").tap()
        button("settings.drive").tap()
        setDriveSwitch("drive.voice", on: true)
        button("drive.announcement").tap()
        button("drive.aliases").tap()
        button("drive.alias.BETA").tap()
        let field = app.alerts.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        if field.value as? String != "Abendstern" {
            field.tap()
            field.typeText("Abendstern")
        }
        app.alerts.buttons["Speichern"].tap()
        XCTAssertTrue(app.alerts.firstMatch.waitForNonExistence(timeout: 5))
        capture("DriveAlias")
        let entities = definitions.entities["DriveInstrument"]
        let single = try await entities.entities(matching: "Abend Stern")
        let title = try XCTUnwrap(single.first)
        let one = try await definitions.intents["ReadCourse"].makeIntent(instrument: title).run()
        let spoken: String = try one.value
        XCTAssertTrue(spoken.contains("Abendstern") && !spoken.contains("BETA"), spoken)
        button("drive.alias.BETA").tap()
        app.alerts.buttons["Standard"].tap()
        XCTAssertTrue(app.alerts.firstMatch.waitForNonExistence(timeout: 5))
        let restored = try await entities.entities(matching: "Abendstern")
        XCTAssertTrue(restored.isEmpty)
        #if KW_WIDGET_TEST
        // Nach Prozessende übergibt das System keine Debug-Startargumente.
        app.terminate()
        let result = try await definitions.intents["ReadCourses"].makeIntent().run()
        let message: String = try result.value
        XCTAssertTrue(message.contains("Abruf"), message)
        XCTAssertNotEqual(app.state, .runningForeground)
        #endif
        #else
        throw XCTSkip("App Intents Testing benötigt den Simulator und Xcode 27.")
        #endif
    }

    /// Erfordert eine zuvor freigegebene Simulatoransage, den lokalen
    /// Testserver vorher anhalten. Die alte Watchlist darf erhalten bleiben.
    func testSpeechOffline() async throws {
        #if canImport(AppIntentsTesting) && targetEnvironment(simulator)
        guard #available(iOS 27, *),
              ProcessInfo.processInfo.environment["KW_SIMULATOR_OFFLINE"] == "1" else {
            throw XCTSkip("Nur mit iOS 27 nach dem Abschalten des Testservers.")
        }
        continueAfterFailure = false
        app.launchArguments = ["-LocalMacTest", "-OpenDriveSettings", "-SilentDriveTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()
        button("drive.listen").tap()
        let response = app.staticTexts["drive.answer"].firstMatch
        XCTAssertTrue(response.waitForExistence(timeout: 15))
        XCTAssertEqual(response.label, "Ich kann gerade keine Kurse vom Mac abrufen.")
        capture("DriveOffline")
        let id = try XCTUnwrap(Bundle(for: PhoneTests.self).bundleIdentifier?.components(separatedBy: ".phone.tests").first)
        let definitions = IntentDefinitions(bundleIdentifier: id)
        let entities = definitions.entities["DriveInstrument"]
        let titles = try await entities.entities(matching: "B E T A")
        let title = try XCTUnwrap(titles.first)
        let stored = try await entities.entities(identifiers: [title.identifier.instanceIdentifier])
        let saved = try XCTUnwrap(stored.first)
        let one = try await definitions.intents["ReadCourse"].makeIntent(instrument: saved).run()
        let refusal: String = try one.value
        XCTAssertEqual(refusal, response.label)
        for action in ["ReadCourses", "ReadMovers"] {
            let result = try await definitions.intents[action].makeIntent().run()
            let line: String = try result.value
            XCTAssertEqual(line, response.label)
        }
        #else
        throw XCTSkip("App Intents Testing benötigt den Simulator und Xcode 27.")
        #endif
    }

    /// Erfordert das bereits auf dem Simulator-Home-Bildschirm platzierte
    /// kleine Kurswidget mit eingeschalteter Freigabe und Testkopplung.
    func testWidgetReload() throws {
        #if targetEnvironment(simulator)
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_WIDGET"] == "1" else {
            throw XCTSkip("Nur im vorbereiteten Widget-Simulator.")
        }
        continueAfterFailure = false
        app.launchArguments = ["-LocalMacTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()
        _ = button("board.settings")
        let widget = try widgetOnHome()
        capture("WidgetBefore")
        widget.coordinate(withNormalizedOffset: .init(dx: 0.79, dy: 0.20)).tap()
        XCTAssertFalse(app.wait(for: .runningForeground, timeout: 5))
        capture("WidgetAfter")
        #else
        throw XCTSkip("Nur im Simulator.")
        #endif
    }

    #if targetEnvironment(simulator)
    private func widgetOnHome() throws -> XCUIElement {
        XCUIDevice.shared.press(.home)
        let system = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        XCTAssertTrue(system.wait(for: .runningForeground, timeout: 5))
        let matches = system.descendants(matching: .any).matching(
            NSPredicate(format: "label == %@ OR identifier == %@", "kerzen-watch", "kerzen-watch")
        )
        func tile() -> XCUIElement? {
            matches.allElementsBoundByIndex.first { $0.frame.width > 110 && $0.isHittable }
        }
        if tile() == nil { system.swipeLeft() }
        return try XCTUnwrap(tile())
    }
    #endif

    func testWidgetOpensSettings() throws {
        #if targetEnvironment(simulator)
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_WIDGET"] == "1" else {
            throw XCTSkip("Nur im vorbereiteten Widget-Simulator.")
        }
        try start()
        func openSettings() throws {
            let item = try widgetOnHome()
            item.coordinate(withNormalizedOffset: .init(dx: 0.41, dy: 0.55)).tap()
            XCTAssertTrue(app.wait(for: .runningForeground, timeout: 8))
            let done = app.buttons["drive.done"].firstMatch
            if !done.waitForExistence(timeout: 7) {
                capture("DriveWidgetLinkError")
                XCTFail("Das Widget hat die Siri-Einstellungen nicht geöffnet.")
            }
            done.tap()
            XCTAssertTrue(done.waitForNonExistence(timeout: 5))
        }
        try openSettings()
        button("watchlist.ALFA").tap()
        button("chart.expand").tap()
        _ = button("chart.close")
        try openSettings()
        button("chart.close").tap()
        if !iPad { app.navigationBars.buttons.firstMatch.tap() }
        button("watchlist.grid").tap()
        _ = button("wall.close")
        try openSettings()
        button("wall.close").tap()
        _ = button("board.settings")
        #else
        throw XCTSkip("Nur im Simulator.")
        #endif
    }

    func testAppearanceAndConnection() throws {
        try start()
        let settings = button("board.settings")
        settings.tap()
        let awake = app.switches["settings.awake"].firstMatch
        XCTAssertTrue(awake.waitForExistence(timeout: 5))
        XCTAssertTrue(awake.label.contains("Akku"))
        XCTAssertEqual(awake.value as? String, "0")
        capture("Settings")
        button("settings.chart").tap()
        XCTAssertTrue(app.switches["chart.rsi14"].firstMatch.waitForExistence(timeout: 5))
        capture("SettingsChart")
        app.navigationBars.buttons.firstMatch.tap()
        let appearance = app.descendants(matching: .any)["settings.appearance"].firstMatch
        XCTAssertTrue(appearance.waitForExistence(timeout: 5))
        appearance.tap()
        button("Hell").tap()
        capture("SettingsLight")
        // Auf dem iPad liegt die Verbindung unter dem sichtbaren Teil des Blatts.
        let info = reach("settings.device")
        XCTAssertTrue(info.label.contains("Gerät"))
        XCTAssertTrue(info.label.contains("Depot"))
        button("settings.refresh").tap()
        button("settings.done").tap()
        XCTAssertTrue(app.buttons["settings.done"].waitForNonExistence(timeout: 5))
        capture("Light")
        button("watchlist.ALFA").tap()
        button("chart.expand").tap()
        let close = button("chart.close")
        capture("LightFull")
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 4))
        if !iPad { app.navigationBars.buttons.firstMatch.tap() }
        settings.tap()
        XCTAssertTrue(appearance.waitForExistence(timeout: 5))
        appearance.tap()
        button("Schwarz").tap()
        button("settings.done").tap()
        XCTAssertTrue(settings.waitForExistence(timeout: 4))
    }

    /// Auf demselben Simulator nach testPersonalWorkspace, mit
    /// beendetem lokalem Testserver. Keine Systemnetzwerke umschalten.
    func testCachedChartsWhenMacUnavailable() throws {
        #if targetEnvironment(simulator)
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_OFFLINE"] == "1" else {
            throw XCTSkip("Nur nach dem separaten Abschalten des Testservers.")
        }
        continueAfterFailure = false
        device.orientation = .portrait
        app.launchArguments = ["-LocalMacTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()
        _ = button("watchlist.ALFA")
        tab("Charts")
        button("history.ALFA.15m").tap()
        XCTAssertTrue(button("interval.15m").isSelected)
        XCTAssertTrue(app.descendants(matching: .any)["chart.surface"].firstMatch.waitForExistence(timeout: 5))
        let offline = button("connection.details")
        XCTAssertTrue(offline.label.contains("Stand"), offline.label)
        capture("Offline")
        offline.tap()
        let alert = app.alerts.firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 4))
        XCTAssertTrue(alert.staticTexts["Keine Verbindung zum Mac"].exists)
        alert.buttons["Schließen"].tap()
        XCTAssertTrue(alert.waitForNonExistence(timeout: 5))
        #else
        throw XCTSkip("Nur im Simulator.")
        #endif
    }

    func testChartWall() throws {
        try start()
        let opener = button("watchlist.grid")
        capture("List")
        opener.tap()
        let capacity = iPad ? 9 : 4
        verifyTiles(capacity)
        capture("Grid")
        if iPad {
            button("wall.size").tap()
            button("4×4").tap()
            verifyTiles(16)
            capture("Sixteen")
        } else {
            device.orientation = .landscapeLeft
            verifyTiles(4)
            capture("Landscape")
            device.orientation = .portrait
        }
        button("wall.next").tap()
        verifyTiles(4)
        XCTAssertFalse(app.buttons["wall.tile.ALFA"].exists)
        button("wall.previous").tap()
        button("wall.interval").tap()
        button("15m").tap()
        verifyTiles(iPad ? 16 : 4, interval: "15m")
        button("wall.tile.ALFA").tap()
        XCTAssertTrue(button("interval.15m").isSelected)
        XCTAssertTrue(button("chart.next").isEnabled)
        button("chart.next").tap()
        XCTAssertTrue(button("interval.15m").isSelected)
        XCTAssertTrue(button("chart.previous").isEnabled)
        button("chart.previous").tap()
        capture("Chart")
        app.navigationBars.buttons.firstMatch.tap()
        verifyTiles(iPad ? 16 : 4, interval: "15m")
        button("wall.scope").tap()
        button("Weitere").tap()
        verifyTiles(4, interval: "15m")
        XCTAssertTrue(button("wall.tile.TAU").exists)
        XCTAssertFalse(button("wall.next").isEnabled)
        button("wall.interval").tap()
        let onlyMenu = app.buttons.matching(NSPredicate(format: "label == '5m' AND NOT identifier BEGINSWITH 'interval.'")).firstMatch
        XCTAssertTrue(onlyMenu.waitForExistence(timeout: 5))
        onlyMenu.tap()
        verifyTiles(4)
        if iPad {
            button("wall.size").tap()
            button("3×3").tap()
        }
        button("wall.close").tap()
        XCTAssertTrue(opener.waitForExistence(timeout: 4))
    }

    /// Der Mac startet neu, während die TWS noch aus ist. `OMIKRON` steht nur
    /// im Depot, das dieses Gerät als erstes gekoppeltes sehen darf.
    func testDepotWaitsAfterMacRestart() throws {
        try serve("depot")
        try start()
        button("scope.Depot").tap()
        button("watchlist.OMIKRON").tap()
        button("interval.15m").tap()
        let surface = app.descendants(matching: .any)["chart.surface"].firstMatch
        XCTAssertTrue(surface.waitForExistence(timeout: 8))
        let star = button("favorite.toggle")
        if star.label == "Zu Favoriten" { star.tap() }

        try serve("depot-wartet")
        let waits = app.staticTexts["Depot wartet auf die TWS"].firstMatch
        XCTAssertTrue(waits.waitForExistence(timeout: 12))
        XCTAssertTrue(star.waitForNonExistence(timeout: 4))
        XCTAssertTrue(surface.exists)
        XCTAssertTrue(button("interval.15m").isSelected)
        capture("DepotWaitsChart")
        button("chart.expand").tap()
        _ = button("chart.close")
        capture("DepotWaitsFull")
        button("chart.close").tap()
        if !iPad { app.navigationBars.buttons.firstMatch.tap() }
        XCTAssertTrue(button("scope.Depot").isSelected)
        XCTAssertTrue(waits.waitForExistence(timeout: 4))
        capture("DepotWaitsList")
        tab("Charts")
        button("library.grid").tap()
        XCTAssertEqual(button("wall.scope").value as? String, "Depot")
        XCTAssertTrue(waits.waitForExistence(timeout: 4))
        capture("DepotWaitsWall")
        button("wall.close").tap()

        app.terminate()
        app.launch()
        _ = button("watchlist.ALFA")
        tab("Charts")
        let saved = button("history.OMIKRON.15m")
        capture("DepotWaitsLibrary")
        saved.tap()
        XCTAssertTrue(surface.waitForExistence(timeout: 8))
        XCTAssertTrue(waits.waitForExistence(timeout: 8))

        try serve("depot")
        XCTAssertTrue(waits.waitForNonExistence(timeout: 12))
        XCTAssertEqual(button("favorite.toggle").label, "Aus Favoriten entfernen")
        XCTAssertTrue(button("interval.15m").isSelected)
        capture("DepotReturned")
        button("favorite.toggle").tap()

        // Mit geladenem Depot heißt eine fehlende Zeile wieder: verkauft.
        try serve("")
        XCTAssertTrue(app.buttons["favorite.toggle"].waitForNonExistence(timeout: 12) || iPad)
        tab("Charts")
        XCTAssertTrue(saved.waitForNonExistence(timeout: 8))
    }

    func testDrawingTools() throws {
        try start()
        button("watchlist.ALFA").tap()
        button("interval.5m").tap()
        let tools = button("chart.tools")
        func assertLines(_ count: Int) {
            let expected = "\(count) Linien"
            let ready = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", expected), object: tools)
            if XCTWaiter.wait(for: [ready], timeout: 5) != .completed {
                capture("DrawingError")
                XCTFail("Erwartet \(expected), gespeichert \(tools.value as? String ?? "–")")
            }
        }
        let surface = app.descendants(matching: .any)["chart.surface"].firstMatch
        func tap(_ x: CGFloat, _ y: CGFloat) {
            surface.coordinate(withNormalizedOffset: CGVector(dx: x, dy: y)).tap()
        }
        let prompt = app.staticTexts["drawing.instruction"].firstMatch
        func begin(_ name: String) {
            tools.tap()
            button("drawing." + name).tap()
            XCTAssertTrue(prompt.waitForExistence(timeout: 4))
        }
        assertLines(0)
        begin("level")
        tap(0.35, 0.63)
        assertLines(1)
        begin("trend")
        tap(0.13, 0.52)
        XCTAssertTrue(prompt.wait(for: \.label, toEqual: "Endpunkt antippen", timeout: 4))
        tap(0.71, 0.21)
        assertLines(2)
        capture("Lines")
        button("chart.expand").tap()
        XCTAssertTrue(button("chart.close").exists)
        begin("measure")
        tap(0.16, 0.54)
        XCTAssertTrue(prompt.wait(for: \.label, toEqual: "Zweite Kerze für den Vergleich antippen", timeout: 4))
        tap(0.7, 0.28)
        let result = app.staticTexts["drawing.result"].firstMatch
        XCTAssertTrue(result.waitForExistence(timeout: 5))
        XCTAssertTrue(result.label.contains("%"))
        capture("Measure")
        button("drawing.finish").tap()
        button("chart.close").tap()
        XCTAssertTrue(app.buttons["chart.close"].waitForNonExistence(timeout: 4))
        button("interval.15m").tap()
        assertLines(0)
        app.terminate()
        try start()
        button("watchlist.ALFA").tap()
        button("interval.5m").tap()
        assertLines(2)
        tools.tap()
        button("drawing.undo").tap()
        assertLines(1)
        tools.tap()
        button("drawing.manage").tap()
        button("drawing.delete").tap()
        XCTAssertTrue(app.buttons["drawing.delete"].waitForNonExistence(timeout: 5))
        assertLines(0)
    }

    func testPersonalWorkspace() throws {
        try start()
        let first = button("watchlist.ALFA")
        first.tap()
        let star = button("favorite.toggle")
        if star.label == "Zu Favoriten" { star.tap() }
        XCTAssertEqual(star.label, "Aus Favoriten entfernen")
        button("interval.15m").tap()
        XCTAssertTrue(button("interval.15m").isSelected)
        let count = app.staticTexts["chart.count"].firstMatch
        XCTAssertTrue(count.waitForExistence(timeout: 5))
        let previousCount = count.label
        button("chart.in").tap()
        XCTAssertNotEqual(count.label, previousCount)
        let surface = app.descendants(matching: .any)["chart.surface"].firstMatch
        XCTAssertTrue(surface.waitForExistence(timeout: 5))
        let left = surface.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.45))
        let right = surface.coordinate(withNormalizedOffset: CGVector(dx: 0.67, dy: 0.45))
        left.tap()
        XCTAssertTrue(button("chart.latest").exists)
        let inspection = surface.value as? String
        left.press(forDuration: 0.2, thenDragTo: right)
        XCTAssertNotEqual(surface.value as? String, inspection)
        button("chart.latest").tap()
        left.press(forDuration: 0.2, thenDragTo: right)
        XCTAssertTrue(button("chart.latest").exists)
        left.doubleTap()
        XCTAssertTrue(app.buttons["chart.latest"].waitForNonExistence(timeout: 5))
        XCTAssertEqual(count.label, previousCount)
        surface.pinch(withScale: 1.65, velocity: 1.8)
        XCTAssertNotEqual(count.label, previousCount)
        left.doubleTap()
        XCTAssertEqual(count.label, previousCount)
        let plot = button("chart.plot")
        let currentStyle = plot.label
        plot.tap()
        XCTAssertNotEqual(plot.label, currentStyle)
        plot.tap()
        button("chart.expand").tap()
        let close = button("chart.close")
        capture("Full")
        XCTAssertTrue(close.isHittable)
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 4))
        if iPad {
            button("chart.sidebar").tap()
            XCTAssertTrue(first.waitForNonExistence(timeout: 4))
            button("chart.sidebar").tap()
            XCTAssertTrue(first.waitForExistence(timeout: 4))
        } else {
            device.orientation = .landscapeLeft
            XCTAssertTrue(button("interval.15m").isHittable)
            device.orientation = .portrait
            app.navigationBars.buttons.firstMatch.tap()
        }
        button("scope.Favoriten").tap()
        XCTAssertTrue(first.waitForExistence(timeout: 4))
        XCTAssertFalse(app.buttons["watchlist.BETA"].exists)
        tab("Markt")
        capture("Market")
        button("market.GAMMA").tap()
        XCTAssertTrue(button("interval.5m").exists)
        if !iPad { app.navigationBars.buttons.firstMatch.tap() }

        app.terminate()
        app.launch()
        tab("Charts")
        capture("Library")
        button("history.ALFA.15m").tap()
        XCTAssertTrue(button("interval.15m").isSelected)
        XCTAssertEqual(button("favorite.toggle").label, "Aus Favoriten entfernen")
        button("chart.symbol").tap()
        let field = app.textFields["search.field"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 4))
        field.tap()
        // BETA und GAMMA wurden im Raster eventuell schon mit 15m
        // aufgerufen. DELTA hat noch keinen eigenen Verlauf.
        field.typeText("DELTA")
        let delta = button("search.result.DELTA")
        XCTAssertTrue(delta.isHittable)
        delta.tap()
        if !field.waitForNonExistence(timeout: 5) {
            add(XCTAttachment(screenshot: app.screenshot()))
            XCTFail("Die Suche blieb nach der Symbolwahl geöffnet.")
        }
        XCTAssertTrue(button("interval.5m").isSelected)
        button("chart.symbol").tap()
        XCTAssertTrue(field.waitForExistence(timeout: 4))
        field.tap()
        field.typeText("ALFA")
        button("search.result.ALFA").tap()
        XCTAssertTrue(field.waitForNonExistence(timeout: 5))
        XCTAssertTrue(button("interval.15m").isSelected)
    }

    /// Senkrecht über den Chart gewischt scrollt die Seite.
    func testScrollOverChart() throws {
        try start()
        button("watchlist.ALFA").tap()
        let surface = app.descendants(matching: .any)["chart.surface"].firstMatch
        XCTAssertTrue(surface.waitForExistence(timeout: 8))
        button("chart.settings").tap()
        _ = button("chart.done")
        capture("Options")
        button("chart.done").tap()
        let before = surface.frame.minY
        surface.coordinate(withNormalizedOffset: CGVector(dx: 0.4, dy: 0.85))
            .press(forDuration: 0.02, thenDragTo: surface.coordinate(withNormalizedOffset: CGVector(dx: 0.4, dy: 0.1)))
        XCTAssertLessThan(surface.frame.minY, before - 40)
        capture("Scrolled")
    }
}
