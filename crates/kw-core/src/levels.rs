//! Sitzungsgrenzen (Session-Breaks) und automatische Schlüssel-Niveaus
//! (Hoch, Tief und Schluss des Vortags, Hoch und Tief der Vorbörse bzw. der
//! Nacht), rein. „Vortag“ ist die letzte beendete Sitzung vor der laufenden;
//! vor der Eröffnung also schon der Tag der letzten Kerze.
//!
//! Alle Niveaus werden ausschließlich aus der vorhandenen Kerzenreihe und der
//! Sitzungsregel ([`SessionRule`]) abgeleitet — ohne zusätzliche IB-Abfragen.

use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

use crate::bar::{Bar, BarSize};
use crate::indicators::SessionRule;
use crate::instrument::InstrumentKind;
use crate::price_lines::{LineKind, PriceLine};

/// Zeitstempel (Unix-Sekunden) jeder Kerze, die eine neue Handelssitzung
/// beginnt (nur für Intraday-Reihen; bei `1D`/`1W` leer).
pub fn session_break_times(bars: &[Bar], rule: &SessionRule) -> Vec<i64> {
    if !rule.intraday || bars.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut prev = rule.session_key(bars[0].time);
    for b in &bars[1..] {
        let cur = rule.session_key(b.time);
        if cur.is_some() && cur != prev {
            out.push(b.time);
        }
        prev = cur;
    }
    out
}

/// Fügt ein Preisniveau in `items` ein oder verschmilzt seinen Namen mit
/// einem bereits vorhandenen Niveau auf demselben Kurs, damit identische
/// Preise nicht doppelt übereinander gezeichnet werden: `Vortag
/// Hoch/Schluss`, sonst als eigener Teil des Linientexts (`Vortag Hoch ·
/// Vorbörse Hoch`), den die Fläche bei wenig Platz weglässt.
fn push_level(items: &mut Vec<(f64, String)>, price: f64, session: &str, value: &str) {
    if !price.is_finite() {
        return;
    }
    if let Some((_, text)) = items.iter_mut().find(|(p, _)| (*p - price).abs() <= 1e-9) {
        match text
            .rsplit(" · ")
            .next()
            .and_then(|l| l.strip_prefix(session))
        {
            Some(values) if values.trim_start().split('/').any(|v| v == value) => {}
            Some(_) => *text = format!("{text}/{value}"),
            None => *text = format!("{text} · {session} {value}"),
        }
    } else {
        items.push((price, format!("{session} {value}")));
    }
}

