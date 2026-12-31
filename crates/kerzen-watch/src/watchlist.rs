//! Watchlist (Funktion „Watchlist“): Symbole in Gruppen für alle Fenster,
//! mit letztem Kurs und Änderung zum Vortag, zum Durchklicken.
//!
//! - Gespeichert in `watchlist.txt` neben `zuletzt.txt`
//!   ([`crate::zuletzt::dir`]), ein Symbol je Zeile wie `VX` oder
//!   `SPY@ARCA`; Zeilen mit `#` sind Kommentar. Eine Zeile `[Name]` beginnt
//!   eine Gruppe, dahinter `zu` (eingeklappt) und `aktiv` (dorthin nimmt
//!   `+` auf). Symbole vor der ersten Gruppe gehören zur Gruppe
//!   „Watchlist“, so bleibt eine Datei ohne Gruppen gültig. `[Depot]` ist
//!   die automatische Gruppe der Positionen; in der Datei steht nur, ob sie
//!   eingeklappt ist. Fehlt die Datei, gilt [`DEFAULT`]. Das Programm
//!   schreibt sie bei jeder Änderung neu, außer sie war da, aber nicht
//!   lesbar (etwa andere Kodierung): Dann bleibt sie, wie sie ist (Codex
//!   Watchlist R1).
//! - Gruppen (Paket 2): Ein Symbol darf in mehreren stehen. `#Name` und
//!   Enter im Fenster macht die Gruppe aktiv, neu angelegt, wenn es sie
//!   nicht gibt. `-` entfernt den Chart aus der aktiven Gruppe (steht er
//!   dort nicht, aus der ersten, in der er steht); eine leere Gruppe
//!   verschwindet, solange eine andere bleibt. Klick auf eine Überschrift
//!   klappt die Gruppe ein oder aus und macht sie aktiv.
//! - Futures (`VX`, `RTY`) stehen ohne Börse in der Liste; ein Chart mit
//!   festem Kontraktmonat (`--month`) ist keine Zeile der Liste.
//! - Im Fenster: Klick auf eine Zeile oder ↑/↓ wechselt den Chart des
//!   Fensters, die Kerzengröße bleibt. `+` nimmt den Chart des Fensters auf,
//!   `-` entfernt ihn, beides nur ohne laufende Eingabe. Befehl + L (Windows
//!   Strg + L) blendet die Leiste des Fensters ein und aus.
//! - Kurse kommen vom Thread [`kw_ib::quotes::QuoteWorker`] und gehen über
//!   [`Watchlist::set_quotes`] in die Zeilen ([`Watchlist::rows`]).

use std::collections::HashSet;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::time::Duration;
use std::time::Instant;

use kw_core::holdings::{DepotKey, DepotTarget};
use kw_core::{BarSize, Formula, PriceFormat};
use kw_core::{Direction, SidebarEntry, SidebarHeader, SidebarRow, Tick};
use kw_hl::worker::WeekendQuote;
use kw_ib::quotes::{Listed, Quote, QuoteRow, QuoteStatus};
use kw_ib::select::InstrumentSpec;

use crate::entry::{self, Wish};
use crate::zuletzt::{ChartSpec, FORMULA_MARK, dir, formula_mark, marked_formula, plain};

pub mod market;

pub struct AlarmQuote {
    pub price: Option<f64>,
    pub weekend: bool,
    pub tick: Option<f64>,
    pub problem: &'static str,
}

pub const FILE: &str = "watchlist.txt";
/// Name der automatischen Gruppe der Positionen.
pub const DEPOT: &str = kw_core::sidebar::DEPOT_TITLE;
/// Höchstens so viele eigene Gruppen.
pub const MAX_GROUPS: usize = 12;
/// So lange nach der ersten Positionsmeldung dürfen in der Gruppe „Depot“
/// Zeilen fehlen, bevor sie als geladen gilt. Das Nachschlagen beginnt 30 s
/// nach dem Verbinden und braucht mindestens 2,5 s je Option.
#[cfg(target_os = "macos")]
pub const DEPOT_LOOKUP: Duration = Duration::from_mins(10);
/// Höchstens so viele Zeichen im Namen einer Gruppe.
pub const MAX_GROUP_NAME: usize = 20;
/// Ohne Datei.
pub const DEFAULT: [&str; 3] = ["SPY", "RTY", "VX"];
/// Höchstens so viele verschiedene Symbole über alle Gruppen (je eines
/// belegt eine Kurszeile bei IB).
pub const MAX_ITEMS: usize = 50;
/// Kopf der Leiste.
pub const TITLE: &str = "Watchlist";
/// Hinweis unten in der Leiste.
pub const HINT: &str = "Taste − entfernt das Symbol";

const HEADER: &str = "# kerzen-watch Watchlist: ein Symbol je Zeile, etwa VX oder SPY@ARCA.\n\
                      # [Name] beginnt eine Gruppe; dahinter zu (eingeklappt) und aktiv.\n\
                      # Das Programm schreibt diese Datei bei jeder Änderung neu.\n";

/// Eine eigene Gruppe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub items: Vec<Item>,
    pub collapsed: bool,
}

impl Group {
    fn new(name: &str) -> Group {
        Group {
            name: name.to_owned(),
            items: Vec::new(),
            collapsed: false,
        }
    }
}

/// Ein Ziel der Gruppe „Depot“: Basiswert der Positionen.
#[derive(Debug, Clone, PartialEq)]
pub struct DepotRow {
    pub item: Item,
    /// Text der Zeile, auch bei einem Kontrakt über seine Nummer das Symbol.
    pub label: String,
    /// Währung, wenn es nicht US-Dollar ist ([`DepotTarget::currency`]).
    pub currency: Option<String>,
}

/// Welche Gruppe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupId {
    /// Die automatische Gruppe der Positionen.
    Depot,
    /// Eine eigene Gruppe, Nummer in [`Watchlist::groups`].
    User(usize),
}

/// Eine Zeile der Leiste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Header(GroupId),
    /// Symbol Nummer `usize` der Gruppe.
    Item(GroupId, usize),
}

/// Ein Name für eine Gruppe: Buchstaben, Ziffern, Leerzeichen, `-`, `_`
/// und `.`, höchstens [`MAX_GROUP_NAME`] Zeichen, nicht leer, nicht nur
/// Ziffern (`#756733` öffnet einen Kontrakt) und nicht [`DEPOT`].
pub fn group_name(text: &str) -> Option<String> {
    let name = text.trim();
    let ok = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.');
    (!name.is_empty()
        && name.chars().count() <= MAX_GROUP_NAME
        && name.chars().all(ok)
        && !name.chars().all(|c| c.is_ascii_digit())
        && !name.eq_ignore_ascii_case(DEPOT))
    .then(|| name.to_owned())
}

/// Zeile `[Name] zu aktiv`: Name und Merkmale.
fn header_line(line: &str) -> Option<(&str, bool, bool)> {
    let rest = line.strip_prefix('[')?;
    let (name, flags) = rest.split_once(']')?;
    let mut collapsed = false;
    let mut active = false;
    for flag in flags.split_whitespace() {
        match flag.to_lowercase().as_str() {
            "zu" => collapsed = true,
            "aktiv" => active = true,
            _ => {}
        }
    }
    Some((name.trim(), collapsed, active))
}

/// Ein Symbol der Watchlist.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Item {
    pub symbol: String,
    pub exchange: Option<String>,
}

impl Item {
    /// `VX`, `spy@arca`; ein Symbol wie im Fenster getippt
    /// ([`entry::parse`]), die Börse aus Buchstaben und Ziffern; eine Formel
    /// mit Kennzeichen wie `=SPY/QQQ` ([`Item::word`]).
    pub fn parse(word: &str) -> Option<Item> {
        // Formel in ihrer Normalform; die Börsen stehen in ihr
        // (`=SPY@ARCA/QQQ`).
        if let Some(f) = marked_formula(word) {
            return Some(Item::of_formula(&f));
        }
        Item::symbol(word)
    }

    /// Wie [`Item::parse`], aber nie eine Formel: Symbole der Positionen wie
    /// `ABC-A` gehen über die Kontraktnummer (Codex Formeln R1).
    pub fn symbol(word: &str) -> Option<Item> {
        // Kontrakt über seine Nummer (Gruppe „Depot“, Tickersuche).
        if let Some(con_id) = kw_ib::select::parse_con_id(word) {
            return Some(Item {
                symbol: format!("#{con_id}"),
                exchange: None,
            });
        }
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
            InstrumentSpec::Future(_) | InstrumentSpec::Index(_) | InstrumentSpec::Contract(_) => {
                None
            }
            InstrumentSpec::Stock { .. } => exchange.map(str::to_ascii_uppercase),
        };
        Some(Item { symbol, exchange })
    }

    /// Das Symbol eines Charts; bei einer Formel sie.
    pub fn of(chart: &ChartSpec) -> Item {
        if let Some(f) = marked_formula(&chart.symbol) {
            return Item::of_formula(&f);
        }
        Item {
            symbol: chart.symbol.clone(),
            exchange: chart.exchange.clone(),
        }
    }

    /// Zeile einer Formel: `symbol` mit Kennzeichen wie in
    /// [`ChartSpec::symbol`] (`=SPY/QQQ`), damit sie überall eine Formel
    /// bleibt (Codex Formeln R2); in der Leiste ohne ([`Item::key`]).
    pub fn of_formula(formula: &Formula) -> Item {
        Item {
            symbol: formula_mark(formula),
            exchange: None,
        }
    }

    /// Wort in `watchlist.txt`: eine Formel mit Kennzeichen, sonst wie
    /// [`Item::key`].
    pub fn word(&self) -> String {
        match &self.exchange {
            Some(x) => format!("{}@{x}", self.symbol),
            None => self.symbol.clone(),
        }
    }

    /// Ein Kontrakt über seine Nummer (`#756733`).
    pub fn is_contract(&self) -> bool {
        self.symbol.starts_with('#')
    }

    /// Ein Kontrakt über seine Nummer, auch als Ticker einer Formel: Er
    /// gehört nur ins Depot (ein Futures-Monat läuft ab).
    pub fn has_contract(&self) -> bool {
        self.is_contract()
            || self
                .formula()
                .is_some_and(|f| f.symbols().iter().any(|s| s.symbol.starts_with('#')))
    }

    /// Die Formel, wenn die Zeile eine ist.
    pub fn formula(&self) -> Option<Formula> {
        match self.exchange {
            Some(_) => None,
            None => marked_formula(&self.symbol),
        }
    }

    /// Kurszeilen bei IB: das Symbol selbst, bei einer Formel ihre Ticker.
    pub fn quote_items(&self) -> Vec<Item> {
        match self.formula() {
            Some(f) => f
                .symbols()
                .iter()
                .map(|s| Item {
                    symbol: s.symbol.clone(),
                    exchange: s.exchange.clone(),
                })
                .collect(),
            None => vec![self.clone()],
        }
    }

    /// Nimmt die Kurszeilen aller Ticker gemeinsam auf, sofern sie passen.
    fn try_add_quote_keys(&self, keys: &mut Vec<String>) -> bool {
        let previous = keys.len();
        for part in self.quote_items() {
            let key = part.key();
            if !keys.iter().any(|k| k.eq_ignore_ascii_case(&key)) {
                if keys.len() == MAX_ITEMS {
                    keys.truncate(previous);
                    return false;
                }
                keys.push(key);
            }
        }
        true
    }

    /// Wie in der Leiste und in der Datei; eine Formel ohne Kennzeichen
    /// (in der Datei mit, [`Item::word`]).
    pub fn key(&self) -> String {
        match &self.exchange {
            Some(x) => format!("{}@{x}", self.symbol),
            None => self
                .symbol
                .strip_prefix(FORMULA_MARK)
                .unwrap_or(&self.symbol)
                .to_owned(),
        }
    }

    /// Chart dieser Zeile in `bar_size`; eine Formel mit Kennzeichen.
    pub fn chart_spec(&self, bar_size: BarSize) -> ChartSpec {
        ChartSpec {
            symbol: self.symbol.clone(),
            exchange: self.exchange.clone(),
            bar_size,
        }
    }

    pub fn spec(&self) -> InstrumentSpec {
        InstrumentSpec::parse(&self.symbol, self.exchange.as_deref())
    }

    /// Wechsel des Fensters auf dieses Symbol.
    pub fn wish(&self) -> Wish {
        if let Some(f) = self.formula() {
            return Wish::Formula(f.text().to_owned());
        }
        Wish::Listed {
            symbol: self.symbol.clone(),
            exchange: self.exchange.clone(),
        }
    }
}

