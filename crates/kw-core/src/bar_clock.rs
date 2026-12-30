//! Umrechnung zwischen Uhrzeit und Kerzenplatz, auch außerhalb der geladenen
//! Kerzen.
//!
//! Zeichnungen speichern Zeit und Preis. Innerhalb der Reihe legt die Reihe
//! selbst fest, welcher Platz zu einer Zeit gehört. Davor und dahinter muss
//! gezählt werden, wie viele Kerzen dort lägen: Nächte, Pausen und Wochenenden
//! haben keine. Wer stattdessen die Uhrzeit durch die Kerzengröße teilt, gibt
//! einer US-Aktie in 5m 288 Plätze je Kalendertag statt 78 je Handelstag. Eine
//! Trendlinie aus dem Tageschart läge dann im 5m-Chart auf einem falschen
//! Preis, ein Ende rechts der letzten Kerze schrumpfte über Nacht zusammen,
//! und ein Alarm auf einem Strahl löste nach Börsenschluss von selbst aus.
//!
//! [`BarClock`] setzt deshalb das Wochenmuster der geladenen Kerzen in der
//! Zeitzone der Börse nach beiden Seiten fort. Feiertage außerhalb der Reihe
//! kennt es nicht; einer verschiebt das Ergebnis um die Kerzen eines Tages.
//!
//! Zwischen zwei Kerzen zählt die Zeit nur, solange die Kerze läuft. Ist sie
//! zu Ende und die nächste beginnt erst später (Nacht, Pause), steht die Zeit
//! auf deren Platz still: Eine Linie bewegt sich nur im Handel.

use std::cell::OnceCell;

use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

use crate::bar::Bar;
use crate::view::Viewport;

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
/// So viele zurückliegende Wochen kommen für das Muster in Frage.
const PATTERN_WEEKS: i64 = 6;
/// Um so viel darf der erste geladene Tag später beginnen als der nächste und
/// gilt noch als vollständig (erster Umsatz vor der Börse).
const LATE_START: i64 = 900;
/// Grenze für Zeiten weit außerhalb der Reihe (rund 3000 Jahre), damit die
/// Rechnung in `i64` und `f64` sicher bleibt.
const REACH: i64 = 100_000_000_000;
/// So viele Plätze reicht die Umrechnung höchstens über die Reihe hinaus.
const MAX_SLOTS: f64 = 1e9;

/// Zeitachse einer Reihe für Zeichnungen und Linien-Alarme.
///
/// Der gebrochene Kerzenindex zählt wie überall im Kern: Die Mitte von Kerze
/// `i` ist `i + 0,5`.
#[derive(Debug, Clone)]
pub struct BarClock<'a> {
    bars: &'a [Bar],
    step: i64,
    zone: TimeZone,
    /// Kerzen von IB; danach folgen höchstens Wochenendkerzen, die nicht zum
    /// Handelsmuster gehören.
    regular: usize,
    /// Bis dahin laufen die Wochenendkerzen ohne Lücke weiter.
    weekend_end: i64,
    pattern: OnceCell<Option<Pattern>>,
}

impl<'a> BarClock<'a> {
    pub fn new(bars: &'a [Bar], bar_seconds: i64) -> BarClock<'a> {
        BarClock {
            bars,
            step: bar_seconds.max(1),
            zone: TimeZone::UTC,
            regular: bars.len(),
            weekend_end: i64::MIN,
            pattern: OnceCell::new(),
        }
    }

    /// Zeitzone der Börse; ohne Angabe UTC. Sie bestimmt Tage und Wochentage
    /// und hält die Handelszeiten über die Zeitumstellung hinweg.
    pub fn zone(mut self, zone: &TimeZone) -> BarClock<'a> {
        self.zone = zone.clone();
        self.pattern = OnceCell::new();
        self
    }

