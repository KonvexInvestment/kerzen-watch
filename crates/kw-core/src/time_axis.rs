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
//!   sondern nur eine Grenze an der ersten Kerze danach. Bis zur
//!   Stundenstufe gehört der UTC-Versatz zum Abschnitt: Am Ende der
//!   Sommerzeit kommt 01:00 zweimal (erst EDT, dann EST), und beide sind
//!   Grenzen (Codex S4 R1).
//! - **Text:** nach der größten Einheit, die an der Kerze wechselt: Jahr
//!   (`2027`), Monat (`Dez`), Tag (`30`), sonst Uhrzeit (`14:30`). Diese
//!   vier Textarten sind die Einheiten der Achse; die volle Stunde ist keine
//!   eigene Einheit, sie steht als Uhrzeit wie jede andere.
//! - **Betont** ist eine Beschriftung, deren Einheit größer ist als die der
//!   Stufe, etwa der Tageswechsel zwischen Uhrzeiten oder der Monatswechsel
//!   zwischen Wochen. Das ist der „Wechsel der nächstgrößeren Einheit“ des
//!   Plans.
//! - **Wahl der Stufe:** die feinste, bei der zwischen benachbarten
//!   gleichrangigen Beschriftungen (Einheit der Stufe) mindestens
//!   [`GAP_CHARS`] Zeichenbreiten frei bleiben, gemessen an der Breite jedes
//!   Texts, und bei der auch die Wechsel größerer Einheiten untereinander
//!   diesen Abstand haben. Passt keine (Jahreswechsel dichter als
//!   Beschriftungen), gilt die Jahresstufe, ausgedünnt auf so viele
//!   Kandidaten, wie nebeneinander passen.
//! - **Setzen:** Kandidaten sind die gleichrangigen Grenzen der Stufe und
//!   alle Wechsel größerer Einheiten, auch wenn sie keine Grenze der Stufe
//!   sind (der 1. Oktober an einem Donnerstag auf einer Wochenachse, Codex
//!   S4 R1). Erst die größeren Einheiten, dann die der Stufe, je von links;
//!   eine Beschriftung erscheint nur, wenn sie neben den schon gesetzten
//!   diesen Abstand hat. So verdrängt der Tageswechsel um 9:30 die Stunde
//!   10:00 daneben, statt die ganze Stufe zu vergröbern, und es überlappt
//!   nie etwas.
//! - **Ohne Beschriftung** (etwa eine einzige Kerze) steht die erste
//!   sichtbare Kerze mit dem Text der Stufe da, wenn sie Platz hat.
//! - **Aufwand je Bild:** Binärsuchen und höchstens so viele Kandidaten,
//!   wie Beschriftungen nebeneinander passen, unabhängig von der Länge der
//!   Reihe.
//!
//! Die Börsenzeit jeder Kerze und die Grenzen jeder Stufe werden einmal je
//! Reihe berechnet ([`TimeIndex::new`]); ein Bild sucht nur noch per
//! Binärsuche. Kommt live eine Kerze am Ende dazu, wird nur sie
//! nachgetragen ([`TimeIndex::push`], Funktion „Leistung“).

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use crate::bar::Bar;
use crate::text::TextMetrics;
use crate::view::Viewport;

/// Mindestens so viele Zeichenbreiten bleiben zwischen zwei Beschriftungen frei.
pub const GAP_CHARS: f64 = 4.0;

/// Längster Text einer Einheit: Uhrzeit `hh:mm`, Jahr bis `-9999`.
const MAX_UNIT_CHARS: usize = 5;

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

/// Sekunden eines Tages; ab dieser Kerzenlänge zeigt das Fadenkreuz nur
/// das Datum.
const DAY_SECONDS: i64 = 24 * 60 * 60;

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

    /// Gilt für Kerzen von `bar_seconds`: Minuten-, Tages- und
    /// Wochenstufen nur ab Kerzenlänge.
    pub fn applies(self, bar_seconds: i64) -> bool {
        match self {
            Level::Minutes(n) => i64::from(n) * 60 >= bar_seconds,
            Level::Days(n) => i64::from(n) * DAY_SECONDS >= bar_seconds,
            Level::Week => 7 * DAY_SECONDS >= bar_seconds,
            _ => true,
        }
    }
}

