//! Ältere Kerzen (Funktion „Schneller“): Nähert sich die Ansicht eines
//! Fensters dem Anfang seiner Reihe ([`kw_core::Navigator::near_start`]),
//! lädt dieser Thread die Kerzen davor nach.
//!
//! - Ein Thread für alle Fenster ([`Backfill`]), mit eigener Sitzung an der
//!   gemeinsamen Verbindung. Er beginnt nie selbst einen Versuch
//!   ([`Hub::current`]); ohne Verbindung scheitert die Anfrage, und das
//!   Fenster fragt später wieder.
//! - Je Anfrage eine Abfrage der Historie, die am bisherigen Anfang endet,
//!   über dieselbe Länge wie die volle eines Charts ([`default_duration`]),
//!   nach einem Zeitablauf kürzer ([`Session::history_or_shorter`]); IB
//!   nur lesend. Je Fenster gilt nur die letzte Anfrage.
//! - Das Ergebnis geht an das Fenster ([`OlderBars`]) und in den Cache der
//!   Reihe, wenn diese noch in derselben Epoche ist und nicht später
//!   beginnt ([`Hub::extend_older`]): Beim nächsten Öffnen sind die älteren
//!   Kerzen sofort da.
//! - Liefert die TWS vor dem Anfang nichts mehr, ist der Anfang der Reihe
//!   erreicht ([`OlderOutcome::End`]).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kw_core::{Bar, BarSize, Instrument};

use crate::cache::SeriesKey;
use crate::classify::ErrorClass;
use crate::hub::Hub;
use crate::ib::{HistoryRequest, Session, default_duration};

/// Höchstens so lange auf die Sitzung an der laufenden Verbindung warten.
pub const CONNECT_LIMIT: Duration = Duration::from_secs(5);

/// Anfrage eines Fensters.
#[derive(Debug, Clone, PartialEq)]
pub struct OlderRequest {
    /// Fenster ([`crate::worker`] kennt es nicht; die App ordnet zu).
    pub chart: u64,
    /// Wechsel des Fensters, für den die Anfrage gilt.
    pub generation: u64,
    pub instrument: Instrument,
    pub bar_size: BarSize,
    /// `true`: nur reguläre Handelszeit, `false`: volle Handelszeit (Futures / ETH).
    pub use_rth: bool,
    /// Zeit der ersten Kerze im Fenster; geladen wird davor.
    pub before: i64,
    /// Epoche der Reihe im Fenster ([`Hub::epoch`]).
    pub epoch: u64,
}

/// Was die Abfrage ergab.
#[derive(Debug, Clone, PartialEq)]
pub enum OlderOutcome {
    /// Kerzen vor `before`, aufsteigend.
    Bars(Vec<Bar>),
    /// Vor `before` gibt es keine Kerzen mehr.
    End,
    Failed(String),
}

/// Antwort an ein Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct OlderBars {
    pub chart: u64,
    pub generation: u64,
    pub before: i64,
    pub outcome: OlderOutcome,
    /// Von der Anfrage bis zur Antwort.
    pub took: Duration,
}

enum Command {
    Older(Box<OlderRequest>),
    Close,
}

/// Der Thread der älteren Kerzen.
pub struct Backfill {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Backfill {
    /// `emit` bekommt jede Antwort; gibt es `false` zurück, endet der Thread.
    pub fn start(
        hub: Arc<Hub>,
        emit: impl FnMut(OlderBars) -> bool + Send + 'static,
    ) -> std::io::Result<Backfill> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-aeltere".into())
            .spawn(move || run(hub, rx, emit))?;
        Ok(Backfill {
            commands,
            thread: Some(thread),
        })
    }

    pub fn request(&self, request: OlderRequest) {
        let _ = self.commands.send(Command::Older(Box::new(request)));
    }

    /// Beendet den Thread, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for Backfill {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Nimmt `request` in die Schlange; eine ältere Anfrage desselben Fensters
/// fällt weg.
fn enqueue(queue: &mut VecDeque<OlderRequest>, request: OlderRequest) {
    queue.retain(|q| q.chart != request.chart);
    queue.push_back(request);
}

/// Sitzung an der laufenden Verbindung, höchstens [`CONNECT_LIMIT`]
/// abgewartet.
fn session<'a>(hub: &Hub, conn: &'a mut Option<Session>) -> Result<&'a mut Session, String> {
    if conn.as_ref().is_some_and(|s| !s.is_connected()) {
        *conn = None;
    }
    if conn.is_none() {
        let link = hub.current().ok_or("keine Verbindung")?;
        let until = Instant::now() + CONNECT_LIMIT;
        loop {
            match hub.poll(link, Duration::from_millis(200)) {
                Some(Ok(joined)) => {
                    *conn = Some(joined.session);
                    break;
                }
                Some(Err(f)) => return Err(f.message),
                None if Instant::now() >= until => return Err("Verbindung nicht bereit".into()),
                None => {}
            }
        }
    }
    conn.as_mut().ok_or_else(|| "keine Verbindung".into())
}