/// Nur beim Lesen der Datei. Zeilen sind je Gruppe eindeutig, Kursabos
/// zählen gruppenübergreifend und können sich in vielen Formeln wiederholen.
#[derive(Default)]
struct ParsedItems {
    words: std::collections::HashSet<(usize, String)>,
    quote_keys: Vec<String>,
}

/// Die Liste samt letztem Stand der Kurse.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Watchlist {
    pub view: market::View,
    stats: std::collections::HashMap<String, market::Stats>,
    /// Eigene Gruppen; leer nur vor dem ersten Lesen.
    groups: Vec<Group>,
    /// Gruppe, in die `+` aufnimmt.
    active: usize,
    /// Die Gruppe „Depot“ ist eingeklappt.
    depot_collapsed: bool,
    /// Ziele der Gruppe „Depot“, aus den Positionen.
    depot: Vec<DepotRow>,
    /// Erste Positionsmeldung der TWS seit dem Start, auch eine leere Liste.
    /// Bis dahin sagt ein leeres Depot nichts über die Positionen.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    depot_since: Option<Instant>,
    /// Es fehlen noch Zeilen ([`kw_core::holdings::depot_incomplete`]).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    depot_incomplete: bool,
    /// Ziele, deren Zeile erst mit der Kontraktnummer entsteht ([`depot_item`]).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    depot_unnamed: bool,
    quotes: Vec<QuoteRow>,
    /// Implizite Wochenendkurse aus Hyperliquid; überschreiben am Wochenende
    /// die Anzeige passender Symbole, ohne IB-Kurse zu verändern.
    weekend_quotes: Vec<WeekendQuote>,
    /// Symbole mit offener Position (Funktion „Optionen im Chart“).
    held: Vec<String>,
    /// Die Datei war da, aber nicht lesbar: nicht überschreiben.
    keep_file: bool,
}

impl Watchlist {
    /// [`DEFAULT`] in der Gruppe „Watchlist“.
    pub fn standard() -> Watchlist {
        let mut group = Group::new(TITLE);
        group.items = DEFAULT.iter().filter_map(|w| Item::parse(w)).collect();
        Watchlist {
            groups: vec![group],
            ..Watchlist::default()
        }
    }

    /// Liest den Text; unlesbare und doppelte Zeilen fallen weg. Ohne
    /// Gruppe gibt es eine leere Gruppe „Watchlist“.
    pub fn parse(text: &str) -> Watchlist {
        let mut list = Watchlist::default();
        if let Some(view) = text.lines().find_map(|s| s.strip_prefix("# Ansicht ")) {
            list.view = serde_json::from_str(view).unwrap_or_default();
        }
        // Ziel der folgenden Symbole; `None` in `[Depot]`.
        let mut target: Option<usize> = None;
        // Symbole vor jeder Überschrift gehören zur Gruppe „Watchlist“, nach
        // `[Depot]` zu keiner (Codex Paket 2 R1).
        let mut seen_header = false;
        let mut parsed = ParsedItems::default();
        let mut active: Option<usize> = None;
        for (n, line) in text.lines().enumerate() {
            let word = line.trim();
            if word.is_empty() || word.starts_with('#') {
                continue;
            }
            if let Some((name, collapsed, is_active)) = header_line(word) {
                seen_header = true;
                if name.eq_ignore_ascii_case(DEPOT) {
                    list.depot_collapsed = collapsed;
                    target = None;
                    continue;
                }
                let Some(name) = group_name(name) else {
                    log::warn!(
                        "Watchlist: Zeile {} ist kein Gruppenname, übergangen",
                        n + 1
                    );
                    target = None;
                    continue;
                };
                let g = list.group_index(&name).or_else(|| {
                    (list.groups.len() < MAX_GROUPS).then(|| {
                        list.groups.push(Group::new(&name));
                        list.groups.len() - 1
                    })
                });
                if let Some(g) = g {
                    list.groups[g].collapsed |= collapsed;
                    if is_active {
                        active = Some(g);
                    }
                }
                target = g;
                continue;
            }
            // Symbole vor der ersten Gruppe: Gruppe „Watchlist“.
            if !seen_header && list.groups.is_empty() {
                list.groups.push(Group::new(TITLE));
                target = Some(0);
            }
            let Some(g) = target else {
                log::info!("Watchlist: Zeile {} gehört zu keiner eigenen Gruppe", n + 1);
                continue;
            };
            // Nur die Nummer ins Log: Die Zeile könnte eine Notiz sein.
            match Item::parse(word) {
                Some(item) => {
                    if !list.add_to(g, item, Some(&mut parsed)) {
                        log::info!("Watchlist: Zeile {} doppelt oder zu viele", n + 1);
                    }
                }
                None => log::warn!("Watchlist: Zeile {} ist kein Symbol, übergangen", n + 1),
            }
        }
        if list.groups.is_empty() {
            list.groups.push(Group::new(TITLE));
        }
        list.active = active.unwrap_or(0);
        list
    }