/// Größte Einheit, die von `prev` zu `t` wechselt; die erste Kerze hat `Time`.
fn rank_of(t: DateTime, prev: Option<DateTime>) -> Unit {
    match prev {
        None => Unit::Time,
        Some(p) if t.year() != p.year() => Unit::Year,
        Some(p) if t.month() != p.month() => Unit::Month,
        Some(p) if t.date() != p.date() => Unit::Day,
        Some(_) => Unit::Time,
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
    /// Keine Grenze war zu setzen: die erste sichtbare Kerze, deren Text
    /// Platz hat, mit dem Text der gewählten Einheit ([`TimeIndex::labels`]).
    pub fallback: bool,
    /// Einheit der gewählten Stufe; betont ist, was größer wechselt.
    pub unit: Unit,
}

/// Grenzen einer Stufe.
#[derive(Debug, Clone, PartialEq)]
struct LevelMarks {
    level: Level,
    /// Alle Grenzen, aufsteigend.
    marks: Vec<usize>,
    /// Davon die gleichrangigen (Rang = Einheit der Stufe).
    same: Vec<usize>,
}

/// Börsenzeiten und Grenzen einer Reihe.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeIndex {
    tz: TimeZone,
    civil: Vec<DateTime>,
    /// Größte Einheit, die an der Kerze wechselt (Kerze 0: `Time`).
    rank: Vec<Unit>,
    levels: Vec<LevelMarks>,
    /// Kerzen, an denen mindestens der Tag, der Monat bzw. das Jahr wechselt.
    changes: [Vec<usize>; 3],
    /// Längstes Zonenkürzel der Reihe in Zeichen.
    zone_chars: usize,
    /// Tages- oder Wochenkerzen: im Fadenkreuz nur das Datum.
    dated: bool,
}

impl TimeIndex {
    /// Zeitzone der Reihe.
    pub fn zone(&self) -> &TimeZone {
        &self.tz
    }

    pub fn new(bars: &[Bar], tz: TimeZone, bar_seconds: i64) -> TimeIndex {
        let stamps: Vec<Timestamp> = bars.iter().map(|b| timestamp(b.time)).collect();
        let civil: Vec<DateTime> = stamps.iter().map(|&t| tz.to_datetime(t)).collect();
        let offsets: Vec<i32> = stamps.iter().map(|&t| tz.to_offset(t).seconds()).collect();
        // Längstes Kürzel zwischen erster und letzter Kerze, über alle
        // Übergänge der Zone: Das Kürzel kann ohne Wechsel des Versatzes
        // wechseln, etwa Lissabon 1996 von CET zu WEST (Codex S4 R2).
        let zone_chars = match (stamps.first(), stamps.last()) {
            (Some(&first), Some(&last)) => tz
                .following(first)
                .take_while(|t| t.timestamp() <= last)
                .map(|t| t.abbreviation().chars().count())
                .fold(
                    tz.to_offset_info(first).abbreviation().chars().count(),
                    usize::max,
                ),
            _ => 0,
        };
        let rank = (0..civil.len())
            .map(|i| rank_of(civil[i], i.checked_sub(1).map(|p| civil[p])))
            .collect::<Vec<Unit>>();
        let levels = LEVELS
            .iter()
            .filter(|l| l.applies(bar_seconds))
            .map(|&level| {
                // Bis zur Stunde zählt der Versatz mit: die zweite 01:00.
                let offset_counts = matches!(level, Level::Minutes(n) if n <= 60);
                let marks: Vec<usize> = (1..civil.len())
                    .filter(|&i| {
                        level.key(civil[i]) != level.key(civil[i - 1])
                            || (offset_counts && offsets[i] != offsets[i - 1])
                    })
                    .collect();
                let same = marks
                    .iter()
                    .copied()
                    .filter(|&i| rank[i] == level.unit())
                    .collect();
                LevelMarks { level, marks, same }
            })
            .collect();
        let changes = [Unit::Day, Unit::Month, Unit::Year]
            .map(|u| (1..civil.len()).filter(|&i| rank[i] >= u).collect());
        TimeIndex {
            tz,
            civil,
            rank,
            levels,
            changes,
            zone_chars,
            dated: bar_seconds >= DAY_SECONDS,
        }
    }

