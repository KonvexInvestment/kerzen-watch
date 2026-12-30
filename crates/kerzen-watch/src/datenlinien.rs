//! Tagesbuch der belegten Datenlinien bei IB ([`kw_ib::lines`]).
//!
//! Das Log beginnt mit jedem Start neu. Für den Verlauf über mehrere Tage
//! steht darum je Tag eine Zeile in [`FILE`] neben `zuletzt.txt`, mit der
//! Spitze des Tages. Ein Thread sieht einmal je Minute nach; geschrieben
//! und gemeldet wird nur, was sich geändert hat. Nicht bei `--record`.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use jiff::civil::Date;
use jiff::{Timestamp, tz::TimeZone};
use kw_ib::lines::{METER, Report, Usage};

pub const FILE: &str = "datenlinien.csv";
const EVERY: Duration = Duration::from_secs(60);
/// So viele Tage bleiben in der Datei.
const MAX_DAYS: usize = 400;
const HEADER: &str = "Tag;Linien;Kurse;Optionen;Laufende Kerzen;Uhrzeit (UTC);Abgelehnt;Historie";

/// Ein Tag in UTC wie das Log. So fällt die Grenze nicht in die
/// US-Handelszeit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Day {
    date: Date,
    peak: Usage,
    /// Uhrzeit der Spitze, auf die Minute.
    at: String,
    refused: u32,
    history: u32,
}

impl Day {
    fn parse(line: &str) -> Option<Day> {
        let f: Vec<&str> = line.trim().split(';').collect();
        let [date, _, quotes, options, bars, at, refused, history] = f[..] else {
            return None;
        };
        Some(Day {
            date: date.parse().ok()?,
            peak: Usage {
                quotes: quotes.parse().ok()?,
                options: options.parse().ok()?,
                bars: bars.parse().ok()?,
            },
            at: at.to_owned(),
            refused: refused.parse().ok()?,
            history: history.parse().ok()?,
        })
    }

    fn line(&self) -> String {
        let p = self.peak;
        format!(
            "{};{};{};{};{};{};{};{}",
            self.date,
            p.lines(),
            p.quotes,
            p.options,
            p.bars,
            self.at,
            self.refused,
            self.history
        )
    }
}

/// Führt `report` in `text` nach: der neue Text und der Tag, oder `None`,
/// wenn sich nichts geändert hat.
fn merge(text: &str, date: Date, at: &str, report: &Report) -> Option<(String, Day)> {
    let mut days: Vec<Day> = text.lines().filter_map(Day::parse).collect();
    let i = days.iter().position(|d| d.date == date);
    let old = i.map(|i| days.remove(i));
    let mut day = old.clone().unwrap_or(Day {
        date,
        peak: Usage::default(),
        at: at.to_owned(),
        refused: 0,
        history: 0,
    });
    if report.peak.total() > day.peak.total() {
        day.peak = report.peak;
        day.at = at.to_owned();
    }
    day.refused = day.refused.saturating_add(report.refused);
    day.history = day.history.saturating_add(report.history);
    let empty = day.peak.total() == 0 && day.refused == 0 && day.history == 0;
    if empty || old.as_ref() == Some(&day) {
        return None;
    }
    days.push(day.clone());
    days.sort_by_key(|d| d.date);
    let skip = days.len().saturating_sub(MAX_DAYS);
    let mut out = format!("{HEADER}\n");
    for d in &days[skip..] {
        out.push_str(&d.line());
        out.push('\n');
    }
    Some((out, day))
}

/// Der laufende Stand als Satz für das Log.
fn sentence(now: Usage, day: Option<&Day>) -> String {
    let mut text = format!(
        "Datenlinien: {} belegt (Kurse {}, Optionen {}), dazu laufende Kerzen: {}",
        now.lines(),
        now.quotes,
        now.options,
        now.bars
    );
    if let Some(d) = day {
        text.push_str(&format!(
            "; Tagesspitze {} um {} UTC",
            d.peak.lines(),
            d.at.as_str()
        ));
    }
    text
}

