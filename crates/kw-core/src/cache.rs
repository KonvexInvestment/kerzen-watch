//! Kerzen-Cache einer Reihe (Funktion „Leistung“), rein.
//!
//! Eine Reihe ist ein Kontrakt (conId) in einer Kerzengröße mit oder ohne
//! reguläre Handelszeit. Ihre Kerzen bleiben zwischen zwei Abfragen im
//! Speicher und auf der Platte (Crate `kw-ib`); beim nächsten Start oder
//! Wechsel zeigt das Fenster sie sofort, und die TWS liefert nur noch die
//! Lücke seit dem Ende des Caches ([`plan`]).
//!
//! - **Bestätigt** ([`CachedSeries::verified`]): Kerzen aus einem Snapshot
//!   (Historie), außer seiner letzten, die da noch lief. Kerzen aus
//!   Live-Updates sind es nicht: Die TWS schickt Updates etwa alle 5 s, die
//!   letzten Sekunden einer Kerze fehlen dort oft. Sie werden bei der
//!   nächsten Abfrage immer neu geholt.
//! - **Nachladen:** von [`CHECK_BARS`] bestätigten Kerzen vor den letzten
//!   [`SETTLE_BARS`] bestätigten an ([`Fetch::Delta`], Anker) bis jetzt,
//!   mit einer Kerze und einer Minute Vorlauf, damit die Ankerkerze ganz
//!   in der Antwort steht. Bei 1m-Kerzen in Sekunden, solange die Lücke
//!   unter einem Tag liegt (die volle Abfrage sind dort zwei Tage), bei
//!   1W in Wochen, sonst in Tagen; reicht das an die volle Dauer
//!   ([`full_days`]), wird voll geladen.
//! - **Prüfen** ([`merge`]): Die bestätigten Kerzen ab dem Anker, ohne die
//!   letzten [`SETTLE_BARS`] (die TWS kann eben geschlossene Kerzen noch
//!   nachtragen), müssen in der Antwort unverändert stehen. Weicht eine ab
//!   oder fehlt sie, etwa nach einem Aktiensplit, gilt der Cache der Reihe
//!   nicht mehr ([`Mismatch`]); der Aufrufer lädt voll.
//! - **Zusammenführen:** [`LiveSeries::snapshot`] mit dem Cache als Basis
//!   und dem Zeitraum ab dem Anker; Antwortkerzen vor dem Anker fallen weg,
//!   die erste kann bei einer Dauer in Sekunden angeschnitten sein.
//! - **Grenze:** höchstens [`MAX_CACHED_BARS`] Kerzen, die neuesten bleiben.

use serde::{Deserialize, Serialize};

use crate::bar::{Bar, BarSize, Series, SeriesError};
use crate::live::{LiveSeries, Refused, Span};

/// Version des Dateiformats ([`CachedSeries::to_json`]).
pub const CACHE_VERSION: u32 = 2;
/// Höchstens so viele Kerzen je Reihe.
pub const MAX_CACHED_BARS: usize = 20_000;
/// So viele zuletzt bestätigte Kerzen werden nicht verglichen.
pub const SETTLE_BARS: usize = 2;
/// So viele bestätigte Kerzen werden mindestens verglichen.
pub const CHECK_BARS: usize = 3;
/// Längste Nachladeabfrage in Tagen; darüber wird voll geladen.
pub const MAX_LOOKBACK_DAYS: i64 = 300;

const MINUTE: i64 = 60;
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

/// Kalendertage, die die volle Abfrage mindestens abdeckt (`kw-ib`
/// `default_duration`: 2 D, 10 D, 20 D, 2 M, 3 M, 1 Y, 5 Y, 10 Y).
pub fn full_days(bar_size: BarSize) -> i64 {
    match bar_size {
        BarSize::M1 => 2,
        BarSize::M5 => 10,
        BarSize::M15 => 20,
        BarSize::M30 => 59,
        BarSize::H1 => 89,
        BarSize::H4 => 365,
        BarSize::D1 => 5 * 365,
        BarSize::W1 => 10 * 365,
    }
}

/// Dauer einer Nachladeabfrage bis jetzt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookback {
    Seconds(i64),
    Days(i64),
    Weeks(i64),
}