/// Automatische Sitzungs-Referenzlinien für eine Reihe:
/// - `Vortag Hoch`, `Tief`, `Schluss`: der unmittelbar vorherigen
///   Handelssitzung (bei `1D` die letzte Tageskerze vor dem laufenden Tag, bei
///   Intraday über [`SessionRule`]; bei `1W` leer). Bei US-Aktien zählt auch
///   mit Vor- und Nachbörse nur der reguläre Handel;
/// - `Vorbörse Hoch`, `Tief`: Vorbörsen-Hoch und -Tief (`< 09:30 America/New_York`) der
///   laufenden Sitzung bei US-Aktien mit aktivem ETH;
/// - `Nacht Hoch`, `Tief`: Overnight-Hoch und -Tief (`17:00–08:30 America/Chicago`)
///   der laufenden Sitzung bei US-Futures.
///
/// `now` ist die Uhrzeit (Unix-Sekunden) bei einem Live-Chart. Ohne sie gilt
/// die Sitzung der letzten Kerze als laufend. `covered` ist die Zeit, bis zu
/// der die Kerzen den Handel sicher abdecken: Reißt die Reihe mitten in einer
/// Sitzung ab (Cache von vormittags, getrennte Verbindung), gibt es am
/// nächsten Tag keinen „Vortag“, statt ihren letzten Kurs als Schluss zu
/// zeigen.
pub fn key_levels(
    bars: &[Bar],
    bar_size: BarSize,
    kind: InstrumentKind,
    zone: &TimeZone,
    extended_hours: bool,
    now: Option<i64>,
    covered: Option<i64>,
) -> Vec<PriceLine> {
    let Some(last) = bars.last().filter(|_| bar_size != BarSize::W1) else {
        return Vec::new();
    };
    let mut items: Vec<(f64, String)> = Vec::new();
    let rule = SessionRule::new(kind, zone.clone(), bar_size);
    let now_key = now.and_then(|t| rule.session_key(t));

    if bar_size == BarSize::D1 {
        // Tageskerzen tragen ihr Datum als Mitternacht der Börsenzone.
        let dated = SessionRule {
            zone: zone.clone(),
            start: 0,
            intraday: false,
        };
        let last_key = dated.session_key(last.time);
        let over = now_key > last_key;
        if over && !last_key.is_some_and(|k| session_over(&rule, kind, zone, k, covered)) {
            return Vec::new();
        }
        let Some(prev) = bars.len().checked_sub(if over { 1 } else { 2 }) else {
            return Vec::new();
        };
        let prev = &bars[prev];
        push_level(&mut items, prev.high, "Vortag", "Hoch");
        push_level(&mut items, prev.low, "Vortag", "Tief");
        push_level(&mut items, prev.close, "Vortag", "Schluss");
    } else {
        let Some(last_key) = rule.session_key(last.time) else {
            return Vec::new();
        };
        // Vor der Eröffnung und am Wochenende gehört die letzte Kerze schon
        // zum Vortag, die laufende Sitzung hat noch keine.
        let cur_key = now_key.map_or(last_key, |k| k.max(last_key));
        let bar_secs = bar_size.seconds();

        // 1) Vorherige Handelssitzung (Vortag).
        let cur_start = bars
            .iter()
            .rposition(|b| rule.session_key(b.time) != Some(cur_key))
            .map_or(0, |i| i + 1);
        let known = cur_key == last_key || session_over(&rule, kind, zone, last_key, covered);
        // Mit Vor- und Nachbörse zählt für den Vortag trotzdem nur der
        // reguläre Handel, wie ohne sie: Sonst wäre sein Schluss der letzte
        // Kurs am Abend.
        let regular_only = kind == InstrumentKind::Stock
            && extended_hours
            && zone.iana_name() == Some("America/New_York");
        let part = |b: &Bar| match regular_only {
            true => regular_part(b.time, bar_secs, zone),
            false => Part::Inside,
        };
        // Am Sonntagabend handeln US-Aktien nur außerhalb der regulären Zeit:
        // Vortag am Montag ist deshalb der Freitag.
        let prev_end = bars[..cur_start]
            .iter()
            .rposition(|b| !matches!(part(b), Part::Outside))
            .map_or(0, |i| i + 1);
        if known
            && prev_end > 0
            && let Some(prev_key) = rule.session_key(bars[prev_end - 1].time)
        {
            let mut hi = f64::NEG_INFINITY;
            let mut lo = f64::INFINITY;
            // Kerzen über die Grenze der regulären Zeit (1h 09:00–10:00)
            // enthalten Kurse von beiden Seiten.
            let mut mixed = (f64::NEG_INFINITY, f64::INFINITY);
            let mut close = None;
            let mut prev_start = prev_end;
            for i in (0..prev_end).rev() {
                let b = &bars[i];
                if rule.session_key(b.time) != Some(prev_key) {
                    break;
                }
                prev_start = i;
                match part(b) {
                    Part::Inside => {
                        hi = hi.max(b.high);
                        lo = lo.min(b.low);
                        close.get_or_insert(Some(b.close));
                    }
                    Part::Across => {
                        mixed = (mixed.0.max(b.high), mixed.1.min(b.low));
                        close.get_or_insert(None);
                    }
                    Part::Outside => {}
                }
            }
            // Volle Sitzungs-Extrema (Vortag Hoch und Tief) nur veröffentlichen, wenn
            // die vorherige Sitzung vollständig in `bars` liegt (entweder es
            // gibt mindestens eine Kerze aus einer noch früheren Sitzung oder
            // `bars[0]` beginnt am bekannten Sitzungsanfang) und keine Kerze
            // über die Grenze der regulären Zeit sie in Frage stellt. Der
            // Schluss (Kurs der letzten Kerze) ist davon unabhängig.
            let prev_complete = prev_start > 0
                || starts_at_session_open(
                    bars[0].time,
                    kind,
                    zone,
                    extended_hours && !regular_only,
                );
            if prev_complete && hi.is_finite() && hi >= mixed.0 {
                push_level(&mut items, hi, "Vortag", "Hoch");
            }
            if prev_complete && lo.is_finite() && lo <= mixed.1 {
                push_level(&mut items, lo, "Vortag", "Tief");
            }
            if let Some(close) = close.flatten() {
                push_level(&mut items, close, "Vortag", "Schluss");
            }
        }

        // 2) Pre-Market (Vorbörse) bei US-Aktien mit ETH oder Overnight
        //    (Nacht) bei US-Futures innerhalb der laufenden Sitzung.
        //    Überlappt eine aggregierte Kerze (z. B. 1h 09:00–10:00 oder 08:00–09:00)
        //    die Sitzungsgrenze, entfallen diese Extrema statt RTH-Kurse einzumischen.
        let cur_slice = &bars[cur_start..];
        if kind == InstrumentKind::Stock
            && extended_hours
            && zone.iana_name() == Some("America/New_York")
        {
            const RTH_OPEN_MINS: i32 = 9 * 60 + 30;
            let mut pm_hi = f64::NEG_INFINITY;
            let mut pm_lo = f64::INFINITY;
            let mut ambiguous = false;
            for b in cur_slice {
                let (Ok(ts), Ok(end_ts)) = (
                    Timestamp::from_second(b.time),
                    Timestamp::from_second(b.time.saturating_add(bar_secs)),
                ) else {
                    continue;
                };
                let dt = zone.to_datetime(ts);
                let end_dt = zone.to_datetime(end_ts);
                let mins = i32::from(dt.hour()) * 60 + i32::from(dt.minute());
                let end_mins = i32::from(end_dt.hour()) * 60 + i32::from(end_dt.minute());
                if mins < RTH_OPEN_MINS {
                    if end_dt.date() > dt.date() || end_mins > RTH_OPEN_MINS {
                        ambiguous = true;
                        break;
                    }
                    pm_hi = pm_hi.max(b.high);
                    pm_lo = pm_lo.min(b.low);
                }
            }
            if !ambiguous && pm_hi.is_finite() && pm_lo.is_finite() {
                push_level(&mut items, pm_hi, "Vorbörse", "Hoch");
                push_level(&mut items, pm_lo, "Vorbörse", "Tief");
            }
        } else if kind == InstrumentKind::Future
            && matches!(
                zone.iana_name(),
                Some("America/Chicago" | "America/New_York")
            )
            && let Ok(chi) = TimeZone::get("America/Chicago")
        {
            const CASH_OPEN_MINS: i32 = 8 * 60 + 30;
            let mut on_hi = f64::NEG_INFINITY;
            let mut on_lo = f64::INFINITY;
            let mut ambiguous = false;
            for b in cur_slice {
                let (Ok(ts), Ok(end_ts)) = (
                    Timestamp::from_second(b.time),
                    Timestamp::from_second(b.time.saturating_add(bar_secs)),
                ) else {
                    continue;
                };
                let dt = chi.to_datetime(ts);
                let end_dt = chi.to_datetime(end_ts);
                let mins = i32::from(dt.hour()) * 60 + i32::from(dt.minute());
                let end_mins = i32::from(end_dt.hour()) * 60 + i32::from(end_dt.minute());
                if dt.hour() >= 17 {
                    if end_dt.date() > dt.date() && end_mins > CASH_OPEN_MINS {
                        ambiguous = true;
                        break;
                    }
                    on_hi = on_hi.max(b.high);
                    on_lo = on_lo.min(b.low);
                } else if mins < CASH_OPEN_MINS {
                    if end_dt.date() > dt.date() || end_mins > CASH_OPEN_MINS {
                        ambiguous = true;
                        break;
                    }
                    on_hi = on_hi.max(b.high);
                    on_lo = on_lo.min(b.low);
                }
            }
            if !ambiguous && on_hi.is_finite() && on_lo.is_finite() {
                push_level(&mut items, on_hi, "Nacht", "Hoch");
                push_level(&mut items, on_lo, "Nacht", "Tief");
            }
        }
    }

    items
        .into_iter()
        .map(|(price, text)| PriceLine {
            price,
            kind: LineKind::KeyLevel,
            text,
            dashed: true,
        })
        .collect()
}

