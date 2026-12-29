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
    @FocusState private var focus: Field?
    private enum Field { case address, code }

    private var ready: Bool {
        !busy && !form.host.isEmpty && Pairing.validCode(form.code.filter { !$0.isWhitespace })
    }

    var body: some View {
        GeometryReader { geo in
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    if reader.pairing != nil {
                        Button("Abbrechen") { dismiss() }
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    }
                    HStack(spacing: 10) {
                        Brand().frame(width: 50, height: 50)
                            .background(Ink.selected, in: .rect(cornerRadius: 15))
                        Text("kerzen-watch").font(.system(.title2, design: .rounded, weight: .bold))
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Text(reader.link == nil ? "Mit dem Mac verbinden" : "Neu koppeln")
                            .font(.system(.largeTitle, design: .rounded, weight: .bold))
                            .fixedSize(horizontal: false, vertical: true)
                        Text("Verbinde beide Geräte mit Tailscale. Öffne kerzen-watch am Mac und wähle unter **⌘⇧K** „Zugriff starten“ oder „Neuer Code“.")
                            .foregroundStyle(Ink.muted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if DataScannerViewController.isSupported {
                        Button {
                            focus = nil
                            Task { await scanIfAllowed() }
                        } label: {
                            Label("QR-Code scannen", systemImage: "qrcode.viewfinder")
                                .font(.headline).frame(maxWidth: .infinity, minHeight: 40)
                        }
                        .buttonStyle(.bordered)
                        .accessibilityIdentifier("pair.scan")
                    } else {
                        Label("QR-Code mit der Kamera öffnen oder Adresse und Code eingeben.", systemImage: "qrcode.viewfinder")
                            .font(.subheadline).foregroundStyle(Ink.accent)
                    }
                    VStack(spacing: 0) {
                        VStack(alignment: .leading, spacing: 7) {
                            Text("Mac-Adresse").font(.caption.weight(.medium)).foregroundStyle(Ink.muted)
                            TextField("mac.beispiel.ts.net", text: $form.host)
                                .autocorrectionDisabled().textInputAutocapitalization(.never)
                                .keyboardType(.URL).submitLabel(.next)
                                .focused($focus, equals: .address)
                                .onSubmit { focus = .code }
                                .accessibilityIdentifier("pair.host")
                        }
                        .padding(16)
                        Divider().padding(.leading, 16)
                        VStack(alignment: .leading, spacing: 7) {
                            Text("Einmalcode").font(.caption.weight(.medium)).foregroundStyle(Ink.muted)
                            SecureField("8 Ziffern", text: $form.code)
                                .keyboardType(.asciiCapableNumberPad)
                                .textContentType(.oneTimeCode)
                                .focused($focus, equals: .code)
                                .onSubmit { if ready { pair() } }
                                .accessibilityIdentifier("pair.code")
                        }
                        .padding(16)
                    }
                    .panel()
                    if let error = failure ?? (reader.link == nil ? reader.error : nil) {
                        Label(error.localizedDescription, systemImage: "exclamationmark.circle")
                            .font(.callout).foregroundStyle(Ink.warning)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    VStack(alignment: .leading, spacing: 14) {
                        Button(action: pair) {
                            HStack {
                                if busy { ProgressView().tint(Ink.base) }
                                Text(busy ? "Wird verbunden …" : reader.link == nil ? "Verbinden" : "Neu koppeln")
                                if !busy { Image(systemName: "arrow.right") }
                            }
                            .font(.headline).frame(maxWidth: .infinity, minHeight: 39)
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(!ready)
                        .accessibilityIdentifier("pair.submit")
                        Label("Nur Lesezugriff auf Kurslisten und Charts", systemImage: "lock.shield")
                            .font(.footnote).foregroundStyle(Ink.muted)
                    }
                }
                .frame(maxWidth: 470)
                .padding(.horizontal, 24).padding(.vertical, 30)
                .frame(maxWidth: .infinity, minHeight: geo.size.height)
                .disabled(busy)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(PhoneBackground())
        .alert("Bisherige Verbindung ersetzen?", isPresented: $replace) {
            Button("Neu koppeln", role: .destructive, action: submit)
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Beim Wechsel werden der lokale Verlauf und die Favoriten gelöscht. Prüfe vorher die Mac-Adresse. Eine Depotfreigabe bleibt an die alte Kopplung gebunden.")
        }
        .alert("Kamera nicht verfügbar", isPresented: $scannerUnavailable) {
            Button("OK") {}
        } message: {
            Text("Gib die Adresse und den Einmalcode ein oder erlaube den Kamerazugriff in den Einstellungen.")
        }
        .sheet(isPresented: $scan) {
            PairingScanner { invite in
                scan = false
                if let invite { form = invite }
                else { scannerUnavailable = true }
            }
        }
    }

    private func pair() {
        focus = nil
        if reader.link == nil { submit() }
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
