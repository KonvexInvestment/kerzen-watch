import SwiftUI
import AVFoundation
import VisionKit

struct PhonePairing: View {
    @Environment(Reader.self) private var reader
    @Environment(\.dismiss) private var dismiss
    @Binding var form: Pairing
    let failure: ConnectionError?
    let busy: Bool
    var submit: () -> Void
    @State private var scan = false
    @State private var scannerUnavailable = false
    @State private var replace = false
    /// Der Code kam aus dem QR-Code. Dann bleibt nur die Adresse zu prüfen.
    @State private var received = false
    @FocusState private var focus: Field?
    private enum Field { case address, code }

    private var ready: Bool {
        !busy && !form.host.isEmpty && Pairing.validCode(form.code.filter { !$0.isWhitespace })
    }
    private var camera: Bool { DataScannerViewController.isSupported }
    private var fresh: Bool { reader.link == nil }

    var body: some View {
        GeometryReader { geo in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.section) {
                    if reader.pairing != nil {
                        Button("Abbrechen") { dismiss() }
                            .frame(maxWidth: .infinity, minHeight: 44, alignment: .trailing)
                    }
                    VStack(alignment: .leading, spacing: Space.medium) {
                        if fresh {
                            Brand().frame(width: 44, height: 44).padding(.leading, -Space.small)
                        }
                        Text(fresh ? "Mit dem Mac verbinden" : "Neu koppeln")
                            .font(.title.weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                    }
                    if received {
                        Text("Code übernommen. Prüfe die Mac-Adresse und tippe dann auf „\(action)“.")
                            .foregroundStyle(Ink.muted)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        steps
                    }
                    if camera {
                        Button {
                            focus = nil
                            Task { await scanIfAllowed() }
                        } label: {
                            Label("QR-Code scannen", systemImage: "qrcode.viewfinder")
                        }
                        .buttonStyle(PairingButton(main: !ready && !busy))
                        .accessibilityIdentifier("pair.scan")
                    }
                    VStack(alignment: .leading, spacing: Space.medium) {
                        if camera && !received {
                            Text("Oder von Hand eingeben").font(.subheadline).foregroundStyle(Ink.muted)
                        }
                        address
                        code
                        if let error = failure ?? (fresh ? reader.error : nil) {
                            Label(error.localizedDescription, systemImage: "exclamationmark.circle")
                                .font(.subheadline).foregroundStyle(Ink.warning)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Button(action: pair) {
                            HStack(spacing: Space.small) {
                                if busy { ProgressView().tint(Ink.base) }
                                Text(busy ? "Wird verbunden …" : action)
                            }
                        }
                        .buttonStyle(PairingButton(main: ready || busy))
                        .disabled(!ready)
                        .accessibilityIdentifier("pair.submit")
                    }
                    Label("kerzen-watch liest nur Kurslisten und Charts.", systemImage: "lock")
                        .font(.footnote).foregroundStyle(Ink.muted)
                }
                .frame(maxWidth: 470)
                .padding(.horizontal, Space.section).padding(.vertical, Space.section)
                .frame(maxWidth: .infinity, minHeight: geo.size.height)
                .disabled(busy)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(PhoneBackground())
        .onAppear { if ready { received = true } }
        .alert("Bisherige Verbindung ersetzen?", isPresented: $replace) {
            Button("Neu koppeln", role: .destructive, action: submit)
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Beim Wechsel werden Zeichnungen, Favoriten, Verlauf und die Siri-Auswahl auf diesem Gerät gelöscht. Prüfe vorher die Mac-Adresse. Eine Depotfreigabe bleibt an die alte Kopplung gebunden.")
        }
        .alert("Kamera nicht verfügbar", isPresented: $scannerUnavailable) {
            Button("OK") {}
        } message: {
            Text("Gib die Adresse und den Einmalcode ein oder erlaube den Kamerazugriff in den Einstellungen.")
        }
        .sheet(isPresented: $scan) {
            PairingScanner { invite in
                scan = false
                if let invite {
                    form = invite
                    received = true
                } else { scannerUnavailable = true }
            }
        }
    }

    private var action: String { fresh ? "Verbinden" : "Neu koppeln" }

    private var steps: some View {
        VStack(alignment: .leading, spacing: Space.medium) {
            NumberedStep(1, "Tailscale auf dem Mac und diesem Gerät mit demselben Konto verbinden.")
            NumberedStep(2, fresh
                 ? "Am Mac in kerzen\u{2011}watch „Einstellungen“ → „Mobilgeräte verbinden“ öffnen und „Zugriff starten“ oder „Neuer Code“ wählen."
                 : "Am Mac in kerzen\u{2011}watch „Einstellungen“ → „Mobilgeräte verbinden“ öffnen und „Neuer Code“ wählen.")
            NumberedStep(3, camera
                 ? "Den QR-Code vom Mac scannen."
                 : "Den QR-Code mit der Kamera-App öffnen oder Adresse und Code eingeben.")
        }
    }

    private var address: some View {
        field("Mac-Adresse", .address) {
            TextField("Mac-Adresse", text: $form.host, prompt: hint("mac.beispiel.ts.net"))
                .autocorrectionDisabled().textInputAutocapitalization(.never)
                .keyboardType(.URL).submitLabel(.next)
                .onSubmit { focus = .code }
                .accessibilityIdentifier("pair.host")
        }
    }

    /// Der Code gilt fünf Minuten und einmal. Lesbar vergleicht er sich leichter
    /// mit der Anzeige am Mac.
    private var code: some View {
        field("Einmalcode", .code) {
            TextField("Einmalcode", text: $form.code, prompt: hint("8 Ziffern"))
                .font(.title2.weight(.semibold).monospacedDigit()).kerning(2)
                .keyboardType(.asciiCapableNumberPad)
                .textContentType(.oneTimeCode)
                .onSubmit { if ready { pair() } }
                .accessibilityIdentifier("pair.code")
        }
    }

    private func hint(_ text: String) -> Text {
        Text(text).font(.body).kerning(0).foregroundStyle(Ink.faint)
    }

    private func field(_ title: String, _ target: Field, @ViewBuilder input: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: Space.tight) {
            Text(title).font(.footnote).foregroundStyle(Ink.muted).accessibilityHidden(true)
            input()
                .focused($focus, equals: target)
                .frame(minHeight: 28)
                .accessibilityLabel(title)
        }
        .padding(.horizontal, Space.edge).padding(.vertical, Space.medium)
        .panel(radius: Space.controlRadius)
        .overlay {
            RoundedRectangle(cornerRadius: Space.controlRadius)
                .strokeBorder(Ink.accent, lineWidth: 1.5).opacity(focus == target ? 1 : 0)
        }
        .contentShape(Rectangle())
        .onTapGesture { focus = target }
    }

    private func pair() {
        focus = nil
        if fresh { submit() }
        else { replace = true }
    }

    private func scanIfAllowed() async {
        guard await AVCaptureDevice.requestAccess(for: .video), DataScannerViewController.isAvailable else {
            scannerUnavailable = true
            return
        }
        scan = true
    }
}

/// Ein Schritt einer Anleitung, die Ziffern stehen untereinander.
struct NumberedStep: View {
    let number: Int
    let text: String
    init(_ number: Int, _ text: String) { self.number = number; self.text = text }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.medium) {
            Text("\(number)").monospacedDigit().fontWeight(.semibold).foregroundStyle(Ink.bright)
                .frame(minWidth: 14, alignment: .leading)
            Text(text).foregroundStyle(Ink.muted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .alignmentGuide(.listRowSeparatorLeading) { _ in 0 }
        .accessibilityElement(children: .combine)
    }
}

/// Je Zustand trägt nur eine der beiden Schaltflächen den Akzent.
private struct PairingButton: ButtonStyle {
    let main: Bool
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.semibold))
            .foregroundStyle(main ? Ink.base : enabled ? Ink.bright : Ink.faint)
            .frame(maxWidth: .infinity, minHeight: 50)
            .background(main ? Ink.accent : Ink.panel, in: .rect(cornerRadius: Space.controlRadius))
            .contentShape(.rect(cornerRadius: Space.controlRadius))
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}

