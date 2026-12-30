//! Eingabe im Fenster: Symbol oder Kerzengröße tippen, Enter wechselt.
//!
//! - Beginnt die Eingabe mit einem Buchstaben, ist sie ein Symbol (`VX`,
//!   `RTY`, `SPY`); mit einer Ziffer eine Kerzengröße: `1`, `5`, `15`,
//!   `30`, `60`, `240` (Minuten) oder mit Einheit `1m` … `30m`, `1h`,
//!   `4h`, `1d`, `1w`. Einzelne Buchstaben für
//!   Kerzengrößen gingen nicht, weil sie auch Symbole sind (etwa `F`, `D`,
//!   `W`). Die Leiste oben links im Fenster wechselt dasselbe per Klick
//!   ([`kw_core::toolbar`]).
//! - `#` und ein Name wählt die Gruppe der Watchlist, in die `+` aufnimmt,
//!   etwa `#Ideen`; gibt es sie nicht, wird sie angelegt
//!   ([`crate::watchlist::Watchlist::select_group`]). `#` und nur Ziffern
//!   öffnet den Kontrakt mit dieser Nummer (conId), etwa `#756733`.
//! - Tickersuche (Paket 2): Zu einem getippten Symbol fragt die App IB
//!   nach passenden Kontrakten ([`kw_ib::search`]); die Treffer stehen
//!   unter der Eingabe. ↓/↑ wählt einen, Enter öffnet ihn; ohne Auswahl
//!   öffnet Enter das Symbol wie getippt. Treffer gelten nur für den Text,
//!   zu dem sie gesucht wurden.
//! - Escape bricht ab, die Rücktaste löscht ein Zeichen. Eine ungültige
//!   Eingabe bleibt stehen und ist als ungültig markiert.

use kw_core::raster::Grid;
use kw_core::{BarSize, Formula, Indicator};
use kw_ib::ib::SymbolMatch;
use kw_ib::select::InstrumentSpec;

/// Höchstens so viele Zeichen.
pub const MAX_LEN: usize = 12;
/// Zeichen vor einem getippten Indikator.
pub const INDICATOR_MARK: char = '/';
/// Platz auch für vier vierstellige Perioden bei StochRSI.
pub const MAX_INDICATOR_LEN: usize = 32;
/// Längste Eingabe einer Formel, etwa `(AAPL+MSFT+GOOGL)/3`.
pub const MAX_FORMULA_LEN: usize = 48;
/// Höchstens so viele Treffer der Suche unter der Eingabe.
pub const MAX_CHOICES: usize = 8;

/// Ein Treffer der Tickersuche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Eine Zeile wie `AAPL  Aktie · NASDAQ  APPLE INC`; zwei Leerzeichen
    /// trennen die Spalten ([`kw_core::SearchDropdownLayout`]).
    pub text: String,
    pub wish: Wish,
}

/// Höchstens so viele Zeichen des Namens je Trefferzeile.
const NAME_WIDTH: usize = 30;

/// Ein Treffer der Suche als Zeile mit Ziel; `None`, wenn der Chart die Art
/// nicht zeigt.
///
/// - US-Aktie mit lesbarem Symbol: Symbol und Primärbörse wie in der
///   Watchlist (`AAPL@NASDAQ`), damit `+` sie aufnehmen kann. Andere
///   Währungen über die Nummer, denn die Suche nach Symbol gilt nur für USD
///   (Codex Paket 2 R1).
/// - Index, den die App als Symbol kennt (`SPX`), und Index, auf den sie
///   den vorderen Future kennt (`ES`): das Symbol; die Zeile nennt dann
///   „Future“.
/// - Sonst der Kontrakt über seine Nummer.
pub fn choice_of(m: &SymbolMatch) -> Option<Choice> {
    let by_number = m.spec()?;
    let symbol = m.symbol.to_ascii_uppercase();
    let listed = |exchange: Option<String>| Wish::Listed {
        symbol: symbol.clone(),
        exchange,
    };
    let readable = matches!(parse(&symbol), Some(Wish::Symbol(_)));
    let (kind, wish) = match (m.sec_type.as_str(), InstrumentSpec::parse(&symbol, None)) {
        ("STK", InstrumentSpec::Stock { .. }) if readable && m.currency == "USD" => {
            let x = m.primary_exchange.to_ascii_uppercase();
            let exchange = crate::zuletzt::plain(&x).then_some(x);
            ("STK", listed(exchange))
        }
        ("IND", InstrumentSpec::Index(_)) if readable => ("IND", listed(None)),
        ("IND", InstrumentSpec::Future(_)) if readable => ("FUT", listed(None)),
        (kind, _) => (
            kind,
            Wish::Listed {
                symbol: by_number.symbol(),
                exchange: None,
            },
        ),
    };
    Some(Choice {
        text: choice_text(&m.symbol, kind, &m.primary_exchange, &m.description),
        wish,
    })
}

