//! Die zuletzt offenen Live-Charts, damit `kerzen-watch` ohne Argumente
//! (Doppelklick) dort weitermacht.
//!
//! Gespeichert werden die Adresse der TWS und je Fenster Symbol,
//! Primärbörse, Kerzengröße sowie Lage und Größe in logischen Punkten, als
//! Textzeilen in `zuletzt.txt` im Ordner des Benutzers: macOS
//! `~/Library/Application Support/kerzen-watch/`, Windows
//! `%APPDATA%\kerzen-watch\`, sonst `$XDG_CONFIG_HOME/kerzen-watch/` bzw.
//! `~/.config/kerzen-watch/`. Die Datei liegt außerhalb des Repos; die
//! Adresse kann privat sein. Kontraktmonat und Client-ID werden nicht
//! gespeichert: Futures nehmen den vorderen Kontrakt, die ID ist je System
//! fest.
//!
//! ```text
//! host=127.0.0.1
//! port=7496
//! fenster=VX 5m 40,60 1200x700
//! fenster=SPY@ARCA 15m ohne-liste
//! ```
//!
//! `ohne-liste`: Die Watchlist-Leiste des Fensters ist ausgeblendet.
//!
//! Raster (Paket 3): Hat ein Fenster mehrere Charts, folgen
//! `raster=SPALTENxZEILEN`, `aktiv=N` (Nummer der aktiven Zelle ab 0) und
//! je weitere Zelle `zelle=SYMBOL[@BÖRSE]:GRÖSSE` in Lesereihenfolge; die
//! erste Zelle ist der Chart vorn in der Zeile. `zelle=-` hält den Platz
//! einer Zelle, die sich nicht speichern ließ; die App füllt ihn auf.
//! `zeit=alle`: Eine Kerzengröße gilt für alle Zellen (Feld „alle“ in der
//! Leiste). Ältere Fassungen lesen die erste Zelle mit Lage und Größe und
//! übergehen den Rest.
//!
//! ```text
//! fenster=SPY 5m 40,60 1600x900 raster=2x2 aktiv=1 zelle=QQQ:5m zelle=RTY:5m zelle=VX:1h
//! ```
//!
//! Indikatoren (Paket „Volumen und Indikatoren“): `ind=N:LISTE` je Zelle
//! `N` (ab 0, die erste ist der Chart vorn), deren Auswahl vom Standard
//! (nur Volumen) abweicht, als Speicherwörter mit Komma
//! ([`kw_core::indicators::list_word`]), `-` für keine. Ohne Angabe gilt
//! der Standard; ältere Fassungen übergehen das Wort.
//!
//! ```text
//! fenster=SPY 5m raster=2x1 aktiv=0 zelle=QQQ:5m ind=0:vol,sma20,rsi14 ind=1:-
//! ```
//!
//! Darstellung (Charttypen): `typ=N:WORT` je Zelle `N`, deren Darstellung
//! nicht Kerzen ist, mit dem Speicherwort
//! ([`kw_core::ChartStyle::word`]: `balken`, `linie`, `flaeche`, `ha`).
//! Ohne Angabe gelten Kerzen; ältere Fassungen übergehen das Wort.
//!
//! ```text
//! fenster=SPY 5m raster=2x1 aktiv=0 zelle=QQQ:5m typ=1:ha
//! ```
//!
//! Durchgehende Futures: `fort=0,2` nennt die Zellen, die bei einer
//! Futures-Wurzel ohne Monat die fortlaufende Reihe über die Rolls zeigen
//! (Schalter „fortl.“). Ohne Angabe der Kontrakt; ältere Fassungen
//! übergehen das Wort.
//!
//! ```text
//! fenster=ES 5m raster=2x1 aktiv=0 zelle=NQ:5m fort=0,1
//! ```
//!
//! Die Datei aus „Alltag ohne Terminal“ (`symbol=`, `exchange=`,
//! `barsize=`) gilt weiter als ein Fenster.

use std::path::{Path, PathBuf};

use kw_core::BarSize;
use kw_core::ChartStyle;
use kw_core::Formula;
use kw_core::indicators::{self, Indicator};
use kw_core::raster::Grid;
use kw_ib::select::parse_con_id;

pub const FILE: &str = "zuletzt.txt";
/// Merkmal eines Fensters mit ausgeblendeter Watchlist.
const NO_LIST: &str = "ohne-liste";
/// Raster, aktive Zelle und weitere Zellen eines Fensters.
const RASTER: &str = "raster=";
const ACTIVE: &str = "aktiv=";
const CELL: &str = "zelle=";
/// Feld „alle“ an (Zeitraum).
const SAME_SIZE: &str = "zeit=alle";
/// Symbol-Sync im Raster an.
const SAME_SYMBOL: &str = "sym=alle";
/// Fadenkreuz-Sync im Raster aus (Standard ist an).
const NO_SYNC_CROSS: &str = "kreuz=aus";
/// Zellen mit logarithmischer Preisskala (`log=0,2`).
const LOG_PANES: &str = "log=";
/// Auswahl der Indikatoren einer Zelle.
const INDICATORS: &str = "ind=";
/// Darstellung einer Zelle.
const STYLE: &str = "typ=";
/// Zellen mit fortlaufender Futures-Reihe (`fort=0,2`).
const CONTINUOUS_PANES: &str = "fort=";
/// Platzhalter einer Zelle ohne speicherbaren Chart.
const NO_CELL: &str = "-";

