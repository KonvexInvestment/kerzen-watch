//! Prüfung eines `stream()` in der Probe (Plan S1.2), rein und mit
//! eingesetzter Uhr testbar.
//!
//! Verlangt wird die Folge `Historical → End → Update`:
//! - `End` binnen [`SNAPSHOT_DEADLINE`](crate::ib::SNAPSHOT_DEADLINE) nach dem Start,
//! - ist die Börse beim `End` zu (laut Handelszeitplan), endet die Prüfung
//!   dort; Update und Takt sind dann „verschoben“ auf die Handelszeit,
//! - ist die Börse offen, muss binnen `first_update_wait` ein Update kommen;
//!   danach läuft der Stream `after_first_update` weiter, und es braucht
//!   mindestens zwei Updates in diesem Fenster, damit ein Abstand gemessen ist,
//! - schließt die Börse während der Beobachtung, ist der Takt „verschoben“,
//! - eine Störung der Verbindung ([`StreamCheck::interrupt`]) lässt die
//!   Prüfung scheitern.
//!
//! Den Börsenstatus setzt der Aufrufer vor jedem Lesen in
//! [`StreamCheck::market_open`]. Zeitstempel setzt er beim Lesen des
//! Ereignisses; er muss jedes Abo ab dem Öffnen laufend lesen, sonst misst er
//! das Leeren einer Warteschlange. Deshalb meldet er jedes Lesen mit
//! [`StreamCheck::reading`]; liegt zwischen zwei Lesevorgängen mehr als
//! `max_read_gap` (etwa weil ein Schreibvorgang blockierte), ist der Takt
//! nicht messbar und die Prüfung scheitert. Ein Ereignis wird erst gegen die Fristen
//! zu seinem Lesezeitpunkt geprüft und dann gezählt, damit ein verspätetes
//! Update eine schon verpasste Frist nicht nachträglich erfüllt.

use std::time::{Duration, Instant};

use crate::classify::ErrorClass;

/// Ereignis eines Streams.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Historical {
        bars: usize,
    },
    End,
    Update,
    /// Meldung auf dem Abo, das Abo bleibt offen.
    Notice {
        code: i32,
        text: String,
    },
    /// Endgültiger Fehler auf dem Abo.
    Error {
        class: Option<ErrorClass>,
        text: String,
    },
    /// Das Abo endete, ohne dass wir es abgebrochen haben.
    Terminated,
}

/// Ergebnis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// Bis `End` bestanden; Update und Takt folgen zur Handelszeit.
    Deferred(String),
    Failed(String),
}

/// Fristen der Prüfung.
#[derive(Debug, Clone, Copy)]
pub struct StreamLimits {
    pub snapshot: Duration,
    pub first_update_wait: Duration,
    pub after_first_update: Duration,
    /// Größter erlaubter Abstand zwischen zwei Lesevorgängen.
    pub max_read_gap: Duration,
}

/// Zustand der Prüfung eines Streams.
#[derive(Debug, Clone)]
pub struct StreamCheck {
    opened: Instant,
    /// Börse laut Handelszeitplan offen; der Aufrufer hält das aktuell.
    pub market_open: bool,
    limits: StreamLimits,
    pub historical: Option<(Instant, usize)>,
    pub end: Option<Instant>,
    pub updates: Vec<Instant>,
    pub notices: Vec<String>,
    /// Das Abo endete von der Gegenseite (Fehler oder Ende ohne unseren
    /// Abbruch); ibapi schreibt dann kein Cancel mehr.
    pub ended_by_server: bool,
    last_read: Instant,
    verdict: Option<Verdict>,
}

impl StreamCheck {
    pub fn new(opened: Instant, market_open: bool, limits: StreamLimits) -> Self {
        StreamCheck {
            opened,
            market_open,
            limits,
            historical: None,
            end: None,
            updates: Vec::new(),
            notices: Vec::new(),
            ended_by_server: false,
            last_read: opened,
            verdict: None,
        }
    }

    /// Meldet, dass der Aufrufer das Abo zum Zeitpunkt `at` liest, vor dem
    /// Lesen der Ereignisse. Ein zu großer Abstand seit dem letzten Lesen
    /// (oder dem Öffnen) lässt die Prüfung scheitern: Was in der Lücke
    /// ankam, hätte falsche Zeitstempel.
    pub fn reading(&mut self, at: Instant) {
        let gap = at.saturating_duration_since(self.last_read);
        self.last_read = at;
        if gap > self.limits.max_read_gap {
            self.fail(format!(
                "Lesen {:.1} s unterbrochen (erlaubt {:.1} s), Zeiten nicht messbar",
                gap.as_secs_f64(),
                self.limits.max_read_gap.as_secs_f64()
            ));
        }
    }

    pub fn verdict(&self) -> Option<&Verdict> {
        self.verdict.as_ref()
    }

    pub fn is_done(&self) -> bool {
        self.verdict.is_some()
    }

