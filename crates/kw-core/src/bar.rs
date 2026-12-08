//! Kerzen, Kerzengrößen, Reihen und ihre Prüfregeln.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Kerzengröße. Tages- und Wochenkerzen ([`BarSize::is_dated`]) tragen bei
/// IB nur ein Datum; ihre Zeit ist Mitternacht dieses Tages in der
/// Börsenzeitzone, bei Wochenkerzen Mitternacht am Montag ihrer Woche. Bei
/// Futures ist der Tag der, an dem die Sitzung endet, und der Schluss ist
/// das Settlement, sobald die Börse es meldet (IB, „Historical Bars“).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BarSize {
    #[serde(rename = "1m")]
    M1,
    #[serde(rename = "5m")]
    M5,
    #[serde(rename = "15m")]
    M15,
    #[serde(rename = "30m")]
    M30,
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "4h")]
    H4,
    #[serde(rename = "1d")]
    D1,
    #[serde(rename = "1w")]
    W1,
}

impl BarSize {
    /// Alle Größen in aufsteigender Reihenfolge.
    pub const ALL: [BarSize; 8] = [
        BarSize::M1,
        BarSize::M5,
        BarSize::M15,
        BarSize::M30,
        BarSize::H1,
        BarSize::H4,
        BarSize::D1,
        BarSize::W1,
    ];

    /// Länge einer Kerze in Sekunden (Tag und Woche nominell).
    pub fn seconds(self) -> i64 {
        match self {
            BarSize::M1 => 60,
            BarSize::M5 => 5 * 60,
            BarSize::M15 => 15 * 60,
            BarSize::M30 => 30 * 60,
            BarSize::H1 => 60 * 60,
            BarSize::H4 => 4 * 60 * 60,
            BarSize::D1 => 24 * 60 * 60,
            BarSize::W1 => 7 * 24 * 60 * 60,
        }
    }

    /// Kurzname wie auf der Kommandozeile und in Dateinamen.
    pub fn as_str(self) -> &'static str {
        match self {
            BarSize::M1 => "1m",
            BarSize::M5 => "5m",
            BarSize::M15 => "15m",
            BarSize::M30 => "30m",
            BarSize::H1 => "1h",
            BarSize::H4 => "4h",
            BarSize::D1 => "1d",
            BarSize::W1 => "1w",
        }
    }

    /// Aufschrift im Fenster: wie [`Self::as_str`], Tag und Woche groß.
    pub fn label(self) -> &'static str {
        match self {
            BarSize::D1 => "1D",
            BarSize::W1 => "1W",
            other => other.as_str(),
        }
    }

    /// Kerzen mit Datum statt Uhrzeit (Tag, Woche).
    pub fn is_dated(self) -> bool {
        matches!(self, BarSize::D1 | BarSize::W1)
    }
}

impl fmt::Display for BarSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fehler beim Lesen einer Kerzengröße von der Kommandozeile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownBarSize(pub String);

impl fmt::Display for UnknownBarSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unbekannte Kerzengröße {:?}, erlaubt sind 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w",
            self.0
        )
    }
}

impl std::error::Error for UnknownBarSize {}

impl FromStr for BarSize {
    type Err = UnknownBarSize;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "1m" => Ok(BarSize::M1),
            "5m" => Ok(BarSize::M5),
            "15m" => Ok(BarSize::M15),
            "30m" => Ok(BarSize::M30),
            "1h" => Ok(BarSize::H1),
            "4h" => Ok(BarSize::H4),
            // Groß wie im Fenster; `1M` bleibt unbekannt (Monat?).
            "1d" | "1D" => Ok(BarSize::D1),
            "1w" | "1W" => Ok(BarSize::W1),
            other => Err(UnknownBarSize(other.to_owned())),
        }
    }
}

/// Wie sich die Kerzen eines Charts seit der letzten Rechnung geändert
/// haben (Achsen, Indikatoren).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Beliebig, auch Tick oder Zeitzone: alles neu.
    Full,
    /// Nur die letzte Kerze hat neue Werte.
    LastBar,
    /// Am Ende kam genau eine Kerze dazu.
    Appended,
}

/// Eine Kerze. `time` ist der Beginn der Kerze in UTC-Sekunden.
///
/// `volume` ist das gehandelte Volumen (IB `TRADES`: Aktien in Stück,
/// Futures in Kontrakten); `0` heißt „unbekannt oder keins“, etwa bei
/// Indizes oder den impliziten Wochenendkerzen. Dateien ohne das Feld
/// lesen es als `0`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    #[serde(default)]
    pub volume: f64,
}