/// Ohne gespeicherten Chart.
pub const DEFAULT_SYMBOL: &str = "SPY";
pub const DEFAULT_BAR_SIZE: BarSize = BarSize::M5;
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 7496;
/// Höchstens so viele Fenster kommen zurück.
pub const MAX_WINDOWS: usize = 16;

/// Was ein Fenster zeigt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartSpec {
    pub symbol: String,
    pub exchange: Option<String>,
    pub bar_size: BarSize,
}

impl Default for ChartSpec {
    fn default() -> Self {
        ChartSpec {
            symbol: DEFAULT_SYMBOL.into(),
            exchange: None,
            bar_size: DEFAULT_BAR_SIZE,
        }
    }
}

/// Lage und Größe der Innenfläche in logischen Punkten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Ein gespeichertes Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub chart: ChartSpec,
    pub frame: Option<Frame>,
    /// Watchlist-Leiste eingeblendet ([`crate::watchlist`]); gespeichert
    /// wird nur das Ausblenden (`ohne-liste`).
    pub list: bool,
    /// Raster des Fensters; ohne Angabe 1 × 1.
    pub grid: Grid,
    /// Nummer der aktiven Zelle.
    pub active: usize,
    /// Weitere Zellen nach der ersten (`chart`), in Lesereihenfolge;
    /// höchstens eine weniger als das Raster Zellen hat. `None` hält den
    /// Platz einer Zelle, die sich nicht speichern oder lesen ließ.
    pub cells: Vec<Option<ChartSpec>>,
    /// Eine Kerzengröße gilt für alle Zellen (`zeit=alle`).
    pub same_size: bool,
    /// Ein Symbol gilt für alle Zellen (`sym=alle`).
    pub sync_symbol: bool,
    /// Zeit-synchrones Fadenkreuz im Raster (Standard an; `kreuz=aus` für aus).
    pub sync_crosshair: bool,
    /// Indizes der Zellen mit logarithmischer Preisskala (`log=0,2`).
    pub log_panes: Vec<usize>,
    /// Auswahl der Indikatoren je Zelle (Nummer ab 0), nur wo sie vom
    /// Standard abweicht; aufsteigend nach Zelle.
    pub indicators: Vec<(usize, Vec<Indicator>)>,
    /// Darstellung je Zelle (Nummer ab 0), nur wo sie nicht Kerzen ist;
    /// aufsteigend nach Zelle.
    pub styles: Vec<(usize, ChartStyle)>,
    /// Indizes der Zellen mit fortlaufender Futures-Reihe (`fort=0,2`).
    pub continuous_panes: Vec<usize>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            chart: ChartSpec::default(),
            frame: None,
            list: true,
            grid: Grid::ONE,
            active: 0,
            cells: Vec::new(),
            same_size: false,
            sync_symbol: false,
            sync_crosshair: true,
            log_panes: Vec::new(),
            indicators: Vec::new(),
            styles: Vec::new(),
            continuous_panes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Zuletzt {
    pub host: String,
    pub port: u16,
    /// Nie leer.
    pub windows: Vec<Saved>,
}

impl Default for Zuletzt {
    fn default() -> Self {
        Zuletzt {
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            windows: vec![Saved::default()],
        }
    }
}