impl Lookback {
    /// Abgedeckte Kalendertage, aufgerundet.
    fn days(self) -> i64 {
        match self {
            Lookback::Seconds(s) => s.div_euclid(DAY) + i64::from(s.rem_euclid(DAY) > 0),
            Lookback::Days(d) => d,
            Lookback::Weeks(w) => 7 * w,
        }
    }
}

/// Was abzufragen ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// Volle Dauer, ohne Cache.
    Full,
    /// Ab `anchor` (Zeit einer bestätigten Kerze) bis jetzt.
    Delta { lookback: Lookback, anchor: i64 },
}

/// Die Kerzen einer Reihe mit der Grenze der bestätigten.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedSeries {
    bar_size: BarSize,
    bars: Vec<Bar>,
    /// Kerzen mit früherer Zeit kamen aus einem Snapshot und waren dort
    /// nicht die letzte.
    verified: i64,
    /// Zeitpunkt (Unix-Sekunden), zu dem die Reihe zuletzt aus IB-Live- oder
    /// Snapshot-Daten aktualisiert wurde (`None` bei älteren Cache-Dateien).
    saved_at: Option<i64>,
}

/// Datei eines Caches nicht lesbar.
#[derive(Debug, Clone, PartialEq)]
pub enum CacheError {
    Json(String),
    Version(u32),
    /// Kerzengröße oder Schlüssel passen nicht zur Datei.
    Other(String),
    Series(SeriesError),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CacheError::Json(e) => write!(f, "kein gültiges JSON: {e}"),
            CacheError::Version(v) => write!(f, "Version {v} statt {CACHE_VERSION}"),
            CacheError::Other(e) => f.write_str(e),
            CacheError::Series(e) => write!(f, "Kerzen ungültig: {e}"),
        }
    }
}

impl std::error::Error for CacheError {}

/// Dateiformat: Kerzen als `[Zeit, Open, High, Low, Close, Volumen]`.
/// Version 1 hatte kein Volumen und dient nur noch zur Anzeige.
#[derive(Serialize, Deserialize)]
struct File<B> {
    version: u32,
    key: String,
    bar_size: BarSize,
    verified: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_at: Option<i64>,
    bars: Vec<B>,
}

impl<B> File<B> {
    fn check(&self, key: &str, bar_size: BarSize) -> Result<(), CacheError> {
        if self.key != key || self.bar_size != bar_size {
            return Err(CacheError::Other(format!(
                "Datei gehört zu {} {}",
                self.key, self.bar_size
            )));
        }
        Ok(())
    }
}

impl CachedSeries {
    /// Prüft die Kerzen wie eine Testdatei ([`Series::new`]).
    pub fn new(bar_size: BarSize, bars: Vec<Bar>, verified: i64) -> Result<Self, SeriesError> {
        let series = Series::new(bar_size, bars)?;
        Ok(CachedSeries {
            bar_size,
            bars: series.bars().to_vec(),
            verified,
            saved_at: None,
        })
    }

    /// Stand einer Live-Reihe; ihre Kerzen sind schon geprüft.
    pub fn of(series: &LiveSeries, verified: i64) -> CachedSeries {
        // Die Live-Reihe kann nach dem Nachladen viel länger als der Cache sein.
        let bars = series.bars();
        let start = bars.len().saturating_sub(MAX_CACHED_BARS);
        CachedSeries {
            bar_size: series.bar_size(),
            bars: bars[start..].to_vec(),
            verified,
            saved_at: None,
        }
    }

    /// Zeitpunkt (Unix-Sekunden), bis zu dem IB-Daten diese Reihe abdecken.
    pub fn with_saved_at(mut self, saved_at: Option<i64>) -> CachedSeries {
        self.saved_at = saved_at;
        self
    }

    pub fn saved_at(&self) -> Option<i64> {
        self.saved_at
    }

    pub fn bar_size(&self) -> BarSize {
        self.bar_size
    }

    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    pub fn verified(&self) -> i64 {
        self.verified
    }

    /// Zahl der bestätigten Kerzen.
    pub fn verified_count(&self) -> usize {
        self.bars.partition_point(|b| b.time < self.verified)
    }

