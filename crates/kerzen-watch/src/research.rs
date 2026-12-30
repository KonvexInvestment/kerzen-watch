//! Lokale Research-Notizen. Der Dateiname hängt nur am Ticker, unabhängig
//! von Gruppe und Primärbörse. Lesen, Anlegen und Öffnen sind getrennt.
use crate::watchlist::Item;
use crate::zuletzt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const LIMIT: u64 = 128 * 1024;
const TEMPLATE: &str = "## Bull Case\n\n\n## Bear Case\n\n\n## Prüfpunkte\n\n\n## Quellen\n\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticker(String);

impl Ticker {
    pub fn from_item(item: &Item) -> Option<Self> {
        let s = &item.symbol;
        // Auch für Depotzeilen keine Pfade, Formeln oder Kontraktnummern.
        (s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.len() <= crate::entry::MAX_LEN
            && zuletzt::plain(s))
        .then(|| Self(s.to_ascii_uppercase()))
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    fn file_name(&self) -> String {
        // Unter Windows sind Gerätenamen auch mit Erweiterung reserviert.
        let name = self.name();
        let base = name.split('.').next().unwrap_or(name);
        let reserved = matches!(base, "AUX" | "CON" | "PRN" | "NUL")
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && base.as_bytes()[3].is_ascii_digit());
        if reserved {
            format!("_{name}.md")
        } else {
            format!("{name}.md")
        }
    }

    fn path(&self) -> Result<PathBuf, &'static str> {
        zuletzt::dir()
            .map(|d| d.join("research").join(self.file_name()))
            .ok_or("Der Benutzerordner ist nicht verfügbar.")
    }

    pub fn load(&self) -> Result<Option<String>, &'static str> {
        read(&self.path()?)
    }

    pub fn edit(&self) -> Result<(), &'static str> {
        let p = self.path()?;
        ensure_note(&p, self.name())?;
        open_editor(&p)
    }
}

/// Nur Dateinamen, niemals der Inhalt der übrigen Notizen. Einmal pro
/// Ansicht und nach Rückkehr vom Editor, nicht bei jedem Kursupdate.
#[derive(Default)]
pub struct Index(std::cell::OnceCell<std::collections::HashSet<std::ffi::OsString>>);

impl Index {
    #[cfg(test)]
    pub fn example() -> Self {
        Self(std::cell::OnceCell::from(std::collections::HashSet::from(
            ["ALFA.md", "GAMMA.md"].map(std::ffi::OsString::from),
        )))
    }
    pub fn contains(&self, ticker: &Ticker) -> bool {
        let names = self.0.get_or_init(|| {
            zuletzt::dir()
                .and_then(|d| std::fs::read_dir(d.join("research")).ok())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|f| f.file_type().is_ok_and(|ty| ty.is_file()))
                .map(|f| f.file_name())
                .collect()
        });
        names.contains(std::ffi::OsStr::new(&ticker.file_name()))
    }
}

fn regular(path: &Path) -> Result<bool, &'static str> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err("Bitte eine reguläre Markdown-Datei verwenden."),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Auf die Notiz kann nicht zugegriffen werden."),
    }
}

fn read(path: &Path) -> Result<Option<String>, &'static str> {
    if !regular(path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "Die Notiz konnte nicht gelesen werden.")?;
    if bytes.len() as u64 > LIMIT {
        return Err("Für die Vorschau ist diese Datei zu groß. Bitte im Editor öffnen.");
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "Die Datei im Editor als UTF-8 speichern.")
}

fn ensure_note(path: &Path, symbol: &str) -> Result<(), &'static str> {
    if regular(path)? {
        return Ok(());
    }
    let folder = path.parent().ok_or("Ordner nicht verfügbar.")?;
    std::fs::create_dir_all(folder)
        .map_err(|_| "Der Research-Ordner konnte nicht angelegt werden.")?;
    let mut f = std::fs::File::create_new(path)
        .map_err(|_| "Datei konnte nicht angelegt werden. Bitte neu laden.")?;
    write!(f, "# {symbol}\n\n{TEMPLATE}")
        .map_err(|_| "Die Vorlage konnte nicht gespeichert werden.")
}

