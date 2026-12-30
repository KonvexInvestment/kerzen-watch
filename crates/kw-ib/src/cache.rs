//! Ablage des Caches auf der Platte (Funktion „Leistung“): aufgelöste
//! Kontrakte und die Kerzen je Reihe, im Benutzerordner neben
//! `zuletzt.txt`, nie im Repo. Den Ordner gibt das Programm vor
//! ([`crate::hub::Hub::with_cache`]); mit `--record` gibt es keinen.
//!
//! - `kontrakte.json`: je Anfrage (Symbol, Börse, Kontraktmonat) das
//!   Instrument und bis wann es gilt ([`StoredInstrument`]).
//! - `kurse.json`: der letzte Kurs je Kontrakt der eigenen Watchlist,
//!   ausschließlich für die Anzeige ([`crate::quotes`]).
//! - `kerzen/<conId>-<Größe>-<rth|voll>.json`: Kerzen einer Reihe
//!   ([`kw_core::cache`]); ein fortlaufender Futures-Chart hat die Endung
//!   `-fort` ([`SeriesKey::continuous`]). Ihr Name in der Datei nennt dazu
//!   Grundlage und Kennung der Kette ([`DiskCache::load_series_as`]); passt
//!   er nicht zur Kette in `ketten.json`, gilt die Datei nicht.
//! - `ketten.json`: je Futures-Wurzel die Kette ihrer Kontrakte, auch
//!   abgelaufener, und die schon gerechneten Versätze an den Rolls
//!   ([`StoredChain`], [`crate::continuous`]).
//! - `jahresstart.json`: je Kontrakt die Jahreseröffnungen je Jahr, bei Futures mit
//!   der Grundlage ihrer Kette ([`StoredYearOpens`], [`crate::year_open`]).
//!
//! Geschrieben wird atomar ([`crate::local::write_atomic`]) und nur von
//! einem Thread zugleich. Eine kaputte oder fremde Datei zählt, als gäbe es
//! keinen Cache; sie steht im Log und wird beim nächsten Speichern ersetzt.
//! Das Log nennt nur Dateinamen, keine Benutzerpfade. Reihen, die
//! [`SERIES_MAX_AGE`] lang nicht gespeichert wurden (etwa abgelaufene
//! Futures), löscht das erste Speichern eines Programmlaufs.

use std::path::{Path, PathBuf};
use std::sync::{Once, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use kw_core::cache::CacheError;
use kw_core::{BarSize, CachedSeries, Instrument, YearOpen};
use serde::{Deserialize, Serialize};

use crate::continuous::RollOffset;
use crate::local::write_atomic;
use crate::select::InstrumentSpec;

/// Datei der Kontrakte.
pub const INSTRUMENTS_FILE: &str = "kontrakte.json";
/// Datei der Ketten fortlaufender Futures.
pub const CHAINS_FILE: &str = "ketten.json";
/// Datei der Jahreseröffnungen.
pub const YEAR_OPENS_FILE: &str = "jahresstart.json";
/// Ordner der Reihen.
pub const SERIES_DIR: &str = "kerzen";
/// So lange bleibt eine Reihe ohne neues Speichern liegen.
pub const SERIES_MAX_AGE: Duration = Duration::from_secs(60 * 24 * 60 * 60);

/// EARLY hat dieselbe conId und denselben useRTH-Wert wie SMART mit ETH.
/// Die beiden Sitzungen dürfen weder ein Abo noch eine Cache-Datei teilen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeriesHours {
    Regular,
    Full,
    Early,
}

/// Eine Reihe aus Kontrakt, Kerzengröße und Handelssitzung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SeriesKey {
    pub con_id: i64,
    pub bar_size: BarSize,
    pub hours: SeriesHours,
    /// Fortlaufender Futures-Chart ([`crate::continuous`]): `con_id` ist der
    /// aktuelle Kontrakt, davor liegen die zurückgerechneten Vormonate. Eine
    /// eigene Reihe neben der rohen desselben Kontrakts; rollt die App auf
    /// einen neuen Kontrakt, gilt ein neuer Schlüssel.
    pub continuous: bool,
}

impl SeriesKey {
    pub fn new(instrument: &Instrument, bar_size: BarSize, use_rth: bool) -> Self {
        let hours = if instrument.is_early() {
            SeriesHours::Early
        } else if use_rth {
            SeriesHours::Regular
        } else {
            SeriesHours::Full
        };
        Self {
            con_id: instrument.con_id,
            bar_size,
            hours,
            continuous: false,
        }
    }

    pub fn use_rth(&self) -> bool {
        self.hours == SeriesHours::Regular
    }

