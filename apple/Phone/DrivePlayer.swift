import AVFAudio
import Foundation
import Observation

/// Für die Hörprobe im entsperrten Telefon. Siri verwendet unabhängig davon
/// ihre eigene Stimme und unterbricht Musik oder Navigation selbst.
@MainActor @Observable
final class DrivePlayer: NSObject, AVSpeechSynthesizerDelegate {
    private(set) var busy = false
    private(set) var line: String?
    private(set) var failure: String?
    @ObservationIgnored private var current: ObjectIdentifier?
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private let speech = AVSpeechSynthesizer()
    @ObservationIgnored private var active = false

    override init() {
        super.init()
        speech.delegate = self
    }

    func play(_ request: DriveRequest, source: UUID) {
        stop()
        busy = true
        task = Task { [weak self] in
            do {
                let message = try await DriveAccess.report(request, source: source)
                guard let self, !Task.isCancelled else { return }
                self.line = message
                #if DEBUG && targetEnvironment(simulator)
                if CommandLine.arguments.contains("-SilentDriveTest") {
                    self.busy = false
                    return
                }
                #endif
                self.read(message)
            } catch {
                guard let self, !Task.isCancelled else { return }
                self.failure = DriveProblem(error).message
                self.busy = false
            }
        }
    }

    private func read(_ line: String) {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.playback, mode: .spokenAudio, options: [.duckOthers])
            try session.setActive(true)
            active = true
        } catch {
            failure = "Die Audioausgabe ist gerade nicht verfügbar."
            busy = false
            return
        }
        let utterance = AVSpeechUtterance(string: line)
        utterance.voice = AVSpeechSynthesisVoice(language: "de-DE")
        current = ObjectIdentifier(utterance)
        speech.speak(utterance)
    }

    func stop() {
        task?.cancel()
        task = nil
        current = nil
        speech.stopSpeaking(at: .immediate)
        finish()
        line = nil
        failure = nil
    }

    private func finish() {
        if active {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
            active = false
        }
        current = nil
        busy = false
    }

    private nonisolated func completed(_ utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in
            guard let self, self.current == id else { return }
            self.finish()
        }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        completed(utterance)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        completed(utterance)
    }
}
