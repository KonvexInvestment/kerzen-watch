//! Zeitzonen-Namen, wie IB sie meldet, auf IANA-Namen abbilden.
//!
//! IB meldet `time_zone_id` je nach Version und Rechner als `US/Eastern`,
//! `EST`, `EST5EDT` oder als Windows-Namen wie `Eastern Standard Time`. In der
//! tz-Datenbank ist `EST` aber eine feste Zone UTC−5 ohne Sommerzeit; Kerzen im
//! Sommer stünden dann eine Stunde daneben. `ibapi` bildet die Kürzel deshalb
//! selbst auf Regionen ab (`common/timezone.rs:30–60`); hier gilt dieselbe
//! Tabelle für die US-Kürzel, dazu die Windows-Namen. Alles andere muss in der
//! mitgelieferten Datenbank stehen, sonst ergibt sich `None` statt eines
//! stillen Rückfalls auf UTC.
//!
//! Dieselbe Regel gilt beim Auflösen über IB und beim Laden einer Testdatei
//! ([`crate::Instrument::exchange_time_zone`]).

use jiff::tz::TimeZone;

/// Kürzel, Windows-Namen und Altnamen → IANA-Region. Vor der Datenbank
/// geprüft, weil die Datenbank einige dieser Kürzel als feste Zonen kennt.
const ALIASES: &[(&str, &str)] = &[
    ("EST", "America/New_York"),
    ("EDT", "America/New_York"),
    ("EST5EDT", "America/New_York"),
    ("Eastern Standard Time", "America/New_York"),
    ("US/Eastern", "America/New_York"),
    ("CST", "America/Chicago"),
    ("CDT", "America/Chicago"),
    ("CST6CDT", "America/Chicago"),
    ("Central Standard Time", "America/Chicago"),
    ("US/Central", "America/Chicago"),
    ("MST", "America/Denver"),
    ("MDT", "America/Denver"),
    ("Mountain Standard Time", "America/Denver"),
    ("PST", "America/Los_Angeles"),
    ("PDT", "America/Los_Angeles"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("GMT Standard Time", "Europe/London"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Romance Standard Time", "Europe/Paris"),
];

/// Kanonischer Name für einen IB-Zeitzonennamen: Eintrag der Tabelle, sonst
/// der Name selbst, wenn die mitgelieferte Datenbank ihn kennt (`US/Eastern`,
/// `America/Chicago`, `UTC` …), sonst `None`.
pub fn normalize_time_zone(ib_name: &str) -> Option<String> {
    let name = ib_name.trim();
    if let Some((_, iana)) = ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(name))
    {
        return Some((*iana).to_owned());
    }
    TimeZone::get(name).ok().map(|_| name.to_owned())
}

/// Zeitzone zu einem IB-Namen nach [`normalize_time_zone`].
pub fn exchange_zone(ib_name: &str) -> Option<TimeZone> {
    TimeZone::get(&normalize_time_zone(ib_name)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use jiff::civil::time;
    use jiff::tz::TimeZone;

    fn local(ts: &str, zone: &str) -> jiff::civil::Time {
        let t: Timestamp = ts.parse().unwrap();
        t.to_zoned_datetime(TimeZone::get(zone).unwrap()).time()
    }

    #[test]
    fn aliases_map_to_regions() {
        for (ib, iana) in [
            ("EST", "America/New_York"),
            ("US/Eastern", "America/New_York"),
            ("EST5EDT", "America/New_York"),
            ("CST", "America/Chicago"),
            ("US/Central", "America/Chicago"),
            ("America/Chicago", "America/Chicago"),
        ] {
            assert_eq!(normalize_time_zone(ib).as_deref(), Some(iana), "{ib}");
        }
        assert_eq!(normalize_time_zone("Mars/Olympus"), None);
        assert_eq!(normalize_time_zone("XYZ"), None);
        // Gültige Namen ohne Schrägstrich und Windows-Namen
        assert_eq!(normalize_time_zone("UTC").as_deref(), Some("UTC"));
        assert_eq!(
            normalize_time_zone("Eastern Standard Time").as_deref(),
            Some("America/New_York")
        );
        assert_eq!(
            normalize_time_zone(" central standard time ").as_deref(),
            Some("America/Chicago")
        );
    }

    #[test]
    fn both_sides_of_the_november_switch() {
        // SPY-Eröffnung 30.10.2026 (Sommerzeit) um 13:30 UTC und 2.11.2026 um 14:30 UTC:
        // beides 9:30 New York. Mit dem rohen Namen „EST“ (feste UTC−5) wäre der
        // 30.10. 8:30.
        let ny = normalize_time_zone("EST").unwrap();
        assert_eq!(local("2026-10-30T13:30:00Z", &ny), time(9, 30, 0, 0));
        assert_eq!(local("2026-11-02T14:30:00Z", &ny), time(9, 30, 0, 0));
        assert_eq!(local("2026-10-30T13:30:00Z", "EST"), time(8, 30, 0, 0));
        // Chicago: Futures-Öffnung Sonntag 17:00 vor und nach der Umstellung
        let chi = normalize_time_zone("US/Central").unwrap();
        assert_eq!(local("2026-10-25T22:00:00Z", &chi), time(17, 0, 0, 0));
        assert_eq!(local("2026-11-01T23:00:00Z", &chi), time(17, 0, 0, 0));
    }
}
