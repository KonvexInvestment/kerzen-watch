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
//!
//! Tickersuche (Paket „Ticker und Watchlist“, Schlüssel mit
//! [`SEARCH_PREFIX`]): Sie zählt in der Spur der Kontraktsuche und hält
//! dazu eine eigene Grenze von IB ein. Die TWS-API-Dokumentation zu
//! `reqMatchingSymbols` (Abschnitt „Stock Contract Search“): „There must be
//! an interval of at least 1 second between successive calls to
//! reqMatchingSymbols“. Die Quellen von `ibapi` 5.8 nennen keine Grenze
//! (`contracts/sync.rs:185–216`); also gilt [`SEARCH_GAP`] zwischen zwei
//! Suchen, über alle Sessions einer Verbindung.
//!
//! Hintergrund (Paket „Ticker und Watchlist“, nach dem Live-Test): Vorladen,
//! Angaben der Optionen und Kurse, die nur die Gruppe „Depot“ braucht,
//! beginnen erst [`START_QUIET`] nach dem Verbinden und gehen dann
//! höchstens einmal je [`BACKGROUND_GAP`] los, über alle Sessions einer
//! Verbindung. Mit dem Depot stellte der Start ein Mehrfaches an
//! Kontraktsuchen, Kursabos und Historienabfragen in rund einer Minute,
//! alles unter den Grenzen von IB; die TWS meldete in dieser Minute
//! dreimal eine gestörte Kursfarm (2103, gleich wieder 2104). Charts,
//! Kurse der eigenen Gruppen und die Tickersuche gehen ohne diesen Takt.
//! Der Takt ist eine Glättung, keine Grenze von IB: Eine Abfrage, die
//! nach ihrem Takt noch an der Spur wartet, oder der kürzere zweite
//! Versuch des Vorladens nach einem Zeitablauf kann ausnahmsweise näher
//! an der nächsten liegen (Codex Review Takt, hingenommen).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Zeitfenster der Regel.
pub const WINDOW: Duration = Duration::from_secs(2);
/// Höchstens so viele Abfragen je Spur in [`WINDOW`].
pub const BURST: usize = 5;
/// Anfang des Schlüssels einer Tickersuche ([`crate::ib::search_key`]).
pub const SEARCH_PREFIX: &str = "contract:search:";
/// Mindestabstand zwischen zwei Tickersuchen (IB, siehe oben).
pub const SEARCH_GAP: Duration = Duration::from_secs(1);
/// Erst so lange nach dem Verbinden beginnt der Hintergrund.
pub const START_QUIET: Duration = Duration::from_secs(30);
/// Mindestabstand zwischen zwei Abfragen im Hintergrund.
pub const BACKGROUND_GAP: Duration = Duration::from_millis(2500);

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
    /// Letzte Tickersuche, für [`SEARCH_GAP`].
    last_search: Option<Instant>,
    /// Zeitpunkt der jetzigen Verbindung, für [`START_QUIET`].
    since: Option<Instant>,
    /// Letzte Abfrage im Hintergrund, für [`BACKGROUND_GAP`].
    last_background: Option<Instant>,
}

