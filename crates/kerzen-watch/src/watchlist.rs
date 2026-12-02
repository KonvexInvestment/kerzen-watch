//! Watchlist (Funktion „Watchlist“): eine Liste von Symbolen für alle
//! Fenster, mit letztem Kurs und Änderung zum Vortag, zum Durchklicken.
//!
//! - Gespeichert in `watchlist.txt` neben `zuletzt.txt`
//!   ([`crate::zuletzt::dir`]), ein Symbol je Zeile wie `VX` oder
//!   `SPY@ARCA`; Zeilen mit `#` sind Kommentar. Fehlt die Datei, gilt
//!   [`DEFAULT`]. Das Programm schreibt sie bei jeder Änderung neu, außer
//!   sie war da, aber nicht lesbar (etwa andere Kodierung): Dann bleibt sie,
//!   wie sie ist (Codex Watchlist R1).
//! - Futures (`VX`, `RTY`) stehen ohne Börse in der Liste; ein Chart mit
//!   festem Kontraktmonat (`--month`) ist keine Zeile der Liste.
//! - Im Fenster: Klick auf eine Zeile oder ↑/↓ wechselt den Chart des
//!   Fensters, die Kerzengröße bleibt. `+` nimmt den Chart des Fensters auf,
//!   `-` entfernt ihn, beides nur ohne laufende Eingabe. Befehl + L (Windows
//!   Strg + L) blendet die Leiste des Fensters ein und aus.
//! - Kurse kommen vom Thread [`kw_ib::quotes::QuoteWorker`] und gehen über
//!   [`Watchlist::set_quotes`] in die Zeilen ([`Watchlist::rows`]).

use std::path::Path;

use kw_core::decimal::{MAX_DECIMALS, format_fixed};
use kw_core::{Direction, SidebarRow, Tick};
use kw_ib::quotes::{Listed, QuoteRow, QuoteStatus};
use kw_ib::select::InstrumentSpec;

use crate::entry::{self, Wish};
use crate::zuletzt::{ChartSpec, dir, plain};

pub const FILE: &str = "watchlist.txt";
/// Ohne Datei.
pub const DEFAULT: [&str; 3] = ["SPY", "RTY", "VX"];
/// Höchstens so viele Symbole.
pub const MAX_ITEMS: usize = 50;
/// Kopf der Leiste.
pub const TITLE: &str = "Watchlist";
/// Hinweis unten in der Leiste.
pub const HINT: &str = "+ aufnehmen  - entfernen";

const HEADER: &str = "# kerzen-watch Watchlist: ein Symbol je Zeile, etwa VX oder SPY@ARCA.\n\
                      # Das Programm schreibt diese Datei bei jeder Änderung neu.\n";

/// Ein Symbol der Watchlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub symbol: String,
    pub exchange: Option<String>,
}

impl Item {
    /// `VX`, `spy@arca`; ein Symbol wie im Fenster getippt
    /// ([`entry::parse`]), die Börse aus Buchstaben und Ziffern.
    pub fn parse(word: &str) -> Option<Item> {
        let (symbol, exchange) = match word.split_once('@') {
            Some((s, x)) => (s, Some(x)),
            None => (word, None),
        };
        let Some(Wish::Symbol(symbol)) = entry::parse(symbol) else {
            return None;
        };
        if symbol.chars().count() > entry::MAX_LEN || exchange.is_some_and(|x| !plain(x)) {
            return None;
        }
        // Futures haben ihre Börse fest; `VX@CFE` ist `VX`.
        let exchange = match InstrumentSpec::parse(&symbol, None) {
            InstrumentSpec::Future(_) | InstrumentSpec::Index(_) => None,
            InstrumentSpec::Stock { .. } => exchange.map(str::to_ascii_uppercase),
        };
        Some(Item { symbol, exchange })
    }

    /// Das Symbol eines Charts.
    pub fn of(chart: &ChartSpec) -> Item {
        Item {
            symbol: chart.symbol.clone(),
            exchange: chart.exchange.clone(),
        }
    }

    /// Wie in der Datei und in der Leiste.
    pub fn key(&self) -> String {
        match &self.exchange {
            Some(x) => format!("{}@{x}", self.symbol),
            None => self.symbol.clone(),
        }
    }

    pub fn spec(&self) -> InstrumentSpec {
        InstrumentSpec::parse(&self.symbol, self.exchange.as_deref())
    }

    /// Wechsel des Fensters auf dieses Symbol.
    pub fn wish(&self) -> Wish {
        Wish::Listed {
            symbol: self.symbol.clone(),
            exchange: self.exchange.clone(),
        }
    }
}