/// Symbol oder Börse, die sich speichern und wieder lesen lassen: nur
/// Buchstaben, Ziffern, Punkt und Bindestrich. Anderes (etwa ein Leerzeichen
/// von der Kommandozeile) wird nicht gespeichert, statt beim nächsten Start
/// die Zeile zu zerbrechen (Codex Mehrere Charts R1).
pub fn plain(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Ein Symbol wie `SPY` oder ein Kontrakt über seine Nummer wie `#756733`
/// (Gruppe „Depot“, Tickersuche).
fn plain_symbol(word: &str) -> bool {
    plain(word) || parse_con_id(word).is_some()
}

impl ChartSpec {
    fn is_plain(&self) -> bool {
        if self.exchange.is_none() && formula_word(&self.symbol).is_some() {
            return true;
        }
        plain_symbol(&self.symbol) && self.exchange.as_deref().is_none_or(plain)
    }
}

/// Kennzeichen einer Formel in [`ChartSpec::symbol`], `zuletzt.txt`,
/// `watchlist.txt` und `zeichnungen.json` (`=SPY/QQQ`, Funktion „Formeln“):
/// Ein Symbol beginnt nie damit, ein altes Wort wie `ABC-A` oder `ABC@X-Y`
/// bleibt so ein Symbol (Codex Formeln R1).
pub const FORMULA_MARK: char = '=';

/// Die Formel eines Worts mit Kennzeichen ([`FORMULA_MARK`]).
pub fn marked_formula(word: &str) -> Option<Formula> {
    Formula::parse(word.strip_prefix(FORMULA_MARK)?).ok()
}

/// Die Formel mit Kennzeichen in ihrer Normalform, wie `=SPY@ARCA/QQQ`.
pub fn formula_mark(formula: &Formula) -> String {
    format!("{FORMULA_MARK}{}", formula.text())
}

/// Eine Formel mit Kennzeichen in ihrer Normalform: ein Wort ohne
/// Leerzeichen und `:`, die Börsen in ihr.
fn formula_word(word: &str) -> Option<String> {
    let text = formula_mark(&marked_formula(word)?);
    (!text[1..].contains([' ', ':', '='])).then_some(text)
}

/// Symbol und Börse wie `SPY@ARCA`.
pub fn chart_word(c: &ChartSpec) -> String {
    match &c.exchange {
        Some(x) => format!("{}@{x}", c.symbol),
        None => c.symbol.clone(),
    }
}

fn parse_window(value: &str) -> Option<Saved> {
    let mut words = value.split_whitespace();
    let first = words.next()?;
    let formula = formula_word(first);
    let (symbol, exchange) = match first.split_once('@') {
        _ if formula.is_some() => (first, None),
        Some((s, x)) => (s, Some(x)),
        None => (first, None),
    };
    if formula.is_none() && (!plain_symbol(symbol) || exchange.is_some_and(|x| !plain(x))) {
        return None;
    }
    let bar_size: BarSize = words.next()?.parse().ok()?;
    let (keyed, rest): (Vec<&str>, Vec<&str>) = words.partition(|w| w.contains('='));
    let list = !rest.contains(&NO_LIST);
    let mut words = rest.into_iter().filter(|w| *w != NO_LIST);
    let at = words.next().and_then(|w| {
        let (x, y) = w.split_once(',')?;
        Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?))
    });
    let size = words.next().and_then(|w| {
        let (width, height) = w.split_once('x')?;
        Some((width.parse::<f64>().ok()?, height.parse::<f64>().ok()?))
    });
    let frame = match (at, size) {
        (Some((x, y)), Some((width, height)))
            if [x, y, width, height].iter().all(|v| v.is_finite())
                && width > 0.0
                && height > 0.0 =>
        {
            Some(Frame {
                x,
                y,
                width,
                height,
            })
        }
        _ => None,
    };
    let grid = keyed
        .iter()
        .find_map(|w| w.strip_prefix(RASTER))
        .and_then(Grid::parse)
        .unwrap_or(Grid::ONE);
    // Eine unlesbare Zelle behält ihren Platz, damit `aktiv=` und die
    // folgenden Zellen stimmen (Codex Raster R1).
    let mut cells: Vec<Option<ChartSpec>> = keyed
        .iter()
        .filter_map(|w| w.strip_prefix(CELL))
        .map(parse_cell)
        .collect();
    cells.truncate(grid.count() - 1);
    let active = keyed
        .iter()
        .find_map(|w| w.strip_prefix(ACTIVE))
        .and_then(|a| a.parse::<usize>().ok())
        .filter(|a| *a < grid.count())
        .unwrap_or(0);
    let mut chosen: Vec<(usize, Vec<Indicator>)> = Vec::new();
    for w in keyed.iter().filter_map(|w| w.strip_prefix(INDICATORS)) {
        let Some((k, list)) = w.split_once(':') else {
            continue;
        };
        let Ok(k) = k.parse::<usize>() else {
            continue;
        };
        // Ohne ein lesbares Wort (außer `-`) gilt der Standard.
        let parsed = indicators::parse_list(list);
        if parsed.is_empty() && list.trim() != "-" {
            continue;
        }
        if k < grid.count() && !chosen.iter().any(|(c, _)| *c == k) {
            chosen.push((k, parsed));
        }
    }
    chosen.sort_by_key(|(k, _)| *k);
    let mut styles: Vec<(usize, ChartStyle)> = Vec::new();
    for w in keyed.iter().filter_map(|w| w.strip_prefix(STYLE)) {
        let Some((k, word)) = w.split_once(':') else {
            continue;
        };
        let (Ok(k), Some(style)) = (k.parse::<usize>(), ChartStyle::from_word(word)) else {
            continue;
        };
        if k < grid.count() && !styles.iter().any(|(c, _)| *c == k) {
            styles.push((k, style));
        }
    }
    styles.retain(|(_, s)| *s != ChartStyle::default());
    styles.sort_by_key(|(k, _)| *k);
    let log_panes = pane_list(&keyed, LOG_PANES, grid);
    let continuous_panes = pane_list(&keyed, CONTINUOUS_PANES, grid);
    Some(Saved {
        indicators: chosen,
        styles,
        list,
        chart: ChartSpec {
            symbol: formula.unwrap_or_else(|| symbol.to_ascii_uppercase()),
            exchange: exchange.map(str::to_ascii_uppercase),
            bar_size,
        },
        frame,
        grid,
        active,
        cells,
        same_size: grid != Grid::ONE && keyed.contains(&SAME_SIZE),
        sync_symbol: grid != Grid::ONE && keyed.contains(&SAME_SYMBOL),
        sync_crosshair: !(grid != Grid::ONE && keyed.contains(&NO_SYNC_CROSS)),
        log_panes,
        continuous_panes,
    })
}

