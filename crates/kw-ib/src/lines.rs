//! Zählt, was kerzen-watch von den Grenzen bei IB belegt.
//!
//! Jeder Benutzername hat dort eine feste Zahl gleichzeitiger Datenlinien,
//! ab 100, mit jedem Quote Booster 100 mehr. Alle API-Programme des
//! Benutzers teilen sie. Darüber lehnt die TWS neue Kursabos mit 101 ab
//! ([`crate::classify::ErrorClass::LineLimit`]).
//!
//! Ein Abo steckt in [`Line`] und zählt, bis es verworfen ist. So stimmt
//! die Zahl auch nach Fehlern und Verbindungsabbrüchen. Der Zähler sieht
//! nur dieses Programm. Laufende Kerzen zählt er getrennt: IB nennt sie
//! bei den Datenlinien nicht.

use std::ops::Deref;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Art eines laufenden Abos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Kurse von Watchlist, Depot und Alarmen.
    Quote,
    /// Kennzahlen einer Option.
    Option,
    /// Laufende Kerzen eines Charts.
    Bars,
}

/// Laufende Abos je Art.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub quotes: u32,
    pub options: u32,
    pub bars: u32,
}

impl Usage {
    /// Sicher belegte Datenlinien.
    pub fn lines(self) -> u32 {
        self.quotes + self.options
    }

    /// Alle Abos samt laufender Kerzen, der ungünstigste Fall.
    pub fn total(self) -> u32 {
        self.lines() + self.bars
    }

    fn of(&mut self, kind: Kind) -> &mut u32 {
        match kind {
            Kind::Quote => &mut self.quotes,
            Kind::Option => &mut self.options,
            Kind::Bars => &mut self.bars,
        }
    }
}

/// Stand seit dem vorigen [`Meter::take`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub now: Usage,
    /// Höchster Stand, gemessen an [`Usage::total`].
    pub peak: Usage,
    /// Abos, die die TWS wegen belegter Datenlinien abgelehnt hat.
    pub refused: u32,
    /// Abfragen von Historie, Handelszeiten und laufenden Kerzen.
    pub history: u32,
}

/// Der Zähler. Im Programm gibt es einen, [`METER`]; er übersteht
/// Verbindungswechsel.
#[derive(Debug)]
pub struct Meter(Mutex<Report>);

pub static METER: Meter = Meter::new();

impl Meter {
    pub const fn new() -> Meter {
        let none = Usage {
            quotes: 0,
            options: 0,
            bars: 0,
        };
        Meter(Mutex::new(Report {
            now: none,
            peak: none,
            refused: 0,
            history: 0,
        }))
    }

    fn state(&self) -> MutexGuard<'_, Report> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Zählt `sub`, bis die [`Line`] verworfen ist.
    pub fn line<S>(&'static self, kind: Kind, sub: S) -> Line<S> {
        let mut s = self.state();
        *s.now.of(kind) += 1;
        if s.now.total() > s.peak.total() {
            s.peak = s.now;
        }
        Line {
            sub,
            _used: Used { meter: self, kind },
        }
    }

    pub fn refused(&self) {
        self.state().refused += 1;
    }

    pub fn history(&self) {
        self.state().history += 1;
    }

    /// Stand seit dem vorigen Aufruf; Spitze und Zahlen beginnen neu.
    pub fn take(&self) -> Report {
        let mut s = self.state();
        let report = *s;
        *s = Report {
            now: report.now,
            peak: report.now,
            ..Report::default()
        };
        report
    }
}

impl Default for Meter {
    fn default() -> Meter {
        Meter::new()
    }
}

#[derive(Debug)]
struct Used {
    meter: &'static Meter,
    kind: Kind,
}

impl Drop for Used {
    fn drop(&mut self) {
        let mut s = self.meter.state();
        let n = s.now.of(self.kind);
        *n = n.saturating_sub(1);
    }
}

/// Ein gezähltes Abo. Zuerst endet das Abo, dann die Zählung.
#[derive(Debug)]
pub struct Line<S> {
    sub: S,
    _used: Used,
}

impl<S> Deref for Line<S> {
    type Target = S;

    fn deref(&self) -> &S {
        &self.sub
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_count_until_dropped_and_the_peak_survives() {
        static M: Meter = Meter::new();
        let quotes: Vec<_> = (0..3).map(|i| M.line(Kind::Quote, i)).collect();
        let option = M.line(Kind::Option, 7);
        let bars = M.line(Kind::Bars, 8);
        assert_eq!((*quotes[2], *option, *bars), (2, 7, 8));
        let full = Usage {
            quotes: 3,
            options: 1,
            bars: 1,
        };
        assert_eq!((full.lines(), full.total()), (4, 5));
        drop(quotes);
        M.refused();
        M.history();
        M.history();
        let left = Usage { quotes: 0, ..full };
        let first = M.take();
        assert_eq!((first.now, first.peak), (left, full));
        assert_eq!((first.refused, first.history), (1, 2));
        // Danach beginnt die Spitze beim laufenden Stand.
        let second = M.take();
        assert_eq!((second.now, second.peak), (left, left));
        assert_eq!((second.refused, second.history), (0, 0));
        drop((option, bars));
        assert_eq!(M.take().now, Usage::default());
    }

    #[test]
    fn a_renewed_line_never_counts_twice_when_the_old_one_ends_first() {
        static M: Meter = Meter::new();
        let mut sub = Some(M.line(Kind::Quote, ()));
        assert!(sub.take().is_some());
        sub = Some(M.line(Kind::Quote, ()));
        assert_eq!(M.take().peak.lines(), 1);
        drop(sub);
    }
}
