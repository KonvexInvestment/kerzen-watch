//! Live-Zusammenführung (Plan S5.2), rein.
//!
//! Die Verbindung zur TWS läuft in Sitzungen (Crate `kw-ib`); jede Sitzung hat
//! eine Nummer, die mit jedem Neustart wächst. Sie liefert erst einen
//! Snapshot (die Historie bis jetzt), dann Updates der laufenden Kerze.
//!
//! - **Snapshot:** wird geprüft wie eine Testdatei ([`Series::new`]) und
//!   ersetzt den Zeitraum, den er abdeckt ([`Span`], wie IB ihn mit `End`
//!   meldet, erweitert um seine eigenen Kerzen): Jede alte Kerze darin
//!   fällt weg, auch eine, die der Snapshot nicht mehr enthält (Codex S5 R1).
//!   Der erste Snapshot nach einem Neustart füllt so die Lücke des Ausfalls.
//! - **Lücke:** Endet die bisher beobachtete Zeit vor dem Anfang des
//!   Zeitraums, reichte der Ausfall über ihn hinaus; was dazwischen lag, ist
//!   unbekannt. Beobachtet ist ein Snapshot bis zu seiner Abfragezeit, ein
//!   Update bis zum Beginn seiner Kerze: Die laufende Kerze vor dem Ausfall
//!   kann unvollständig sein und gehört zur Lücke (Codex S5 R3).
//!   Dieses Intervall bleibt offen, bis spätere Snapshots es abdecken; ein
//!   teilweise gedecktes Intervall bleibt mit seinem Rest offen. Markiert
//!   wird je offenem Intervall die erste Kerze danach ([`LiveSeries::gaps`]).
//! - **Update:** ersetzt die Kerze mit gleicher Zeit oder fügt sie sortiert
//!   ein. Eine ungültige Kerze wird abgewiesen und gezählt.
//! - **Sitzungen:** Daten einer älteren Sitzung als der des letzten
//!   Snapshots werden verworfen, ebenso Updates einer Sitzung, deren
//!   Snapshot noch fehlt.
//! - **Aus dem Cache** ([`LiveSeries::seeded`], Funktion „Leistung“): eine
//!   Reihe ohne Sitzung, beobachtet bis zum Beginn ihrer letzten Kerze; der
//!   nächste Snapshot ersetzt seinen Zeitraum wie sonst auch.
//! - **Änderung eines Updates** ([`LiveSeries::apply_update`]): welche
//!   Kerze ersetzt oder eingefügt wurde, damit das Fenster seine Kopie an
//!   derselben Stelle ändert, statt sie ganz neu zu bauen.

use crate::bar::{Bar, BarError, BarSize, Series, SeriesError};

/// Zeitraum eines Snapshots in Unix-Sekunden, beide Enden eingeschlossen:
/// Anfang und Ende, die IB mit `End` meldet (Anfang des angefragten
/// Fensters, Zeitpunkt der Abfrage).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: i64,
    pub to: i64,
}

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
    /// Zeitraum mit Ende vor dem Anfang.
    InvalidSpan(Span),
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
            Refused::InvalidSpan(s) => write!(f, "Zeitraum {} bis {} ungültig", s.from, s.to),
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
    /// Offene Lücken als halboffene Intervalle `[von, bis)`, aufsteigend
    /// und ohne Überlappung.
    holes: Vec<(i64, i64)>,
    /// Ende (exklusiv) der beobachteten Zeit, auch ohne Kerze darin (Codex
    /// S5 R2: ruhige Zeit nach dem letzten Handel ist keine Lücke): bei
    /// Snapshots bis zur Abfragezeit, bei Updates bis zum Beginn ihrer
    /// Kerze, nicht bis zu deren Ende (Codex S5 R3).
    covered: Option<i64>,
    /// Sitzung des letzten Snapshots; 0 = noch keiner.
    session: u64,
    rejected: u64,
}

/// Was ein Update an der Reihe geändert hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Unchanged,
    /// Die Kerze an dieser Stelle hat neue Werte.
    Replaced(usize),
    /// An dieser Stelle steht eine neue Kerze; die folgenden rücken auf.
    Inserted(usize),
}