    pub fn to_text(&self) -> String {
        let mut text = HEADER.to_owned();
        if self.view != market::View::default()
            && let Ok(json) = serde_json::to_string(&self.view)
        {
            text.push_str(&format!("# Ansicht {json}\n"));
        }
        for (g, group) in self.groups.iter().enumerate() {
            text.push('[');
            text.push_str(&group.name);
            text.push(']');
            if group.collapsed {
                text.push_str(" zu");
            }
            if g == self.active && self.groups.len() > 1 {
                text.push_str(" aktiv");
            }
            text.push('\n');
            for item in &group.items {
                text.push_str(&item.word());
                text.push('\n');
            }
        }
        if self.depot_collapsed {
            text.push_str(&format!("[{DEPOT}] zu\n"));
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

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    #[cfg(test)]
    /// Die aktive Gruppe, in die `+` aufnimmt.
    pub fn active(&self) -> usize {
        self.active
    }

    pub fn depot_collapsed(&self) -> bool {
        self.depot_collapsed
    }

    /// Ziele der Gruppe „Depot“.
    pub fn depot(&self) -> &[DepotRow] {
        &self.depot
    }

    /// Ist die Gruppe „Depot“ seit dem Start geladen? Optionen auf Futures und
    /// in fremder Währung bekommen ihre Zeile erst mit dem nachgeschlagenen
    /// Basiswert. Weil das Nachschlagen auch ganz scheitern kann, gilt das
    /// Depot nach [`DEPOT_LOOKUP`] in jedem Fall als geladen.
    #[cfg(target_os = "macos")]
    pub fn depot_loaded(&self, now: Instant) -> bool {
        let missing = self.depot_incomplete || self.depot_unnamed;
        self.depot_since
            .is_some_and(|t| !missing || now >= t + DEPOT_LOOKUP)
    }

    /// Fehlen der Gruppe „Depot“ noch Zeilen?
    pub fn set_depot_incomplete(&mut self, incomplete: bool) {
        self.depot_incomplete = incomplete;
    }

    /// Neue Ziele der Gruppe „Depot“ aus den Positionen
    /// ([`kw_core::holdings::depot_targets`]); `true`, wenn sich dadurch die
    /// Symbole geändert haben (dann braucht der Thread der Kurse die neue
    /// Liste).
    pub fn set_depot(&mut self, targets: &[DepotTarget]) -> bool {
        let rows: Vec<DepotRow> = targets
            .iter()
            .filter_map(|t| {
                Some(DepotRow {
                    item: depot_item(t)?,
                    label: t.label.clone(),
                    currency: t.currency.clone(),
                })
            })
            .collect();
        let same_items = rows.len() == self.depot.len()
            && rows.iter().zip(&self.depot).all(|(a, b)| a.item == b.item);
        self.depot_unnamed = rows.len() < targets.len();
        self.depot = rows;
        self.depot_since.get_or_insert_with(Instant::now);
        !same_items
    }

    /// Alle Symbole ohne Doppelte, in der Reihenfolge der Leiste: Depot,
    /// dann die eigenen Gruppen.
    pub fn items(&self) -> Vec<&Item> {
        // Das Depot kann weit mehr Positionen als Kursabos enthalten.
        // Die Menge prüft nur auf Duplikate, die erste Fundstelle zählt.
        let len = self.depot.len() + self.groups.iter().map(|g| g.items.len()).sum::<usize>();
        let mut seen = HashSet::with_capacity(len);
        let mut out = Vec::with_capacity(len);
        for item in self
            .depot
            .iter()
            .map(|d| &d.item)
            .chain(self.groups.iter().flat_map(|g| &g.items))
        {
            if seen.insert(item) {
                out.push(item);
            }
        }
        out
    }

    fn group_index(&self, name: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.name.to_lowercase() == name.to_lowercase())
    }

    fn add_to(&mut self, g: usize, item: Item, parsed: Option<&mut ParsedItems>) -> bool {
        // Ein Kontrakt über seine Nummer gehört nur ins Depot: In der Datei
        // stünde `#756733`, ohne lesbaren Namen, und ein Futures-Monat läuft
        // ab.
        let word = item.word();
        if Item::parse(&word).as_ref() != Some(&item) || item.has_contract() {
            return false;
        }
        let Some(group) = self.groups.get(g) else {
            return false;
        };
        if let Some(seen) = parsed {
            let row = (g, word);
            if seen.words.contains(&row) || !item.try_add_quote_keys(&mut seen.quote_keys) {
                return false;
            }
            seen.words.insert(row);
        } else if group.items.contains(&item) {
            return false;
        } else if !self.groups.iter().any(|other| other.items.contains(&item)) {
            // Bei „+“ nur für eine neue Zeile die aktuellen Abos zählen.
            let mut keys = Vec::new();
            for row in self
                .groups
                .iter()
                .flat_map(|group| &group.items)
                .chain([&item])
            {
                if !row.try_add_quote_keys(&mut keys) {
                    return false;
                }
            }
        }
        self.groups[g].items.push(item);
        true
    }

    /// Hängt `item` an die aktive Gruppe an; `false`, wenn es dort schon
    /// steht, die Liste voll ist oder es sich nicht so speichern lässt,
    /// dass es wieder gelesen wird (etwa `BRK B` von der Kommandozeile).
    pub fn add(&mut self, item: Item) -> bool {
        if self.groups.is_empty() {
            self.groups.push(Group::new(TITLE));
        }
        let g = self.active.min(self.groups.len() - 1);
        self.add_to(g, item, None)
    }

    /// Entfernt `item` aus der aktiven Gruppe, steht es dort nicht, aus der
    /// ersten, in der es steht. Eine leere Gruppe verschwindet, solange eine
    /// andere bleibt. `false`, wenn `item` in keiner Gruppe war.
    pub fn remove(&mut self, item: &Item) -> bool {
        let in_active = self
            .groups
            .get(self.active)
            .is_some_and(|g| g.items.contains(item));
        let g = if in_active {
            self.active
        } else {
            match self.groups.iter().position(|g| g.items.contains(item)) {
                Some(g) => g,
                None => return false,
            }
        };
        self.groups[g].items.retain(|i| i != item);
        if self.groups[g].items.is_empty() && self.groups.len() > 1 {
            self.groups.remove(g);
            if self.active > g || self.active >= self.groups.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
        true
    }

    /// Macht die Gruppe `name` aktiv und klappt sie aus; gibt es sie nicht,
    /// wird sie angelegt (Großschreibung wie „Ideen“). `false` bei einem
    /// ungültigen Namen oder zu vielen Gruppen.
    pub fn select_group(&mut self, name: &str) -> bool {
        let Some(name) = group_name(name) else {
            return false;
        };
        let g = match self.group_index(&name) {
            Some(g) => g,
            None => {
                if self.groups.len() >= MAX_GROUPS {
                    return false;
                }
                let mut chars = name.chars();
                let pretty: String = chars
                    .next()
                    .map(|c| {
                        c.to_uppercase()
                            .chain(chars.flat_map(char::to_lowercase))
                            .collect()
                    })
                    .unwrap_or_default();
                self.groups.push(Group::new(&pretty));
                self.groups.len() - 1
            }
        };
        self.active = g;
        self.groups[g].collapsed = false;
        true
    }

    /// Klick auf eine Überschrift: klappt ein oder aus; eine eigene Gruppe
    /// wird dabei aktiv.
    pub fn toggle(&mut self, group: GroupId) {
        match group {
            GroupId::Depot => self.depot_collapsed = !self.depot_collapsed,
            GroupId::User(g) => {
                if let Some(x) = self.groups.get_mut(g) {
                    x.collapsed = !x.collapsed;
                    self.active = g;
                }
            }
        }
    }

    /// Zeilen der Leiste: Überschrift je Gruppe, darunter ihre Symbole,
    /// solange sie nicht eingeklappt ist. „Depot“ nur mit Positionen.
    fn unsorted_slots(&self) -> Vec<Slot> {
        let mut out = Vec::new();
        let shown = self.depot_shown();
        if !shown.is_empty() {
            out.push(Slot::Header(GroupId::Depot));
            if !self.depot_collapsed {
                out.extend(shown.into_iter().map(|k| Slot::Item(GroupId::Depot, k)));
            }
        }
        let mut group = |id: GroupId, len: usize, collapsed: bool| {
            out.push(Slot::Header(id));
            if !collapsed {
                out.extend((0..len).map(|k| Slot::Item(id, k)));
            }
        };
        for (g, x) in self.groups.iter().enumerate() {
            group(GroupId::User(g), x.items.len(), x.collapsed);
        }
        out
    }

    /// Nummern der Zeilen der Gruppe „Depot“, die sie zeigt: ohne
    /// Positionen, deren Kontrakt die TWS nicht kennt (etwa ein
    /// ausgelaufenes Bezugsrecht); sie hätten weder Kurs noch Chart
    /// (Wunsch nach dem Live-Test). Der Kurs-Thread behält sie, damit sie
    /// nicht nach jedem Versuch wieder auftauchen.
    pub(crate) fn depot_shown(&self) -> Vec<usize> {
        (0..self.depot.len())
            .filter(|&k| {
                let key = self.depot[k].item.key();
                !self.quotes.iter().any(|q| q.key == key && q.unknown)
            })
            .collect()
    }

    /// Das Symbol einer Zeile; `None` bei einer Überschrift.
    pub fn item_at(&self, slot: Slot) -> Option<&Item> {
        match slot {
            Slot::Header(_) => None,
            Slot::Item(GroupId::Depot, k) => self.depot.get(k).map(|d| &d.item),
            Slot::Item(GroupId::User(g), k) => self.groups.get(g)?.items.get(k),
        }
    }

    /// Nummer der ersten sichtbaren Zeile mit `item`.
    pub fn slot_of(&self, item: &Item) -> Option<usize> {
        self.slots()
            .into_iter()
            .position(|s| self.item_at(s) == Some(item))
    }

    /// Nächstes (`down`) oder voriges sichtbares Symbol nach `current`,
    /// Überschriften übersprungen und jedes Symbol nur beim ersten
    /// Vorkommen (sonst bliebe ↓ an einem Symbol hängen, das in zwei
    /// Gruppen steht); steht es nicht in der Leiste, das erste bzw. letzte.
    /// `None` am Ende der Liste.
    pub fn step(&self, current: Option<&Item>, down: bool) -> Option<&Item> {
        let mut visible: Vec<&Item> = Vec::new();
        for item in self.slots().into_iter().filter_map(|s| self.item_at(s)) {
            if !visible.contains(&item) {
                visible.push(item);
            }
        }
        let at = current.and_then(|c| visible.iter().position(|i| *i == c));
        match (at, down) {
            (None, true) => visible.first().copied(),
            (None, false) => visible.last().copied(),
            (Some(i), true) => visible.get(i + 1).copied(),
            (Some(i), false) => i.checked_sub(1).and_then(|i| visible.get(i).copied()),
        }
    }

    /// Symbole für neue Zellen im Raster (Paket 3): die sichtbaren
    /// Symbole nach `after`, am Ende von vorn weiter, ohne die schon in
    /// `shown`; höchstens `n`. Steht `after` nicht in der Leiste, ab dem
    /// ersten.
    pub fn fill(&self, after: Option<&Item>, shown: &[Item], n: usize) -> Vec<Item> {
        let mut visible: Vec<&Item> = Vec::new();
        for item in self.slots().into_iter().filter_map(|s| self.item_at(s)) {
            if !visible.contains(&item) {
                visible.push(item);
            }
        }
        let start = after
            .and_then(|a| visible.iter().position(|i| *i == a))
            .map_or(0, |i| i + 1);
        let k = visible.len();
        (0..k)
            .map(|j| visible[(start + j) % k])
            .filter(|i| !shown.contains(i))
            .take(n)
            .cloned()
            .collect()
    }

    /// Für den Thread der Kurse: jedes Symbol einmal, höchstens
    /// [`MAX_ITEMS`], die Gruppe „Depot“ zuerst. Weitere Symbole stehen in
    /// der Leiste ohne Kurs (Codex Paket 2 R1).
    /// Symbole für den Kurs-Thread; die nur im Depot stehen, laufen im
    /// Takt des Hintergrunds ([`Listed::background`]).
    /// Formeln abonnieren ihre Ticker ([`Item::quote_items`]).
    pub fn listed(&self) -> Vec<Listed> {
        let mut out: Vec<Listed> = Vec::new();
        for item in self.items() {
            let own = self.groups.iter().any(|g| g.items.contains(item));
            for part in item.quote_items() {
                let key = part.key();
                if let Some(l) = out.iter_mut().find(|l| l.key.eq_ignore_ascii_case(&key)) {
                    l.background &= !own;
                } else if out.len() < MAX_ITEMS {
                    out.push(Listed {
                        key,
                        spec: part.spec(),
                        background: !own,
                    });
                }
            }
        }
        out
    }

    pub fn set_quotes(&mut self, rows: Vec<QuoteRow>) {
        self.quotes = rows;
    }

    /// Nur Beschriftung für einen leeren Offline-Chart mit passender Börse
    /// und, falls bereits aufgelöst, identischem Kontrakt.
    pub fn offline_price(&self, item: &Item, con_id: Option<i64>) -> Option<String> {
        let key = item.key();
        let row = self.quotes.iter().find(|q| {
            q.key == key
                && q.stale
                && matches!(q.status, QuoteStatus::Saved | QuoteStatus::Live)
                && con_id.is_none_or(|id| q.con_id == Some(id))
        })?;
        row.quote.last.or(row.quote.close)?;
        let label = match (row.delayed, row.quote.last.is_some()) {
            (true, _) => "Verzögerter Kurs",
            (false, true) => "Letzter Kurs",
            (false, false) => "Letzter Schlusskurs",
        };
        Some(format!("{label} {}", quote_texts(Some(row)).0))
    }

    /// Schlüssel aller Zeilen, die die Leiste zeigen kann (auch hinter der
    /// Grenze der Abos, [`MAX_ITEMS`]).
    fn shown_keys(&self) -> Vec<String> {
        self.items()
            .into_iter()
            .flat_map(Item::quote_items)
            .map(|i| i.key())
            .collect()
    }

    /// `true`, wenn `rows` gegen den gemerkten Stand eine Zeile der Leiste
    /// ändert. Kurse von Symbolen, die nur wegen eines Alarms abonniert
    /// sind, und die Liste der Einzelkurse für Alarme zählen nicht: Sie
    /// zeichnen die Leiste nicht neu (Codex Abschluss R1, R2).
    pub fn quotes_change_rows(&self, rows: &[QuoteRow]) -> bool {
        let keys = self.shown_keys();
        let shown = |rs: &[QuoteRow]| -> Vec<QuoteRow> {
            rs.iter()
                .filter(|r| keys.iter().any(|k| k.eq_ignore_ascii_case(&r.key)))
                .map(|r| QuoteRow {
                    last_ticks: Vec::new(),
                    generation: 0,
                    ..r.clone()
                })
                .collect()
        };
        shown(&self.quotes) != shown(rows)
    }

    /// Wie [`Self::quotes_change_rows`] für die Wochenendkurse.
    pub fn weekend_quotes_change_rows(&self, rows: &[WeekendQuote]) -> bool {
        let keys = self.shown_keys();
        let shown = |rs: &[WeekendQuote]| -> Vec<WeekendQuote> {
            rs.iter()
                .filter(|r| keys.iter().any(|k| k.eq_ignore_ascii_case(&r.key)))
                .cloned()
                .collect()
        };
        shown(&self.weekend_quotes) != shown(rows)
    }

    /// Setzt die impliziten Wochenendkurse aus Hyperliquid (leer außerhalb des
    /// Wochenendes oder wenn ausgeschaltet).
    pub fn set_weekend_quotes(&mut self, rows: Vec<WeekendQuote>) {
        self.weekend_quotes = rows;
    }

    pub fn has_premarket(&self, key: &str) -> bool {
        self.quotes
            .iter()
            .any(|q| q.key.eq_ignore_ascii_case(key) && q.premarket_price().is_some())
    }

    /// Charts und Depot können denselben Kontrakt unter verschiedenen
    /// Schlüsseln führen. Nur der aufgelöste Kontrakt zählt.
    pub fn premarket_price(&self, con_id: i64) -> Option<f64> {
        self.quotes
            .iter()
            .filter(|q| q.con_id == Some(con_id))
            .find_map(QuoteRow::premarket_price)
    }

    /// Den letzten HL-Stand für einen Ausfall behalten. Auch ein später
    /// eintreffender HL-Batch darf IB nicht wieder verdrängen.
    fn weekend_quote(&self, key: &str) -> Option<&WeekendQuote> {
        self.weekend_quotes
            .iter()
            .find(|q| q.key.eq_ignore_ascii_case(key))
            .filter(|_| !self.has_premarket(key))
    }

    pub fn has_weekend_quote(&self, key: &str) -> bool {
        self.weekend_quote(key).is_some_and(|q| !q.stale)
    }

    pub fn alarm_quote(&self, key: &str, weekend: bool) -> AlarmQuote {
        if weekend && let Some(q) = self.weekend_quote(key).filter(|q| !q.stale) {
            return AlarmQuote {
                price: Some(q.price),
                tick: Some(q.min_tick),
                weekend: true,
                problem: "",
            };
        }
        let q = self.quotes.iter().find(|q| q.key.eq_ignore_ascii_case(key));
        let problem = match q {
            Some(q) if q.stale => "Kurs veraltet",
            Some(q) if q.delayed => "Nur verzögerter Kurs",
            Some(q) if q.status == QuoteStatus::Live && q.quote.last.is_some() => "",
            Some(QuoteRow {
                status: QuoteStatus::Failed(reason),
                ..
            }) => reason,
            _ => "Wartet auf Kurs",
        };
        AlarmQuote {
            price: q.filter(|_| problem.is_empty()).and_then(|q| q.quote.last),
            tick: q.and_then(|q| q.min_tick),
            weekend: false,
            problem,
        }
    }

    /// Symbole mit offener Position, bei Optionen das des Basiswerts.
    pub fn set_held(&mut self, symbols: Vec<String>) {
        self.held = symbols;
    }

    #[cfg(test)]
    /// Einträge der Leiste, Zeile für Zeile wie [`Self::slots`]; `current`
    /// ist der Chart des Fensters. Zeilen der Gruppe „Depot“ zeigen wie alle
    /// die Tagesänderung, nur ohne Punkt für die Position.
    pub fn entries(&self, current: Option<&Item>) -> Vec<SidebarEntry> {
        self.entries_for(current, &self.slots())
    }

    /// Nutzt genau dieselben (gefilterten, sortierten) Zeilen wie die Notizknöpfe.
    pub fn entries_for(&self, current: Option<&Item>, slots: &[Slot]) -> Vec<SidebarEntry> {
        let count = |index: usize, total, collapsed| {
            if collapsed || self.view.filter == market::Filter::All {
                total
            } else {
                slots[index + 1..]
                    .iter()
                    .take_while(|s| matches!(s, Slot::Item(..)))
                    .count()
            }
        };
        slots
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(i, slot)| match slot {
                Slot::Header(GroupId::Depot) => Some(SidebarEntry::Header(SidebarHeader {
                    title: DEPOT.to_owned(),
                    count: count(i, self.depot_shown().len(), self.depot_collapsed),
                    collapsed: self.depot_collapsed,
                    active: false,
                })),
                Slot::Header(GroupId::User(g)) => {
                    let group = self.groups.get(g)?;
                    Some(SidebarEntry::Header(SidebarHeader {
                        title: group.name.clone(),
                        count: count(i, group.items.len(), group.collapsed),
                        collapsed: group.collapsed,
                        // Nur bei mehreren eigenen Gruppen gibt es etwas zu
                        // unterscheiden.
                        active: g == self.active && self.groups.len() > 1,
                    }))
                }
                Slot::Item(GroupId::Depot, k) => {
                    let d = self.depot.get(k)?;
                    let mut row = self.row(&d.item, current, true);
                    row.symbol = self.depot_label(d);
                    Some(SidebarEntry::Row(row))
                }
                Slot::Item(..) => {
                    let item = self.item_at(slot)?;
                    Some(SidebarEntry::Row(self.row(item, current, false)))
                }
            })
            .collect()
    }

    /// Beschriftung einer Zeile der Gruppe „Depot“: bei einem Kontrakt über
    /// seine Nummer der Name bei IB mit Monat, etwa `ESZ6` und `ESH7` statt
    /// zweimal `ES`, sobald der Kurs-Thread ihn kennt; sonst das Symbol.
    /// Eine andere Währung als US-Dollar steht dahinter (`SAP EUR`).
    fn depot_label(&self, d: &DepotRow) -> String {
        let key = d.item.key();
        let name = d
            .item
            .is_contract()
            .then(|| self.quotes.iter().find(|q| q.key == key))
            .flatten()
            .and_then(|q| q.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| d.label.clone());
        match &d.currency {
            Some(currency) => format!("{name} {currency}"),
            None => name,
        }
    }

    fn row(&self, item: &Item, current: Option<&Item>, depot: bool) -> SidebarRow {
        let key = item.key();
        if let Some(formula) = item.formula() {
            let quote = formula_quote(&formula, &self.quotes);
            let (price, change, direction) = formula_quote_texts(&formula, quote.as_ref());
            return SidebarRow {
                symbol: key,
                price,
                change,
                direction,
                current: current == Some(item),
                stale: quote.is_none_or(|q| q.stale),
                held: false,
            };
        }
        if let Some(wq) = self.weekend_quote(&key) {
            let (price, change, direction) = weekend_quote_texts(wq);
            return SidebarRow {
                symbol: key,
                price,
                change,
                direction,
                current: current == Some(item),
                stale: wq.stale,
                // In der Gruppe „Depot“ sagt der Punkt nichts Neues.
                held: !depot && self.held.contains(&item.symbol),
            };
        }
        let quote = self.quotes.iter().find(|q| q.key == key);
        let (price, change, direction) = quote_texts(quote);
        SidebarRow {
            symbol: key,
            price,
            change,
            direction,
            current: current == Some(item),
            stale: quote.is_none_or(|q| q.stale),
            // In der Gruppe „Depot“ sagt der Punkt nichts Neues.
            held: !depot && self.held.contains(&item.symbol),
        }
    }
}

/// Das Ziel einer Zeile der Gruppe „Depot“: das Symbol, wenn es genau
/// diese Art öffnet; sonst der Kontrakt über seine Nummer, etwa bei einer
/// Option auf die Aktie `ES`, die als Symbol den Future träfe (Codex
/// Paket 2 R1), oder bei einem Symbol mit Leerzeichen.
fn depot_item(target: &DepotTarget) -> Option<Item> {
    let by_number = || {
        target.con_id.map(|c| Item {
            symbol: format!("#{c}"),
            exchange: None,
        })
    };
    match &target.key {
        DepotKey::Symbol(symbol) => match Item::symbol(symbol) {
            Some(item) if !matches!(item.spec(), InstrumentSpec::Future(_)) => Some(item),
            _ => by_number(),
        },
        DepotKey::Contract(con_id) => Some(Item {
            symbol: format!("#{con_id}"),
            exchange: None,
        }),
    }
}

/// Kurs einer Formelzeile aus den Kursen ihrer Ticker: letzter Kurs aus
/// den letzten (ohne einen den Schluss des Vortags), Vergleich aus den
/// Schlüssen des Vortags, beides über [`Formula::eval`]. Stellen nach
/// [`kw_core::value_tick`]. Fehlt ein Ticker, `None` („...“); ist einer
/// gescheitert, dessen Grund. Veraltet oder verzögert, wenn es ein Ticker
/// ist. Ist der Vergleich nicht positiv (etwa bei `ES-NQ`), gibt es keine
/// Änderung in Prozent ([`kw_ib::quotes::Quote::change_percent`]).
/// Kurs und Änderung einer Formelzeile: die Änderung in Prozent nur, wenn
/// Kurs und Vergleich über null liegen und die Formel nichts abzieht; sonst
/// als Differenz im Preisformat der Zeile (ein Spread um null hätte
/// beliebig große Prozente).
fn formula_quote_texts(formula: &Formula, quote: Option<&QuoteRow>) -> (String, String, Direction) {
    let texts = quote_texts(quote);
    let Some(q) = quote else {
        return texts;
    };
    let (Some(last), Some(close)) = (q.quote.last, q.quote.close) else {
        return texts;
    };
    let percent = last > 0.0 && close > 0.0 && !formula.text().contains('-');
    if percent || q.stale || q.delayed || matches!(q.status, QuoteStatus::Failed(_)) {
        return texts;
    }
    let format = q
        .min_tick
        .and_then(Tick::of)
        .map_or(PriceFormat::Decimal(2), PriceFormat::of);
    let size = format.exact_text((last - close).abs());
    let direction = match () {
        _ if size == format.exact_text(0.0) => Direction::Flat,
        _ if last < close => Direction::Down,
        _ => Direction::Up,
    };
    let change = match direction {
        Direction::Flat => size,
        Direction::Down => format!("-{size}"),
        Direction::Up => format!("+{size}"),
    };
    (texts.0, change, direction)
}

/// Text einer Formelzeile ohne Wert (Division durch null).
const UNDEFINED: &str = "n. def.";

fn formula_quote(formula: &Formula, rows: &[QuoteRow]) -> Option<QuoteRow> {
    let mut parts = Vec::new();
    for s in formula.symbols() {
        let key = Item {
            symbol: s.symbol.clone(),
            exchange: s.exchange.clone(),
        }
        .key();
        parts.push(rows.iter().find(|q| q.key.eq_ignore_ascii_case(&key))?);
    }
    let failed = parts.iter().find_map(|q| match q.status {
        QuoteStatus::Failed(why) => Some(why),
        _ => None,
    });
    let lasts: Option<Vec<f64>> = parts
        .iter()
        .map(|q| q.quote.last.or(q.quote.close))
        .collect();
    let closes: Option<Vec<f64>> = parts.iter().map(|q| q.quote.close).collect();
    let priced = lasts.is_some();
    let last = lasts.and_then(|v| formula.eval(&v));
    let close = closes.and_then(|v| formula.eval(&v));
    let ticks: Vec<f64> = parts.iter().filter_map(|q| q.min_tick).collect();
    let status = match failed {
        Some(why) => QuoteStatus::Failed(why),
        None if parts.iter().any(|q| q.status == QuoteStatus::Offline) => QuoteStatus::Offline,
        None if last.is_some() && parts.iter().any(|q| q.status == QuoteStatus::Saved) => {
            QuoteStatus::Saved
        }
        None if last.is_some() => QuoteStatus::Live,
        // Alle Ticker haben einen Kurs, die Formel aber keinen Wert (etwa
        // `1/(A-B)` bei `A = B`): ein Hinweis statt des Schlusses vom
        // Vortag (Codex Formeln R1).
        None if priced => QuoteStatus::Failed(UNDEFINED),
        None => QuoteStatus::Waiting,
    };
    Some(QuoteRow {
        key: formula.text().to_owned(),
        quote: Quote { last, close },
        // Stellen nach dem größeren Betrag aus Kurs und Vergleich: Ein
        // Spread um null springt sonst mit jedem Kurs.
        min_tick: last.map(|v| {
            let size = close.map_or(v.abs(), |c| v.abs().max(c.abs()));
            kw_core::value_tick(&ticks, size)
        }),
        status,
        stale: parts.iter().any(|q| q.stale),
        delayed: parts.iter().any(|q| q.delayed),
        name: None,
        unknown: false,
        premarket: false,
        last_ticks: Vec::new(),
        con_id: None,
        generation: 0,
    })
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
    if q.status == QuoteStatus::Offline {
        return ("kein Kurs".into(), String::new(), Direction::Flat);
    }
    let Some(price) = q.quote.last.or(q.quote.close) else {
        return waiting;
    };
    // Bei Anleihe-Futures in Zweiunddreißigsteln (`112'16.5`).
    let format = q
        .min_tick
        .and_then(Tick::of)
        .map_or(PriceFormat::Decimal(2), PriceFormat::of);
    // Kein Tagesvergleich aus Kursen vor einer Unterbrechung.
    if q.stale || q.delayed {
        let hint = if q.delayed {
            "verz."
        } else if q.status == QuoteStatus::Saved && q.quote.last.is_none() {
            "Schluss"
        } else if q.status == QuoteStatus::Saved {
            "gesp."
        } else {
            "alt"
        };
        return (format.exact_text(price), hint.into(), Direction::Flat);
    }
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
    (format.exact_text(price), change, direction)
}

/// Impliziter Wochenendkurs aus Hyperliquid: Tilde markiert den berechneten
/// Kurs, Prozentänderung bezieht sich auf den IB-Freitagsschluss.
fn weekend_quote_texts(wq: &WeekendQuote) -> (String, String, Direction) {
    let format = Tick::of(wq.min_tick).map_or(PriceFormat::Decimal(2), PriceFormat::of);
    let (change, direction) = if wq.change_percent.is_finite() {
        let text = format!("{:+.2}%", wq.change_percent);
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
    } else {
        (String::new(), Direction::Flat)
    };
    (
        format!("~{}", format.exact_text(wq.price)),
        change,
        direction,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_ib::quotes::Quote;

    fn item(w: &str) -> Item {
        Item::parse(w).unwrap()
    }

    #[test]
    fn hidden_quotes_do_not_redraw_the_sidebar() {
        let mut list = Watchlist::parse("SPY\nQQQ\n");
        list.set_quotes(vec![
            quote("SPY", Some(600.0), Some(598.0), 0.01),
            quote("IWM", Some(220.0), Some(219.0), 0.01),
        ]);
        // Nur der Kurs eines Alarm-Symbols ohne Zeile ändert sich.
        let hidden = vec![
            quote("SPY", Some(600.0), Some(598.0), 0.01),
            quote("IWM", Some(221.0), Some(219.0), 0.01),
        ];
        assert!(!list.quotes_change_rows(&hidden));
        // Einzelkurse für Alarme allein zählen nicht.
        let mut ticks = hidden.clone();
        ticks[0].last_ticks = vec![600.0];
        assert!(!list.quotes_change_rows(&ticks));
        // Eine gezeigte Zeile schon.
        let shown = vec![
            quote("SPY", Some(601.0), Some(598.0), 0.01),
            quote("IWM", Some(221.0), Some(219.0), 0.01),
        ];
        assert!(list.quotes_change_rows(&shown));
    }

    fn quote(key: &str, last: Option<f64>, close: Option<f64>, tick: f64) -> QuoteRow {
        QuoteRow {
            key: key.into(),
            quote: Quote { last, close },
            min_tick: Some(tick),
            status: QuoteStatus::Live,
            stale: false,
            delayed: false,
            name: None,
            unknown: false,
            premarket: false,
            last_ticks: Vec::new(),
            con_id: None,
            generation: 0,
        }
    }

    #[test]
    fn formula_rows_round_trip_and_quote_their_tickers() {
        let mut list = Watchlist::parse("SPY\n=spy@arca/qqq\n=(aapl+msft)/2\n");
        let keys: Vec<String> = list.items().into_iter().map(Item::key).collect();
        assert_eq!(keys, ["SPY", "SPY@ARCA/QQQ", "(AAPL+MSFT)/2"]);
        // In der Datei mit Kennzeichen, in der Leiste ohne.
        assert!(list.to_text().contains("\n=SPY@ARCA/QQQ\n=(AAPL+MSFT)/2\n"));
        assert_eq!(Watchlist::parse(&list.to_text()), list);
        let formula = Item::parse("=SPY@ARCA/QQQ").unwrap();
        assert_eq!(formula.wish(), Wish::Formula("SPY@ARCA/QQQ".into()));
        // Als Chart (Raster aus der Watchlist) bleibt sie eine Formel
        // (Codex Formeln R2).
        assert_eq!(formula.chart_spec(BarSize::M5).symbol, "=SPY@ARCA/QQQ");
        assert_eq!(Item::of(&formula.chart_spec(BarSize::M5)), formula);
        assert!(Item::parse("SPY").unwrap().formula().is_none());
        // Kurse je Ticker, jeder einmal; die Formel selbst ist keine Zeile bei IB.
        let listed: Vec<String> = list.listed().into_iter().map(|l| l.key).collect();
        assert_eq!(listed, ["SPY", "SPY@ARCA", "QQQ", "AAPL", "MSFT"]);
        assert!(list.listed().iter().all(|l| !l.background));
        // `+` nimmt eine Formel auf, eine mit Kontraktnummer vorn nicht
        // (Kontraktnummern gehören nur ins Depot).
        assert!(list.add(Item::parse("=ES-NQ").unwrap()));
        assert!(!list.add(Item::parse("=#756733/SPY").unwrap()));
        // Ohne Kennzeichen ist kein Wort eine Formel: Ein altes `ABC@X-Y`
        // bleibt ein Symbol mit Börse, `ABC-A` keins (Codex Formeln R1).
        assert_eq!(
            Item::parse("ABC@X-Y"),
            Some(Item {
                symbol: "ABC".into(),
                exchange: Some("X-Y".into())
            })
        );
        assert_eq!(Item::parse("ABC-A"), None);
        assert_eq!(Item::parse("SPY/QQQ"), None);
        // Ein Kurs eines Tickers zeichnet die Zeile neu.
        assert!(list.quotes_change_rows(&[quote("QQQ", Some(500.0), Some(490.0), 0.01)]));
    }

    #[test]
    fn a_formula_row_computes_price_and_daily_change_from_its_tickers() {
        let mut list = Watchlist::parse("=SPY/QQQ\n=ES-NQ\n=1/(SPY-QQQ)\n");
        let rows = |list: &Watchlist| row_list(list, None);
        // Ohne Kurs eines Tickers wartet die Zeile.
        list.set_quotes(vec![quote("SPY", Some(600.0), Some(594.0), 0.01)]);
        assert_eq!(rows(&list)[0].price, "...");
        list.set_quotes(vec![
            quote("SPY", Some(600.0), Some(594.0), 0.01),
            quote("QQQ", Some(500.0), Some(500.0), 0.01),
            quote("ES", Some(6000.0), Some(6010.0), 0.25),
            quote("NQ", Some(21000.0), Some(21100.0), 0.25),
        ]);
        let r = rows(&list);
        assert_eq!(r[0].symbol, "SPY/QQQ");
        // 600/500 = 1.2, Vortag 594/500 = 1.188: +1.01 %.
        assert_eq!(r[0].price, "1.2000");
        assert_eq!(r[0].change, "+1.01%");
        assert_eq!(r[0].direction, Direction::Up);
        assert!(!r[0].stale && !r[0].held);
        // Ein Spread hat keine Änderung in Prozent, sondern die Differenz:
        // −15000 gegen −15090 am Vortag (Bildprüfung Formeln).
        assert_eq!(r[1].price, "-15000.00");
        assert_eq!(r[1].change, "+90.00");
        assert_eq!(r[1].direction, Direction::Up);
        // Ohne Wert (1/0) kein Schluss vom Vortag, sondern ein Hinweis
        // (Codex Formeln R1).
        list.set_quotes(vec![
            quote("SPY", Some(500.0), Some(594.0), 0.01),
            quote("QQQ", Some(500.0), Some(500.0), 0.01),
        ]);
        assert_eq!(rows(&list)[2].price, UNDEFINED);
        // Veraltet, wenn ein Ticker es ist; gescheitert mit seinem Grund.
        let mut stale = quote("QQQ", Some(500.0), Some(500.0), 0.01);
        stale.stale = true;
        let failed = QuoteRow {
            status: QuoteStatus::Failed("kein Abo"),
            ..quote("NQ", None, None, 0.25)
        };
        list.set_quotes(vec![
            quote("SPY", Some(600.0), Some(594.0), 0.01),
            stale,
            quote("ES", Some(6000.0), Some(6010.0), 0.25),
            failed,
        ]);
        let r = rows(&list);
        assert!(r[0].stale);
        assert_eq!(r[1].price, "kein Abo");
    }

    #[test]
    fn loading_reuses_only_accepted_quote_keys_across_groups() {
        let mut text = (0..MAX_ITEMS - 1)
            .map(|i| format!("S{i}\n"))
            .collect::<String>();
        // Noch eine Kurszeile frei. Die erste Formel braucht zwei,
        // der Kontrakt ist unzulässig. Nur X@ARCA darf dazukommen.
        text.push_str(
            "[Ideen] zu\n=X/Y\n=#756733/S1\n=s0/x@arca\n=S0/X@ARCA\nX\n\
             [Andere] aktiv\n=S0/X@ARCA\n[ideen]\n=S1/S0\n=S0/X@ARCA\n=Y/S0\n",
        );
        let list = Watchlist::parse(&text);
        assert!(list.groups[1].collapsed);
        assert_eq!(list.active, 2);
        let ratio = item("=S0/X@ARCA");
        assert_eq!(list.groups[1].items, [ratio.clone(), item("=S1/S0")]);
        assert_eq!(list.groups[2].items, [ratio]);
        let listed = list.listed();
        assert_eq!(listed.len(), MAX_ITEMS);
        assert_eq!(listed.last().unwrap().key, "X@ARCA");
        assert_eq!(Watchlist::parse(&list.to_text()), list);
    }

    #[test]
    #[ignore = "Laufzeitmessung mit künstlicher Watchlist im Release-Build"]
    fn bench_watchlist_load() {
        use std::{hint::black_box, time::Instant};

        let dir = tempfile::tempdir().unwrap();
        for n in [3, 50, 100, 250, 500, 1000] {
            for formulas in [false, true] {
                if !formulas && n > MAX_ITEMS {
                    continue;
                }
                let text = (0..n)
                    .map(|i| {
                        if formulas {
                            format!("=AAA{:02}/BBB{:02}\n", i % 25, i / 25)
                        } else {
                            format!("AAA{i:02}\n")
                        }
                    })
                    .collect::<String>();
                std::fs::write(dir.path().join(FILE), text).unwrap();
                // 25 × 25 Verhältnisse belegen alle 50 Kurszeilen.
                let list = Watchlist::load_from(dir.path());
                assert_eq!(list.groups[0].items.len(), n.min(625));
                let mut samples = [0; 11];
                for sample in &mut samples {
                    let start = Instant::now();
                    black_box(Watchlist::load_from(dir.path()));
                    *sample = start.elapsed().as_nanos();
                }
                samples.sort_unstable();
                println!(
                    "{n} Zeilen, Formeln {formulas}, Median {} ns, p90 {} ns",
                    samples[5], samples[9]
                );
            }
        }
    }

    #[test]
    fn a_formula_counts_its_tickers_towards_the_cap() {
        let mut list = Watchlist::parse("");
        for k in 0..MAX_ITEMS - 1 {
            assert!(list.add(Item::parse(&format!("S{k}")).unwrap()));
        }
        // Zwei neue Kurszeilen passen nicht mehr, eine schon.
        assert!(!list.add(Item::parse("=X/Y").unwrap()));
        assert!(list.add(Item::parse("=S0/X").unwrap()));
        assert_eq!(list.listed().len(), MAX_ITEMS);
    }

    #[test]
    fn depot_rows_the_tws_does_not_know_are_hidden() {
        let mut list = Watchlist::parse("SPY\n");
        list.set_depot(&[target("XYZ"), target("ABC")]);
        let d = GroupId::Depot;
        let unknown = QuoteRow {
            status: QuoteStatus::Failed(kw_ib::quotes::UNKNOWN),
            unknown: true,
            ..quote("XYZ", None, None, 0.01)
        };
        // Nur so genannt (mehrdeutig): bleibt.
        let ambiguous = QuoteRow {
            unknown: false,
            ..unknown.clone()
        };
        list.set_quotes(vec![ambiguous]);
        assert_eq!(list.slots()[1], Slot::Item(d, 0));
        let no_permission = QuoteRow {
            status: QuoteStatus::Failed("kein Abo"),
            ..quote("ABC", None, None, 0.01)
        };
        list.set_quotes(vec![unknown.clone(), no_permission]);
        assert_eq!(list.slots()[..2], [Slot::Header(d), Slot::Item(d, 1)]);
        let SidebarEntry::Header(h) = &list.entries(None)[0] else {
            panic!("Überschrift zuerst")
        };
        assert_eq!(h.count, 1);
        assert_eq!(list.fill(None, &[], 5), [item("ABC"), item("SPY")]);
        // Der Kurs-Thread behält das Symbol.
        assert!(list.listed().iter().any(|l| l.key == "XYZ"));
        // Kennt die TWS keine Position des Depots, fehlt die Gruppe.
        list.set_depot(&[target("XYZ")]);
        list.set_quotes(vec![unknown]);
        assert_eq!(list.slots()[0], Slot::Header(GroupId::User(0)));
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
            list.items().into_iter().map(Item::key).collect::<Vec<_>>(),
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
    fn new_cells_take_the_next_symbols_not_yet_shown() {
        let list = Watchlist::standard();
        let (spy, rty, vx) = (item("SPY"), item("RTY"), item("VX"));
        // Nach SPY: RTY, VX, dann von vorn; SPY ist schon im Fenster.
        assert_eq!(
            list.fill(Some(&spy), std::slice::from_ref(&spy), 5),
            vec![rty.clone(), vx.clone()]
        );
        assert_eq!(
            list.fill(Some(&vx), std::slice::from_ref(&vx), 1),
            vec![spy.clone()]
        );
        assert_eq!(
            list.fill(Some(&rty), &[rty.clone(), spy.clone()], 3),
            vec![vx.clone()]
        );
        // Chart nicht in der Liste: ab dem ersten.
        assert_eq!(list.fill(Some(&item("QQQ")), &[], 2), vec![spy, rty]);
        assert!(Watchlist::default().fill(None, &[], 3).is_empty());
        assert!(list.fill(None, &[], 0).is_empty());
    }

    #[test]
    fn saved_prices_are_for_display_only_including_formulas_and_market_view() {
        let mut list = Watchlist::parse("AAA\nBBB\n=AAA/BBB\nCCC\n");
        let saved = |key: &str, last, close| QuoteRow {
            status: QuoteStatus::Saved,
            stale: true,
            ..quote(key, last, close, 0.01)
        };
        list.set_quotes(vec![
            saved("AAA", Some(21.0), None),
            saved("BBB", None, Some(10.0)),
            QuoteRow {
                status: QuoteStatus::Offline,
                stale: true,
                ..quote("CCC", None, None, 0.01)
            },
        ]);
        let rows = row_list(&list, None);
        assert!(
            rows.iter()
                .all(|r| r.stale && r.direction == Direction::Flat)
        );
        assert_eq!((&*rows[0].price, &*rows[0].change), ("21.00", "gesp."));
        assert_eq!((&*rows[1].price, &*rows[1].change), ("10.00", "Schluss"));
        assert_eq!(rows[2].price.parse::<f64>().unwrap(), 2.1);
        assert_eq!(rows[2].change, "gesp.");
        assert_eq!(rows[3].price, "kein Kurs");
        assert_eq!(
            list.offline_price(&item("AAA"), None).as_deref(),
            Some("Letzter Kurs 21.00")
        );
        assert_eq!(
            list.offline_price(&item("BBB"), None).as_deref(),
            Some("Letzter Schlusskurs 10.00")
        );
        assert_eq!(list.offline_price(&item("AAA@ARCA"), None), None);
        assert_eq!(list.offline_price(&item("AAA"), Some(42)), None);
        assert_eq!(list.offline_price(&item("CCC"), None), None);
        assert_eq!(list.alarm_quote("AAA", false).price, None);
        let row = list.market_row(Slot::Item(GroupId::User(0), 0)).unwrap();
        assert_eq!(row.label.price, "21.00");
        assert!(row.price.is_none() && row.day.is_none());
        list.set_quotes(vec![quote("AAA", Some(22.0), Some(20.0), 0.01)]);
        let rows = row_list(&list, None);
        assert_eq!((&*rows[0].price, &*rows[0].change), ("22.00", "+10.00%"));
        assert!(!rows[0].stale);
        assert_eq!(list.alarm_quote("AAA", false).price, Some(22.0));
        assert_eq!(list.offline_price(&item("AAA"), None), None);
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
                name: None,
                unknown: false,
                premarket: false,
                last_ticks: Vec::new(),
                con_id: None,
                generation: 0,
            },
        ]);
        let rows = row_list(&list, Some(&item("RTY")));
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
        // Anleihe-Futures in Zweiunddreißigsteln (Tick 1/64).
        let mut list = Watchlist::parse("ZN\n");
        list.set_quotes(vec![quote("ZN", Some(112.515625), None, 1.0 / 64.0)]);
        assert_eq!(row_list(&list, None)[0].price, "112'16.5");
        // Ohne Stand: Punkte; nur Schluss: Kurs ohne Änderung; fällt: rot.
        let mut list = Watchlist::parse("QQQ\nIWM\nDIA\n");
        list.set_quotes(vec![
            quote("IWM", None, Some(220.5), 0.01),
            quote("DIA", Some(99.0), Some(100.0), 0.01),
        ]);
        let rows = row_list(&list, None);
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
        let r = &row_list(&list, None)[2];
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

    /// Nur die Zeilen der Symbole, ohne Überschriften.
    fn row_list(list: &Watchlist, current: Option<&Item>) -> Vec<SidebarRow> {
        list.entries(current)
            .into_iter()
            .filter_map(|e| match e {
                SidebarEntry::Row(r) => Some(r),
                SidebarEntry::Header(_) => None,
            })
            .collect()
    }

    fn target(symbol: &str) -> DepotTarget {
        DepotTarget {
            currency: None,
            key: DepotKey::Symbol(symbol.into()),
            label: symbol.into(),
            con_id: Some(4242),
        }
    }

    #[test]
    fn large_depot_keeps_first_match_and_all_quote_dependencies() {
        let mut list = Watchlist::parse(
            "[Depot] zu\n[Eigene] zu\nT1\nT1@ARCA\n=T2/XYZ\n[Mehr]\nT1\n=T2/XYZ\n",
        );
        let mut targets: Vec<_> = (0..100).map(|k| target(&format!("T{k}"))).collect();
        targets.insert(2, target("T0"));
        list.set_depot(&targets);
        let items = list.items();
        assert_eq!(items.len(), 102);
        assert!(std::ptr::eq(items[0], &list.depot()[0].item));
        for (k, item) in items[..100].iter().enumerate() {
            assert_eq!(item.key(), format!("T{k}"));
        }
        assert_eq!(items[100].key(), "T1@ARCA");
        assert_eq!(items[101].key(), "T2/XYZ");
        let subscriptions = list.listed();
        assert_eq!(subscriptions.len(), MAX_ITEMS);
        for (k, sub) in subscriptions.iter().enumerate() {
            assert_eq!(sub.key, format!("T{k}"));
            assert_eq!(sub.background, k != 1 && k != 2);
        }
        // Auch jenseits der Abogrenze und in zugeklappten Gruppen zählen
        // Kurse für die Leiste. Ein reines Alarmsymbol zählt nicht.
        for key in ["t99", "T1@ARCA", "xyz", "NURALARM"] {
            let row = quote(key, Some(99.), Some(100.), 0.01);
            assert_eq!(list.quotes_change_rows(&[row]), key != "NURALARM");
        }
    }

    #[test]
    #[ignore = "Laufzeitmessung mit künstlichen Depotdaten im Release-Build"]
    fn bench_depot_quote_updates() {
        use std::{hint::black_box, time::Instant};

        for n in [3, 50, 500, 2_000, 5_000, 10_000] {
            let targets: Vec<_> = (0..n).map(|k| target(&format!("T{k:05}"))).collect();
            let mut list = Watchlist::standard();
            list.set_depot(&targets);
            let mut rows: Vec<_> = list
                .listed()
                .iter()
                .map(|l| quote(&l.key, Some(99.), Some(100.), 0.01))
                .collect();
            assert_eq!(rows.len(), MAX_ITEMS.min(n + DEFAULT.len()));
            list.set_quotes(rows.clone());
            assert!(!list.quotes_change_rows(&rows));
            rows[0].quote.last = Some(101.);
            assert!(list.quotes_change_rows(&rows));

            let mut samples = [0; 11];
            let runs = if n <= MAX_ITEMS { 100 } else { 1 };
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..runs {
                    black_box(list.quotes_change_rows(black_box(&rows)));
                }
                *sample = start.elapsed().as_nanos() / runs;
            }
            samples.sort_unstable();
            println!(
                "{n} Positionen, {} Kurse, Median {} ns, p90 {} ns",
                rows.len(),
                samples[5],
                samples[9]
            );
        }
    }

