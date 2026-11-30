//! Zeitachse (Plan S4.3).
//!
//! Die x-Achse zählt Kerzen; Beschriftungen stehen an Kerzen, an denen in
//! Börsenzeit (`jiff`, mitgelieferte tz-Datenbank, Sommerzeit inklusive)
//! eine Einheit wechselt. Stufen: 1, 5, 15, 30 min, 1, 2, 4 h, 1, 2 Tage,
//! Woche, Monat, Quartal, Jahr; Minutenstufen feiner als die Kerze fallen
//! weg.
//!
//! - **Grenze:** Kerze `i ≥ 1` ist eine Grenze der Stufe, wenn sich ihr
//!   Abschnitt von dem der Kerze `i − 1` unterscheidet. Abschnitte sind
//!   Kalenderabschnitte in Börsenzeit: Minuten- und Stundenstufen zählen ab
//!   Mitternacht, Tage ab dem 1.1.1970, Wochen beginnen am Montag.
//!   Nacht, Wochenende und Sitzungspausen erzeugen deshalb keine Lücke,
//!   sondern nur eine Grenze an der ersten Kerze danach.
//! - **Text:** nach der größten Einheit, die an der Kerze wechselt: Jahr
//!   (`2027`), Monat (`Dez`), Tag (`30`), sonst Uhrzeit (`14:30`).
//! - **Betont** ist eine Beschriftung, deren Einheit größer ist als die der
//!   Stufe, etwa der Tageswechsel zwischen Uhrzeiten.
//! - **Wahl der Stufe:** die feinste, bei der zwischen benachbarten
//!   gleichrangigen Beschriftungen (Einheit der Stufe) mindestens
//!   [`GAP_CHARS`] Zeichenbreiten frei bleiben, gemessen an der Breite jedes
//!   Texts. Passt keine, gilt die gröbste Stufe mit sichtbaren Grenzen.
//! - **Setzen:** erst die größeren Einheiten, dann die der Stufe, je von
//!   links; eine Beschriftung erscheint nur, wenn sie neben den schon
//!   gesetzten diesen Abstand hat. So verdrängt der Tageswechsel um 9:30
//!   die Stunde 10:00 daneben, statt die ganze Stufe zu vergröbern, und es
//!   überlappt nie etwas.
//!
//! Die Börsenzeit jeder Kerze und die Grenzen jeder Stufe werden einmal je
//! Reihe berechnet ([`TimeIndex::new`]); ein Bild sucht nur noch per
//! Binärsuche.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use crate::bar::Bar;
use crate::text::TextMetrics;
use crate::view::Viewport;

/// Mindestens so viele Zeichenbreiten bleiben zwischen zwei Beschriftungen frei.
pub const GAP_CHARS: f64 = 4.0;

/// Einheit einer Beschriftung, aufsteigend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    Time,
    Day,
    Month,
    Year,
}

/// Stufe der Zeitachse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    Minutes(u32),
    Days(u32),
    Week,
    Month,
    Quarter,
    Year,
}

/// Alle Stufen von fein nach grob.
pub const LEVELS: [Level; 13] = [
    Level::Minutes(1),
    Level::Minutes(5),
    Level::Minutes(15),
    Level::Minutes(30),
    Level::Minutes(60),
    Level::Minutes(120),
    Level::Minutes(240),
    Level::Days(1),
    Level::Days(2),
    Level::Week,
    Level::Month,
    Level::Quarter,
    Level::Year,
];

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
];

const WEEKDAYS: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];