/// Verletzte Prüfregel einer Kerze.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarError {
    /// Ein Preis ist NaN, unendlich, null oder negativ.
    NotPositiveFinite(Field),
    /// `low ≤ open, close ≤ high` ist verletzt.
    OutOfRange(Field),
    /// Das Volumen ist NaN, unendlich oder negativ.
    BadVolume,
}

/// Preisfeld einer Kerze.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Open,
    High,
    Low,
    Close,
}

impl fmt::Display for BarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BarError::NotPositiveFinite(field) => write!(f, "{field:?} ist nicht endlich und > 0"),
            BarError::OutOfRange(field) => write!(f, "{field:?} liegt nicht zwischen Low und High"),
            BarError::BadVolume => f.write_str("Volumen ist nicht endlich und ≥ 0"),
        }
    }
}

impl std::error::Error for BarError {}

impl Bar {
    /// Prüft die Regeln aus dem Plan (S1.3).
    ///
    /// Zuerst wird jeder Preis einzeln auf „endlich und > 0“ geprüft;
    /// `is_finite()` weist NaN und ±∞ ab, bevor irgendein Vergleich läuft.
    /// Danach folgen die vier Einzelvergleiche `low ≤ open`, `low ≤ close`,
    /// `open ≤ high`, `close ≤ high`. Ein `f64::min`/`max` würde NaN still
    /// übergehen, deshalb gibt es hier keins.
    pub fn validate(&self) -> Result<(), BarError> {
        for (field, value) in [
            (Field::Open, self.open),
            (Field::High, self.high),
            (Field::Low, self.low),
            (Field::Close, self.close),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(BarError::NotPositiveFinite(field));
            }
        }
        if self.low > self.open {
            return Err(BarError::OutOfRange(Field::Open));
        }
        if self.low > self.close {
            return Err(BarError::OutOfRange(Field::Close));
        }
        if self.open > self.high {
            return Err(BarError::OutOfRange(Field::Open));
        }
        if self.close > self.high {
            return Err(BarError::OutOfRange(Field::Close));
        }
        if !(self.volume.is_finite() && self.volume >= 0.0) {
            return Err(BarError::BadVolume);
        }
        Ok(())
    }

    /// Gleiche Zeit und gleiche Preise; das Volumen zählt nicht. IB trägt
    /// das Volumen geschlossener Kerzen manchmal nach (späte Meldungen),
    /// die Preise bleiben (Cache-Prüfung, [`crate::cache::merge`]).
    pub fn same_prices(&self, other: &Bar) -> bool {
        self.time == other.time
            && self.open == other.open
            && self.high == other.high
            && self.low == other.low
            && self.close == other.close
    }
}

/// Volumen aus einer Quelle, die „unbekannt“ als negativen Wert, NaN oder
/// unendlich melden kann (IB: `-1`); solche Werte werden `0`.
pub fn clean_volume(volume: f64) -> f64 {
    if volume.is_finite() && volume > 0.0 {
        volume
    } else {
        0.0
    }
}

/// Eine geprüfte Reihe: alle Kerzen erfüllen die Prüfregeln, die Zeiten
/// steigen streng.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Series {
    bar_size: BarSize,
    bars: Vec<Bar>,
}

/// Grund, warum eine Reihe abgelehnt wurde.
#[derive(Debug, Clone, PartialEq)]
pub enum SeriesError {
    /// Kerze `index` verletzt eine Prüfregel.
    InvalidBar { index: usize, error: BarError },
    /// Die Zeit von Kerze `index` ist nicht größer als die der vorigen.
    NotIncreasing {
        index: usize,
        previous: i64,
        time: i64,
    },
    /// Die Zeit von Kerze `index` liegt außerhalb der Jahre −9999 bis 9999,
    /// etwa Millisekunden statt Sekunden. Sie hätte keine Börsenzeit
    /// (Codex S4 R1).
    TimeOutOfRange { index: usize, time: i64 },
}

