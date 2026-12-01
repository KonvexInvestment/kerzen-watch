//! Zeitangaben aus `HistoricalDataEnd` genau wie `ibapi` 5.8.0 lesen, für
//! den Nachbau in [`crate::replay`] (Codex S5 R2).
//!
//! `ibapi` hält diese Teile crate-intern; hier stehen sie nachgebaut mit
//! denselben Bibliotheken (`time`, `time-tz`) und derselben Reihenfolge:
//! `market_data/historical/common/decoders.rs:54–98` und
//! `common/timezone.rs:15–58, 106–215`. Die Tabelle der Zonennamen ist aus
//! `ibapi` übernommen (MIT-Lizenz).
//!
//! Eigene Namen über `register_timezone_alias` setzt kerzen-watch nicht;
//! die Variable `IBAPI_TIMEZONE_ALIASES` gilt hier wie dort. Der Nachbau
//! liest sie aus seiner eigenen Umgebung: Wer sie für einen Lauf setzt,
//! setzt sie auch für `kw-probe replay` (Codex S5 R3).

use std::collections::HashMap;
use std::sync::LazyLock;

use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime, PrimitiveDateTime, Time};
use time_tz::{
    Offset, OffsetDateTimeExt, OffsetResult, PrimitiveDateTimeExt, TimeZone, Tz, timezones,
};

const ENV_VAR: &str = "IBAPI_TIMEZONE_ALIASES";

/// `ibapi` `common/timezone.rs:16–58`.
const TIMEZONE_ALIASES: &[(&str, &str)] = &[
    ("中国标准时间", "Asia/Shanghai"),
    ("北京时间", "Asia/Shanghai"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Greenwich Mean Time", "Europe/London"),
    ("GMT Standard Time", "Europe/London"),
    ("British Summer Time", "Europe/London"),
    ("SGT", "Asia/Singapore"),
    ("BRT", "America/Sao_Paulo"),
    ("Brasilia Standard Time", "America/Sao_Paulo"),
    ("E. Europe Standard Time", "Europe/Bucharest"),
    ("Eastern European Standard Time", "Europe/Athens"),
    ("Eastern European Summer Time", "Europe/Athens"),
    ("FLE Standard Time", "Europe/Helsinki"),
    ("GTB Standard Time", "Europe/Athens"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("Central European Summer Time", "Europe/Warsaw"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Romance Standard Time", "Europe/Paris"),
    ("EST", "America/New_York"),
    ("EDT", "America/New_York"),
    ("CST", "America/Chicago"),
    ("CDT", "America/Chicago"),
    ("MST", "America/Denver"),
    ("MDT", "America/Denver"),
    ("PST", "America/Los_Angeles"),
    ("PDT", "America/Los_Angeles"),
];

/// Wie `ibapi` `seed_from_env` und `parse_env_aliases`.
static FROM_ENV: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    std::env::var(ENV_VAR)
        .map(|raw| parse_env_aliases(&raw).into_iter().collect())
        .unwrap_or_default()
});

fn parse_env_aliases(raw: &str) -> Vec<(String, String)> {
    raw.split(';')
        .filter_map(|entry| {
            let (name, iana) = entry.trim().split_once('=')?;
            let (name, iana) = (name.trim(), iana.trim());
            (!name.is_empty() && !iana.is_empty()).then(|| (name.to_string(), iana.to_string()))
        })
        .collect()
}

/// `ibapi` `map_timezone_name_with` und `find_timezone`.
fn find_timezone_with(registry: &HashMap<String, String>, name: &str) -> Option<&'static Tz> {
    let mapped = if let Some(iana) = registry.get(name) {
        iana.clone()
    } else if let Some(&(_, iana)) = TIMEZONE_ALIASES.iter().find(|(alias, _)| *alias == name) {
        iana.to_string()
    } else if name.contains('\u{FFFD}') {
        "Asia/Shanghai".to_string()
    } else {
        name.to_string()
    };
    timezones::get_by_name(&mapped)
}

