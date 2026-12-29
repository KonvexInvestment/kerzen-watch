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
    #endif

    init(pairing: Pairing) {
        _form = State(initialValue: pairing)
    }

    var body: some View {
        #if os(tvOS)
        HStack(alignment: .center, spacing: 120) {
            introduction.frame(width: 720)
            fields.frame(width: 680)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(60)
        .background(Ink.base.ignoresSafeArea())
        .alert("Verbindung löschen?", isPresented: $confirm, actions: confirmation)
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
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Brand().frame(width: 46, height: 46)
                    .background(Ink.selected, in: RoundedRectangle(cornerRadius: 12))
                Text("kerzen-watch").font(.headline).foregroundStyle(Ink.accent)
            }
            Text(reader.link == nil ? "Mit dem Mac verbinden" : "Mac-Verbindung")
                .font(.largeTitle.bold()).foregroundStyle(Ink.bright)
            if let link = reader.link {
                Label(link.host, systemImage: "desktopcomputer")
                    .font(.callout).foregroundStyle(Ink.accent)
                    .lineLimit(3).minimumScaleFactor(0.7)
                if let info = reader.snapshot?.device {
                    Label(info.title, systemImage: "briefcase").font(.callout)
                        .accessibilityIdentifier("pair.device")
                }
            }
            Text("Auf beiden Geräten Tailscale verbinden. Am Mac in kerzen-watch „Einstellungen“ → „Mobilgeräte verbinden“ öffnen und „Zugriff starten“ wählen.")
                .fixedSize(horizontal: false, vertical: true)
            Text("Mit der iPhone-Tastatur kannst du die Mac-Adresse auch am Apple TV einfügen.")
                .font(.callout)
        }
        .foregroundStyle(Ink.muted)
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 16) {
            address
            code
            if verified && error == nil {
                Label("Mac erreichbar", systemImage: "checkmark.circle.fill")
                    .font(.callout).foregroundStyle(Ink.up)
            } else if let failure = error ?? reader.error {
                Label(failure.localizedDescription, systemImage: "exclamationmark.circle")
                    .font(.callout)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button(action: connect) {
                HStack {
                    if busy { ProgressView().tint(Ink.base) }
                    Text(busy ? "Wird verbunden …" : reader.link == nil ? "Verbinden" : "Neu koppeln")
                        .font(.headline)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 5)
            }
            .buttonStyle(.borderedProminent)
            .disabled(busy || form.host.isEmpty || form.code.isEmpty)
            .accessibilityIdentifier("pair.submit")
            Button("Verbindung testen", systemImage: "network", action: probe)
                .font(.callout)
                .disabled(busy || form.host.isEmpty && reader.link == nil)
                .accessibilityIdentifier("pair.check")
            if reader.link != nil {
                Button("Von diesem Mac trennen", role: .destructive) {
                    confirm = true
                }
                .disabled(busy)
                .padding(.vertical, 6)
            } else {
                Label("Nur Lesezugriff auf Kurslisten und Charts", systemImage: "lock.shield")
                    .font(.footnote)
                    .foregroundStyle(Ink.muted)
            }
        }
    }

    private var address: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Mac-Adresse").font(.subheadline.weight(.semibold))
            TextField("mac.beispiel.ts.net", text: $form.host)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
                .accessibilityIdentifier("pair.host")
        }
    }

    private var code: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Einmalcode").font(.subheadline.weight(.semibold))
            SecureField("8 Ziffern", text: $form.code)
                .keyboardType(.asciiCapableNumberPad)
                .accessibilityIdentifier("pair.code")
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