    /// Trägt die letzte Kerze von `bars` nach; alle davor stehen schon im
    /// Index, und ihre Zeit liegt nach der vorigen. Gleich [`Self::new`]
    /// über die ganze Reihe, nur ohne die Kerzen davor neu zu rechnen.
    pub fn push(&mut self, bars: &[Bar]) {
        let n = self.civil.len();
        debug_assert_eq!(bars.len(), n + 1, "genau eine neue Kerze");
        let Some(bar) = bars.get(n) else { return };
        let stamp = timestamp(bar.time);
        let civil = self.tz.to_datetime(stamp);
        let prev = n
            .checked_sub(1)
            .map(|p| (self.civil[p], timestamp(bars[p].time)));
        let rank = rank_of(civil, prev.map(|(c, _)| c));
        match prev {
            None => {
                self.zone_chars = self.tz.to_offset_info(stamp).abbreviation().chars().count();
            }
            Some((before, prev_stamp)) => {
                // Übergänge der Zone seit der vorigen Kerze, wie in `new`.
                self.zone_chars = self
                    .tz
                    .following(prev_stamp)
                    .take_while(|t| t.timestamp() <= stamp)
                    .map(|t| t.abbreviation().chars().count())
                    .fold(self.zone_chars, usize::max);
                let offset_changed =
                    self.tz.to_offset(stamp).seconds() != self.tz.to_offset(prev_stamp).seconds();
                for lm in &mut self.levels {
                    let offset_counts = matches!(lm.level, Level::Minutes(m) if m <= 60);
                    if lm.level.key(civil) != lm.level.key(before)
                        || (offset_counts && offset_changed)
                    {
                        lm.marks.push(n);
                        if rank == lm.level.unit() {
                            lm.same.push(n);
                        }
                    }
                }
                for (changes, unit) in
                    self.changes
                        .iter_mut()
                        .zip([Unit::Day, Unit::Month, Unit::Year])
                {
                    if rank >= unit {
                        changes.push(n);
                    }
                }
            }
        }
        self.civil.push(civil);
        self.rank.push(rank);
    }