/// Spalten einer Trefferzeile: Symbol, Art mit Börse, Name.
fn choice_text(symbol: &str, kind: &str, exchange: &str, name: &str) -> String {
    let kind = kind_name(kind);
    let exchange = exchange.trim();
    let kind = if exchange.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind} · {exchange}")
    };
    // Zwei Leerzeichen trennen Spalten, im Namen steht deshalb nur eines.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{symbol}  {kind}  {}", cut_at_word(&name, NAME_WIDTH))
        .trim_end()
        .to_owned()
}

/// Art eines Kontrakts in Worten; IB führt auch ETFs als `STK`. Eine
/// unbekannte Art bleibt, wie IB sie nennt.
fn kind_name(sec_type: &str) -> &str {
    match sec_type {
        "STK" => "Aktie",
        "IND" => "Index",
        "FUT" => "Future",
        other => other,
    }
}

/// Bei exaktem US-Aktientreffer eine zweite Zeile für den IB-Wochenendmarkt.
/// Ob IB dieses Papier dort führt, entscheidet erst die Kontraktabfrage.
pub fn search_choices(query: &str, matches: &[SymbolMatch]) -> Vec<Choice> {
    let mut choices = Vec::new();
    let mut offered = false;
    for m in matches {
        let Some(choice) = choice_of(m) else { continue };
        choices.push(choice);
        if !offered
            && m.sec_type == "STK"
            && m.currency == "USD"
            && m.symbol.eq_ignore_ascii_case(query)
            && let Some(wish) = early_stock(query)
        {
            choices.push(Choice {
                text: choice_text(
                    &format!("{}@EARLY", query.to_ascii_uppercase()),
                    &m.sec_type,
                    "EARLY",
                    "Wochenendhandel bei IBKR",
                ),
                wish,
            });
            offered = true;
        }
    }
    choices
}

fn early_stock(symbol: &str) -> Option<Wish> {
    if !matches!(
        InstrumentSpec::parse(symbol, None),
        InstrumentSpec::Stock { .. }
    ) {
        return None;
    }
    Some(Wish::Listed {
        symbol: symbol.to_ascii_uppercase(),
        exchange: Some("EARLY".into()),
    })
}

/// Höchstens `max` Zeichen, gekürzt an einer Wortgrenze.
fn cut_at_word(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    let next_is_word = text.chars().nth(max).is_some_and(|c| !c.is_whitespace());
    let cut = match head.rfind(char::is_whitespace) {
        Some(i) if next_is_word => &head[..i],
        _ => head.as_str(),
    };
    cut.trim_end().to_owned()
}

/// Treffer zu einem gesuchten Text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Found {
    query: String,
    choices: Vec<Choice>,
    /// Kurzer Grund, wenn die Suche nicht ging.
    note: Option<String>,
}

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
    /// Gruppe der Watchlist wählen (`#Name`).
    Group(String),
    /// Raster des Fensters (Paket 3), etwa `2x2`.
    Raster(Grid),
    /// Indikator der aktiven Zelle umschalten, getippt mit `/` davor, etwa
    /// `/sma 50`, `/bb 20 2.5`, `/macd 12 26 9` oder `/vp 24`
    /// ([`Indicator::parse`]); `/` trennt sie von Tickern wie `ATR` oder
    /// `BB`.
    Indicator(Indicator),
    /// Formel aus Tickern und Zahlen, etwa `SPY/QQQ` oder `(AAPL+MSFT)/2`
    /// ([`kw_core::Formula`]), in ihrer Normalform.
    Formula(String),
}