/// Zellen aus Wörtern wie `log=0,2`: lesbare Nummern im Raster, aufsteigend
/// und ohne doppelte.
fn pane_list(keyed: &[&str], key: &str, grid: Grid) -> Vec<usize> {
    let mut panes: Vec<usize> = keyed
        .iter()
        .filter_map(|w| w.strip_prefix(key))
        .flat_map(|s| s.split(','))
        .filter_map(|p| p.parse::<usize>().ok())
        .filter(|&k| k < grid.count())
        .collect();
    panes.sort_unstable();
    panes.dedup();
    panes
}

/// Wort wie ` log=0,2` für die Zellen `panes` im Raster; leer ohne.
fn pane_word(key: &str, panes: &[usize], grid: Grid) -> String {
    let mut list: Vec<usize> = panes
        .iter()
        .copied()
        .filter(|&k| k < grid.count())
        .collect();
    list.sort_unstable();
    list.dedup();
    if list.is_empty() {
        return String::new();
    }
    let numbers: Vec<String> = list.iter().map(usize::to_string).collect();
    format!(" {key}{}", numbers.join(","))
}

/// Symbol und Kerzengröße wie `SPY@ARCA` und `5m`.
fn split_chart_word(word: &str) -> Option<(String, Option<String>)> {
    if let Some(text) = formula_word(word) {
        return Some((text, None));
    }
    let (symbol, exchange) = match word.split_once('@') {
        Some((s, x)) => (s, Some(x)),
        None => (word, None),
    };
    if !plain_symbol(symbol) || exchange.is_some_and(|x| !plain(x)) {
        return None;
    }
    Some((
        symbol.to_ascii_uppercase(),
        exchange.map(str::to_ascii_uppercase),
    ))
}

/// Eine weitere Zelle wie `SPY@ARCA:5m`.
fn parse_cell(word: &str) -> Option<ChartSpec> {
    let (chart, size) = word.rsplit_once(':')?;
    let (symbol, exchange) = split_chart_word(chart)?;
    Some(ChartSpec {
        symbol,
        exchange,
        bar_size: size.parse().ok()?,
    })
}

impl Zuletzt {
    pub fn to_text(&self) -> String {
        let mut text = format!("host={}\nport={}\n", self.host, self.port);
        for w in self.windows.iter().filter(|w| w.chart.is_plain()) {
            text.push_str(&format!(
                "fenster={} {}",
                chart_word(&w.chart),
                w.chart.bar_size.as_str()
            ));
            if let Some(f) = w.frame {
                text.push_str(&format!(
                    " {},{} {}x{}",
                    f.x.round(),
                    f.y.round(),
                    f.width.round(),
                    f.height.round()
                ));
            }
            if !w.list {
                text.push(' ');
                text.push_str(NO_LIST);
            }
            if w.grid != Grid::ONE {
                text.push_str(&format!(" {RASTER}{} {ACTIVE}{}", w.grid.word(), w.active));
                if w.same_size {
                    text.push(' ');
                    text.push_str(SAME_SIZE);
                }
                if w.sync_symbol {
                    text.push(' ');
                    text.push_str(SAME_SYMBOL);
                }
                if !w.sync_crosshair {
                    text.push(' ');
                    text.push_str(NO_SYNC_CROSS);
                }
                // Nicht speicherbare Zellen behalten ihren Platz; beim Lesen
                // füllt die App ihn auf.
                for c in &w.cells {
                    match c.as_ref().filter(|c| c.is_plain()) {
                        Some(c) => text.push_str(&format!(
                            " {CELL}{}:{}",
                            chart_word(c),
                            c.bar_size.as_str()
                        )),
                        None => text.push_str(&format!(" {CELL}{NO_CELL}")),
                    }
                }
            }
            text.push_str(&pane_word(LOG_PANES, &w.log_panes, w.grid));
            text.push_str(&pane_word(CONTINUOUS_PANES, &w.continuous_panes, w.grid));
            for (k, list) in &w.indicators {
                if *k < w.grid.count() && *list != indicators::default_list() {
                    text.push_str(&format!(" {INDICATORS}{k}:{}", indicators::list_word(list)));
                }
            }
            for (k, style) in &w.styles {
                if *k < w.grid.count() && *style != ChartStyle::default() {
                    text.push_str(&format!(" {STYLE}{k}:{}", style.word()));
                }
            }
            text.push('\n');
        }
        text
    }