/// Decken Daten bis `covered` die Sitzung mit der Nummer `key`
/// ([`SessionRule::session_key`]) bis zu ihrem Ende ab? Das Ende kennt die
/// Funktion nur bei US-Märkten; sonst muss schon die nächste Sitzung laufen.
fn session_over(
    rule: &SessionRule,
    kind: InstrumentKind,
    zone: &TimeZone,
    key: i64,
    covered: Option<i64>,
) -> bool {
    let Some(covered) = covered else {
        return false;
    };
    if rule.session_key(covered) > Some(key) {
        return true;
    }
    let date = Span::new()
        .try_days(key)
        .and_then(|days| jiff::civil::date(1970, 1, 1).checked_add(days));
    let Ok(date) = date else {
        return false;
    };
    let us = matches!(
        zone.iana_name(),
        Some("America/New_York" | "America/Chicago")
    );
    if !us && kind != InstrumentKind::Future {
        return false;
    }
    let hour = if kind == InstrumentKind::Stock && crate::weekend::is_us_early_close_day(date) {
        13
    } else {
        16
    };
    rule.zone
        .to_timestamp(date.at(hour, 0, 0, 0))
        .is_ok_and(|end| covered >= end.as_second())
}

/// Beginn der nächsten Sitzung nach `now` (Unix-Sekunden): Dann wechselt der
/// „Vortag“, auch ohne neue Kerze.
pub fn next_session_start(kind: InstrumentKind, zone: &TimeZone, now: i64) -> Option<i64> {
    let rule = SessionRule::new(kind, zone.clone(), BarSize::M1);
    let local = rule.zone.to_datetime(Timestamp::from_second(now).ok()?);
    let start = |date: jiff::civil::Date| {
        let hour = i8::try_from(rule.start / 3600).ok()?;
        let at = rule.zone.to_timestamp(date.at(hour, 0, 0, 0)).ok()?;
        Some(at.as_second()).filter(|t| *t > now)
    };
    start(local.date()).or_else(|| start(local.date().tomorrow().ok()?))
}

