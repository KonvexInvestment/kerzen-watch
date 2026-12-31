import Testing
@testable import KerzenCore

struct ScreenAwakeTests {
    private enum Place { case wall, full }

    @Test func screenStaysOnOnlyWhileEveryConditionHolds() {
        var screen = ScreenAwake<Place>()
        #expect(!screen.isOn)
        for (enabled, visible, active) in [(false, true, true), (true, false, true), (true, true, false)] {
            screen.update(.wall, enabled: enabled, visible: visible, active: active)
            #expect(!screen.isOn)
            // Dieselbe Bedingung beendet auch einen laufenden Anspruch.
            screen.update(.wall, enabled: true, visible: true, active: true)
            #expect(screen.isOn)
            screen.update(.wall, enabled: enabled, visible: visible, active: active)
            #expect(!screen.isOn)
        }
    }

    @Test func leavingViewDoesNotTakeTheScreenFromTheOther() {
        // Beim Öffnen erscheint das Vollbild, bevor das Raster geht, und umgekehrt.
        for (old, new) in [(Place.wall, Place.full), (.full, .wall)] {
            var screen = ScreenAwake<Place>()
            screen.update(old, enabled: true, visible: true, active: true)
            screen.update(new, enabled: true, visible: true, active: true)
            screen.update(old, enabled: true, visible: false, active: true)
            #expect(screen.isOn)
            screen.update(new, enabled: true, visible: false, active: true)
            #expect(!screen.isOn)
        }
    }

    @Test func repeatedReportsCountOnce() {
        var screen = ScreenAwake<Place>()
        for _ in 0..<3 { screen.update(.wall, enabled: true, visible: true, active: true) }
        screen.update(.wall, enabled: true, visible: false, active: false)
        #expect(!screen.isOn)
        screen.update(.wall, enabled: true, visible: false, active: false)
        screen.update(.full, enabled: true, visible: true, active: true)
        #expect(screen.isOn)
    }

    @Test func backgroundReleasesAndReturnHoldsAgain() {
        var screen = ScreenAwake<Place>()
        screen.update(.wall, enabled: true, visible: true, active: true)
        // Ein zweites Fenster im Hintergrund ändert für das erste nichts.
        screen.update(.full, enabled: true, visible: true, active: false)
        #expect(screen.isOn)
        screen.update(.wall, enabled: true, visible: true, active: false)
        #expect(!screen.isOn)
        screen.update(.wall, enabled: true, visible: true, active: true)
        #expect(screen.isOn)
    }
}
