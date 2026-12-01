//! Live-Chart im Fenster (Plan S5): Startbefehl
//! `kerzen-watch SYMBOL BARSIZE [--month] [--exchange] [--host --port --client-id] [--record]`.
//!
//! Den Thread, der mit der TWS spricht, hält [`kw_ib::worker::Worker`]; seine
//! Ereignisse kommen über den `EventLoopProxy` an und werden hier in die
//! Reihe ([`LiveSeries`]), die Ansicht und den Zustand übernommen:
//! - Ein Snapshot ersetzt seinen Zeitraum, ein Update die Kerze mit
//!   gleicher Zeit; Daten einer alten Sitzung verwirft die Reihe.
//! - Stand die letzte Kerze im Bild, folgt die Ansicht neuen Kerzen; sonst
//!   bleibt sie stehen ([`Navigator::mark`], [`Navigator::restore`]).
//! - Der Zustand steht im Fenstertitel und, außer bei „live“, im Bild. Bei
//!   „keine Daten“ ist die Fläche leer (Leerhinweis), die Reihe bleibt für
//!   `chart.json` erhalten (Codex S5 R1).
//! - Mit `--record` schneidet `ibapi` jede Sitzung unter
//!   `recordings/<lauf>/` mit; beim Schließen kommt die Reihe des Charts als
//!   `chart.json` (Schema von `kw-probe fetch`) dazu, für Beweis 10, und
//!   der Zustand beim Schließen samt Zeit auf die Millisekunde
//!   (`schluss.txt`, [`kw_ib::replay::Closing`], Codex S5 R3).
//!   Schließen hält erst den Worker an und friert die Reihe ein
//!   ([`Live::stop`]); gespeichert wird nach dem Ende der Ereignisschleife,
//!   damit das Fenster nicht auf die Platte wartet ([`Live::close`]).

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::{BarSize, Fixture, Instrument, LiveSeries, Navigator, SCHEMA_VERSION};
use kw_ib::ib::default_duration;
use kw_ib::live::Status;
use kw_ib::replay::{CLOSING_FILE, Closing};
use kw_ib::worker::{LiveEvent, Worker, use_rth};

use crate::chart::Chart;

/// Was ein Ereignis geändert hat.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// Der Fenstertitel ist neu.
    pub title: bool,
    /// Reihe, Tick oder Zeitzone sind neu: Achsen neu berechnen.
    pub data: bool,
    /// Ein neues Bild ist nötig.
    pub frame: bool,
}

/// Zustand des Live-Charts.
pub struct Live {
    /// Symbol und Kerzengröße im Titel; nach dem Auflösen das lokale Symbol.
    label: String,
    series: LiveSeries,
    status: Status,
    instrument: Option<Instrument>,
    /// Kerzen, die eine Prüfregel verletzten: in übernommenen Snapshots
    /// und in Updates, die der Worker abwies.
    rejected: u64,
    /// Lücken der Reihe ([`LiveSeries::gaps`]), nach jeder Änderung.
    gaps: Vec<i64>,
    worker: Option<Worker>,
    /// Ordner des Mitschnitts (`--record`).
    record: Option<PathBuf>,
    /// Nach [`Self::stop`]: Die Reihe nimmt nichts mehr an. Die Zeit ist
    /// die Schließzeit in `chart.json`; sie gilt für Beweis 10, auch wenn
    /// das Speichern erst nach der Ereignisschleife kommt (Codex S5 R2).
    stopped: Option<Timestamp>,
}

impl Live {
    pub fn new(symbol: &str, bar_size: BarSize, record: Option<PathBuf>) -> Live {
        Live {
            label: format!("{symbol} {}", bar_size.as_str()),
            series: LiveSeries::new(bar_size),
            status: Status::Loading,
            instrument: None,
            rejected: 0,
            gaps: Vec::new(),
            worker: None,
            record,
            stopped: None,
        }
    }

    /// Leerer Chart, bis das Instrument aufgelöst ist. Der Tick 0,01 und
    /// UTC gelten nur bis dahin; Kerzen kommen erst danach.
    pub fn empty_chart(&self) -> Chart {
        Chart {
            title: self.title(),
            bars: Vec::new(),
            min_tick: 0.01,
            time_zone: TimeZone::UTC,
            bar_size: self.series.bar_size(),
        }
    }