/// Der Thread; das Verwerfen schreibt den letzten Stand.
pub struct Journal {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Journal {
    pub fn start(dir: &Path) -> std::io::Result<Journal> {
        let path = dir.join(FILE);
        let (stop, rx) = channel();
        let thread = std::thread::Builder::new()
            .name("kw-datenlinien".into())
            .spawn(move || run(&path, &rx))?;
        Ok(Journal {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(path: &Path, rx: &Receiver<()>) {
    let mut told: Option<Usage> = None;
    let mut pending = Report::default();
    loop {
        let last = rx.recv_timeout(EVERY) != Err(RecvTimeoutError::Timeout);
        let fresh = METER.take();
        if fresh.refused > 0 {
            log::warn!(
                "IBKR hat {} Kursabos abgelehnt: Alle Datenlinien sind belegt, davon {} durch kerzen-watch",
                fresh.refused,
                fresh.now.lines()
            );
        }
        pending = add(pending, &fresh);
        let now = Timestamp::now().to_zoned_datetime(TimeZone::UTC);
        let day = match save(
            path,
            now.date(),
            &now.strftime("%H:%M").to_string(),
            &pending,
        ) {
            Ok(day) => {
                pending = Report::default();
                day
            }
            Err(e) => {
                // Der Stand bleibt für den nächsten Versuch.
                log::warn!("{FILE}: {e}");
                None
            }
        };
        if !last && told.unwrap_or_default() != fresh.now {
            log::info!("{}", sentence(fresh.now, day.as_ref()));
            told = Some(fresh.now);
        }
        if last {
            return;
        }
    }
}

/// `old`, der nicht geschrieben werden konnte, und der neue Stand.
fn add(old: Report, fresh: &Report) -> Report {
    Report {
        now: fresh.now,
        peak: if old.peak.total() > fresh.peak.total() {
            old.peak
        } else {
            fresh.peak
        },
        refused: old.refused.saturating_add(fresh.refused),
        history: old.history.saturating_add(fresh.history),
    }
}

/// Schreibt den Tag nach und gibt ihn zurück, auch ohne Änderung.
fn save(path: &Path, date: Date, at: &str, report: &Report) -> std::io::Result<Option<Day>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    match merge(&text, date, at, report) {
        Some((new, day)) => {
            kw_ib::local::write_atomic(path, new.as_bytes())?;
            Ok(Some(day))
        }
        None => Ok(text.lines().filter_map(Day::parse).find(|d| d.date == date)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn usage(quotes: u32, options: u32, bars: u32) -> Usage {
        Usage {
            quotes,
            options,
            bars,
        }
    }

    fn report(peak: Usage, refused: u32, history: u32) -> Report {
        Report {
            now: peak,
            peak,
            refused,
            history,
        }
    }

    #[test]
    fn a_day_keeps_its_peak_and_adds_up_requests_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let day = date(2026, 12, 30);
        let step = |at: &str, r: Report| save(&path, day, at, &r).unwrap();
        // Ohne Verbindung entsteht keine Datei.
        assert_eq!(step("08:00", Report::default()), None);
        assert!(!path.exists());
        step("09:31", report(usage(29, 0, 1), 0, 40));
        step("10:00", report(usage(12, 0, 1), 2, 3));
        step("15:42", report(usage(29, 4, 2), 0, 0));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{HEADER}\n2026-12-30;33;29;4;2;15:42;2;43\n")
        );
        // Ein ruhiger Schritt ändert nichts, nennt aber den Tag.
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        let same = step("16:00", report(usage(5, 0, 0), 0, 0)).unwrap();
        assert_eq!((same.peak.lines(), same.at.as_str()), (33, "15:42"));
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
    }

    #[test]
    fn closing_the_journal_writes_the_last_state() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::start(dir.path()).unwrap();
        METER.history();
        drop(journal);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        let days: Vec<Day> = text.lines().filter_map(Day::parse).collect();
        assert!(days.len() == 1 && days[0].history >= 1, "{text}");
    }

    #[test]
    fn days_stay_in_order_damaged_lines_go_and_old_days_expire() {
        let mut text = String::from("Tag;irgendwas\nkaputt\n2026-12-31;9;9;0;1;09:00;0;1\n");
        let r = report(usage(3, 0, 1), 0, 1);
        let (new, _) = merge(&text, date(2026, 12, 30), "12:00", &r).unwrap();
        assert_eq!(
            new,
            format!("{HEADER}\n2026-12-30;3;3;0;1;12:00;0;1\n2026-12-31;9;9;0;1;09:00;0;1\n")
        );
        let mut d = date(2025, 1, 1);
        text.clear();
        for _ in 0..MAX_DAYS {
            text.push_str(&format!("{d};1;1;0;0;09:00;0;0\n"));
            d = d.tomorrow().unwrap();
        }
        let (new, _) = merge(&text, d, "12:00", &r).unwrap();
        assert_eq!(new.lines().count(), MAX_DAYS + 1);
        assert!(!new.contains("2025-01-01") && new.contains("2025-01-02"));
    }

    #[test]
    fn an_unwritten_report_is_kept_and_the_log_names_lines_and_peak() {
        let kept = add(
            report(usage(30, 0, 1), 1, 5),
            &report(usage(10, 0, 1), 1, 2),
        );
        assert_eq!((kept.peak, kept.now), (usage(30, 0, 1), usage(10, 0, 1)));
        assert_eq!((kept.refused, kept.history), (2, 7));
        let (_, day) = merge("", date(2026, 12, 30), "09:31", &kept).unwrap();
        assert_eq!(
            sentence(kept.now, Some(&day)),
            "Datenlinien: 10 belegt (Kurse 10, Optionen 0), dazu laufende Kerzen: 1; Tagesspitze 30 um 09:31 UTC"
        );
    }
}
