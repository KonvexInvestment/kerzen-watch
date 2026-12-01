//! Live-Zusammenführung (Plan S5.2), rein.
//!
//! Die Verbindung zur TWS läuft in Sitzungen (Crate `kw-ib`); jede Sitzung hat
//! eine Nummer, die mit jedem Neustart wächst. Sie liefert erst einen
//! Snapshot (die Historie bis jetzt), dann Updates der laufenden Kerze.
//!
//! - **Snapshot:** wird geprüft wie eine Testdatei ([`Series::new`]) und
//!   ersetzt den überlappenden Bereich nach Zeitstempel, also alle Kerzen
//!   von seiner ersten bis zu seiner letzten Zeit. Der erste Snapshot nach
//!   einem Neustart füllt so die Lücke des Ausfalls.
//! - **Lücke:** Endet die bisherige Reihe vor dem Anfang des Snapshots und
//!   schließt er nicht direkt an, reichte der Ausfall über den Anfang des
//!   Snapshots hinaus; was dazwischen lag, ist unbekannt. Die Zeit seiner
//!   ersten Kerze wird als Lücke markiert. Ein späterer Snapshot, der über
//!   die Stelle reicht, hebt die Markierung auf.
//! - **Update:** ersetzt die Kerze mit gleicher Zeit oder fügt sie sortiert
//!   ein. Eine ungültige Kerze wird abgewiesen und gezählt.
//! - **Sitzungen:** Daten einer älteren Sitzung als der des letzten
//!   Snapshots werden verworfen, ebenso Updates einer Sitzung, deren
//!   Snapshot noch fehlt.

use crate::bar::{Bar, BarError, BarSize, Series, SeriesError};

/// Warum Live-Daten nicht übernommen wurden.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// Daten einer älteren Sitzung.
    OldSession { session: u64, current: u64 },
    /// Update einer Sitzung, deren Snapshot noch nicht da ist.
    NoSnapshot { session: u64 },
    /// Die Kerze eines Updates verletzt eine Prüfregel oder hat keine
    /// gültige Zeit.
    InvalidBar(BarError),
    /// Zeit außerhalb der Jahre −9999 bis 9999.
    TimeOutOfRange(i64),
    /// Der Snapshot ist keine gültige Reihe (etwa doppelter Zeitstempel).
    InvalidSnapshot(SeriesError),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::OldSession { session, current } => {
                write!(f, "Sitzung {session} ist älter als {current}")
            }
            Refused::NoSnapshot { session } => write!(f, "Sitzung {session} ohne Snapshot"),
            Refused::InvalidBar(e) => write!(f, "Kerze ungültig: {e}"),
            Refused::TimeOutOfRange(t) => write!(f, "Zeit {t} außerhalb des Bereichs"),
            Refused::InvalidSnapshot(e) => write!(f, "Snapshot ungültig: {e}"),
        }
    }
}

impl std::error::Error for Refused {}

/// Eine Reihe, die aus Snapshots und Updates wächst. Die Kerzen bleiben
/// immer eine gültige Reihe (Prüfregeln, streng steigende Zeiten).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSeries {
    bar_size: BarSize,
    bars: Vec<Bar>,
    gaps: Vec<i64>,
    /// Sitzung des letzten Snapshots; 0 = noch keiner.
    session: u64,
    rejected: u64,
}

impl LiveSeries {
    pub fn new(bar_size: BarSize) -> LiveSeries {
        LiveSeries {
            bar_size,
            bars: Vec::new(),
            gaps: Vec::new(),
            session: 0,
            rejected: 0,
        }
    }

    pub fn bar_size(&self) -> BarSize {
        self.bar_size
    }

    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    /// Zeiten der ersten Kerze nach jeder markierten Lücke, aufsteigend.
    pub fn gaps(&self) -> &[i64] {
        &self.gaps
    }

    /// Sitzung des letzten Snapshots; 0, solange keiner kam.
    pub fn session(&self) -> u64 {
        self.session
    }