impl fmt::Display for SeriesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SeriesError::InvalidBar { index, error } => write!(f, "Kerze {index}: {error}"),
            SeriesError::NotIncreasing {
                index,
                previous,
                time,
            } => {
                write!(
                    f,
                    "Kerze {index}: Zeit {time} folgt nicht streng auf {previous}"
                )
            }
            SeriesError::TimeOutOfRange { index, time } => write!(
                f,
                "Kerze {index}: Zeit {time} liegt außerhalb der Jahre -9999 bis 9999 (Sekunden erwartet)"
            ),
        }
    }
}

impl std::error::Error for SeriesError {}

impl Series {
    /// Baut eine Reihe und prüft jede Kerze sowie die Reihenfolge.
    pub fn new(bar_size: BarSize, bars: Vec<Bar>) -> Result<Self, SeriesError> {
        for (index, bar) in bars.iter().enumerate() {
            bar.validate()
                .map_err(|error| SeriesError::InvalidBar { index, error })?;
            if jiff::Timestamp::from_second(bar.time).is_err() {
                return Err(SeriesError::TimeOutOfRange {
                    index,
                    time: bar.time,
                });
            }
        }
        for (index, pair) in bars.windows(2).enumerate() {
            if pair[1].time <= pair[0].time {
                return Err(SeriesError::NotIncreasing {
                    index: index + 1,
                    previous: pair[0].time,
                    time: pair[1].time,
                });
            }
        }
        Ok(Series { bar_size, bars })
    }

    pub fn bar_size(&self) -> BarSize {
        self.bar_size
    }

    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    pub fn len(&self) -> usize {
        self.bars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time: 0,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    #[test]
    fn volume_must_be_finite_and_not_negative() {
        let ok = bar(10.0, 12.0, 9.0, 11.0);
        assert_eq!(Bar { volume: 5.0, ..ok }.validate(), Ok(()));
        for v in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Bar { volume: v, ..ok }.validate(), Err(BarError::BadVolume));
        }
        assert_eq!(clean_volume(-1.0), 0.0);
        assert_eq!(clean_volume(f64::NAN), 0.0);
        assert_eq!(clean_volume(42.0), 42.0);
        assert!(ok.same_prices(&Bar { volume: 9.0, ..ok }));
        // Dateien ohne Volumen (ältere Testdateien und `chart.json`).
        let old: Bar =
            serde_json::from_str(r#"{"time":1,"open":10.0,"high":12.0,"low":9.0,"close":11.0}"#)
                .unwrap();
        assert_eq!(old, Bar { time: 1, ..ok });
        assert!(!ok.same_prices(&Bar { close: 11.5, ..ok }));
    }

    #[test]
    fn valid_bar_passes() {
        assert_eq!(bar(10.0, 12.0, 9.0, 11.0).validate(), Ok(()));
        // flache Kerze: alle vier Preise gleich
        assert_eq!(bar(10.0, 10.0, 10.0, 10.0).validate(), Ok(()));
    }

    #[test]
    fn nan_in_every_field_is_rejected() {
        let ok = bar(10.0, 12.0, 9.0, 11.0);
        for (field, b) in [
            (
                Field::Open,
                Bar {
                    open: f64::NAN,
                    ..ok
                },
            ),
            (
                Field::High,
                Bar {
                    high: f64::NAN,
                    ..ok
                },
            ),
            (
                Field::Low,
                Bar {
                    low: f64::NAN,
                    ..ok
                },
            ),
            (
                Field::Close,
                Bar {
                    close: f64::NAN,
                    ..ok
                },
            ),
        ] {
            assert_eq!(
                b.validate(),
                Err(BarError::NotPositiveFinite(field)),
                "{field:?}"
            );
        }
    }

    #[test]
    fn infinities_are_rejected() {
        let ok = bar(10.0, 12.0, 9.0, 11.0);
        assert_eq!(
            Bar {
                high: f64::INFINITY,
                ..ok
            }
            .validate(),
            Err(BarError::NotPositiveFinite(Field::High))
        );
        assert_eq!(
            Bar {
                low: f64::NEG_INFINITY,
                ..ok
            }
            .validate(),
            Err(BarError::NotPositiveFinite(Field::Low))
        );
    }

    #[test]
    fn zero_and_negative_are_rejected() {
        let ok = bar(10.0, 12.0, 9.0, 11.0);
        // So sieht eine Kerze aus, deren OHLC-Felder bei ibapi fehlten (→ 0).
        assert_eq!(
            bar(0.0, 0.0, 0.0, 0.0).validate(),
            Err(BarError::NotPositiveFinite(Field::Open))
        );
        assert_eq!(
            Bar { close: 0.0, ..ok }.validate(),
            Err(BarError::NotPositiveFinite(Field::Close))
        );
        assert_eq!(
            Bar { low: -1.0, ..ok }.validate(),
            Err(BarError::NotPositiveFinite(Field::Low))
        );
        assert_eq!(
            Bar { open: -0.0, ..ok }.validate(),
            Err(BarError::NotPositiveFinite(Field::Open))
        );
    }

