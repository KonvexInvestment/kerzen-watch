import XCTest

/// Die erfundenen Testkurse sind nur in der Debug-App im Simulator verfügbar.
final class WatchTests: XCTestCase {
    @MainActor
    func testWristNavigation() throws {
        #if targetEnvironment(simulator)
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-LocalWatchTest", "-AppleLanguages", "(de)", "-AppleLocale", "de_DE"]
        app.launch()
        func capture(_ name: String) {
            guard ProcessInfo.processInfo.environment["KW_SIMULATOR_SHOTS"] == "1" else { return }
            let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            image.name = "watch" + name + "7"
            image.lifetime = .keepAlways
            add(image)
        }
        func find(_ id: String) -> XCUIElement {
            let item = app.descendants(matching: .any)[id].firstMatch
            if !item.waitForExistence(timeout: 6) {
                capture("Error")
                XCTFail(id)
            }
            return item
        }
        let filter = find("watch.filter")
        capture("List")
        filter.tap()
        let favorites = find("watch.scope.Favoriten")
        capture("Filter")
        favorites.tap()
        let first = find("watch.row.ALFA")
        XCTAssertTrue(find("watch.row.BETA").exists)
        XCTAssertFalse(app.descendants(matching: .any)["watch.row.GAMMA"].firstMatch.exists)
        capture("Favorites")
        let price = first.label.firstMatch(of: /\d+\.\d\d(?![\d%])/).map { String($0.output) }
        first.tap()
        let expand = find("watch.expand")
        capture("Detail")
        expand.tap()
        let plot = find("watch.surface")
        capture("Full")
        let header = find("watch.fullInterval")
        XCTAssertTrue(header.label.contains(try XCTUnwrap(price)))
        XCTAssertFalse(header.label.contains("Schluss"))
        let before = plot.label
        XCUIDevice.shared.rotateDigitalCrown(delta: 0.3)
        let changed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label != %@", before), object: plot)
        wait(for: [changed], timeout: 4)
        find("watch.latest").tap()
        XCTAssertTrue(plot.wait(for: \.label, toEqual: before, timeout: 4))
        let style = find("watch.style")
        let name = style.label
        style.tap()
        XCTAssertNotEqual(style.label, name)
        capture("Line")
        style.tap()
        find("watch.fullInterval").tap()
        let interval = find("watch.interval.15m")
        capture("Intervals")
        interval.tap()
        XCTAssertTrue(find("watch.fullInterval").label.contains("15m"))
        let old = plot.value as? String
        plot.coordinate(withNormalizedOffset: .init(dx: 0.28, dy: 0.44)).tap()
        XCTAssertNotEqual(plot.value as? String, old)
        XCTAssertTrue(header.label.contains("Schluss"))
        capture("Inspect")
        find("watch.reading").tap()
        XCTAssertTrue(app.staticTexts["Hoch"].firstMatch.waitForExistence(timeout: 4))
        capture("Reading")
        #else
        throw XCTSkip("Nur im Simulator.")
        #endif
    }
}
