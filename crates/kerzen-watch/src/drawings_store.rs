//! Speicher und Verlauf (Undo/Redo) für alle Chart-Zeichnungen.
//!
//! - Gespeichert in `zeichnungen.json` im Benutzerordner neben `zuletzt.txt`
//!   ([`crate::zuletzt::dir`]), nie im Repo.
//! - Fehlt `zeichnungen.json` beim Start, werden vorhandene horizontale Linien
//!   aus `linien.txt` ([`crate::lines::ManualLines`]) nahtlos als blaue
//!   horizontale Linien übernommen, sodass nichts verloren geht.
//! - War eine vorhandene `zeichnungen.json` nicht lesbar oder defekt, bleibt
//!   die Datei unverändert (`keep_file = true`).
//! - Jede Zeichnung gilt für ihr Symbol über alle Kerzengrößen und alle
//!   Fenster hinweg (wie bisher `linien.txt`).

use std::collections::BTreeMap;
use std::path::Path;

use kw_core::{Drawing, DrawingColor, DrawingShape, LineStyle, StrokeWidth};
use serde::{Deserialize, Serialize};

use crate::lines::ManualLines;
use crate::zuletzt::{dir, formula_mark, marked_formula};

pub const FILE: &str = "zeichnungen.json";
/// Höchstens so viele Zeichnungen je Symbol.
pub const MAX_PER_SYMBOL: usize = 200;
/// Tiefe des Rückgängig-/Wiederholen-Verlaufs.
const MAX_UNDO: usize = 64;
const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileSchema {
    version: u32,
    by_symbol: BTreeMap<String, Vec<Drawing>>,
}

/// Schlüssel wie in der Watchlist (`SPY`, `SPY@ARCA`, `#756733`) oder
/// `_OFFLINE` für flüchtige Test-/Datei-Charts.
fn valid_key(key: &str) -> bool {
    key == "_OFFLINE"
        || kw_ib::select::parse_con_id(key).is_some()
        // Eine Formel mit Kennzeichen in ihrer Normalform (`=SPY/QQQ`).
        || marked_formula(key).is_some_and(|f| formula_mark(&f) == key)
        || (!key.is_empty()
            && key.split('@').count() <= 2
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '@'))
}

/// Alle Zeichnungen über alle Symbole samt Undo-/Redo-Verlauf.
#[derive(Debug, Clone, Default)]
pub struct DrawingStore {
    by_symbol: BTreeMap<String, Vec<Drawing>>,
    next_id: u64,
    undo_stack: Vec<BTreeMap<String, Vec<Drawing>>>,
    redo_stack: Vec<BTreeMap<String, Vec<Drawing>>>,
    /// Vorhandene Datei war nicht lesbar oder beschädigt: nicht überschreiben.
    keep_file: bool,
}

impl DrawingStore {
    /// Liest JSON-Text; ungültige Einträge werden aussortiert und IDs eindeutig
    /// vergeben.
    pub fn parse_json(text: &str) -> Result<DrawingStore, String> {
        let parsed: FileSchema =
            serde_json::from_str(text).map_err(|e| format!("zeichnungen.json ungültig: {e}"))?;
        if parsed.version != VERSION {
            return Err(format!(
                "zeichnungen.json hat nicht unterstützte Version {} (erwartet {VERSION})",
                parsed.version
            ));
        }
        let mut store = DrawingStore {
            next_id: 1,
            ..DrawingStore::default()
        };
        let mut max_id = 0u64;
        for (raw_key, list) in parsed.by_symbol {
            let key = if raw_key == "_OFFLINE" {
                continue;
            } else {
                raw_key.to_ascii_uppercase()
            };
            if !valid_key(&key) {
                continue;
            }
            let mut clean: Vec<Drawing> = Vec::new();
            for mut d in list {
                if !d.is_valid() {
                    continue;
                }
                if clean.len() >= MAX_PER_SYMBOL {
                    break;
                }
                if d.id == 0 || clean.iter().any(|x| x.id == d.id) {
                    max_id = max_id.saturating_add(1);
                    d.id = max_id;
                } else {
                    max_id = max_id.max(d.id);
                }
                clean.push(d);
            }
            if !clean.is_empty() {
                store.by_symbol.insert(key, clean);
            }
        }
        store.next_id = max_id.saturating_add(1).max(1);
        Ok(store)
    }

