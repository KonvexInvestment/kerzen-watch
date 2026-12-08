//! Gemeinsames JSON-Schema der Testdateien.
//!
//! `kw-probe fetch` schreibt Dateien in diesem Schema nach `fixtures/real/`
//! (nur lokal, nie im Repo); die App liest sie ab S2 mit `--file`. Jede
//! Änderung am Schema erhöht [`SCHEMA_VERSION`].

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::bar::{Bar, BarSize, Series, SeriesError};
use crate::instrument::Instrument;
use crate::schedule::TradingSchedule;

/// Aktuelle Version des Schemas.
pub const SCHEMA_VERSION: u32 = 1;

/// Inhalt einer Testdatei.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fixture {
    pub schema_version: u32,
    pub instrument: Instrument,
    pub bar_size: BarSize,
    /// Datenart der Abfrage, in M1 immer `TRADES`.
    pub what_to_show: String,
    /// `true` = nur reguläre Handelszeit (Aktien), `false` = volle Zeit (Futures).
    pub use_rth: bool,
    /// Angefragtes Ende in UTC-Sekunden; `None` heißt „jetzt“.
    pub requested_end: Option<i64>,
    /// Angefragte Dauer im IB-Format, etwa `2 D`.
    pub duration: String,
    /// Zeitpunkt der Abfrage in UTC-Sekunden.
    pub fetched_at: i64,
    /// Zahl der Kerzen, die die Prüfregeln verletzt haben und fehlen.
    pub rejected_bars: u32,
    pub bars: Vec<Bar>,
    /// Handelszeitplan, nur mit `--schedule`.
    pub schedule: Option<TradingSchedule>,
}

/// Fehler beim Lesen einer Testdatei.
#[derive(Debug)]
pub enum FixtureError {
    Json(serde_json::Error),
    WrongVersion {
        found: u32,
        expected: u32,
    },
    Series(SeriesError),
    /// conId außerhalb des IB-Bereichs, unbrauchbarer minTick oder
    /// unbekannte Zeitzone.
    Instrument(String),
    /// Ein Preis der Reihe wäre an der Achse länger als
    /// [`crate::chart::MAX_PRICE_CHARS`] Zeichen und würde abgeschnitten
    /// (Codex S4 R1).
    PriceTooLong {
        chars: usize,
    },
    /// Ein Preis hat mehr Stellen, als ein `f64` trägt; die Anzeige könnte
    /// ihn nicht wie in der Datei zeigen (Codex S4 R3). IB liefert Preise
    /// als `f64`, kw-probe schreibt ihre kürzeste Darstellung.
    PriceNotExact {
        index: usize,
        field: &'static str,
        text: String,
    },
}

impl fmt::Display for FixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FixtureError::Json(e) => write!(f, "kein gültiges JSON nach Schema: {e}"),
            FixtureError::WrongVersion { found, expected } => {
                write!(f, "Schema-Version {found}, erwartet {expected}")
            }
            FixtureError::Series(e) => write!(f, "Kerzen ungültig: {e}"),
            FixtureError::Instrument(e) => write!(f, "Instrument ungültig: {e}"),
            FixtureError::PriceTooLong { chars } => write!(
                f,
                "Preise mit {chars} Zeichen passen nicht auf die Preisachse (höchstens {})",
                crate::chart::MAX_PRICE_CHARS
            ),
            // Ohne den Preis selbst: Fehlertexte landen auf der Konsole
            // (Codex S5 R3); der Wert steht in der Datei.
            FixtureError::PriceNotExact { index, field, .. } => write!(
                f,
                "Kerze {index}: {field} hat mehr Stellen, als ein f64 trägt"
            ),
        }
    }
}

impl std::error::Error for FixtureError {}