    /// Ältere Kerzen vor den Anfang (Funktion „Schneller“), wie
    /// [`LiveSeries::prepend`]; danach wieder höchstens
    /// [`MAX_CACHED_BARS`]. Zahl der neuen Kerzen, die bleiben.
    pub fn prepend(&mut self, bars: &[Bar]) -> usize {
        let Some(first) = self.bars.first().map(|b| b.time) else {
            return 0;
        };
        let older: Vec<Bar> = bars.iter().copied().filter(|b| b.time < first).collect();
        let Ok(older) = Series::new(self.bar_size, older) else {
            return 0;
        };
        let room = MAX_CACHED_BARS.saturating_sub(self.bars.len());
        let older = older.bars();
        let keep = &older[older.len().saturating_sub(room)..];
        self.bars.splice(0..0, keep.iter().copied());
        keep.len()
    }

    /// Höchstens [`MAX_CACHED_BARS`] Kerzen, die neuesten.
    pub fn trimmed(mut self) -> CachedSeries {
        let over = self.bars.len().saturating_sub(MAX_CACHED_BARS);
        if over > 0 {
            self.bars.drain(..over);
        }
        self
    }

    /// Text der Datei; `key` beschreibt die Reihe und wird beim Lesen
    /// verglichen. Preise werden kürzest und verlustfrei geschrieben.
    pub fn to_json(&self, key: &str) -> String {
        let file = File {
            version: CACHE_VERSION,
            key: key.to_owned(),
            bar_size: self.bar_size,
            verified: self.verified,
            saved_at: self.saved_at,
            bars: self
                .bars
                .iter()
                .map(|b| (b.time, b.open, b.high, b.low, b.close, b.volume))
                .collect(),
        };
        serde_json::to_string(&file).unwrap_or_default()
    }

    /// Liest eine Datei und prüft Version, Schlüssel, Kerzengröße und
    /// Kerzen.
    pub fn from_json(text: &str, key: &str, bar_size: BarSize) -> Result<Self, CacheError> {
        // Erst die Version: Ältere Fassungen haben ein anderes Kerzenformat.
        #[derive(Deserialize)]
        struct VersionOnly {
            version: u32,
        }
        let only: VersionOnly =
            serde_json::from_str(text).map_err(|e| CacheError::Json(e.to_string()))?;
        if only.version != CACHE_VERSION {
            return Err(CacheError::Version(only.version));
        }
        type Row = (i64, f64, f64, f64, f64, f64);
        let file: File<Row> =
            serde_json::from_str(text).map_err(|e| CacheError::Json(e.to_string()))?;
        file.check(key, bar_size)?;
        let bars = file
            .bars
            .into_iter()
            .map(|(time, open, high, low, close, volume)| Bar {
                time,
                open,
                high,
                low,
                close,
                volume,
            })
            .collect();
        CachedSeries::new(bar_size, bars, file.verified)
            .map(|c| c.with_saved_at(file.saved_at).trimmed())
            .map_err(CacheError::Series)
    }

    /// Alte OHLC-Dateien nur für die Vorschau. Kein bestätigter Bereich
    /// für eine Delta-Abfrage. Null steht wie bei `Bar` für unbekanntes Volumen.
    pub fn legacy_preview(text: &str, key: &str, bar_size: BarSize) -> Result<Self, CacheError> {
        type Row = (i64, f64, f64, f64, f64);
        let file: File<Row> =
            serde_json::from_str(text).map_err(|e| CacheError::Json(e.to_string()))?;
        if file.version != 1 {
            return Err(CacheError::Version(file.version));
        }
        file.check(key, bar_size)?;
        let bars = file
            .bars
            .into_iter()
            .map(|(time, open, high, low, close)| Bar {
                time,
                open,
                high,
                low,
                close,
                volume: 0.0,
            })
            .collect();
        CachedSeries::new(bar_size, bars, i64::MIN)
            .map(|c| c.with_saved_at(file.saved_at).trimmed())
            .map_err(CacheError::Series)
    }
}

/// Was nach dem Cache `cached` zum Zeitpunkt `now` (Unix-Sekunden)
/// abzufragen ist. `seconds` ist `false`, wenn die TWS eine Dauer in
/// Sekunden schon einmal abgelehnt hat.
pub fn plan(cached: Option<&CachedSeries>, now: i64, seconds: bool) -> Fetch {
    let Some(c) = cached else {
        return Fetch::Full;
    };
    let verified = c.verified_count();
    let Some(at) = verified.checked_sub(SETTLE_BARS + CHECK_BARS) else {
        return Fetch::Full;
    };
    let anchor = c.bars[at].time;
    let start = anchor - c.bar_size.seconds() - MINUTE;
    let secs = now.saturating_sub(start);
    if secs <= 0 {
        return Fetch::Full;
    }
    let up = |n: i64, unit: i64| n.div_euclid(unit) + i64::from(n.rem_euclid(unit) > 0);
    let lookback = match c.bar_size {
        BarSize::M1 if seconds && secs <= DAY => Lookback::Seconds(up(secs, MINUTE) * MINUTE),
        BarSize::W1 => Lookback::Weeks(up(secs, WEEK) + 1),
        _ => Lookback::Days(up(secs, DAY) + 1),
    };
    let days = lookback.days();
    if days >= full_days(c.bar_size) || days > MAX_LOOKBACK_DAYS {
        return Fetch::Full;
    }
    Fetch::Delta { lookback, anchor }
}

