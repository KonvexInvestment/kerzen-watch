//! Ältere Kerzen beim Scrollen und für die automatische Historie der
//! Tages- und Wochencharts. Der Chart fordert immer nur den nächsten Block an.
//!
//! - Ein Thread für alle Fenster ([`Backfill`]), mit eigener Sitzung an der
//!   gemeinsamen Verbindung. Er beginnt nie selbst einen Versuch
//!   ([`Hub::current`]); ohne Verbindung scheitert die Anfrage, und das
//!   Fenster fragt später wieder.
//! - Je Anfrage höchstens eine Abfrage der Historie, die am bisherigen Anfang endet,
//!   über dieselbe Länge wie die volle eines Charts ([`default_duration`]),
//!   nach einem Zeitablauf kürzer ([`Session::history_or_shorter`]); IB
//!   nur lesend. Je Fenster gilt nur die letzte Anfrage.
//! - Das Ergebnis geht an das Fenster ([`OlderBars`]) und in den Cache der
//!   Reihe, wenn diese noch in derselben Epoche ist und nicht später
//!   beginnt ([`Hub::extend_older`]): Beim nächsten Öffnen sind die älteren
//!   Kerzen sofort da.
//! - Liefert die TWS vor dem Anfang nichts mehr, ist der Anfang der Reihe
//!   erreicht ([`OlderOutcome::End`]).
//! - Die Reihe bestimmt der Worker ([`crate::worker::LiveEvent::Series`]);
//!   das Fenster gibt sie mit ([`OlderRequest::series`]), und der Thread
//!   folgt ihr, ohne selbst neu zu entscheiden. Passt sie nicht zur Anfrage
//!   oder fehlt bei einer fortlaufenden die Kette, scheitert das Nachladen,
//!   statt die Preisbasis mitten in der Reihe zu wechseln.
//! - Fortlaufende Futures: Nachladen über Kontraktgrenzen
//!   ([`crate::continuous::load_older`]), zurückgerechnet und in die
//!   fortlaufende Reihe; die Rolls der Reihe gehen vollständig mit
//!   ([`OlderBars::rolls`]), auch am Ende der Historie. Alle Abfragen laufen
//!   über die Spur der Historie der Bremse.
//! - Die Antwort trägt die Epoche der Anfrage ([`OlderBars::epoch`]). Wird
//!   die Reihe währenddessen verworfen (etwa eine geänderte Kette), scheitert
//!   das Nachladen, und das Fenster nimmt Kerzen nur in derselben Epoche an;
//!   sonst kämen Kerzen auf neuer Grundlage vor eine alte (Codex R3).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kw_core::continuous::RollMark;
use kw_core::{Bar, BarSize, Instrument};

use crate::cache::SeriesKey;
use crate::classify::ErrorClass;
use crate::continuous::{self, HubOffsets, Older};
use crate::hub::Hub;
use crate::ib::{History, HistoryRequest, IbError, Session, default_duration};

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
    /// Reihe des Fensters, wie der Worker sie gemeldet hat
    /// ([`crate::worker::LiveEvent::Series`]). Fortlaufend
    /// ([`SeriesKey::continuous`]): `instrument` ist der aktuelle Kontrakt,
    /// geladen wird über die Rolls zurück. `None`: die rohe Reihe aus
    /// `instrument`, `bar_size` und `use_rth`.
    pub series: Option<SeriesKey>,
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
    /// Kontrakt der Anfrage: Nach dem Verfall wechselt er ohne neue
    /// `generation`.
    pub con_id: i64,
    pub before: i64,
    pub outcome: OlderOutcome,
    /// Fortlaufend: bei [`OlderOutcome::Bars`] alle bekannten Rolls nach
    /// der ersten neuen Kerze bis zum aktuellen Kontrakt, älteste zuerst,
    /// auch neu gemessene späterer Rolls; bei [`OlderOutcome::End`] alle
    /// bekannten, endet die Historie an einem Roll ohne gemeinsame Kerze
    /// mit dessen Marke ohne Vergleich (Codex R3). Sie ersetzen die Liste
    /// aus [`crate::worker::LiveEvent::Rolls`] und früheren Antworten (Codex
    /// R2). Sonst leer.
    pub rolls: Vec<RollMark>,
    /// Epoche der Reihe, für die geladen wurde ([`OlderRequest::epoch`]).
    pub epoch: u64,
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

/// Höchstens so lange wartet das Nachladen auf einen anderen Thread, der
/// die Kette gerade fragt.
pub const CHAIN_WAIT: Duration = Duration::from_secs(10);

