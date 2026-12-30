//! Schlanke, nicht-blockierende Desktop-Benachrichtigung und Ton bei
//! ausgelösten Preis-Alarmen (ohne zusätzliche Abhängigkeiten, im Test
//! deaktiviert).
//!
//! - macOS: `osascript` mit `display notification` und Ton „Glass“.
//! - Windows: eine Toast-Mitteilung über die mitgelieferte Windows
//!   PowerShell (WinRT `ToastNotificationManager`, Absender „Windows
//!   PowerShell“) mit dem Standard-Ton der Mitteilungen. Das Skript ist fest;
//!   Titel und Text stehen XML-maskiert in einem XML, das nur als Base64
//!   (UTF-8) im Skript steht und dort erst zur Laufzeit dekodiert wird. So
//!   wird kein Zeichen einer Notiz zu Quelltext, auch keine typografischen
//!   Anführungszeichen, die PowerShell wie `'` behandelt (Codex Abschluss
//!   R1). Das Skript geht als `-EncodedCommand` (UTF-16LE, Base64) ohne
//!   Konsolenfenster hinüber.
//! - Andere Systeme: nichts (der Toast im Fenster bleibt).

use std::time::{Duration, Instant};

/// Längster Text einer System-Mitteilung in Zeichen: Notizen haben keine
/// Grenze, die Befehlszeile unter Windows aber höchstens 32 767 Zeichen
/// (Codex Abschluss R2). Länger zeigt das System ohnehin nicht.
const MAX_NOTIFY_CHARS: usize = 400;

