import XCTest

/// Mit dem lokalen Testserver und einem dafür frisch erstellten Simulator.
/// Keine Benutzerdaten oder Anmeldedaten aus dem Tailnet.
final class RemoteTests: XCTestCase {
    @MainActor
    func testViewer() throws {
        #if targetEnvironment(simulator)
        guard let code = ProcessInfo.processInfo.environment["KW_SIMULATOR_CODE"], code.count == 8 else {
            throw XCTSkip("Nur mit lokalem Simulator-Testserver starten.")
        }
        continueAfterFailure = false
        let app = XCUIApplication()
        let arguments = ["-LocalMacTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        // 0 ist keine Rastergröße: Start in der Übersicht, auch wenn ein
        // früherer Lauf eine Chartwand hinterlassen hat.
        app.launchArguments = arguments + ["-tv.startGrid", "0"]
        app.launch()
        let remote = XCUIRemote.shared
        func capture(_ name: String) {
            guard ProcessInfo.processInfo.environment["KW_SIMULATOR_SHOTS"] == "1" else { return }
            let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            image.name = name
            image.lifetime = .keepAlways
            add(image)
        }
        func reach(_ id: String, _ path: [XCUIRemote.Button]) {
            let item = app.buttons[id].firstMatch
            XCTAssertTrue(item.waitForExistence(timeout: 5), id)
            for direction in path where !item.hasFocus {
                remote.press(direction)
            }
            if !item.wait(for: \.hasFocus, toEqual: true, timeout: 1) {
                capture("tvFocusError")
                let focused = app.buttons.allElementsBoundByIndex.filter(\.hasFocus).map(\.identifier)
                XCTFail("Fokus erwartet auf \(id), gefunden auf \(focused)")
            }
        }
        func chooseToolbar(_ id: String) {
            remote.press(.up)
            reach(id, Array(repeating: .left, count: 8) + Array(repeating: .right, count: 10))
            remote.press(.select)
        }
        func verifyGrid(_ count: Int, interval: String = "5m") {
            let visible = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'grid.tile.'"))
            XCTAssertTrue(visible.element(boundBy: count - 1).waitForExistence(timeout: 7))
            XCTAssertEqual(visible.count, count)
            let candles = visible.matching(NSPredicate(format: "value == %@", "\(interval), 56 Kerzen"))
            if !candles.element(boundBy: count - 1).waitForExistence(timeout: 9) {
                capture("tvDataError")
                XCTFail("Nur \(candles.count) von \(count) Kacheln zeigen Kerzen.")
            }
        }
        func returnFromHome() {
            remote.press(.home)
            // Erst nach dem Wechsel in den Hintergrund reaktivieren. Solange
            // das System die geschützte Vorschau erzeugt, enthält der AX-Baum
            // dieselben Kacheln zusätzlich in der unkenntlichen Kopie.
            let background = app.wait(for: .runningBackground, timeout: 4)
                || app.state == .runningBackgroundSuspended
            guard background else {
                capture("tvHomeState")
                XCTFail("Die Home-Taste hat die App nicht in den Hintergrund versetzt.")
                return
            }
            app.activate()
            XCTAssertTrue(app.wait(for: .runningForeground, timeout: 8))
            let first = app.buttons["grid.tile.ALFA"].firstMatch
            if !first.wait(for: \.isHittable, toEqual: true, timeout: 6) {
                capture("tvHomeError")
                XCTFail("Beim Zurückkehren ist das Tagesraster nicht bedienbar.")
            }
            verifyGrid(16, interval: "1D")
            // Das Umschalten funktioniert bei jedem Fokus in der Leiste
            // und in jeder Kachel, unabhängig vom tvOS-Wiederherstellungspunkt.
            remote.press(.playPause)
            XCTAssertTrue(app.buttons["grid.list"].waitForNonExistence(timeout: 5))
            verifyGrid(16, interval: "1D")
            remote.press(.playPause)
            XCTAssertTrue(app.buttons["grid.list"].waitForExistence(timeout: 5))
            verifyGrid(16, interval: "1D")
        }
        func focusNext(_ target: XCUIElement) {
            for _ in 0..<4 where !target.hasFocus {
                remote.press(.down)
                if target.wait(for: \.hasFocus, toEqual: true, timeout: 1) { break }
            }
            XCTAssertTrue(target.hasFocus, "TV-Fokus: \(app.buttons.allElementsBoundByIndex.filter(\.hasFocus).map(\.identifier))")
        }
        if ProcessInfo.processInfo.environment["KW_SIMULATOR_RESUME"] == "1" {
            // Die eigenständige Prüfung verwendet eine vorbereitete Kopplung.
            app.terminate()
            app.launchArguments = arguments + ["-tv.startGrid", "4", "-tv.startInterval", "1d"]
            app.launch()
            verifyGrid(16, interval: "1D")
            for attempt in 1...2 {
                returnFromHome()
                capture("tvReturn\(attempt)")
            }
            return
        }
        let host = app.textFields["pair.host"]
        if host.waitForExistence(timeout: 4) {
            XCTAssertTrue(host.hasFocus)
            remote.press(.select)
            app.typeText("simulator.test.ts.net")
            remote.press(.menu)
            focusNext(app.secureTextFields["pair.code"])
            remote.press(.select)
            app.typeText(code)
            remote.press(.menu)
            focusNext(app.buttons["pair.submit"])
            remote.press(.select)
        }
        let first = app.buttons["watchlist.ALFA"]
        XCTAssertTrue(first.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["ALFA"].waitForExistence(timeout: 5))
        focusNext(app.buttons["watchlist.BETA"])
        remote.press(.select)
        XCTAssertTrue(app.staticTexts["BETA"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["interval.5m"].isSelected)
        XCTAssertTrue(app.buttons["tv.style"].waitForExistence(timeout: 5))
        capture("tvList")
        let hasDepot = app.descendants(matching: .any)["tv.section.Depot"].firstMatch.exists
        if hasDepot {
            XCTAssertTrue(app.buttons["watchlist.GAMMA"].isHittable)
            capture("tvDepot")
        }
        remote.press(.playPause)
        XCTAssertTrue(first.waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.buttons["tv.back"].waitForExistence(timeout: 3))
        // AppStorage über die Bedienoberfläche zurückstellen. Ein erzwungener
        // Startwert würde spätere Wechsel während des Tests überstimmen.
        if app.buttons["tv.style"].label == "Kerzen" {
            reach("tv.style", Array(repeating: .right, count: 7))
            remote.press(.select)
            XCTAssertTrue(app.buttons["tv.style"].wait(for: \.label, toEqual: "Linie", timeout: 3))
        }
        capture("tvSingle")
        reach("tv.inspect", Array(repeating: .right, count: 8))
        remote.press(.select)
        let crosshair = app.buttons["tv.crosshair"]
        XCTAssertTrue(crosshair.waitForExistence(timeout: 5))
        let closing = crosshair.value as? String
        remote.press(.left)
        XCTAssertNotEqual(crosshair.value as? String, closing)
        let zoomedOut = crosshair.value as? String
        remote.press(.up)
        XCTAssertNotEqual(crosshair.value as? String, zoomedOut)
        capture("tvInspect")
        remote.press(.menu)
        if !app.buttons["tv.back"].waitForExistence(timeout: 9) {
            capture("tvInspectExitError")
            XCTFail("Zurück soll den Einzelchart zeigen.")
        }
        reach("tv.grid.3", Array(repeating: .right, count: 9))
        remote.press(.select)
        verifyGrid(9)
        capture("tvNine")
        reach("grid.tile.BETA", [.down, .left, .right])
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["grid.list"].waitForNonExistence(timeout: 3))
        capture("tvNineFull")
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["grid.list"].waitForExistence(timeout: 3))
        // ALFA steht mit und ohne freigegebene Depotgruppe links oben.
        let chosen = "grid.tile.ALFA"
        reach(chosen, [.left, .left])
        remote.press(.select)
        XCTAssertTrue(app.buttons["tv.back"].waitForExistence(timeout: 3))
        XCTAssertTrue(app.staticTexts["ALFA"].waitForExistence(timeout: 3))
        remote.press(.menu)
        verifyGrid(9)
        reach(chosen, [])
        chooseToolbar("tv.grid.4")
        verifyGrid(16)
        capture("tvSixteen")
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["grid.list"].waitForNonExistence(timeout: 3))
        verifyGrid(16)
        capture("tvSixteenFull")
        remote.press(.menu)
        XCTAssertTrue(app.buttons["grid.list"].waitForExistence(timeout: 3))
        chooseToolbar("grid.next")
        verifyGrid(4)
        XCTAssertTrue(app.buttons["grid.tile.SIGMA"].exists)
        XCTAssertFalse(app.buttons["grid.tile.ALFA"].exists)
        capture("tvLastPage")
        chooseToolbar("grid.previous")
        verifyGrid(16)
        chooseToolbar("grid.interval")
        XCTAssertTrue(app.sheets.firstMatch.waitForExistence(timeout: 3))
        capture("tvIntervals")
        reach("1D", Array(repeating: .down, count: 8))
        remote.press(.select)
        verifyGrid(16, interval: "1D")
        capture("tvDays")
        reach("grid.tile.ALFA", [.down, .left, .left, .left])
        remote.press(.select)
        XCTAssertTrue(app.buttons["tv.back"].waitForExistence(timeout: 5))
        XCTAssertEqual(app.buttons["grid.interval"].label, "1D")
        remote.press(.menu)
        verifyGrid(16, interval: "1D")
        chooseToolbar("grid.refresh")
        verifyGrid(16, interval: "1D")
        chooseToolbar("grid.interval")
        XCTAssertTrue(app.sheets.firstMatch.waitForExistence(timeout: 5))
        reach("15m", Array(repeating: .down, count: 4) + Array(repeating: .up, count: 8))
        remote.press(.select)
        verifyGrid(16, interval: "15m")
        chooseToolbar("tv.style")
        XCTAssertTrue(app.buttons["tv.style"].wait(for: \.label, toEqual: "Kerzen", timeout: 4))
        verifyGrid(16, interval: "15m")
        capture("tvLines")
        reach("tv.style", [])
        remote.press(.select)
        XCTAssertTrue(app.buttons["tv.style"].wait(for: \.label, toEqual: "Linie", timeout: 4))
        reach("grid.group", Array(repeating: .left, count: 4))
        remote.press(.select)
        XCTAssertTrue(app.sheets.firstMatch.waitForExistence(timeout: 3))
        capture("tvGroups")
        if hasDepot {
            reach("Depot", [.down, .down])
            remote.press(.select)
            verifyGrid(2, interval: "15m")
            XCTAssertEqual(app.buttons["grid.group"].label, "Depot")
            XCTAssertTrue(app.buttons["grid.tile.ALFA"].exists)
            XCTAssertTrue(app.buttons["grid.tile.GAMMA"].exists)
            capture("tvDepotGrid")
            chooseToolbar("grid.group")
            XCTAssertTrue(app.sheets.firstMatch.waitForExistence(timeout: 3))
        }
        reach("Testdaten", Array(repeating: .down, count: 5))
        remote.press(.select)
        verifyGrid(5, interval: "15m")
        XCTAssertEqual(app.buttons["grid.group"].label, "Testdaten")
        capture("tvSmallGroup")
        // Ohne Startargument steht nach dem Beenden wieder dieselbe Chartwand,
        // zunächst aus dem gespeicherten Stand.
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["grid.list"].waitForNonExistence(timeout: 3))
        app.terminate()
        app.launchArguments = arguments
        app.launch()
        verifyGrid(5, interval: "15m")
        XCTAssertFalse(app.buttons["grid.list"].exists)
        capture("tvRestored")
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["grid.list"].waitForExistence(timeout: 3))
        XCTAssertEqual(app.buttons["grid.group"].label, "Testdaten")
        remote.press(.menu)
        XCTAssertTrue(first.waitForExistence(timeout: 3))
        // Die Wahl in der Watchlist behält das Intervall des Rasters.
        focusNext(app.buttons["watchlist.BETA"])
        remote.press(.select)
        XCTAssertTrue(app.buttons["watchlist.BETA"].wait(for: \.isSelected, toEqual: true, timeout: 3))
        XCTAssertTrue(app.buttons["interval.15m"].isSelected)
        reach("tv.group", Array(repeating: .up, count: 7) + [.left])
        reach("tv.search", [.right])
        remote.press(.select)
        let field = app.textFields["tv.searchField"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        XCTAssertTrue(field.wait(for: \.hasFocus, toEqual: true, timeout: 3))
        remote.press(.select)
        app.typeText("PSI")
        remote.press(.menu)
        let found = app.buttons["tv.result.PSI"].firstMatch
        XCTAssertTrue(found.waitForExistence(timeout: 8))
        capture("tvSearch")
        reach("tv.result.PSI", [.right, .up])
        remote.press(.select)
        XCTAssertTrue(app.staticTexts["PSI"].waitForExistence(timeout: 6))
        XCTAssertTrue(app.buttons["watchlist.PSI"].isSelected)
        app.terminate()
        app.launchArguments = arguments + ["-tv.startGrid", "4", "-tv.startInterval", "1d"]
        app.launch()
        verifyGrid(16, interval: "1D")
        XCTAssertTrue(app.buttons["grid.refresh"].exists)
        capture("tvDaysRelaunch")
        returnFromHome()
        capture("tvDaysReturn")
        #else
        throw XCTSkip("Diese Prüfung benötigt den lokalen Simulator.")
        #endif
    }
    // Die folgenden Prüfungen brauchen die Kopplung aus `testViewer`. XCTest
    // führt sie in der Reihenfolge ihrer Namen danach aus.
    @MainActor private var app: XCUIApplication { XCUIApplication() }
    @MainActor private var tiles: XCUIElementQuery {
        app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'grid.tile.' AND value ENDSWITH '56 Kerzen'"))
    }

    @MainActor private func open(_ arguments: String...) throws -> XCUIApplication {
        #if targetEnvironment(simulator)
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_CODE"] != nil else {
            throw XCTSkip("Nur mit lokalem Simulator-Testserver starten.")
        }
        continueAfterFailure = false
        let app = app
        app.launchArguments = ["-LocalMacTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"] + arguments
        app.launch()
        return app
        #else
        throw XCTSkip("Diese Prüfung benötigt den lokalen Simulator.")
        #endif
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

    @MainActor private func picture(_ name: String) {
        guard ProcessInfo.processInfo.environment["KW_SIMULATOR_SHOTS"] == "1" else { return }
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = name
        image.lifetime = .keepAlways
        add(image)
    }

    @MainActor private func press(_ id: String, after path: [XCUIRemote.Button]) {
        let item = app.buttons[id].firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 5), id)
        for direction in path where !item.hasFocus { XCUIRemote.shared.press(direction) }
        XCTAssertTrue(item.wait(for: \.hasFocus, toEqual: true, timeout: 2), id)
        XCUIRemote.shared.press(.select)
    }

    /// Zurück schließt jeweils nur die oberste Ebene. Erst in der Übersicht
    /// gehört die Taste dem System und verlässt die App.
    @MainActor
    func testViewerBackButton() throws {
        let app = try open("-tv.startGrid", "3")
        let remote = XCUIRemote.shared
        XCTAssertTrue(tiles.element(boundBy: 8).waitForExistence(timeout: 12))
        remote.press(.up)
        for (button, dialog) in [("grid.group", "Weitere"), ("grid.interval", "15m")] {
            press(button, after: Array(repeating: .left, count: 10) + Array(repeating: .right, count: 3))
            XCTAssertTrue(app.buttons[dialog].firstMatch.waitForExistence(timeout: 5))
            remote.press(.menu)
            XCTAssertTrue(app.sheets.firstMatch.waitForNonExistence(timeout: 5))
            XCTAssertTrue(app.buttons["grid.list"].exists, button)
            XCTAssertTrue(app.buttons[button].wait(for: \.hasFocus, toEqual: true, timeout: 3), button)
        }
        remote.press(.menu)
        XCTAssertTrue(app.buttons["tv.search"].waitForExistence(timeout: 5))
        press("tv.search", after: Array(repeating: .up, count: 12) + [.left, .right])
        let field = app.textFields["tv.searchField"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        remote.press(.menu)
        XCTAssertTrue(field.waitForNonExistence(timeout: 5))
        XCTAssertEqual(app.state, .runningForeground)
        remote.press(.menu)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 6) || app.state == .runningBackgroundSuspended)
    }

    /// Der Mac startet neu, während die TWS noch aus ist. Die Kopplung darf das
    /// Depot sehen, `OMIKRON` steht nur dort.
    @MainActor
    func testWallWaitsForDepot() throws {
        try serve("depot")
        var app = try open("-tv.startGrid", "3")
        let remote = XCUIRemote.shared
        let toolbar = app.buttons["grid.list"]
        let waits = app.staticTexts["Depot wartet auf die TWS"].firstMatch
        let name = app.staticTexts["OMIKRON"].firstMatch
        let plot = app.descendants(matching: .any)["tv.plot"].firstMatch
        XCTAssertTrue(tiles.element(boundBy: 8).waitForExistence(timeout: 12))
        remote.press(.up)
        press("grid.group", after: Array(repeating: .left, count: 10) + [.right])
        XCTAssertTrue(app.sheets.firstMatch.waitForExistence(timeout: 3))
        press("Depot", after: Array(repeating: .down, count: 3))
        XCTAssertTrue(tiles.element(boundBy: 2).waitForExistence(timeout: 12))
        XCTAssertEqual(tiles.count, 3)
        remote.press(.playPause)
        XCTAssertTrue(toolbar.waitForNonExistence(timeout: 3))
        picture("tvDepotWall")

        try serve("depot-wartet")
        XCTAssertTrue(waits.waitForExistence(timeout: 12))
        XCTAssertEqual(app.buttons["grid.group"].label, "Depot")
        XCTAssertTrue(app.buttons["grid.all"].exists)
        picture("tvDepotWaits")
        app = try open()
        XCTAssertTrue(waits.waitForExistence(timeout: 12))
        XCTAssertEqual(app.buttons["grid.group"].label, "Depot")

        try serve("depot")
        XCTAssertTrue(tiles.element(boundBy: 2).waitForExistence(timeout: 12))
        XCTAssertFalse(waits.exists)
        XCTAssertTrue(toolbar.waitForNonExistence(timeout: 3))
        picture("tvDepotBack")
        press("grid.tile.OMIKRON", after: [.down])
        XCTAssertTrue(app.buttons["tv.back"].waitForExistence(timeout: 5))
        XCTAssertTrue(name.waitForExistence(timeout: 5))

        // Auch der Einzelchart bleibt mit seinem Namen stehen, und Zurück
        // führt ins Raster.
        try serve("depot-wartet")
        XCTAssertTrue(waits.waitForExistence(timeout: 12))
        XCTAssertTrue(name.exists)
        XCTAssertTrue(plot.exists)
        picture("tvDepotChartWaits")
        app = try open()
        XCTAssertTrue(waits.waitForExistence(timeout: 12))
        XCTAssertTrue(name.exists)
        XCTAssertTrue(plot.exists)
        try serve("depot")
        XCTAssertTrue(waits.waitForNonExistence(timeout: 12))
        XCTAssertTrue(name.exists)
        XCTAssertTrue(plot.exists)
        remote.press(.menu)
        XCTAssertTrue(tiles.element(boundBy: 2).waitForExistence(timeout: 12))
        remote.press(.menu)
        XCTAssertTrue(toolbar.waitForExistence(timeout: 5))
        remote.press(.menu)
        XCTAssertTrue(app.buttons["watchlist.OMIKRON"].waitForExistence(timeout: 5))
    }
}