private struct PairingScanner: View {
    @Environment(\.dismiss) private var dismiss
    var finish: (Pairing?) -> Void

    var body: some View {
        NavigationStack {
            ScannerCamera(finish: finish)
                .ignoresSafeArea(edges: .bottom)
                .navigationTitle("QR-Code am Mac scannen")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Abbrechen", systemImage: "xmark") { dismiss() }
                    }
                }
        }
    }
}

/// Übernimmt nur geprüfte kerzenwatch-Links. Die Kopplung selbst verlangt
/// auch nach einem Scan eine ausdrückliche Bestätigung der Mac-Adresse.
private struct ScannerCamera: UIViewControllerRepresentable {
    var finish: (Pairing?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(finish: finish) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            recognizesMultipleItems: false, isHighlightingEnabled: true
        )
        scanner.delegate = context.coordinator
        Task { @MainActor in
            do { try scanner.startScanning() }
            catch { context.coordinator.complete(nil) }
        }
        return scanner
    }

    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {}

    static func dismantleUIViewController(_ controller: DataScannerViewController, coordinator: Coordinator) {
        controller.stopScanning()
        controller.delegate = nil
    }

    @MainActor final class Coordinator: DataScannerViewControllerDelegate {
        private var finish: ((Pairing?) -> Void)?
        init(finish: @escaping (Pairing?) -> Void) { self.finish = finish }

        func complete(_ invite: Pairing?) {
            finish?(invite)
            finish = nil
        }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem],
                         allItems: [RecognizedItem]) {
            for case let .barcode(code) in items {
                guard let payload = code.payloadStringValue, let url = URL(string: payload),
                      let invite = Pairing(url: url) else { continue }
                scanner.stopScanning()
                complete(invite)
                return
            }
        }

        func dataScanner(_ scanner: DataScannerViewController,
                         becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable) {
            complete(nil)
        }
    }
}