    #[test]
    fn a_depot_symbol_with_a_dash_opens_by_number_not_as_a_formula() {
        // `ABC-A` (Aktienklasse) ist bei IB ein Symbol; als Formel wäre es
        // `ABC` minus `A` (Codex Formeln R1).
        let item = depot_item(&target("ABC-A")).unwrap();
        assert_eq!(item.symbol, "#4242");
        assert!(item.formula().is_none());
        assert_eq!(depot_item(&target("SPY")).unwrap().symbol, "SPY");
    }

    #[test]
    fn contracts_open_by_number_and_stay_in_the_depot() {
        let c = item("#123456789");
        assert!(c.is_contract());
        assert_eq!(c.spec(), InstrumentSpec::Contract(123456789));
        assert_eq!(c.wish(), entry::parse("#123456789").unwrap());
        let mut list = Watchlist::standard();
        assert!(!list.add(c.clone()), "nicht in eigene Gruppen");
        assert_eq!(group_name("123"), None);
        let target = DepotTarget {
            currency: None,
            key: DepotKey::Contract(123456789),
            label: "ZB".into(),
            con_id: Some(123456789),
        };
        assert!(list.set_depot(&[target]));
        assert_eq!(list.slot_of(&c), Some(1));
        list.set_quotes(vec![quote(
            "#123456789",
            Some(111.0),
            Some(110.0),
            0.015625,
        )]);
        let r = &row_list(&list, Some(&c))[0];
        assert_eq!(r.symbol, "ZB", "Symbol statt Nummer");
        assert_eq!((r.change.as_str(), r.direction), ("+0.91%", Direction::Up));
        assert!(r.current);
        // Kennt der Kurs-Thread den Kontrakt, steht sein Name mit Monat da.
        let mut named = quote("#123456789", Some(110.0), Some(110.0), 0.015625);
        named.name = Some("ZBH7".into());
        list.set_quotes(vec![named]);
        assert_eq!(row_list(&list, Some(&c))[0].symbol, "ZBH7");
        assert!(list.listed().iter().any(|l| l.key == "#123456789"
            && l.spec == InstrumentSpec::Contract(123456789)
            && l.background));
    }