    /// Liest den Text; fehlende oder unlesbare Werte nehmen den Standard.
    pub fn parse(text: &str) -> Zuletzt {
        let mut z = Zuletzt::default();
        let mut windows = Vec::new();
        // Format aus „Alltag ohne Terminal“: ein Fenster.
        let mut old = ChartSpec::default();
        let mut has_old = false;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "host" if !value.is_empty() => z.host = value.to_owned(),
                "port" => {
                    if let Ok(p) = value.parse() {
                        z.port = p;
                    }
                }
                "fenster" => {
                    if let Some(w) = parse_window(value)
                        && windows.len() < MAX_WINDOWS
                    {
                        windows.push(w);
                    }
                }
                "symbol" if !value.is_empty() => {
                    old.symbol = value.to_ascii_uppercase();
                    has_old = true;
                }
                "exchange" => old.exchange = (!value.is_empty()).then(|| value.to_owned()),
                "barsize" => {
                    if let Ok(b) = value.parse() {
                        old.bar_size = b;
                    }
                }
                _ => {}
            }
        }
        if windows.is_empty() && has_old && old.is_plain() {
            windows.push(Saved {
                chart: old,
                ..Saved::default()
            });
        }
        if !windows.is_empty() {
            z.windows = windows;
        }
        z
    }

    /// Aus `dir`; ohne Datei der Standard.
    pub fn load_from(dir: &Path) -> Zuletzt {
        std::fs::read_to_string(dir.join(FILE))
            .map_or_else(|_| Zuletzt::default(), |t| Zuletzt::parse(&t))
    }

    pub fn save_to(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        kw_ib::local::write_atomic(&dir.join(FILE), self.to_text().as_bytes())
    }

    /// Aus dem Ordner des Benutzers.
    pub fn load() -> Zuletzt {
        dir().map_or_else(Zuletzt::default, |d| Zuletzt::load_from(&d))
    }

    /// In den Ordner des Benutzers; ein Fehler kommt nur ins Log. Ohne
    /// speicherbares Fenster bleibt die Datei, wie sie ist.
    pub fn save(&self) {
        if !self.windows.iter().any(|w| w.chart.is_plain()) {
            return;
        }
        let Some(d) = dir() else {
            log::warn!("Kein Ordner für die letzten Charts");
            return;
        };
        if let Err(e) = self.save_to(&d) {
            log::warn!("Letzte Charts nicht gespeichert: {e}");
        }
    }
}

/// Ordner des Caches (Kontrakte und Kerzen, Funktion „Leistung“) im
/// Benutzerordner, nie im Repo.
pub fn cache_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("cache"))
}

