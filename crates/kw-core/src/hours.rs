//! Handelszeiten aus den Kontraktdetails (`tradingHours`, `liquidHours`).
//!
//! IB liefert je Tag einen Eintrag in der Zeitzone des Kontrakts:
//! `JJJJMMTT:HHMM-JJJJMMTT:HHMM` für eine Sitzung (das Ende darf am
//! Folgetag liegen), `JJJJMMTT:CLOSED` für einen geschlossenen Tag. Ältere
//! Fassungen schreiben das Ende ohne Datum (`JJJJMMTT:0930-1600`) und
//! trennen mehrere Sitzungen eines Tages mit `,`; beides wird gelesen.
//!
//! Die Einträge reichen über den aktuellen und die folgenden Tage, anders als
//! `historical_schedules`, das nur bis „jetzt“ geht. Damit ist der Status auch
//! vor der Eröffnung bekannt. Außerhalb der gelieferten Tage ist er
//! [`MarketStatus::Unknown`], nie geraten.

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

/// Börsenstatus zu einem Zeitpunkt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketStatus {
    Open,
    Closed,
    /// Zeitpunkt außerhalb der Tage, die IB geliefert hat.
    Unknown,
}

/// Sitzungen als halboffene Intervalle `[start, end)` in Unix-Sekunden, dazu
/// der Zeitraum, den die Einträge abdecken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketHours {
    sessions: Vec<(i64, i64)>,
    covered: (i64, i64),
}

fn parse_date(text: &str) -> Result<Date, String> {
    let bad = || format!("Datum {text:?} nicht lesbar");
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    Date::new(
        text[..4].parse().map_err(|_| bad())?,
        text[4..6].parse().map_err(|_| bad())?,
        text[6..8].parse().map_err(|_| bad())?,
    )
    .map_err(|_| bad())
}

fn parse_hhmm(text: &str) -> Result<Time, String> {
    let bad = || format!("Uhrzeit {text:?} nicht lesbar");
    if text.len() != 4 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let (h, m): (i8, i8) = (
        text[..2].parse().map_err(|_| bad())?,
        text[2..].parse().map_err(|_| bad())?,
    );
    // 2400 als Tagesende kommt vor; es ist 00:00 des Folgetags.
    if h == 24 && m == 0 {
        return Ok(Time::midnight());
    }
    Time::new(h, m, 0, 0).map_err(|_| bad())
}

fn at(day: Date, hhmm: &str, zone: &TimeZone) -> Result<i64, String> {
    let time = parse_hhmm(hhmm)?;
    let day = if hhmm == "2400" {
        day.tomorrow().map_err(|e| e.to_string())?
    } else {
        day
    };
    let zoned = day
        .to_datetime(time)
        .to_zoned_datetime(zone.clone())
        .map_err(|e| format!("{day} {hhmm}: {e}"))?;
    Ok(zoned.timestamp().as_second())
}

fn day_bounds(day: Date, zone: &TimeZone) -> Result<(i64, i64), String> {
    let start = day
        .to_zoned_datetime(zone.clone())
        .map_err(|e| format!("{day}: {e}"))?;
    let end = day
        .tomorrow()
        .and_then(|d| d.to_zoned_datetime(zone.clone()))
        .map_err(|e| format!("{day}: {e}"))?;
    Ok((start.timestamp().as_second(), end.timestamp().as_second()))
}

