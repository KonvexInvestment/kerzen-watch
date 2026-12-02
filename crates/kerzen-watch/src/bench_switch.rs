//! Wechsel-Bench (Funktion „Schneller“):
//! `cargo run --release -p kerzen-watch -- --bench-wechsel "SPY 5m, QQQ, RTY, SPY, 1h, 5m"`.
//!
//! - Misst Start und Wechsel eines Live-Charts an der TWS, ohne Fenster,
//!   auf demselben Weg wie die App: [`Hub`] mit Cache, [`Worker`] und
//!   [`Live`] mit Navigator und Achsen. Gemessen wird mit der Stoppuhr von
//!   [`Live`] ([`crate::timing::Stopwatch`]), die auch das Fenster ins Log
//!   schreibt.
//! - Skript: Der erste Eintrag ist Symbol und Kerzengröße des Starts,
//!   jeder weitere wechselt eines von beiden, wie ein Klick in Watchlist
//!   oder Leiste.
//! - Runden: Die erste beginnt mit dem Start, jede weitere wiederholt die
//!   Wechsel ab dem zweiten Eintrag. Endet das Skript, wo es begann, ist
//!   das wie Durchklicken im Kreis.
//! - Ohne `--bench-cache` beginnt der Lauf mit einem leeren Cache in einem
//!   eigenen Ordner, der am Ende gelöscht wird; so ist die erste Runde
//!   „kalt“ und jede weitere „warm“. Der Cache im Benutzerordner bleibt
//!   unberührt.
//! - Ohne `--bench-takt` wartet jeder Schritt bis „live“ und dann
//!   [`PAUSE`]; mit Takt kommt der nächste Wechsel nach dieser Zeit, wie
//!   schnelles Durchklicken, und nur der letzte wartet bis „live“.
//! - Mit `--bench-vorladen` laufen wie in der App Kurse und Vorladen für
//!   die Symbole des Skripts als Watchlist ([`QuoteWorker`],
//!   [`Prefetcher`]) mit der Kerzengröße des Charts. Nach dem Start wartet
//!   der Lauf, bis alle Reihen im Cache sind (höchstens [`PREFETCH_LIMIT`]),
//!   und misst erst dann die Wechsel.
//! - Braucht die TWS mit der Client-ID des Systems; die App darf dabei
//!   nicht laufen. IB nur lesend wie die App.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use kw_core::{BarSize, Navigator};
use kw_ib::hub::Hub;
use kw_ib::ib::Endpoint;
use kw_ib::prefetch::Prefetcher;
use kw_ib::quotes::{Listed, QuoteWorker};
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker};

use crate::chart::{Axes, Chart};
use crate::entry::Wish;
use crate::live::Live;
use crate::timing::{self, Stopwatch};

/// Pause nach „live“, bevor der nächste Wechsel kommt.
pub const PAUSE: Duration = Duration::from_secs(1);

/// Höchstens so lange je Schritt bis „live“.
pub const STEP_LIMIT: Duration = Duration::from_secs(40);

/// Höchstens so lange auf das Vorladen warten.
pub const PREFETCH_LIMIT: Duration = Duration::from_secs(90);

/// Ein Eintrag des Skripts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Start(String, BarSize),
    Symbol(String),
    Bars(BarSize),
}

impl Step {
    fn label(&self) -> String {
        match self {
            Step::Start(s, b) => format!("{s} {}", b.as_str()),
            Step::Symbol(s) => s.clone(),
            Step::Bars(b) => b.as_str().to_owned(),
        }
    }
}

/// Liest das Skript, etwa `SPY 5m, QQQ, 1h`.
pub fn parse_script(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (i, item) in text.split(',').map(str::trim).enumerate() {
        let words: Vec<&str> = item.split_whitespace().collect();
        let step = match (i, words.as_slice()) {
            (0, [symbol, bars]) => Step::Start(
                symbol.to_ascii_uppercase(),
                bars.parse()
                    .map_err(|_| format!("{bars:?}: keine Kerzengröße"))?,
            ),
            (0, _) => return Err(format!("{item:?}: Start braucht Symbol und Kerzengröße")),
            (_, [word]) => match word.parse::<BarSize>() {
                Ok(b) => Step::Bars(b),
                Err(_) => Step::Symbol(word.to_ascii_uppercase()),
            },
            _ => {
                return Err(format!(
                    "{item:?}: ein Wechsel ist ein Symbol oder eine Kerzengröße"
                ));
            }
        };
        steps.push(step);
    }
    if steps.len() < 2 {
        return Err("Skript braucht einen Start und mindestens einen Wechsel".into());
    }
    Ok(steps)
}

/// Einstellungen eines Laufs.
#[derive(Debug, Clone)]
pub struct Config {
    pub endpoint: Endpoint,
    /// Cache-Ordner; `None`: ein neuer, leerer, am Ende gelöscht.
    pub cache: Option<PathBuf>,
    pub rounds: usize,
    /// Abstand der Wechsel; `None`: jeweils bis „live“ und [`PAUSE`].
    pub pace: Option<Duration>,
    /// Kurse und Vorladen wie in der App.
    pub prefetch: bool,
}