    fn fail(&mut self, why: impl Into<String>) {
        if self.verdict.is_none() {
            self.verdict = Some(Verdict::Failed(why.into()));
        }
    }

    /// Verarbeitet ein Ereignis, das zum Zeitpunkt `at` gelesen wurde.
    pub fn on_event(&mut self, at: Instant, event: StreamEvent) {
        if self.verdict.is_some() {
            return;
        }
        match event {
            StreamEvent::Historical { bars } => {
                if self.historical.is_some() {
                    self.fail("zweites Historical");
                } else {
                    self.historical = Some((at, bars));
                }
            }
            StreamEvent::End => {
                if self.historical.is_none() {
                    self.fail("End vor Historical");
                } else if self.end.is_some() {
                    self.fail("zweites End");
                } else if at.duration_since(self.opened) > self.limits.snapshot {
                    self.fail(format!(
                        "End erst nach {:.1} s (Frist {} s)",
                        at.duration_since(self.opened).as_secs_f64(),
                        self.limits.snapshot.as_secs()
                    ));
                } else {
                    self.end = Some(at);
                    if !self.market_open {
                        self.verdict = Some(Verdict::Deferred(
                            "Börse zu: Update und Takt folgen zur Handelszeit".into(),
                        ));
                    }
                }
            }
            StreamEvent::Update => {
                if self.end.is_none() {
                    self.fail("Update vor End");
                } else {
                    // Erst die Fristen zum Lesezeitpunkt, dann zählen.
                    self.tick(at);
                    if self.verdict.is_none() {
                        self.updates.push(at);
                    }
                }
            }
            StreamEvent::Notice { code, text } => self.notices.push(format!("[{code}] {text}")),
            StreamEvent::Error { class, text } => {
                self.ended_by_server = true;
                match class {
                    Some(c) => self.fail(format!("Fehler {c:?}: {text}")),
                    None => self.fail(format!("Fehler: {text}")),
                }
            }
            StreamEvent::Terminated => {
                self.ended_by_server = true;
                self.fail("Abo endete ohne eigenen Abbruch");
            }
        }
    }

    /// Bricht die Prüfung wegen einer Störung ab (etwa TWS-Meldung 1100).
    pub fn interrupt(&mut self, why: impl Into<String>) {
        self.fail(why);
    }

    /// Prüft die Fristen zum Zeitpunkt `now`.
    pub fn tick(&mut self, now: Instant) {
        if self.verdict.is_some() {
            return;
        }
        let Some(end) = self.end else {
            if now.duration_since(self.opened) > self.limits.snapshot {
                self.fail(format!(
                    "kein End binnen {} s",
                    self.limits.snapshot.as_secs()
                ));
            }
            return;
        };
        if !self.market_open {
            self.verdict = Some(Verdict::Deferred(
                "Börse schloss während der Beobachtung: Takt folgt zur Handelszeit".into(),
            ));
            return;
        }
        match self.updates.first() {
            None if now.duration_since(end) > self.limits.first_update_wait => self.fail(format!(
                "kein Update binnen {} s nach End, obwohl die Börse offen ist",
                self.limits.first_update_wait.as_secs()
            )),
            Some(&first) if now.duration_since(first) >= self.limits.after_first_update => {
                if self.updates.len() >= 2 {
                    self.verdict = Some(Verdict::Passed);
                } else {
                    self.fail("nur ein Update, kein Abstand messbar");
                }
            }
            _ => {}
        }
    }