/// Eine Kerze im geprüften Bereich weicht ab oder fehlt.
#[derive(Debug, Clone, PartialEq)]
pub enum Mismatch {
    /// Kerze des Caches mit dieser Zeit; `fresh` ist die der Antwort.
    Changed { cached: Bar, fresh: Option<Bar> },
    /// Im geprüften Bereich liegt keine bestätigte Kerze.
    NothingToCheck,
    /// Die Antwort ist keine gültige Reihe.
    Refused(Refused),
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Mismatch::Changed {
                cached,
                fresh: Some(fresh),
            } => write!(
                f,
                "Kerze {} geändert: {:?} statt {:?}",
                cached.time,
                (fresh.open, fresh.high, fresh.low, fresh.close),
                (cached.open, cached.high, cached.low, cached.close)
            ),
            Mismatch::Changed {
                cached,
                fresh: None,
            } => {
                write!(f, "Kerze {} fehlt in der Antwort", cached.time)
            }
            Mismatch::NothingToCheck => f.write_str("keine bestätigte Kerze im Überlapp"),
            Mismatch::Refused(e) => write!(f, "Antwort ungültig: {e}"),
        }
    }
}

impl std::error::Error for Mismatch {}

/// Cache und Antwort einer Nachladeabfrage zusammen.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// Die ganze Reihe als Sitzung 1, für Updates.
    pub series: LiveSeries,
    /// Zeitraum der ganzen Reihe bis zur Abfragezeit.
    pub span: Span,
    /// Grenze der bestätigten Kerzen ([`CachedSeries::verified`]).
    pub verified: i64,
}

/// Jede Kerze aus `cached` muss in `fresh` mit gleichen Preisen vorkommen;
/// das Volumen darf sich ändern ([`Bar::same_prices`]).
fn same(cached: &[Bar], fresh: &[Bar]) -> Result<(), Mismatch> {
    for b in cached {
        match fresh.binary_search_by_key(&b.time, |x| x.time) {
            Ok(i) if fresh[i].same_prices(b) => {}
            Ok(i) => {
                return Err(Mismatch::Changed {
                    cached: *b,
                    fresh: Some(fresh[i]),
                });
            }
            Err(_) => {
                return Err(Mismatch::Changed {
                    cached: *b,
                    fresh: None,
                });
            }
        }
    }
    Ok(())
}

/// Prüft die Antwort `fresh` (geprüfte Reihe, Zeitraum `span`) einer
/// Nachladeabfrage ab `anchor` gegen den Cache und führt beide zusammen.
/// Beginnt die Abfrage (`span.from`) erst nach dem Anker (etwa nach
/// langem Warten an der Bremse), ist die Kerze am Anker angeschnitten oder
/// fehlt; das ist kein Beleg für geänderte Kerzen, es gibt nichts zu prüfen
/// (Codex Leistung R2, R3).
pub fn merge(
    cached: &CachedSeries,
    anchor: i64,
    span: Span,
    fresh: &[Bar],
) -> Result<Merged, Mismatch> {
    if span.from > anchor {
        return Err(Mismatch::NothingToCheck);
    }
    let fresh = &fresh[fresh.partition_point(|b| b.time < anchor)..];
    let first = cached.bars.partition_point(|b| b.time < anchor);
    let end = cached.verified_count().saturating_sub(SETTLE_BARS);
    if end <= first {
        return Err(Mismatch::NothingToCheck);
    }
    same(&cached.bars[first..end], fresh)?;
    let mut series = LiveSeries::seeded(cached.bar_size, cached.bars.clone())
        .map_err(|e| Mismatch::Refused(Refused::InvalidSnapshot(e)))?;
    let to = span.to.max(anchor);
    series
        .snapshot(1, Span { from: anchor, to }, fresh.to_vec())
        .map_err(Mismatch::Refused)?;
    let from = series.bars().first().map_or(anchor, |b| b.time.min(anchor));
    let verified = fresh.last().map_or(cached.verified, |b| b.time);
    Ok(Merged {
        series,
        span: Span { from, to },
        verified,
    })
}