/// Die Liste samt letztem Stand der Kurse.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Watchlist {
    items: Vec<Item>,
    quotes: Vec<QuoteRow>,
    /// Symbole mit offener Position (Funktion „Optionen im Chart“).
    held: Vec<String>,
    /// Die Datei war da, aber nicht lesbar: nicht überschreiben.
    keep_file: bool,
}

impl Watchlist {
    /// [`DEFAULT`].
    pub fn standard() -> Watchlist {
        Watchlist {
            items: DEFAULT.iter().filter_map(|w| Item::parse(w)).collect(),
            ..Watchlist::default()
        }
    }

    /// Liest den Text; unlesbare und doppelte Zeilen fallen weg.
    pub fn parse(text: &str) -> Watchlist {
        let mut list = Watchlist::default();
        for (n, line) in text.lines().enumerate() {
            let word = line.trim();
            if word.is_empty() || word.starts_with('#') {
                continue;
            }
            // Nur die Nummer ins Log: Die Zeile könnte eine Notiz sein.
            match Item::parse(word) {
                Some(item) => {
                    if !list.add(item) {
                        log::info!("Watchlist: Zeile {} doppelt oder zu viele", n + 1);
                    }
                }
                None => log::warn!("Watchlist: Zeile {} ist kein Symbol, übergangen", n + 1),
            }
        }
        list
    }

    pub fn to_text(&self) -> String {
        let mut text = HEADER.to_owned();
        for item in &self.items {
            text.push_str(&item.key());
            text.push('\n');
        }
        text
    }