    pub fn set_worker(&mut self, worker: Worker) {
        self.worker = Some(worker);
    }

    pub fn title(&self) -> String {
        format!("kerzen-watch – {} – {}", self.label, self.status.text())
    }

    /// Text im Bild: der Zustand, außer bei „live“.
    pub fn overlay_text(&self) -> Option<String> {
        (self.status != Status::Live).then(|| self.status.text())
    }

    pub fn gaps(&self) -> &[i64] {
        &self.gaps
    }

    /// Übernimmt ein Ereignis des Workers in Chart und Ansicht.
    pub fn apply(&mut self, event: LiveEvent, chart: &mut Chart, nav: &mut Navigator) -> Applied {
        if self.stopped.is_some() {
            return Applied::default();
        }
        match event {
            LiveEvent::Instrument(instrument) => {
                chart.min_tick = instrument.min_tick;
                chart.time_zone = instrument.exchange_time_zone().unwrap_or_else(|| {
                    log::warn!(
                        "Zeitzone {:?} unbekannt, Zeitachse in UTC",
                        instrument.time_zone
                    );
                    TimeZone::UTC
                });
                nav.set_min_tick(&chart.bars, instrument.min_tick);
                self.label = format!(
                    "{} {}",
                    instrument.local_symbol,
                    self.series.bar_size().as_str()
                );
                self.instrument = Some(*instrument);
                chart.title = self.title();
                Applied {
                    title: true,
                    data: true,
                    frame: true,
                }
            }
            LiveEvent::Status(status) => {
                if status == self.status {
                    return Applied::default();
                }
                self.status = status;
                chart.title = self.title();
                // „keine Daten“: leere Fläche mit Leerhinweis (Plan S5.3).
                let clear = status == Status::NoData && !chart.bars.is_empty();
                if clear {
                    let mark = nav.mark(&chart.bars);
                    chart.bars.clear();
                    self.gaps.clear();
                    nav.restore(&chart.bars, mark);
                }
                Applied {
                    title: true,
                    data: clear,
                    frame: true,
                }
            }
            LiveEvent::Snapshot {
                session,
                span,
                bars,
                rejected,
            } => {
                let mark = nav.mark(&chart.bars);
                let result = self.series.snapshot(session, span, bars);
                if result.is_ok() {
                    self.rejected += u64::from(rejected);
                    if rejected > 0 {
                        log::warn!(
                            "Sitzung {session}: {rejected} Kerzen verletzten eine Prüfregel"
                        );
                    }
                }
                self.merged(result, chart, nav, mark)
            }
            LiveEvent::Rejected { session } => {
                // Wie `LiveSeries::update`: nur die Sitzung des Snapshots
                // (Gemini S5 R2).
                if session == self.series.session() && session > 0 {
                    self.rejected += 1;
                }
                Applied::default()
            }
            LiveEvent::Update { session, bar } => {
                let mark = nav.mark(&chart.bars);
                let result = self.series.update(session, bar);
                self.merged(result, chart, nav, mark)
            }
        }
    }

    fn merged(
        &mut self,
        result: Result<bool, kw_core::Refused>,
        chart: &mut Chart,
        nav: &mut Navigator,
        mark: kw_core::ViewMark,
    ) -> Applied {
        match result {
            Ok(true) => {
                chart.bars = self.series.bars().to_vec();
                self.gaps = self.series.gaps();
                nav.restore(&chart.bars, mark);
                Applied {
                    title: false,
                    data: true,
                    frame: true,
                }
            }
            Ok(false) => Applied::default(),
            Err(e) => {
                log::warn!("Live-Daten verworfen: {e}");
                Applied::default()
            }
        }
    }

