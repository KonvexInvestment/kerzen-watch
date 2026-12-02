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
//! Die Datei aus „Alltag ohne Terminal“ (`symbol=`, `exchange=`,
//! `barsize=`) gilt weiter als ein Fenster.

use std::path::{Path, PathBuf};

use kw_core::BarSize;
use kw_ib::select::parse_con_id;

pub const FILE: &str = "zuletzt.txt";
/// Merkmal eines Fensters mit ausgeblendeter Watchlist.
const NO_LIST: &str = "ohne-liste";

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
            windows: vec![Saved {
                list: true,
                chart: ChartSpec::default(),
                frame: None,
            }],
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
        plain_symbol(&self.symbol) && self.exchange.as_deref().is_none_or(plain)
    }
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
    let (symbol, exchange) = match first.split_once('@') {
        Some((s, x)) => (s, Some(x)),
        None => (first, None),
    };
    if !plain_symbol(symbol) || exchange.is_some_and(|x| !plain(x)) {
        return None;
    }
    let bar_size: BarSize = words.next()?.parse().ok()?;
    let rest: Vec<&str> = words.collect();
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
    Some(Saved {
        list,
        chart: ChartSpec {
            symbol: symbol.to_ascii_uppercase(),
            exchange: exchange.map(str::to_ascii_uppercase),
            bar_size,
        },
        frame,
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
                list: true,
                chart: old,
                frame: None,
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
                },
                Saved {
                    list: false,
                    chart: chart("SPY", Some("ARCA"), BarSize::H1),
                    frame: None,
                },
            ],
        };
        assert!(z.to_text().contains("fenster=SPY@ARCA 1h ohne-liste\n"));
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
                    list: true,
                    chart: chart("BRK B", None, BarSize::M5),
                    frame: None,
                },
                Saved {
                    list: true,
                    chart: chart("BRK.B", Some("NYSE"), BarSize::M5),
                    frame: None,
                },
            ],
        };
        let back = Zuletzt::parse(&z.to_text());
        assert_eq!(back.windows.len(), 1);
        assert_eq!(back.windows[0].chart.symbol, "BRK.B");
        // Alte Datei mit Leerzeichen im Symbol: Standard statt halber Zeile.
        let old = Zuletzt::parse("symbol=BRK B\nbarsize=5m\n");
        assert_eq!(old.windows[0].chart, ChartSpec::default());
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
}