/// Zieht `[from, to)` von jedem Intervall ab.
fn subtract(holes: &[(i64, i64)], from: i64, to: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for &(a, b) in holes {
        if b <= from || a >= to {
            out.push((a, b));
            continue;
        }
        if a < from {
            out.push((a, from));
        }
        if b > to {
            out.push((to, b));
        }
    }
    out
}

impl LiveSeries {
    pub fn new(bar_size: BarSize) -> LiveSeries {
        LiveSeries {
            bar_size,
            bars: Vec::new(),
            holes: Vec::new(),
            covered: None,
            session: 0,
            rejected: 0,
        }
    }

    /// Reihe aus dem Cache, ohne Sitzung. Beobachtet ist sie bis zum
    /// Beginn ihrer letzten Kerze, wie nach einem Update.
    pub fn seeded(bar_size: BarSize, bars: Vec<Bar>) -> Result<LiveSeries, SeriesError> {
        let series = Series::new(bar_size, bars)?;
        let covered = series.bars().last().and_then(|b| b.time.checked_add(1));
        Ok(LiveSeries {
            bar_size,
            bars: series.bars().to_vec(),
            holes: Vec::new(),
            covered,
            session: 0,
            rejected: 0,
        })
    }

    pub fn bar_size(&self) -> BarSize {
        self.bar_size
    }

    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    /// Je offener Lücke die Zeit der ersten Kerze danach, aufsteigend; nur
    /// wenn es davor und danach Kerzen gibt.
    pub fn gaps(&self) -> Vec<i64> {
        let mut out: Vec<i64> = Vec::new();
        for &(a, b) in &self.holes {
            let before = self.bars.partition_point(|x| x.time < a);
            let after = self.bars.partition_point(|x| x.time < b);
            if before > 0
                && let Some(next) = self.bars.get(after)
                && out.last() != Some(&next.time)
            {
                out.push(next.time);
            }
        }
        out
    }

    /// Offene Lücken als halboffene Intervalle `[von, bis)`.
    pub fn holes(&self) -> &[(i64, i64)] {
        &self.holes
    }

    /// Sitzung des letzten Snapshots; 0, solange keiner kam.
    pub fn session(&self) -> u64 {
        self.session
    }

    /// Zahl der abgewiesenen Kerzen aus Updates.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Übernimmt den Snapshot der Sitzung `session` über den Zeitraum
    /// `span`. `Ok(true)`, wenn sich die Reihe oder ihre Lücken geändert
    /// haben.
    pub fn snapshot(&mut self, session: u64, span: Span, bars: Vec<Bar>) -> Result<bool, Refused> {
        if session < self.session {
            return Err(Refused::OldSession {
                session,
                current: self.session,
            });
        }
        if span.to < span.from {
            return Err(Refused::InvalidSpan(span));
        }
        let snap = Series::new(self.bar_size, bars).map_err(Refused::InvalidSnapshot)?;
        self.session = session;
        let snap = snap.bars();
        // Zeitraum samt eigener Kerzen; die erste kann vor dem gemeldeten
        // Anfang beginnen (Kerze, in die der Anfang fällt).
        let from = snap.first().map_or(span.from, |b| b.time.min(span.from));
        let to = snap.last().map_or(span.to, |b| b.time.max(span.to));
        // Beobachtet bis zur Abfragezeit; die letzte Kerze kann danach noch
        // laufen (Codex S5 R3).
        let covered_end = to.saturating_add(1);
        let mut holes = self.holes.clone();
        let old_end = self.covered;
        if let Some(old_end) = old_end
            && old_end < from
        {
            let at = holes.partition_point(|&(a, _)| a < old_end);
            holes.insert(at, (old_end, from));
        }
        let holes = subtract(&holes, from, covered_end);
        let start = self.bars.partition_point(|b| b.time < from);
        let end = self.bars.partition_point(|b| b.time <= to);
        let changed = self.bars[start..end] != *snap || holes != self.holes;
        self.bars.splice(start..end, snap.iter().copied());
        self.holes = holes;
        self.covered = self.covered.max(Some(covered_end));
        Ok(changed)
    }