    /// Zahl der abgewiesenen Kerzen aus Updates.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Übernimmt den Snapshot der Sitzung `session`. `Ok(true)`, wenn sich
    /// die Reihe oder ihre Lücken geändert haben.
    pub fn snapshot(&mut self, session: u64, bars: Vec<Bar>) -> Result<bool, Refused> {
        if session < self.session {
            return Err(Refused::OldSession {
                session,
                current: self.session,
            });
        }
        let snap = Series::new(self.bar_size, bars).map_err(Refused::InvalidSnapshot)?;
        self.session = session;
        let snap = snap.bars();
        let (Some(first), Some(last)) = (snap.first(), snap.last()) else {
            return Ok(false);
        };
        let (first, last) = (first.time, last.time);
        let gap = self.bars.last().is_some_and(|b| {
            b.time < first && b.time.checked_add(self.bar_size.seconds()) != Some(first)
        });
        let start = self.bars.partition_point(|b| b.time < first);
        let end = self.bars.partition_point(|b| b.time <= last);
        let gaps_before = self.gaps.clone();
        self.gaps.retain(|&g| g <= first || g > last);
        if gap && !self.gaps.contains(&first) {
            let at = self.gaps.partition_point(|&g| g < first);
            self.gaps.insert(at, first);
        }
        let changed = self.bars[start..end] != *snap || self.gaps != gaps_before;
        self.bars.splice(start..end, snap.iter().copied());
        Ok(changed)
    }