/// `ibapi` `resolve_local`: doppelte Ortszeit die frühere, fehlende Ortszeit
/// mit dem Versatz davor vorgeschoben.
fn resolve_local(dt: PrimitiveDateTime, tz: &Tz) -> OffsetDateTime {
    match dt.assume_timezone(tz) {
        OffsetResult::Some(v) => v,
        OffsetResult::Ambiguous(earlier, _) => earlier,
        OffsetResult::None => {
            let before = tz
                .get_offset_utc(&(dt.assume_utc() - Duration::DAY))
                .to_utc();
            dt.assume_offset(before).to_timezone(tz)
        }
    }
}

const DASHED_DATE_TIME: &[BorrowedFormatItem<'static>] =
    format_description!("[year][month][day]-[hour]:[minute]:[second]");

/// `ibapi` `parse_historical_data_end_timestamp`, in Unix-Sekunden.
pub fn end_timestamp(text: &str) -> Result<i64, String> {
    end_timestamp_with(&FROM_ENV, text)
}

fn end_timestamp_with(registry: &HashMap<String, String>, text: &str) -> Result<i64, String> {
    let text = text.trim();
    if let Ok(utc) = PrimitiveDateTime::parse(text, DASHED_DATE_TIME) {
        return Ok(utc.assume_utc().unix_timestamp());
    }
    let mut parts = text.splitn(3, ' ');
    let (Some(date), Some(time), Some(zone)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("Zeit {text:?} ohne Zone"));
    };
    let date = Date::parse(date, format_description!("[year][month][day]"))
        .map_err(|e| format!("Datum {date:?}: {e}"))?;
    let time = Time::parse(time, format_description!("[hour]:[minute]:[second]"))
        .map_err(|e| format!("Uhrzeit {time:?}: {e}"))?;
    let zone = zone.trim();
    let tz =
        find_timezone_with(registry, zone).ok_or_else(|| format!("Zeitzone {zone:?} unbekannt"))?;
    Ok(resolve_local(PrimitiveDateTime::new(date, time), tz).unix_timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<i64, String> {
        end_timestamp_with(&HashMap::new(), text)
    }

    #[test]
    fn both_renderings_and_the_alias_table() {
        // 1. Dezember 2026, 09:30 Ortszeit; New York UTC−5, London UTC+0.
        assert_eq!(read("20261201-14:30:00"), Ok(1_796_135_400));
        assert_eq!(read("20261201 09:30:00 US/Eastern"), Ok(1_796_135_400));
        assert_eq!(read("20261201 08:30:00 US/Central"), Ok(1_796_135_400));
        assert_eq!(read("20261201 09:30:00 EST"), Ok(1_796_135_400));
        assert_eq!(
            read("20261201 14:30:00 British Summer Time"),
            Ok(1_796_135_400)
        );
        assert_eq!(
            read("20261201 14:30:00 GMT Standard Time"),
            Ok(1_796_135_400)
        );
        // Windows-Name aus der CLDR-Tabelle von time-tz.
        assert_eq!(
            read("20261201 09:30:00 Eastern Standard Time"),
            Ok(1_796_135_400)
        );
    }

    #[test]
    fn what_ibapi_rejects_fails_here_too() {
        for text in [
            "",
            "20261201",
            "20261201 09:30:00",
            "20261301 09:30:00 US/Eastern",
            "20261201 9:30:00 US/Eastern",
            // Zwei Leerzeichen vor der Uhrzeit: `splitn(3, ' ')` wie in
            // `ibapi` (Gemini S5 R3, an den Quellen geprüft).
            "20261201  09:30:00 US/Eastern",
            "20261201 09:30:00 Mars/Olympus",
        ] {
            assert!(read(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn dst_edges_resolve_like_ibapi() {
        // 1. November 2026: 01:30 in New York doppelt, die frühere (EDT).
        assert_eq!(read("20261101 01:30:00 US/Eastern"), Ok(1_793_511_000));
        // 8. März 2026: 02:30 gibt es nicht, vorgeschoben auf 03:30 EDT.
        assert_eq!(read("20260308 02:30:00 US/Eastern"), Ok(1_772_955_000));
    }

    #[test]
    fn env_aliases_take_precedence() {
        let registry: HashMap<String, String> =
            parse_env_aliases(" CST = Asia/Shanghai ; kaputt ; =x")
                .into_iter()
                .collect();
        assert_eq!(registry.len(), 1);
        assert_eq!(
            end_timestamp_with(&registry, "20261201 22:30:00 CST"),
            Ok(1_796_135_400)
        );
    }
}