    /// Name der Datei ohne Endung, zugleich Schlüssel im Dateiinhalt.
    pub fn name(&self) -> String {
        format!(
            "{}-{}-{}{}",
            self.con_id,
            self.bar_size.as_str(),
            match self.hours {
                SeriesHours::Regular => "rth",
                SeriesHours::Full => "voll",
                SeriesHours::Early => "early",
            },
            if self.continuous { "-fort" } else { "" }
        )
    }
}

impl std::fmt::Display for SeriesKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name())
    }
}

/// Schlüssel einer Anfrage im Cache der Kontrakte.
pub fn spec_key(spec: &InstrumentSpec) -> String {
    match spec {
        InstrumentSpec::Stock { symbol, exchange } => {
            format!("STK:{symbol}:{}", exchange.as_deref().unwrap_or(""))
        }
        InstrumentSpec::Future(root) => format!("FUT:{root:?}"),
        InstrumentSpec::Index(root) => format!("IND:{}", root.symbol()),
        InstrumentSpec::Contract(con_id) => format!("CON:{con_id}"),
    }
}

/// Ein aufgelöstes Instrument mit seiner Gültigkeit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredInstrument {
    /// [`spec_key`] der Anfrage.
    pub spec: String,
    pub month: Option<String>,
    /// Gilt bis zu dieser Zeit (Unix-Sekunden).
    pub until: i64,
    pub instrument: Instrument,
}

impl StoredInstrument {
    /// `true` für die Anfrage `spec` ([`spec_key`]) mit `month`.
    pub fn is(&self, spec: &str, month: Option<&str>) -> bool {
        self.spec == spec && self.month.as_deref() == month
    }
}

#[derive(Serialize, Deserialize)]
struct InstrumentsFile {
    version: u32,
    instruments: Vec<StoredInstrument>,
}

const INSTRUMENTS_VERSION: u32 = 1;

/// Kette einer Futures-Wurzel auf der Platte. Abgelaufene Kontrakte ändern
/// sich nicht und bleiben, auch wenn IB sie nicht mehr meldet; ebenso die
/// Versätze an ihren Rolls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredChain {
    /// Symbol der Wurzel ([`crate::select::FutureRoot::symbol`]).
    pub root: String,
    pub contracts: Vec<Instrument>,
    #[serde(default)]
    pub offsets: Vec<RollOffset>,
    /// Kennung dieser Kette auf der Platte, neu, wenn sie ohne Datei
    /// entsteht. Die Dateien fortlaufender Reihen tragen sie mit: Geht die
    /// Kettendatei samt Versätzen verloren, gelten sie nicht mehr (Codex
    /// R3). Fehlt bei älteren Dateien.
    #[serde(default)]
    pub id: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct ChainsFile {
    version: u32,
    chains: Vec<StoredChain>,
}

/// Jahreseröffnungen eines Kontrakts ([`crate::year_open`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredYearOpens {
    pub con_id: i64,
    /// Bei Futures die Grundlage der Kette, auf der die Werte gerechnet sind
    /// ([`crate::year_open::basis_of`]); ändert sie sich, gelten sie nicht
    /// mehr. Leer bei allen anderen und bei der eigenen Eröffnung.
    #[serde(default)]
    pub basis: String,
    /// Gefundene Werte, aufsteigend nach Jahr.
    #[serde(default)]
    pub opens: Vec<YearOpen>,
    /// Vergangene Jahre ohne Wert: keine Tageskerze, keine Historie mehr
    /// oder die Kette reicht nicht bis zum Jahresbeginn.
    #[serde(default)]
    pub missing: Vec<i16>,
    /// Laufendes Jahr noch ohne Kerze: Jahr und wann zuletzt gefragt.
    #[serde(default)]
    pub pending: Option<(i16, i64)>,
    /// Eine Reihe des Kontrakts wurde als geändert verworfen (etwa nach
    /// einem Split): Jedes gemerkte Jahr wird nachgerechnet, das neueste
    /// zuerst, und abweichende Werte ersetzt.
    #[serde(default)]
    pub verify: bool,
    /// Beim Nachprüfen schon nachgerechnete Jahre.
    #[serde(default)]
    pub checked: Vec<i16>,
}

#[derive(Serialize, Deserialize)]
struct YearOpensFile {
    version: u32,
    opens: Vec<StoredYearOpens>,
}

const YEAR_OPENS_VERSION: u32 = 1;

