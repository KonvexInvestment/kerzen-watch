//! Schlanke, nicht-blockierende Desktop-Benachrichtigung und Ton bei
//! ausgelösten Preis-Alarmen (ohne zusätzliche Abhängigkeiten, im Test
//! deaktiviert).

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Mindestabstand zwischen zwei System-Mitteilungen, damit ein schneller
/// Ausbruch keine Prozessflut erzeugt.
const MIN_NOTIFY_GAP: Duration = Duration::from_secs(2);

static LAST_NOTIFY: Mutex<Option<Instant>> = Mutex::new(None);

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

/// Sendet eine System-Benachrichtigung samt optionalem Ton im Hintergrund.
/// Blockiert nie die Ereignisschleife; in Tests ein No-op.
pub fn send_alert(title: &str, body: &str, enabled: bool) {
    if !enabled || cfg!(test) {
        return;
    }
    let now = Instant::now();
    {
        let mut guard = LAST_NOTIFY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_some_and(|prev| now.duration_since(prev) < MIN_NOTIFY_GAP) {
            return;
        }
        *guard = Some(now);
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\" sound name \"Glass\"",
            escape_applescript(body),
            escape_applescript(title),
        );
        let _ = std::thread::Builder::new()
            .name("kw-notify".into())
            .spawn(move || {
                let _ = std::process::Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .status();
            });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_escaping_strips_controls_and_quotes() {
        assert_eq!(
            escape_applescript("Alarm \"SPY\" \\ 500\nneu"),
            "Alarm \\\"SPY\\\" \\\\ 500 neu"
        );
    }
}