    /// Übernimmt ein Update der Sitzung `session`. `Ok(true)`, wenn sich
    /// die Reihe geändert hat.
    pub fn update(&mut self, session: u64, bar: Bar) -> Result<bool, Refused> {
        if session < self.session {
            return Err(Refused::OldSession {
                session,
                current: self.session,
            });
        }
        if session > self.session {
            return Err(Refused::NoSnapshot { session });
        }
        if let Err(e) = bar.validate() {
            self.rejected += 1;
            return Err(Refused::InvalidBar(e));
        }
        if jiff::Timestamp::from_second(bar.time).is_err() {
            self.rejected += 1;
            return Err(Refused::TimeOutOfRange(bar.time));
        }
        match self.bars.binary_search_by_key(&bar.time, |b| b.time) {
            Ok(i) if self.bars[i] == bar => Ok(false),
            Ok(i) => {
                self.bars[i] = bar;
                Ok(true)
            }
            Err(i) => {
                self.bars.insert(i, bar);
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M5: i64 = 300;

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 12.0,
            low: 9.0,
            close,
        }
    }

    fn times(s: &LiveSeries) -> Vec<i64> {
        s.bars().iter().map(|b| b.time).collect()
    }

    fn live(bars: Vec<Bar>) -> LiveSeries {
        let mut s = LiveSeries::new(BarSize::M5);
        assert_eq!(s.snapshot(1, bars), Ok(true));
        s
    }

    #[test]
    fn first_snapshot_is_the_series() {
        let s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        assert_eq!(times(&s), [0, M5]);
        assert_eq!(s.session(), 1);
        assert!(s.gaps().is_empty());
    }

    #[test]
    fn update_replaces_the_bar_with_the_same_time_or_appends() {
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        assert_eq!(s.update(1, bar(M5, 11.5)), Ok(true));
        assert_eq!(s.bars()[1].close, 11.5);
        // Dasselbe noch einmal ändert nichts.
        assert_eq!(s.update(1, bar(M5, 11.5)), Ok(false));
        assert_eq!(s.update(1, bar(2 * M5, 11.0)), Ok(true));
        assert_eq!(times(&s), [0, M5, 2 * M5]);
    }

    #[test]
    fn a_missing_bar_is_inserted_in_order() {
        let mut s = live(vec![bar(0, 10.0), bar(2 * M5, 11.0)]);
        assert_eq!(s.update(1, bar(M5, 10.5)), Ok(true));
        assert_eq!(times(&s), [0, M5, 2 * M5]);
    }

    #[test]
    fn invalid_updates_are_refused_and_counted() {
        let mut s = live(vec![bar(0, 10.0)]);
        let mut b = bar(M5, 10.0);
        b.low = 0.0;
        assert!(matches!(s.update(1, b), Err(Refused::InvalidBar(_))));
        b = bar(M5, f64::NAN);
        assert!(matches!(s.update(1, b), Err(Refused::InvalidBar(_))));
        b = bar(i64::MAX, 10.0);
        assert!(matches!(s.update(1, b), Err(Refused::TimeOutOfRange(_))));
        assert_eq!(s.rejected(), 3);
        assert_eq!(times(&s), [0]);
    }

    #[test]
    fn data_of_an_old_session_is_dropped() {
        let mut s = live(vec![bar(0, 10.0)]);
        assert_eq!(s.snapshot(2, vec![bar(0, 10.0), bar(M5, 11.0)]), Ok(true));
        assert_eq!(
            s.update(1, bar(2 * M5, 9.5)),
            Err(Refused::OldSession {
                session: 1,
                current: 2
            })
        );
        assert!(matches!(
            s.snapshot(1, vec![bar(0, 1.0)]),
            Err(Refused::OldSession { .. })
        ));
        assert_eq!(times(&s), [0, M5]);
        assert_eq!(s.bars()[0].close, 10.0);
    }

    #[test]
    fn updates_before_their_snapshot_are_dropped() {
        let mut s = live(vec![bar(0, 10.0)]);
        assert_eq!(
            s.update(2, bar(M5, 11.0)),
            Err(Refused::NoSnapshot { session: 2 })
        );
        assert_eq!(times(&s), [0]);
    }

    #[test]
    fn a_new_snapshot_replaces_the_overlap_and_keeps_the_rest() {
        // Session 1 lief bis 3·M5 und wurde abgebrochen; Session 2 meldet ab
        // M5 korrigierte Werte und zwei neue Kerzen.
        let mut s = live(vec![
            bar(0, 10.0),
            bar(M5, 11.0),
            bar(2 * M5, 11.0),
            bar(3 * M5, 11.0),
        ]);
        let snap = vec![
            bar(M5, 11.25),
            bar(2 * M5, 11.5),
            bar(3 * M5, 11.75),
            bar(4 * M5, 12.0),
            bar(5 * M5, 11.0),
        ];
        assert_eq!(s.snapshot(2, snap.clone()), Ok(true));
        assert_eq!(times(&s), [0, M5, 2 * M5, 3 * M5, 4 * M5, 5 * M5]);
        assert_eq!(&s.bars()[1..], &snap[..]);
        assert_eq!(s.bars()[0].close, 10.0);
        assert!(s.gaps().is_empty());
    }

    #[test]
    fn a_bar_that_vanished_from_the_new_snapshot_is_removed() {
        // In der Überlappung gilt der Snapshot ganz: eine Kerze, die die
        // alte Sitzung hatte und die neue nicht, fällt weg.
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0), bar(2 * M5, 11.0)]);
        assert_eq!(
            s.snapshot(2, vec![bar(0, 10.0), bar(2 * M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [0, 2 * M5]);
    }

    #[test]
    fn the_same_snapshot_again_changes_nothing() {
        let bars = vec![bar(0, 10.0), bar(M5, 11.0)];
        let mut s = live(bars.clone());
        assert_eq!(s.snapshot(2, bars), Ok(false));
        assert_eq!(s.session(), 2);
    }

    #[test]
    fn duplicate_times_in_a_snapshot_are_refused() {
        let mut s = live(vec![bar(0, 10.0)]);
        assert!(matches!(
            s.snapshot(2, vec![bar(M5, 10.0), bar(M5, 10.0)]),
            Err(Refused::InvalidSnapshot(SeriesError::NotIncreasing { .. }))
        ));
        // Der Snapshot gilt nicht, die Sitzung auch nicht.
        assert_eq!(s.session(), 1);
        assert_eq!(times(&s), [0]);
    }

    #[test]
    fn an_outage_past_the_start_of_the_snapshot_marks_a_gap() {
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        // Der neue Snapshot beginnt erst bei 10·M5: dazwischen unbekannt.
        assert_eq!(
            s.snapshot(2, vec![bar(10 * M5, 11.0), bar(11 * M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [0, M5, 10 * M5, 11 * M5]);
        assert_eq!(s.gaps(), [10 * M5]);
        // Ein späterer Snapshot, der über die Stelle reicht, hebt sie auf.
        assert_eq!(
            s.snapshot(3, (0..12).map(|i| bar(i * M5, 11.0)).collect()),
            Ok(true)
        );
        assert!(s.gaps().is_empty());
        assert_eq!(s.bars().len(), 12);
    }

    #[test]
    fn a_snapshot_that_starts_right_after_the_last_bar_is_no_gap() {
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        assert_eq!(s.snapshot(2, vec![bar(2 * M5, 11.0)]), Ok(true));
        assert!(s.gaps().is_empty());
    }

    #[test]
    fn an_empty_snapshot_keeps_the_series() {
        let mut s = live(vec![bar(0, 10.0)]);
        assert_eq!(s.snapshot(2, Vec::new()), Ok(false));
        assert_eq!(times(&s), [0]);
        assert_eq!(s.session(), 2);
    }

    #[test]
    fn an_aborted_session_leaves_its_updates_until_the_next_snapshot() {
        // Session 1 bricht nach einem Update ab; Session 2 bringt die Kerze
        // mit dem endgültigen Wert.
        let mut s = live(vec![bar(0, 10.0)]);
        assert_eq!(s.update(1, bar(M5, 10.5)), Ok(true));
        assert_eq!(s.snapshot(2, vec![bar(0, 10.0), bar(M5, 10.75)]), Ok(true));
        assert_eq!(s.bars()[1].close, 10.75);
    }
}
