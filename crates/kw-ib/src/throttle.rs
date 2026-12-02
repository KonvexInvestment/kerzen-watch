//! Bremse für Abfragen (Plan S1.5, neu gefasst in der Funktion „Schneller“).
//!
//! Regel: höchstens [`BURST`] Abfragen je Spur in [`WINDOW`]. Spuren
//! ([`Lane`], Funktion „Leistung“): Kontraktsuchen (`contract:`, `hours:`)
//! und Historie (Historie, Handelszeitplan, Stream).
//!
//! Bis zur Funktion „Schneller“ galten mindestens 2 s zwischen zwei
//! Abfragen und keine identische Abfrage binnen 15 s. Das sind die harten
//! Grenzen von IB für Kerzen bis 30 s; für Kerzen ab 1 min sind sie
//! aufgehoben, IB bittet nur um Vorsicht bei sehr häufigen Abfragen. Die
//! kleinste Kerze hier ist 1 min. Die alten Regeln kosteten jeden Wechsel
//! bis zu 2 s und jedes Zurückwechseln binnen 15 s bis zu 15 s. Der
//! Schutz vor zu vielen Abfragen bleibt mit [`BURST`] je [`WINDOW`]:
//! Schnelles Durchklicken geht ohne Warten, eine Schleife wird gebremst.
//! Die Bremse rechnet nur; schlafen muss der Aufrufer. Die Uhr wird
//! eingesetzt, damit die Tests ohne Warten laufen.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Zeitfenster der Regel.
pub const WINDOW: Duration = Duration::from_secs(2);
/// Höchstens so viele Abfragen je Spur in [`WINDOW`].
pub const BURST: usize = 5;

/// Spur einer Abfrage; die Regel gilt je Spur.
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
    /// Die letzten höchstens [`BURST`] Abfragen je Spur, älteste zuerst.
    recent: [VecDeque<Instant>; 2],
}

impl Throttle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wartezeit, bevor die Abfrage `key` zum Zeitpunkt `now` gesendet
    /// werden darf; null, wenn sofort.
    pub fn wait_before(&self, now: Instant, key: &str) -> Duration {
        let recent = &self.recent[Lane::of(key).index()];
        if recent.len() < BURST {
            return Duration::ZERO;
        }
        recent
            .front()
            .map(|&t| (t + WINDOW).saturating_duration_since(now))
            .unwrap_or_default()
    }

    /// Zeit seit der letzten Abfrage beider Spuren; `None`, wenn es noch
    /// keine gab. Die Watchlist sucht ihre Kontrakte nur, wenn die Bremse
    /// eine Weile frei war, damit Charts vorgehen ([`crate::quotes`]).
    pub fn idle(&self, now: Instant) -> Option<Duration> {
        self.recent
            .iter()
            .filter_map(|r| r.back())
            .max()
            .map(|&t| now.saturating_duration_since(t))
    }

    /// Hält fest, dass die Abfrage `key` zum Zeitpunkt `now` gesendet wurde.
    pub fn record(&mut self, now: Instant, key: &str) {
        let recent = &mut self.recent[Lane::of(key).index()];
        recent.push_back(now);
        while recent.len() > BURST {
            recent.pop_front();
        }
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
    fn five_requests_go_at_once_the_sixth_waits_for_the_window() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        for i in 0..BURST {
            assert_eq!(th.wait_before(t0 + s(0.1 * i as f64), "b"), Duration::ZERO);
            th.record(t0 + s(0.1 * i as f64), "b");
        }
        assert_eq!(th.wait_before(t0 + s(0.5), "b"), s(1.5));
        assert_eq!(th.wait_before(t0 + s(2.0), "b"), Duration::ZERO);
        th.record(t0 + s(2.0), "b");
        // Die zweite Abfrage des Fensters war bei 0,1 s.
        assert_eq!(th.wait_before(t0 + s(2.0), "b"), s(0.1));
    }

    #[test]
    fn identical_requests_do_not_wait() {
        // Ab Kerzen von 1 min gilt die 15-s-Regel von IB nicht mehr:
        // Zurückwechseln auf denselben Chart geht sofort.
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.record(t0, "stream:1:1h:false:3 M");
        assert_eq!(
            th.wait_before(t0 + s(0.2), "stream:1:1h:false:3 M"),
            Duration::ZERO
        );
    }

    #[test]
    fn contract_and_history_count_only_for_their_own_lane() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        assert_eq!(Lane::of("contract:SPY:STK:SMART"), Lane::Contract);
        assert_eq!(Lane::of("hours:1"), Lane::Contract);
        assert_eq!(Lane::of("stream:1:1m:false:2 D"), Lane::History);
        assert_eq!(Lane::of("schedule:1"), Lane::History);
        for i in 0..BURST {
            th.record(t0, &format!("contract:S{i}"));
        }
        assert_eq!(th.wait_before(t0 + s(0.1), "contract:QQQ"), s(1.9));
        assert_eq!(th.wait_before(t0 + s(0.1), "stream:1"), Duration::ZERO);
        th.record(t0 + s(0.1), "stream:1");
        // Ruhe zählt über beide Spuren.
        assert_eq!(th.idle(t0 + s(1.0)), Some(s(0.9)));
        assert_eq!(Throttle::new().idle(t0), None);
    }

    #[test]
    fn only_the_last_requests_are_kept() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        for i in 0..20 {
            th.record(t0 + s(i as f64), "a");
        }
        assert_eq!(th.recent[1].len(), BURST);
        assert_eq!(th.wait_before(t0 + s(21.0), "a"), Duration::ZERO);
    }
}