    /// Wechsel größerer Einheiten als `unit`, aufsteigend.
    fn higher(&self, unit: Unit) -> &[usize] {
        match unit {
            Unit::Time => &self.changes[0],
            Unit::Day => &self.changes[1],
            Unit::Month => &self.changes[2],
            Unit::Year => &[],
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
            .find(|lm| lm.level == level)
            .map_or(&[], |lm| lm.marks.as_slice())
    }

    /// Größte Einheit, die an Kerze `i` wechselt.
    pub fn rank(&self, i: usize) -> Unit {
        self.rank[i]
    }

    /// Text der Beschriftung an Kerze `i`.
    pub fn label_text(&self, i: usize) -> String {
        self.unit_text(i, self.rank[i])
    }

    /// Text von Kerze `i` in einer Einheit.
    fn unit_text(&self, i: usize, unit: Unit) -> String {
        let t = self.civil[i];
        match unit {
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

    /// `true`, wenn Kerze `index` außerhalb der regulären US-Aktienhandelszeit
    /// (`09:30` bis `16:00` Börsenzeit bzw. `09:30` bis `13:00` an verkürzten
    /// Handelstagen wie Black Friday, 3. Juli oder 24. Dez.) liegt. Bei Tages-
    /// und Wochenkerzen immer `false`.
    pub fn is_extended_hours(&self, index: usize) -> bool {
        if self.dated {
            return false;
        }
        let Some(t) = self.civil.get(index) else {
            return false;
        };
        let mins = i32::from(t.hour()) * 60 + i32::from(t.minute());
        let close_mins = if crate::weekend::is_us_early_close_day(t.date()) {
            13 * 60
        } else {
            16 * 60
        };
        !(9 * 60 + 30..close_mins).contains(&mins)
    }

    /// Kurze Beschriftung eines beliebigen Zeitstempels in Börsenzeit für
    /// vertikale Linien auf der Zeitachse, etwa `30.11. 14:35` bzw. `30.11.26`.
    pub fn short_time(&self, seconds: i64) -> String {
        let t = self.tz.to_datetime(timestamp(seconds));
        if self.dated {
            format!(
                "{:02}.{:02}.{:02}",
                t.day(),
                t.month(),
                i64::from(t.year()).rem_euclid(100)
            )
        } else {
            format!(
                "{:02}.{:02}. {:02}:{:02}",
                t.day(),
                t.month(),
                t.hour(),
                t.minute()
            )
        }
    }

    /// Zeit des Fadenkreuzes: Beginn einer Kerze, oder bei mehreren Kerzen
    /// in einer Spalte der Zeitraum vom Beginn der ersten bis zum Beginn der
    /// letzten.
    pub fn crosshair_text(&self, bars: &[Bar], first: usize, last: usize) -> String {
        let (d1, t1, z1) = self.stamp(bars, first);
        if self.dated {
            // Tages- und Wochenkerzen: Uhrzeit und Zone sagen nichts.
            return if first == last {
                d1
            } else {
                format!("{d1} – {}", self.stamp(bars, last).0)
            };
        }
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

    /// Dieselbe Zeit in zwei Zeilen für ein schmales Fenster: Datum über
    /// Uhrzeit, bei einem Zeitraum Beginn über Ende. Nichts fällt weg.
    pub fn crosshair_lines(&self, bars: &[Bar], first: usize, last: usize) -> Vec<String> {
        let (d1, t1, z1) = self.stamp(bars, first);
        if self.dated {
            return if first == last {
                vec![d1]
            } else {
                vec![format!("{d1} –"), self.stamp(bars, last).0]
            };
        }
        if first == last {
            return vec![d1, format!("{t1} {z1}")];
        }
        let (d2, t2, z2) = self.stamp(bars, last);
        if d1 == d2 && z1 == z2 {
            vec![format!("{d1} {t1} –"), format!("{t2} {z1}")]
        } else {
            vec![format!("{d1} {t1} {z1} –"), format!("{d2} {t2} {z2}")]
        }
    }

    /// Höchstens so viele Zeichen hat eine Zeile von
    /// [`Self::crosshair_lines`] bei dieser Reihe: „Mo 30.11.26 14:35 CST –“.
    pub fn crosshair_line_chars(&self) -> usize {
        "Mo 30.11.26 14:35  –".chars().count() + self.zone_chars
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
        let visible = |list: &'_ [usize]| -> Vec<usize> {
            list[list.partition_point(|&i| i < a)..list.partition_point(|&i| i < b)].to_vec()
        };
        let count =
            |list: &[usize]| list.partition_point(|&i| i < b) - list.partition_point(|&i| i < a);
        let inside = |c: f64, w: f64| {
            let left = (c - w / 2.0).round() as i64;
            left >= 0 && left + w.ceil() as i64 <= right
        };
        let has_room = |i: &usize| inside(center(*i), w_of(*i));
        // Benachbarte Beschriftungen mit Platz haben den Abstand; eine am
        // Rand ohne Platz zählt nicht (Codex S4 R3). Bei mehr als `most`
        // (und je einer am Rand) ist das unmöglich und wird nicht geprüft.
        let fits = |list: &[usize]| {
            count(list) <= most + 2 && {
                let vis: Vec<usize> = visible(list).into_iter().filter(has_room).collect();
                vis.len() <= most
                    && vis.windows(2).all(|p| {
                        let (c0, w0) = (center(p[0]), w_of(p[0]));
                        let (c1, w1) = (center(p[1]), w_of(p[1]));
                        c1 - c0 >= (w0 + w1) / 2.0 + gap
                    })
            }
        };
        // Grenzen einer Stufe in der Fläche, gleichmäßig ausgedünnt auf
        // höchstens `most`; das Setzen unten wahrt den Abstand.
        let thinned = |lm: &LevelMarks| -> (Unit, Vec<usize>) {
            let same = &lm.same;
            let (lo, hi) = (
                same.partition_point(|&i| i < a),
                same.partition_point(|&i| i < b),
            );
            let stride = (hi - lo).div_ceil(most).max(1);
            (
                lm.level.unit(),
                (lo..hi).step_by(stride).map(|k| same[k]).collect(),
            )
        };
        // Die feinste Stufe, deren Grenzen passen. Hat keine ihrer Grenzen
        // in der Fläche Platz (etwa ein Tag Minutenkerzen auf der
        // Tagesstufe, oder nur ein Monatswechsel am linken Rand), gilt die
        // letzte feinere Stufe mit Grenzen in der Fläche, ausgedünnt
        // (Codex S4 R2). Passt keine, die Jahresstufe ausgedünnt.
        let mut last_seen: Option<&LevelMarks> = None;
        let mut chosen = None;
        for lm in &self.levels {
            let unit = lm.level.unit();
            let higher = self.higher(unit);
            if fits(&lm.same) && fits(higher) {
                let mut cands = visible(&lm.same);
                cands.extend(visible(higher));
                chosen = Some(match last_seen {
                    Some(prev) if !cands.iter().any(has_room) => thinned(prev),
                    _ => (unit, cands),
                });
                break;
            }
            if count(&lm.same) > 0 {
                last_seen = Some(lm);
            }
        }
        let (unit, cands) =
            chosen.unwrap_or_else(|| self.levels.last().map_or((Unit::Year, Vec::new()), thinned));
        // Setzen nach Rang: größere Einheiten zuerst, dann von links; jede
        // Beschriftung nur, wenn sie neben den schon gesetzten Platz hat.
        let mut order: Vec<usize> = cands
            .into_iter()
            .filter(|&i| inside(center(i), w_of(i)))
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
        if placed.is_empty() {
            // Keine Grenze zu setzen (etwa eine einzige Kerze): die erste
            // sichtbare Kerze, deren Text links Platz hat, mit dem Text der
            // Einheit. Kein Text ist länger als `MAX_UNIT_CHARS`.
            let half = MAX_UNIT_CHARS as f64 * adv / 2.0;
            let i = first_from(&|i| i >= a && center(i) - half >= 0.0);
            if i >= b {
                return Vec::new();
            }
            let text = self.unit_text(i, unit);
            let (c, w) = (center(i), text.chars().count() as f64 * adv);
            return if inside(c, w) {
                vec![TimeLabel {
                    index: i,
                    text,
                    left: (c - w / 2.0).round() as i64,
                    width: w.ceil() as u32,
                    strong: false,
                    fallback: true,
                    unit,
                }]
            } else {
                Vec::new()
            };
        }
        placed
            .into_iter()
            .map(|(c, w, i)| TimeLabel {
                index: i,
                text: self.label_text(i),
                left: (c - w / 2.0).round() as i64,
                width: w.ceil() as u32,
                strong: self.rank[i] > unit,
                fallback: false,
                unit,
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
            volume: 0.0,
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

    #[test]
    fn a_weekly_axis_still_shows_the_month_change() {
        // Codex S4 R1: 14.9. bis 16.10.2026, sieben Stundenkerzen je
        // Werktag, 3 px je Kerze bei 1,5. Der 1. Oktober ist ein Donnerstag,
        // also keine Wochengrenze; „Okt“ muss trotzdem stehen.
        let tz = ny();
        let mut days = Vec::new();
        let mut d = date(2026, 9, 14);
        while d <= date(2026, 10, 16) {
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
        let width = bars.len() as u32 * 3;
        let v = Viewport::with_left_edge(0.0, 3.0, 0.0, 2.0, plot(width), 1.5);
        let labels = idx.labels(&v, METRICS, 1.5, i64::from(width));
        let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
        let okt = labels
            .iter()
            .find(|l| l.text == "Okt")
            .unwrap_or_else(|| panic!("{texts:?}"));
        assert!(okt.strong);
        assert_eq!(idx.civil(okt.index).date(), date(2026, 10, 1));
        // Wochenachse: die Tageszahlen sind Montage.
        let days: Vec<&TimeLabel> = labels
            .iter()
            .filter(|l| idx.rank(l.index) == Unit::Day)
            .collect();
        assert!(days.len() >= 2, "{texts:?}");
        for l in days {
            assert_eq!(
                idx.civil(l.index).weekday(),
                jiff::civil::Weekday::Monday,
                "{texts:?}"
            );
        }
        check_no_overlap(&labels, METRICS.advance * 1.5 * GAP_CHARS);
    }

    #[test]
    fn the_repeated_hour_is_a_boundary_too() {
        // Codex S4 R1: 1.11.2026 in New York, 05:00Z und 06:00Z sind beide 01:00.
        let tz = ny();
        let start = at(&TimeZone::UTC, date(2026, 11, 1).at(3, 0, 0, 0));
        let bars: Vec<Bar> = (0..5).map(|k| bar(start + k * 3600)).collect();
        let idx = TimeIndex::new(&bars, tz, 3600);
        assert_eq!(idx.civil(2), idx.civil(3));
        assert_eq!(idx.marks(Level::Minutes(60)), [1, 2, 3, 4]);
        assert_eq!(idx.label_text(3), "01:00");
        assert_eq!(idx.crosshair_text(&bars, 2, 2), "So 01.11.26 01:00 EDT");
        assert_eq!(idx.crosshair_text(&bars, 3, 3), "So 01.11.26 01:00 EST");
        // Der Tag beginnt nur einmal.
        assert_eq!(idx.marks(Level::Days(1)), [1]);
    }

    #[test]
    fn a_single_bar_gets_its_time() {
        let tz = ny();
        let bars = vec![bar(at(&tz, date(2026, 11, 30).at(9, 30, 0, 0)))];
        let idx = TimeIndex::new(&bars, tz, 300);
        let v = Viewport::with_left_edge(-10.0, 16.0, 0.0, 2.0, plot(400), 2.0);
        let labels = idx.labels(&v, METRICS, 2.0, 400);
        assert_eq!(labels.len(), 1);
        assert_eq!((labels[0].index, labels[0].text.as_str()), (0, "09:30"));
        assert!(!labels[0].strong);
        assert!(labels[0].fallback);
    }

    #[test]
    fn a_day_of_minutes_in_a_narrow_plot_keeps_its_hours() {
        // Codex S4 R2: 1440 Minutenkerzen eines Kalendertags in 288 px. Die
        // 4-Stunden-Grenzen liegen 48 px auseinander und passen nicht; die
        // Tagesstufe hat keine Grenze. Die 4-Stunden-Stufe gilt ausgedünnt.
        let tz = chicago();
        let start = at(&tz, date(2026, 11, 30).at(0, 0, 0, 0));
        let bars: Vec<Bar> = (0..1440).map(|k| bar(start + k * 60)).collect();
        let idx = TimeIndex::new(&bars, tz, 60);
        let v = Viewport::with_left_edge(0.0, 0.2, 0.0, 2.0, plot(288), 1.0);
        let labels = idx.labels(&v, METRICS, 1.0, 288);
        let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.len() >= 2, "{texts:?}");
        for l in &labels {
            assert!(!l.fallback);
            assert!(l.text.ends_with(":00"), "{texts:?}");
            assert_eq!(idx.civil(l.index).hour() % 4, 0, "{texts:?}");
        }
    }

    #[test]
    fn a_month_change_at_the_edge_leaves_a_boundary() {
        // Codex S4 R2: 30-min-Kerzen rund um die Uhr, 0,5 px je Kerze, bis
        // zum 1. Oktober abends; nur die ersten 22 Spalten tragen Kerzen.
        // Der einzige Tageswechsel (1. Oktober 00:00) steht ganz links ohne
        // Platz. Früher stand dann ein Rückfall „Okt“ an einer vollen
        // Stunde; seit R3 zählen Grenzen ohne Platz nicht, und die
        // 2-Stunden-Grenze ganz rechts bekommt ihren Text.
        let tz = ny();
        let start = at(&tz, date(2026, 9, 29).at(0, 0, 0, 0));
        let bars: Vec<Bar> = (0..136).map(|k| bar(start + k * 1800)).collect();
        let idx = TimeIndex::new(&bars, tz, 1800);
        let v = Viewport::with_left_edge(91.5, 0.5, 0.0, 2.0, plot(300), 1.0);
        assert!(v.local_column(96) < 4);
        let labels = idx.labels(&v, METRICS, 1.0, 300);
        assert_eq!(labels.len(), 1, "{labels:?}");
        let l = &labels[0];
        assert!(!l.fallback);
        assert_eq!((l.index, l.text.as_str()), (132, "18:00"));
        assert!(idx.marks(Level::Minutes(120)).contains(&l.index));
        // Mit Platz rechts davon gilt dagegen die 4-Stunden-Stufe.
        let bars: Vec<Bar> = (0..288).map(|k| bar(start + k * 1800)).collect();
        let idx = TimeIndex::new(&bars, ny(), 1800);
        let v = Viewport::with_left_edge(91.5, 2.0, 0.0, 2.0, plot(300), 1.0);
        let labels = idx.labels(&v, METRICS, 1.0, 300);
        assert!(!labels.is_empty());
        assert!(labels.iter().all(|l| !l.fallback), "{labels:?}");
    }

    #[test]
    fn a_clipped_edge_label_does_not_block_the_level() {
        // Codex S4 R3: 16 px je Minutenkerze, 10:00 in Spalte 0 ohne Platz,
        // 10:03 fehlt. 10:00 und 10:05 liegen 64 px auseinander; zählte die
        // angeschnittene 10:00 mit, fiele die 5-min-Stufe weg.
        let tz = ny();
        let start = at(&tz, date(2026, 11, 30).at(10, 0, 0, 0));
        let bars: Vec<Bar> = (0..21)
            .filter(|&k| k != 3)
            .map(|k| bar(start + k * 60))
            .collect();
        let idx = TimeIndex::new(&bars, tz, 60);
        let v = Viewport::with_left_edge(0.5, 16.0, 0.0, 2.0, plot(300), 1.0);
        assert_eq!(v.local_column(0), 0);
        let labels = idx.labels(&v, METRICS, 1.0, 300);
        let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["10:05", "10:10", "10:15"]);
        assert!(labels.iter().all(|l| l.unit == Unit::Time && !l.fallback));
    }

    #[test]
    fn zone_names_count_without_an_offset_change() {
        // Codex S4 R2: Lissabon wechselte im März 1996 von CET zu WEST,
        // beides UTC+1.
        let tz = TimeZone::get("Europe/Lisbon").unwrap();
        let bars = vec![
            bar(at(&tz, date(1996, 3, 29).at(12, 0, 0, 0))),
            bar(at(&tz, date(1996, 4, 2).at(12, 0, 0, 0))),
        ];
        let infos: Vec<String> = bars
            .iter()
            .map(|b| {
                tz.to_offset_info(Timestamp::from_second(b.time).unwrap())
                    .abbreviation()
                    .to_string()
            })
            .collect();
        assert_eq!(infos, ["CET", "WEST"]);
        let idx = TimeIndex::new(&bars, tz, 86_400);
        assert_eq!(idx.zone_chars, 4);
    }

    #[test]
    fn sparse_and_ancient_series_stay_bounded() {
        let tz = ny();
        // Jede 5-min-Kerze an einem neuen Tag: die Tageswechsel sind zu
        // dicht für eine Minutenstufe, es gilt eine gröbere.
        let start = at(&tz, date(2000, 1, 3).at(9, 30, 0, 0));
        let daily: Vec<Bar> = (0..20_000).map(|k| bar(start + k * 86_400)).collect();
        // Ein Kerze je Jahr über 10 000 Jahre: dichter als jede Beschriftung.
        let yearly: Vec<Bar> = (0..10_000)
            .map(|k| bar(at(&tz, date(-4000 + k as i16, 6, 1).at(12, 0, 0, 0))))
            .collect();
        for (bars, secs) in [(daily, 300), (yearly, 3600)] {
            let idx = TimeIndex::new(&bars, tz.clone(), secs);
            for scale in [1.5, 2.0] {
                let width = (300.0 * scale) as u32;
                let spacing = f64::from(width) / bars.len() as f64;
                let v = Viewport::with_left_edge(0.0, spacing, 0.0, 2.0, plot(width), scale);
                let labels = idx.labels(&v, METRICS, scale, i64::from(width));
                assert!(!labels.is_empty());
                assert!(labels.len() <= 10, "{}", labels.len());
                check_no_overlap(&labels, METRICS.advance * scale * GAP_CHARS);
            }
        }
    }

    #[test]
    fn daily_and_weekly_bars_show_only_the_date() {
        let tz = ny();
        let days = [date(2026, 11, 27), date(2026, 11, 30), date(2026, 12, 1)];
        let bars: Vec<Bar> = days
            .iter()
            .map(|d| bar(at(&tz, d.at(0, 0, 0, 0))))
            .collect();
        let idx = TimeIndex::new(&bars, tz.clone(), 86_400);
        assert_eq!(idx.crosshair_text(&bars, 1, 1), "Mo 30.11.26");
        assert_eq!(idx.crosshair_text(&bars, 0, 2), "Fr 27.11.26 – Di 01.12.26");
        assert_eq!(idx.crosshair_lines(&bars, 1, 1), ["Mo 30.11.26"]);
        assert_eq!(
            idx.crosshair_lines(&bars, 0, 2),
            ["Fr 27.11.26 –", "Di 01.12.26"]
        );
        assert!(idx.marks(Level::Minutes(240)).is_empty(), "keine Stunden");
        assert_eq!(idx.marks(Level::Days(1)), [1, 2]);
        assert_eq!(idx.label_text(2), "Dez");
        // Wochenkerzen: keine Tagesstufe, die Woche gilt.
        let weeks = TimeIndex::new(&bars, tz, 604_800);
        assert!(weeks.marks(Level::Days(1)).is_empty());
        assert_eq!(weeks.marks(Level::Week), [1]);
    }

    #[test]
    fn two_line_crosshair_keeps_everything() {
        let bars = rth(&[date(2026, 10, 30), date(2026, 11, 2)], 5);
        let idx = TimeIndex::new(&bars, ny(), 300);
        assert_eq!(
            idx.crosshair_lines(&bars, 0, 0),
            ["Fr 30.10.26", "09:30 EDT"]
        );
        assert_eq!(
            idx.crosshair_lines(&bars, 78, 83),
            ["Mo 02.11.26 09:30 –", "09:55 EST"]
        );
        assert_eq!(
            idx.crosshair_lines(&bars, 77, 78),
            ["Fr 30.10.26 15:55 EDT –", "Mo 02.11.26 09:30 EST"]
        );
        let n = idx.crosshair_line_chars();
        assert_eq!(n, 23);
        for (f, l) in [(0, 0), (78, 83), (77, 78)] {
            for line in idx.crosshair_lines(&bars, f, l) {
                assert!(line.chars().count() <= n, "{line}");
            }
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
        #![proptest_config(ProptestConfig::with_cases(200))]

        /// Kerze für Kerze angehängt ergibt denselben Index wie der Neuaufbau,
        /// auch über Wechsel der Sommerzeit, Jahre und Zonenkürzel hinweg.
        #[test]
        fn pushing_bar_by_bar_equals_building_at_once(
            start in 1_700_000_000i64..1_900_000_000,
            gaps in prop::collection::vec(prop::sample::select(vec![60i64, 300, 900, 3600, 4 * 3600, 17 * 3600, 86_400, 3 * 86_400, 40 * 86_400]), 0..300),
            bar_seconds in prop::sample::select(vec![60i64, 300, 900, 1800, 3600, 4 * 3600, 86_400, 604_800]),
            zone in prop::sample::select(vec!["America/New_York", "America/Chicago", "Europe/Lisbon", "UTC"]),
        ) {
            let tz = TimeZone::get(zone).unwrap();
            let mut t = start;
            let bars: Vec<Bar> = std::iter::once(bar(t))
                .chain(gaps.iter().map(|g| { t += g; bar(t) }))
                .collect();
            let mut idx = TimeIndex::new(&[], tz.clone(), bar_seconds);
            for n in 1..=bars.len() {
                idx.push(&bars[..n]);
            }
            prop_assert_eq!(idx, TimeIndex::new(&bars, tz, bar_seconds));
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
            let is_mark = |i: usize| idx.levels.iter().any(|lm| lm.marks.binary_search(&i).is_ok());
            let adv = METRICS.advance * scale;
            let center = |i: usize| v.local_column(i) as f64 + 0.5;
            let half = MAX_UNIT_CHARS as f64 * adv / 2.0;
            // Erste sichtbare Kerze, deren längster Text links Platz hat.
            let first_room = (0..bars.len())
                .find(|&i| v.local_column(i) >= 0 && center(i) - half >= 0.0)
                .filter(|&i| v.local_column(i) < i128::from(width));
            for l in &labels {
                prop_assert!(l.left >= 0 && l.left + i64::from(l.width) <= right);
                prop_assert!(l.index < bars.len());
                let c = v.local_column(l.index);
                prop_assert!(c >= 0 && c < i128::from(width));
                // Alle Beschriftungen gehören zu einer Stufe (Codex S4 R3).
                prop_assert_eq!(l.unit, labels[0].unit);
                if l.fallback {
                    // Rückfall (Codex S4 R2): einzige Beschriftung, an der
                    // ersten sichtbaren Kerze mit Platz, genau mit dem Text
                    // der gewählten Einheit, auch wenn die Kerze Grenze
                    // einer feineren Stufe ist.
                    prop_assert_eq!(labels.len(), 1);
                    prop_assert_eq!(Some(l.index), first_room);
                    prop_assert_eq!(&idx.unit_text(l.index, l.unit), &l.text);
                    prop_assert!(!l.strong);
                } else {
                    prop_assert!(is_mark(l.index));
                    prop_assert_eq!(&l.text, &idx.label_text(l.index));
                    prop_assert_eq!(l.strong, idx.rank(l.index) > l.unit);
                }
                prop_assert_eq!(f64::from(l.width), METRICS.width(&l.text, scale).ceil());
            }
            // Eine Kerze, deren längster Text ganz Platz hat, bekommt die
            // Achse nie leer (Codex S4 R2).
            if let Some(i) = first_room
                && center(i) + half <= right as f64 - 1.0
            {
                prop_assert!(!labels.is_empty(), "leer trotz Platz bei Kerze {i}");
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
            // Höchstens so viele, wie nebeneinander passen.
            let most = (f64::from(width) / (METRICS.advance * scale * (1.0 + GAP_CHARS))).floor() as usize + 2;
            prop_assert!(labels.len() <= most, "{} Beschriftungen", labels.len());
        }
    }

    #[test]
    fn extended_hours_respects_early_close_days() {
        let ny = TimeZone::get("America/New_York").unwrap();
        // Black Friday 2026-11-27: 12:55 EST ist RTH, 13:00 EST ist bereits Nachbörse.
        let bars = vec![
            Bar {
                time: "2026-11-27T17:55:00Z"
                    .parse::<Timestamp>()
                    .unwrap()
                    .as_second(),
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            },
            Bar {
                time: "2026-11-27T18:00:00Z"
                    .parse::<Timestamp>()
                    .unwrap()
                    .as_second(),
                open: 100.5,
                high: 101.0,
                low: 100.0,
                close: 100.8,
                volume: 0.0,
            },
            // Normaler Dienstag 2026-12-08: 15:55 EST ist RTH, 16:00 EST ist Nachbörse.
            Bar {
                time: "2026-12-08T20:55:00Z"
                    .parse::<Timestamp>()
                    .unwrap()
                    .as_second(),
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            },
            Bar {
                time: "2026-12-08T21:00:00Z"
                    .parse::<Timestamp>()
                    .unwrap()
                    .as_second(),
                open: 100.5,
                high: 101.0,
                low: 100.0,
                close: 100.8,
                volume: 0.0,
            },
        ];
        let idx = TimeIndex::new(&bars, ny, 300);
        assert!(!idx.is_extended_hours(0), "Black Friday 12:55 EST ist RTH");
        assert!(
            idx.is_extended_hours(1),
            "Black Friday 13:00 EST ist Nachbörse"
        );
        assert!(!idx.is_extended_hours(2), "normaler Tag 15:55 EST ist RTH");
        assert!(
            idx.is_extended_hours(3),
            "normaler Tag 16:00 EST ist Nachbörse"
        );
    }
}