/// 2: Abgelaufene Kontrakte ohne Zeitzone gehören jetzt in die Kette, und
/// Versätze rechnen dezimal ([`kw_core::decimal::add_decimal`]). Ketten der
/// Version 1 fehlen diese Kontrakte und tragen Versätze mit Rundungsresten;
/// sie werden verworfen, und mit ihrer Kennung ([`StoredChain::id`]) die
/// fortlaufenden Reihen auf ihrer Grundlage (Codex Abgelaufene R1).
const CHAINS_VERSION: u32 = 2;

/// Der Ordner des Caches.
#[derive(Debug)]
pub struct DiskCache {
    dir: PathBuf,
    /// Ein Schreiber zugleich: `write_atomic` nimmt je Prozess denselben
    /// Namen für die Nachbardatei. Leser teilen die Sperre, damit unter
    /// Windows kein Löschen oder Ersetzen auf eine Datei trifft, die das
    /// Programm gerade liest (Gemini Leistung R2).
    writing: RwLock<()>,
    pruned: Once,
}

impl DiskCache {
    pub fn new(dir: PathBuf) -> DiskCache {
        DiskCache {
            dir,
            writing: RwLock::new(()),
            pruned: Once::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn series_path(&self, key: &SeriesKey) -> PathBuf {
        self.dir
            .join(SERIES_DIR)
            .join(format!("{}.json", key.name()))
    }

    /// `false`, wenn das Schreiben scheiterte (steht im Log).
    fn write(&self, path: &Path, text: &str) -> bool {
        let _guard = self.writing.write().unwrap_or_else(PoisonError::into_inner);
        match write_atomic(path, text.as_bytes()) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("Cache nicht gespeichert ({}): {e}", file_name(path));
                false
            }
        }
    }

    /// Löscht Reihen, die vor `now - max_age` zuletzt gespeichert wurden;
    /// gibt ihre Zahl zurück.
    pub fn prune(&self, now: SystemTime, max_age: Duration) -> usize {
        // Erst sperren, dann lesen, und das Alter je Datei frisch abfragen:
        // Unter Windows trägt ein Verzeichniseintrag den Stand vom Lesen
        // des Ordners (Gemini Leistung R2).
        let _guard = self.writing.write().unwrap_or_else(PoisonError::into_inner);
        let Ok(entries) = std::fs::read_dir(self.dir.join(SERIES_DIR)) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let old = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if old && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        if removed > 0 {
            log::info!("Cache: {removed} alte Reihen gelöscht");
        }
        removed
    }

    /// Kerzen der Reihe; `None` ohne Datei oder bei kaputter Datei.
    pub fn load_series(&self, key: &SeriesKey) -> Option<CachedSeries> {
        self.load_series_as(key, &key.name())
    }

    /// Wie [`Self::load_series`], wenn die Datei den Namen `name` trägt;
    /// eine fortlaufende Reihe hängt die Grundlage ihrer Kette an
    /// ([`crate::continuous::Chain::basis_tag`]). Ein anderer Name zählt, als
    /// gäbe es keine Datei.
    pub fn load_series_as(&self, key: &SeriesKey, name: &str) -> Option<CachedSeries> {
        self.read_series(key, name, false)
    }

