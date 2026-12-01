//! Bremse für Abfragen (Plan S1.5).
//!
//! Regeln: mindestens 2 s zwischen zwei Abfragen und keine identische
//! Abfrage binnen 15 s. Die Bremse rechnet nur; schlafen muss der Aufrufer.
//! Die Uhr wird eingesetzt, damit die Tests ohne Warten laufen.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Mindestabstand zwischen zwei beliebigen Abfragen.
pub const MIN_GAP: Duration = Duration::from_secs(2);
/// Mindestabstand zwischen zwei identischen Abfragen.
pub const IDENTICAL_GAP: Duration = Duration::from_secs(15);

/// Merkt sich die letzten Abfragen.
#[derive(Debug, Clone, Default)]
pub struct Throttle {
    last_any: Option<Instant>,
    last_by_key: HashMap<String, Instant>,
}

impl Throttle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wie lange vor einer Abfrage mit Schlüssel `key` noch zu warten ist.
    pub fn wait_before(&self, now: Instant, key: &str) -> Duration {
        let after_any = self
            .last_any
            .map(|t| (t + MIN_GAP).saturating_duration_since(now))
            .unwrap_or_default();
        let after_same = self
            .last_by_key
            .get(key)
            .map(|&t| (t + IDENTICAL_GAP).saturating_duration_since(now))
            .unwrap_or_default();
        after_any.max(after_same)
    }

    /// Zeit seit der letzten Abfrage; `None`, wenn es noch keine gab. Die
    /// Watchlist sucht ihre Kontrakte nur, wenn die Bremse eine Weile frei
    /// war, damit Charts vorgehen ([`crate::quotes`]).
    pub fn idle(&self, now: Instant) -> Option<Duration> {
        self.last_any.map(|t| now.saturating_duration_since(t))
    }

    /// Hält fest, dass die Abfrage `key` zum Zeitpunkt `now` gesendet wurde.
    pub fn record(&mut self, now: Instant, key: &str) {
        self.last_any = Some(now);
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
    fn old_entries_are_dropped() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "a");
        th.record(t0 + s(20.0), "b");
        assert_eq!(th.last_by_key.len(), 1);
        assert_eq!(th.wait_before(t0 + s(22.0), "a"), Duration::ZERO);
    }
}