    /// Wochenendhandel `(Beginn, Ende)`: Kerzen ab dem Beginn zählen nicht
    /// zum Muster und laufen bis zum Ende ohne Lücke weiter.
    pub fn weekend(mut self, weekend: Option<(i64, i64)>) -> BarClock<'a> {
        if let Some((from, end)) = weekend {
            self.regular = self.bars.partition_point(|b| b.time < from);
            self.weekend_end = end;
            self.pattern = OnceCell::new();
        }
        self
    }

    pub fn bars(&self) -> &'a [Bar] {
        self.bars
    }

    fn pattern(&self) -> Option<&Pattern> {
        self.pattern
            .get_or_init(|| Pattern::new(&self.bars[..self.regular], self.step, &self.zone))
            .as_ref()
    }

    /// Kerzenplätze von `from` bis `to` nach dem Muster, ohne Muster nach
    /// der Uhr.
    fn slots(&self, from: i64, to: i64) -> f64 {
        match self.pattern() {
            Some(p) => p.rank(self, to) - p.rank(self, from),
            None => (to - from) as f64 / self.step as f64,
        }
    }

    /// Zeit, die `slots` Plätze nach (negativ: vor) der Zeit `from` liegt.
    fn after(&self, from: i64, slots: f64) -> i64 {
        match self.pattern() {
            Some(p) => p.time(self, p.rank(self, from) + slots),
            None => from.saturating_add((slots * self.step as f64).round() as i64),
        }
    }

    /// Ende der lückenlosen Wochenendkerzen, falls die Reihe damit endet.
    fn weekend_edge(&self, last: i64) -> Option<i64> {
        (self.regular < self.bars.len()).then(|| self.weekend_end.max(last))
    }

    /// Plätze von der letzten Kerze `last` bis `time` dahinter.
    fn slots_after_last(&self, last: i64, time: i64) -> f64 {
        let step = self.step as f64;
        if let Some(edge) = self.weekend_edge(last) {
            let within = (time.min(edge) - last) as f64 / step;
            return if time > edge {
                within + self.slots(edge, time)
            } else {
                within
            };
        }
        // Die laufende Kerze zählt auch, wenn das Muster sie nicht kennt.
        self.slots(last, time)
            .max(((time - last) as f64 / step).min(1.0))
    }

    /// Umkehrung von [`Self::slots_after_last`].
    fn time_after_last(&self, last: i64, slots: f64) -> i64 {
        if let Some(edge) = self.weekend_edge(last) {
            let within = (edge - last) as f64 / self.step as f64;
            return if slots > within {
                self.after(edge, slots - within)
            } else {
                last + (slots * self.step as f64).round() as i64
            };
        }
        self.after(last, slots)
    }

    /// Dauer, in der die Zeit von einer Kerze zur nächsten läuft.
    fn span(&self, t0: i64, t1: i64) -> i64 {
        (t1 - t0).min(self.step).max(1)
    }

    /// Gebrochener Kerzenindex eines Zeitstempels (Unix-Sekunden); `None`
    /// ohne Kerzen. Während einer Kerze läuft er gleichmäßig weiter (wichtig
    /// beim Wechsel der Kerzengröße), in Handelspausen steht er auf der
    /// nächsten.
    pub fn index(&self, time: i64) -> Option<f64> {
        let first = self.bars.first()?.time;
        let last_idx = self.bars.len() - 1;
        let last = self.bars[last_idx].time;
        let time = time.clamp(first.saturating_sub(REACH), last.saturating_add(REACH));
        if time <= first {
            return Some(0.5 - self.slots(time, first));
        }
        if time >= last {
            return Some(last_idx as f64 + 0.5 + self.slots_after_last(last, time));
        }
        // `first < time < last`: `i` liegt zwischen 1 und `last_idx`.
        let i = self.bars.partition_point(|b| b.time <= time);
        let (t0, t1) = (self.bars[i - 1].time, self.bars[i].time);
        let part = (time - t0) as f64 / self.span(t0, t1) as f64;
        Some((i - 1) as f64 + 0.5 + part.min(1.0))
    }

    /// Physische x-Position eines Zeitstempels (relativ zu `view.plot`, also
    /// im Koordinatensystem der Zelle).
    pub fn x(&self, view: &Viewport, time: i64) -> Option<f64> {
        Some(view.index_to_x(self.index(time)?))
    }

    /// Zeitstempel an der physischen x-Position, auf die nächste Kerze
    /// gerastet; außerhalb der Reihe auf den Platz, an dem nach dem Muster
    /// eine Kerze läge.
    pub fn time(&self, view: &Viewport, x: f64) -> Option<i64> {
        let bar_f = view.x_to_index(x) - 0.5;
        if self.bars.is_empty() || !x.is_finite() || !bar_f.is_finite() {
            return None;
        }
        Some(self.time_at(bar_f.round()))
    }

    /// Verschiebt einen Zeitstempel um `delta_bars` Kerzenplätze und bewahrt
    /// gebrochene Teil-Offsets zwischen zwei Kerzen (wichtig, wenn z. B. eine
    /// 5m-Zeichnung auf einem 1h-Chart verschoben wird).
    pub fn shift(&self, time: i64, delta_bars: i64) -> i64 {
        match self.index(time) {
            Some(idx) if delta_bars != 0 => self.time_at(idx - 0.5 + delta_bars as f64),
            _ => time,
        }
    }

    /// Zeit am Platz `at` (0 = erste Kerze); die Reihe ist nicht leer.
    fn time_at(&self, at: f64) -> i64 {
        let last_idx = self.bars.len() - 1;
        let at = at.clamp(-MAX_SLOTS, last_idx as f64 + MAX_SLOTS);
        if at < 0.0 {
            return self.after(self.bars[0].time, at);
        }
        let lo = at.floor() as usize;
        if lo >= last_idx {
            return self.time_after_last(self.bars[last_idx].time, at - last_idx as f64);
        }
        let (t0, t1) = (self.bars[lo].time, self.bars[lo + 1].time);
        let part = at - lo as f64;
        if part >= 1.0 - 1e-9 {
            return t1;
        }
        t0 + (self.span(t0, t1) as f64 * part).round() as i64
    }

    /// Ortstag (seit 1970) und Uhrzeit in Sekunden.
    fn local(&self, time: i64) -> (i64, i64) {
        local(&self.zone, time)
    }

    /// Zeitpunkt der Uhrzeit `clock` am Ortstag `day`.
    fn instant(&self, day: i64, clock: i64) -> i64 {
        instant(&self.zone, day, clock)
    }
}