    #[test]
    fn only_symbols_just_in_the_depot_run_in_the_background() {
        let mut list = Watchlist::standard();
        assert!(list.set_depot(&[target("XYZ"), target("SPY")]));
        let flags: Vec<(String, bool)> = list
            .listed()
            .into_iter()
            .map(|l| (l.key, l.background))
            .collect();
        assert!(flags.contains(&("XYZ".into(), true)), "{flags:?}");
        assert!(
            flags.contains(&("SPY".into(), false)),
            "auch in einer Gruppe"
        );
        // Ein Aktiensymbol bleibt beschriftet wie im Depot, auch mit Namen.
        let mut q = quote("XYZ", Some(10.0), Some(10.0), 0.01);
        q.name = Some("XYZ.OLD".into());
        list.set_quotes(vec![q]);
        assert_eq!(row_list(&list, None)[0].symbol, "XYZ");
    }

    #[test]
    fn depot_rows_show_the_daily_change_like_all_rows() {
        let mut list = Watchlist::parse("[A]\nSPY\n[B]\nQQQ\n");
        list.set_held(vec!["SPY".into()]);
        assert!(list.set_depot(&[target("XYZ"), target("SPY")]));
        assert!(
            !list.set_depot(&[target("XYZ"), target("SPY")]),
            "gleiche Symbole: Kurse brauchen keine neue Liste"
        );
        list.set_quotes(vec![
            quote("XYZ", Some(134.0), Some(140.0), 0.01),
            quote("SPY", Some(600.0), Some(590.0), 0.01),
        ]);
        let entries = list.entries(Some(&item("SPY")));
        let SidebarEntry::Header(h) = &entries[0] else {
            panic!("Depot zuerst: {entries:?}")
        };
        assert_eq!((h.title.as_str(), h.count, h.active), (DEPOT, 2, false));
        let SidebarEntry::Header(a) = &entries[3] else {
            panic!("{entries:?}")
        };
        assert_eq!(
            (a.title.as_str(), a.count, a.active),
            ("A", 1, true),
            "keine als aktiv markiert: die erste"
        );
        let SidebarEntry::Header(b) = &entries[5] else {
            panic!("{entries:?}")
        };
        assert!(!b.active);
        let r = row_list(&list, Some(&item("SPY")));
        assert_eq!(r[0].symbol, "XYZ");
        assert_eq!(
            (r[0].change.as_str(), r[0].direction),
            ("-4.29%", Direction::Down)
        );
        assert!(!r[0].held, "im Depot kein Punkt");
        assert_eq!(
            (r[1].change.as_str(), r[1].direction),
            ("+1.69%", Direction::Up)
        );
        assert!(r[1].current && !r[1].held);
        // In der eigenen Gruppe wie bisher, mit Punkt.
        assert_eq!(r[2].symbol, "SPY");
        assert!(r[2].held && r[2].current);
        // Verzögert wie überall.
        let mut q = quote("XYZ", Some(134.0), Some(140.0), 0.01);
        q.delayed = true;
        list.set_quotes(vec![q]);
        assert_eq!(row_list(&list, None)[0].change, "verz.");
        // Eine Option auf die Aktie ES: als Symbol träfe sie den Future,
        // also über die conId des Basiswerts; ohne sie keine Zeile.
        list.set_depot(&[target("ES")]);
        assert_eq!(list.depot()[0].item, item("#4242"));
        assert_eq!(list.depot()[0].label, "ES");
        let mut es = target("ES");
        es.con_id = None;
        list.set_depot(&[es]);
        assert!(list.depot().is_empty());
    }