impl Fixture {
    /// Liest eine Testdatei und prüft Version und Kerzen.
    pub fn from_json(text: &str) -> Result<Fixture, FixtureError> {
        // Erst nur die Version lesen, damit eine fremde Version eine klare
        // Meldung ergibt statt eines Feldfehlers.
        #[derive(Deserialize)]
        struct VersionOnly {
            schema_version: u32,
        }
        let version: VersionOnly = serde_json::from_str(text).map_err(FixtureError::Json)?;
        if version.schema_version != SCHEMA_VERSION {
            return Err(FixtureError::WrongVersion {
                found: version.schema_version,
                expected: SCHEMA_VERSION,
            });
        }
        let fixture: Fixture = serde_json::from_str(text).map_err(FixtureError::Json)?;
        fixture
            .instrument
            .validate()
            .map_err(FixtureError::Instrument)?;
        fixture.series().map_err(FixtureError::Series)?;
        let tick = crate::decimal::Tick::of(fixture.instrument.min_tick);
        let chars = crate::chart::price_chars(&fixture.bars, tick);
        if chars > crate::chart::MAX_PRICE_CHARS {
            return Err(FixtureError::PriceTooLong { chars });
        }
        check_exact(text, &fixture.bars)?;
        Ok(fixture)
    }

    /// Schreibt die Datei als gut lesbares JSON.
    pub fn to_json_pretty(&self) -> String {
        // Serialisieren kann hier nicht scheitern: alle Felder sind einfache
        // Werte, Schlüssel sind Zeichenketten.
        serde_json::to_string_pretty(self).expect("Fixture ist immer serialisierbar")
    }

    /// Geprüfte Reihe aus den Kerzen der Datei.
    pub fn series(&self) -> Result<Series, SeriesError> {
        Series::new(self.bar_size, self.bars.clone())
    }
}

