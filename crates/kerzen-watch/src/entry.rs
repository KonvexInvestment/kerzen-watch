//! Eingabe im Fenster: Symbol oder Kerzengröße tippen, Enter wechselt.
//!
//! - Beginnt die Eingabe mit einem Buchstaben, ist sie ein Symbol (`VX`,
//!   `RTY`, `SPY`); mit einer Ziffer eine Kerzengröße: `1`, `5`, `15`,
//!   `30`, `60`, `240` (Minuten) oder mit Einheit `1m` … `30m`, `1h`,
//!   `4h`, `1d`, `1w`. Wie bei TradingView; einzelne Buchstaben für
//!   Kerzengrößen gingen nicht, weil sie auch Symbole sind (etwa `F`, `D`,
//!   `W`). Die Leiste oben links im Fenster wechselt dasselbe per Klick
//!   ([`kw_core::toolbar`]).
//! - Escape bricht ab, die Rücktaste löscht ein Zeichen. Eine ungültige
//!   Eingabe bleibt stehen und ist als ungültig markiert.

use kw_core::BarSize;

/// Höchstens so viele Zeichen.
pub const MAX_LEN: usize = 12;

/// Was die Eingabe verlangt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    Symbol(String),
    BarSize(BarSize),
    /// Aus der Watchlist ([`crate::watchlist`]): Symbol mit Börse.
    Listed {
        symbol: String,
        exchange: Option<String>,
    },
}

/// Liest eine fertige Eingabe; `None`, wenn sie nichts davon ist.
pub fn parse(text: &str) -> Option<Wish> {
    let text = text.trim().to_ascii_lowercase();
    let first = text.chars().next()?;
    if first.is_ascii_digit() {
        let bar_size = match text.as_str() {
            "1" | "1m" => BarSize::M1,
            "5" | "5m" => BarSize::M5,
            "15" | "15m" => BarSize::M15,
            "30" | "30m" => BarSize::M30,
            "60" | "60m" | "1h" => BarSize::H1,
            "240" | "240m" | "4h" => BarSize::H4,
            "1d" => BarSize::D1,
            "1w" => BarSize::W1,
            _ => return None,
        };
        return Some(Wish::BarSize(bar_size));
    }
    let symbol_char = |c: char| c.is_ascii_alphanumeric() || c == '.';
    (first.is_ascii_alphabetic() && text.chars().all(symbol_char))
        .then(|| Wish::Symbol(text.to_ascii_uppercase()))
}

/// Laufende Eingabe.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entry {
    text: String,
    invalid: bool,
}

impl Entry {
    /// `true`, solange etwas getippt ist.
    pub fn is_active(&self) -> bool {
        !self.text.is_empty()
    }

    /// Hängt getippten Text an, Buchstaben als Großbuchstaben. Jedes
    /// sichtbare Zeichen bleibt stehen, auch ein unpassendes, damit `1,5`
    /// nicht still zu `15` wird (Codex Alltag R1); Enter weist es dann ab.
    /// `true`, wenn sich etwas geändert hat.
    pub fn type_text(&mut self, typed: &str) -> bool {
        let mut changed = false;
        for c in typed.chars() {
            if c.is_control() || c.is_whitespace() || self.text.chars().count() >= MAX_LEN {
                continue;
            }
            self.text.push(c.to_ascii_uppercase());
            self.invalid = false;
            changed = true;
        }
        changed
    }

    pub fn backspace(&mut self) -> bool {
        self.invalid = false;
        self.text.pop().is_some()
    }

    pub fn cancel(&mut self) -> bool {
        self.invalid = false;
        !std::mem::take(&mut self.text).is_empty()
    }

    /// Enter: Gültiges leert die Eingabe und kommt zurück; Ungültiges
    /// bleibt stehen und wird markiert.
    pub fn submit(&mut self) -> Option<Wish> {
        if self.text.is_empty() {
            return None;
        }
        match parse(&self.text) {
            Some(wish) => {
                self.text.clear();
                self.invalid = false;
                Some(wish)
            }
            None => {
                self.invalid = true;
                None
            }
        }
    }

    /// Text im Bild, solange etwas getippt ist.
    pub fn overlay_text(&self) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        Some(if self.invalid {
            format!("Eingabe: {} – ungültig", self.text)
        } else {
            format!("Eingabe: {}", self.text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_are_bar_sizes_and_letters_symbols() {
        for (text, bar_size) in [
            ("1", BarSize::M1),
            ("5", BarSize::M5),
            ("15", BarSize::M15),
            ("60", BarSize::H1),
            ("1M", BarSize::M1),
            ("15m", BarSize::M15),
            ("1H", BarSize::H1),
            ("30", BarSize::M30),
            ("240", BarSize::H4),
            ("4h", BarSize::H4),
            ("1D", BarSize::D1),
            ("1w", BarSize::W1),
        ] {
            assert_eq!(parse(text), Some(Wish::BarSize(bar_size)), "{text}");
        }
        for text in ["vx", "RTY", "F", "BRK.B", "H", "D", "W"] {
            assert_eq!(
                parse(text),
                Some(Wish::Symbol(text.to_ascii_uppercase())),
                "{text}"
            );
        }
        for text in ["", "2", "45", "2d", "1mo", "5x", ".A", "A-B"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn typing_enter_and_escape() {
        let mut e = Entry::default();
        assert!(!e.is_active());
        assert_eq!(e.overlay_text(), None);
        assert!(e.type_text("v"));
        assert!(e.type_text("x"));
        assert!(!e.type_text(" "), "Leerzeichen zählt nicht");
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: VX"));
        assert_eq!(e.submit(), Some(Wish::Symbol("VX".into())));
        assert!(!e.is_active());
        // Ungültig: bleibt stehen, bis korrigiert.
        e.type_text("7");
        assert_eq!(e.submit(), None);
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: 7 – ungültig"));
        assert!(e.backspace());
        assert!(e.type_text("5"));
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: 5"));
        assert_eq!(e.submit(), Some(Wish::BarSize(BarSize::M5)));
        e.type_text("1,5");
        assert_eq!(e.submit(), None);
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: 1,5 – ungültig"));
        e.cancel();
        e.type_text("ABC");
        assert!(e.cancel());
        assert!(!e.cancel());
        assert_eq!(e.submit(), None);
    }

    #[test]
    fn the_entry_has_a_limit() {
        let mut e = Entry::default();
        e.type_text(&"A".repeat(40));
        assert_eq!(
            e.overlay_text().unwrap(),
            format!("Eingabe: {}", "A".repeat(MAX_LEN))
        );
    }
}