    /// Übernimmt ein Update der Sitzung `session`. `Ok(true)`, wenn sich
    /// die Reihe geändert hat.
    pub fn update(&mut self, session: u64, bar: Bar) -> Result<bool, Refused> {
        self.apply_update(session, bar)
            .map(|e| e != Edit::Unchanged)
    }

    /// Ältere Kerzen vor den Anfang der Reihe (Funktion „Schneller“):
    /// übernimmt nur die vor der ersten Kerze, geprüft wie ein Snapshot.
    /// Zwischen ihnen und dem bisherigen Anfang entsteht keine Lücke: Die
    /// Abfrage endet am bisherigen Anfang. Eine leere Reihe nimmt nichts;
    /// ihr Anfang kommt mit dem Snapshot. Ergebnis: Zahl der neuen Kerzen.
    pub fn prepend(&mut self, bars: Vec<Bar>) -> Result<usize, Refused> {
        let Some(first) = self.bars.first().map(|b| b.time) else {
            return Ok(0);
        };
        let older: Vec<Bar> = bars.into_iter().filter(|b| b.time < first).collect();
        if older.is_empty() {
            return Ok(0);
        }
        let older = Series::new(self.bar_size, older).map_err(Refused::InvalidSnapshot)?;
        let n = older.bars().len();
        self.bars.splice(0..0, older.bars().iter().copied());
        Ok(n)
    }