const EPOCH: Date = date(1970, 1, 1);

fn local(zone: &TimeZone, time: i64) -> (i64, i64) {
    let ts = Timestamp::from_second(time).unwrap_or(if time < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    });
    let at = zone.to_datetime(ts);
    let day = i64::from((at.date() - EPOCH).get_days());
    let clock = i64::from(at.hour()) * 3600 + i64::from(at.minute()) * 60 + i64::from(at.second());
    (day, clock)
}

fn instant(zone: &TimeZone, day: i64, clock: i64) -> i64 {
    let at = Span::new()
        .try_days(day)
        .and_then(|days| EPOCH.checked_add(days))
        .ok()
        .and_then(|d| {
            let (h, m, s) = (clock / 3600, clock / 60 % 60, clock % 60);
            zone.to_timestamp(d.at(h as i8, m as i8, s as i8, 0)).ok()
        })
        .map(Timestamp::as_second);
    // Außerhalb des Kalenders von `jiff` ohne Zeitzone weiter.
    at.unwrap_or_else(|| day.saturating_mul(DAY).saturating_add(clock))
}

/// Wochentag eines Tages seit 1970, Montag = 0 (der 1.1.1970 war Donnerstag).
fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

/// Uhrzeit der ersten Kerze an einem Werktag.
fn workday_open(mut bars: &[Bar], zone: &TimeZone) -> Option<i64> {
    while let Some(b) = bars.first() {
        let (day, clock) = local(zone, b.time);
        if weekday(day) < 5 {
            return Some(clock);
        }
        let next = instant(zone, day + 1, 0);
        bars = &bars[bars.partition_point(|b| b.time < next)..];
    }
    None
}

/// Kerzen `lo..hi` der Reihe eines Tages als Vorlage für einen Wochentag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Day {
    lo: usize,
    hi: usize,
}

impl Day {
    fn len(self) -> usize {
        self.hi - self.lo
    }

    /// Annähernd so voll wie `other`: ein Freitag bis 16:00 bei Futures (16
    /// statt 23 Stunden) ja, ein halber Handelstag nicht.
    fn close_to(self, other: Day) -> bool {
        self.len() * 3 >= other.len() * 2
    }
}

/// Wochenmuster: je Wochentag (Montag = 0) die Kerzen eines Tages der Reihe.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
    days: [Day; 7],
    /// Kerzen der Woche vor dem jeweiligen Tag; zuletzt die ganze Woche.
    before: [i64; 8],
}

