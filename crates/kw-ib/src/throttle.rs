//! Bremse für Abfragen (Plan S1.5).
//!
//! Regeln: mindestens 2 s zwischen zwei Abfragen derselben Spur und keine
//! identische Abfrage binnen 15 s. Spuren ([`Lane`], Funktion „Leistung“):
//! Kontraktsuchen (`contract:`, `hours:`) und Historie (Historie,
//! Handelszeitplan, Stream). Die Regeln der TWS zum Tempo gelten der
//! Historie; ein Wechsel des Symbols wartet so nach dem Auflösen nicht noch
//! 2 s auf den Stream. Die Bremse rechnet nur; schlafen muss der Aufrufer.
//! Die Uhr wird eingesetzt, damit die Tests ohne Warten laufen.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Mindestabstand zwischen zwei Abfragen derselben Spur.
pub const MIN_GAP: Duration = Duration::from_secs(2);
/// Mindestabstand zwischen zwei identischen Abfragen.
pub const IDENTICAL_GAP: Duration = Duration::from_secs(15);

/// Spur einer Abfrage; der Mindestabstand gilt je Spur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Kontraktsuche und Handelszeiten (`contract_details`).
    Contract,
    /// Historie, Handelszeitplan und Stream (`historical_data`).
    History,
}

impl Lane {
    /// Spur nach dem Schlüssel der Abfrage ([`crate::ib::Session`]).
    pub fn of(key: &str) -> Lane {
        if key.starts_with("contract:") || key.starts_with("hours:") {
            Lane::Contract
        } else {
            Lane::History
        }
    }

    fn index(self) -> usize {
        match self {
            Lane::Contract => 0,
            Lane::History => 1,
        }
    }
}

/// Merkt sich die letzten Abfragen.
#[derive(Debug, Clone, Default)]
pub struct Throttle {
    /// Letzte Abfrage je Spur.
    last: [Option<Instant>; 2],
    last_by_key: HashMap<String, Instant>,
}

impl Throttle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wie lange vor einer Abfrage mit Schlüssel `key` noch zu warten ist.
    pub fn wait_before(&self, now: Instant, key: &str) -> Duration {
        let after_any = self.last[Lane::of(key).index()]
            .map(|t| (t + MIN_GAP).saturating_duration_since(now))
            .unwrap_or_default();
        let after_same = self
            .last_by_key
            .get(key)
            .map(|&t| (t + IDENTICAL_GAP).saturating_duration_since(now))
            .unwrap_or_default();
        after_any.max(after_same)
    }

    /// Zeit seit der letzten Abfrage beider Spuren; `None`, wenn es noch
    /// keine gab. Die Watchlist sucht ihre Kontrakte nur, wenn die Bremse
    /// eine Weile frei war, damit Charts vorgehen ([`crate::quotes`]).
    pub fn idle(&self, now: Instant) -> Option<Duration> {
        self.last
            .iter()
            .flatten()
            .max()
            .map(|&t| now.saturating_duration_since(t))
    }

    /// Hält fest, dass die Abfrage `key` zum Zeitpunkt `now` gesendet wurde.
    pub fn record(&mut self, now: Instant, key: &str) {
        self.last[Lane::of(key).index()] = Some(now);
        self.last_by_key.insert(key.to_owned(), now);
        // Alte Einträge verwerfen, damit die Tabelle nicht wächst.
        self.last_by_key
            .retain(|_, &mut t| now.saturating_duration_since(t) < IDENTICAL_GAP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: f64) -> Duration {
        Duration::from_secs_f64(secs)
    }

    #[test]
    fn first_request_goes_immediately() {
        let t0 = Instant::now();
        assert_eq!(Throttle::new().wait_before(t0, "a"), Duration::ZERO);
    }

    #[test]
    fn two_seconds_between_any_requests() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "a");
        assert_eq!(th.wait_before(t0, "b"), s(2.0));
        assert_eq!(th.wait_before(t0 + s(0.5), "b"), s(1.5));
        assert_eq!(th.wait_before(t0 + s(2.0), "b"), Duration::ZERO);
        assert_eq!(th.wait_before(t0 + s(3.0), "b"), Duration::ZERO);
    }

    #[test]
    fn fifteen_seconds_between_identical_requests() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "a");
        assert_eq!(th.wait_before(t0 + s(2.0), "a"), s(13.0));
        assert_eq!(th.wait_before(t0 + s(14.0), "a"), s(1.0));
        assert_eq!(th.wait_before(t0 + s(15.0), "a"), Duration::ZERO);
    }

    #[test]
    fn longer_of_both_rules_wins() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "a");
        th.record(t0 + s(10.0), "b");
        // „a“ ist 11 s her (noch 4 s), letzte Abfrage 1 s her (noch 1 s).
        assert_eq!(th.wait_before(t0 + s(11.0), "a"), s(4.0));
        // „c“ ist neu: nur die 2-s-Regel.
        assert_eq!(th.wait_before(t0 + s(11.0), "c"), s(1.0));
    }

    #[test]
    fn contract_and_history_wait_only_for_their_own_lane() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        assert_eq!(Lane::of("contract:SPY:STK:SMART"), Lane::Contract);
        assert_eq!(Lane::of("hours:1"), Lane::Contract);
        assert_eq!(Lane::of("stream:1:1m:false:2 D"), Lane::History);
        assert_eq!(Lane::of("schedule:1"), Lane::History);
        // Auflösen, gleich danach der Stream: kein Warten.
        th.record(t0, "contract:SPY:STK:SMART");
        assert_eq!(th.wait_before(t0 + s(0.1), "stream:1"), Duration::ZERO);
        assert_eq!(th.wait_before(t0 + s(0.1), "contract:QQQ"), s(1.9));
        th.record(t0 + s(0.1), "stream:1");
        assert_eq!(th.wait_before(t0 + s(0.5), "history:2"), s(1.6));
        assert_eq!(th.wait_before(t0 + s(2.0), "contract:QQQ"), Duration::ZERO);
        // Ruhe zählt über beide Spuren.
        assert_eq!(th.idle(t0 + s(1.0)), Some(s(0.9)));
        assert_eq!(Throttle::new().idle(t0), None);
    }

    #[test]
    fn old_entries_are_dropped() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "a");
        th.record(t0 + s(20.0), "b");
        assert_eq!(th.last_by_key.len(), 1);
        assert_eq!(th.wait_before(t0 + s(22.0), "a"), Duration::ZERO);
    }
}
