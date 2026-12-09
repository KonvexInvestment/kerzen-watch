//! Jahreseröffnung ([`super::Indicator::YearlyOpen`]), rein.
//!
//! - **Wert je Jahr:** die Eröffnung der ersten Tageskerze im Jahr der
//!   Börsenzeitzone ([`first_bar`]). Tageskerzen von IB tragen Mitternacht
//!   ihres Handelstags in der Börsenzeitzone; eine Futures-Sitzung ab dem
//!   Vorabend hat also schon das neue Datum und zählt, sobald sie begonnen
//!   hat.
//! - **Quelle:** nie die Kerzen des Charts (ein Minutenchart reicht nicht
//!   bis Januar), sondern Tageskerzen von IB, bei Aktien und Indizes nur
//!   regulärer Handel, bei Futures zurückgerechnet wie im fortlaufenden
//!   Chart. Das Laden steht in `kw-ib` (`year_open`), hier nur die Rechnung.
//! - **Linien:** die neueste Jahreseröffnung waagrecht über den ganzen
//!   Chart wie die Schlüssel-Niveaus, beschriftet `YO 2026`, Preis an der
//!   Achse ([`year_open_line`]); vor der ersten Sitzung eines Jahres ist
//!   das noch die des Vorjahres. Jede ältere als Stück über ihr Jahr
//!   ([`crate::studies`], [`split_newest`]).

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::bar::Bar;
use crate::price_lines::{LineKind, PriceLine};

/// Kürzel der Linie.
pub const YEAR_OPEN_TAG: &str = "YO";

/// Jahreseröffnung eines Kontrakts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct YearOpen {
    /// Jahr in der Börsenzeitzone.
    pub year: i16,
    /// Zeit der ersten Tageskerze des Jahres (Unix-Sekunden).
    pub time: i64,
    /// Ihre Eröffnung.
    pub open: f64,
}

impl YearOpen {
    /// Text an der Linie, etwa `YO 2026`.
    pub fn text(&self) -> String {
        format!("{YEAR_OPEN_TAG} {}", self.year)
    }
}

/// Beginn des Jahres `year` in `zone` (1. Januar, 0 Uhr), Unix-Sekunden.
pub fn year_start(year: i16, zone: &TimeZone) -> Option<i64> {
    let midnight = Date::new(year, 1, 1).ok()?.to_datetime(Time::midnight());
    zone.to_timestamp(midnight).ok().map(|t| t.as_second())
}

/// Das Jahr `year` in `zone` als `[Beginn, Beginn des nächsten)`.
pub fn year_span(year: i16, zone: &TimeZone) -> Option<(i64, i64)> {
    Some((
        year_start(year, zone)?,
        year_start(year.checked_add(1)?, zone)?,
    ))
}

/// Jahr der Zeit `time` in `zone`.
pub fn year_of(time: i64, zone: &TimeZone) -> Option<i16> {
    Some(zone.to_datetime(Timestamp::from_second(time).ok()?).year())
}

/// Die erste Kerze (aufsteigend) in `[span.0, span.1)` mit endlicher
/// Eröffnung.
pub fn first_bar(bars: &[Bar], span: (i64, i64)) -> Option<&Bar> {
    let first = bars.partition_point(|b| b.time < span.0);
    bars[first..]
        .iter()
        .take_while(|b| b.time < span.1)
        .find(|b| b.open.is_finite())
}

/// Jahreseröffnungen (aufsteigend nach Jahr) geteilt in die neueste, die
/// über den ganzen Chart steht, und die älteren, die je ein Stück über ihr
/// Jahr bekommen.
pub fn split_newest(opens: &[YearOpen]) -> (Option<&YearOpen>, &[YearOpen]) {
    match opens.split_last() {
        Some((newest, older)) => (Some(newest), older),
        None => (None, &[]),
    }
}

/// Die Linie der neuesten Jahreseröffnung: über die ganze Breite, Text
/// `YO 2026`, der Preis an der Achse.
pub fn year_open_line(o: &YearOpen) -> PriceLine {
    PriceLine {
        price: o.open,
        kind: LineKind::KeyLevel,
        text: o.text(),
        dashed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn eastern() -> TimeZone {
        TimeZone::get("America/New_York").unwrap()
    }

    fn at(y: i16, m: i8, d: i8, h: i8) -> i64 {
        eastern()
            .to_timestamp(date(y, m, d).at(h, 0, 0, 0))
            .unwrap()
            .as_second()
    }

    /// Tageskerze um Mitternacht New York am Tag `y-m-d`.
    fn day(y: i16, m: i8, d: i8, open: f64) -> Bar {
        Bar {
            time: at(y, m, d, 0),
            open,
            high: open + 1.0,
            low: open - 1.0,
            close: open,
            volume: 1.0,
        }
    }

    #[test]
    fn the_first_daily_bar_of_a_year_opens_it() {
        let ny = eastern();
        let bars = [
            day(2025, 12, 30, 90.0),
            day(2025, 12, 31, 91.0),
            day(2026, 1, 2, f64::NAN),
            day(2026, 1, 5, 101.0),
            day(2026, 12, 8, 150.0),
        ];
        let span = year_span(2026, &ny).unwrap();
        assert_eq!(first_bar(&bars, span).map(|b| b.open), Some(101.0));
        assert_eq!(
            first_bar(&bars, year_span(2025, &ny).unwrap()).map(|b| b.open),
            Some(90.0)
        );
        assert_eq!(first_bar(&bars, year_span(2027, &ny).unwrap()), None);
        let o = YearOpen {
            year: 2026,
            time: bars[3].time,
            open: 101.0,
        };
        let line = year_open_line(&o);
        assert_eq!((line.price, line.text.as_str()), (101.0, "YO 2026"));
        assert!(!line.dashed && line.kind == LineKind::KeyLevel);
    }

    #[test]
    fn the_newest_runs_across_the_chart_the_older_ones_get_pieces() {
        let o = |year| YearOpen {
            year,
            time: 0,
            open: 1.0,
        };
        let opens = [o(2024), o(2025), o(2026)];
        let (newest, older) = split_newest(&opens);
        assert_eq!(newest.map(|n| n.year), Some(2026));
        assert_eq!(older, &opens[..2]);
        assert_eq!(split_newest(&[]), (None, &[][..]));
    }

    #[test]
    fn the_year_starts_at_midnight_in_the_exchange_zone() {
        // 31.12. 22 Uhr New York ist in UTC schon der 1.1.
        let ny = eastern();
        assert_eq!(year_of(at(2025, 12, 31, 22), &ny), Some(2025));
        assert_eq!(year_start(2026, &ny), Some(at(2026, 1, 1, 0)));
        assert_eq!(
            year_span(2026, &ny),
            Some((at(2026, 1, 1, 0), at(2027, 1, 1, 0)))
        );
        let chicago = TimeZone::get("America/Chicago").unwrap();
        assert_eq!(
            year_start(2026, &chicago).unwrap() - year_start(2026, &ny).unwrap(),
            3600
        );
    }
}