impl Pattern {
    /// `None`, wenn kein ganzer Tag vor dem letzten geladen ist, und bei
    /// Wochenkerzen: Dort ist der Abstand ohnehin immer gleich.
    fn new(bars: &[Bar], step: i64, zone: &TimeZone) -> Option<Pattern> {
        if step >= WEEK {
            return None;
        }
        let (first_day, first_clock) = local(zone, bars.first()?.time);
        // Der letzte Tag läuft womöglich noch und ist nie Vorlage.
        let today = local(zone, bars.last()?.time).0;
        let mut found: [[Option<Day>; PATTERN_WEEKS as usize]; 7] = Default::default();
        let mut next = instant(zone, today, 0);
        let mut hi = bars.partition_point(|b| b.time < next);
        for back in 1..=PATTERN_WEEKS * 7 {
            let day = today - back;
            if day < first_day {
                break;
            }
            let start = instant(zone, day, 0);
            let lo = bars[..hi].partition_point(|b| b.time < start);
            // Am Tag der Zeitumstellung fehlt eine Stunde oder kommt doppelt.
            let whole = step >= DAY || next - start == DAY;
            // Der erste Tag kann mitten im Handel beginnen; das zeigt der
            // nächste Werktag.
            let begun = day > first_day
                || weekday(day) >= 5
                || workday_open(&bars[hi..], zone).is_some_and(|c| first_clock <= c + LATE_START);
            if whole && begun {
                found[weekday(day)][((back - 1) / 7) as usize] = Some(Day { lo, hi });
            }
            (hi, next) = (lo, start);
        }
        // Je Wochentag der jüngste Tag, der annähernd so voll ist wie der
        // vollste: So zählt weder ein Feiertag noch ein halber Handelstag.
        let mut days = [Day::default(); 7];
        for (day, options) in days.iter_mut().zip(&found) {
            let full = options.iter().flatten().map(|d| d.len()).max().unwrap_or(0);
            if let Some(d) = options.iter().flatten().find(|d| d.len() * 10 >= full * 9) {
                *day = *d;
            }
        }
        let best = days
            .iter()
            .copied()
            .max_by_key(|d| (d.len(), d.lo))
            .filter(|d| d.len() > 0)?;
        // Handelt die Reihe an den meisten Werktagen, war ein leerer oder
        // kurzer ein Feiertag und einer ohne Vorlage ist nur nicht geladen:
        // Dort gilt der vollste Tag. Ein Markt nur fürs Wochenende bleibt,
        // wie er ist.
        let seen = found[..5].iter().filter(|o| o.iter().any(Option::is_some));
        let seen = seen.count();
        let open = days[..5].iter().filter(|d| d.close_to(best)).count();
        if open * 2 > seen {
            for day in &mut days[..5] {
                if !day.close_to(best) {
                    *day = best;
                }
            }
        } else if seen < 3 {
            return None;
        }
        let mut before = [0; 8];
        for (i, d) in days.iter().enumerate() {
            before[i + 1] = before[i] + d.len() as i64;
        }
        Some(Pattern { days, before })
    }

    /// Zeit der Kerze mit der laufenden Nummer `slot`; 0 ist die erste der
    /// Woche, in der 1970 begann.
    fn slot_time(&self, clock: &BarClock<'_>, slot: i64) -> i64 {
        let per_week = self.before[7];
        let (week, rest) = (slot.div_euclid(per_week), slot.rem_euclid(per_week));
        // Der erste Tag, mit dem mehr als `rest` Kerzen erreicht sind; Tage
        // ohne Kerzen erfüllen das nie zuerst.
        let w = (0..7)
            .find(|&w| rest < self.before[w + 1])
            .unwrap_or_default();
        let bar = &clock.bars[self.days[w].lo + (rest - self.before[w]) as usize];
        clock.instant(week * 7 - 3 + w as i64, clock.local(bar.time).1)
    }

    /// Laufende Nummer des Platzes zur Zeit `time`; während der Kerze
    /// anteilig, in Pausen die der nächsten.
    fn rank(&self, clock: &BarClock<'_>, time: i64) -> f64 {
        let (day, at) = clock.local(time);
        let w = weekday(day);
        let template = self.days[w];
        let begun = clock.bars[template.lo..template.hi]
            .partition_point(|b| clock.local(b.time).1 <= at) as i64;
        let week = (day + 3).div_euclid(7);
        let slot = week * self.before[7] + self.before[w] + begun - 1;
        let (t0, t1) = (self.slot_time(clock, slot), self.slot_time(clock, slot + 1));
        let part = (time - t0) as f64 / clock.span(t0, t1) as f64;
        slot as f64 + part.clamp(0.0, 1.0)
    }