fn open_editor(path: &Path) -> Result<(), &'static str> {
    #[cfg(target_os = "macos")]
    let command = Command::new("/usr/bin/open")
        .arg("-e")
        .arg(path)
        .status()
        .map(|s| s.success());
    #[cfg(windows)]
    let command = Command::new("notepad.exe").arg(path).spawn().map(|_| true);
    #[cfg(not(any(windows, target_os = "macos")))]
    let command = Command::new("xdg-open").arg(path).spawn().map(|_| true);
    if command.unwrap_or(false) {
        Ok(())
    } else {
        Err("Der Texteditor konnte nicht geöffnet werden.")
    }
}

/// Nur eigenständige Markdown-Links mit HTTPS. Keine Shell und keine
/// automatisch geladenen Inhalte. Der Zielhost wird neben dem Namen gezeigt.
pub fn source(line: &str) -> Option<(&str, &str, &str)> {
    let (label, url) = line
        .strip_prefix('[')?
        .strip_suffix(')')?
        .split_once("](")?;
    let host = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    if label.trim().is_empty()
        || host.is_empty()
        || !host.contains('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || url.len() > 4096
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\' | '<' | '>'))
    {
        return None;
    }
    Some((label, host, url))
}

pub fn open_source(line: &str) -> Result<(), &'static str> {
    let (_, _, url) = source(line).ok_or("Kein gültiger HTTPS-Link.")?;
    #[cfg(target_os = "macos")]
    let command = Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map(|s| s.success());
    #[cfg(windows)]
    let command = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .map(|_| true);
    #[cfg(not(any(windows, target_os = "macos")))]
    let command = Command::new("xdg-open").arg(url).spawn().map(|_| true);
    if command.unwrap_or(false) {
        Ok(())
    } else {
        Err("Die Quelle konnte nicht geöffnet werden.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_tickers_share_notes_across_groups_and_exchanges() {
        let name = |s: &str| Ticker::from_item(&Item::parse(s).unwrap()).map(|x| x.file_name());
        assert_eq!(name("abc"), name("ABC@NYSE"));
        assert_eq!(name("BRK.B").as_deref(), Some("BRK.B.md"));
        assert_eq!(name("CON").as_deref(), Some("_CON.md"));
        assert_eq!(name("#12345"), None);
        assert_eq!(name("=SPY/QQQ"), None);
        for bad in ["..", "A/B", r"A\B", "A:evil", ".x", "A\n", "a;rm"] {
            assert!(
                Ticker::from_item(&Item {
                    symbol: bad.into(),
                    exchange: None
                })
                .is_none()
            )
        }
    }

    #[test]
    fn preview_never_writes_and_creation_never_replaces_any_notes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("research/ABC.md");
        assert_eq!(read(&p).unwrap(), None);
        assert!(!p.parent().unwrap().exists());
        ensure_note(&p, "ABC").unwrap();
        let note = read(&p).unwrap().unwrap();
        assert!(note.contains("## Bull Case") && note.contains("## Bear Case"));
        let custom = "## Eigene These\nÜberraschung";
        std::fs::write(&p, custom).unwrap();
        ensure_note(&p, "ABC").unwrap();
        assert_eq!(read(&p).unwrap().as_deref(), Some(custom));
        for content in [vec![255], vec![65; LIMIT as usize + 1]] {
            std::fs::write(&p, &content).unwrap();
            assert!(read(&p).is_err());
            ensure_note(&p, "ABC").unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), content);
        }
        assert!(read(d.path()).is_err());
        assert!(ensure_note(d.path(), "ABC").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn no_following_links_to_unrelated_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("ABC.md");
        std::os::unix::fs::symlink(d.path().join("other"), &p).unwrap();
        assert!(read(&p).is_err() && ensure_note(&p, "ABC").is_err());
    }

    #[test]
    fn links_require_an_explicit_https_destination() {
        let line = "[Bericht](https://example.org/a?b=1&c=2#page=9)";
        assert_eq!(
            source(line),
            Some((
                "Bericht",
                "example.org",
                "https://example.org/a?b=1&c=2#page=9"
            ))
        );
        for url in [
            "file:///tmp/x",
            "javascript:alert(1)",
            "https://a.org@b.org",
            "https://x.org/a b",
            "/tmp/x",
            "http://a.org",
            "https:///abc",
        ] {
            assert!(source(&format!("[Bericht]({url})")).is_none());
        }
    }
}
