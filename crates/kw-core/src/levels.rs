//! Sitzungsgrenzen (Session-Breaks) und automatische Schlüssel-Niveaus
//! (`PDH`, `PDL`, `PDC`, `PMH`/`PML`, `ONH`/`ONL`), rein.
//!
//! Alle Niveaus werden ausschließlich aus der vorhandenen Kerzenreihe und der
//! Sitzungsregel ([`SessionRule`]) abgeleitet — ohne zusätzliche IB-Abfragen.

use jiff::Timestamp;
use jiff::tz::TimeZone;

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

/// Fügt ein Preisniveau in `items` ein oder verschmilzt das Kürzel mit einem
/// bereits vorhandenen Niveau auf demselben Kurs (z. B. `PDH/PDC`), damit
/// identische Preise nicht doppelt übereinander gezeichnet werden.
fn push_level(items: &mut Vec<(f64, String)>, price: f64, label: &str) {
    if !price.is_finite() {
        return;
    }
    if let Some((_, text)) = items.iter_mut().find(|(p, _)| (*p - price).abs() <= 1e-9) {
        if !text.split('/').any(|part| part == label) {
            text.push('/');
            text.push_str(label);
        }
    } else {
        items.push((price, label.to_owned()));
    }
}

/// Automatische Sitzungs-Referenzlinien für eine Reihe:
/// - `PDH`, `PDL`, `PDC`: Hoch, Tief und Schluss der unmittelbar vorherigen
///   Handelssitzung (bei `1D` die vorletzte Tageskerze, bei Intraday über
///   [`SessionRule`]; bei `1W` leer);
/// - `PMH`, `PML`: Vorbörsen-Hoch und -Tief (`< 09:30 America/New_York`) der
///   laufenden Sitzung bei US-Aktien mit aktivem ETH;
/// - `ONH`, `ONL`: Overnight-Hoch und -Tief (`17:00–08:30 America/Chicago`)
///   der laufenden Sitzung bei US-Futures.
pub fn key_levels(
    bars: &[Bar],
    bar_size: BarSize,
    kind: InstrumentKind,
    zone: &TimeZone,
    extended_hours: bool,
) -> Vec<PriceLine> {
    if bars.len() < 2 || bar_size == BarSize::W1 {
        return Vec::new();
    }
    let mut items: Vec<(f64, String)> = Vec::new();

    if bar_size == BarSize::D1 {
        let prev = &bars[bars.len() - 2];
        push_level(&mut items, prev.high, "PDH");
        push_level(&mut items, prev.low, "PDL");
        push_level(&mut items, prev.close, "PDC");
    } else {
        let rule = SessionRule::new(kind, zone.clone(), bar_size);
        let Some(cur_key) = rule.session_key(bars[bars.len() - 1].time) else {
            return Vec::new();
        };

        // 1) Vorherige Handelssitzung (PDH / PDL / PDC).
        let mut cur_start = bars.len();
        for i in (0..bars.len()).rev() {
            if rule.session_key(bars[i].time) == Some(cur_key) {
                cur_start = i;
            } else {
                break;
            }
        }
        if cur_start > 0
            && let Some(prev_key) = rule.session_key(bars[cur_start - 1].time)
        {
            let mut prev_hi = f64::NEG_INFINITY;
            let mut prev_lo = f64::INFINITY;
            let prev_close = bars[cur_start - 1].close;
            let mut prev_start = cur_start;
            for i in (0..cur_start).rev() {
                let b = &bars[i];
                if rule.session_key(b.time) != Some(prev_key) {
                    break;
                }
                prev_start = i;
                prev_hi = prev_hi.max(b.high);
                prev_lo = prev_lo.min(b.low);
            }
            // Volle Sitzungs-Extrema (`PDH`/`PDL`) nur veröffentlichen, wenn
            // die vorherige Sitzung vollständig in `bars` liegt (entweder es
            // gibt mindestens eine Kerze aus einer noch früheren Sitzung oder
            // `bars[0]` beginnt am bekannten Sitzungsanfang). `PDC` (Schluss
            // der letzten Kerze) ist stets exakt bekannt.
            let prev_complete =
                prev_start > 0 || starts_at_session_open(bars[0].time, kind, zone, extended_hours);
            if prev_complete && prev_hi.is_finite() && prev_lo.is_finite() {
                push_level(&mut items, prev_hi, "PDH");
                push_level(&mut items, prev_lo, "PDL");
            }
            push_level(&mut items, prev_close, "PDC");
        }

        // 2) Pre-Market (PMH / PML) bei US-Aktien mit ETH oder Overnight
        //    (ONH / ONL) bei US-Futures innerhalb der laufenden Sitzung.
        //    Überlappt eine aggregierte Kerze (z. B. 1h 09:00–10:00 oder 08:00–09:00)
        //    die Sitzungsgrenze, entfallen diese Extrema statt RTH-Kurse einzumischen.
        let cur_slice = &bars[cur_start..];
        let bar_secs = bar_size.seconds();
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
                push_level(&mut items, pm_hi, "PMH");
                push_level(&mut items, pm_lo, "PML");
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
                push_level(&mut items, on_hi, "ONH");
                push_level(&mut items, on_lo, "ONL");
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

        let lvls = key_levels(&bars, BarSize::M5, InstrumentKind::Stock, &ny, true);
        let find = |name: &str| lvls.iter().find(|l| l.text == name).map(|l| l.price);
        assert_eq!(find("PDH"), Some(505.0));
        assert_eq!(find("PDL"), Some(498.0));
        assert_eq!(find("PDC"), Some(503.0));
        assert_eq!(find("PMH"), Some(507.0));
        assert_eq!(find("PML"), Some(502.5));
        assert!(
            lvls.iter()
                .all(|l| l.kind == LineKind::KeyLevel && l.dashed)
        );

        // Ohne ETH kein PMH/PML.
        let rth = key_levels(&bars, BarSize::M5, InstrumentKind::Stock, &ny, false);
        assert!(rth.iter().all(|l| !l.text.contains("PM")));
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

        let lvls = key_levels(&bars, BarSize::H1, InstrumentKind::Future, &chi, false);
        let find = |name: &str| lvls.iter().find(|l| l.text == name).map(|l| l.price);
        assert_eq!(find("PDH"), Some(6020.0));
        assert_eq!(find("PDL"), Some(5990.0));
        assert_eq!(find("PDC"), Some(6015.0));
        assert_eq!(find("ONH"), Some(6025.0));
        assert_eq!(find("ONL"), Some(6010.0));
    }

    #[test]
    fn daily_key_levels_merge_equal_prices_and_weekly_is_empty() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let bars = vec![
            bar(ts("2026-12-07T05:00:00Z"), 100.0, 105.0, 99.0, 105.0), // Schluss == Hoch
            bar(ts("2026-12-08T05:00:00Z"), 105.0, 107.0, 104.0, 106.0),
        ];
        let lvls = key_levels(&bars, BarSize::D1, InstrumentKind::Stock, &ny, false);
        assert_eq!(lvls.len(), 2);
        assert!(lvls.iter().any(|l| l.text == "PDH/PDC" && l.price == 105.0));
        assert!(lvls.iter().any(|l| l.text == "PDL" && l.price == 99.0));
        assert!(key_levels(&bars, BarSize::W1, InstrumentKind::Stock, &ny, false).is_empty());
    }

    #[test]
    fn boundary_straddling_hourly_bars_omit_ambiguous_premarket_and_overnight_levels() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // 1h ETH-Kerze 09:00–10:00 EST überlappt 09:30 → kein kontaminiertes PMH/PML.
        let eth_h1 = vec![
            bar(ts("2026-12-04T20:00:00Z"), 495.0, 498.0, 494.0, 497.0),
            bar(ts("2026-12-07T15:00:00Z"), 500.0, 505.0, 498.0, 503.0),
            bar(ts("2026-12-08T13:00:00Z"), 503.0, 506.0, 502.0, 505.0), // 08:00–09:00 EST
            bar(ts("2026-12-08T14:00:00Z"), 505.0, 520.0, 504.0, 518.0), // 09:00–10:00 EST (überlappt!)
        ];
        let lvls = key_levels(&eth_h1, BarSize::H1, InstrumentKind::Stock, &ny, true);
        assert!(lvls.iter().any(|l| l.text == "PDH"));
        assert!(lvls.iter().all(|l| !l.text.contains("PM")));

        // 30m ETH-Kerze 09:00–09:30 EST endet exakt an 09:30 → PMH/PML bleibt exakt.
        let lvls_m30 = key_levels(&eth_h1, BarSize::M30, InstrumentKind::Stock, &ny, true);
        assert!(lvls_m30.iter().any(|l| l.text == "PMH" && l.price == 520.0));

        // 1h Future-Kerze 08:00–09:00 CST überlappt 08:30 CST → kein ONH/ONL.
        let chi = TimeZone::get("America/Chicago").unwrap();
        let fut_h1 = vec![
            bar(ts("2026-11-30T20:00:00Z"), 5980.0, 5990.0, 5975.0, 5985.0),
            bar(ts("2026-12-01T20:00:00Z"), 6000.0, 6020.0, 5990.0, 6015.0),
            bar(ts("2026-12-01T23:00:00Z"), 6015.0, 6025.0, 6010.0, 6022.0), // 17:00 CST
            bar(ts("2026-12-02T14:00:00Z"), 6022.0, 6080.0, 6018.0, 6075.0), // 08:00–09:00 CST (überlappt!)
        ];
        let fut_lvls = key_levels(&fut_h1, BarSize::H1, InstrumentKind::Future, &chi, false);
        assert!(fut_lvls.iter().any(|l| l.text == "PDH"));
        assert!(fut_lvls.iter().all(|l| !l.text.contains("ON")));
    }

    #[test]
    fn partial_prior_session_publishes_pdc_without_incomplete_pdh_pdl() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // Historie beginnt erst um 14:00 EST am Vortag → Morgen-Hoch fehlt:
        // kein unvollständiges PDH/PDL, aber PDC ist exakt bekannt.
        let partial = vec![
            bar(ts("2026-12-07T19:00:00Z"), 500.0, 502.0, 499.0, 501.0), // 14:00 EST
            bar(ts("2026-12-07T20:55:00Z"), 501.0, 503.0, 500.5, 502.5), // 15:55 EST
            bar(ts("2026-12-08T14:30:00Z"), 503.0, 506.0, 502.0, 505.0), // heute 09:30 EST
        ];
        let lvls = key_levels(&partial, BarSize::M5, InstrumentKind::Stock, &ny, false);
        assert!(lvls.iter().any(|l| l.text == "PDC" && l.price == 502.5));
        assert!(
            lvls.iter().all(|l| l.text != "PDH" && l.text != "PDL"),
            "Teil-Vortag darf kein PDH/PDL ausgeben: {lvls:?}"
        );
    }
}
