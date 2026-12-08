#![allow(dead_code)]
//! Eigene waagrechte Linien (Funktion „Optionen im Chart“).
//!
//! - Je Symbol der Watchlist-Schreibweise ([`crate::watchlist::Item::key`],
//!   etwa `SPY`, `SPY@ARCA`, `VX`) eine Liste von Preisen. Sie gelten für
//!   jede Kerzengröße; bei Futures auch über den Wechsel des Kontrakts.
//! - Gespeichert in `linien.txt` neben `zuletzt.txt` ([`crate::zuletzt::dir`]),
//!   eine Linie je Zeile: Symbol, Leerzeichen, Preis, etwa `SPY 540.25`.
//!   Ein Chart über die Kontraktnummer (Gruppe „Depot“) hat den Schlüssel
//!   `#` und Nummer, etwa `#756733 540.25`. Sonst sind Zeilen mit `#`
//!   Kommentar. Das Programm schreibt die Datei bei
//!   jeder Änderung neu, außer sie war da, aber nicht lesbar.
//! - Im Fenster: Alt + Klick (am Mac ⌥ + Klick) in die Fläche setzt eine
//!   Linie auf den Preis an der Maus, gerundet auf den Tick; Alt + Klick
//!   auf eine Linie entfernt sie, ebenso Entf oder die Rücktaste, solange
//!   die Maus auf ihr steht. Ziehen verschiebt sie.

use std::collections::BTreeMap;
use std::path::Path;

use crate::zuletzt::dir;

pub const FILE: &str = "linien.txt";
/// Höchstens so viele Linien je Symbol.
pub const MAX_PER_SYMBOL: usize = 50;

const HEADER: &str = "# kerzen-watch Linien: Symbol und Preis je Zeile, etwa SPY 540.25.\n\
                      # Das Programm schreibt diese Datei bei jeder Änderung neu.\n";

/// Alle eigenen Linien.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManualLines {
    by_symbol: BTreeMap<String, Vec<f64>>,
    /// Die Datei war da, aber nicht lesbar: nicht überschreiben.
    keep_file: bool,
}

/// Ein Symbol in der Schreibweise der Watchlist: Buchstaben, Ziffern,
/// Punkt und höchstens ein `@` vor der Börse.
fn plain_key(key: &str) -> bool {
    kw_ib::select::parse_con_id(key).is_some()
        || (!key.is_empty()
            && key.split('@').count() <= 2
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '@'))
}