    fn keys(items: &[Item]) -> Vec<String> {
        items.iter().map(Item::key).collect()
    }

    #[test]
    fn groups_round_trip_and_an_old_file_becomes_the_group_watchlist() {
        let old = Watchlist::parse("SPY\nVX\n");
        assert_eq!(old.groups().len(), 1);
        assert_eq!(old.groups()[0].name, TITLE);
        assert_eq!(keys(&old.groups()[0].items), ["SPY", "VX"]);
        let text =
            "# Kommentar\nQQQ\n[Index] zu\nSPY\nRTY\n[Ideen] aktiv\nSPY\nIWM\n[Depot] zu\nXYZ\n";
        let list = Watchlist::parse(text);
        let names: Vec<_> = list.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Watchlist", "Index", "Ideen"]);
        assert_eq!(keys(&list.groups()[2].items), ["SPY", "IWM"]);
        assert!(list.groups()[1].collapsed);
        assert_eq!(list.active(), 2);
        assert!(
            list.depot_collapsed(),
            "Depot nur eingeklappt, Symbole dort zählen nicht"
        );
        assert_eq!(
            list.items().into_iter().map(Item::key).collect::<Vec<_>>(),
            ["QQQ", "SPY", "RTY", "IWM"],
            "jedes Symbol einmal"
        );
        assert_eq!(list.listed().len(), 4);
        let back = Watchlist::parse(&list.to_text());
        assert_eq!(back.groups(), list.groups());
        assert_eq!(back.active(), 2);
        assert!(back.depot_collapsed());
        // Gleicher Name zweimal: eine Gruppe; ungültiger Name: Symbole fallen weg.
        // `[Depot]` am Anfang: Was darunter steht, gehört zu keiner Gruppe.
        let depot_first = Watchlist::parse("[Depot] zu\nSPY\n[A]\nQQQ\n");
        assert_eq!(depot_first.groups().len(), 1);
        assert_eq!(keys(&depot_first.groups()[0].items), ["QQQ"]);
        let twice = Watchlist::parse("[A]\nSPY\n[a]\nQQQ\n[!!]\nIWM\n");
        assert_eq!(twice.groups().len(), 1);
        assert_eq!(keys(&twice.groups()[0].items), ["SPY", "QQQ"]);
    }