    /// Nur die Vorschau darf alte Dateien ohne Volumen lesen. Der
    /// Stream lädt diese Reihen weiterhin vollständig von IB.
    pub(crate) fn read_series(
        &self,
        key: &SeriesKey,
        name: &str,
        preview: bool,
    ) -> Option<CachedSeries> {
        let path = self.series_path(key);
        let text = self.read(&path)?;
        let result = match CachedSeries::from_json(&text, name, key.bar_size) {
            Err(CacheError::Version(1)) if preview => {
                CachedSeries::legacy_preview(&text, name, key.bar_size)
            }
            Err(CacheError::Version(1)) => return None,
            result => result,
        };
        match result {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("Cache {key} verworfen: {e}");
                None
            }
        }
    }

    /// `false`, wenn das Schreiben scheiterte.
    pub fn save_series(&self, key: &SeriesKey, series: &CachedSeries) -> bool {
        self.save_series_as(key, &key.name(), series)
    }

    /// Wie [`Self::save_series`] unter dem Namen `name`
    /// ([`Self::load_series_as`]).
    pub fn save_series_as(&self, key: &SeriesKey, name: &str, series: &CachedSeries) -> bool {
        self.pruned.call_once(|| {
            self.prune(SystemTime::now(), SERIES_MAX_AGE);
        });
        self.write(&self.series_path(key), &series.to_json(name))
    }

    pub fn remove_series(&self, key: &SeriesKey) {
        let path = self.series_path(key);
        let _guard = self.writing.write().unwrap_or_else(PoisonError::into_inner);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("Cache {key} nicht gelöscht: {e}"),
        }
    }

    /// Alle gespeicherten Kontrakte; leer ohne Datei oder bei kaputter Datei.
    pub fn load_instruments(&self) -> Vec<StoredInstrument> {
        let Some(text) = self.read(&self.dir.join(INSTRUMENTS_FILE)) else {
            return Vec::new();
        };
        match serde_json::from_str::<InstrumentsFile>(&text) {
            Ok(f) if f.version == INSTRUMENTS_VERSION => f.instruments,
            Ok(f) => {
                log::warn!("Kontrakte im Cache verworfen: Version {}", f.version);
                Vec::new()
            }
            Err(e) => {
                log::warn!("Kontrakte im Cache verworfen: {e}");
                Vec::new()
            }
        }
    }

    /// Liest unter der geteilten Sperre.
    fn read(&self, path: &Path) -> Option<String> {
        let _guard = self.writing.read().unwrap_or_else(PoisonError::into_inner);
        read_file(path)
    }

    /// Alle gespeicherten Ketten; leer ohne Datei oder bei kaputter Datei.
    pub fn load_chains(&self) -> Vec<StoredChain> {
        let Some(text) = self.read(&self.dir.join(CHAINS_FILE)) else {
            return Vec::new();
        };
        match serde_json::from_str::<ChainsFile>(&text) {
            Ok(f) if f.version == CHAINS_VERSION => f.chains,
            Ok(f) => {
                log::warn!("Ketten im Cache verworfen: Version {}", f.version);
                Vec::new()
            }
            Err(e) => {
                log::warn!("Ketten im Cache verworfen: {e}");
                Vec::new()
            }
        }
    }

    pub fn save_chains(&self, chains: &[StoredChain]) {
        let file = ChainsFile {
            version: CHAINS_VERSION,
            chains: chains.to_vec(),
        };
        match serde_json::to_string_pretty(&file) {
            Ok(text) => {
                self.write(&self.dir.join(CHAINS_FILE), &text);
            }
            Err(e) => log::warn!("Ketten nicht gespeichert: {e}"),
        }
    }

    /// Alle gespeicherten Jahreseröffnungen; leer ohne Datei oder bei
    /// kaputter Datei.
    pub fn load_year_opens(&self) -> Vec<StoredYearOpens> {
        let Some(text) = self.read(&self.dir.join(YEAR_OPENS_FILE)) else {
            return Vec::new();
        };
        match serde_json::from_str::<YearOpensFile>(&text) {
            Ok(f) if f.version == YEAR_OPENS_VERSION => f.opens,
            Ok(f) => {
                log::warn!("Jahreseröffnungen verworfen: Version {}", f.version);
                Vec::new()
            }
            Err(e) => {
                log::warn!("Jahreseröffnungen verworfen: {e}");
                Vec::new()
            }
        }
    }

    pub fn save_year_opens(&self, opens: &[StoredYearOpens]) {
        let file = YearOpensFile {
            version: YEAR_OPENS_VERSION,
            opens: opens.to_vec(),
        };
        match serde_json::to_string_pretty(&file) {
            Ok(text) => {
                self.write(&self.dir.join(YEAR_OPENS_FILE), &text);
            }
            Err(e) => log::warn!("Jahreseröffnungen nicht gespeichert: {e}"),
        }
    }

    pub fn save_instruments(&self, instruments: &[StoredInstrument]) {
        let file = InstrumentsFile {
            version: INSTRUMENTS_VERSION,
            instruments: instruments.to_vec(),
        };
        match serde_json::to_string_pretty(&file) {
            Ok(text) => {
                self.write(&self.dir.join(INSTRUMENTS_FILE), &text);
            }
            Err(e) => log::warn!("Kontrakte nicht gespeichert: {e}"),
        }
    }
}

/// Inhalt einer Datei; `None`, wenn sie fehlt oder nicht lesbar ist.
fn read_file(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            log::warn!("Cache nicht lesbar ({}): {e}", file_name(path));
            None
        }
    }
}