/// Ordner von kerzen-watch im Benutzerverzeichnis.
pub fn dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library").join("Application Support")
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))?
    };
    Some(base.join("kerzen-watch"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(symbol: &str, exchange: Option<&str>, bar_size: BarSize) -> ChartSpec {
        ChartSpec {
            symbol: symbol.into(),
            exchange: exchange.map(Into::into),
            bar_size,
        }
    }

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Zuletzt::load_from(dir.path()), Zuletzt::default());
        let z = Zuletzt {
            host: "<Mac-IP>".into(),
            port: 7497,
            windows: vec![
                Saved {
                    list: true,
                    chart: chart("VX", None, BarSize::M15),
                    frame: Some(Frame {
                        x: -1200.0,
                        y: 40.0,
                        width: 900.0,
                        height: 600.0,
                    }),
                    ..Saved::default()
                },
                Saved {
                    list: false,
                    chart: chart("SPY", Some("ARCA"), BarSize::H1),
                    ..Saved::default()
                },
                Saved {
                    chart: chart("ES", None, BarSize::M5),
                    frame: Some(Frame {
                        x: 0.0,
                        y: 30.0,
                        width: 1600.0,
                        height: 900.0,
                    }),
                    grid: Grid::new(2, 2).unwrap(),
                    active: 3,
                    cells: vec![
                        Some(chart("#756733", None, BarSize::M5)),
                        Some(chart("SPY", Some("ARCA"), BarSize::M15)),
                        Some(chart("VX", None, BarSize::H1)),
                    ],
                    same_size: true,
                    ..Saved::default()
                },
            ],
        };
        assert!(z.to_text().contains("fenster=SPY@ARCA 1h ohne-liste\n"));
        assert!(z.to_text().contains(
            "fenster=ES 5m 0,30 1600x900 raster=2x2 aktiv=3 zeit=alle zelle=#756733:5m \
             zelle=SPY@ARCA:15m zelle=VX:1h\n"
        ));
        // „alle“ gilt nur mit Raster.
        let one = Zuletzt::parse("fenster=SPY 5m zeit=alle\n");
        assert!(!one.windows[0].same_size);
        let sub = dir.path().join("neu");
        z.save_to(&sub).unwrap();
        assert_eq!(Zuletzt::load_from(&sub), z);
        let partial = Zuletzt::parse("fenster=rty 1m\nfenster=XYZ 2m\nport=\nunbekannt=1\n");
        assert_eq!(partial.windows.len(), 1, "2m ist keine Kerzengröße");
        assert_eq!(partial.windows[0].chart, chart("RTY", None, BarSize::M1));
        assert_eq!(partial.port, DEFAULT_PORT);
        // Das Merkmal darf auch vor der Lage stehen.
        let w = &Zuletzt::parse("fenster=VX 5m ohne-liste 1,2 300x400\n").windows[0];
        assert!(!w.list);
        assert_eq!(w.frame.map(|f| (f.x, f.height)), Some((1.0, 400.0)));
    }

    #[test]
    fn the_file_of_one_chart_still_counts() {
        let z = Zuletzt::parse("symbol=RTY\nexchange=\nbarsize=1x\nhost=h\nport=7497\n");
        assert_eq!(z.windows.len(), 1);
        assert_eq!(z.windows[0].chart, chart("RTY", None, DEFAULT_BAR_SIZE));
        assert_eq!((z.host.as_str(), z.port), ("h", 7497));
    }

    #[test]
    fn broken_window_lines_are_skipped_or_lose_only_the_frame() {
        let z = Zuletzt::parse(
            "fenster=\nfenster=@ARCA 5m\nfenster=SPY@ 5m\nfenster=VX 5m 1,2 0x5\nfenster=VX 5m a,b\n",
        );
        assert_eq!(z.windows.len(), 2);
        assert!(z.windows.iter().all(|w| w.frame.is_none()));
        let many = "fenster=SPY 5m\n".repeat(40);
        assert_eq!(Zuletzt::parse(&many).windows.len(), MAX_WINDOWS);
    }

    #[test]
    fn only_plain_symbols_are_written_and_read() {
        let z = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![
                Saved {
                    chart: chart("BRK B", None, BarSize::M5),
                    ..Saved::default()
                },
                Saved {
                    chart: chart("BRK.B", Some("NYSE"), BarSize::M5),
                    grid: Grid::new(2, 1).unwrap(),
                    cells: vec![Some(chart("BRK A", None, BarSize::M5))],
                    ..Saved::default()
                },
            ],
        };
        let back = Zuletzt::parse(&z.to_text());
        assert_eq!(back.windows.len(), 1);
        assert_eq!(back.windows[0].chart.symbol, "BRK.B");
        assert_eq!(back.windows[0].cells, vec![None], "Zelle mit Leerzeichen");
        assert_eq!(back.windows[0].grid, Grid::new(2, 1).unwrap());
        // Alte Datei mit Leerzeichen im Symbol: Standard statt halber Zeile.
        let old = Zuletzt::parse("symbol=BRK B\nbarsize=5m\n");
        assert_eq!(old.windows[0].chart, ChartSpec::default());
    }

    #[test]
    fn raster_words_are_checked_and_old_readers_keep_the_first_cell() {
        // Zu viele Zellen, aktive Zelle außerhalb, kaputte Zelle.
        let w = &Zuletzt::parse(
            "fenster=SPY 5m 1,2 800x600 raster=2x1 aktiv=7 zelle=QQQ:5m zelle=RTY:2m zelle=VX:1h\n",
        )
        .windows[0];
        assert_eq!(w.grid, Grid::new(2, 1).unwrap());
        assert_eq!(w.active, 0);
        assert_eq!(w.cells, vec![Some(chart("QQQ", None, BarSize::M5))]);
        assert_eq!(w.frame.map(|f| f.width), Some(800.0));
        // Eine unlesbare Zelle hält ihren Platz.
        let w = &Zuletzt::parse("fenster=SPY 5m raster=3x1 aktiv=2 zelle=RTY:2m zelle=VX:1h\n")
            .windows[0];
        assert_eq!(w.active, 2);
        assert_eq!(w.cells, vec![None, Some(chart("VX", None, BarSize::H1))]);
        // Unbekanntes Raster: 1 × 1, ohne weitere Zellen.
        let w = &Zuletzt::parse("fenster=SPY 5m raster=5x5 zelle=QQQ:5m ohne-liste\n").windows[0];
        assert_eq!((w.grid, w.cells.len(), w.list), (Grid::ONE, 0, false));
        // Ältere Fassungen nehmen die ersten zwei Wörter ohne `ohne-liste`
        // als Lage und Größe: Die Wörter des Rasters stehen dahinter.
        let text = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![Saved {
                frame: Some(Frame {
                    x: 1.0,
                    y: 2.0,
                    width: 3.0,
                    height: 4.0,
                }),
                list: false,
                grid: Grid::new(1, 2).unwrap(),
                cells: vec![Some(chart("QQQ", None, BarSize::M5))],
                ..Saved::default()
            }],
        }
        .to_text();
        let line = text.lines().find(|l| l.starts_with("fenster=")).unwrap();
        let words: Vec<&str> = line.split_whitespace().skip(2).collect();
        assert_eq!(words[..2], ["1,2", "3x4"]);
    }

    #[test]
    fn the_folder_is_outside_the_repo() {
        let Some(d) = dir() else { return };
        assert!(d.ends_with("kerzen-watch"));
        let root = kw_ib::local::repo_root();
        if let Ok(root) = root {
            assert!(!d.starts_with(root), "{}", d.display());
        }
    }

    #[test]
    fn library_variants_survive_reopening_a_two_chart_grid() {
        use kw_core::Indicator::*;
        let line = "fenster=SPY 5m raster=2x1 aktiv=1 zelle=QQQ:15m \
                    ind=0:sma50,sma200,st12-2.5,kc25-10-1.6 ind=1:adx9,stochrsi10-14-2-3,adl,wr16";
        let z = Zuletzt::parse(line);
        assert_eq!(
            z.windows[0].indicators,
            [
                (
                    0,
                    vec![Sma(50), Sma(200), Supertrend(12, 25), Keltner(25, 10, 16)]
                ),
                (
                    1,
                    vec![Adx(9), StochRsi(10, 14, 2, 3), AdLine, WilliamsR(16)]
                ),
            ]
        );
        assert_eq!(Zuletzt::parse(&z.to_text()).windows, z.windows);
    }

    #[test]
    fn indicators_are_kept_per_cell_and_only_when_not_the_default() {
        use kw_core::Indicator;
        let line = "fenster=SPY 5m raster=2x1 aktiv=0 zelle=QQQ:5m \
                    ind=0:vol,sma50,rsi14 ind=1:- ind=7:sma20 ind=1:ema9 ind=x:vol ind=0\n";
        let w = &Zuletzt::parse(line).windows[0];
        assert_eq!(
            w.indicators,
            vec![
                (
                    0,
                    vec![Indicator::Volume, Indicator::Sma(50), Indicator::Rsi(14)]
                ),
                (1, Vec::new()),
            ]
        );
        // Zurück in den Text, dann gleich gelesen.
        let z = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![w.clone()],
        };
        assert_eq!(Zuletzt::parse(&z.to_text()).windows[0], *w);
        assert!(z.to_text().contains(" ind=0:vol,sma50,rsi14 ind=1:-"));
        // Der Standard (nur Volumen) und unlesbare Listen stehen nicht da.
        let mut plain = w.clone();
        plain.indicators = vec![(0, vec![Indicator::Volume])];
        let z = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![plain],
        };
        assert!(!z.to_text().contains("ind="));
        let w = &Zuletzt::parse("fenster=SPY 5m ind=0:quatsch\n").windows[0];
        assert!(w.indicators.is_empty());
        // Ein Chart ohne Raster behält seine Auswahl.
        let w = &Zuletzt::parse("fenster=SPY 5m ind=0:bb20-2.5\n").windows[0];
        assert_eq!(w.indicators, vec![(0, vec![Indicator::Bollinger(20, 25)])]);
    }

    #[test]
    fn chart_styles_are_kept_per_cell_and_only_when_not_candles() {
        let line = "fenster=SPY 5m raster=2x2 aktiv=0 zelle=QQQ:5m zelle=IWM:5m zelle=DIA:5m \
                    typ=1:ha typ=3:FLAECHE typ=1:linie typ=0:kerzen typ=2:quatsch typ=9:linie typ=x:ha\n";
        let w = &Zuletzt::parse(line).windows[0];
        // Die erste Angabe je Zelle gilt; Kerzen, unbekannte Wörter und
        // Zellen außerhalb des Rasters fallen weg.
        assert_eq!(
            w.styles,
            vec![(1, ChartStyle::HeikinAshi), (3, ChartStyle::Area)]
        );
        let z = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![w.clone()],
        };
        let text = z.to_text();
        assert!(text.contains(" typ=1:ha typ=3:flaeche"), "{text}");
        assert_eq!(Zuletzt::parse(&text).windows[0], *w);
        // Kerzen stehen nicht in der Datei; ein Chart ohne Raster behält
        // seine Darstellung.
        let mut plain = Saved {
            styles: vec![(0, ChartStyle::Candles)],
            ..Saved::default()
        };
        let text = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![plain.clone()],
        }
        .to_text();
        assert!(!text.contains("typ="));
        plain.styles = vec![(0, ChartStyle::Bars)];
        let text = Zuletzt {
            host: "h".into(),
            port: 1,
            windows: vec![plain.clone()],
        }
        .to_text();
        assert!(text.contains(" typ=0:balken"));
        assert_eq!(Zuletzt::parse(&text).windows[0].styles, plain.styles);
    }

    #[test]
    fn grid_sync_and_log_panes_round_trip() {
        let z = Zuletzt {
            host: "h".into(),
            port: 7496,
            windows: vec![Saved {
                chart: chart("SPY", None, BarSize::M5),
                grid: Grid::new(2, 2).unwrap(),
                active: 1,
                cells: vec![
                    Some(chart("QQQ", None, BarSize::M15)),
                    Some(chart("IWM", None, BarSize::H1)),
                    Some(chart("DIA", None, BarSize::D1)),
                ],
                same_size: false,
                sync_symbol: true,
                sync_crosshair: false,
                log_panes: vec![0, 2],
                ..Saved::default()
            }],
        };
        let text = z.to_text();
        assert!(text.contains(" sym=alle "));
        assert!(text.contains(" kreuz=aus "));
        assert!(text.contains(" log=0,2"));
        assert_eq!(Zuletzt::parse(&text), z);
        // Ohne Raster gelten sym=alle / kreuz=aus nicht; Log bleibt für Zelle 0.
        let single = &Zuletzt::parse("fenster=SPY 5m sym=alle kreuz=aus log=0,5,x\n").windows[0];
        assert!(!single.sync_symbol);
        assert!(single.sync_crosshair);
        assert_eq!(single.log_panes, vec![0]);
    }

    #[test]
    fn formulas_are_kept_as_one_word_with_their_exchanges() {
        let z = Zuletzt {
            host: "h".into(),
            port: 7496,
            windows: vec![Saved {
                chart: chart("=SPY@ARCA/QQQ", None, BarSize::M5),
                grid: Grid::new(2, 1).unwrap(),
                cells: vec![Some(chart("=(AAPL+MSFT)/2", None, BarSize::H1))],
                ..Saved::default()
            }],
        };
        let text = z.to_text();
        assert!(text.contains("fenster==SPY@ARCA/QQQ 5m "), "{text}");
        assert!(text.contains(" zelle==(AAPL+MSFT)/2:1h"), "{text}");
        assert_eq!(Zuletzt::parse(&text), z);
        // Von Hand geschrieben: in Normalform gelesen.
        let typed = Zuletzt::parse("fenster==spy@arca/qqq 5m raster=2x1 zelle==es-nq:1h\n");
        assert_eq!(typed.windows[0].chart.symbol, "=SPY@ARCA/QQQ");
        assert_eq!(typed.windows[0].chart.exchange, None);
        assert_eq!(
            typed.windows[0].cells,
            vec![Some(chart("=ES-NQ", None, BarSize::H1))]
        );
        // Ohne Kennzeichen ist ein Wort keine Formel: Alte Zeilen wie
        // `ABC-A` und `ABC@X-Y` bleiben Symbole (Codex Formeln R1).
        let old = Zuletzt::parse("fenster=ABC-A 5m raster=2x1 zelle=ABC@X-Y:1h\n");
        assert_eq!(old.windows[0].chart, chart("ABC-A", None, BarSize::M5));
        assert_eq!(
            old.windows[0].cells,
            vec![Some(chart("ABC", Some("X-Y"), BarSize::H1))]
        );
        assert_eq!(marked_formula("ABC-A"), None);
        // Eine kaputte Formel ist kein Fenster: Es gilt der Standard.
        let broken = Zuletzt::parse("fenster==SPY/ 5m\n");
        assert_eq!(broken.windows.len(), 1);
        assert_eq!(broken.windows[0].chart, ChartSpec::default());
    }

    #[test]
    fn continuous_futures_are_kept_per_cell() {
        let z = Zuletzt {
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            windows: vec![Saved {
                chart: chart("ES", None, BarSize::M5),
                grid: Grid::new(2, 1).unwrap(),
                cells: vec![Some(chart("NQ", None, BarSize::H1))],
                log_panes: vec![1],
                continuous_panes: vec![0, 1],
                ..Saved::default()
            }],
        };
        let text = z.to_text();
        assert!(text.contains(" log=1 fort=0,1\n"), "{text}");
        assert_eq!(Zuletzt::parse(&text), z);
        // Ohne Zellen keine Angabe; Unlesbares und Zellen außerhalb des
        // Rasters fallen weg, doppelte zählen einmal.
        let plain = Saved {
            continuous_panes: Vec::new(),
            ..z.windows[0].clone()
        };
        let text = Zuletzt {
            windows: vec![plain],
            ..z.clone()
        }
        .to_text();
        assert!(!text.contains("fort="), "{text}");
        let single = &Zuletzt::parse("fenster=ES 5m fort=1,x,0,0\n").windows[0];
        assert_eq!(single.continuous_panes, vec![0]);
        // Ältere Fassungen ohne das Wort: der Kontrakt.
        assert!(
            Zuletzt::parse("fenster=ES 5m\n").windows[0]
                .continuous_panes
                .is_empty()
        );
    }
}