/// `text`, höchstens [`MAX_NOTIFY_CHARS`] Zeichen, gekürzt mit `…`.
fn bounded(text: &str) -> String {
    if text.chars().count() <= MAX_NOTIFY_CHARS {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(MAX_NOTIFY_CHARS - 1).collect();
    out.push('…');
    out
}

/// Mindestabstand zwischen zwei System-Mitteilungen, damit ein schneller
/// Ausbruch keine Prozessflut erzeugt.
const MIN_NOTIFY_GAP: Duration = Duration::from_secs(2);

/// Meldungen ausgelöster Alarme auf dem Weg zum System. Was innerhalb von
/// [`MIN_NOTIFY_GAP`] nach der letzten Mitteilung dazukommt, wartet und geht
/// danach gemeinsam hinaus, was nicht hineinpasst, mit der nächsten; keine
/// Meldung fällt weg.
#[derive(Debug, Default)]
pub struct Outbox {
    last: Option<Instant>,
    waiting: Vec<String>,
}

impl Outbox {
    pub fn push(&mut self, messages: impl IntoIterator<Item = String>) {
        self.waiting.extend(messages);
    }

    /// Text der nächsten Mitteilung, sobald sie hinaus darf.
    pub fn take(&mut self, now: Instant) -> Option<String> {
        if self.waiting.is_empty() || self.deadline().is_some_and(|d| now < d) {
            return None;
        }
        self.last = Some(now);
        // So viele, wie ungekürzt in eine Mitteilung passen; der Rest folgt.
        let mut length = "999 Alarme: ".len();
        let fit = self.waiting.iter().take_while(|m| {
            length += m.chars().count() + 2;
            length <= MAX_NOTIFY_CHARS
        });
        let count = fit.count().max(1);
        let mut messages: Vec<String> = self.waiting.drain(..count).collect();
        if count == 1 {
            return messages.pop();
        }
        Some(format!("{count} Alarme: {}", messages.join("; ")))
    }

    /// Wann wartende Meldungen hinaus dürfen; `None`, wenn keine warten oder
    /// noch nie eine hinausging.
    pub fn deadline(&self) -> Option<Instant> {
        self.last
            .filter(|_| !self.waiting.is_empty())
            .map(|last| last + MIN_NOTIFY_GAP)
    }

    /// Verwirft wartende Meldungen (Ton und Mitteilungen ausgeschaltet).
    pub fn clear(&mut self) {
        self.waiting.clear();
    }
}

/// Escape für AppleScript-Zeichenketten (`\` und `"`, Zeilenumbrüche entfernen).
#[cfg(any(target_os = "macos", test))]
fn escape_applescript(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// XML-Maskierung für den Text einer Windows-Mitteilung; Steuerzeichen
/// fallen weg, Zeilenumbrüche werden Leerzeichen.
#[cfg(any(windows, test))]
fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// AppUserModelID der mitgelieferten Windows PowerShell: als Absender der
/// Mitteilung ohne eigene Registrierung des Programms nutzbar.
#[cfg(any(windows, test))]
const POWERSHELL_APP_ID: &str =
    r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

/// PowerShell-Skript, das eine Toast-Mitteilung mit `title` und `body`
/// zeigt. Das XML steht nur als Base64 darin (Zeichen `A–Z a–z 0–9 + / =`).
#[cfg(any(windows, test))]
fn windows_toast_script(title: &str, body: &str) -> String {
    let xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio src=\"ms-winsoundevent:Notification.Default\"/></toast>",
        escape_xml(&bounded(title)),
        escape_xml(&bounded(body)),
    );
    let data = base64(xml.as_bytes());
    format!(
        "$ErrorActionPreference='Stop';\
         [void][Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime];\
         [void][Windows.Data.Xml.Dom.XmlDocument,Windows.Data.Xml.Dom.XmlDocument,ContentType=WindowsRuntime];\
         $x=New-Object Windows.Data.Xml.Dom.XmlDocument;\
         $x.LoadXml([System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{data}')));\
         $t=[Windows.UI.Notifications.ToastNotification]::new($x);\
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{POWERSHELL_APP_ID}').Show($t)"
    )
}

/// Base64 (Standardalphabet, mit `=`) der UTF-16LE-Bytes von `script`, wie
/// PowerShell es für `-EncodedCommand` erwartet.
#[cfg(any(windows, test))]
fn encode_powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

/// Base64 (Standardalphabet, mit `=`).
#[cfg(any(windows, test))]
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (i, s) in sextets.iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[*s as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Startet `powershell.exe` ohne Konsolenfenster mit dem Toast-Skript und
/// wartet (im eigenen Thread) auf das Ende; Fehler landen nur im Log.
#[cfg(windows)]
fn show_windows_toast(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`: kein aufblitzendes Konsolenfenster.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let encoded = encode_powershell(&windows_toast_script(title, body));
    let _ = std::thread::Builder::new()
        .name("kw-notify".into())
        .spawn(move || {
            let status = std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-WindowStyle",
                    "Hidden",
                    "-EncodedCommand",
                    &encoded,
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            match status {
                Ok(s) if s.success() => {}
                Ok(s) => log::warn!("Windows-Mitteilung: PowerShell endete mit {s}"),
                Err(e) => log::warn!("Windows-Mitteilung: PowerShell nicht startbar: {e}"),
            }
        });
}

/// Sendet eine System-Benachrichtigung samt Ton im Hintergrund.
/// Blockiert nie die Ereignisschleife; in Tests ein No-op.
/// Den Abstand zwischen zwei Mitteilungen hält [`Outbox`].
pub fn send_alert(title: &str, body: &str) {
    if cfg!(test) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\" sound name \"Glass\"",
            escape_applescript(&bounded(body)),
            escape_applescript(&bounded(title)),
        );
        let _ = std::thread::Builder::new()
            .name("kw-notify".into())
            .spawn(move || {
                let _ = std::process::Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .status();
            });
    }
    #[cfg(windows)]
    {
        show_windows_toast(title, body);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (title, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_within_the_gap_go_out_together_afterwards() {
        let t0 = Instant::now();
        let after = |ms| t0 + Duration::from_millis(ms);
        let mut out = Outbox::default();
        assert_eq!(out.take(t0), None);
        out.push(["A".to_owned()]);
        assert_eq!(out.take(t0).as_deref(), Some("A"));
        assert_eq!(out.deadline(), None);
        out.push(["B".to_owned()]);
        out.push(["C".to_owned(), "D".to_owned()]);
        assert_eq!(out.take(after(500)), None);
        assert_eq!(out.deadline(), Some(after(2000)));
        assert_eq!(out.take(after(2000)).as_deref(), Some("3 Alarme: B; C; D"));
        // Lange Notizen: nur ganze Meldungen, der Rest kommt danach.
        out.push((0..5).map(|i| format!("{i}{}", "x".repeat(130))));
        let mut seen = String::new();
        for (k, ms) in [4000, 6000, 8000].into_iter().enumerate() {
            let text = out.take(after(ms)).unwrap();
            assert!(text.chars().count() <= MAX_NOTIFY_CHARS, "{k}");
            seen += &text;
        }
        assert!((0..5).all(|i| seen.contains(&format!("{i}{}", "x".repeat(130)))));
        assert_eq!(out.deadline(), None);
        // Ausgeschaltet: Wartendes verfällt.
        out.push(["E".to_owned()]);
        out.clear();
        assert_eq!(out.take(after(19000)), None);
    }

    #[test]
    fn applescript_escaping_strips_controls_and_quotes() {
        assert_eq!(
            escape_applescript("Alarm \"SPY\" \\ 500\nneu"),
            "Alarm \\\"SPY\\\" \\\\ 500 neu"
        );
    }

    #[test]
    fn windows_toast_text_is_xml_escaped() {
        assert_eq!(
            escape_xml("A&B <C> \"d\" 'e'\nf\u{7}"),
            "A&amp;B &lt;C&gt; &quot;d&quot; &apos;e&apos; f"
        );
    }

    #[test]
    fn windows_toast_script_carries_text_only_as_data() {
        // Typografische Anführungszeichen gelten in PowerShell als `'`/`"`.
        let body = "Notiz: don\u{2019}t \u{2018}x\u{2019} \u{201C}y\u{201D} '; Remove-Item x; '";
        let a = windows_toast_script("kerzen-watch", body);
        let b = windows_toast_script("kerzen-watch", "SPY ▲ 506.30");
        // Das Skript ist reines ASCII, und die einzigen `'` begrenzen
        // `Stop`, die Base64-Daten und die AppUserModelID.
        assert!(a.is_ascii(), "kein Zeichen der Notiz im Quelltext");
        assert_eq!(a.matches('\'').count(), 6);
        assert!(!a.contains("Remove-Item"));
        // Bis auf die Daten sind beide Skripte gleich.
        let strip = |s: &str| {
            let (head, rest) = s.split_once("FromBase64String('").unwrap();
            let (_, tail) = rest.split_once('\'').unwrap();
            format!("{head}{tail}")
        };
        assert_eq!(strip(&a), strip(&b));
        assert!(a.contains(POWERSHELL_APP_ID));
        // Die Daten sind das maskierte XML in UTF-8.
        let data = a
            .split_once("FromBase64String('")
            .and_then(|(_, r)| r.split_once('\''))
            .map(|(d, _)| d)
            .unwrap();
        assert!(
            data.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
        );
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>kerzen-watch</text><text>{}</text>\
             </binding></visual><audio src=\"ms-winsoundevent:Notification.Default\"/></toast>",
            escape_xml(body)
        );
        assert_eq!(data, base64(xml.as_bytes()));
    }

    #[test]
    fn long_notes_stay_below_the_windows_command_line_limit() {
        // Schlimmster Fall: jedes Zeichen wird zu `&apos;` (6 Zeichen).
        let note = "'".repeat(20_000);
        let encoded = encode_powershell(&windows_toast_script("kerzen-watch", &note));
        // Befehl samt Schaltern deutlich unter 32 767 Zeichen.
        assert!(encoded.len() < 30_000, "{}", encoded.len());
        assert_eq!(bounded(&note).chars().count(), MAX_NOTIFY_CHARS);
        assert!(bounded(&note).ends_with('…'));
        assert_eq!(bounded("kurz"), "kurz");
    }

    #[test]
    fn powershell_encoding_is_base64_of_utf16le() {
        // Bekannte Werte: "a" → UTF-16LE 61 00 → "YQA=", "ab" → "YQBiAA==",
        // "abc" → 61 00 62 00 63 00 → "YQBiAGMA".
        assert_eq!(encode_powershell(""), "");
        assert_eq!(encode_powershell("a"), "YQA=");
        assert_eq!(encode_powershell("ab"), "YQBiAA==");
        assert_eq!(encode_powershell("abc"), "YQBiAGMA");
        // Nicht-ASCII: "ä" = U+00E4 → E4 00 → "5AA=".
        assert_eq!(encode_powershell("ä"), "5AA=");
        // Bytes direkt: "Man" → "TWFu", "Ma" → "TWE=", "M" → "TQ==".
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    /// Zeigt unter Windows eine echte Mitteilung (nur von Hand:
    /// `cargo test -p kerzen-watch -- --ignored --nocapture windows_toast_live`).
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn windows_toast_live() {
        let encoded = encode_powershell(&windows_toast_script(
            "kerzen-watch",
            "Test-Alarm: SPY ▲ 506.30 (Ziel 506.25) \u{2019}Notiz\u{2019}",
        ));
        let status = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .status()
            .expect("powershell.exe startet");
        assert!(status.success(), "PowerShell endete mit {status}");
    }
}