impl Throttle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wartezeit, bevor die Abfrage `key` zum Zeitpunkt `now` gesendet
    /// werden darf; null, wenn sofort.
    pub fn wait_before(&self, now: Instant, key: &str) -> Duration {
        let recent = &self.recent[Lane::of(key).index()];
        let lane = if recent.len() < BURST {
            Duration::ZERO
        } else {
            recent
                .front()
                .map(|&t| (t + WINDOW).saturating_duration_since(now))
                .unwrap_or_default()
        };
        let search = match self.last_search {
            Some(t) if key.starts_with(SEARCH_PREFIX) => {
                (t + SEARCH_GAP).saturating_duration_since(now)
            }
            _ => Duration::ZERO,
        };
        lane.max(search)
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

    /// Eine neue Verbindung steht seit `now`: Der Hintergrund wartet wieder
    /// [`START_QUIET`].
    pub fn connected(&mut self, now: Instant) {
        self.since = Some(now);
    }

    /// Wartezeit bis zur nächsten Abfrage im Hintergrund; null, wenn sofort.
    pub fn background_wait(&self, now: Instant) -> Duration {
        let start = self
            .since
            .map(|t| (t + START_QUIET).saturating_duration_since(now))
            .unwrap_or_default();
        let gap = self
            .last_background
            .map(|t| (t + BACKGROUND_GAP).saturating_duration_since(now))
            .unwrap_or_default();
        start.max(gap)
    }

    /// Hält eine Abfrage im Hintergrund zum Zeitpunkt `now` fest.
    pub fn record_background(&mut self, now: Instant) {
        self.last_background = Some(now);
    }

    /// Hält eine Abfrage im Hintergrund fest, wenn sie jetzt los darf
    /// ([`Self::background_wait`]) und die Bremse mindestens `quiet` lang
    /// frei war ([`Self::idle`]): Charts gehen vor. Prüfung und Festhalten
    /// in einem Schritt, damit der Aufrufer beides unter einer Sperre tut.
    /// `false`: nichts festgehalten.
    pub fn background_turn_when_quiet(&mut self, now: Instant, quiet: Duration) -> bool {
        if self.idle(now).is_some_and(|d| d < quiet) || !self.background_wait(now).is_zero() {
            return false;
        }
        self.record_background(now);
        true
    }

    /// Hält fest, dass die Abfrage `key` zum Zeitpunkt `now` gesendet wurde.
    pub fn record(&mut self, now: Instant, key: &str) {
        if key.starts_with(SEARCH_PREFIX) {
            self.last_search = Some(now);
        }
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
    fn searches_keep_a_second_apart_and_count_in_the_contract_lane() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        let key = |text: &str| format!("{SEARCH_PREFIX}{text}");
        assert_eq!(Lane::of(&key("AAPL")), Lane::Contract);
        assert_eq!(th.wait_before(t0, &key("AAPL")), Duration::ZERO);
        th.record(t0, &key("AAPL"));
        // Auch eine andere Suche wartet die Sekunde ab, andere Abfragen nicht.
        assert_eq!(th.wait_before(t0 + s(0.3), &key("MSFT")), s(0.7));
        assert_eq!(
            th.wait_before(t0 + s(0.3), "contract:SPY:STK:SMART"),
            Duration::ZERO
        );
        assert_eq!(th.wait_before(t0 + s(0.3), "stream:1"), Duration::ZERO);
        assert_eq!(th.wait_before(t0 + s(1.0), &key("MSFT")), Duration::ZERO);
        // Ist die Spur voll, gilt die längere Wartezeit.
        for i in 0..BURST {
            th.record(t0 + s(1.0), &format!("contract:S{i}"));
        }
        assert_eq!(th.wait_before(t0 + s(1.1), &key("MSFT")), s(1.9));
        // Die Bremse wandert mit zur nächsten Verbindung, die Suche mit.
        let next = th.clone();
        assert_eq!(next.wait_before(t0 + s(1.1), &key("MSFT")), s(1.9));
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

    #[test]
    fn the_background_waits_after_connecting_and_then_keeps_a_gap() {
        let t0 = Instant::now();
        let mut th = Throttle::new();
        assert_eq!(th.background_wait(t0), Duration::ZERO, "ohne Verbindung");
        th.connected(t0);
        assert_eq!(th.background_wait(t0 + s(10.0)), s(20.0));
        assert_eq!(th.background_wait(t0 + START_QUIET), Duration::ZERO);
        th.record_background(t0 + s(30.0));
        assert_eq!(th.background_wait(t0 + s(31.0)), s(1.5));
        assert_eq!(th.background_wait(t0 + s(32.5)), Duration::ZERO);
        // Chartabfragen ändern den Takt nicht, eine neue Verbindung schon.
        th.record(t0 + s(32.5), "a");
        assert_eq!(th.background_wait(t0 + s(32.5)), Duration::ZERO);
        th.connected(t0 + s(40.0));
        assert_eq!(th.background_wait(t0 + s(41.0)), s(29.0));
    }

    #[test]
    fn a_quiet_background_turn_waits_for_the_charts_and_its_gap() {
        let quiet = s(1.0);
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.connected(t0);
        assert!(
            !th.background_turn_when_quiet(t0 + s(10.0), quiet),
            "erst nach START_QUIET"
        );
        // Eine Welle von Chartabfragen: Der Hintergrund wartet, bis die
        // Bremse `quiet` lang frei war, und hält bis dahin nichts fest.
        let wave = t0 + START_QUIET;
        th.record(wave, "contract:SPY:STK:SMART");
        th.record(wave + s(0.4), "stream:1:5m:true:2 D");
        assert!(!th.background_turn_when_quiet(wave + s(0.5), quiet));
        assert!(!th.background_turn_when_quiet(wave + s(1.3), quiet));
        assert_eq!(
            th.background_wait(wave + s(1.3)),
            Duration::ZERO,
            "nichts festgehalten"
        );
        assert!(th.background_turn_when_quiet(wave + s(1.4), quiet));
        // Festgehalten: Der nächste wartet den Takt ab, auch bei Ruhe.
        assert!(!th.background_turn_when_quiet(wave + s(1.4), quiet));
        assert!(!th.background_turn_when_quiet(wave + s(3.8), quiet));
        assert!(th.background_turn_when_quiet(wave + s(3.9), quiet));
        // Ohne jede Chartabfrage zählt nur der Takt.
        let mut fresh = Throttle::new();
        assert!(fresh.background_turn_when_quiet(t0, quiet));
    }
}