/// Kommentar: `#`, aber nicht `#` und Ziffer (Kontraktnummer).
fn comment(line: &str) -> bool {
    line.strip_prefix('#')
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

impl ManualLines {
    /// Liest den Text; unlesbare Zeilen fallen weg (nur ihre Nummer ins Log).
    pub fn parse(text: &str) -> ManualLines {
        let mut lines = ManualLines::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || comment(line) {
                continue;
            }
            let parsed = line
                .split_once(char::is_whitespace)
                .and_then(|(k, p)| Some((k, p.trim().parse::<f64>().ok()?)))
                .filter(|(k, p)| plain_key(k) && p.is_finite());
            match parsed {
                Some((key, price)) => {
                    if !lines.add(&key.to_ascii_uppercase(), price) {
                        log::info!("Linien: Zeile {} doppelt oder zu viele", n + 1);
                    }
                }
                None => log::warn!("Linien: Zeile {} unlesbar, übergangen", n + 1),
            }
        }
        lines
    }

    pub fn to_text(&self) -> String {
        let mut text = HEADER.to_owned();
        for (key, prices) in &self.by_symbol {
            for p in prices {
                text.push_str(&format!("{key} {p}\n"));
            }
        }
        text
    }

    /// Aus `dir`; ohne Datei leer. Ist sie da, aber nicht lesbar, bleibt
    /// sie unverändert.
    pub fn load_from(dir: &Path) -> ManualLines {
        match std::fs::read_to_string(dir.join(FILE)) {
            Ok(text) => ManualLines::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ManualLines::default(),
            Err(e) => {
                log::warn!(
                    "Linien nicht lesbar ({}), Datei bleibt unverändert",
                    e.kind()
                );
                ManualLines {
                    keep_file: true,
                    ..ManualLines::default()
                }
            }
        }
    }

    pub fn save_to(&self, dir: &Path) -> std::io::Result<()> {
        if self.keep_file {
            return Err(std::io::Error::other(
                "die Datei war nicht lesbar und bleibt unverändert",
            ));
        }
        std::fs::create_dir_all(dir)?;
        kw_ib::local::write_atomic(&dir.join(FILE), self.to_text().as_bytes())
    }

    /// Aus dem Ordner des Benutzers.
    pub fn load() -> ManualLines {
        dir().map_or_else(ManualLines::default, |d| ManualLines::load_from(&d))
    }

    /// In den Ordner des Benutzers; ein Fehler kommt nur ins Log.
    pub fn save(&self) {
        let Some(d) = dir() else {
            log::warn!("Kein Ordner für die Linien");
            return;
        };
        if let Err(e) = self.save_to(&d) {
            log::warn!("Linien nicht gespeichert: {e}");
        }
    }

    /// Preise der Linien eines Symbols.
    pub fn get(&self, key: &str) -> &[f64] {
        self.by_symbol.get(key).map_or(&[], Vec::as_slice)
    }

    /// Alle Symbole samt ihren Preisen (für die Übernahme in `zeichnungen.json`).
    pub fn all(&self) -> impl Iterator<Item = (&str, &[f64])> {
        self.by_symbol
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    /// `true`, wenn `linien.txt` vorhanden, aber nicht lesbar war.
    pub fn keep_file(&self) -> bool {
        self.keep_file
    }

    /// Neue Linie; `false`, wenn es sie schon gibt, das Symbol voll oder
    /// der Preis nicht endlich ist.
    pub fn add(&mut self, key: &str, price: f64) -> bool {
        if !price.is_finite() || !plain_key(key) {
            return false;
        }
        let list = self.by_symbol.entry(key.to_owned()).or_default();
        if list.len() >= MAX_PER_SYMBOL || list.contains(&price) {
            return false;
        }
        list.push(price);
        true
    }

    /// Entfernt die Linie Nummer `index`.
    pub fn remove(&mut self, key: &str, index: usize) -> bool {
        let Some(list) = self.by_symbol.get_mut(key) else {
            return false;
        };
        if index >= list.len() {
            return false;
        }
        list.remove(index);
        if list.is_empty() {
            self.by_symbol.remove(key);
        }
        true
    }

    /// Verschiebt die Linie Nummer `index` auf `price`.
    pub fn set(&mut self, key: &str, index: usize, price: f64) -> bool {
        match self.by_symbol.get_mut(key).and_then(|l| l.get_mut(index)) {
            Some(p) if price.is_finite() && *p != price => {
                *p = price;
                true
            }
            _ => false,
        }
    }
}

/// Ziehen einer Linie im Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    /// Symbol und Nummer der Linie.
    pub key: String,
    pub index: usize,
    /// Preis beim Beginn, für den Vergleich beim Loslassen.
    pub start: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_round_trips() {
        let mut l = ManualLines::default();
        assert!(l.add("SPY", 540.25));
        assert!(l.add("SPY", 512.0));
        assert!(l.add("VX", 17.5));
        assert!(!l.add("SPY", 540.25), "doppelt");
        assert!(!l.add("SPY", f64::NAN));
        assert!(!l.add("SP Y", 1.0));
        let text = l.to_text();
        assert!(text.contains("SPY 540.25\nSPY 512\nVX 17.5\n"), "{text}");
        assert_eq!(ManualLines::parse(&text), l);
    }

    #[test]
    fn contract_charts_have_lines_under_their_number() {
        let mut l = ManualLines::default();
        assert!(l.add("#756733", 540.25));
        let text = l.to_text();
        assert!(text.ends_with("#756733 540.25\n"), "{text}");
        assert_eq!(ManualLines::parse(&text).get("#756733"), [540.25]);
        assert!(!l.add("#", 1.0));
        assert!(!l.add("#12a", 1.0));
        assert!(
            ManualLines::parse("#Notiz 1\n# 5 2\n")
                .get("#Notiz")
                .is_empty()
        );
    }

    #[test]
    fn unreadable_lines_are_skipped() {
        let l =
            ManualLines::parse("# Kommentar\nspy 540\nSPY\nSPY abc\nES@CME 6000.25\n\nX  1e400\n");
        assert_eq!(l.get("SPY"), [540.0]);
        assert_eq!(l.get("ES@CME"), [6000.25]);
        assert!(l.get("X").is_empty());
    }

    #[test]
    fn move_and_remove() {
        let mut l = ManualLines::default();
        l.add("SPY", 540.0);
        l.add("SPY", 530.0);
        assert!(l.set("SPY", 0, 541.0));
        assert!(!l.set("SPY", 0, 541.0), "gleich");
        assert!(!l.set("SPY", 5, 1.0));
        assert!(!l.set("QQQ", 0, 1.0));
        assert_eq!(l.get("SPY"), [541.0, 530.0]);
        assert!(l.remove("SPY", 0));
        assert!(l.remove("SPY", 0));
        assert!(!l.remove("SPY", 0));
        assert_eq!(l.to_text(), HEADER);
    }

    #[test]
    fn an_unreadable_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), [0xff, 0xfe, 0x00]).unwrap();
        let l = ManualLines::load_from(dir.path());
        assert!(l.save_to(dir.path()).is_err());
        assert_eq!(
            std::fs::read(dir.path().join(FILE)).unwrap(),
            [0xff, 0xfe, 0x00]
        );
        let empty = tempfile::tempdir().unwrap();
        let mut l = ManualLines::load_from(empty.path());
        l.add("SPY", 1.5);
        l.save_to(empty.path()).unwrap();
        assert_eq!(ManualLines::load_from(empty.path()).get("SPY"), [1.5]);
    }

    #[test]
    fn there_is_a_limit_per_symbol() {
        let mut l = ManualLines::default();
        for i in 0..MAX_PER_SYMBOL {
            assert!(l.add("SPY", i as f64));
        }
        assert!(!l.add("SPY", 1000.0));
        assert!(l.add("QQQ", 1000.0));
    }
}