    /// Umkehrung von [`Self::rank`].
    fn time(&self, clock: &BarClock<'_>, rank: f64) -> i64 {
        let near = rank.round();
        // Rundungsreste aus `rank` ergäben sonst eine Sekunde daneben.
        if (rank - near).abs() < 1e-6 {
            return self.slot_time(clock, near as i64);
        }
        let slot = rank.floor();
        let (t0, t1) = (
            self.slot_time(clock, slot as i64),
            self.slot_time(clock, slot as i64 + 1),
        );
        t0 + (clock.span(t0, t1) as f64 * (rank - slot)).round() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::PlotRect;
    use jiff::ToSpan;
    use jiff::civil::{Date, Weekday, date};
    use proptest::prelude::*;

    fn at(zone: &str, day: Date, h: i8, m: i8) -> i64 {
        let tz = TimeZone::get(zone).unwrap();
        tz.to_timestamp(day.at(h, m, 0, 0)).unwrap().as_second()
    }

    /// Uhr einer Reihe mit Börsenzeit in `zone`.
    fn clock_in<'a>(zone: &str, bars: &'a [Bar], step: i64) -> BarClock<'a> {
        BarClock::new(bars, step).zone(&TimeZone::get(zone).unwrap())
    }

    fn us<'a>(bars: &'a [Bar], step: i64) -> BarClock<'a> {
        clock_in("America/New_York", bars, step)
    }

    fn cme<'a>(bars: &'a [Bar], step: i64) -> BarClock<'a> {
        clock_in("America/Chicago", bars, step)
    }

    fn ny(day: Date, h: i8, m: i8) -> i64 {
        at("America/New_York", day, h, m)
    }

    fn bar(time: i64) -> Bar {
        Bar {
            time,
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.0,
            volume: 1.0,
        }
    }

    /// Die letzten `n` Handelstage bis `last` ohne `closed`.
    fn trading_days(last: Date, n: usize, closed: &[Date]) -> Vec<Date> {
        let mut out = Vec::new();
        let mut d = last;
        while out.len() < n {
            if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) && !closed.contains(&d) {
                out.push(d);
            }
            d = d.yesterday().unwrap();
        }
        out.reverse();
        out
    }

    /// Aktie in `step` Sekunden, nur regulärer Handel 09:30 bis 16:00.
    fn stock(days: &[Date], step: i64) -> Vec<Bar> {
        days.iter()
            .flat_map(|&d| {
                let open = ny(d, 9, 30);
                (0..23_400 / step).map(move |i| bar(open + i * step))
            })
            .collect()
    }

    /// Futures von 17:00 bis 16:00 Chicago, Sonntag bis Freitag.
    fn futures(days: &[Date], step: i64) -> Vec<Bar> {
        days.iter()
            .flat_map(|&d| {
                let open = at("America/Chicago", d.yesterday().unwrap(), 17, 0);
                (0..23 * 3600 / step).map(move |i| bar(open + i * step))
            })
            .collect()
    }

    fn daily(days: &[Date]) -> Vec<Bar> {
        days.iter().map(|&d| bar(ny(d, 0, 0))).collect()
    }

    fn view(bars: &[Bar]) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 400,
        };
        Viewport::start(bars, plot, 1.0, 0.01)
    }

    /// Preis der Linie `a` nach `b` zur Zeit `t`.
    fn on_line(clock: &BarClock<'_>, a: (i64, f64), b: (i64, f64), t: i64) -> f64 {
        let (xa, xb, x) = (
            clock.index(a.0).unwrap(),
            clock.index(b.0).unwrap(),
            clock.index(t).unwrap(),
        );
        a.1 + (x - xa) / (xb - xa) * (b.1 - a.1)
    }

    const TUE: Date = date(2026, 11, 17);

    #[test]
    fn a_daily_line_keeps_its_price_on_intraday_charts() {
        let days = trading_days(TUE, 61, &[]);
        let d1 = daily(&days);
        let (a, b) = ((d1[0].time, 500.0), (d1[60].time, 600.0));
        let clock = us(&d1, DAY);
        let want = on_line(&clock, a, b, d1[55].time);
        assert!((want - 591.67).abs() < 0.01);
        // Gleich, wie viel im 5m-Chart geladen ist, und auch bei Futures.
        for n in [6, 10, 30, 61] {
            let m5 = stock(&days[61 - n..], 300);
            let got = on_line(&us(&m5, 300), a, b, ny(days[55], 9, 30));
            assert!((got - want).abs() < 0.3, "{n} Tage: {got} statt {want}");
            let fut = futures(&days[61 - n..], 300);
            let got = on_line(&cme(&fut, 300), a, b, ny(days[55], 0, 0));
            assert!((got - want).abs() < 0.3, "Future {n}: {got} statt {want}");
        }
        // 1m lädt nur zwei Tage.
        let m1 = stock(&days[59..], 60);
        let got = on_line(&us(&m1, 60), a, b, ny(days[55], 9, 30));
        assert!((got - want).abs() < 0.3, "1m: {got} statt {want}");
    }

    #[test]
    fn a_point_right_of_the_last_bar_stays_there_overnight() {
        let days = trading_days(TUE, 11, &[]);
        let mut bars = stock(&days[..10], 300);
        // Montag 15:30: Die letzten fünf Kerzen fehlen noch.
        bars.truncate(bars.len() - 5);
        let last = bars.len() - 1;
        let target = {
            let clock = us(&bars, 300);
            let v = view(&bars);
            clock.time(&v, v.index_to_x(last as f64 + 18.5)).unwrap()
        };
        // Fünf Kerzen bis zum Schluss, die 13. des nächsten Tages.
        assert_eq!(target, ny(TUE, 10, 30));
        let next = stock(&days, 300);
        let i = us(&next, 300).index(target).unwrap();
        assert_eq!(i, last as f64 + 18.5);
    }

    #[test]
    fn the_line_stands_still_while_the_market_is_closed() {
        let days = trading_days(TUE, 11, &[]);
        let bars = stock(&days[..10], 300);
        let clock = us(&bars, 300);
        let last = bars.len() as f64 - 0.5;
        // Die letzte Kerze (15:55) läuft bis 16:00, danach steht die Zeit
        // auf dem Platz der nächsten.
        assert_eq!(clock.index(ny(days[9], 15, 56)), Some(last + 0.2));
        for t in [ny(days[9], 16, 0), ny(days[9], 23, 59), ny(TUE, 9, 30)] {
            assert_eq!(clock.index(t), Some(last + 1.0));
        }
        // Mit der ersten Kerze des nächsten Tages ändert sich daran nichts,
        // auch nicht für einen Zeitpunkt der alten.
        let next = stock(&days, 300);
        let clock = us(&next, 300);
        assert_eq!(clock.index(ny(days[9], 15, 56)), Some(last + 0.2));
        assert_eq!(clock.index(ny(days[9], 18, 30)), Some(last + 1.0));
        // Freitag auf Montag ebenso.
        let friday = stock(&trading_days(date(2026, 11, 13), 10, &[]), 300);
        let clock = us(&friday, 300);
        let i = clock.index(ny(date(2026, 11, 16), 9, 30)).unwrap();
        assert_eq!(i, friday.len() as f64 + 0.5);
    }

    #[test]
    fn holidays_and_half_days_do_not_enter_the_pattern() {
        // Danksagung am 26.11. geschlossen, am 27.11. bis 13:00.
        let thanks = date(2026, 11, 26);
        let days = trading_days(date(2026, 12, 1), 6, &[thanks]);
        let mut bars = stock(&days, 300);
        let early = ny(date(2026, 11, 27), 13, 0);
        let close = ny(date(2026, 11, 27), 16, 0);
        bars.retain(|b| !(early..close).contains(&b.time));
        let clock = us(&bars, 300);
        let last = bars.len() as f64 - 0.5;
        // Vom Dienstag bis Dienstag eine Woche mit fünf vollen Tagen.
        let i = clock.index(ny(date(2026, 12, 8), 15, 55)).unwrap();
        assert_eq!(i, last + 5.0 * 78.0);
    }

    #[test]
    fn weekend_bars_do_not_enter_the_pattern() {
        let days = trading_days(date(2026, 11, 13), 10, &[]);
        let mut bars = stock(&days, 3600);
        let from = ny(days[9], 16, 0);
        let regular = bars.len();
        bars.extend((0..40).map(|i| bar(from + i * 3600)));
        let end = ny(date(2026, 11, 16), 9, 30);
        let clock = us(&bars, 3600).weekend(Some((from, end)));
        assert_eq!(clock.regular, regular);
        let p = clock.pattern().unwrap();
        // 6 Kerzen je Tag, Samstag und Sonntag keine.
        assert_eq!(p.before, [0, 6, 12, 18, 24, 30, 30, 30]);
        // Rechts der letzten Wochenendkerze geht es ohne Lücke weiter, bis
        // die Börse wieder öffnet.
        let last = bars.len() - 1;
        let v = view(&bars);
        let plus = |n: usize| {
            clock
                .time(&v, v.index_to_x((last + n) as f64 + 0.5))
                .unwrap()
        };
        let sunday = bars[last].time;
        assert_eq!(plus(1), sunday + 3600);
        assert_eq!(clock.index(sunday + 1800), Some(last as f64 + 1.0));
        let open = clock.index(end).unwrap();
        assert_eq!(open, last as f64 + 0.5 + (end - sunday) as f64 / 3600.0);
        assert_eq!(clock.index(end + 7200), Some(open + 2.0));
    }

    #[test]
    fn a_clock_change_moves_neither_days_nor_hours() {
        // Die Winterzeit begann am 1. November; das Muster reicht davor.
        let monday = date(2026, 11, 16);
        let days = trading_days(date(2026, 11, 13), 40, &[]);
        let d1 = daily(&days);
        let clock = us(&d1, DAY);
        assert_eq!(clock.index(ny(monday, 0, 0)), Some(40.5));
        assert_eq!(clock.shift(d1[39].time, 1), ny(monday, 0, 0));
        // Freitag der Umstellungswoche, geladen nur Sommerzeit.
        let m5 = stock(&trading_days(date(2026, 10, 30), 10, &[]), 300);
        let clock = us(&m5, 300);
        let open = ny(date(2026, 11, 2), 9, 30);
        assert_eq!(clock.shift(m5[m5.len() - 1].time, 1), open);
        assert_eq!(clock.index(open), Some(m5.len() as f64 + 0.5));
    }

    #[test]
    fn a_first_day_cut_off_is_no_template() {
        // 1m von 23:00 bis 00:00 Uhr: ein Tag mit 60 Kerzen wäre kein Muster.
        let start = ny(date(2026, 11, 16), 23, 0);
        let bars: Vec<Bar> = (0..=60).map(|i| bar(start + i * 60)).collect();
        let clock = us(&bars, 60);
        assert!(clock.pattern().is_none());
        assert_eq!(clock.shift(bars[60].time, 1), start + 61 * 60);
        // Ein Future ab Freitag 10:00; der Sonntag danach beginnt um 17:00.
        let fut = futures(&trading_days(TUE, 3, &[]), 900);
        let from = at("America/Chicago", date(2026, 11, 13), 10, 0);
        let fut = &fut[fut.partition_point(|b| b.time < from)..];
        let p = cme(fut, 900);
        let p = p.pattern().unwrap();
        // Montag 0–16 und 17–24 Uhr gilt für alle Werktage, Sonntag ab 17.
        assert_eq!(p.before[5], 5 * 92);
        assert_eq!(p.before[7] - p.before[6], 28);
    }

    #[test]
    fn a_weekend_market_stays_closed_during_the_week() {
        // Freitag 20:00 bis Sonntag 20:00, drei Wochenenden.
        let bars: Vec<Bar> = [6, 13, 20]
            .into_iter()
            .flat_map(|d| {
                let open = ny(date(2026, 11, d), 20, 0);
                (0..48).map(move |i| bar(open + i * 3600))
            })
            .collect();
        let clock = us(&bars, 3600);
        let next = ny(date(2026, 11, 27), 20, 0);
        assert_eq!(clock.shift(bars[bars.len() - 1].time, 1), next);
        assert_eq!(clock.index(next), Some(bars.len() as f64 + 0.5));
    }

    #[test]
    fn daily_bars_skip_weekends_in_every_zone() {
        for zone in ["America/New_York", "Europe/Berlin", "Asia/Tokyo"] {
            let days = trading_days(date(2026, 12, 18), 40, &[]);
            let bars: Vec<Bar> = days.iter().map(|&d| bar(at(zone, d, 0, 0))).collect();
            let clock = clock_in(zone, &bars, DAY);
            let v = view(&bars);
            let last = bars.len() - 1;
            // Freitag plus eine Kerze ist Montag, plus fünf der Freitag.
            let plus = |n: usize| {
                clock
                    .time(&v, v.index_to_x((last + n) as f64 + 0.5))
                    .unwrap()
            };
            assert_eq!(plus(1), at(zone, date(2026, 12, 21), 0, 0), "{zone}");
            assert_eq!(plus(5), at(zone, date(2026, 12, 25), 0, 0), "{zone}");
        }
    }

    #[test]
    fn short_or_weekly_series_count_by_the_clock() {
        // Weniger als ein Tag geladen.
        let bars: Vec<Bar> = (0..50).map(|i| bar(1_796_000_000 + 300 * i)).collect();
        let clock = us(&bars, 300);
        assert!(clock.pattern().is_none());
        assert_eq!(clock.index(bars[10].time), Some(10.5));
        assert_eq!(clock.index(bars[10].time + 150), Some(11.0));
        assert_eq!(clock.index(bars[49].time + 600), Some(51.5));
        assert_eq!(clock.index(bars[0].time - 900), Some(-2.5));
        assert_eq!(BarClock::new(&[], 300).index(0), None);
        // Wochenkerzen.
        let weeks: Vec<Bar> = (0..60)
            .map(|i| bar(ny(date(2026, 1, 5), 0, 0) + i * WEEK))
            .collect();
        let clock = us(&weeks, WEEK);
        assert_eq!(clock.index(weeks[59].time + 3 * WEEK), Some(62.5));
    }

    #[test]
    fn extreme_times_stay_finite() {
        let bars = stock(&trading_days(TUE, 10, &[]), 300);
        let clock = us(&bars, 300);
        for t in [i64::MIN, -1, i64::MAX] {
            assert!(clock.index(t).unwrap().is_finite());
        }
        let v = view(&bars);
        for x in [-1e300, 1e300] {
            assert!(clock.time(&v, x).is_some());
        }
        assert_eq!(clock.time(&v, f64::NAN), None);
        clock.shift(bars[0].time, i64::MIN);
        clock.shift(bars[0].time, i64::MAX);
    }

    #[test]
    fn a_session_across_midnight_utc_keeps_its_order() {
        // Vor- und Nachbörse: 04:00 bis 20:00 New York, im Winter bis 01:00 UTC.
        let bars: Vec<Bar> = trading_days(date(2026, 12, 15), 12, &[])
            .iter()
            .flat_map(|&d| (0..192).map(move |i| bar(ny(d, 4, 0) + i * 300)))
            .collect();
        let clock = us(&bars, 300);
        let last = bars.len() as f64 - 0.5;
        let i = clock.index(ny(date(2026, 12, 16), 4, 0)).unwrap();
        assert_eq!(i, last + 1.0);
        let i = clock.index(ny(date(2026, 12, 22), 19, 55)).unwrap();
        assert_eq!(i, last + 5.0 * 192.0);
    }

    proptest! {
        /// Außerhalb der Reihe steigt der Index mit der Zeit, und Zeit und
        /// Platz sind Umkehrungen voneinander.
        #[test]
        fn index_and_time_are_inverse_and_monotone(
            n in 2usize..15,
            fut in any::<bool>(),
            slot in -3000i64..3000,
            gap in 1i64..500_000,
        ) {
            let days = trading_days(TUE, n, &[]);
            let bars = if fut { futures(&days, 900) } else { stock(&days, 900) };
            let clock = if fut { cme(&bars, 900) } else { us(&bars, 900) };
            let v = view(&bars);
            let edge = if slot < 0 { 0 } else { bars.len() as i64 - 1 };
            let want = (edge + slot) as f64 + 0.5;
            let t = clock.time(&v, v.index_to_x(want)).unwrap();
            let got = clock.index(t).unwrap();
            prop_assert_eq!(got, want);
            // In Pausen steht die Zeit, sonst läuft sie.
            prop_assert!(clock.index(t + gap).unwrap() > got);
            prop_assert_eq!(clock.shift(t, 1), clock.time(&v, v.index_to_x(want + 1.0)).unwrap());
        }
    }

    #[test]
    fn trading_day_helper_counts_back() {
        let d = trading_days(TUE, 3, &[]);
        assert_eq!(d[0], TUE.checked_sub(4.days()).unwrap());
    }
}