/// Prüft eine volle Antwort `fresh` gegen den Cache: Jede bestätigte
/// Kerze (ohne die letzten [`SETTLE_BARS`]) nach der ersten Kerze der
/// Antwort und bis zu ihrer letzten muss gleich vorkommen. Die erste kann
/// angeschnitten sein und zählt nicht. `Ok` auch ohne Überlapp.
pub fn agrees(cached: &CachedSeries, fresh: &[Bar]) -> Result<(), Mismatch> {
    let (Some(first), Some(last)) = (fresh.first(), fresh.last()) else {
        return Ok(());
    };
    let end = cached.verified_count().saturating_sub(SETTLE_BARS);
    let checked = &cached.bars[..end];
    let from = checked.partition_point(|b| b.time <= first.time);
    let to = checked.partition_point(|b| b.time <= last.time);
    if from >= to {
        return Ok(());
    }
    same(&checked[from..to], fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M1: i64 = 60;

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 100.0,
            low: 9.0,
            close,
            volume: 0.0,
        }
    }

    #[test]
    fn older_bars_extend_the_cache_up_to_its_limit() {
        let mut c = CachedSeries::new(BarSize::M1, vec![bar(10 * M1, 11.0)], 11 * M1).unwrap();
        assert_eq!(c.prepend(&[bar(8 * M1, 12.0), bar(10 * M1, 13.0)]), 1);
        assert_eq!(c.bars().len(), 2);
        assert_eq!(c.bars()[1].close, 11.0);
        let many: Vec<Bar> = (0..MAX_CACHED_BARS as i64)
            .map(|i| bar((i - MAX_CACHED_BARS as i64) * M1, 11.0))
            .collect();
        // Nur bis zur Grenze, die jüngsten der älteren.
        assert_eq!(c.prepend(&many), MAX_CACHED_BARS - 2);
        assert_eq!(c.bars().len(), MAX_CACHED_BARS);
        assert_eq!(c.bars()[0].time, -(MAX_CACHED_BARS as i64 - 2) * M1);
        assert_eq!(c.prepend(&[bar(-1_000_000 * M1, 11.0)]), 0);
    }

    /// `n` Minutenkerzen ab 0; bestätigt alle außer der letzten.
    fn cached(n: i64) -> CachedSeries {
        let bars: Vec<Bar> = (0..n).map(|i| bar(i * M1, 10.0 + i as f64 / 4.0)).collect();
        let verified = (n - 1) * M1;
        CachedSeries::new(BarSize::M1, bars, verified).unwrap()
    }

    #[test]
    fn without_cache_or_with_too_few_verified_bars_everything_is_fetched() {
        assert_eq!(plan(None, 1_000, true), Fetch::Full);
        // 5 Kerzen, 4 bestätigt: zu wenig für 2 + 3.
        assert_eq!(plan(Some(&cached(5)), 10 * M1, true), Fetch::Full);
        assert!(matches!(
            plan(Some(&cached(6)), 10 * M1, true),
            Fetch::Delta { .. }
        ));
    }

    #[test]
    fn one_minute_bars_fetch_the_gap_in_seconds_up_to_a_day() {
        let c = cached(100);
        // Bestätigt 0..=98; Anker ist Kerze 99 − 5 = 94.
        let anchor = 94 * M1;
        let now = 100 * M1 + 7;
        let secs = now - (anchor - M1 - 60);
        let rounded = secs.div_euclid(60) * 60 + if secs % 60 > 0 { 60 } else { 0 };
        assert_eq!(
            plan(Some(&c), now, true),
            Fetch::Delta {
                lookback: Lookback::Seconds(rounded),
                anchor
            }
        );
        // Ohne Sekunden: zwei Tage sind schon die volle Dauer.
        assert_eq!(plan(Some(&c), now, false), Fetch::Full);
        // Mehr als ein Tag Lücke: voll.
        assert_eq!(plan(Some(&c), anchor + DAY, true), Fetch::Full);
    }

    #[test]
    fn larger_bars_fetch_whole_days_or_weeks_below_the_full_duration() {
        let five = |n: i64| {
            let bars: Vec<Bar> = (0..n).map(|i| bar(i * 300, 10.0)).collect();
            CachedSeries::new(BarSize::M5, bars, (n - 1) * 300).unwrap()
        };
        let c = five(50);
        let anchor = 44 * 300;
        assert_eq!(
            plan(Some(&c), 50 * 300, true),
            Fetch::Delta {
                lookback: Lookback::Days(2),
                anchor
            }
        );
        // Neun Tage später: 10 Tage reichen an die volle Dauer.
        assert_eq!(plan(Some(&c), anchor + 9 * DAY, true), Fetch::Full);
        let weeks: Vec<Bar> = (0..20).map(|i| bar(i * WEEK, 10.0)).collect();
        let w = CachedSeries::new(BarSize::W1, weeks, 19 * WEEK).unwrap();
        assert_eq!(
            plan(Some(&w), 20 * WEEK, true),
            Fetch::Delta {
                lookback: Lookback::Weeks(9),
                anchor: 14 * WEEK
            }
        );
    }

    #[test]
    fn live_bars_after_the_verified_ones_are_fetched_again() {
        // 100 Kerzen, aber nur bis 60 bestätigt (danach Live-Updates).
        let bars: Vec<Bar> = (0..100).map(|i| bar(i * M1, 10.0)).collect();
        let c = CachedSeries::new(BarSize::M1, bars, 60 * M1).unwrap();
        assert_eq!(c.verified_count(), 60);
        let Fetch::Delta { anchor, .. } = plan(Some(&c), 100 * M1, true) else {
            panic!("Delta erwartet");
        };
        assert_eq!(anchor, 55 * M1);
    }

    #[test]
    fn a_matching_answer_is_merged_from_the_anchor_on() {
        let c = cached(20);
        let anchor = 14 * M1;
        // Antwort mit angeschnittener erster Kerze vor dem Anker, den
        // Kerzen 14..=19 (19 lief noch und ist jetzt anders) und zwei neuen.
        let mut fresh = vec![bar(13 * M1, 11.5)];
        fresh.extend(c.bars()[14..19].iter().copied());
        fresh.push(bar(19 * M1, 20.0));
        fresh.push(bar(20 * M1, 21.0));
        fresh.push(bar(21 * M1, 22.0));
        let span = Span {
            from: 13 * M1 + 30,
            to: 21 * M1 + 59,
        };
        let m = merge(&c, anchor, span, &fresh).unwrap();
        let bars = m.series.bars();
        assert_eq!(bars.len(), 22);
        assert_eq!(
            &bars[..19],
            &c.bars()[..19],
            "Kerze 13 bleibt die des Caches"
        );
        assert_eq!(bars[19].close, 20.0);
        assert_eq!(
            m.span,
            Span {
                from: 0,
                to: span.to
            }
        );
        assert_eq!(m.verified, 21 * M1);
        assert!(m.series.gaps().is_empty());
        assert_eq!(m.series.session(), 1);
    }

    #[test]
    fn a_changed_or_missing_verified_bar_rejects_the_cache() {
        let c = cached(20);
        let anchor = 14 * M1;
        let span = Span {
            from: anchor,
            to: 20 * M1,
        };
        // Split: alle Preise halbiert.
        let split: Vec<Bar> = c.bars()[14..]
            .iter()
            .map(|b| Bar {
                open: b.open / 2.0,
                high: b.high / 2.0,
                low: b.low / 2.0,
                close: b.close / 2.0,
                ..*b
            })
            .collect();
        assert!(matches!(
            merge(&c, anchor, span, &split),
            Err(Mismatch::Changed { fresh: Some(_), .. })
        ));
        // Fehlt eine geprüfte Kerze (15), gilt der Cache nicht.
        let mut gap: Vec<Bar> = c.bars()[14..].to_vec();
        gap.remove(1);
        assert!(matches!(
            merge(&c, anchor, span, &gap),
            Err(Mismatch::Changed { fresh: None, .. })
        ));
    }

    #[test]
    fn a_later_volume_keeps_the_cache_and_is_taken_over() {
        let c = cached(20);
        let anchor = 14 * M1;
        let span = Span {
            from: anchor,
            to: 20 * M1,
        };
        // IB trägt das Volumen geschlossener Kerzen nach; die Preise bleiben.
        let fresh: Vec<Bar> = c.bars()[14..]
            .iter()
            .map(|b| Bar {
                volume: b.volume + 7.0,
                ..*b
            })
            .collect();
        let m = merge(&c, anchor, span, &fresh).unwrap();
        assert_eq!(m.series.bars()[15].volume, c.bars()[15].volume + 7.0);
        assert_eq!(agrees(&c, &fresh), Ok(()));
    }

    #[test]
    fn the_last_verified_bars_may_still_change() {
        // 17 und 18 sind die letzten bestätigten (SETTLE_BARS = 2).
        let c = cached(20);
        let mut fresh = c.bars()[14..].to_vec();
        fresh[3].close = 11.0;
        fresh[4].close = 11.0;
        let span = Span {
            from: 14 * M1,
            to: 20 * M1,
        };
        let m = merge(&c, 14 * M1, span, &fresh).unwrap();
        assert_eq!(m.series.bars()[17].close, 11.0);
        assert_eq!(m.series.bars()[18].close, 11.0);
    }

    #[test]
    fn nothing_to_check_is_a_mismatch() {
        let c = cached(20);
        let span = Span {
            from: 0,
            to: 20 * M1,
        };
        assert_eq!(
            merge(&c, 18 * M1, span, c.bars()),
            Err(Mismatch::NothingToCheck)
        );
    }

    #[test]
    fn an_answer_that_starts_after_the_anchor_proves_nothing() {
        // Codex Leistung R2: Nach langem Warten an der Bremse beginnt die
        // Antwort erst nach dem Anker; die fehlenden Kerzen sind kein Split.
        let c = cached(20);
        let anchor = 14 * M1;
        let late = c.bars()[16..].to_vec();
        let span = Span {
            from: 16 * M1,
            to: 20 * M1,
        };
        assert_eq!(
            merge(&c, anchor, span, &late),
            Err(Mismatch::NothingToCheck)
        );
        // Codex Leistung R3: Beginnt sie mitten in der Kerze am Anker, ist
        // diese angeschnitten und anders, auch das beweist nichts.
        let mut cut = c.bars()[14..].to_vec();
        cut[0].close = 50.0;
        let span = Span {
            from: anchor + 30,
            to: 20 * M1,
        };
        assert_eq!(merge(&c, anchor, span, &cut), Err(Mismatch::NothingToCheck));
    }

    #[test]
    fn a_full_answer_is_checked_where_it_overlaps_the_cache() {
        let c = cached(20);
        // Volle Antwort ab 10: gleich, nur die angeschnittene erste und die
        // letzten zwei bestätigten (17, 18) weichen ab.
        let mut full: Vec<Bar> = c.bars()[10..].to_vec();
        full[0].close = 50.0;
        full[7].close = 50.0;
        full[8].close = 50.0;
        full.push(bar(20 * M1, 12.0));
        assert_eq!(agrees(&c, &full), Ok(()));
        // Split in Kerze 12.
        full[2].close = 5.0;
        assert!(matches!(
            agrees(&c, &full),
            Err(Mismatch::Changed { fresh: Some(_), .. })
        ));
        // Kein Überlapp: nichts zu prüfen.
        assert_eq!(agrees(&c, &[bar(30 * M1, 12.0)]), Ok(()));
        assert_eq!(agrees(&c, &[]), Ok(()));
    }

    #[test]
    fn the_file_round_trips_exactly_and_is_checked() {
        let bars = vec![
            Bar {
                time: 1_800_000_000,
                open: 0.1 + 0.2,
                high: 1e300,
                low: 5e-324,
                close: 0.3,
                volume: 1_234_567.5,
            },
            bar(1_800_000_060, 10.123_456_789_012_345),
        ];
        let c = CachedSeries::new(BarSize::M1, bars, 1_800_000_060).unwrap();
        let text = c.to_json("SPY");
        assert_eq!(CachedSeries::from_json(&text, "SPY", BarSize::M1), Ok(c));
        assert!(matches!(
            CachedSeries::from_json(&text, "QQQ", BarSize::M1),
            Err(CacheError::Other(_))
        ));
        assert!(matches!(
            CachedSeries::from_json(&text, "SPY", BarSize::M5),
            Err(CacheError::Other(_))
        ));
        assert!(matches!(
            CachedSeries::from_json("{", "SPY", BarSize::M1),
            Err(CacheError::Json(_))
        ));
        assert_eq!(
            CachedSeries::from_json(&text, "SPY", BarSize::M1)
                .unwrap()
                .bars()[0]
                .volume,
            1_234_567.5
        );
        // Version 1 hatte kein Volumen: Die Datei gilt nicht, die Reihe wird
        // einmal voll geladen.
        let v1 = r#"{"version":1,"key":"SPY","bar_size":"1m","verified":0,"bars":[[1800000000,1.0,1.0,1.0,1.0]]}"#;
        assert_eq!(
            CachedSeries::from_json(v1, "SPY", BarSize::M1),
            Err(CacheError::Version(1))
        );
        let preview = CachedSeries::legacy_preview(v1, "SPY", BarSize::M1).unwrap();
        assert_eq!(preview.bars()[0].volume, 0.0);
        assert_eq!(preview.bars()[0].close, 1.0);
        assert_eq!(preview.verified_count(), 0);
        assert!(CachedSeries::legacy_preview(v1, "QQQ", BarSize::M1).is_err());
        assert!(CachedSeries::legacy_preview(v1, "SPY", BarSize::M5).is_err());
        assert!(
            CachedSeries::legacy_preview(&v1.replace("1.0", "-1.0"), "SPY", BarSize::M1).is_err()
        );
        assert!(
            CachedSeries::legacy_preview(
                &v1.replace("version\":1", "version\":3"),
                "SPY",
                BarSize::M1
            )
            .is_err()
        );
        let broken = text.replace("1800000060", "1800000000");
        assert!(matches!(
            CachedSeries::from_json(&broken, "SPY", BarSize::M1),
            Err(CacheError::Series(_))
        ));
    }

    #[test]
    #[ignore = "Laufzeit und Kapazität der Cache-Kopie nach dem Nachladen, mit --release"]
    fn bench_live_cache_copy() {
        use std::{hint::black_box, time::Instant};

        for n in [2_000, 20_000, 100_000, 500_000] {
            let end = (n - 1) * M1;
            let mut live = LiveSeries::seeded(BarSize::M1, vec![bar(end, 12.)]).unwrap();
            let older = (0..n - 1).map(|i| bar(i * M1, 11.)).collect();
            assert_eq!(live.prepend(older).unwrap(), n as usize - 1);
            let mut times = Vec::new();
            for i in 0..58 {
                let start = Instant::now();
                let cached = black_box(CachedSeries::of(black_box(&live), end));
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(cached.bars().len(), MAX_CACHED_BARS.min(n as usize));
                if i >= 7 {
                    times.push(elapsed);
                }
            }
            times.sort_unstable();
            let cached = CachedSeries::of(&live, end);
            println!(
                "{n} Kerzen, Median {} ns, p90 {} ns, Kapazität {} Bytes",
                times[25],
                times[45],
                cached.bars.capacity() * size_of::<Bar>()
            );
        }
    }

    #[test]
    fn live_cache_copies_only_the_newest_bars() {
        for n in [
            0,
            1,
            MAX_CACHED_BARS - 1,
            MAX_CACHED_BARS,
            MAX_CACHED_BARS + 7,
            2 * MAX_CACHED_BARS,
        ] {
            let bars = (0..n)
                .map(|i| bar(i as i64 * M1, 10. + (i % 7) as f64))
                .collect();
            let live = LiveSeries::seeded(BarSize::M1, bars).unwrap();
            let verified = (n as i64 - 2) * M1;
            let expected = CachedSeries::new(BarSize::M1, live.bars().to_vec(), verified).unwrap();
            assert_eq!(expected.bars().len(), n);
            let cached = CachedSeries::of(&live, verified);
            assert_eq!(cached, expected.trimmed());
            assert_eq!(cached.bars.capacity(), n.min(MAX_CACHED_BARS));
            assert_eq!(cached.verified_count(), cached.bars.len().saturating_sub(2));
            assert_eq!(cached.saved_at(), None);
            assert_eq!(cached.with_saved_at(Some(42)).saved_at(), Some(42));
        }
    }

    #[test]
    fn only_the_newest_bars_are_kept() {
        let bars: Vec<Bar> = (0..MAX_CACHED_BARS as i64 + 5)
            .map(|i| bar(i * M1, 10.0))
            .collect();
        let c = CachedSeries::new(BarSize::M1, bars, 0).unwrap().trimmed();
        assert_eq!(c.bars().len(), MAX_CACHED_BARS);
        assert_eq!(c.bars()[0].time, 5 * M1);
    }
}