impl MarketHours {
    /// Liest die Einträge, wie `ibapi` sie liefert (schon an `;` getrennt).
    /// Leere Einträge werden übergangen; ganz ohne Eintrag ist es ein Fehler.
    pub fn parse<S: AsRef<str>>(entries: &[S], zone: &TimeZone) -> Result<MarketHours, String> {
        let mut sessions = Vec::new();
        let mut covered: Option<(i64, i64)> = None;
        let mut widen = |lo: i64, hi: i64| {
            covered = Some(covered.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))));
        };
        for entry in entries.iter().map(|e| e.as_ref().trim()) {
            if entry.is_empty() {
                continue;
            }
            let (day_text, rest) = entry
                .split_once(':')
                .ok_or_else(|| format!("Eintrag {entry:?} ohne Doppelpunkt"))?;
            let day = parse_date(day_text)?;
            let (lo, hi) = day_bounds(day, zone)?;
            widen(lo, hi);
            if rest == "CLOSED" {
                continue;
            }
            for range in rest.split(',') {
                let (from, to) = range
                    .split_once('-')
                    .ok_or_else(|| format!("Sitzung {range:?} ohne Bindestrich"))?;
                let start = at(day, from, zone)?;
                let end = match to.split_once(':') {
                    Some((end_day, hhmm)) => at(parse_date(end_day)?, hhmm, zone)?,
                    None => at(day, to, zone)?,
                };
                if end <= start {
                    return Err(format!("Sitzung {range:?} endet nicht nach dem Beginn"));
                }
                sessions.push((start, end));
                widen(start, end);
            }
        }
        let covered = covered.ok_or_else(|| "keine Handelszeiten geliefert".to_owned())?;
        sessions.sort_unstable();
        Ok(MarketHours { sessions, covered })
    }

    pub fn status(&self, now: Timestamp) -> MarketStatus {
        let now = now.as_second();
        if self.sessions.iter().any(|&(s, e)| s <= now && now < e) {
            MarketStatus::Open
        } else if self.covered.0 <= now && now < self.covered.1 {
            MarketStatus::Closed
        } else {
            MarketStatus::Unknown
        }
    }

    /// Sitzungen als `[start, end)` in Unix-Sekunden.
    pub fn sessions(&self) -> &[(i64, i64)] {
        &self.sessions
    }

    /// Abgedeckter Zeitraum `[start, end)` in Unix-Sekunden.
    pub fn covered(&self) -> (i64, i64) {
        self.covered
    }

    /// `true`, wenn `ts_sec` innerhalb der von IB gelieferten Tage liegt.
    pub fn is_covered(&self, ts_sec: i64) -> bool {
        self.covered.0 <= ts_sec && ts_sec < self.covered.1
    }

    /// Sitzungen wie [`MarketHours::sessions`], aber unmittelbar
    /// aneinanderstoßende oder sich überlappende Teilabschnitte (etwa
    /// `0400-0930,0930-1600`) zu einer durchgehenden Sitzung
    /// zusammengefasst, aufsteigend. So zählen Kerzen und Handelstage über
    /// eine solche Grenze wie eine Sitzung ([`MarketHours::session_bounds_at`]).
    pub fn merged_sessions(&self) -> Vec<(i64, i64)> {
        let mut out: Vec<(i64, i64)> = Vec::with_capacity(self.sessions.len());
        for &(s, e) in &self.sessions {
            match out.last_mut() {
                Some((_, me)) if s <= *me => *me = (*me).max(e),
                _ => out.push((s, e)),
            }
        }
        out
    }

    /// Anfang und Ende `(start, end)` der laufenden Handelssitzung zum
    /// Zeitpunkt `ts_sec`; unmittelbar aneinanderstoßende Teilabschnitte
    /// (etwa `0400-0930,0930-1600`) werden als durchgehende Sitzung
    /// zusammengefasst ([`MarketHours::merged_sessions`]). `None`, wenn zu
    /// `ts_sec` keine Sitzung offen ist.
    pub fn session_bounds_at(&self, ts_sec: i64) -> Option<(i64, i64)> {
        let mut merged: Option<(i64, i64)> = None;
        for &(s, e) in &self.sessions {
            match merged {
                Some((ms, me)) if s <= me => {
                    merged = Some((ms, me.max(e)));
                }
                Some((ms, me)) => {
                    if ms <= ts_sec && ts_sec < me {
                        return Some((ms, me));
                    }
                    merged = Some((s, e));
                }
                None => merged = Some((s, e)),
            }
        }
        merged.filter(|&(ms, me)| ms <= ts_sec && ts_sec < me)
    }

    /// Schlusszeit (Unix-Sekunden) der laufenden Handelssitzung bei `ts_sec`.
    pub fn session_end_at(&self, ts_sec: i64) -> Option<i64> {
        self.session_bounds_at(ts_sec).map(|(_, end)| end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn ny() -> TimeZone {
        TimeZone::get("America/New_York").unwrap()
    }

    #[test]
    fn stock_hours_before_the_open_are_known() {
        // Montag 30.11.2026, 02:29 New York: zu, aber bekannt; ab 09:30 offen.
        let entries = [
            "20261128:CLOSED",
            "20261129:CLOSED",
            "20261130:0930-20261130:1600",
            "20261201:0930-20261201:1600",
        ];
        let h = MarketHours::parse(&entries, &ny()).unwrap();
        assert_eq!(h.status(ts("2026-11-30T07:29:00Z")), MarketStatus::Closed);
        assert_eq!(h.status(ts("2026-11-30T14:29:59Z")), MarketStatus::Closed);
        assert_eq!(h.status(ts("2026-11-30T14:30:00Z")), MarketStatus::Open);
        assert_eq!(h.status(ts("2026-11-30T20:59:59Z")), MarketStatus::Open);
        assert_eq!(h.status(ts("2026-11-30T21:00:00Z")), MarketStatus::Closed);
        // Nach dem letzten gelieferten Tag: unbekannt, nicht „zu“.
        assert_eq!(h.status(ts("2026-12-02T15:00:00Z")), MarketStatus::Unknown);
        assert_eq!(h.status(ts("2026-11-27T15:00:00Z")), MarketStatus::Unknown);
    }

    #[test]
    fn futures_sessions_cross_midnight_and_dst() {
        let chicago = TimeZone::get("America/Chicago").unwrap();
        // Sonntag 17:00 bis Montag 16:00 Chicago; vor und nach der Umstellung am 1.11.
        let entries = ["20261029:1700-20261030:1600", "20261101:1700-20261102:1600"];
        let h = MarketHours::parse(&entries, &chicago).unwrap();
        assert_eq!(
            h.sessions(),
            &[
                (
                    ts("2026-10-29T22:00:00Z").as_second(),
                    ts("2026-10-30T21:00:00Z").as_second()
                ),
                (
                    ts("2026-11-01T23:00:00Z").as_second(),
                    ts("2026-11-02T22:00:00Z").as_second()
                ),
            ]
        );
        assert_eq!(h.status(ts("2026-11-02T07:00:00Z")), MarketStatus::Open);
        assert_eq!(h.status(ts("2026-10-31T12:00:00Z")), MarketStatus::Closed);
    }

    #[test]
    fn old_format_and_early_close() {
        let h = MarketHours::parse(&["20261127:0930-1300", "20261126:CLOSED"], &ny()).unwrap();
        assert_eq!(h.status(ts("2026-11-27T17:59:00Z")), MarketStatus::Open);
        assert_eq!(h.status(ts("2026-11-27T18:00:00Z")), MarketStatus::Closed);
        assert_eq!(h.status(ts("2026-11-26T15:00:00Z")), MarketStatus::Closed);
        let two = MarketHours::parse(&["20261130:0400-0930,0930-1600"], &ny()).unwrap();
        assert_eq!(two.sessions().len(), 2);
        // Nahtlos aneinanderstoßende Teilsitzungen (Pre-Market + RTH) liefern
        // das durchgehende Sitzungsende 16:00 statt einer künstlichen Grenze 09:30.
        assert_eq!(
            two.session_end_at(ts("2026-11-30T13:00:00Z").as_second()),
            Some(ts("2026-11-30T21:00:00Z").as_second())
        );
        assert_eq!(
            two.session_end_at(ts("2026-11-30T21:00:00Z").as_second()),
            None
        );
    }

    #[test]
    fn merged_sessions_join_adjacent_parts() {
        let h = MarketHours::parse(
            &[
                "20261130:0400-0930,0930-1600",
                "20261201:0400-0930,1000-1600",
                "20261202:CLOSED",
            ],
            &ny(),
        )
        .unwrap();
        let t = |s: &str| ts(s).as_second();
        // Am 30.11. stoßen die Teile aneinander: eine Sitzung 04:00–16:00;
        // am 1.12. liegt eine Pause dazwischen: zwei.
        assert_eq!(
            h.merged_sessions(),
            [
                (t("2026-11-30T09:00:00Z"), t("2026-11-30T21:00:00Z")),
                (t("2026-12-01T09:00:00Z"), t("2026-12-01T14:30:00Z")),
                (t("2026-12-01T15:00:00Z"), t("2026-12-01T21:00:00Z")),
            ]
        );
        assert_eq!(h.sessions().len(), 4);
    }

    #[test]
    fn bad_entries_are_errors() {
        for bad in [
            vec![],
            vec!["2026113:0930-1600"],
            vec!["20261130"],
            vec!["20261130:0930"],
            vec!["20261130:1600-20261130:0930"],
            vec!["20261130:9930-1000"],
        ] {
            assert!(MarketHours::parse(&bad, &ny()).is_err(), "{bad:?}");
        }
    }
}
