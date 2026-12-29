import SwiftUI

struct PairView: View {
    @Environment(Reader.self) private var reader
    @State private var form: Pairing
    @State private var error: ConnectionError?
    @State private var busy = false
    @State private var confirm = false
    @State private var request: Task<Void, Never>?
    #if os(tvOS)
    @State private var verified = false
    @FocusState private var field: String?
    #endif

    init(pairing: Pairing) {
        _form = State(initialValue: pairing)
    }

    var body: some View {
        #if os(tvOS)
        HStack(alignment: .center, spacing: 120) {
            introduction.frame(width: 760)
            fields.frame(width: 640)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(60)
        .background(Ink.base.ignoresSafeArea())
        .defaultFocus($field, "host")
        .alert("Verbindung löschen?", isPresented: $confirm, actions: confirmation)
        // Nach dem Dialog, damit er die Systemfarben behält: Der Akzent ist
        // auf der weißen Fokusfläche nicht lesbar.
        .tint(nil)
        .onChange(of: form.host) {
            verified = false
            error = nil
            request?.cancel()
        }
        .onChange(of: form.code) { error = nil }
        .onDisappear { request?.cancel() }
        #else
        PhonePairing(form: $form, failure: error, busy: busy, submit: connect)
            .onChange(of: form.host) { error = nil }
            .onChange(of: form.code) { error = nil }
            .onDisappear { request?.cancel() }
        #endif
    }

    #if os(tvOS)
    private var introduction: some View {
        VStack(alignment: .leading, spacing: 36) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 10) {
                    Brand().frame(width: 40, height: 40)
                    Text("kerzen-watch").font(TVFont.control).foregroundStyle(Ink.muted)
                }
                Text(reader.link == nil ? "Mit dem Mac verbinden" : "Mac-Verbindung")
                    .font(.system(size: 56, weight: .semibold)).foregroundStyle(Ink.bright)
                if let link = reader.link {
                    Text(link.host)
                        .font(TVFont.body).foregroundStyle(Ink.bright)
                        .lineLimit(3).minimumScaleFactor(0.8)
                    if let info = reader.snapshot?.device {
                        Text(info.title).font(TVFont.control).foregroundStyle(Ink.muted)
                            .accessibilityIdentifier("pair.device")
                    }
                }
            }
            VStack(alignment: .leading, spacing: 18) {
                step(1, "Auf Mac und Apple TV Tailscale verbinden.")
                step(2, "Am Mac in kerzen-watch „Einstellungen“ und dort „Mobilgeräte verbinden“ öffnen.")
                step(3, "„Zugriff starten“ wählen und Adresse und Code hier eingeben.")
            }
            Text("Die Eingabe geht auch mit der iPhone-Tastatur. Der Apple TV liest nur Kurslisten und Charts.")
                .font(TVFont.caption).foregroundStyle(Ink.muted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func step(_ number: Int, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 20) {
            Text("\(number)").monospacedDigit().foregroundStyle(Ink.faint)
            Text(text).foregroundStyle(Ink.bright).fixedSize(horizontal: false, vertical: true)
        }
        .font(TVFont.body)
        .accessibilityElement(children: .combine)
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 24) {
            entry("Mac-Adresse", focus: "host", prompt: "mac.beispiel.ts.net", text: form.host) {
                TextField("mac.beispiel.ts.net", text: $form.host)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .accessibilityIdentifier("pair.host")
            }
            entry("Einmalcode", focus: "code", prompt: "8 Ziffern", text: form.code, secure: true) {
                SecureField("8 Ziffern", text: $form.code)
                    .keyboardType(.asciiCapableNumberPad)
                    .accessibilityIdentifier("pair.code")
            }
            if verified && error == nil {
                Label("Mac erreichbar", systemImage: "checkmark.circle.fill")
                    .font(TVFont.control).foregroundStyle(Ink.up)
            } else if let failure = error ?? reader.error {
                Label(failure.localizedDescription, systemImage: "exclamationmark.circle")
                    .font(TVFont.control)
                    .foregroundStyle(Ink.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 8) {
                Button(action: connect) {
                    HStack(spacing: 14) {
                        if busy { ProgressView() }
                        Text(busy ? "Wird verbunden …" : reader.link == nil ? "Verbinden" : "Neu koppeln")
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(TVButtonStyle(kind: .field, selected: true))
                .disabled(busy || form.host.isEmpty || form.code.isEmpty)
                .accessibilityIdentifier("pair.submit")
                Button(action: probe) { Text("Verbindung testen").frame(maxWidth: .infinity) }
                    .buttonStyle(TVButtonStyle())
                    .disabled(busy || form.host.isEmpty && reader.link == nil)
                    .accessibilityIdentifier("pair.check")
                if reader.link != nil {
                    Button(role: .destructive) { confirm = true } label: {
                        Text("Von diesem Mac trennen").foregroundStyle(Ink.down).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(TVButtonStyle())
                    .disabled(busy)
                }
            }
            .padding(.top, 8)
        }
    }

    private func entry(_ title: String, focus: String, prompt: String, text: String, secure: Bool = false,
                       @ViewBuilder input: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(TVFont.caption).foregroundStyle(Ink.muted)
                .padding(.leading, TVSpace.inset)
            TVField(prompt: prompt, text: text, secure: secure, focused: field == focus) {
                input().focused($field, equals: focus)
            }
        }
    }

    private func probe() {
        guard !busy else { return }
        busy = true
        error = nil
        verified = false
        let host = form.host.isEmpty ? reader.link?.host ?? "" : form.host
        request = Task {
            defer { busy = false }
            do {
                try await MacClient.verifyService(host: host)
                try Task.checkCancellation()
                verified = true
            } catch is CancellationError { return }
            catch { self.error = error as? ConnectionError ?? .network }
        }
    }

    @ViewBuilder private func confirmation() -> some View {
        Button("Verbindung und Kurse löschen", role: .destructive) {
            Task { await reader.disconnect() }
        }
        Button("Abbrechen", role: .cancel) {}
    }

    #endif

    private func connect() {
        guard !busy else { return }
        busy = true
        error = nil
        request = Task {
            defer { busy = false }
            do { try await reader.connect(form) }
            catch is CancellationError { return }
            catch { self.error = error as? ConnectionError ?? .network }
        }
    }
}