    #[test]
    fn plus_adds_to_the_active_group_and_minus_removes_from_it() {
        let mut list = Watchlist::standard();
        assert!(list.select_group("ideen"));
        assert_eq!(list.groups()[1].name, "Ideen", "neu angelegt");
        assert_eq!(list.active(), 1);
        assert!(
            list.add(item("SPY")),
            "ein Symbol darf in mehreren Gruppen stehen"
        );
        assert!(!list.add(item("SPY")));
        assert!(list.add(item("IWM")));
        assert_eq!(list.items().len(), 4);
        // `-` entfernt aus der aktiven Gruppe zuerst.
        assert!(list.remove(&item("SPY")));
        assert_eq!(keys(&list.groups()[0].items), ["SPY", "RTY", "VX"]);
        // Steht es dort nicht, aus der ersten Gruppe mit dem Symbol.
        assert!(list.remove(&item("VX")));
        assert_eq!(keys(&list.groups()[0].items), ["SPY", "RTY"]);
        assert!(!list.remove(&item("QQQ")));
        // Die letzte leere Gruppe bleibt, eine andere verschwindet.
        assert!(list.remove(&item("IWM")));
        assert_eq!(list.groups().len(), 1);
        assert_eq!(list.active(), 0);
        assert!(list.select_group("Watchlist"));
        assert_eq!(
            list.groups().len(),
            1,
            "vorhandene Gruppe, Großschreibung egal"
        );
        for bad in ["", "Depot", "depot", "a/b", &"x".repeat(MAX_GROUP_NAME + 1)] {
            assert!(!list.select_group(bad), "{bad}");
        }
        for i in 1..MAX_GROUPS {
            assert!(list.select_group(&format!("G{i}")));
        }
        assert!(!list.select_group("Eine zu viel"));
    }