    /// Beendet den Worker ohne zu warten; danach nimmt die Reihe nichts
    /// mehr an. Für das Schließen des Fensters.
    pub fn stop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            worker.close();
        }
        self.stopped.get_or_insert_with(Timestamp::now);
    }

    /// [`Self::stop`] und bei `--record` den Zustand beim Schließen nach
    /// `schluss.txt` und die Reihe nach `chart.json`. Höchstens einmal
    /// wirksam; `Err`, wenn das Speichern scheiterte.
    pub fn close(&mut self) -> Result<(), String> {
        self.stop();
        let Some(dir) = self.record.take() else {
            return Ok(());
        };
        let closed = self.stopped.unwrap_or_else(Timestamp::now);
        let Some(fixture) = self.fixture(closed) else {
            log::warn!("Mitschnitt ohne Instrument, keine chart.json");
            return Ok(());
        };
        // Der Zustand ist seit `stop` eingefroren wie die Reihe.
        let closing = Closing {
            status: self.status.text(),
            at_ms: closed.as_millisecond(),
        };
        let path = dir.join(CLOSING_FILE);
        kw_ib::local::write_atomic(&path, closing.to_text().as_bytes()).map_err(|e| {
            format!(
                "Zustand beim Schließen nicht gespeichert ({}): {e}",
                path.display()
            )
        })?;
        save(&dir, &fixture)
    }

    /// Die Reihe des Charts im Schema von `kw-probe fetch`.
    pub fn fixture(&self, now: Timestamp) -> Option<Fixture> {
        let instrument = self.instrument.clone()?;
        let bar_size = self.series.bar_size();
        let rejected = self.rejected + self.series.rejected();
        Some(Fixture {
            schema_version: SCHEMA_VERSION,
            use_rth: use_rth(&instrument),
            instrument,
            bar_size,
            what_to_show: "TRADES".into(),
            requested_end: None,
            duration: default_duration(bar_size).to_string(),
            fetched_at: now.as_second(),
            rejected_bars: u32::try_from(rejected).unwrap_or(u32::MAX),
            bars: self.series.bars().to_vec(),
            schedule: None,
        })
    }

    #[cfg(test)]
    pub fn series(&self) -> &[kw_core::Bar] {
        self.series.bars()
    }
}