    /// Wie [`Self::update`], mit der Stelle der Änderung.
    pub fn apply_update(&mut self, session: u64, bar: Bar) -> Result<Edit, Refused> {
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
        // Das Update belegt den Beginn seiner Kerze, nicht ihr Ende.
        self.covered = self.covered.max(bar.time.checked_add(1));
        // Fast immer die letzte Kerze oder eine neue danach.
        let at = match self.bars.last() {
            Some(last) if last.time == bar.time => Ok(self.bars.len() - 1),
            Some(last) if last.time < bar.time => Err(self.bars.len()),
            _ => self.bars.binary_search_by_key(&bar.time, |b| b.time),
        };
        match at {
            Ok(i) if self.bars[i] == bar => Ok(Edit::Unchanged),
            Ok(i) => {
                self.bars[i] = bar;
                Ok(Edit::Replaced(i))
            }
            Err(i) => {
                self.bars.insert(i, bar);
                Ok(Edit::Inserted(i))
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
            volume: 0.0,
        }
    }

    fn times(s: &LiveSeries) -> Vec<i64> {
        s.bars().iter().map(|b| b.time).collect()
    }

    #[test]
    fn older_bars_go_before_the_start_and_nothing_else_changes() {
        let mut s = LiveSeries::new(BarSize::M5);
        assert_eq!(s.prepend(vec![bar(0, 10.0)]), Ok(0), "leer nimmt nichts");
        let span = Span {
            from: 10 * M5,
            to: 12 * M5,
        };
        s.snapshot(1, span, vec![bar(10 * M5, 10.0), bar(11 * M5, 11.0)])
            .unwrap();
        let holes = s.holes().to_vec();
        // Die Kerze am Anfang und spätere fallen weg, ältere kommen davor.
        let older = vec![bar(7 * M5, 9.5), bar(8 * M5, 10.5), bar(10 * M5, 11.5)];
        assert_eq!(s.prepend(older), Ok(2));
        assert_eq!(times(&s), vec![7 * M5, 8 * M5, 10 * M5, 11 * M5]);
        assert_eq!(s.bars()[2].close, 10.0);
        assert_eq!(s.holes(), holes.as_slice());
        assert_eq!(s.prepend(vec![bar(10 * M5, 10.0)]), Ok(0));
        // Ungültige Kerzen: nichts übernommen.
        let mut broken = bar(5 * M5, 10.0);
        broken.high = 0.0;
        assert!(s.prepend(vec![broken]).is_err());
        assert_eq!(s.bars().len(), 4);
        // Updates gehen weiter ans Ende.
        assert_eq!(s.apply_update(1, bar(12 * M5, 10.0)), Ok(Edit::Inserted(4)));
    }

    /// Zeitraum genau über diese Kerzen.
    /// Zeitraum eines Snapshots, abgefragt am Ende seiner letzten Kerze.
    fn span_of(bars: &[Bar]) -> Span {
        Span {
            from: bars.first().map_or(0, |b| b.time),
            to: bars.last().map_or(0, |b| b.time + M5 - 1),
        }
    }

    fn snap(s: &mut LiveSeries, session: u64, bars: Vec<Bar>) -> Result<bool, Refused> {
        s.snapshot(session, span_of(&bars), bars)
    }

    fn live(bars: Vec<Bar>) -> LiveSeries {
        let mut s = LiveSeries::new(BarSize::M5);
        assert_eq!(snap(&mut s, 1, bars), Ok(true));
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
    fn an_update_reports_where_it_changed_the_series() {
        let mut s = live(vec![bar(0, 10.0), bar(2 * M5, 11.0)]);
        assert_eq!(s.apply_update(1, bar(2 * M5, 11.5)), Ok(Edit::Replaced(1)));
        assert_eq!(s.apply_update(1, bar(2 * M5, 11.5)), Ok(Edit::Unchanged));
        assert_eq!(s.apply_update(1, bar(3 * M5, 11.0)), Ok(Edit::Inserted(2)));
        assert_eq!(s.apply_update(1, bar(M5, 10.5)), Ok(Edit::Inserted(1)));
        assert_eq!(s.apply_update(1, bar(0, 10.5)), Ok(Edit::Replaced(0)));
        assert_eq!(times(&s), [0, M5, 2 * M5, 3 * M5]);
    }

    #[test]
    fn a_seeded_series_is_replaced_by_its_first_snapshot_in_the_span() {
        let mut s = LiveSeries::seeded(
            BarSize::M5,
            vec![bar(0, 10.0), bar(M5, 11.0), bar(2 * M5, 11.0)],
        )
        .unwrap();
        assert_eq!(s.session(), 0);
        assert!(matches!(s.update(0, bar(2 * M5, 11.5)), Ok(true)));
        // Ab M5 neu, ohne Lücke: beobachtet war bis 2·M5.
        let span = Span {
            from: M5,
            to: 3 * M5 + 10,
        };
        assert_eq!(
            s.snapshot(
                1,
                span,
                vec![bar(M5, 11.25), bar(2 * M5, 11.75), bar(3 * M5, 12.0)]
            ),
            Ok(true)
        );
        assert_eq!(times(&s), [0, M5, 2 * M5, 3 * M5]);
        assert_eq!(s.bars()[1].close, 11.25);
        assert!(s.holes().is_empty());
        // Ein Snapshot weit danach hinterlässt eine Lücke ab der letzten
        // Kerze des Caches.
        let mut s = LiveSeries::seeded(BarSize::M5, vec![bar(0, 10.0)]).unwrap();
        let span = Span {
            from: 10 * M5,
            to: 11 * M5,
        };
        assert_eq!(s.snapshot(1, span, vec![bar(10 * M5, 10.0)]), Ok(true));
        assert_eq!(s.holes(), [(1, 10 * M5)]);
        assert!(LiveSeries::seeded(BarSize::M5, vec![bar(M5, 1.0), bar(0, 1.0)]).is_err());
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
        assert_eq!(snap(&mut s, 2, vec![bar(0, 10.0), bar(M5, 11.0)]), Ok(true));
        assert_eq!(
            s.update(1, bar(2 * M5, 9.5)),
            Err(Refused::OldSession {
                session: 1,
                current: 2
            })
        );
        assert!(matches!(
            snap(&mut s, 1, vec![bar(0, 9.5)]),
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
        let new = vec![
            bar(M5, 11.25),
            bar(2 * M5, 11.5),
            bar(3 * M5, 11.75),
            bar(4 * M5, 12.0),
            bar(5 * M5, 11.0),
        ];
        assert_eq!(snap(&mut s, 2, new.clone()), Ok(true));
        assert_eq!(times(&s), [0, M5, 2 * M5, 3 * M5, 4 * M5, 5 * M5]);
        assert_eq!(&s.bars()[1..], &new[..]);
        assert_eq!(s.bars()[0].close, 10.0);
        assert!(s.gaps().is_empty());
    }

    #[test]
    fn a_bar_that_vanished_from_the_new_snapshot_is_removed() {
        // In der Überlappung gilt der Snapshot ganz: eine Kerze, die die
        // alte Sitzung hatte und die neue nicht, fällt weg.
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0), bar(2 * M5, 11.0)]);
        assert_eq!(
            snap(&mut s, 2, vec![bar(0, 10.0), bar(2 * M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [0, 2 * M5]);
    }

    #[test]
    fn bars_at_the_edges_of_the_span_vanish_too() {
        // Codex S5 R1: Der Zeitraum reicht weiter als die gelieferten
        // Kerzen; alte Kerzen am Rand (0 und 3·M5) fallen ebenfalls weg.
        let mut s = live(vec![
            bar(0, 10.0),
            bar(M5, 11.0),
            bar(2 * M5, 11.0),
            bar(3 * M5, 11.0),
        ]);
        let span = Span {
            from: 0,
            to: 3 * M5 + 120,
        };
        assert_eq!(
            s.snapshot(2, span, vec![bar(M5, 11.0), bar(2 * M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [M5, 2 * M5]);
        // Die erste Kerze darf vor dem gemeldeten Anfang beginnen.
        let span = Span { from: 90, to: 400 };
        assert_eq!(
            s.snapshot(3, span, vec![bar(0, 10.0), bar(M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [0, M5, 2 * M5]);
    }

    #[test]
    fn an_empty_snapshot_clears_its_span() {
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0), bar(5 * M5, 11.0)]);
        let span = Span {
            from: M5,
            to: 3 * M5,
        };
        assert_eq!(s.snapshot(2, span, Vec::new()), Ok(true));
        assert_eq!(times(&s), [0, 5 * M5]);
        assert_eq!(s.session(), 2);
        assert_eq!(s.snapshot(3, span, Vec::new()), Ok(false));
        let back = Span { from: 5, to: 1 };
        assert_eq!(
            s.snapshot(4, back, Vec::new()),
            Err(Refused::InvalidSpan(back))
        );
    }

    #[test]
    fn the_same_snapshot_again_changes_nothing() {
        let bars = vec![bar(0, 10.0), bar(M5, 11.0)];
        let mut s = live(bars.clone());
        assert_eq!(snap(&mut s, 2, bars), Ok(false));
        assert_eq!(s.session(), 2);
    }

    #[test]
    fn duplicate_times_in_a_snapshot_are_refused() {
        let mut s = live(vec![bar(0, 10.0)]);
        assert!(matches!(
            snap(&mut s, 2, vec![bar(M5, 10.0), bar(M5, 10.0)]),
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
            snap(&mut s, 2, vec![bar(10 * M5, 11.0), bar(11 * M5, 11.0)]),
            Ok(true)
        );
        assert_eq!(times(&s), [0, M5, 10 * M5, 11 * M5]);
        assert_eq!(s.holes(), [(2 * M5, 10 * M5)]);
        assert_eq!(s.gaps(), [10 * M5]);
        // Ein späterer Snapshot, der über die Stelle reicht, hebt sie auf.
        assert_eq!(
            snap(&mut s, 3, (0..12).map(|i| bar(i * M5, 11.0)).collect()),
            Ok(true)
        );
        assert!(s.gaps().is_empty() && s.holes().is_empty());
        assert_eq!(s.bars().len(), 12);
    }

    #[test]
    fn a_partly_filled_gap_keeps_its_rest() {
        // Codex S5 R1: Lücke 2·M5 bis 10·M5; ein Snapshot ab 6·M5 deckt nur
        // ihren hinteren Teil. Offen bleibt 2·M5 bis 6·M5, markiert vor 6·M5.
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        snap(&mut s, 2, vec![bar(10 * M5, 11.0), bar(11 * M5, 11.0)]).unwrap();
        assert_eq!(
            snap(&mut s, 3, (6..13).map(|i| bar(i * M5, 11.0)).collect()),
            Ok(true)
        );
        assert_eq!(s.holes(), [(2 * M5, 6 * M5)]);
        assert_eq!(s.gaps(), [6 * M5]);
        // Ein Snapshot mitten in der Lücke teilt sie.
        let mut s = live(vec![bar(0, 10.0)]);
        snap(&mut s, 2, vec![bar(20 * M5, 11.0)]).unwrap();
        snap(&mut s, 3, vec![bar(5 * M5, 11.0), bar(6 * M5, 11.0)]).unwrap();
        assert_eq!(s.holes(), [(M5, 5 * M5), (7 * M5, 20 * M5)]);
        assert_eq!(s.gaps(), [5 * M5, 20 * M5]);
    }

    #[test]
    fn gemini_r2_sequences_keep_the_holes_sorted() {
        // Gemini S5 R2: wiederholter leerer Snapshot, geleerte Endkerzen.
        let span = |from: i64, to: i64| Span {
            from: from * M5,
            to: to * M5,
        };
        let mut s = live(vec![bar(0, 10.0), bar(M5, 10.0)]);
        s.snapshot(2, span(10, 11), vec![]).unwrap();
        assert_eq!(s.holes(), [(2 * M5, 10 * M5)]);
        assert_eq!(s.snapshot(3, span(10, 11), vec![]), Ok(false));
        assert_eq!(s.holes(), [(2 * M5, 10 * M5)]);
        s.snapshot(4, span(15, 16), vec![bar(15 * M5, 10.0)])
            .unwrap();
        assert_eq!(s.holes(), [(2 * M5, 10 * M5), (11 * M5 + 1, 15 * M5)]);
        assert_eq!(s.gaps(), [15 * M5]);
    }

    proptest::proptest! {
        /// Beliebige Folgen von Snapshots und Updates: Lücken bleiben
        /// aufsteigend, ohne Überlappung und innerhalb der belegten Zeit;
        /// die Marken steigen streng (Gemini S5 R2).
        #[test]
        fn holes_stay_sorted_and_disjoint(
            steps in proptest::collection::vec(
                (0u8..3, 0i64..60, 0i64..20, proptest::collection::vec(0i64..80, 0..6)),
                1..25,
            )
        ) {
            let mut s = LiveSeries::new(BarSize::M5);
            let mut session = 0;
            for (kind, from, len, times) in steps {
                if kind == 0 && session > 0 {
                    let _ = s.update(session, bar(from * M5, 10.0));
                    continue;
                }
                session += 1;
                let mut t: Vec<i64> = times.into_iter().map(|x| x * M5).collect();
                t.sort_unstable();
                t.dedup();
                let span = Span { from: from * M5, to: (from + len) * M5 };
                let bars = t.into_iter().map(|x| bar(x, 10.0)).collect();
                let _ = s.snapshot(session, span, bars);
            }
            for w in s.holes().windows(2) {
                proptest::prop_assert!(w[0].1 < w[1].0, "{:?}", s.holes());
            }
            for &(a, b) in s.holes() {
                proptest::prop_assert!(a < b, "{:?}", s.holes());
            }
            let gaps = s.gaps();
            for w in gaps.windows(2) {
                proptest::prop_assert!(w[0] < w[1], "{gaps:?}");
            }
        }
    }

    #[test]
    fn a_candle_still_running_before_a_long_outage_is_marked() {
        // Codex S5 R3: Snapshot mitten in der Kerze 2·M5, ein Update kurz
        // danach, dann ein Ausfall länger als der Zeitraum des nächsten
        // Snapshots, der genau am Ende dieser Kerze beginnt. Die Kerze kann
        // unvollständig sein: Lücke, Marke an der ersten Kerze danach.
        let mut s = LiveSeries::new(BarSize::M5);
        s.snapshot(
            1,
            Span {
                from: 0,
                to: 2 * M5 + 30,
            },
            vec![bar(0, 10.0), bar(M5, 10.0), bar(2 * M5, 10.0)],
        )
        .unwrap();
        s.update(1, bar(2 * M5, 10.5)).unwrap();
        s.snapshot(
            2,
            Span {
                from: 3 * M5,
                to: 9 * M5,
            },
            vec![bar(3 * M5, 11.0), bar(4 * M5, 11.0)],
        )
        .unwrap();
        assert_eq!(s.holes(), [(2 * M5 + 31, 3 * M5)]);
        assert_eq!(s.gaps(), [3 * M5]);
        // Ein späterer Snapshot über die Kerze schließt die Lücke.
        s.snapshot(
            3,
            Span {
                from: 0,
                to: 9 * M5,
            },
            (0..5).map(|i| bar(i * M5, 10.0)).collect(),
        )
        .unwrap();
        assert!(s.holes().is_empty() && s.gaps().is_empty());
    }

    #[test]
    fn quiet_time_after_the_last_trade_is_no_gap() {
        // Codex S5 R2: Snapshot über 0 bis 24·M5, letzter Handel bei 6·M5;
        // der nächste Snapshot beginnt bei 12·M5. Belegt ist alles.
        let mut s = LiveSeries::new(BarSize::M5);
        let quiet = Span {
            from: 0,
            to: 24 * M5,
        };
        s.snapshot(1, quiet, (0..7).map(|i| bar(i * M5, 10.0)).collect())
            .unwrap();
        s.snapshot(
            2,
            Span {
                from: 12 * M5,
                to: 36 * M5,
            },
            vec![bar(30 * M5, 10.0)],
        )
        .unwrap();
        assert!(s.holes().is_empty() && s.gaps().is_empty());
        // Ein Update belegt nur den Beginn seiner Kerze; sie kann vor dem
        // Ausfall unvollständig geblieben sein (Codex S5 R3).
        let mut s = live(vec![bar(0, 10.0)]);
        s.update(1, bar(2 * M5, 10.0)).unwrap();
        s.snapshot(
            2,
            Span {
                from: 8 * M5,
                to: 9 * M5,
            },
            vec![bar(9 * M5, 10.0)],
        )
        .unwrap();
        assert_eq!(s.holes(), [(2 * M5 + 1, 8 * M5)]);
        // Ein leerer Snapshot belegt seinen Zeitraum ebenso.
        let mut s = live(vec![bar(0, 10.0)]);
        s.snapshot(
            2,
            Span {
                from: M5,
                to: 10 * M5,
            },
            vec![],
        )
        .unwrap();
        // Die nächste Sitzung fragt rückwärts ab „jetzt“ ab und überlappt.
        s.snapshot(
            3,
            Span {
                from: 10 * M5,
                to: 12 * M5,
            },
            vec![bar(12 * M5, 10.0)],
        )
        .unwrap();
        assert!(s.holes().is_empty());
    }

    #[test]
    fn a_snapshot_that_starts_right_after_the_last_bar_is_no_gap() {
        let mut s = live(vec![bar(0, 10.0), bar(M5, 11.0)]);
        assert_eq!(snap(&mut s, 2, vec![bar(2 * M5, 11.0)]), Ok(true));
        assert!(s.gaps().is_empty() && s.holes().is_empty());
    }

    #[test]
    fn an_aborted_session_leaves_its_updates_until_the_next_snapshot() {
        // Session 1 bricht nach einem Update ab; Session 2 bringt die Kerze
        // mit dem endgültigen Wert.
        let mut s = live(vec![bar(0, 10.0)]);
        assert_eq!(s.update(1, bar(M5, 10.5)), Ok(true));
        assert_eq!(
            snap(&mut s, 2, vec![bar(0, 10.0), bar(M5, 10.75)]),
            Ok(true)
        );
        assert_eq!(s.bars()[1].close, 10.75);
    }
}