/// Liest eine fertige Eingabe; `None`, wenn sie nichts davon ist.
pub fn parse(text: &str) -> Option<Wish> {
    if let Some(con_id) = kw_ib::select::parse_con_id(text) {
        return Some(Wish::Listed {
            symbol: format!("#{con_id}"),
            exchange: None,
        });
    }
    if let Some(name) = text.trim().strip_prefix('#')
        && !starts_with_contract_term(text)
    {
        return crate::watchlist::group_name(name).map(Wish::Group);
    }
    if let Some(rest) = text.trim().strip_prefix(INDICATOR_MARK) {
        return Indicator::parse(rest).map(Wish::Indicator);
    }
    // Vor Raster und Kerzengröße: `2*SPY` und `1/VIX` beginnen mit Ziffern.
    if Formula::looks_like(text) {
        return Formula::parse(text)
            .ok()
            .map(|f| Wish::Formula(f.text().to_owned()));
    }
    let text = text.trim().to_ascii_lowercase();
    let first = text.chars().next()?;
    if let Some(grid) = Grid::parse(&text) {
        return Some(Wish::Raster(grid));
    }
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
    let early = text.strip_suffix("@early");
    let symbol = early.unwrap_or(&text);
    if !first.is_ascii_alphabetic() || !symbol.chars().all(symbol_char) || symbol.len() > MAX_LEN {
        return None;
    }
    if early.is_some() {
        return early_stock(symbol);
    }
    Some(Wish::Symbol(symbol.to_ascii_uppercase()))
}

/// `#756733/SPY`: eine Formel, die mit einem Kontrakt über seine Nummer
/// beginnt, nicht die Gruppe `756733/SPY`. Gruppennamen aus Ziffern und
/// Rechenzeichen gibt es so nicht mehr; `#756733-1` ist eine Formel.
fn starts_with_contract_term(text: &str) -> bool {
    let Some(rest) = text.trim().strip_prefix('#') else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0
        && rest[digits..]
            .trim_start()
            .starts_with(['+', '-', '*', '/'])
}

/// Laufende Eingabe.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entry {
    text: String,
    /// Per Klick auf das Symbolfeld der Kopfleiste geöffnet (auch noch leer).
    focused: bool,
    invalid: bool,
    found: Found,
    /// Gewählter Treffer.
    selected: Option<usize>,
}

impl Entry {
    /// `true`, solange etwas getippt ist.
    pub fn is_active(&self) -> bool {
        !self.text.is_empty()
    }

    /// `true`, wenn das Suchfeld geöffnet oder Text getippt ist.
    pub fn is_open(&self) -> bool {
        self.focused || !self.text.is_empty()
    }

    /// Öffnet das Suchfeld (Klick auf das Symbolfeld in der Kopfleiste).
    pub fn open(&mut self) {
        self.focused = true;
    }

    /// Aktuell getippter Text.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Texte der aktuellen Suchergebnisse für das Dropdown.
    pub fn choice_texts(&self) -> Vec<&str> {
        self.choices().iter().map(|c| c.text.as_str()).collect()
    }

    /// Hinweis zur aktuellen Suche (z. B. „keine Treffer“).
    pub fn note(&self) -> Option<&str> {
        self.found
            .note
            .as_deref()
            .filter(|_| self.found.query.eq_ignore_ascii_case(&self.text))
    }

    /// Klick auf einen Treffer im Dropdown.
    pub fn submit_choice(&mut self, index: usize) -> Option<Wish> {
        let wish = self.choices().get(index)?.wish.clone();
        self.text.clear();
        self.focused = false;
        self.invalid = false;
        self.selected = None;
        Some(wish)
    }

    /// Der getippte Text, wenn die Suche dazu passt: ein Symbol, keine
    /// Kerzengröße und keine Gruppe.
    pub fn query(&self) -> Option<&str> {
        matches!(parse(&self.text), Some(Wish::Symbol(_))).then_some(self.text.as_str())
    }

    /// Treffer der Suche nach `query`; gelten nur, solange genau dieser
    /// Text getippt ist.
    pub fn set_choices(&mut self, query: &str, mut choices: Vec<Choice>, note: Option<String>) {
        choices.truncate(MAX_CHOICES);
        self.found = Found {
            query: query.to_owned(),
            choices,
            note,
        };
        self.selected = None;
    }