/// Nur der Dateiname für das Log, ohne Benutzerpfad.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kw_core::{Bar, InstrumentKind};

    pub(crate) fn instrument() -> Instrument {
        Instrument {
            con_id: 756_733,
            kind: InstrumentKind::Stock,
            symbol: "SPY".into(),
            local_symbol: "SPY".into(),
            exchange: "SMART".into(),
            primary_exchange: Some("ARCA".into()),
            trading_class: "SPY".into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    #[test]
    fn series_and_instruments_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().join("cache"));
        let key = SeriesKey {
            con_id: 756_733,
            bar_size: BarSize::M5,
            hours: SeriesHours::Regular,
            continuous: false,
        };
        assert_eq!(key.name(), "756733-5m-rth");
        let fort = SeriesKey {
            continuous: true,
            ..key
        };
        assert_eq!(fort.name(), "756733-5m-rth-fort");
        assert_eq!(cache.load_series(&key), None);
        let bars = vec![Bar {
            time: 1_800_000_000,
            open: 1.5,
            high: 2.0,
            low: 1.0,
            close: 1.25,
            volume: 0.0,
        }];
        let series = CachedSeries::new(BarSize::M5, bars, 0).unwrap();
        cache.save_series(&key, &series);
        assert_eq!(cache.load_series(&key), Some(series.clone()));
        // Eine Datei unter falschem Namen gilt nicht.
        let other = SeriesKey {
            hours: SeriesHours::Full,
            ..key
        };
        std::fs::copy(cache.series_path(&key), cache.series_path(&other)).unwrap();
        assert_eq!(cache.load_series(&other), None);
        cache.remove_series(&key);
        assert_eq!(cache.load_series(&key), None);
        cache.remove_series(&key);

        assert!(cache.load_instruments().is_empty());
        let stored = StoredInstrument {
            spec: spec_key(&InstrumentSpec::parse("SPY", None)),
            month: None,
            until: 1_800_000_000,
            instrument: instrument(),
        };
        cache.save_instruments(std::slice::from_ref(&stored));
        assert_eq!(cache.load_instruments(), vec![stored]);
        std::fs::write(dir.path().join("cache").join(INSTRUMENTS_FILE), "{").unwrap();
        assert!(cache.load_instruments().is_empty());
    }

    #[test]
    fn chains_of_an_older_version_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().to_path_buf());
        let chains = vec![StoredChain {
            root: "ES".into(),
            contracts: vec![instrument()],
            offsets: Vec::new(),
            id: Some(7),
        }];
        cache.save_chains(&chains);
        assert_eq!(cache.load_chains(), chains);
        let old = format!(
            "{{\"version\":1,\"chains\":{}}}",
            serde_json::to_string(&chains).unwrap()
        );
        std::fs::write(dir.path().join(CHAINS_FILE), old).unwrap();
        assert!(cache.load_chains().is_empty());
    }

    #[test]
    fn year_opens_round_trip_and_a_broken_file_counts_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().to_path_buf());
        assert!(cache.load_year_opens().is_empty());
        let opens = vec![StoredYearOpens {
            con_id: 7,
            basis: "7:-".into(),
            opens: vec![YearOpen {
                year: 2026,
                time: 1_767_330_000,
                open: 6012.25,
            }],
            missing: vec![2023],
            pending: Some((2027, 1_798_761_600)),
            verify: true,
            checked: vec![2026],
        }];
        cache.save_year_opens(&opens);
        assert_eq!(cache.load_year_opens(), opens);
        std::fs::write(dir.path().join(YEAR_OPENS_FILE), "{").unwrap();
        assert!(cache.load_year_opens().is_empty());
    }

    #[test]
    fn old_series_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().to_path_buf());
        assert_eq!(cache.prune(SystemTime::now(), SERIES_MAX_AGE), 0);
        let key = SeriesKey {
            con_id: 1,
            bar_size: BarSize::M1,
            hours: SeriesHours::Full,
            continuous: false,
        };
        let bars = vec![Bar {
            time: 1_800_000_000,
            open: 1.5,
            high: 2.0,
            low: 1.0,
            close: 1.25,
            volume: 0.0,
        }];
        cache.save_series(&key, &CachedSeries::new(BarSize::M1, bars, 0).unwrap());
        std::fs::write(dir.path().join(SERIES_DIR).join("notiz.txt"), "x").unwrap();
        let now = SystemTime::now();
        assert_eq!(cache.prune(now, SERIES_MAX_AGE), 0, "frisch");
        let later = now + SERIES_MAX_AGE + Duration::from_secs(60);
        assert_eq!(cache.prune(later, SERIES_MAX_AGE), 1);
        assert_eq!(cache.load_series(&key), None);
        assert!(dir.path().join(SERIES_DIR).join("notiz.txt").exists());
    }

    #[test]
    fn spec_keys_tell_requests_apart() {
        assert_eq!(spec_key(&InstrumentSpec::parse("SPY", None)), "STK:SPY:");
        assert_eq!(
            spec_key(&InstrumentSpec::parse("SPY", Some("ARCA"))),
            "STK:SPY:ARCA"
        );
        assert_eq!(spec_key(&InstrumentSpec::parse("VX", None)), "FUT:Vx");
        assert_eq!(spec_key(&InstrumentSpec::parse("#42", None)), "CON:42");
    }
}