/// Ein gemessener Schritt.
#[derive(Debug, Clone)]
pub struct Row {
    pub round: usize,
    pub label: String,
    pub clock: Stopwatch,
}

/// Ergebnis eines Laufs.
#[derive(Debug, Clone)]
pub struct Report {
    pub rows: Vec<Row>,
    pub cache: String,
    pub pace: Option<Duration>,
    /// Mit Vorladen: Zeit nach „live“ des Starts, bis alle Reihen da
    /// waren, und deren Zahl; `None` ohne Vorladen.
    pub prefetched: Option<(Option<Duration>, usize)>,
}

fn cell(d: Option<Duration>) -> String {
    d.map_or_else(|| "–".to_owned(), timing::ms)
}

/// Median in Millisekunden; `None` ohne Werte.
fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = format!(
            "kerzen-watch Wechsel-Bench\nCache {}, {}\n",
            self.cache,
            match self.pace {
                Some(p) => format!("Takt {}", timing::ms(p)),
                None => format!("jeder Schritt bis „live“, dann {}", timing::ms(PAUSE)),
            }
        );
        if let Some((took, n)) = self.prefetched {
            out.push_str(&match took {
                Some(t) => format!("Vorladen: {n} Reihen nach {}\n", timing::ms(t)),
                None => format!(
                    "Vorladen: {n} Reihen nicht alle binnen {}\n",
                    timing::ms(PREFETCH_LIMIT)
                ),
            });
        }
        out.push_str("Runde | Schritt | übernommen | Cache | Snapshot | live\n");
        for r in &self.rows {
            out.push_str(&format!(
                "{} | {} | {} | {} | {} | {}\n",
                r.round + 1,
                r.label,
                cell(r.clock.switched),
                cell(r.clock.cached),
                cell(r.clock.snapshot),
                cell(r.clock.live),
            ));
        }
        let rounds = self.rows.iter().map(|r| r.round).max().map_or(0, |m| m + 1);
        for round in 0..rounds {
            let rows: Vec<&Row> = self.rows.iter().filter(|r| r.round == round).collect();
            let ms = |f: fn(&Stopwatch) -> Option<Duration>| {
                rows.iter()
                    .filter_map(|r| f(&r.clock))
                    .map(|d| d.as_secs_f64() * 1e3)
                    .collect::<Vec<f64>>()
            };
            let bars = ms(Stopwatch::bars);
            let live = ms(|c| c.live);
            let missing = rows.iter().filter(|r| r.clock.live.is_none()).count();
            out.push_str(&format!(
                "Runde {}: Kerzen Median {} (max {}), live Median {} (max {}), ohne „live“ {}\n",
                round + 1,
                fmt_ms(median(bars.clone())),
                fmt_ms(bars.iter().copied().reduce(f64::max)),
                fmt_ms(median(live.clone())),
                fmt_ms(live.iter().copied().reduce(f64::max)),
                missing,
            ));
        }
        out
    }
}

fn fmt_ms(v: Option<f64>) -> String {
    v.map_or_else(|| "–".to_owned(), |v| format!("{v:.0} ms"))
}

/// Chart, Ansicht und Achsen wie im Fenster.
struct Window {
    live: Live,
    chart: Chart,
    nav: Navigator,
    axes: Axes,
    rx: Receiver<LiveEvent>,
}