    /// Übernimmt alte horizontale Linien aus `ManualLines`.
    pub fn from_legacy(legacy: &ManualLines) -> DrawingStore {
        let mut store = DrawingStore {
            next_id: 1,
            ..DrawingStore::default()
        };
        for (key, prices) in legacy.all() {
            for &price in prices {
                let _ = store.add_without_undo(
                    key,
                    DrawingShape::HorizontalLine { price },
                    DrawingColor::Blue,
                    LineStyle::Solid,
                    StrokeWidth::Thin,
                );
            }
        }
        store
    }

    /// Erzeugt hübsches JSON (ohne `_OFFLINE`-Schlüssel).
    pub fn to_json(&self) -> String {
        let by_symbol: BTreeMap<String, Vec<Drawing>> = self
            .by_symbol
            .iter()
            .filter(|(k, v)| k.as_str() != "_OFFLINE" && !v.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let doc = FileSchema {
            version: VERSION,
            by_symbol,
        };
        serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Lädt aus `dir`: erst `zeichnungen.json`, fehlt sie, dann Übernahme aus
    /// `linien.txt`.
    pub fn load_from(dir: &Path) -> DrawingStore {
        let path = dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => match DrawingStore::parse_json(&text) {
                Ok(store) => store,
                Err(e) => {
                    log::warn!("{e}; Datei bleibt unverändert");
                    DrawingStore {
                        next_id: 1,
                        keep_file: true,
                        ..DrawingStore::default()
                    }
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = ManualLines::load_from(dir);
                let mut store = DrawingStore::from_legacy(&legacy);
                if legacy.keep_file() {
                    // `linien.txt` existiert, war aber nicht lesbar: keine
                    // neue `zeichnungen.json` anlegen, damit die Übernahme
                    // beim nächsten Start erneut versucht wird.
                    store.keep_file = true;
                }
                store
            }
            Err(e) => {
                log::warn!(
                    "Zeichnungen nicht lesbar ({}), Datei bleibt unverändert",
                    e.kind()
                );
                DrawingStore {
                    next_id: 1,
                    keep_file: true,
                    ..DrawingStore::default()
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
        kw_ib::local::write_atomic(&dir.join(FILE), self.to_json().as_bytes())
    }

    pub fn load() -> DrawingStore {
        dir().map_or_else(
            || DrawingStore {
                next_id: 1,
                ..DrawingStore::default()
            },
            |d| DrawingStore::load_from(&d),
        )
    }

    pub fn save(&self) {
        let Some(d) = dir() else {
            log::warn!("Kein Ordner für die Zeichnungen");
            return;
        };
        if let Err(e) = self.save_to(&d) {
            log::warn!("Zeichnungen nicht gespeichert: {e}");
        }
    }

    pub fn get(&self, key: &str) -> &[Drawing] {
        self.by_symbol.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn find(&self, key: &str, id: u64) -> Option<&Drawing> {
        self.get(key).iter().find(|d| d.id == id)
    }

    /// `true`, wenn eine bestehende Datei beim Laden unlesbar war und der
    /// Speicher deshalb unvollständig ist.
    pub fn keep_file(&self) -> bool {
        self.keep_file
    }

    /// Kopie des aktuellen Stands als Ausgangspunkt für ein Ziehen (Undo).
    pub fn snapshot(&self) -> BTreeMap<String, Vec<Drawing>> {
        self.by_symbol.clone()
    }

    /// Legt einen vorher gesicherten Stand auf den Rückgängig-Stapel.
    pub fn push_undo(&mut self, before: BTreeMap<String, Vec<Drawing>>) {
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
        self.redo_stack.clear();
    }

    /// Stellt einen Stand vor einem abgebrochenen Live-Ziehen wieder her, ohne
    /// den Rückgängig-Verlauf zu verändern.
    pub fn restore_live(&mut self, before: BTreeMap<String, Vec<Drawing>>) {
        self.by_symbol = before;
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    fn add_without_undo(
        &mut self,
        key: &str,
        shape: DrawingShape,
        color: DrawingColor,
        style: LineStyle,
        width: StrokeWidth,
    ) -> Option<u64> {
        if !valid_key(key) || !shape.is_valid() {
            return None;
        }
        let current_len = self.by_symbol.get(key).map_or(0, Vec::len);
        if current_len >= MAX_PER_SYMBOL {
            return None;
        }
        let id = self.alloc_id();
        self.by_symbol
            .entry(key.to_owned())
            .or_default()
            .push(Drawing {
                id,
                shape,
                color,
                style,
                width,
            });
        Some(id)
    }

    /// Fügt eine neue Zeichnung hinzu und merkt den Stand für Rückgängig.
    pub fn add(
        &mut self,
        key: &str,
        shape: DrawingShape,
        color: DrawingColor,
        style: LineStyle,
        width: StrokeWidth,
    ) -> Option<u64> {
        if !valid_key(key) || !shape.is_valid() {
            return None;
        }
        if self
            .by_symbol
            .get(key)
            .is_some_and(|l| l.len() >= MAX_PER_SYMBOL)
        {
            return None;
        }
        let before = self.snapshot();
        let id = self.add_without_undo(key, shape, color, style, width)?;
        self.push_undo(before);
        Some(id)
    }

    /// Entfernt eine Zeichnung per ID.
    pub fn remove(&mut self, key: &str, id: u64) -> bool {
        let has = self
            .by_symbol
            .get(key)
            .is_some_and(|l| l.iter().any(|d| d.id == id));
        if !has {
            return false;
        }
        let before = self.snapshot();
        if let Some(list) = self.by_symbol.get_mut(key) {
            list.retain(|d| d.id != id);
            if list.is_empty() {
                self.by_symbol.remove(key);
            }
        }
        self.push_undo(before);
        true
    }

    /// Löscht alle Zeichnungen für `key` (mit Rückgängig).
    pub fn clear_symbol(&mut self, key: &str) -> bool {
        if self.get(key).is_empty() {
            return false;
        }
        let before = self.snapshot();
        self.by_symbol.remove(key);
        self.push_undo(before);
        true
    }

    /// Aktualisiert die Geometrie live während eines Ziehens (ohne jeden
    /// Zwischenschritt auf den Undo-Stapel zu legen).
    pub fn update_shape_live(&mut self, key: &str, id: u64, shape: DrawingShape) -> bool {
        if !shape.is_valid() {
            return false;
        }
        let Some(d) = self
            .by_symbol
            .get_mut(key)
            .and_then(|l| l.iter_mut().find(|d| d.id == id))
        else {
            return false;
        };
        if d.shape == shape {
            return false;
        }
        d.shape = shape;
        true
    }

    pub fn set_color(&mut self, key: &str, id: u64, color: DrawingColor) -> bool {
        if self.find(key, id).is_none_or(|d| d.color == color) {
            return false;
        }
        let before = self.snapshot();
        if let Some(d) = self
            .by_symbol
            .get_mut(key)
            .and_then(|l| l.iter_mut().find(|d| d.id == id))
        {
            d.color = color;
        }
        self.push_undo(before);
        true
    }

    pub fn toggle_style(&mut self, key: &str, id: u64) -> Option<LineStyle> {
        let next = self.find(key, id)?.style.toggle();
        let before = self.snapshot();
        if let Some(d) = self
            .by_symbol
            .get_mut(key)
            .and_then(|l| l.iter_mut().find(|d| d.id == id))
        {
            d.style = next;
        }
        self.push_undo(before);
        Some(next)
    }

    pub fn toggle_width(&mut self, key: &str, id: u64) -> Option<StrokeWidth> {
        let next = self.find(key, id)?.width.toggle();
        let before = self.snapshot();
        if let Some(d) = self
            .by_symbol
            .get_mut(key)
            .and_then(|l| l.iter_mut().find(|d| d.id == id))
        {
            d.width = next;
        }
        self.push_undo(before);
        Some(next)
    }

    /// Macht die letzte Zeichenänderung rückgängig.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let cur = std::mem::replace(&mut self.by_symbol, prev);
        self.redo_stack.push(cur);
        true
    }

    /// Stellt eine rückgängig gemachte Änderung wieder her.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let cur = std::mem::replace(&mut self.by_symbol, next);
        self.undo_stack.push(cur);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::DrawAnchor;

    #[test]
    fn json_round_trips_and_skips_offline_key() {
        let mut s = DrawingStore::default();
        let id1 = s
            .add(
                "SPY",
                DrawingShape::HorizontalLine { price: 540.25 },
                DrawingColor::Blue,
                LineStyle::Solid,
                StrokeWidth::Thin,
            )
            .unwrap();
        let id2 = s
            .add(
                "SPY",
                DrawingShape::Trendline {
                    a: DrawAnchor {
                        time: 1_796_000_000,
                        price: 530.0,
                    },
                    b: DrawAnchor {
                        time: 1_796_003_600,
                        price: 545.0,
                    },
                },
                DrawingColor::Amber,
                LineStyle::Dashed,
                StrokeWidth::Medium,
            )
            .unwrap();
        assert_ne!(id1, id2);
        assert!(
            s.add(
                "_OFFLINE",
                DrawingShape::HorizontalLine { price: 100.0 },
                DrawingColor::Gray,
                LineStyle::Solid,
                StrokeWidth::Thin,
            )
            .is_some()
        );
        let json = s.to_json();
        assert!(!json.contains("_OFFLINE"));
        let loaded = DrawingStore::parse_json(&json).unwrap();
        assert_eq!(loaded.get("SPY"), s.get("SPY"));
        assert!(loaded.get("_OFFLINE").is_empty());
    }

    #[test]
    fn drawings_on_a_formula_round_trip_under_its_marked_key() {
        // Schlüssel wie `Pane::drawing_key`: die Formel mit Kennzeichen in
        // ihrer Normalform (Codex Formeln R1).
        let mut s = DrawingStore::default();
        for key in ["=SPY/QQQ", "=(AAPL+MSFT)/2", "=SPY@ARCA/QQQ*10+5"] {
            assert!(
                s.add(
                    key,
                    DrawingShape::HorizontalLine { price: 1.25 },
                    DrawingColor::Blue,
                    LineStyle::Solid,
                    StrokeWidth::Thin,
                )
                .is_some(),
                "{key}"
            );
        }
        let loaded = DrawingStore::parse_json(&s.to_json()).unwrap();
        for key in ["=SPY/QQQ", "=(AAPL+MSFT)/2", "=SPY@ARCA/QQQ*10+5"] {
            assert_eq!(loaded.get(key).len(), 1, "{key}");
        }
        // Ohne Kennzeichen oder nicht in Normalform nicht.
        for key in ["SPY/QQQ", "=spy/qqq", "=SPY / QQQ", "=SPY/"] {
            assert!(
                s.add(
                    key,
                    DrawingShape::HorizontalLine { price: 1.0 },
                    DrawingColor::Blue,
                    LineStyle::Solid,
                    StrokeWidth::Thin,
                )
                .is_none(),
                "{key}"
            );
        }
    }

    #[test]
    fn imports_legacy_linien_txt_when_json_missing() {
        let dir = tempfile::tempdir().unwrap();
        let mut legacy = ManualLines::default();
        legacy.add("SPY", 540.25);
        legacy.add("#756733", 112.5);
        legacy.save_to(dir.path()).unwrap();

        let store = DrawingStore::load_from(dir.path());
        assert_eq!(store.get("SPY").len(), 1);
        assert_eq!(
            store.get("SPY")[0].shape,
            DrawingShape::HorizontalLine { price: 540.25 }
        );
        assert_eq!(store.get("#756733").len(), 1);
    }

    #[test]
    fn corrupt_json_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "{ kaputt").unwrap();
        let store = DrawingStore::load_from(dir.path());
        assert!(store.save_to(dir.path()).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FILE)).unwrap(),
            "{ kaputt"
        );
    }

    #[test]
    fn undo_and_redo_restore_edits_and_clears() {
        let mut s = DrawingStore::default();
        let id = s
            .add(
                "SPY",
                DrawingShape::HorizontalLine { price: 500.0 },
                DrawingColor::Blue,
                LineStyle::Solid,
                StrokeWidth::Thin,
            )
            .unwrap();
        assert!(s.set_color("SPY", id, DrawingColor::Red));
        assert!(s.clear_symbol("SPY"));
        assert!(s.get("SPY").is_empty());

        assert!(s.undo());
        assert_eq!(s.get("SPY").len(), 1);
        assert_eq!(s.get("SPY")[0].color, DrawingColor::Red);

        assert!(s.undo());
        assert_eq!(s.get("SPY")[0].color, DrawingColor::Blue);

        assert!(s.redo());
        assert_eq!(s.get("SPY")[0].color, DrawingColor::Red);
    }

    #[test]
    fn unreadable_legacy_linien_blocks_saving_new_json() {
        let dir = tempfile::tempdir().unwrap();
        // Ein Ordner statt einer Datei erzeugt beim Lesen von `linien.txt`
        // zuverlässig einen Lesefehler ohne Root-/Berechtigungs-Abhängigkeit.
        std::fs::create_dir(dir.path().join(crate::lines::FILE)).unwrap();
        let mut store = DrawingStore::load_from(dir.path());
        assert!(
            store
                .add(
                    "SPY",
                    DrawingShape::HorizontalLine { price: 500.0 },
                    DrawingColor::Blue,
                    LineStyle::Solid,
                    StrokeWidth::Thin,
                )
                .is_some()
        );
        assert!(store.save_to(dir.path()).is_err());
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn newer_file_version_is_rejected_and_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let future = r#"{"version": 99, "by_symbol": {}}"#;
        std::fs::write(dir.path().join(FILE), future).unwrap();
        let store = DrawingStore::load_from(dir.path());
        assert!(store.save_to(dir.path()).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FILE)).unwrap(),
            future
        );
    }
}