/// Reihe, in die eine Anfrage lädt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Plain(SeriesKey),
    Continuous(SeriesKey),
}

/// Reihe der Anfrage: die gemeldete, wenn sie zu Kontrakt und Kerzengröße
/// passt; ohne Meldung die rohe.
fn route(r: &OlderRequest) -> Result<Route, String> {
    match r.series {
        None => Ok(Route::Plain(SeriesKey::new(
            &r.instrument,
            r.bar_size,
            r.use_rth,
        ))),
        Some(key)
            if key.con_id != r.instrument.con_id
                || key.bar_size != r.bar_size
                || (key.hours == crate::cache::SeriesHours::Early) != r.instrument.is_early() =>
        {
            Err(format!("Reihe {key} passt nicht zur Anfrage"))
        }
        Some(key) if key.continuous => Ok(Route::Continuous(key)),
        Some(key) => Ok(Route::Plain(key)),
    }
}

/// Fortlaufend: über die Kette ([`continuous::load_older`]); die Versätze
/// merkt sich der Hub. Kerzen gehen in die fortlaufende Reihe `key`. Ohne
/// Kette scheitert die Anfrage; roh geladen wird nie.
fn fetch_continuous(
    hub: &Hub,
    session: &mut Session,
    r: &OlderRequest,
    key: &SeriesKey,
) -> (OlderOutcome, Vec<RollMark>) {
    let failed = |e: String| (OlderOutcome::Failed(e), Vec::new());
    let Some(root) = continuous::root_of(&r.instrument) else {
        return failed("keine Futures-Wurzel für die fortlaufende Reihe".into());
    };
    let until = Instant::now() + CHAIN_WAIT;
    let mut wait = |d: Duration| {
        if Instant::now() + d > until {
            return false;
        }
        thread::sleep(d);
        true
    };
    let chain = match continuous::chain_for(hub, session, root, r.instrument.con_id, &mut wait) {
        Ok(c) => c,
        Err(e) => return failed(e.to_string()),
    };
    let Some(front) = chain.position(r.instrument.con_id) else {
        return failed("Kontrakt fehlt in der Kette".into());
    };
    let mut offsets = HubOffsets { hub, root };
    let mut fetch = continuous::session_fetch(session, r.bar_size);
    let older = continuous::load_older(
        &chain,
        front,
        r.bar_size,
        r.before,
        &mut offsets,
        &mut fetch,
    );
    deliver(hub, r, key, older)
}

/// Ergebnis des fortlaufenden Nachladens für Cache und Fenster. Ist die
/// Reihe inzwischen verworfen (eine andere Kette, ein Vorgänger kam dazu),
/// scheitert es: Die Kerzen sind gegen die neue Kette gerechnet, das
/// Fenster zeigt noch die alte (Codex R3).
fn deliver(
    hub: &Hub,
    r: &OlderRequest,
    key: &SeriesKey,
    older: Older,
) -> (OlderOutcome, Vec<RollMark>) {
    let failed = |e: String| (OlderOutcome::Failed(e), Vec::new());
    if !matches!(older, Older::Failed(_)) && hub.epoch(key) != r.epoch {
        return failed(format!("Reihe {key} inzwischen verworfen"));
    }
    match older {
        Older::Bars { bars, marks } => {
            hub.extend_older(key, r.epoch, r.before, &bars);
            (OlderOutcome::Bars(bars), marks)
        }
        Older::End { marks } => (OlderOutcome::End, marks),
        Older::Failed(e) => failed(e),
    }
}

/// Bereits erreichte Anfänge der Tages- und Wochenreihen. Beim erneuten
/// Öffnen oder in einer zweiten Zelle braucht die TWS dieselbe leere
/// Anfrage nicht sofort noch einmal zu beantworten.
#[derive(Default)]
struct HistoryStarts(VecDeque<(SeriesKey, u64, i64, Instant)>);