/// Lage einer Kerze zur regulären US-Handelszeit.
enum Part {
    Inside,
    /// Beginnt oder endet außerhalb.
    Across,
    Outside,
}

/// Lage der Kerze ab `time` zu 09:30 bis 16:00 New York (13:00 an
/// verkürzten Tagen).
fn regular_part(time: i64, bar_secs: i64, zone: &TimeZone) -> Part {
    let Ok(ts) = Timestamp::from_second(time) else {
        return Part::Outside;
    };
    let dt = zone.to_datetime(ts);
    let close = if crate::weekend::is_us_early_close_day(dt.date()) {
        13 * 60
    } else {
        16 * 60
    };
    let open = 9 * 60 + 30;
    let start = i64::from(dt.hour()) * 60 + i64::from(dt.minute());
    let end = start + bar_secs / 60;
    if start >= open && end <= close {
        Part::Inside
    } else if start < close && end > open {
        Part::Across
    } else {
        Part::Outside
    }
}

/// Prüft, ob die allererste geladene Kerze (`bars[0]`) am regulären bzw.
/// bekannten Beginn einer US-Sitzung steht (für 2-Tages-Ausschnitte ohne
/// noch ältere Vorgängersitzung).
fn starts_at_session_open(
    first_time: i64,
    kind: InstrumentKind,
    zone: &TimeZone,
    extended_hours: bool,
) -> bool {
    let Ok(ts) = Timestamp::from_second(first_time) else {
        return false;
    };
    match kind {
        InstrumentKind::Future
            if matches!(
                zone.iana_name(),
                Some("America/Chicago" | "America/New_York")
            ) =>
        {
            TimeZone::get("America/Chicago").is_ok_and(|chi| {
                let dt = chi.to_datetime(ts);
                dt.hour() == 17 && dt.minute() == 0
            })
        }
        InstrumentKind::Stock | InstrumentKind::Index
            if zone.iana_name() == Some("America/New_York") =>
        {
            let dt = zone.to_datetime(ts);
            let mins = i32::from(dt.hour()) * 60 + i32::from(dt.minute());
            if kind == InstrumentKind::Stock && extended_hours {
                mins <= 4 * 60
            } else {
                mins <= 9 * 60 + 30
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> i64 {
        s.parse::<Timestamp>().unwrap().as_second()
    }

    fn bar(time: i64, open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time,
            open,
            high,
            low,
            close,
            volume: 100.0,
        }
    }

    #[test]
    fn intraday_stock_key_levels_compute_prev_day_and_premarket() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let bars = vec![
            // Früherer Handelstag (beweist vollständige Vortagessitzung)
            bar(ts("2026-12-04T20:55:00Z"), 495.0, 496.0, 494.0, 495.5),
            // Vortag Mo 2026-12-07
            bar(ts("2026-12-07T14:30:00Z"), 500.0, 505.0, 498.0, 502.0),
            bar(ts("2026-12-07T20:55:00Z"), 502.0, 504.0, 501.0, 503.0),
            // Heute Di 2026-12-08 Pre-Market (08:00 EST) + RTH (09:30 EST)
            bar(ts("2026-12-08T13:00:00Z"), 503.0, 507.0, 502.5, 506.0),
            bar(ts("2026-12-08T14:30:00Z"), 506.0, 510.0, 505.0, 509.0),
        ];
        let rule = SessionRule::new(InstrumentKind::Stock, ny.clone(), BarSize::M5);
        assert_eq!(
            session_break_times(&bars, &rule),
            vec![bars[1].time, bars[3].time]
        );

        let lvls = key_levels(
            &bars,
            BarSize::M5,
            InstrumentKind::Stock,
            &ny,
            true,
            None,
            None,
        );
        let find = |name: &str| lvls.iter().find(|l| l.text == name).map(|l| l.price);
        assert_eq!(find("Vortag Hoch"), Some(505.0));
        assert_eq!(find("Vortag Tief"), Some(498.0));
        assert_eq!(find("Vortag Schluss"), Some(503.0));
        assert_eq!(find("Vorbörse Hoch"), Some(507.0));
        assert_eq!(find("Vorbörse Tief"), Some(502.5));
        assert!(
            lvls.iter()
                .all(|l| l.kind == LineKind::KeyLevel && l.dashed)
        );

        // Ohne ETH keine Vorbörse.
        let rth = key_levels(
            &bars,
            BarSize::M5,
            InstrumentKind::Stock,
            &ny,
            false,
            None,
            None,
        );
        assert!(rth.iter().all(|l| !l.text.contains("Vorbörse")));
    }

    #[test]
    fn futures_key_levels_follow_globex_session_and_overnight_window() {
        let chi = TimeZone::get("America/Chicago").unwrap();
        let bars = vec![
            // Montag-Sitzung (beweist vollständige Dienstag-Sitzung)
            bar(ts("2026-11-30T20:00:00Z"), 5980.0, 5990.0, 5975.0, 5985.0),
            // Dienstag-Sitzung (Di 14:00 CST)
            bar(ts("2026-12-01T20:00:00Z"), 6000.0, 6020.0, 5990.0, 6015.0),
            // Mittwoch-Sitzung beginnt Di 17:00 CST (= 23:00 UTC) → Overnight
            bar(ts("2026-12-01T23:00:00Z"), 6015.0, 6025.0, 6010.0, 6022.0),
            // Mittwoch 08:30 CST (= 14:30 UTC) → reguläre Cash-Zeit (nicht Overnight)
            bar(ts("2026-12-02T14:30:00Z"), 6022.0, 6040.0, 6005.0, 6035.0),
        ];
        let rule = SessionRule::new(InstrumentKind::Future, chi.clone(), BarSize::H1);
        assert_eq!(
            session_break_times(&bars, &rule),
            vec![bars[1].time, bars[2].time]
        );

        let lvls = key_levels(
            &bars,
            BarSize::H1,
            InstrumentKind::Future,
            &chi,
            false,
            None,
            None,
        );
        let find = |name: &str| lvls.iter().find(|l| l.text == name).map(|l| l.price);
        assert_eq!(find("Vortag Hoch"), Some(6020.0));
        assert_eq!(find("Vortag Tief"), Some(5990.0));
        assert_eq!(find("Vortag Schluss"), Some(6015.0));
        assert_eq!(find("Nacht Hoch"), Some(6025.0));
        assert_eq!(find("Nacht Tief"), Some(6010.0));
    }

    #[test]
    fn daily_key_levels_merge_equal_prices_and_weekly_is_empty() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let bars = vec![
            bar(ts("2026-12-07T05:00:00Z"), 100.0, 105.0, 99.0, 105.0), // Schluss == Hoch
            bar(ts("2026-12-08T05:00:00Z"), 105.0, 107.0, 104.0, 106.0),
        ];
        let lvls = key_levels(
            &bars,
            BarSize::D1,
            InstrumentKind::Stock,
            &ny,
            false,
            None,
            None,
        );
        assert_eq!(lvls.len(), 2);
        assert!(
            lvls.iter()
                .any(|l| l.text == "Vortag Hoch/Schluss" && l.price == 105.0)
        );
        assert!(
            lvls.iter()
                .any(|l| l.text == "Vortag Tief" && l.price == 99.0)
        );
        assert!(
            key_levels(
                &bars,
                BarSize::W1,
                InstrumentKind::Stock,
                &ny,
                false,
                None,
                None
            )
            .is_empty()
        );
    }

    #[test]
    fn boundary_straddling_hourly_bars_omit_ambiguous_premarket_and_overnight_levels() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // 1h ETH-Kerze 09:00–10:00 EST überlappt 09:30 → keine verfälschte Vorbörse.
        let eth_h1 = vec![
            bar(ts("2026-12-04T20:00:00Z"), 495.0, 498.0, 494.0, 497.0),
            bar(ts("2026-12-07T15:00:00Z"), 500.0, 505.0, 498.0, 503.0),
            bar(ts("2026-12-08T13:00:00Z"), 503.0, 506.0, 502.0, 505.0), // 08:00–09:00 EST
            bar(ts("2026-12-08T14:00:00Z"), 505.0, 520.0, 504.0, 518.0), // 09:00–10:00 EST (überlappt!)
        ];
        let lvls = key_levels(
            &eth_h1,
            BarSize::H1,
            InstrumentKind::Stock,
            &ny,
            true,
            None,
            None,
        );
        assert!(lvls.iter().any(|l| l.text == "Vortag Hoch"));
        assert!(lvls.iter().all(|l| !l.text.contains("Vorbörse")));

        // 30m ETH-Kerze 09:00–09:30 EST endet exakt an 09:30 → die Vorbörse bleibt exakt.
        let lvls_m30 = key_levels(
            &eth_h1,
            BarSize::M30,
            InstrumentKind::Stock,
            &ny,
            true,
            None,
            None,
        );
        assert!(
            lvls_m30
                .iter()
                .any(|l| l.text == "Vorbörse Hoch" && l.price == 520.0)
        );

        // 1h Future-Kerze 08:00–09:00 CST überlappt 08:30 CST → keine Nacht.
        let chi = TimeZone::get("America/Chicago").unwrap();
        let fut_h1 = vec![
            bar(ts("2026-11-30T20:00:00Z"), 5980.0, 5990.0, 5975.0, 5985.0),
            bar(ts("2026-12-01T20:00:00Z"), 6000.0, 6020.0, 5990.0, 6015.0),
            bar(ts("2026-12-01T23:00:00Z"), 6015.0, 6025.0, 6010.0, 6022.0), // 17:00 CST
            bar(ts("2026-12-02T14:00:00Z"), 6022.0, 6080.0, 6018.0, 6075.0), // 08:00–09:00 CST (überlappt!)
        ];
        let fut_lvls = key_levels(
            &fut_h1,
            BarSize::H1,
            InstrumentKind::Future,
            &chi,
            false,
            None,
            None,
        );
        assert!(fut_lvls.iter().any(|l| l.text == "Vortag Hoch"));
        assert!(fut_lvls.iter().all(|l| !l.text.contains("Nacht")));
    }

    #[test]
    fn partial_prior_session_publishes_pdc_without_incomplete_pdh_pdl() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // Historie beginnt erst um 14:00 EST am Vortag → Morgen-Hoch fehlt:
        // kein unvollständiges Hoch und Tief, aber der Schluss ist exakt bekannt.
        let partial = vec![
            bar(ts("2026-12-07T19:00:00Z"), 500.0, 502.0, 499.0, 501.0), // 14:00 EST
            bar(ts("2026-12-07T20:55:00Z"), 501.0, 503.0, 500.5, 502.5), // 15:55 EST
            bar(ts("2026-12-08T14:30:00Z"), 503.0, 506.0, 502.0, 505.0), // heute 09:30 EST
        ];
        let lvls = key_levels(
            &partial,
            BarSize::M5,
            InstrumentKind::Stock,
            &ny,
            false,
            None,
            None,
        );
        assert!(
            lvls.iter()
                .any(|l| l.text == "Vortag Schluss" && l.price == 502.5)
        );
        assert!(
            lvls.iter()
                .all(|l| l.text != "Vortag Hoch" && l.text != "Vortag Tief"),
            "Teil-Vortag darf kein Hoch und Tief ausgeben: {lvls:?}"
        );
    }

    fn level(lines: &[PriceLine], name: &str) -> Option<f64> {
        lines.iter().find(|l| l.text == name).map(|l| l.price)
    }

    /// Je Handelstag zwei Kerzen (09:30 und 15:55) um den Kurs `p`.
    fn day(date: &str, p: f64) -> [Bar; 2] {
        [
            bar(ts(&format!("{date}T14:30:00Z")), p, p + 1.0, p - 1.0, p),
            bar(ts(&format!("{date}T20:55:00Z")), p, p + 2.0, p - 2.0, p),
        ]
    }

    #[test]
    fn before_the_open_and_on_weekends_the_last_session_is_the_previous_day() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // Donnerstag 100, Freitag 200, Montag 300.
        let mut bars = Vec::new();
        for (d, p) in [
            ("2026-12-03", 100.0),
            ("2026-12-04", 200.0),
            ("2026-12-07", 300.0),
        ] {
            bars.extend(day(d, p));
        }
        let at = |bars: &[Bar], now: &str| {
            let l = key_levels(
                bars,
                BarSize::M5,
                InstrumentKind::Stock,
                &ny,
                false,
                Some(ts(now)),
                Some(ts(now)),
            );
            level(&l, "Vortag Schluss")
        };
        // Montag während und nach dem Handel: Freitag.
        assert_eq!(at(&bars, "2026-12-07T20:57:00Z"), Some(200.0));
        assert_eq!(at(&bars, "2026-12-07T23:00:00Z"), Some(200.0));
        // Dienstag vor der Eröffnung: Montag, mit vollem Hoch und Tief.
        assert_eq!(at(&bars, "2026-12-08T13:00:00Z"), Some(300.0));
        let l = key_levels(
            &bars,
            BarSize::M5,
            InstrumentKind::Stock,
            &ny,
            false,
            Some(ts("2026-12-08T13:00:00Z")),
            Some(ts("2026-12-08T13:00:00Z")),
        );
        assert_eq!(level(&l, "Vortag Hoch"), Some(302.0));
        assert_eq!(level(&l, "Vortag Tief"), Some(298.0));
        // Samstag: Freitag.
        assert_eq!(at(&bars[..4], "2026-12-05T15:00:00Z"), Some(200.0));
        // Eine Uhr hinter der letzten Kerze ändert nichts.
        assert_eq!(at(&bars, "2026-12-01T15:00:00Z"), Some(200.0));
    }

    #[test]
    fn daily_bars_use_the_last_one_until_today_has_its_own() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let bars = [
            bar(ts("2026-12-04T05:00:00Z"), 200.0, 201.0, 199.0, 200.0),
            bar(ts("2026-12-07T05:00:00Z"), 300.0, 301.0, 299.0, 300.0),
        ];
        let close = |kind, zone: &TimeZone, bars: &[Bar], now: &str| {
            let l = key_levels(
                bars,
                BarSize::D1,
                kind,
                zone,
                false,
                Some(ts(now)),
                Some(ts(now)),
            );
            level(&l, "Vortag Schluss")
        };
        let stock = InstrumentKind::Stock;
        assert_eq!(
            close(stock, &ny, &bars, "2026-12-07T18:00:00Z"),
            Some(200.0)
        );
        assert_eq!(
            close(stock, &ny, &bars, "2026-12-08T13:00:00Z"),
            Some(300.0)
        );
        // Futures: ab 17:00 Chicago läuft der nächste Handelstag.
        let chi = TimeZone::get("America/Chicago").unwrap();
        let fut = [
            bar(ts("2026-12-04T06:00:00Z"), 200.0, 201.0, 199.0, 200.0),
            bar(ts("2026-12-07T06:00:00Z"), 300.0, 301.0, 299.0, 300.0),
        ];
        let future = InstrumentKind::Future;
        assert_eq!(
            close(future, &chi, &fut, "2026-12-07T22:30:00Z"),
            Some(200.0)
        );
        assert_eq!(
            close(future, &chi, &fut, "2026-12-07T23:05:00Z"),
            Some(300.0)
        );
    }

    #[test]
    fn after_hours_trades_do_not_move_the_previous_day() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let mut bars = day("2026-12-04", 100.0).to_vec();
        // Montag: Vorbörse 90, regulär 120, nachbörslich 134.
        bars.push(bar(ts("2026-12-07T10:00:00Z"), 90.0, 91.0, 80.0, 90.0));
        bars.extend(day("2026-12-07", 120.0));
        bars.push(bar(ts("2026-12-07T22:00:00Z"), 130.0, 135.0, 130.0, 134.0));
        // Dienstag Vorbörse.
        bars.push(bar(ts("2026-12-08T10:00:00Z"), 133.0, 136.0, 132.0, 133.0));
        let l = key_levels(
            &bars,
            BarSize::M5,
            InstrumentKind::Stock,
            &ny,
            true,
            None,
            None,
        );
        assert_eq!(level(&l, "Vortag Schluss"), Some(120.0));
        assert_eq!(level(&l, "Vortag Hoch"), Some(122.0));
        assert_eq!(level(&l, "Vortag Tief"), Some(118.0));
        assert_eq!(level(&l, "Vorbörse Hoch"), Some(136.0));
    }

    #[test]
    fn sunday_evening_trades_are_no_previous_day() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let mut bars = day("2026-12-03", 90.0).to_vec();
        bars.extend(day("2026-12-04", 100.0));
        // Sonntag 21:00 New York, Montag 01:00.
        bars.push(bar(ts("2026-12-07T02:00:00Z"), 130.0, 131.0, 129.0, 130.0));
        let sunday = bars.clone();
        bars.push(bar(ts("2026-12-07T06:00:00Z"), 132.0, 133.0, 131.0, 132.0));
        for (series, now) in [
            (&sunday, "2026-12-07T02:03:00Z"),
            (&bars, "2026-12-07T06:03:00Z"),
        ] {
            let now = Some(ts(now));
            let l = key_levels(
                series,
                BarSize::M5,
                InstrumentKind::Stock,
                &ny,
                true,
                now,
                now,
            );
            assert_eq!(level(&l, "Vortag Schluss"), Some(100.0));
            assert_eq!(level(&l, "Vortag Hoch"), Some(102.0));
        }
    }

    #[test]
    fn a_bar_across_the_open_only_hides_what_it_could_change() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let hour = |h: u32, o: f64, hi: f64, lo: f64, c: f64| {
            bar(ts(&format!("2026-12-07T{h:02}:00:00Z")), o, hi, lo, c)
        };
        let bars = vec![
            bar(ts("2026-12-04T20:00:00Z"), 100.0, 101.0, 99.0, 100.0),
            // 09:00–10:00: Das Hoch kann aus der Vorbörse stammen.
            hour(14, 100.0, 110.0, 99.0, 105.0),
            hour(15, 105.0, 106.0, 98.0, 104.0),
            hour(20, 104.0, 107.0, 103.0, 106.0),
            hour(21, 106.0, 109.0, 106.0, 108.0),
        ];
        let now = Some(ts("2026-12-08T10:00:00Z"));
        let l = key_levels(
            &bars,
            BarSize::H1,
            InstrumentKind::Stock,
            &ny,
            true,
            now,
            now,
        );
        assert_eq!(level(&l, "Vortag Hoch"), None);
        assert_eq!(level(&l, "Vortag Tief"), Some(98.0));
        assert_eq!(level(&l, "Vortag Schluss"), Some(106.0));
    }

    #[test]
    fn a_session_cut_off_is_no_previous_day() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // Donnerstag 100, Freitag 200; Samstag wieder geöffnet.
        let mut bars = day("2026-12-03", 100.0).to_vec();
        bars.extend(day("2026-12-04", 200.0));
        let dated = [
            bar(ts("2026-12-03T05:00:00Z"), 100.0, 101.0, 99.0, 100.0),
            bar(ts("2026-12-04T05:00:00Z"), 200.0, 201.0, 199.0, 200.0),
        ];
        let stock = InstrumentKind::Stock;
        let saturday = Some(ts("2026-12-05T15:00:00Z"));
        for (covered, want) in [
            // Cache von Freitag 10:00: Der Schluss ist unbekannt.
            (Some("2026-12-04T15:00:00Z"), None),
            (None, None),
            // Bis nach 16:00 dabei, oder seit Samstag verbunden.
            (Some("2026-12-04T21:00:00Z"), Some(200.0)),
            (Some("2026-12-05T14:00:00Z"), Some(200.0)),
        ] {
            let covered = covered.map(ts);
            for (series, size) in [(&bars[..], BarSize::M5), (&dated[..], BarSize::D1)] {
                let l = key_levels(series, size, stock, &ny, false, saturday, covered);
                assert_eq!(level(&l, "Vortag Schluss"), want, "{covered:?} {size}");
            }
        }
        // Am selben Tag ist der Vortag bekannt, gleich wie alt der Cache ist.
        let friday = Some(ts("2026-12-04T18:00:00Z"));
        let l = key_levels(&bars, BarSize::M5, stock, &ny, false, friday, None);
        assert_eq!(level(&l, "Vortag Schluss"), Some(100.0));
    }

    #[test]
    fn the_next_session_starts_at_midnight_or_in_the_afternoon() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let next = |kind, now| next_session_start(kind, &ny, ts(now)).unwrap();
        let stock = InstrumentKind::Stock;
        let midnight = ts("2026-12-08T05:00:00Z");
        assert_eq!(next(stock, "2026-12-07T21:30:00Z"), midnight);
        assert_eq!(next(stock, "2026-12-08T04:59:59Z"), midnight);
        assert_eq!(next(stock, "2026-12-08T05:00:00Z"), midnight + 86_400);
        let future = InstrumentKind::Future;
        let globex = ts("2026-12-07T23:00:00Z");
        assert_eq!(next(future, "2026-12-07T21:30:00Z"), globex);
        assert_eq!(next(future, "2026-12-07T23:00:00Z"), globex + 86_400);
    }
}
