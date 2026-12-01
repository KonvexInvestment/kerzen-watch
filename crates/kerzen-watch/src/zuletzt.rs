//! Der zuletzt gezeigte Live-Chart, damit `kerzen-watch` ohne Argumente
//! (Doppelklick) dort weitermacht.
//!
//! Gespeichert werden Symbol, Primärbörse, Kerzengröße und die Adresse der
//! TWS, als Textzeilen `schlüssel=wert` in `zuletzt.txt` im Ordner des
//! Benutzers: macOS `~/Library/Application Support/kerzen-watch/`, Windows
//! `%APPDATA%\kerzen-watch\`, sonst `$XDG_CONFIG_HOME/kerzen-watch/` bzw.
//! `~/.config/kerzen-watch/`. Die Datei liegt außerhalb des Repos; die
//! Adresse kann privat sein. Kontraktmonat und Client-ID werden nicht
//! gespeichert: Futures nehmen den vorderen Kontrakt, die ID ist je System
//! fest.

use std::path::{Path, PathBuf};

use kw_core::BarSize;

pub const FILE: &str = "zuletzt.txt";

/// Ohne gespeicherten Chart.
pub const DEFAULT_SYMBOL: &str = "SPY";
pub const DEFAULT_BAR_SIZE: BarSize = BarSize::M5;
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 7496;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zuletzt {
    pub symbol: String,
    pub exchange: Option<String>,
    pub bar_size: BarSize,
    pub host: String,
    pub port: u16,
}

impl Default for Zuletzt {
    fn default() -> Self {
        Zuletzt {
            symbol: DEFAULT_SYMBOL.into(),
            exchange: None,
            bar_size: DEFAULT_BAR_SIZE,
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
        }
    }
}

impl Zuletzt {
    pub fn to_text(&self) -> String {
        format!(
            "symbol={}\nexchange={}\nbarsize={}\nhost={}\nport={}\n",
            self.symbol,
            self.exchange.as_deref().unwrap_or(""),
            self.bar_size.as_str(),
            self.host,
            self.port
        )
    }

    /// Liest den Text; fehlende oder unlesbare Werte nehmen den Standard.
    pub fn parse(text: &str) -> Zuletzt {
        let mut z = Zuletzt::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "symbol" if !value.is_empty() => z.symbol = value.to_owned(),
                "exchange" => z.exchange = (!value.is_empty()).then(|| value.to_owned()),
                "barsize" => {
                    if let Ok(b) = value.parse() {
                        z.bar_size = b;
                    }
                }
                "host" if !value.is_empty() => z.host = value.to_owned(),
                "port" => {
                    if let Ok(p) = value.parse() {
                        z.port = p;
                    }
                }
                _ => {}
            }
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

    /// In den Ordner des Benutzers; ein Fehler kommt nur ins Log.
    pub fn save(&self) {
        let Some(d) = dir() else {
            log::warn!("Kein Ordner für den letzten Chart");
            return;
        };
        if let Err(e) = self.save_to(&d) {
            log::warn!("Letzter Chart nicht gespeichert: {e}");
        }
    }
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

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Zuletzt::load_from(dir.path()), Zuletzt::default());
        let z = Zuletzt {
            symbol: "VX".into(),
            exchange: Some("ARCA".into()),
            bar_size: BarSize::M15,
            host: "<Mac-IP>".into(),
            port: 7497,
        };
        let sub = dir.path().join("neu");
        z.save_to(&sub).unwrap();
        assert_eq!(Zuletzt::load_from(&sub), z);
        let partial = Zuletzt::parse("symbol=RTY\nbarsize=1x\nport=\nunbekannt=1\n");
        assert_eq!(partial.symbol, "RTY");
        assert_eq!(partial.bar_size, DEFAULT_BAR_SIZE);
        assert_eq!(partial.port, DEFAULT_PORT);
        assert_eq!(partial.exchange, None);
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