impl HistoryStarts {
    fn page(
        &mut self,
        hub: &Hub,
        r: &OlderRequest,
        key: SeriesKey,
        query: impl FnOnce(&HistoryRequest) -> Result<History, IbError>,
    ) -> OlderOutcome {
        let stale = || OlderOutcome::Failed(format!("Reihe {key} inzwischen verworfen"));
        if hub.epoch(&key) != r.epoch {
            return stale();
        }
        if key.bar_size.is_dated() {
            // Ein anderer Chart kann inzwischen bereits nachgeladen haben.
            // Nur zusammenhängend bis zur exakten Anschlusskerze übernehmen.
            if let Some((cached, epoch)) = hub.cached_series(&key)
                && epoch == r.epoch
                && let Ok(i) = cached.bars().binary_search_by_key(&r.before, |b| b.time)
                && i > 0
            {
                return OlderOutcome::Bars(cached.bars()[..i].to_vec());
            }
            if self.0.iter().any(|&(k, epoch, first, at)| {
                k == key
                    && epoch == r.epoch
                    && first == r.before
                    && at.elapsed() < Duration::from_secs(3600)
            }) {
                return OlderOutcome::End;
            }
        }
        let outcome = fetch(r, key, query);
        if hub.epoch(&key) != r.epoch {
            return stale();
        }
        match &outcome {
            OlderOutcome::Bars(bars) => {
                hub.extend_older(&key, r.epoch, r.before, bars);
            }
            OlderOutcome::End if key.bar_size.is_dated() => {
                self.0.push_back((key, r.epoch, r.before, Instant::now()));
                if self.0.len() > 128 {
                    self.0.pop_front();
                }
            }
            _ => {}
        }
        outcome
    }
}

fn fetch(
    r: &OlderRequest,
    key: SeriesKey,
    query: impl FnOnce(&HistoryRequest) -> Result<History, IbError>,
) -> OlderOutcome {
    let Ok(end) = time::OffsetDateTime::from_unix_timestamp(r.before) else {
        return OlderOutcome::Failed(format!("Zeit {} außerhalb des Bereichs", r.before));
    };
    let request = HistoryRequest {
        instrument: r.instrument.clone(),
        bar_size: r.bar_size,
        use_rth: key.use_rth(),
        duration: default_duration(r.bar_size),
        end: Some(end),
    };
    match query(&request) {
        Ok(h) => {
            let bars: Vec<Bar> = h
                .series
                .bars()
                .iter()
                .copied()
                .filter(|b| b.time < r.before)
                .collect();
            if bars.is_empty() {
                if h.rejected > 0 {
                    return OlderOutcome::Failed(format!("{} ungültige Kerzen", h.rejected));
                }
                return OlderOutcome::End;
            }
            OlderOutcome::Bars(bars)
        }
        Err(e) if e.class() == Some(ErrorClass::NoData) => OlderOutcome::End,
        Err(e) => OlderOutcome::Failed(e.to_string()),
    }
}