impl Window {
    /// Übernimmt Ereignisse bis `deadline`, mit `until_live` nur bis zum
    /// Zustand „live“ des laufenden Schritts. `Err`, wenn der Worker endete.
    fn pump(&mut self, deadline: Instant, until_live: bool) -> Result<(), String> {
        loop {
            if until_live && self.live.stopwatch().live.is_some() {
                return Ok(());
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Ok(());
            }
            match self.rx.recv_timeout(wait) {
                Ok(event) => {
                    let applied = self.live.apply(event, &mut self.chart, &mut self.nav);
                    if let Some(change) = applied.data {
                        self.axes.update(&self.chart, change);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Ok(()),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("Worker beendet".into());
                }
            }
        }
    }
}

/// Neuer leerer Cache-Ordner im Temp-Ordner des Systems.
fn fresh_cache() -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("kerzen-watch-bench-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

pub fn run(config: Config, steps: &[Step]) -> Result<Report, String> {
    let Some(Step::Start(symbol, bar_size)) = steps.first() else {
        return Err("Skript ohne Start".into());
    };
    let (dir, temporary) = match &config.cache {
        Some(d) => (d.clone(), false),
        None => (fresh_cache()?, true),
    };
    let hub = Arc::new(Hub::new(config.endpoint.clone()).with_cache(dir.clone()));
    let symbols: Vec<String> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Start(s, _) | Step::Symbol(s) => Some(s.clone()),
            Step::Bars(_) => None,
        })
        .fold(Vec::new(), |mut v, s| {
            if !v.contains(&s) {
                v.push(s);
            }
            v
        });
    let specs: Vec<InstrumentSpec> = symbols
        .iter()
        .map(|s| InstrumentSpec::parse(s, None))
        .collect();
    let spec = InstrumentSpec::parse(symbol, None);
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    let worker = Worker::start(
        hub.clone(),
        LiveRequest {
            spec: spec.clone(),
            month: None,
            bar_size: *bar_size,
        },
        move |event| tx.send(event).is_ok(),
    )
    .map_err(|e| format!("Live-Thread nicht gestartet: {e}"))?;
    let mut live = Live::new(symbol, *bar_size, None)
        .with_request(spec, None)
        .with_clock(started);
    live.set_worker(worker);
    let chart = live.empty_chart();
    let axes = Axes::new(&chart, kw_render::metrics());
    let nav = Navigator::new(chart.min_tick);
    let mut w = Window {
        live,
        chart,
        nav,
        axes,
        rx,
    };
    let mut rows = Vec::new();
    let mut prefetched = None;
    let mut helpers: Option<(QuoteWorker, Prefetcher)> = None;
    let result = (|| {
        for round in 0..config.rounds.max(1) {
            let script = if round == 0 { steps } else { &steps[1..] };
            for (i, step) in script.iter().enumerate() {
                let last = i + 1 == script.len();
                if !matches!(step, Step::Start(..)) {
                    let wish = match step {
                        Step::Symbol(s) => Wish::Symbol(s.clone()),
                        Step::Bars(b) => Wish::BarSize(*b),
                        Step::Start(..) => unreachable!(),
                    };
                    let Some(chart) = w.live.switch(wish) else {
                        return Err("Wechsel nicht möglich (Worker beendet)".to_owned());
                    };
                    w.chart = chart;
                    w.axes = Axes::new(&w.chart, w.axes.metrics);
                }
                match config.pace {
                    Some(pace) if !last => w.pump(Instant::now() + pace, false)?,
                    _ => {
                        w.pump(Instant::now() + STEP_LIMIT, true)?;
                        // Was nach „live“ kommt (Updates), gehört noch zum
                        // Schritt; dann ruhig wie ein Mensch, der hinsieht.
                        w.pump(Instant::now() + PAUSE, false)?;
                    }
                }
                if config.prefetch {
                    let bar_size = w.live.request().2;
                    match helpers.as_ref() {
                        Some((_, p)) => p.set_wanted(specs.clone(), vec![bar_size]),
                        None => {
                            let listed = symbols
                                .iter()
                                .zip(&specs)
                                .map(|(key, spec)| Listed {
                                    key: key.clone(),
                                    spec: spec.clone(),
                                })
                                .collect();
                            let quotes = QuoteWorker::start(hub.clone(), listed, |_| true)
                                .map_err(|e| e.to_string())?;
                            let p = Prefetcher::start(hub.clone()).map_err(|e| e.to_string())?;
                            p.set_wanted(specs.clone(), vec![bar_size]);
                            helpers = Some((quotes, p));
                            let t0 = Instant::now();
                            let all = || {
                                specs.iter().all(|spec| {
                                    hub.instrument(spec, None).is_some_and(|i| {
                                        hub.has_series(&Hub::series_key(&i, bar_size))
                                    })
                                })
                            };
                            while !all() && t0.elapsed() < PREFETCH_LIMIT {
                                w.pump(Instant::now() + Duration::from_millis(100), false)?;
                            }
                            let took = all().then(|| t0.elapsed());
                            eprintln!(
                                "Vorladen: {}",
                                took.map_or_else(|| "nicht fertig".to_owned(), timing::ms)
                            );
                            prefetched = Some((took, specs.len()));
                        }
                    }
                }
                let row = Row {
                    round,
                    label: step.label(),
                    clock: *w.live.stopwatch(),
                };
                eprintln!(
                    "Runde {} {}: Kerzen {}, live {}",
                    round + 1,
                    row.label,
                    cell(row.clock.bars()),
                    cell(row.clock.live)
                );
                rows.push(row);
            }
        }
        Ok(())
    })();
    w.live.stop();
    if let Some((mut q, mut p)) = helpers {
        q.close();
        p.close();
    }
    if temporary {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result?;
    Ok(Report {
        rows,
        cache: if temporary {
            "neu und leer".to_owned()
        } else {
            dir.display().to_string()
        },
        pace: config.pace,
        prefetched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_starts_with_symbol_and_bar_size_and_then_changes_one() {
        assert_eq!(
            parse_script("spy 5m, qqq, 1h").unwrap(),
            [
                Step::Start("SPY".into(), BarSize::M5),
                Step::Symbol("QQQ".into()),
                Step::Bars(BarSize::H1)
            ]
        );
        assert!(parse_script("SPY").is_err());
        assert!(parse_script("SPY 5m").is_err());
        assert!(parse_script("SPY 5m, QQQ 1h").is_err());
        assert!(parse_script("SPY 7x, QQQ").is_err());
    }

    #[test]
    fn the_median_takes_the_middle() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }
}