    /// Aus `dir`; ohne Datei [`Self::standard`]. Ist sie da, aber nicht
    /// lesbar, gilt der Standard, und die Datei wird nicht überschrieben.
    pub fn load_from(dir: &Path) -> Watchlist {
        match std::fs::read_to_string(dir.join(FILE)) {
            Ok(text) => Watchlist::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Watchlist::standard(),
            Err(e) => {
                log::warn!(
                    "Watchlist nicht lesbar ({}), Datei bleibt unverändert",
                    e.kind()
                );
                Watchlist {
                    keep_file: true,
                    ..Watchlist::standard()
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
    pub fn load() -> Watchlist {
        dir().map_or_else(Watchlist::standard, |d| Watchlist::load_from(&d))
    }

    /// In den Ordner des Benutzers; ein Fehler kommt nur ins Log.
    pub fn save(&self) {
        let Some(d) = dir() else {
            log::warn!("Kein Ordner für die Watchlist");
            return;
        };
        if let Err(e) = self.save_to(&d) {
            log::warn!("Watchlist nicht gespeichert: {e}");
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Hängt `item` an; `false`, wenn es schon drin ist, die Liste voll
    /// ist oder es sich nicht so speichern lässt, dass es wieder gelesen
    /// wird (etwa `BRK B` von der Kommandozeile).
    pub fn add(&mut self, item: Item) -> bool {
        let readable = Item::parse(&item.key()).as_ref() == Some(&item);
        if !readable || self.items.len() >= MAX_ITEMS || self.items.contains(&item) {
            return false;
        }
        self.items.push(item);
        true
    }

    /// `false`, wenn `item` nicht drin war.
    pub fn remove(&mut self, item: &Item) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i != item);
        self.items.len() != before
    }

    /// Nächstes (`down`) oder voriges Symbol nach `current`; steht es nicht
    /// in der Liste, das erste bzw. letzte. `None` am Ende der Liste.
    pub fn step(&self, current: Option<&Item>, down: bool) -> Option<&Item> {
        let at = current.and_then(|c| self.items.iter().position(|i| i == c));
        match (at, down) {
            (None, true) => self.items.first(),
            (None, false) => self.items.last(),
            (Some(i), true) => self.items.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| self.items.get(i)),
        }
    }

    /// Für den Thread der Kurse.
    pub fn listed(&self) -> Vec<Listed> {
        self.items
            .iter()
            .map(|i| Listed {
                key: i.key(),
                spec: i.spec(),
            })
            .collect()
    }

    pub fn set_quotes(&mut self, rows: Vec<QuoteRow>) {
        self.quotes = rows;
    }

    /// Symbole mit offener Position, bei Optionen das des Basiswerts.
    pub fn set_held(&mut self, symbols: Vec<String>) {
        self.held = symbols;
    }

    /// Zeilen der Leiste; `current` ist der Chart des Fensters.
    pub fn rows(&self, current: Option<&Item>) -> Vec<SidebarRow> {
        self.items
            .iter()
            .map(|item| {
                let key = item.key();
                let quote = self.quotes.iter().find(|q| q.key == key);
                let (price, change, direction) = quote_texts(quote);
                SidebarRow {
                    symbol: key,
                    price,
                    change,
                    direction,
                    current: current == Some(item),
                    stale: quote.is_none_or(|q| q.stale),
                    held: self.held.contains(&item.symbol),
                }
            })
            .collect()
    }
}

/// Kurs, Änderung und Farbe einer Zeile. Ohne Kurs „...“; nach einem
/// Fehler sein kurzer Grund. Der Kurs mit den Stellen des Ticks, die
/// Änderung mit zwei Stellen und Vorzeichen.
fn quote_texts(quote: Option<&QuoteRow>) -> (String, String, Direction) {
    let waiting = ("...".to_owned(), String::new(), Direction::Flat);
    let Some(q) = quote else {
        return waiting;
    };
    if let QuoteStatus::Failed(why) = q.status {
        return (why.to_owned(), String::new(), Direction::Flat);
    }
    let Some(price) = q.quote.last.or(q.quote.close) else {
        return waiting;
    };
    let decimals = q
        .min_tick
        .and_then(Tick::of)
        .map_or(2, |t| t.decimals().min(MAX_DECIMALS));
    let (change, direction) = match q.quote.change_percent() {
        Some(p) if p.is_finite() => {
            let text = format!("{p:+.2}%");
            let direction = match text.as_str() {
                "+0.00%" | "-0.00%" => Direction::Flat,
                t if t.starts_with('-') => Direction::Down,
                _ => Direction::Up,
            };
            let text = if direction == Direction::Flat {
                "0.00%".to_owned()
            } else {
                text
            };
            (text, direction)
        }
        _ => (String::new(), Direction::Flat),
    };
    // Verzögert: statt der Änderung der Hinweis.
    if q.delayed {
        return (
            format_fixed(price, decimals),
            "verz.".into(),
            Direction::Flat,
        );
    }
    (format_fixed(price, decimals), change, direction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::BarSize;
    use kw_ib::quotes::Quote;

    fn item(w: &str) -> Item {
        Item::parse(w).unwrap()
    }

    fn quote(key: &str, last: Option<f64>, close: Option<f64>, tick: f64) -> QuoteRow {
        QuoteRow {
            key: key.into(),
            quote: Quote { last, close },
            min_tick: Some(tick),
            status: QuoteStatus::Live,
            stale: false,
            delayed: false,
        }
    }

    #[test]
    fn items_read_like_typed_symbols() {
        assert_eq!(
            item("spy@arca"),
            Item {
                symbol: "SPY".into(),
                exchange: Some("ARCA".into())
            }
        );
        assert_eq!(item("BRK.B").key(), "BRK.B");
        for bad in ["", "5", "SPY@", "BRK B", "SPY@AR CA", "A+", "ABCDEFGHIJKLM"] {
            assert_eq!(Item::parse(bad), None, "{bad}");
        }
        assert_eq!(item("vx").spec(), InstrumentSpec::parse("VX", None));
        let chart = ChartSpec {
            symbol: "SPY".into(),
            exchange: Some("ARCA".into()),
            bar_size: BarSize::M5,
        };
        assert_eq!(Item::of(&chart), item("SPY@ARCA"));
        assert_eq!(
            item("SPY@ARCA").wish(),
            Wish::Listed {
                symbol: "SPY".into(),
                exchange: Some("ARCA".into())
            }
        );
    }

    #[test]
    fn the_file_round_trips_and_a_missing_file_gives_the_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Watchlist::load_from(dir.path()), Watchlist::standard());
        assert_eq!(
            Watchlist::standard().to_text().lines().last(),
            Some("VX"),
            "SPY, RTY, VX"
        );
        let mut list = Watchlist::parse("# Kommentar\n\nvx\nSPY@ARCA\nunlesbar!\nVX\n");
        assert_eq!(
            list.items().iter().map(Item::key).collect::<Vec<_>>(),
            ["VX", "SPY@ARCA"]
        );
        assert!(list.add(item("RTY")));
        assert!(!list.add(item("RTY")), "doppelt");
        assert!(list.remove(&item("VX")));
        assert!(!list.remove(&item("VX")));
        list.save_to(&dir.path().join("neu")).unwrap();
        let back = Watchlist::load_from(&dir.path().join("neu"));
        assert_eq!(back.items(), list.items());
        // Eine leere Datei bleibt leer: Der Nutzer hat alles entfernt.
        assert!(Watchlist::parse(HEADER).items().is_empty());
    }

    #[test]
    fn the_list_is_capped() {
        let mut list = Watchlist::default();
        for i in 0..MAX_ITEMS + 5 {
            list.add(item(&format!("S{i}")));
        }
        assert_eq!(list.items().len(), MAX_ITEMS);
    }

    #[test]
    fn arrows_step_through_the_list_and_stop_at_the_ends() {
        let list = Watchlist::standard();
        let (spy, rty, vx) = (item("SPY"), item("RTY"), item("VX"));
        assert_eq!(list.step(Some(&spy), true), Some(&rty));
        assert_eq!(list.step(Some(&vx), false), Some(&rty));
        assert_eq!(list.step(Some(&vx), true), None);
        assert_eq!(list.step(Some(&spy), false), None);
        // Chart nicht in der Liste: ↓ das erste, ↑ das letzte.
        let qqq = item("QQQ");
        assert_eq!(list.step(Some(&qqq), true), Some(&spy));
        assert_eq!(list.step(None, false), Some(&vx));
        assert_eq!(Watchlist::default().step(None, true), None);
    }

    #[test]
    fn rows_show_price_with_the_ticks_decimals_and_a_coloured_change() {
        let mut list = Watchlist::standard();
        list.set_quotes(vec![
            quote("SPY", Some(598.123), Some(595.68), 0.01),
            quote("RTY", Some(2401.3), Some(2401.3), 0.1),
            QuoteRow {
                key: "VX".into(),
                quote: Quote::default(),
                min_tick: None,
                status: QuoteStatus::Failed("kein Abo"),
                stale: true,
                delayed: false,
            },
        ]);
        let rows = list.rows(Some(&item("RTY")));
        let texts: Vec<(&str, &str, &str, Direction, bool)> = rows
            .iter()
            .map(|r| {
                (
                    r.symbol.as_str(),
                    r.price.as_str(),
                    r.change.as_str(),
                    r.direction,
                    r.current,
                )
            })
            .collect();
        assert_eq!(
            texts,
            [
                ("SPY", "598.12", "+0.41%", Direction::Up, false),
                ("RTY", "2401.3", "0.00%", Direction::Flat, true),
                ("VX", "kein Abo", "", Direction::Flat, false),
            ]
        );
        // Ohne Stand: Punkte; nur Schluss: Kurs ohne Änderung; fällt: rot.
        let mut list = Watchlist::parse("QQQ\nIWM\nDIA\n");
        list.set_quotes(vec![
            quote("IWM", None, Some(220.5), 0.01),
            quote("DIA", Some(99.0), Some(100.0), 0.01),
        ]);
        let rows = list.rows(None);
        assert_eq!(
            (rows[0].price.as_str(), rows[0].change.as_str()),
            ("...", "")
        );
        assert_eq!(
            (rows[1].price.as_str(), rows[1].change.as_str()),
            ("220.50", "")
        );
        assert_eq!(
            (rows[2].change.as_str(), rows[2].direction),
            ("-1.00%", Direction::Down)
        );
        assert!(rows[0].stale && !rows[2].stale);
        // Verzögert und veraltet.
        let mut q = quote("DIA", Some(99.0), Some(100.0), 0.01);
        q.delayed = true;
        q.stale = true;
        list.set_quotes(vec![q]);
        let r = &list.rows(None)[2];
        assert_eq!((r.change.as_str(), r.stale), ("verz.", true));
    }

    #[test]
    fn futures_ignore_an_exchange_and_unreadable_items_are_not_added() {
        assert_eq!(item("VX@CFE"), item("VX"));
        let mut list = Watchlist::default();
        let spaced = Item {
            symbol: "BRK B".into(),
            exchange: None,
        };
        assert!(!list.add(spaced));
        assert!(list.add(item("BRK.B")));
    }

    #[test]
    fn an_unreadable_file_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        // UTF-16 mit BOM: kein gültiges UTF-8.
        std::fs::write(&path, [0xff, 0xfe, b'V', 0, b'X', 0]).unwrap();
        let mut list = Watchlist::load_from(dir.path());
        assert_eq!(list.items(), Watchlist::standard().items());
        assert!(list.add(item("QQQ")));
        assert!(list.save_to(dir.path()).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            [0xff, 0xfe, b'V', 0, b'X', 0]
        );
    }
}
