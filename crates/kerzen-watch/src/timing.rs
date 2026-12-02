//! Zeitmessung für Start und Wechsel (Funktion „Schneller“).
//!
//! - [`start`] merkt den Programmstart; `main` ruft es als Erstes auf.
//! - [`Stopwatch`] misst einen Start oder Wechsel eines Live-Charts:
//!   übernommen vom Worker, erste Kerzen aus dem Cache, erster Snapshot
//!   der TWS, „live“ und das erste Bild mit Kerzen. Das Fenster schreibt
//!   jede Marke einmal ins Log ([`crate::live::Live`]); der Wechsel-Bench
//!   ([`crate::bench_switch`]) liest sie aus.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();

/// Zeitpunkt des Programmstarts; der erste Aufruf legt ihn fest.
pub fn start() -> Instant {
    *START.get_or_init(Instant::now)
}

/// Dauer in Millisekunden für Log und Bench, etwa „12 ms“.
pub fn ms(d: Duration) -> String {
    format!("{:.0} ms", d.as_secs_f64() * 1e3)
}

/// Marken eines Starts oder Wechsels, gemessen ab [`Self::since`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stopwatch {
    pub since: Instant,
    /// Wechsel: Der Worker hat ihn übernommen ([`kw_ib::worker::LiveEvent::Switched`]).
    pub switched: Option<Duration>,
    /// Erste Kerzen aus dem Cache in der Reihe.
    pub cached: Option<Duration>,
    /// Erster Snapshot der TWS in der Reihe.
    pub snapshot: Option<Duration>,
    /// Zustand „live“.
    pub live: Option<Duration>,
    /// Erstes gezeichnetes Bild mit Kerzen (nur im Fenster).
    pub drawn: Option<Duration>,
}

impl Stopwatch {
    pub fn new(since: Instant) -> Stopwatch {
        Stopwatch {
            since,
            switched: None,
            cached: None,
            snapshot: None,
            live: None,
            drawn: None,
        }
    }

    /// Erste Kerzen in der Reihe, aus dem Cache oder von der TWS.
    pub fn bars(&self) -> Option<Duration> {
        match (self.cached, self.snapshot) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Setzt `mark` auf die Zeit seit [`Self::since`], wenn sie noch fehlt;
    /// `Some`, wenn sie neu ist.
    pub fn mark(&mut self, mark: fn(&mut Stopwatch) -> &mut Option<Duration>) -> Option<Duration> {
        let now = self.since.elapsed();
        let slot = mark(self);
        if slot.is_some() {
            return None;
        }
        *slot = Some(now);
        Some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mark_is_set_once() {
        let mut s = Stopwatch::new(Instant::now());
        assert!(s.mark(|s| &mut s.cached).is_some());
        assert!(s.mark(|s| &mut s.cached).is_none());
        assert_eq!(s.bars(), s.cached);
        s.snapshot = Some(Duration::ZERO);
        assert_eq!(s.bars(), Some(Duration::ZERO));
    }

    #[test]
    fn milliseconds_are_rounded() {
        assert_eq!(ms(Duration::from_micros(12_400)), "12 ms");
        assert_eq!(ms(Duration::from_millis(1_500)), "1500 ms");
    }
}