/// Tage seit dem 1.1.1970 (proleptisch gregorianisch).
pub fn epoch_day(d: Date) -> i64 {
    // H. Hinnant, days_from_civil.
    let (y, m, day) = (
        i64::from(d.year()),
        i64::from(d.month()),
        i64::from(d.day()),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl Level {
    /// Einheit der Beschriftungen dieser Stufe.
    pub fn unit(self) -> Unit {
        match self {
            Level::Minutes(_) => Unit::Time,
            Level::Days(_) | Level::Week => Unit::Day,
            Level::Month | Level::Quarter => Unit::Month,
            Level::Year => Unit::Year,
        }
    }

    /// Abschnitt einer Börsenzeit; gleiche Zahl heißt gleicher Abschnitt.
    pub fn key(self, t: DateTime) -> i64 {
        let day = epoch_day(t.date());
        let (year, month) = (i64::from(t.year()), i64::from(t.month()));
        match self {
            Level::Minutes(n) => {
                let n = i64::from(n);
                let minute = i64::from(t.hour()) * 60 + i64::from(t.minute());
                day * (1440 / n) + minute / n
            }
            Level::Days(n) => day.div_euclid(i64::from(n)),
            // 1.1.1970 war ein Donnerstag; +3 legt den Wochenbeginn auf Montag.
            Level::Week => (day + 3).div_euclid(7),
            Level::Month => year * 12 + month - 1,
            Level::Quarter => year * 4 + (month - 1) / 3,
            Level::Year => year,
        }
    }

    /// Gilt für Kerzen von `bar_seconds`: Minutenstufen nur ab Kerzenlänge.
    pub fn applies(self, bar_seconds: i64) -> bool {
        match self {
            Level::Minutes(n) => i64::from(n) * 60 >= bar_seconds,
            _ => true,
        }
    }
}

/// Zeitpunkt einer Kerze; außerhalb des Bereichs von `jiff` geklemmt.
fn timestamp(seconds: i64) -> Timestamp {
    Timestamp::from_second(seconds).unwrap_or(if seconds < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

/// Eine Beschriftung. `left` ist die linke Kante relativ zur Fläche.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeLabel {
    pub index: usize,
    pub text: String,
    pub left: i64,
    pub width: u32,
    pub strong: bool,
}

/// Börsenzeiten und Grenzen einer Reihe.
#[derive(Debug, Clone)]
pub struct TimeIndex {
    tz: TimeZone,
    civil: Vec<DateTime>,
    /// Größte Einheit, die an der Kerze wechselt (Kerze 0: `Time`).
    rank: Vec<Unit>,
    /// Je Stufe die Grenzen, aufsteigend.
    levels: Vec<(Level, Vec<usize>)>,
}

impl TimeIndex {
    pub fn new(bars: &[Bar], tz: TimeZone, bar_seconds: i64) -> TimeIndex {
        let civil: Vec<DateTime> = bars
            .iter()
            .map(|b| tz.to_datetime(timestamp(b.time)))
            .collect();
        let rank = (0..civil.len())
            .map(|i| match i.checked_sub(1).map(|p| civil[p]) {
                None => Unit::Time,
                Some(p) => {
                    let t = civil[i];
                    if t.year() != p.year() {
                        Unit::Year
                    } else if t.month() != p.month() {
                        Unit::Month
                    } else if t.date() != p.date() {
                        Unit::Day
                    } else {
                        Unit::Time
                    }
                }
            })
            .collect();
        let levels = LEVELS
            .iter()
            .filter(|l| l.applies(bar_seconds))
            .map(|&l| {
                let marks = (1..civil.len())
                    .filter(|&i| l.key(civil[i]) != l.key(civil[i - 1]))
                    .collect();
                (l, marks)
            })
            .collect();
        TimeIndex {
            tz,
            civil,
            rank,
            levels,
        }
    }

    pub fn len(&self) -> usize {
        self.civil.len()
    }

    pub fn is_empty(&self) -> bool {
        self.civil.is_empty()
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    /// Börsenzeit von Kerze `i`.
    pub fn civil(&self, i: usize) -> DateTime {
        self.civil[i]
    }

    /// Grenzen einer Stufe; leer, wenn die Stufe nicht gilt.
    pub fn marks(&self, level: Level) -> &[usize] {
        self.levels
            .iter()
            .find(|(l, _)| *l == level)
            .map_or(&[], |(_, m)| m.as_slice())
    }

    /// Größte Einheit, die an Kerze `i` wechselt.
    pub fn rank(&self, i: usize) -> Unit {
        self.rank[i]
    }

    /// Text der Beschriftung an Kerze `i`.
    pub fn label_text(&self, i: usize) -> String {
        let t = self.civil[i];
        match self.rank[i] {
            Unit::Year => t.year().to_string(),
            Unit::Month => MONTHS[(t.month() - 1) as usize].to_string(),
            Unit::Day => t.day().to_string(),
            Unit::Time => format!("{:02}:{:02}", t.hour(), t.minute()),
        }
    }

    /// Datum und Uhrzeit von Kerze `i` für das Fadenkreuz, etwa
    /// `Mo 30.11.26 14:35`, dazu das Kürzel der Zone (`CST`).
    fn stamp(&self, bars: &[Bar], i: usize) -> (String, String, String) {
        let t = self.civil[i];
        let day = format!(
            "{} {:02}.{:02}.{:02}",
            WEEKDAYS[t.weekday().to_monday_zero_offset() as usize],
            t.day(),
            t.month(),
            i64::from(t.year()).rem_euclid(100)
        );
        let time = format!("{:02}:{:02}", t.hour(), t.minute());
        let abbr = self
            .tz
            .to_offset_info(timestamp(bars[i].time))
            .abbreviation()
            .to_string();
        (day, time, abbr)
    }

    /// Zeit des Fadenkreuzes: Beginn einer Kerze, oder bei mehreren Kerzen
    /// in einer Spalte der Zeitraum vom Beginn der ersten bis zum Beginn der
    /// letzten.
    pub fn crosshair_text(&self, bars: &[Bar], first: usize, last: usize) -> String {
        let (d1, t1, z1) = self.stamp(bars, first);
        if first == last {
            return format!("{d1} {t1} {z1}");
        }
        let (d2, t2, z2) = self.stamp(bars, last);
        if d1 == d2 && z1 == z2 {
            format!("{d1} {t1} – {t2} {z1}")
        } else {
            format!("{d1} {t1} {z1} – {d2} {t2} {z2}")
        }
    }

    /// Zeichen der Beschriftung an Kerze `i`, ohne den Text zu bauen.
    fn label_chars(&self, i: usize) -> usize {
        let t = self.civil[i];
        match self.rank[i] {
            Unit::Year => t.year().to_string().len(),
            Unit::Month => 3,
            Unit::Day if t.day() >= 10 => 2,
            Unit::Day => 1,
            Unit::Time => 5,
        }
    }

    /// Beschriftungen für die Ansicht, von links nach rechts. `right`
    /// begrenzt die rechte Kante (relativ zur Fläche); Kästen, die links aus
    /// der Fläche oder rechts über `right` hinausragen, kommen nicht in Frage.
    pub fn labels(
        &self,
        view: &Viewport,
        metrics: TextMetrics,
        scale: f64,
        right: i64,
    ) -> Vec<TimeLabel> {
        let len = self.civil.len();
        if len == 0 || !view.plot.is_drawable() {
            return Vec::new();
        }
        let width = i128::from(view.plot.width);
        let first_from = |pred: &dyn Fn(usize) -> bool| -> usize {
            let (mut lo, mut hi) = (0usize, len);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if pred(mid) {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            lo
        };
        // Kerzen, deren Spalte in der Fläche liegt.
        let a = first_from(&|i| view.local_column(i) >= 0);
        let b = first_from(&|i| view.local_column(i) >= width);
        if a >= b {
            return Vec::new();
        }
        let adv = metrics.advance * scale;
        let gap = GAP_CHARS * adv;
        let center = |i: usize| view.local_column(i) as f64 + 0.5;
        let w_of = |i: usize| self.label_chars(i) as f64 * adv;
        // Höchstens so viele Beschriftungen von mindestens einem Zeichen
        // passen mit Abstand nebeneinander.
        let most = (view.plot.width as f64 / (adv + gap)).floor() as usize + 1;
        // Gleichrangige Beschriftungen (Einheit der Stufe) passen alle mit
        // Abstand nebeneinander; abgebrochen wird beim ersten Engpass.
        let fits = |level: Level, visible: &[usize]| {
            let unit = level.unit();
            let mut prev: Option<(f64, f64)> = None;
            let mut count = 0usize;
            for &i in visible.iter().filter(|&&i| self.rank[i] == unit) {
                count += 1;
                if count > most {
                    return false;
                }
                let (c, w) = (center(i), w_of(i));
                if let Some((pc, pw)) = prev
                    && c - pc < (pw + w) / 2.0 + gap
                {
                    return false;
                }
                prev = Some((c, w));
            }
            true
        };
        let mut chosen = None;
        let mut coarsest = None;
        for (level, marks) in &self.levels {
            let visible =
                &marks[marks.partition_point(|&i| i < a)..marks.partition_point(|&i| i < b)];
            if visible.is_empty() {
                continue;
            }
            coarsest = Some((*level, visible));
            // Vorprüfung nur gegen Aufwand: Bei so vielen Grenzen können die
            // gleichrangigen nicht passen, solange höhere Einheiten nicht
            // dreimal so häufig sind wie die der Stufe.
            if visible.len() <= 4 * most + 16 && fits(*level, visible) {
                chosen = Some((*level, visible));
                break;
            }
        }
        let Some((level, visible)) = chosen.or(coarsest) else {
            return Vec::new();
        };
        // Setzen nach Rang: größere Einheiten zuerst, dann von links; jede
        // Beschriftung nur, wenn sie neben den schon gesetzten Platz hat.
        let mut order: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|&i| {
                let (c, w) = (center(i), w_of(i));
                let left = (c - w / 2.0).round() as i64;
                left >= 0 && left + w.ceil() as i64 <= right
            })
            .collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(self.rank[i]), i));
        let mut placed: Vec<(f64, f64, usize)> = Vec::new();
        for i in order {
            let (c, w) = (center(i), w_of(i));
            let pos = placed.partition_point(|p| p.0 < c);
            let room_left = pos == 0 || {
                let p = placed[pos - 1];
                c - p.0 >= (p.1 + w) / 2.0 + gap
            };
            let room_right = pos == placed.len() || {
                let n = placed[pos];
                n.0 - c >= (n.1 + w) / 2.0 + gap
            };
            if room_left && room_right {
                placed.insert(pos, (c, w, i));
            }
        }
        placed
            .into_iter()
            .map(|(c, w, i)| TimeLabel {
                index: i,
                text: self.label_text(i),
                left: (c - w / 2.0).round() as i64,
                width: w.ceil() as u32,
                strong: self.rank[i] > level.unit(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::PlotRect;
    use jiff::civil::date;
    use proptest::prelude::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn ny() -> TimeZone {
        TimeZone::get("America/New_York").unwrap()
    }

    fn chicago() -> TimeZone {
        TimeZone::get("America/Chicago").unwrap()
    }

    fn at(tz: &TimeZone, dt: DateTime) -> i64 {
        tz.to_timestamp(dt).unwrap().as_second()
    }

    fn bar(time: i64) -> Bar {
        Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
        }
    }

    /// SPY in regulärer Zeit: 9:30 bis 15:55 im Takt von `minutes`.
    fn rth(days: &[Date], minutes: i64) -> Vec<Bar> {
        let tz = ny();
        days.iter()
            .flat_map(|d| {
                let open = at(&tz, d.at(9, 30, 0, 0));
                (0..390 / minutes).map(move |k| bar(open + k * minutes * 60))
            })
            .collect()
    }

    fn plot(width: u32) -> PlotRect {
        PlotRect {
            x0: 0,
            y0: 0,
            width,
            height: 300,
        }
    }

    /// Ansicht mit allen Kerzen ab dem linken Rand bei `spacing` px.
    fn view(spacing: f64, width: u32, scale: f64) -> Viewport {
        Viewport::with_left_edge(0.0, spacing, 0.0, 2.0, plot(width), scale)
    }

    #[test]
    fn epoch_days_match_jiff() {
        for d in [
            date(1970, 1, 1),
            date(2026, 11, 30),
            date(1969, 12, 31),
            date(2000, 3, 1),
            date(-50, 2, 28),
        ] {
            let want = d.since(date(1970, 1, 1)).unwrap().get_days();
            assert_eq!(epoch_day(d), i64::from(want), "{d}");
        }
    }

    #[test]
    fn summer_time_ends_between_two_sessions() {
        // Beweis 3: 30.10. erste Kerze 13:30 UTC, 2.11. 14:30 UTC, beide 9:30 in New York.
        let bars = rth(&[date(2026, 10, 30), date(2026, 11, 2)], 5);
        assert_eq!(
            bars[0].time,
            at(&TimeZone::UTC, date(2026, 10, 30).at(13, 30, 0, 0))
        );
        assert_eq!(
            bars[78].time,
            at(&TimeZone::UTC, date(2026, 11, 2).at(14, 30, 0, 0))
        );
        let idx = TimeIndex::new(&bars, ny(), 300);
        assert_eq!(idx.civil(78), date(2026, 11, 2).at(9, 30, 0, 0));
        assert_eq!(idx.crosshair_text(&bars, 0, 0), "Fr 30.10.26 09:30 EDT");
        assert_eq!(idx.crosshair_text(&bars, 78, 78), "Mo 02.11.26 09:30 EST");
        assert_eq!(
            idx.crosshair_text(&bars, 78, 83),
            "Mo 02.11.26 09:30 – 09:55 EST"
        );
        assert_eq!(
            idx.crosshair_text(&bars, 77, 78),
            "Fr 30.10.26 15:55 EDT – Mo 02.11.26 09:30 EST"
        );
    }

    #[test]
    fn hours_between_days_with_the_day_change_emphasized() {
        let bars = rth(&[date(2026, 11, 26), date(2026, 11, 27)], 5);
        let idx = TimeIndex::new(&bars, ny(), 300);
        // 6 px je Kerze: eine Stunde sind 72 px, 30 min nur 36 px.
        let labels = idx.labels(&view(6.0, 156 * 6, 1.0), METRICS, 1.0, 10_000);
        let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
        // 10:00 am zweiten Tag steht nur 36 px neben „27“ und weicht.
        assert_eq!(
            texts,
            [
                "10:00", "11:00", "12:00", "13:00", "14:00", "15:00", "27", "11:00", "12:00",
                "13:00", "14:00", "15:00"
            ]
        );
        let strong: Vec<bool> = labels.iter().map(|l| l.strong).collect();
        assert_eq!(strong.iter().filter(|s| **s).count(), 1);
        assert!(labels[6].strong);
        assert_eq!(labels[6].index, 78);
    }

    #[test]
    fn futures_days_change_at_midnight_and_months_win() {
        // RTY: Sonntag 17:00 bis Montag 16:00 Chicago, dann wieder 17:00.
        let tz = chicago();
        let start = at(&tz, date(2026, 11, 29).at(17, 0, 0, 0));
        let bars: Vec<Bar> = (0..(23 * 4 + 23 * 4))
            .map(|k| {
                let k = k as i64;
                let t = if k < 92 {
                    start + k * 900
                } else {
                    start + 24 * 3600 + (k - 92) * 900
                };
                bar(t)
            })
            .collect();
        let idx = TimeIndex::new(&bars, tz.clone(), 900);
        // Mitternacht Sonntag → Montag: Tag; Montag → Dienstag: Monat (Dezember).
        assert_eq!(idx.civil(28), date(2026, 11, 30).at(0, 0, 0, 0));
        assert_eq!(idx.rank(28), Unit::Day);
        assert_eq!(idx.label_text(28), "30");
        let dec = idx
            .civil
            .iter()
            .position(|t| t.date() == date(2026, 12, 1))
            .unwrap();
        assert_eq!(idx.rank(dec), Unit::Month);
        assert_eq!(idx.label_text(dec), "Dez");
        // Die Sitzungspause 16:00–17:00 ist keine Lücke, nur eine Grenze.
        assert!(idx.marks(Level::Minutes(60)).contains(&92));
        assert!(!idx.marks(Level::Days(1)).contains(&92));
        // Minutenstufen unter 15 min gelten für 15-min-Kerzen nicht.
        assert!(idx.marks(Level::Minutes(5)).is_empty());
    }

    #[test]
    fn years_and_months_text() {
        let tz = ny();
        let bars: Vec<Bar> = [
            date(2026, 11, 30),
            date(2026, 12, 1),
            date(2026, 12, 2),
            date(2027, 1, 4),
            date(2027, 3, 1),
        ]
        .iter()
        .map(|d| bar(at(&tz, d.at(9, 30, 0, 0))))
        .collect();
        let idx = TimeIndex::new(&bars, tz, 3600);
        let texts: Vec<String> = (0..bars.len()).map(|i| idx.label_text(i)).collect();
        assert_eq!(texts, ["09:30", "Dez", "2", "2027", "Mär"]);
        // März liegt im selben Quartal wie Januar.
        assert_eq!(idx.marks(Level::Quarter), [3]);
        assert_eq!(idx.marks(Level::Year), [3]);
        // 30.11.2026 ist ein Montag, der 1.12. liegt in derselben Woche.
        assert_eq!(idx.marks(Level::Week), [3, 4]);
    }

    #[test]
    fn hourly_bars_over_three_months_in_a_narrow_window() {
        // Plan S4.5: 1h über 3 Monate in einem schmalen Fenster.
        let tz = ny();
        let mut days = Vec::new();
        let mut d = date(2026, 9, 1);
        while d < date(2026, 12, 1) {
            if d.weekday().to_monday_zero_offset() < 5 {
                days.push(d);
            }
            d = d.tomorrow().unwrap();
        }
        let bars: Vec<Bar> = days
            .iter()
            .flat_map(|d| {
                let first = at(&tz, d.at(9, 30, 0, 0));
                let hour = at(&tz, d.at(10, 0, 0, 0));
                std::iter::once(bar(first)).chain((0..6).map(move |k| bar(hour + k * 3600)))
            })
            .collect();
        let idx = TimeIndex::new(&bars, tz, 3600);
        for scale in [1.5, 2.0] {
            // Alles passt in 300 logische px.
            let width = (300.0 * scale) as u32;
            let spacing = f64::from(width) / bars.len() as f64;
            let v = Viewport::with_left_edge(0.0, spacing, 0.0, 2.0, plot(width), scale);
            let labels = idx.labels(&v, METRICS, scale, i64::from(width));
            assert!(!labels.is_empty());
            let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
            assert!(
                texts.contains(&"Okt") && texts.contains(&"Nov"),
                "{texts:?}"
            );
            check_no_overlap(&labels, METRICS.advance * scale * GAP_CHARS);
        }
    }

    fn check_no_overlap(labels: &[TimeLabel], gap: f64) {
        for w in labels.windows(2) {
            let (p, n) = (&w[0], &w[1]);
            assert!(
                n.left as f64 - (p.left + i64::from(p.width)) as f64 >= gap - 2.0,
                "{} und {} zu nah",
                p.text,
                n.text
            );
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(300))]

        /// Keine Überlappung nach Textmaßen, Beschriftungen in der Fläche
        /// und an echten Grenzen; dichte und schmale Charts bei 1,5 und 2.
        #[test]
        fn labels_never_overlap(
            gaps in prop::collection::vec(prop::sample::select(vec![300i64, 300, 300, 600, 3600, 17 * 3600, 65 * 3600, 40 * 86_400]), 1..1500),
            bar_seconds in prop::sample::select(vec![60i64, 300, 900, 3600]),
            spacing_logical in 0.05f64..64.0,
            first in -50.0f64..1500.0,
            width_logical in 40u32..2000,
            scale in prop::sample::select(vec![1.5f64, 2.0]),
            futures in any::<bool>(),
        ) {
            let tz = if futures { chicago() } else { ny() };
            let mut t = at(&tz, date(2026, 6, 1).at(9, 30, 0, 0));
            let bars: Vec<Bar> = gaps.iter().map(|g| { t += g.max(&bar_seconds); bar(t) }).collect();
            let idx = TimeIndex::new(&bars, tz, bar_seconds);
            let width = (f64::from(width_logical) * scale) as u32;
            let v = Viewport::with_left_edge(first, spacing_logical * scale, 0.0, 2.0, plot(width), scale);
            let right = i64::from(width) + 80;
            let labels = idx.labels(&v, METRICS, scale, right);
            let gap = METRICS.advance * scale * GAP_CHARS;
            for l in &labels {
                prop_assert!(l.left >= 0 && l.left + i64::from(l.width) <= right);
                prop_assert!(l.index >= 1 && l.index < bars.len());
                let c = v.local_column(l.index);
                prop_assert!(c >= 0 && c < i128::from(width));
                prop_assert_eq!(&l.text, &idx.label_text(l.index));
                prop_assert_eq!(f64::from(l.width), METRICS.width(&l.text, scale).ceil());
            }
            for w in labels.windows(2) {
                let (p, n) = (&w[0], &w[1]);
                prop_assert!(p.index < n.index);
                // Mittig gesetzt und gerundet: höchstens 1 px je Seite weniger.
                prop_assert!(
                    n.left as f64 - (p.left + i64::from(p.width)) as f64 >= gap - 2.0,
                    "{} und {} zu nah", p.text, n.text
                );
            }
            // Alle Beschriftungen stammen aus einer Stufe.
            if !labels.is_empty() {
                let from_one = idx.levels.iter().any(|(_, m)| labels.iter().all(|l| m.binary_search(&l.index).is_ok()));
                prop_assert!(from_one);
            }
        }
    }
}