fn run(hub: Arc<Hub>, rx: Receiver<Command>, mut emit: impl FnMut(OlderBars) -> bool) {
    let mut queue: VecDeque<OlderRequest> = VecDeque::new();
    let mut conn: Option<Session> = None;
    let mut starts = HistoryStarts::default();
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
        let (outcome, rolls) = match (route(&r), session(&hub, &mut conn)) {
            (Err(e), _) | (_, Err(e)) => (OlderOutcome::Failed(e), Vec::new()),
            (Ok(Route::Continuous(key)), Ok(s)) => fetch_continuous(&hub, s, &r, &key),
            (Ok(Route::Plain(key)), Ok(s)) => (
                starts.page(&hub, &r, key, |request| s.history_or_shorter(request)),
                Vec::new(),
            ),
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
        if !rolls.is_empty() {
            log::info!("Chart {}: {} Rolls in der Reihe", r.chart, rolls.len());
        }
        let answer = OlderBars {
            chart: r.chart,
            generation: r.generation,
            con_id: r.instrument.con_id,
            before: r.before,
            outcome,
            rolls,
            epoch: r.epoch,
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
            series: None,
        }
    }

    #[test]
    fn requests_load_into_the_series_the_worker_reported() {
        let plain = |r: &OlderRequest| SeriesKey::new(&r.instrument, r.bar_size, r.use_rth);
        let r = request(1, 100);
        assert_eq!(route(&r), Ok(Route::Plain(plain(&r))));
        let fort = SeriesKey {
            continuous: true,
            hours: crate::cache::SeriesHours::Full,
            ..plain(&r)
        };
        let with = |series| OlderRequest {
            series: Some(series),
            ..request(1, 100)
        };
        assert_eq!(route(&with(fort)), Ok(Route::Continuous(fort)));
        // Der Worker zeigt den rohen Kontrakt: roh, auch wenn die Kette
        // inzwischen da wäre.
        let raw = SeriesKey {
            hours: crate::cache::SeriesHours::Full,
            ..plain(&r)
        };
        assert_eq!(route(&with(raw)), Ok(Route::Plain(raw)));
        // Eine Reihe eines anderen Kontrakts oder einer anderen Größe:
        // scheitern statt mischen.
        assert!(route(&with(SeriesKey { con_id: 2, ..fort })).is_err());
        assert!(
            route(&with(SeriesKey {
                bar_size: BarSize::D1,
                ..fort
            }))
            .is_err()
        );
    }

    #[test]
    fn dated_charts_share_pages_and_only_remember_real_history_ends() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        })
        .with_cache(dir.path().into());
        let mut starts = HistoryStarts::default();
        let mut r = OlderRequest {
            bar_size: BarSize::D1,
            ..request(1, 300)
        };
        let key = Hub::series_key(&r.instrument, r.bar_size);
        let bar = |time| Bar {
            time,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        };
        let history = |bars, rejected| {
            Ok(History {
                series: kw_core::Series::new(key.bar_size, bars).unwrap(),
                span: kw_core::Span { from: 0, to: 300 },
                rejected,
            })
        };
        hub.store_series(
            &key,
            kw_core::CachedSeries::new(key.bar_size, vec![bar(300)], 0).unwrap(),
        );
        let page = starts.page(&hub, &r, key, |q| {
            assert_eq!(q.end.unwrap().unix_timestamp(), 300);
            assert_eq!(q.duration.to_string(), "5 Y");
            history(vec![bar(100), bar(200), bar(300)], 0)
        });
        assert_eq!(page, OlderOutcome::Bars(vec![bar(100), bar(200)]));
        r.chart = 2;
        assert_eq!(starts.page(&hub, &r, key, |_| panic!("doppelt")), page);
        r.before = 100;
        let invalid = starts.page(&hub, &r, key, |_| history(vec![], 3));
        assert!(matches!(invalid, OlderOutcome::Failed(_)));
        let timeout = starts.page(&hub, &r, key, |_| Err(IbError::Timeout("Historie")));
        assert!(matches!(timeout, OlderOutcome::Failed(_)));
        let end = starts.page(&hub, &r, key, |_| {
            Err(IbError::Tws {
                code: 162,
                class: ErrorClass::NoData,
                message: "no data".into(),
            })
        });
        assert_eq!(end, OlderOutcome::End);
        assert_eq!(starts.page(&hub, &r, key, |_| panic!("doppelt")), end);
        r.epoch = hub.invalidate(0, &key, r.epoch);
        assert_eq!(
            starts.page(&hub, &r, key, |_| history(vec![bar(50)], 0)),
            OlderOutcome::Bars(vec![bar(50)]),
            "neue Epoche prüft den Anfang neu"
        );
    }

    #[test]
    fn older_bars_of_a_discarded_series_are_neither_stored_nor_delivered() {
        // Codex R3: Ein anderer Chart fügt einen Vorgänger ein, während
        // dieser nachlädt. Die Kerzen gehen weder in den Cache noch ans
        // Fenster.
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        })
        .with_cache(dir.path().to_path_buf());
        let chain = crate::continuous::tests::es_chain();
        hub.store_chain(chain.clone());
        let front = chain.links()[4].instrument.clone();
        let key = Hub::continuous_key(&front, BarSize::H1);
        let bar = |time| Bar {
            time,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        };
        let cut = chain.bar_cut(15, BarSize::H1).unwrap();
        hub.store_series(
            &key,
            kw_core::CachedSeries::new(BarSize::H1, vec![bar(cut)], 0).unwrap(),
        );
        let r = OlderRequest {
            instrument: front,
            use_rth: false,
            series: Some(key),
            epoch: hub.epoch(&key),
            ..request(1, cut)
        };
        let older = || Older::Bars {
            bars: vec![bar(cut - 3600)],
            marks: Vec::new(),
        };
        let stale = hub.invalidate(0, &key, r.epoch);
        assert_eq!(stale, r.epoch + 1);
        let (outcome, _) = deliver(&hub, &r, &key, older());
        assert!(matches!(outcome, OlderOutcome::Failed(_)), "{outcome:?}");
        assert!(matches!(
            deliver(&hub, &r, &key, Older::End { marks: Vec::new() }).0,
            OlderOutcome::Failed(_)
        ));
        assert_eq!(hub.cached_series(&key), None);
        // In der Epoche der Anfrage gehen sie in den Cache.
        hub.store_series(
            &key,
            kw_core::CachedSeries::new(BarSize::H1, vec![bar(cut)], 0).unwrap(),
        );
        let current = OlderRequest { epoch: stale, ..r };
        let (outcome, _) = deliver(&hub, &current, &key, older());
        assert_eq!(outcome, OlderOutcome::Bars(vec![bar(cut - 3600)]));
        assert_eq!(hub.cached_series(&key).unwrap().0.bars().len(), 2);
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
