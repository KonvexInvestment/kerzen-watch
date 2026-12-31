import SwiftUI
import UIKit.UIGestureRecognizerSubclass

/// Hält den Bildschirmschoner von der Chartwand fern. Wann, entscheidet `ScreenHold`.
struct TVAwake: ViewModifier {
    @Environment(\.scenePhase) private var phase
    let fullscreen: Bool
    let live: Bool
    @State private var lastPress = ContinuousClock.now

    func body(content: Content) -> some View {
        let hold = ScreenHold(fullscreen: fullscreen, live: live, active: phase == .active, lastPress: lastPress)
        content
            .background { TVPresses { lastPress = .now }.accessibilityHidden(true) }
            // Zurückgeholt wird die App immer mit der Fernbedienung. Diesen
            // Tastendruck bekommt nur das System zu sehen.
            .onChange(of: phase) { if phase == .active { lastPress = .now } }
            .task(id: hold) {
                guard !Task.isCancelled else { return }
                let left = hold.remaining(at: .now)
                if left != nil { UIApplication.shared.isIdleTimerDisabled = true }
                do { try await Task.sleep(for: left ?? hold.grace) } catch { return }
                UIApplication.shared.isIdleTimerDisabled = false
            }
            .onDisappear { UIApplication.shared.isIdleTimerDisabled = false }
    }
}

/// SwiftUI meldet Tasten nur an der fokussierten Stelle. Am Fenster kommen alle
/// vorbei, auch die in Dialogen. Der Erkenner schlägt sofort fehl und nimmt
/// deshalb keiner Ansicht eine Taste weg.
private struct TVPresses: UIViewRepresentable {
    let pressed: () -> Void

    func makeUIView(context: Context) -> Probe { Probe() }
    func updateUIView(_ view: Probe, context: Context) { view.listener.pressed = pressed }

    final class Probe: UIView {
        let listener = Listener()

        override func willMove(toWindow window: UIWindow?) {
            super.willMove(toWindow: window)
            listener.view?.removeGestureRecognizer(listener)
            window?.addGestureRecognizer(listener)
        }
    }

    final class Listener: UIGestureRecognizer {
        var pressed: () -> Void = {}

        init() {
            super.init(target: nil, action: nil)
            let buttons: [UIPress.PressType] = [.upArrow, .downArrow, .leftArrow, .rightArrow, .select,
                                                .menu, .playPause, .pageUp, .pageDown]
            allowedPressTypes = buttons.map { NSNumber(value: $0.rawValue) }
            // Wischen auf dem Clickpad bewegt den Fokus ohne Tastendruck.
            allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirect.rawValue)]
            cancelsTouchesInView = false
            delaysTouchesEnded = false
        }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent) { note() }
        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) { note() }

        private func note() {
            pressed()
            state = .failed
        }
    }
}