fn fetch(hub: &Hub, session: &mut Session, r: &OlderRequest) -> OlderOutcome {
    let key = SeriesKey {
        con_id: r.instrument.con_id,
        bar_size: r.bar_size,
        use_rth: r.use_rth,
    };
    let Ok(end) = time::OffsetDateTime::from_unix_timestamp(r.before) else {
        return OlderOutcome::Failed(format!("Zeit {} außerhalb des Bereichs", r.before));
    };
    let request = HistoryRequest {
        instrument: r.instrument.clone(),
        bar_size: r.bar_size,
        use_rth: key.use_rth,
        duration: default_duration(r.bar_size),
        end: Some(end),
    };
    match session.history_or_shorter(&request) {
        Ok(h) => {
            let bars: Vec<Bar> = h
                .series
                .bars()
                .iter()
                .copied()
                .filter(|b| b.time < r.before)
                .collect();
            if bars.is_empty() {
                return OlderOutcome::End;
            }
            hub.extend_older(&key, r.epoch, r.before, &bars);
            OlderOutcome::Bars(bars)
        }
        Err(e) if e.class() == Some(ErrorClass::NoData) => OlderOutcome::End,
        Err(e) => OlderOutcome::Failed(e.to_string()),
    }
}

fn run(hub: Arc<Hub>, rx: Receiver<Command>, mut emit: impl FnMut(OlderBars) -> bool) {
    let mut queue: VecDeque<OlderRequest> = VecDeque::new();
    let mut conn: Option<Session> = None;
    'run: loop {
        // Ohne Anfrage blockierend warten, sonst nur abholen.
        if queue.is_empty() {
            match rx.recv() {
                Ok(Command::Close) | Err(_) => break,
                Ok(Command::Older(r)) => enqueue(&mut queue, *r),
            }
        }
        while let Ok(c) = rx.try_recv() {
            match c {
                Command::Close => break 'run,
                Command::Older(r) => enqueue(&mut queue, *r),
            }
        }
        let Some(r) = queue.pop_front() else {
            continue;
        };
        let started = Instant::now();
        let outcome = match session(&hub, &mut conn) {
            Ok(s) => fetch(&hub, s, &r),
            Err(e) => OlderOutcome::Failed(e),
        };
        match &outcome {
            OlderOutcome::Bars(b) => log::info!(
                "Ältere Kerzen für Chart {}: {} vor {} in {} ms",
                r.chart,
                b.len(),
                r.before,
                started.elapsed().as_millis()
            ),
            OlderOutcome::End => log::info!("Chart {}: Anfang der Reihe erreicht", r.chart),
            OlderOutcome::Failed(e) => log::info!("Ältere Kerzen für Chart {}: {e}", r.chart),
        }
        let answer = OlderBars {
            chart: r.chart,
            generation: r.generation,
            before: r.before,
            outcome,
            took: started.elapsed(),
        };
        if !emit(answer) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ib::Endpoint;
    use kw_core::InstrumentKind;

    fn request(chart: u64, before: i64) -> OlderRequest {
        OlderRequest {
            chart,
            generation: 1,
            instrument: Instrument {
                con_id: 1,
                kind: InstrumentKind::Stock,
                symbol: "AAA".into(),
                local_symbol: "AAA".into(),
                exchange: "SMART".into(),
                primary_exchange: Some("ARCA".into()),
                trading_class: "AAA".into(),
                currency: "USD".into(),
                multiplier: None,
                min_tick: 0.01,
                time_zone: "US/Eastern".into(),
                contract_month: None,
                last_trade_date: None,
                liquid_hours: None,
                trading_hours: None,
            },
            bar_size: BarSize::H1,
            use_rth: true,
            before,
            epoch: 0,
        }
    }

    #[test]
    fn only_the_last_request_of_a_chart_waits() {
        let mut q = VecDeque::new();
        enqueue(&mut q, request(1, 100));
        enqueue(&mut q, request(2, 50));
        enqueue(&mut q, request(1, 80));
        let order: Vec<(u64, i64)> = q.iter().map(|r| (r.chart, r.before)).collect();
        assert_eq!(order, vec![(2, 50), (1, 80)]);
    }

    #[test]
    fn without_a_connection_the_request_fails_at_once() {
        // Niemand verbindet: Der Thread beginnt keinen Versuch.
        let hub = Arc::new(Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        }));
        let (tx, rx) = mpsc::channel();
        let mut b = Backfill::start(hub.clone(), move |a| tx.send(a).is_ok()).unwrap();
        b.request(request(7, 1_800_000_000));
        let answer = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(answer.chart, 7);
        assert!(
            matches!(answer.outcome, OlderOutcome::Failed(_)),
            "{answer:?}"
        );
        assert!(hub.current().is_none());
        b.close();
    }
}