/// Jeder Preistext der Datei ist genau der gelesene `f64`. Gelesen wird der
/// Text je Feld über serde (`RawValue`), also auch mit Leerraum oder
/// Escapes in den Schlüsseln.
fn check_exact(text: &str, bars: &[Bar]) -> Result<(), FixtureError> {
    use serde_json::value::RawValue;
    #[derive(Deserialize)]
    struct RawBar {
        open: Box<RawValue>,
        high: Box<RawValue>,
        low: Box<RawValue>,
        close: Box<RawValue>,
    }
    #[derive(Deserialize)]
    struct RawBars {
        bars: Vec<RawBar>,
    }
    let raw: RawBars = serde_json::from_str(text).map_err(FixtureError::Json)?;
    for (index, (r, b)) in raw.bars.iter().zip(bars).enumerate() {
        let fields = [
            ("open", &r.open, b.open),
            ("high", &r.high, b.high),
            ("low", &r.low, b.low),
            ("close", &r.close, b.close),
        ];
        for (field, t, x) in fields {
            if !crate::decimal::is_exact(t.get(), x) {
                return Err(FixtureError::PriceNotExact {
                    index,
                    field,
                    text: t.get().to_string(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instrument::InstrumentKind;
    use crate::schedule::Session;

    fn sample() -> Fixture {
        Fixture {
            schema_version: SCHEMA_VERSION,
            instrument: Instrument {
                con_id: 1,
                kind: InstrumentKind::Future,
                symbol: "TEST".into(),
                local_symbol: "TESTZ6".into(),
                exchange: "XCHG".into(),
                primary_exchange: None,
                trading_class: "TEST".into(),
                currency: "USD".into(),
                multiplier: Some(50.0),
                min_tick: 0.1,
                time_zone: "US/Central".into(),
                contract_month: Some("202612".into()),
                last_trade_date: Some(jiff::civil::date(2026, 12, 18)),
                liquid_hours: None,
                trading_hours: None,
            },
            bar_size: BarSize::M5,
            what_to_show: "TRADES".into(),
            use_rth: false,
            requested_end: None,
            duration: "10 D".into(),
            fetched_at: 1_800_000_000,
            rejected_bars: 0,
            bars: vec![
                Bar {
                    time: 1_799_999_400,
                    open: 10.0,
                    high: 10.5,
                    low: 9.9,
                    close: 10.2,
                    volume: 0.0,
                },
                Bar {
                    time: 1_799_999_700,
                    open: 10.2,
                    high: 10.3,
                    low: 10.0,
                    close: 10.0,
                    volume: 0.0,
                },
            ],
            schedule: Some(TradingSchedule {
                time_zone: "US/Central".into(),
                sessions: vec![Session {
                    ref_date: jiff::civil::date(2026, 11, 30),
                    start: 1_799_000_000,
                    end: 1_799_082_800,
                }],
            }),
        }
    }

    #[test]
    fn round_trip() {
        let f = sample();
        let text = f.to_json_pretty();
        assert!(
            text.contains("\"last_trade_date\": \"2026-12-18\""),
            "{text}"
        );
        assert!(text.contains("\"bar_size\": \"5m\""), "{text}");
        assert_eq!(Fixture::from_json(&text).unwrap(), f);
    }

    #[test]
    fn wrong_version_is_named() {
        let text = sample()
            .to_json_pretty()
            .replace("\"schema_version\": 1", "\"schema_version\": 99");
        match Fixture::from_json(&text) {
            Err(FixtureError::WrongVersion {
                found: 99,
                expected: SCHEMA_VERSION,
            }) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn invalid_bars_are_rejected_on_load() {
        let mut f = sample();
        f.bars[1].low = 11.0; // Low über Open und Close
        match Fixture::from_json(&f.to_json_pretty()) {
            Err(FixtureError::Series(SeriesError::InvalidBar { index: 1, .. })) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nan_cannot_be_smuggled_in_via_json() {
        // JSON kennt kein NaN; serde_json schreibt NaN als null, und null
        // lässt sich nicht als f64 lesen.
        let mut f = sample();
        f.bars[0].open = f64::NAN;
        assert!(Fixture::from_json(&f.to_json_pretty()).is_err());
    }

    #[test]
    fn impossible_con_id_or_zone_is_rejected_on_load() {
        for con_id in [0, -5, i64::from(i32::MAX) + 1] {
            let mut f = sample();
            f.instrument.con_id = con_id;
            assert!(
                matches!(
                    Fixture::from_json(&f.to_json_pretty()),
                    Err(FixtureError::Instrument(_))
                ),
                "{con_id}"
            );
        }
        let mut f = sample();
        f.instrument.time_zone = "Mars/Olympus".into();
        assert!(matches!(
            Fixture::from_json(&f.to_json_pretty()),
            Err(FixtureError::Instrument(_))
        ));
    }

    #[test]
    fn prices_too_long_for_the_axis_are_rejected_on_load() {
        // Codex S4 R1: Bei 10³⁰ verlöre die Achse Stellen.
        let mut f = sample();
        for b in &mut f.bars {
            (b.open, b.high, b.low, b.close) = (1e30, 1e30, 1e30, 1e30);
        }
        match Fixture::from_json(&f.to_json_pretty()) {
            Err(FixtureError::PriceTooLong { chars }) => assert!(chars > 24),
            other => panic!("{other:?}"),
        }
        let mut f = sample();
        f.instrument.min_tick = 1e-20;
        assert!(matches!(
            Fixture::from_json(&f.to_json_pretty()),
            Err(FixtureError::Instrument(_))
        ));
    }

    #[test]
    fn prices_with_more_digits_than_f64_are_rejected() {
        // Codex S4 R3: 10.0000000849999999 würde als 10.000000085 gelesen und
        // auf 8 Stellen zu …09 statt …08 gerundet.
        let text = sample().to_json_pretty();
        let open = serde_json::to_string(&sample().bars[0].open).unwrap();
        let first_open = format!("\"open\": {open},");
        assert!(text.contains(&first_open), "{text}");
        let long = text.replacen(&first_open, "\"open\": 10.0000000849999999,", 1);
        match Fixture::from_json(&long) {
            Err(FixtureError::PriceNotExact {
                index: 0,
                field: "open",
                text,
            }) => {
                assert_eq!(text, "10.0000000849999999");
            }
            other => panic!("{other:?}"),
        }
        // Escapes im Schlüssel und andere Schreibweisen desselben Werts gehen.
        let escaped = text.replacen(
            &first_open,
            &format!("\"op\\u0065n\" : {:e},", sample().bars[0].open),
            1,
        );
        assert!(Fixture::from_json(&escaped).is_ok(), "{escaped}");
    }

    #[test]
    fn prices_are_read_exactly() {
        // float_roundtrip (Codex S4 R1): serde_json liest jede Zahl als den
        // nächstgelegenen f64, wie `str::parse`; ohne die Eigenschaft liegt
        // es bei langen Zahlen gelegentlich eine Stelle daneben.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let int = state % 1_000_000;
            let frac = (state >> 20) % 100_000_000_000;
            let text = format!("{int}.{frac:011}");
            let via_serde: f64 = serde_json::from_str(&text).unwrap();
            assert_eq!(via_serde, text.parse::<f64>().unwrap(), "{text}");
        }
    }
}