    /// Treffer zum aktuellen Text.
    fn choices(&self) -> &[Choice] {
        if self.found.query.eq_ignore_ascii_case(&self.text) {
            &self.found.choices
        } else {
            &[]
        }
    }

    /// ↓ (`down`) oder ↑ in den Treffern; `false` ohne Treffer. ↑ über
    /// dem ersten hebt die Auswahl auf.
    pub fn step(&mut self, down: bool) -> bool {
        let n = self.choices().len();
        if n == 0 {
            return false;
        }
        self.selected = match (self.selected, down) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => Some((i + 1).min(n - 1)),
            (Some(i), false) => i.checked_sub(1),
        };
        true
    }

    /// Hängt getippten Text an, Buchstaben als Großbuchstaben. Jedes
    /// sichtbare Zeichen bleibt stehen, auch ein unpassendes, damit `1,5`
    /// nicht still zu `15` wird (Codex Alltag R1); Enter weist es dann ab.
    /// `true`, wenn sich etwas geändert hat.
    /// Nach `#` sind Leerzeichen und ein längerer Name erlaubt, wie in der
    /// Datei ([`crate::watchlist::group_name`]; Codex Paket 2 R1); nach `/`
    /// (Indikator) Leerzeichen zwischen Name und Zahlen.
    pub fn type_text(&mut self, typed: &str) -> bool {
        let mut changed = false;
        for c in typed.chars() {
            let group = self.text.starts_with('#');
            let indicator = self.text.starts_with(INDICATOR_MARK);
            // Bis zur Länge einer Formel: Was vor dem ersten Rechenzeichen
            // steht, kann ihr erster Ticker oder eine Zahl sein und geht
            // nicht verloren (`1000000000000*SPY`, `GOOGL@NASDAQ/QQQ`). Die
            // Grenze eines Symbols gilt beim Lesen ([`parse`]; Codex Formeln
            // R1, R2). Eine Gruppe ohne Rechenzeichen hat ihre eigene.
            let operators = ['+', '-', '*', '/', '(', ')'];
            let formula = self.text.contains(operators) || operators.contains(&c);
            let limit = if indicator {
                MAX_INDICATOR_LEN
            } else if group && !formula {
                1 + crate::watchlist::MAX_GROUP_NAME
            } else {
                MAX_FORMULA_LEN
            };
            let space_ok = (group || indicator) && c == ' ' && !self.text.ends_with(' ');
            if c.is_control()
                || (c.is_whitespace() && !space_ok)
                || self.text.chars().count() >= limit
            {
                continue;
            }
            self.text.push(c.to_ascii_uppercase());
            self.invalid = false;
            self.selected = None;
            changed = true;
        }
        changed
    }

    pub fn backspace(&mut self) -> bool {
        self.invalid = false;
        self.selected = None;
        self.text.pop().is_some()
    }

    pub fn cancel(&mut self) -> bool {
        let was_open = self.is_open();
        self.focused = false;
        self.invalid = false;
        self.selected = None;
        self.text.clear();
        was_open
    }

    /// Enter: ein gewählter Treffer, sonst der Text. Gültiges leert die
    /// Eingabe und kommt zurück; Ungültiges bleibt stehen und wird markiert.
    pub fn submit(&mut self) -> Option<Wish> {
        if self.text.is_empty() {
            self.focused = false;
            return None;
        }
        let chosen = self
            .selected
            .and_then(|i| self.choices().get(i))
            .map(|c| c.wish.clone());
        match chosen.or_else(|| parse(&self.text)) {
            Some(wish) => {
                self.text.clear();
                self.focused = false;
                self.invalid = false;
                self.selected = None;
                Some(wish)
            }
            None => {
                self.invalid = true;
                None
            }
        }
    }

    /// Text im Bild, solange etwas getippt ist: die Eingabe, darunter die
    /// Treffer der Suche, der gewählte mit `>`.
    pub fn overlay_text(&self) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        let mut text = if self.invalid {
            format!("Eingabe: {} – ungültig", self.text)
        } else {
            format!("Eingabe: {}", self.text)
        };
        for (i, c) in self.choices().iter().enumerate() {
            let mark = if self.selected == Some(i) { '>' } else { ' ' };
            text.push_str(&format!("\n{mark} {}", c.text));
        }
        if let Some(note) = self
            .found
            .note
            .as_ref()
            .filter(|_| self.found.query.eq_ignore_ascii_case(&self.text))
        {
            text.push_str(&format!("\n  {note}"));
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_are_read_before_raster_bar_size_and_symbol() {
        let formula = |t: &str| Some(Wish::Formula(t.to_owned()));
        assert_eq!(parse("spy/qqq"), formula("SPY/QQQ"));
        assert_eq!(parse("A-B"), formula("A-B"));
        assert_eq!(parse("(AAPL+MSFT)/2"), formula("(AAPL+MSFT)/2"));
        assert_eq!(parse("2*SPY"), formula("2*SPY"));
        assert_eq!(parse("1/VIX"), formula("1/VIX"));
        assert_eq!(parse("GLD*1,5+5"), formula("GLD*1.5+5"));
        assert_eq!(parse("spy@arca/qqq"), formula("SPY@ARCA/QQQ"));
        assert_eq!(parse("#756733/SPY"), formula("#756733/SPY"));
        // Gruppen mit `-` bleiben Gruppen, Indikatoren Indikatoren.
        assert_eq!(parse("#Tech-Werte"), Some(Wish::Group("Tech-Werte".into())));
        assert!(matches!(parse("/sma 50"), Some(Wish::Indicator(_))));
        // Kaputte Formeln sind ungültig, nicht ein Symbol.
        for text in ["SPY/", "(SPY", "SPY//QQQ", "1+2", "A+B+C+D+E+F+G"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_formula_may_be_longer_than_a_symbol() {
        let mut entry = Entry::default();
        entry.type_text("(AAPL+MSFT+GOOGL)/3");
        assert_eq!(entry.text, "(AAPL+MSFT+GOOGL)/3");
        assert_eq!(
            entry.submit(),
            Some(Wish::Formula("(AAPL+MSFT+GOOGL)/3".into()))
        );
        // Leerzeichen fallen weg wie bei Symbolen; keine Tickersuche.
        entry.type_text("spy / qqq");
        assert_eq!(entry.text, "SPY/QQQ");
        assert_eq!(entry.query(), None);
        // Ohne Rechenzeichen gilt die Grenze eines Symbols beim Absenden;
        // getippt geht nichts verloren, was noch eine Formel werden kann
        // (Codex Formeln R2).
        let mut entry = Entry::default();
        entry.type_text(&"A".repeat(MAX_LEN + 5));
        assert_eq!(entry.text.chars().count(), MAX_LEN + 5);
        assert_eq!(entry.query(), None, "keine Tickersuche über der Grenze");
        assert_eq!(entry.submit(), None);
        let mut entry = Entry::default();
        entry.type_text("1000000000000*spy");
        assert_eq!(
            entry.submit(),
            Some(Wish::Formula("1000000000000*SPY".into()))
        );
        let mut entry = Entry::default();
        entry.type_text(&format!("A+{}", "B".repeat(MAX_FORMULA_LEN)));
        assert_eq!(entry.text.chars().count(), MAX_FORMULA_LEN);
        // Ein erster Ticker so lang wie ein Symbol: Das Rechenzeichen danach
        // macht eine Formel daraus (Codex Formeln R1).
        let mut entry = Entry::default();
        entry.type_text("googl@nasdaq/qqq");
        assert_eq!(entry.text, "GOOGL@NASDAQ/QQQ");
        assert_eq!(
            entry.submit(),
            Some(Wish::Formula("GOOGL@NASDAQ/QQQ".into()))
        );
        // Ein Symbol über der Grenze gilt beim Lesen nicht.
        assert_eq!(parse(&"A".repeat(MAX_LEN + 1)), None);
    }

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
        for text in [
            "", "2", "45", "2d", "1mo", "5x", ".A", "#", "#Depot", "#a/b",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(parse("#IDEEN"), Some(Wish::Group("IDEEN".into())));
        for (text, cols, rows) in [("2x2", 2, 2), ("3X2", 3, 2), ("1x4", 1, 4), ("4×4", 4, 4)] {
            assert_eq!(
                parse(text),
                Some(Wish::Raster(Grid::new(cols, rows).unwrap())),
                "{text}"
            );
        }
        for text in ["5x5", "0x2", "2x"] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(
            parse("#756733"),
            Some(Wish::Listed {
                symbol: "#756733".into(),
                exchange: None
            })
        );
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

    fn choice(text: &str, symbol: &str) -> Choice {
        Choice {
            text: text.into(),
            wish: Wish::Listed {
                symbol: symbol.into(),
                exchange: Some("NASDAQ".into()),
            },
        }
    }

    fn found(symbol: &str, sec_type: &str, exchange: &str) -> SymbolMatch {
        SymbolMatch {
            con_id: 4242,
            symbol: symbol.into(),
            sec_type: sec_type.into(),
            primary_exchange: exchange.into(),
            currency: "USD".into(),
            description: "EIN LANGER NAME FÜR EIN ERFUNDENES UNTERNEHMEN".into(),
            derivative_sec_types: vec!["OPT".into()],
        }
    }

    #[test]
    fn early_is_an_explicit_second_choice_for_exact_us_stock_hits() {
        let stock = found("GOOGL", "STK", "NASDAQ");
        let choices = search_choices("googl", std::slice::from_ref(&stock));
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0], choice_of(&stock).unwrap());
        let target = Wish::Listed {
            symbol: "GOOGL".into(),
            exchange: Some("EARLY".into()),
        };
        assert_eq!(choices[1].wish, target);
        assert!(choices[1].text.contains("GOOGL@EARLY"));
        let mut entry = Entry::default();
        entry.type_text("googl@early");
        assert_eq!(entry.query(), None);
        assert_eq!(entry.submit(), Some(target));
        assert_eq!(search_choices("GOO", &[stock]).len(), 1);
        assert_eq!(
            search_choices("SPX", &[found("SPX", "IND", "CBOE")]).len(),
            1
        );
        let mut foreign = found("ABC", "STK", "IBIS");
        foreign.currency = "EUR".into();
        assert_eq!(search_choices("ABC", &[foreign]).len(), 1);
        for invalid in ["@EARLY", "SPX@EARLY", "ES@EARLY", "A@B@EARLY", "1m@EARLY"] {
            assert_eq!(parse(invalid), None);
        }
    }

    #[test]
    fn matches_become_choices_that_open_a_chart() {
        let stock = choice_of(&found("AAPL", "STK", "NASDAQ")).unwrap();
        assert_eq!(
            stock.wish,
            Wish::Listed {
                symbol: "AAPL".into(),
                exchange: Some("NASDAQ".into())
            }
        );
        assert_eq!(
            stock.text, "AAPL  Aktie · NASDAQ  EIN LANGER NAME FÜR EIN",
            "Name an der Wortgrenze gekürzt"
        );
        // Eine Aktie, deren Symbol die App als Future liest, über die Nummer.
        let es = choice_of(&found("ES", "STK", "NYSE")).unwrap();
        assert_eq!(es.wish, parse("#4242").unwrap());
        // Index als Symbol; der Index unter einem bekannten Future öffnet ihn.
        assert_eq!(
            choice_of(&found("SPX", "IND", "CBOE")).unwrap().wish,
            Wish::Listed {
                symbol: "SPX".into(),
                exchange: None
            }
        );
        let fut = choice_of(&found("ES", "IND", "CME")).unwrap();
        assert!(fut.text.starts_with("ES  Future · CME  "), "{}", fut.text);
        // Ohne Börse und Name bleiben Symbol und Art; Leerzeichen im Namen
        // erzeugen keine weitere Spalte.
        assert_eq!(choice_text("SPX", "IND", "", ""), "SPX  Index");
        assert_eq!(
            choice_text("A", "STK", "NYSE", "AGILENT   TECH "),
            "A  Aktie · NYSE  AGILENT TECH"
        );
        assert_eq!(choice_text("X", "NEU", "Y", ""), "X  NEU · Y");
        // Unbekannter Index, Future und Leerzeichen im Symbol: Nummer.
        assert_eq!(
            choice_of(&found("XYZ9", "IND", "CBOE")).unwrap().wish,
            parse("#4242").unwrap()
        );
        assert_eq!(
            choice_of(&found("ZB", "FUT", "CBOT")).unwrap().wish,
            parse("#4242").unwrap()
        );
        assert_eq!(
            choice_of(&found("BRK B", "STK", "NYSE")).unwrap().wish,
            parse("#4242").unwrap()
        );
        // Ohne Chart keine Zeile.
        assert_eq!(choice_of(&found("EUR", "CASH", "IDEALPRO")), None);
    }

    #[test]
    fn search_choices_belong_to_their_text() {
        let mut e = Entry::default();
        assert_eq!(e.query(), None);
        e.type_text("aap");
        assert_eq!(e.query(), Some("AAP"));
        assert!(!e.step(true), "noch keine Treffer");
        e.set_choices(
            "AAP",
            vec![choice("AAPL", "AAPL"), choice("AAP", "AAP")],
            None,
        );
        assert_eq!(
            e.overlay_text().as_deref(),
            Some("Eingabe: AAP\n  AAPL\n  AAP")
        );
        assert!(e.step(true));
        assert!(e.step(true));
        assert!(e.step(true), "bleibt am Ende");
        assert_eq!(
            e.overlay_text().as_deref(),
            Some("Eingabe: AAP\n  AAPL\n> AAP")
        );
        assert!(e.step(false));
        assert!(e.step(false));
        assert_eq!(
            e.overlay_text().as_deref(),
            Some("Eingabe: AAP\n  AAPL\n  AAP")
        );
        e.step(true);
        // Enter mit Auswahl öffnet den Treffer.
        assert_eq!(
            e.submit(),
            Some(Wish::Listed {
                symbol: "AAPL".into(),
                exchange: Some("NASDAQ".into())
            })
        );
        assert!(!e.is_active());
        // Tippen macht die Treffer ungültig; ohne Auswahl gilt der Text.
        e.type_text("AAP");
        e.set_choices("AAP", vec![choice("AAPL", "AAPL")], None);
        e.type_text("L");
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: AAPL"));
        assert!(!e.step(true));
        assert_eq!(e.submit(), Some(Wish::Symbol("AAPL".into())));
        // Kerzengröße und Gruppe suchen nichts.
        e.type_text("15");
        assert_eq!(e.query(), None);
        e.cancel();
        e.type_text("#X");
        assert_eq!(e.query(), None);
        e.cancel();
        e.type_text("ZZ");
        e.set_choices("ZZ", Vec::new(), Some("keine Verbindung".into()));
        assert_eq!(
            e.overlay_text().as_deref(),
            Some("Eingabe: ZZ\n  keine Verbindung")
        );
    }

    #[test]
    fn group_names_keep_spaces_and_their_length() {
        let mut e = Entry::default();
        e.type_text("#Global  Tech Werte 2027 und mehr");
        assert_eq!(
            e.submit(),
            Some(Wish::Group("GLOBAL TECH WERTE 20".into())),
            "ein Leerzeichen, höchstens 20 Zeichen"
        );
        e.type_text("A B");
        assert_eq!(e.overlay_text().as_deref(), Some("Eingabe: AB"));
    }

    #[test]
    fn foreign_stocks_open_by_number_and_names_end_at_a_word() {
        let mut m = found("SAP", "STK", "IBIS");
        m.currency = "EUR".into();
        assert_eq!(choice_of(&m).unwrap().wish, parse("#4242").unwrap());
        assert_eq!(cut_at_word("AB CDEF GH", 6), "AB");
        assert_eq!(cut_at_word("AB CDEF GH", 7), "AB CDEF");
        assert_eq!(cut_at_word("ABCDEFGH", 4), "ABCD", "ohne Leerzeichen hart");
        assert_eq!(cut_at_word("AB", 4), "AB");
    }

    #[test]
    fn the_entry_has_a_limit() {
        // Die Länge einer Formel (ein Symbol prüft `parse` beim Absenden).
        let mut e = Entry::default();
        e.type_text(&"A".repeat(MAX_FORMULA_LEN + 10));
        assert_eq!(
            e.overlay_text().unwrap(),
            format!("Eingabe: {}", "A".repeat(MAX_FORMULA_LEN))
        );
    }

    #[test]
    fn a_slash_toggles_an_indicator_and_allows_spaces() {
        use kw_core::Indicator;
        assert_eq!(parse("/sma 50"), Some(Wish::Indicator(Indicator::Sma(50))));
        assert_eq!(parse("/RSI"), Some(Wish::Indicator(Indicator::Rsi(14))));
        assert_eq!(parse("/quatsch"), None);
        // Ohne `/` bleiben ATR und BB Ticker.
        assert_eq!(parse("ATR"), Some(Wish::Symbol("ATR".into())));
        let mut e = Entry::default();
        e.type_text("/bollinger 200 2.5");
        assert_eq!(
            e.submit(),
            Some(Wish::Indicator(Indicator::Bollinger(200, 25)))
        );
        let mut e = Entry::default();
        e.type_text("/bb 20  2.5");
        assert_eq!(e.text(), "/BB 20 2.5");
        // Keine Tickersuche für Indikatoren.
        assert_eq!(e.query(), None);
        assert_eq!(
            e.submit(),
            Some(Wish::Indicator(Indicator::Bollinger(20, 25)))
        );
        assert!(!e.is_active());
    }

    #[test]
    fn every_library_command_can_be_typed_without_a_symbol_query() {
        use kw_core::Indicator;
        for i in Indicator::MENU.into_iter().chain([
            Indicator::StochRsi(1000, 1000, 1000, 1000),
            Indicator::Supertrend(35, 18),
            Indicator::Keltner(800, 900, 45),
        ]) {
            let mut entry = Entry::default();
            let command = i.command();
            for c in command.chars() {
                assert!(entry.type_text(&c.to_string()), "{command}");
                assert_eq!(entry.query(), None, "{command}");
            }
            assert_eq!(entry.submit(), Some(Wish::Indicator(i)), "{command}");
        }
    }

    #[test]
    fn a_slash_toggles_macd_and_the_volume_profile() {
        use kw_core::Indicator;
        assert_eq!(
            parse("/macd 12 26 9"),
            Some(Wish::Indicator(Indicator::Macd(12, 26, 9)))
        );
        assert_eq!(
            parse("/MACD"),
            Some(Wish::Indicator(Indicator::Macd(12, 26, 9)))
        );
        assert_eq!(
            parse("/macd 5 35"),
            Some(Wish::Indicator(Indicator::Macd(5, 35, 9)))
        );
        assert_eq!(parse("/macd 26 12 9"), None);
        assert_eq!(
            parse("/vp 24"),
            Some(Wish::Indicator(Indicator::VolumeProfile(24)))
        );
        assert_eq!(
            parse("/vp"),
            Some(Wish::Indicator(Indicator::VolumeProfile(24)))
        );
        assert_eq!(parse("/vp 1"), None);
        assert_eq!(
            parse("/pivots 10 5"),
            Some(Wish::Indicator(Indicator::Pivots(10, 5)))
        );
        assert_eq!(
            parse("/piv"),
            Some(Wish::Indicator(Indicator::Pivots(10, 10)))
        );
        assert_eq!(parse("/pivots 0"), None);
        assert_eq!(parse("/td"), Some(Wish::Indicator(Indicator::TdSequential)));
        assert_eq!(parse("/yo"), Some(Wish::Indicator(Indicator::YearlyOpen)));
        // Ohne `/` bleibt TD ein Ticker.
        assert_eq!(parse("td"), Some(Wish::Symbol("TD".into())));
        // Ohne `/` bleiben MACD und VP Ticker.
        assert_eq!(parse("MACD"), Some(Wish::Symbol("MACD".into())));
        assert_eq!(parse("vp"), Some(Wish::Symbol("VP".into())));
        // Getippt wie im Fenster, mit Großbuchstaben und Leerzeichen; die
        // längste Form passt in die Eingabe.
        let mut e = Entry::default();
        e.type_text("/macd 120 260 90");
        assert_eq!(e.text(), "/MACD 120 260 90");
        assert_eq!(e.query(), None);
        assert_eq!(
            e.submit(),
            Some(Wish::Indicator(Indicator::Macd(120, 260, 90)))
        );
        let mut e = Entry::default();
        e.type_text("/vp 200");
        assert_eq!(
            e.submit(),
            Some(Wish::Indicator(Indicator::VolumeProfile(200)))
        );
    }
}