    /// Abstände zwischen den Updates in Sekunden.
    pub fn gaps(&self) -> Vec<f64> {
        self.updates
            .windows(2)
            .map(|w| w[1].duration_since(w[0]).as_secs_f64())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: StreamLimits = StreamLimits {
        snapshot: Duration::from_secs(30),
        first_update_wait: Duration::from_secs(30),
        after_first_update: Duration::from_secs(120),
        max_read_gap: Duration::from_secs(2),
    };

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn open_market_passes_with_cadence() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0 + s(1), StreamEvent::Historical { bars: 400 });
        c.on_event(t0 + s(2), StreamEvent::End);
        for k in 0..24 {
            c.on_event(t0 + s(5 + 5 * k), StreamEvent::Update);
            c.tick(t0 + s(5 + 5 * k));
        }
        assert!(!c.is_done(), "erst 120 s nach dem ersten Update fertig");
        c.tick(t0 + s(125));
        assert_eq!(c.verdict(), Some(&Verdict::Passed));
        assert!(c.gaps().iter().all(|&g| (g - 5.0).abs() < 1e-9));
    }

    #[test]
    fn closed_market_completes_at_end() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, false, LIMITS);
        c.on_event(t0 + s(1), StreamEvent::Historical { bars: 42 });
        c.on_event(t0 + s(2), StreamEvent::End);
        assert!(matches!(c.verdict(), Some(Verdict::Deferred(_))));
    }

    #[test]
    fn open_market_without_update_fails() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(1), StreamEvent::End);
        c.tick(t0 + s(31));
        assert!(!c.is_done());
        c.tick(t0 + s(32));
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("kein Update")));
    }

    #[test]
    fn order_is_enforced() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::End);
        assert_eq!(
            c.verdict(),
            Some(&Verdict::Failed("End vor Historical".into()))
        );

        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0, StreamEvent::Update);
        assert_eq!(c.verdict(), Some(&Verdict::Failed("Update vor End".into())));
    }

    #[test]
    fn late_end_fails_even_if_read_late() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0 + s(1), StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(31), StreamEvent::End);
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("End erst nach")));
    }

    #[test]
    fn no_end_within_snapshot_deadline_fails() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0 + s(1), StreamEvent::Historical { bars: 1 });
        c.tick(t0 + s(30));
        assert!(!c.is_done());
        c.tick(t0 + s(31));
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("kein End")));
    }

    #[test]
    fn single_update_is_not_a_cadence() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(1), StreamEvent::End);
        c.on_event(t0 + s(5), StreamEvent::Update);
        c.tick(t0 + s(125));
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("nur ein Update")));
    }

    #[test]
    fn errors_keep_their_class_and_termination_fails() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(
            t0,
            StreamEvent::Error {
                class: Some(ErrorClass::Permission),
                text: "No market data permissions".into(),
            },
        );
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("Permission")));

        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0, StreamEvent::Terminated);
        assert!(
            matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("ohne eigenen Abbruch"))
        );
    }

    #[test]
    fn late_first_update_cannot_rescue_a_missed_deadline() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(1), StreamEvent::End);
        // Erst 32 s nach End gelesen, ohne Tick dazwischen
        c.on_event(t0 + s(33), StreamEvent::Update);
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("kein Update")));
        assert!(c.updates.is_empty());
    }

    #[test]
    fn update_read_after_the_window_does_not_count() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(1), StreamEvent::End);
        c.on_event(t0 + s(5), StreamEvent::Update);
        // Das zweite Update wird erst nach Ablauf der 120 s gelesen.
        c.on_event(t0 + s(126), StreamEvent::Update);
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("nur ein Update")));
        assert_eq!(c.updates.len(), 1);
    }

    #[test]
    fn market_status_is_read_at_end_and_during_observation() {
        let t0 = Instant::now();
        // Beim Start zu, beim End offen: volle Prüfung
        let mut c = StreamCheck::new(t0, false, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.market_open = true;
        c.on_event(t0 + s(1), StreamEvent::End);
        assert!(!c.is_done());
        // Schluss während der Beobachtung: verschoben, nicht gescheitert
        c.on_event(t0 + s(5), StreamEvent::Update);
        c.market_open = false;
        c.tick(t0 + s(40));
        assert!(matches!(c.verdict(), Some(Verdict::Deferred(m)) if m.contains("schloss")));
    }

    #[test]
    fn interruption_fails_an_otherwise_good_stream() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(t0, StreamEvent::Historical { bars: 1 });
        c.on_event(t0 + s(1), StreamEvent::End);
        c.on_event(t0 + s(5), StreamEvent::Update);
        c.on_event(t0 + s(10), StreamEvent::Update);
        c.interrupt("Verbindung: [1100] Connectivity between IB and TWS has been lost");
        c.tick(t0 + s(125));
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("1100")));
    }

    #[test]
    fn notices_do_not_end_the_check() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.on_event(
            t0,
            StreamEvent::Notice {
                code: 2104,
                text: "ok".into(),
            },
        );
        assert!(!c.is_done());
        assert_eq!(c.notices, ["[2104] ok"]);
    }

    #[test]
    fn stalled_reading_makes_the_cadence_unmeasurable() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        c.reading(t0 + Duration::from_millis(20));
        c.on_event(t0 + s(1), StreamEvent::Historical { bars: 10 });
        c.on_event(t0 + s(1), StreamEvent::End);
        c.reading(t0 + s(2));
        c.on_event(t0 + s(2), StreamEvent::Update);
        // Ein Schreibvorgang blockiert 12 s; zwei Updates warten in der Schlange.
        c.reading(t0 + s(14));
        c.on_event(t0 + s(14), StreamEvent::Update);
        c.on_event(t0 + s(14), StreamEvent::Update);
        assert!(matches!(c.verdict(), Some(Verdict::Failed(m)) if m.contains("unterbrochen")));
        assert_eq!(c.updates.len(), 1, "Updates aus der Lücke zählen nicht");
    }

    #[test]
    fn regular_reading_is_fine_and_server_end_is_noted() {
        let t0 = Instant::now();
        let mut c = StreamCheck::new(t0, true, LIMITS);
        for k in 1..100 {
            c.reading(t0 + Duration::from_millis(20 * k));
        }
        assert!(!c.is_done());
        assert!(!c.ended_by_server);
        c.on_event(t0 + s(2), StreamEvent::Terminated);
        assert!(c.ended_by_server);
    }
}