fn save(dir: &Path, fixture: &Fixture) -> Result<(), String> {
    let path = dir.join("chart.json");
    match kw_ib::local::write_atomic(&path, fixture.to_json_pretty().as_bytes()) {
        Ok(()) => {
            log::info!(
                "Reihe des Charts gespeichert: {} Kerzen in {}",
                fixture.bars.len(),
                path.display()
            );
            Ok(())
        }
        Err(e) => Err(format!(
            "Reihe des Charts nicht gespeichert ({}): {e}",
            path.display()
        )),
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            log::error!("{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{Bar, InstrumentKind, PlotRect, Span};

    fn instrument() -> Instrument {
        Instrument {
            con_id: 1,
            kind: InstrumentKind::Future,
            symbol: "TEST".into(),
            local_symbol: "TESTZ6".into(),
            exchange: "XCHG".into(),
            primary_exchange: None,
            trading_class: "TEST".into(),
            currency: "USD".into(),
            multiplier: Some(50.0),
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            contract_month: Some("202612".into()),
            last_trade_date: None,
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close,
        }
    }

    const PLOT: PlotRect = PlotRect {
        x0: 0,
        y0: 0,
        width: 800,
        height: 400,
    };

    fn span(from: i64, to: i64) -> Span {
        Span { from, to }
    }

    fn setup() -> (Live, Chart, Navigator) {
        let live = Live::new("TEST", BarSize::M5, None);
        let chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        nav.layout(&chart.bars, PLOT, 1.0);
        (live, chart, nav)
    }

    #[test]
    fn title_and_overlay_follow_the_status() {
        let (mut live, mut chart, mut nav) = setup();
        assert_eq!(chart.title, "kerzen-watch – TEST 5m – lädt");
        assert_eq!(live.overlay_text().as_deref(), Some("lädt"));
        let a = live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert!(a.title && a.data);
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 5m – lädt");
        assert_eq!(chart.min_tick, 0.25);
        assert_eq!(chart.time_zone, TimeZone::get("America/Chicago").unwrap());
        let a = live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert!(a.title && a.frame && !a.data);
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 5m – live");
        assert_eq!(live.overlay_text(), None);
        // Derselbe Zustand noch einmal ändert nichts.
        let a = live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert_eq!(a, Applied::default());
    }

    #[test]
    fn snapshot_and_updates_reach_the_chart_and_old_sessions_do_not() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let bars: Vec<Bar> = (1..=50).map(|i| bar(300 * i, 10.0)).collect();
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 300 * 50),
                bars,
                rejected: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.data && a.frame);
        assert_eq!(chart.bars.len(), 50);
        // Die Startansicht zeigt die letzte Kerze: Die Ansicht folgt.
        let before = nav.view().unwrap().local_column(49);
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.data);
        assert_eq!(chart.bars.len(), 51);
        // Die neue letzte Kerze steht, wo die alte stand.
        assert_eq!(nav.view().unwrap().local_column(50), before);
        // Gleiches Update noch einmal: nichts zu tun.
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        // Sitzung 2 liefert einen Snapshot; danach zählt Sitzung 1 nicht mehr.
        let bars: Vec<Bar> = (40..=52).map(|i| bar(300 * i, 10.0)).collect();
        live.apply(
            LiveEvent::Snapshot {
                session: 2,
                span: span(300 * 40, 300 * 52),
                bars,
                rejected: 1,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(chart.bars.len(), 52);
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 53, 10.0),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(chart.bars.len(), 52);
        assert_eq!(live.series(), &chart.bars[..]);
        // Ein abgewiesenes Update zählt mit (Codex S5 R1); ein abgewiesener
        // Snapshot oder ein abgewiesenes Update einer alten oder noch
        // snapshotlosen Sitzung nicht (Gemini S5 R2).
        live.apply(LiveEvent::Rejected { session: 2 }, &mut chart, &mut nav);
        live.apply(LiveEvent::Rejected { session: 1 }, &mut chart, &mut nav);
        live.apply(LiveEvent::Rejected { session: 3 }, &mut chart, &mut nav);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0)],
                rejected: 5,
            },
            &mut chart,
            &mut nav,
        );
        let f = live
            .fixture(Timestamp::from_second(1_800_000_000).unwrap())
            .unwrap();
        assert_eq!(f.bars, chart.bars);
        assert_eq!((f.rejected_bars, f.use_rth), (2, false));
        assert_eq!(f.duration, default_duration(BarSize::M5).to_string());
    }

    #[test]
    fn closing_writes_the_series_once_when_recording() {
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("lauf");
        let mut live = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        // Ohne Instrument keine Datei.
        let mut early = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        early.close().unwrap();
        assert!(!rec.join("chart.json").exists());
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0), bar(600, 10.25)],
                rejected: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.close().unwrap();
        let text = std::fs::read_to_string(rec.join("chart.json")).unwrap();
        let back = Fixture::from_json(&text).unwrap();
        assert_eq!(back.bars, chart.bars);
        std::fs::remove_file(rec.join("chart.json")).unwrap();
        live.close().unwrap();
        drop(live);
        assert!(!rec.join("chart.json").exists());
    }

    #[test]
    fn no_data_empties_the_plot_and_stop_freezes_the_series() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0), bar(600, 10.25)],
                rejected: 0,
            },
            &mut chart,
            &mut nav,
        );
        let a = live.apply(LiveEvent::Status(Status::NoData), &mut chart, &mut nav);
        assert!(a.data && a.title);
        assert!(chart.bars.is_empty());
        assert_eq!(live.series().len(), 2, "die Reihe bleibt für chart.json");
        live.stop();
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(900, 10.0),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(live.series().len(), 2);
    }

    #[test]
    fn a_failed_save_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        // Ein Ordner, wo die Datei hin soll: Schreiben scheitert.
        let rec = dir.path().join("lauf");
        std::fs::create_dir_all(rec.join("chart.json")).unwrap();
        let mut live = Live::new("TEST", BarSize::M5, Some(rec));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert!(live.close().is_err());
    }

    #[test]
    fn closing_keeps_the_state_of_the_window() {
        // Codex S5 R3: „keine Daten“ beim Schließen steht in schluss.txt.
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("lauf");
        std::fs::create_dir_all(&rec).unwrap();
        let mut live = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Status(Status::NoData), &mut chart, &mut nav);
        live.stop();
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        live.close().unwrap();
        let closing =
            Closing::parse(&std::fs::read_to_string(rec.join(CLOSING_FILE)).unwrap()).unwrap();
        assert_eq!(closing.status, "keine Daten");
        assert!(rec.join("chart.json").exists());
    }
}