    #[test]
    fn quotes_stay_within_the_cap_with_the_depot_first() {
        let mut list = Watchlist::default();
        for i in 0..MAX_ITEMS {
            assert!(list.add(item(&format!("S{i}"))));
        }
        list.set_depot(&[target("XYZ")]);
        let listed = list.listed();
        assert_eq!(listed.len(), MAX_ITEMS);
        assert_eq!(listed[0].key, "XYZ");
    }

    #[test]
    fn the_cap_counts_distinct_symbols() {
        let mut list = Watchlist::default();
        for i in 0..MAX_ITEMS {
            assert!(list.add(item(&format!("S{i}"))));
        }
        assert!(list.select_group("Zwei"));
        assert!(list.add(item("S0")), "schon gezählt");
        assert!(!list.add(item("NEU")));
    }

    #[test]
    fn slots_put_the_depot_on_top_and_skip_collapsed_groups() {
        let mut list = Watchlist::parse("[A]\nSPY\nQQQ\n[B] zu\nIWM\n");
        let a = GroupId::User(0);
        let b = GroupId::User(1);
        assert_eq!(
            list.slots(),
            [
                Slot::Header(a),
                Slot::Item(a, 0),
                Slot::Item(a, 1),
                Slot::Header(b)
            ]
        );
        assert!(list.set_depot(&[target("XYZ"), target("SPY")]));
        assert!(
            !list.set_depot(&[target("XYZ"), target("SPY")]),
            "unverändert"
        );
        let d = GroupId::Depot;
        assert_eq!(
            list.slots()[..3],
            [Slot::Header(d), Slot::Item(d, 0), Slot::Item(d, 1)]
        );
        assert_eq!(list.item_at(Slot::Item(d, 1)), Some(&item("SPY")));
        assert_eq!(list.item_at(Slot::Header(d)), None);
        assert_eq!(list.slot_of(&item("SPY")), Some(2), "erste Zeile mit SPY");
        assert_eq!(list.slot_of(&item("IWM")), None, "eingeklappt");
        // ↓ überspringt Überschriften; SPY steht zweimal da, ↓ bleibt
        // nicht daran hängen.
        assert_eq!(list.step(Some(&item("XYZ")), true), Some(&item("SPY")));
        assert_eq!(list.step(Some(&item("SPY")), true), Some(&item("QQQ")));
        assert_eq!(list.step(Some(&item("QQQ")), false), Some(&item("SPY")));
        assert_eq!(list.step(None, false), Some(&item("QQQ")));
        list.toggle(d);
        assert!(list.depot_collapsed());
        assert_eq!(list.slots()[0], Slot::Header(d));
        assert_eq!(list.slots()[1], Slot::Header(a));
        list.toggle(b);
        assert_eq!(
            list.active(),
            1,
            "Klick auf eine eigene Gruppe macht sie aktiv"
        );
        assert_eq!(list.slots().len(), 6, "Depot zu, A mit 2, B mit 1");
        assert_eq!(list.items().len(), 4, "Depot zählt mit, ohne Doppelte");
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

    #[test]
    fn ib_premarket_wins_per_symbol_for_sidebar_market_and_alerts() {
        let mut list = Watchlist::parse("SPY\nQQQ\n");
        let mut ib = quote("SPY", Some(102.), Some(100.), 0.01);
        ib.con_id = Some(42);
        let weekend = |key: &str| WeekendQuote {
            key: key.into(),
            coin: "xyz:SP500".into(),
            price: 99.,
            change_percent: -1.,
            min_tick: 0.01,
            stale: false,
        };
        list.set_weekend_quotes(vec![weekend("SPY"), weekend("QQQ")]);
        list.set_quotes(vec![ib.clone()]);
        assert!(list.has_weekend_quote("SPY"));
        ib.premarket = true;
        assert!(list.quotes_change_rows(&[ib.clone()]));
        list.set_quotes(vec![ib.clone()]);
        // Ein neuer HL-Stand kommt nach dem IB-Stand an.
        list.set_weekend_quotes(vec![weekend("SPY"), weekend("QQQ")]);
        assert!(!list.has_weekend_quote("SPY"));
        assert!(list.has_weekend_quote("QQQ"));
        assert_eq!(list.premarket_price(42), Some(102.));
        assert_eq!(list.premarket_price(43), None);
        let spy = list.market_row(list.slots()[1]).unwrap();
        assert_eq!(spy.label.price, "102.00");
        assert_eq!(spy.label.change, "+2.00%");
        assert_eq!(spy.price, Some(102.));
        assert_eq!(spy.day, Some(2.));
        assert_eq!(list.alarm_quote("SPY", true).price, Some(102.));
        assert!(!list.alarm_quote("SPY", true).weekend);
        for bad in [
            QuoteRow {
                stale: true,
                ..ib.clone()
            },
            QuoteRow {
                delayed: true,
                ..ib.clone()
            },
            QuoteRow {
                status: QuoteStatus::Waiting,
                ..ib.clone()
            },
            QuoteRow {
                quote: Quote {
                    last: None,
                    close: Some(100.),
                },
                ..ib
            },
        ] {
            list.set_quotes(vec![bad]);
            assert_eq!(list.premarket_price(42), None);
            assert!(list.has_weekend_quote("SPY"));
            assert_eq!(list.alarm_quote("SPY", true).price, Some(99.));
            assert_eq!(
                list.market_row(list.slots()[1]).unwrap().label.price,
                "~99.00"
            );
        }
    }

    #[test]
    fn weekend_quotes_override_display_with_tilde_and_clear_cleanly() {
        let mut list = Watchlist::parse("ES\nSPY\n");
        list.set_quotes(vec![
            quote("ES", Some(6050.0), Some(6000.0), 0.25),
            quote("SPY", Some(605.0), Some(600.0), 0.01),
        ]);
        list.set_weekend_quotes(vec![WeekendQuote {
            key: "ES".into(),
            coin: "xyz:SP500".into(),
            price: 5989.5,
            change_percent: -1.0,
            min_tick: 0.25,
            stale: false,
        }]);
        let entries = list.entries(None);
        let SidebarEntry::Row(es) = &entries[1] else {
            panic!("ES-Zeile erwartet")
        };
        assert_eq!(es.price, "~5989.50");
        assert_eq!(es.change, "-1.00%");
        assert_eq!(es.direction, Direction::Down);
        assert!(!es.stale);
        // SPY ohne Wochenendkurs bleibt bei IB.
        let SidebarEntry::Row(spy) = &entries[2] else {
            panic!("SPY-Zeile erwartet")
        };
        assert_eq!(spy.price, "605.00");

        list.set_weekend_quotes(Vec::new());
        let SidebarEntry::Row(es_after) = &list.entries(None)[1] else {
            panic!("ES-Zeile erwartet")
        };
        assert_eq!(es_after.price, "6050.00");
    }
}