    #[test]
    fn swapped_high_low_is_rejected() {
        // High und Low vertauscht: low = 12 > open = 10.
        assert_eq!(
            bar(10.0, 9.0, 12.0, 11.0).validate(),
            Err(BarError::OutOfRange(Field::Open))
        );
    }

    #[test]
    fn open_or_close_outside_range_is_rejected() {
        assert_eq!(
            bar(13.0, 12.0, 9.0, 11.0).validate(),
            Err(BarError::OutOfRange(Field::Open))
        );
        assert_eq!(
            bar(10.0, 12.0, 9.0, 8.0).validate(),
            Err(BarError::OutOfRange(Field::Close))
        );
        assert_eq!(
            bar(10.0, 12.0, 9.0, 12.5).validate(),
            Err(BarError::OutOfRange(Field::Close))
        );
        assert_eq!(
            bar(8.5, 12.0, 9.0, 11.0).validate(),
            Err(BarError::OutOfRange(Field::Open))
        );
    }

    #[test]
    fn series_requires_strictly_increasing_times() {
        let mk = |time| Bar {
            time,
            ..bar(10.0, 12.0, 9.0, 11.0)
        };
        assert!(Series::new(BarSize::M5, vec![mk(0), mk(300), mk(600)]).is_ok());
        assert_eq!(
            Series::new(BarSize::M5, vec![mk(0), mk(300), mk(300)]),
            Err(SeriesError::NotIncreasing {
                index: 2,
                previous: 300,
                time: 300
            })
        );
        assert_eq!(
            Series::new(BarSize::M5, vec![mk(600), mk(300)]),
            Err(SeriesError::NotIncreasing {
                index: 1,
                previous: 600,
                time: 300
            })
        );
        assert!(Series::new(BarSize::M5, vec![]).unwrap().is_empty());
    }

    #[test]
    fn milliseconds_are_not_a_time() {
        // Codex S4 R1: Millisekunden statt Sekunden steigen streng, liegen
        // aber jenseits des Jahres 9999.
        let mk = |time| Bar {
            time,
            ..bar(10.0, 12.0, 9.0, 11.0)
        };
        let ms = 1_796_000_000_000;
        assert_eq!(
            Series::new(BarSize::M5, vec![mk(ms), mk(ms + 300_000)]),
            Err(SeriesError::TimeOutOfRange { index: 0, time: ms })
        );
        assert!(Series::new(BarSize::M5, vec![mk(-377_000_000_000)]).is_ok());
    }

    #[test]
    fn series_rejects_invalid_bar_with_index() {
        let good = Bar {
            time: 0,
            ..bar(10.0, 12.0, 9.0, 11.0)
        };
        let bad = Bar {
            time: 60,
            ..bar(f64::NAN, 12.0, 9.0, 11.0)
        };
        assert_eq!(
            Series::new(BarSize::M1, vec![good, bad]),
            Err(SeriesError::InvalidBar {
                index: 1,
                error: BarError::NotPositiveFinite(Field::Open)
            })
        );
    }

    #[test]
    fn bar_size_round_trip() {
        for size in BarSize::ALL {
            assert_eq!(size.as_str().parse::<BarSize>(), Ok(size));
        }
        for size in BarSize::ALL {
            assert_eq!(size.label().parse::<BarSize>(), Ok(size));
        }
        assert_eq!(BarSize::M15.seconds(), 900);
        assert_eq!(BarSize::H1.seconds(), 3600);
        assert_eq!(BarSize::H4.seconds(), 14_400);
        assert_eq!(BarSize::W1.seconds(), 604_800);
        assert!(
            BarSize::ALL
                .windows(2)
                .all(|w| w[0].seconds() < w[1].seconds())
        );
        assert_eq!(
            BarSize::ALL.iter().filter(|s| s.is_dated()).count(),
            2,
            "Tag und Woche"
        );
        assert!("1M".parse::<BarSize>().is_err());
        assert!("2h".parse::<BarSize>().is_err());
    }
}
