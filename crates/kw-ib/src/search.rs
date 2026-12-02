//! Tickersuche (Paket „Ticker und Watchlist“): neue Ticker über die Suche
//! von IB finden (`reqMatchingSymbols`, nur lesend,
//! [`Session::matching_symbols`]).
//!
//! - Ein eigener Thread ([`SearchWorker`]) für alle Fenster. Er hängt sich
//!   wie die Kurse ([`crate::quotes`]) an die gemeinsame Verbindung, beginnt
//!   aber nie selbst einen Versuch ([`Hub::current`]); erst wenn eine
//!   Eingabe wartet.
//! - Entprellt: Gesucht wird, wenn [`DEBOUNCE`] lang keine neue Eingabe kam.
//!   Nur die jüngste Eingabe zählt. Die Antwort auf eine ältere, die während
//!   der Abfrage überholt wurde, geht nicht an die Fenster.
//! - Bremse: Spur der Kontraktsuche, dazu höchstens eine Suche je Sekunde
//!   ([`crate::throttle::SEARCH_GAP`], verlangt von IB). Hält die Bremse
//!   zurück, wartet die Eingabe; eine neuere ersetzt sie. Die Suche wartet
//!   nicht auf Ruhe der Bremse wie Vorladen und Watchlist: Der Nutzer wartet
//!   auf sie wie auf einen Chart. Die Abfrage läuft im Thread selbst; eine
//!   hängende endet mit der Frist für Einmalabfragen der Verbindung
//!   ([`crate::ib::HEARTBEAT_DEADLINE`]).
//! - Ohne Verbindung kommt sofort [`SearchFailure::Offline`], statt zu
//!   warten. Die Eingabe bleibt und wird gesucht, sobald ein Chart verbunden
//!   ist; dann folgt ihr Ergebnis.
//! - Eine leere Eingabe ergibt sofort eine leere Liste, ohne Abfrage.
//! - Zustand und Entprellen stehen in [`Searcher`], ohne Verbindung und mit
//!   eingesetzter Uhr testbar; die Schleife bleibt dünn.
//! - Ins Log gehen nur Anzahlen, nicht der Suchtext.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::hub::Hub;
use crate::ib::{IbError, Session, SymbolMatch, search_key};
use crate::quotes::RECONNECT;

/// So lange muss die Eingabe ruhen, bevor gesucht wird.
pub const DEBOUNCE: Duration = Duration::from_millis(250);
/// Takt des Threads ohne Befehle.
const TICK: Duration = Duration::from_millis(50);

/// Warum eine Suche keine Treffer liefert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchFailure {
    /// Keine Verbindung zur TWS. Die Eingabe bleibt und wird gesucht, sobald
    /// ein Chart verbunden ist.
    Offline,
    /// Fehler der TWS oder von `ibapi`, als kurzer Text fürs Fenster.
    Failed(String),
}

impl std::fmt::Display for SearchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchFailure::Offline => f.write_str("keine Verbindung zur TWS"),
            SearchFailure::Failed(text) => f.write_str(text),
        }
    }
}

/// Ergebnis einer Suche für die Fenster: die Eingabe (ohne Leerraum am Rand)
/// und ihre Treffer in der Reihenfolge von IB oder warum es keine gibt.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    pub query: String,
    pub matches: Result<Vec<SymbolMatch>, SearchFailure>,
}

/// Zustand der Suche: jüngste Eingabe, Entprellen, Meldung ohne Verbindung.
/// Die Uhr setzt der Aufrufer ein.
#[derive(Debug, Default)]
pub struct Searcher {
    /// Jüngste Eingabe ohne Leerraum am Rand, auch leer.
    latest: String,
    /// Die jüngste Eingabe wartet auf ihre Suche, ab dann fällig.
    due: Option<Instant>,
    /// „Keine Verbindung“ ging für die wartende Eingabe schon hinaus.
    told_offline: bool,
    /// Die Suche nach der jüngsten Eingabe ist gescheitert (etwa Frist bei
    /// einer Störung der TWS); nach der Meldung „wieder verbunden“ läuft
    /// sie einmal neu (Codex Paket 2 R1).
    failed: bool,
}

impl Searcher {
    /// Neue Eingabe. Eine leere gibt sofort eine leere Liste zurück; jede
    /// andere wird nach [`DEBOUNCE`] fällig und ersetzt die vorige. Dieselbe
    /// Eingabe, die schon wartet, ändert nichts.
    pub fn input(&mut self, text: &str, now: Instant) -> Option<SearchResult> {
        let query = text.trim();
        if query == self.latest && self.due.is_some() {
            return None;
        }
        self.latest = query.to_owned();
        self.told_offline = false;
        self.failed = false;
        if query.is_empty() {
            self.due = None;
            return Some(SearchResult {
                query: String::new(),
                matches: Ok(Vec::new()),
            });
        }
        self.due = Some(now + DEBOUNCE);
        None
    }

    /// `true`, solange eine Eingabe auf ihre Suche wartet, auch beim
    /// Entprellen.
    pub fn waiting(&self) -> bool {
        self.due.is_some()
    }

    /// Die Eingabe, deren Entprellen um ist.
    pub fn due(&self, now: Instant) -> Option<&str> {
        self.due
            .is_some_and(|t| now >= t)
            .then_some(self.latest.as_str())
    }

    /// Ohne Verbindung: [`SearchFailure::Offline`] für die fällige Eingabe,
    /// einmal je Eingabe. Sie wartet weiter.
    pub fn offline(&mut self, now: Instant) -> Option<SearchResult> {
        if self.told_offline || self.due(now).is_none() {
            return None;
        }
        self.told_offline = true;
        Some(SearchResult {
            query: self.latest.clone(),
            matches: Err(SearchFailure::Offline),
        })
    }

    /// Die fällige Eingabe geht an IB; sie wartet nicht mehr.
    pub fn take(&mut self, now: Instant) -> Option<String> {
        let query = self.due(now)?.to_owned();
        self.due = None;
        Some(query)
    }

    /// Antwort von IB auf `query`, nachdem die Eingaben während der Abfrage
    /// übernommen sind. `None`, wenn eine andere Eingabe sie überholt hat.
    /// Ist die Verbindung weg, wartet die Eingabe auf die nächste und die
    /// Fenster erfahren [`SearchFailure::Offline`].
    pub fn answer(
        &mut self,
        query: String,
        result: Result<Vec<SymbolMatch>, IbError>,
        now: Instant,
    ) -> Option<SearchResult> {
        if query != self.latest {
            return None;
        }
        // Dieselbe Eingabe kam während der Abfrage noch einmal: beantwortet.
        self.due = None;
        let matches = match result {
            Ok(found) => Ok(found),
            Err(IbError::ConnectionLost(_)) => {
                self.due = Some(now);
                self.told_offline = true;
                Err(SearchFailure::Offline)
            }
            Err(e) => {
                self.failed = true;
                Err(SearchFailure::Failed(e.to_string()))
            }
        };
        Some(SearchResult { query, matches })
    }

    /// Die TWS meldet die Verbindung zu IB wieder (1101, 1102): eine
    /// gescheiterte Suche nach der jüngsten Eingabe läuft einmal neu.
    pub fn restored(&mut self, now: Instant) {
        if self.failed && !self.latest.is_empty() {
            self.failed = false;
            self.due = Some(now);
        }
    }
}

enum Command {
    Search(String),
    Close,
}

/// Der Thread der Tickersuche.
pub struct SearchWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl SearchWorker {
    /// Startet den Thread an der gemeinsamen Verbindung. `emit` bekommt
    /// jedes Ergebnis; gibt es `false` zurück (Programm endet), endet der
    /// Thread.
    pub fn start(
        hub: Arc<Hub>,
        emit: impl FnMut(SearchResult) -> bool + Send + 'static,
    ) -> std::io::Result<SearchWorker> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-tickersuche".into())
            .spawn(move || run(hub, rx, emit))?;
        Ok(SearchWorker {
            commands,
            thread: Some(thread),
        })
    }

    /// Neue Eingabe des Suchfelds; nur die jüngste zählt.
    pub fn search(&self, text: &str) {
        let _ = self.commands.send(Command::Search(text.to_owned()));
    }

    /// Beendet den Thread, ohne zu warten; eine laufende Suche endet mit
    /// ihrer Frist.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for SearchWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Übernimmt `first` und alle wartenden Befehle. `false`: Schließen, Kanal
/// zu oder Fenster weg.
fn take_commands(
    first: Option<Command>,
    rx: &Receiver<Command>,
    searcher: &mut Searcher,
    emit: &mut impl FnMut(SearchResult) -> bool,
) -> bool {
    let mut next = first;
    loop {
        let command = match next.take() {
            Some(c) => c,
            None => match rx.try_recv() {
                Ok(c) => c,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            },
        };
        match command {
            Command::Close => return false,
            Command::Search(text) => {
                if let Some(result) = searcher.input(&text, Instant::now())
                    && !emit(result)
                {
                    return false;
                }
            }
        }
    }
}

fn run(hub: Arc<Hub>, rx: Receiver<Command>, mut emit: impl FnMut(SearchResult) -> bool) {
    let mut searcher = Searcher::default();
    let mut conn: Option<Session> = None;
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    loop {
        let first = match rx.recv_timeout(TICK) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if !take_commands(first, &rx, &mut searcher, &mut emit) {
            break;
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Tickersuche: Verbindung weg");
            conn = None;
        }
        if conn.is_none() && searcher.waiting() {
            if joining.is_none() && now >= next_connect {
                match hub.current() {
                    Some(link) => joining = Some(link),
                    None => next_connect = now + RECONNECT,
                }
            }
            if let Some(link) = joining {
                match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Tickersuche: an Verbindung {}", joined.link);
                        conn = Some(joined.session);
                        joining = None;
                    }
                    Some(Err(f)) => {
                        log::info!("Tickersuche: keine Verbindung ({})", f.message);
                        joining = None;
                        next_connect = now + RECONNECT;
                    }
                }
            }
        }
        let Some(session) = conn.as_mut() else {
            if let Some(result) = searcher.offline(now)
                && !emit(result)
            {
                break;
            }
            continue;
        };
        // Meldungen gelten den Charts; hier nur leeren, damit sie sich nicht
        // stauen. Nach „wieder verbunden“ läuft eine gescheiterte Suche neu.
        if session
            .drain_notices()
            .iter()
            .any(|n| matches!(n.code, 1101 | 1102))
        {
            searcher.restored(now);
        }
        let Some(query) = searcher.due(now) else {
            continue;
        };
        if !session.wait_before(&search_key(query)).is_zero() {
            continue;
        }
        let Some(query) = searcher.take(now) else {
            continue;
        };
        let result = session.matching_symbols(&query);
        match &result {
            Ok(found) => log::info!("Tickersuche: {} Treffer", found.len()),
            Err(e) => log::warn!("Tickersuche: {e}"),
        }
        // Erst die Eingaben während der Abfrage: Nur die jüngste zählt.
        let go_on = take_commands(None, &rx, &mut searcher, &mut emit);
        if let Some(answer) = searcher.answer(query, result, Instant::now())
            && (!go_on || !emit(answer))
        {
            break;
        }
        if !go_on {
            break;
        }
    }
    log::info!("Tickersuche: Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ib::Endpoint;
    use std::sync::Mutex;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn hit(con_id: i64) -> SymbolMatch {
        SymbolMatch {
            con_id,
            symbol: "XYZ".into(),
            sec_type: "STK".into(),
            primary_exchange: "NASDAQ".into(),
            currency: "USD".into(),
            description: "XYZ INC".into(),
            derivative_sec_types: vec![],
        }
    }

    #[test]
    fn typing_waits_for_a_pause_and_only_the_latest_counts() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        assert!(s.input("A", t0).is_none());
        assert!(s.input(" AB ", t0 + ms(100)).is_none());
        assert!(s.waiting());
        assert_eq!(s.due(t0 + ms(300)), None, "noch keine 250 ms Ruhe");
        assert_eq!(s.take(t0 + ms(300)), None);
        assert_eq!(s.due(t0 + ms(350)), Some("AB"));
        // Dieselbe Eingabe noch einmal schiebt nichts hinaus.
        assert!(s.input("AB", t0 + ms(340)).is_none());
        assert_eq!(s.take(t0 + ms(350)).as_deref(), Some("AB"));
        assert!(!s.waiting());
        assert_eq!(s.take(t0 + ms(400)), None, "einmal gesendet");
    }

    #[test]
    fn a_failed_search_runs_again_once_the_tws_is_back() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        let q = s.take(t0 + ms(300)).unwrap();
        let failed = s.answer(q, Err(IbError::Timeout("Tickersuche")), t0 + ms(400));
        assert!(matches!(
            failed,
            Some(SearchResult {
                matches: Err(SearchFailure::Failed(_)),
                ..
            })
        ));
        assert!(!s.waiting());
        s.restored(t0 + ms(500));
        assert_eq!(s.take(t0 + ms(500)).as_deref(), Some("AB"), "einmal neu");
        s.restored(t0 + ms(600));
        assert!(!s.waiting(), "nicht noch einmal ohne neuen Fehler");
        // Nach Erfolg oder neuer Eingabe nichts.
        s.input("ABC", t0 + ms(700));
        let q = s.take(t0 + ms(1000)).unwrap();
        s.answer(q, Ok(vec![hit(1)]), t0 + ms(1100));
        s.restored(t0 + ms(1200));
        assert!(!s.waiting());
    }

    #[test]
    fn an_empty_input_clears_at_once_without_a_request() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        assert_eq!(
            s.input("   ", t0 + ms(10)),
            Some(SearchResult {
                query: String::new(),
                matches: Ok(vec![]),
            })
        );
        assert!(!s.waiting());
        assert_eq!(s.due(t0 + ms(1000)), None);
    }

    #[test]
    fn without_a_connection_the_answer_comes_at_once_and_the_input_stays() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        assert_eq!(s.offline(t0 + ms(100)), None, "erst nach dem Entprellen");
        assert_eq!(
            s.offline(t0 + ms(250)),
            Some(SearchResult {
                query: "AB".into(),
                matches: Err(SearchFailure::Offline),
            })
        );
        assert_eq!(s.offline(t0 + ms(500)), None, "einmal je Eingabe");
        // Kommt die Verbindung, wird gesucht.
        assert_eq!(s.take(t0 + ms(2000)).as_deref(), Some("AB"));
        // Eine neue Eingabe meldet wieder.
        s.input("ABC", t0 + ms(2100));
        assert!(s.offline(t0 + ms(2350)).is_some());
    }

    #[test]
    fn an_answer_overtaken_by_newer_input_is_dropped() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        let sent = s.take(t0 + ms(250)).unwrap();
        // Während der Abfrage tippt der Nutzer weiter.
        s.input("ABC", t0 + ms(300));
        assert_eq!(s.answer(sent, Ok(vec![hit(1)]), t0 + ms(400)), None);
        assert_eq!(s.take(t0 + ms(550)).as_deref(), Some("ABC"));
        let r = s
            .answer("ABC".into(), Ok(vec![hit(2)]), t0 + ms(700))
            .unwrap();
        assert_eq!(r.query, "ABC");
        assert_eq!(r.matches, Ok(vec![hit(2)]));
        // Geleert während der Abfrage: die Antwort fällt weg.
        s.input("X", t0 + ms(800));
        let sent = s.take(t0 + ms(1050)).unwrap();
        assert!(s.input("", t0 + ms(1100)).is_some());
        assert_eq!(s.answer(sent, Ok(vec![hit(3)]), t0 + ms(1200)), None);
    }

    #[test]
    fn the_same_input_again_during_the_request_is_answered_once() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        let sent = s.take(t0 + ms(250)).unwrap();
        s.input("ABC", t0 + ms(300));
        s.input("AB", t0 + ms(350));
        assert!(s.waiting());
        assert!(s.answer(sent, Ok(vec![]), t0 + ms(400)).is_some());
        assert!(!s.waiting(), "beantwortet, keine zweite Suche");
    }

    #[test]
    fn errors_become_short_texts_and_a_lost_connection_retries() {
        let t0 = Instant::now();
        let mut s = Searcher::default();
        s.input("AB", t0);
        let sent = s.take(t0 + ms(250)).unwrap();
        let tws = IbError::Tws {
            code: 321,
            message: "Error validating request".into(),
            class: crate::classify::ErrorClass::Other,
        };
        let r = s.answer(sent, Err(tws), t0 + ms(300)).unwrap();
        assert!(matches!(&r.matches, Err(SearchFailure::Failed(t)) if t.contains("321")));
        assert!(!s.waiting(), "kein neuer Versuch von selbst");
        // Verbindung weg: offline melden, beim nächsten Mal wieder suchen.
        s.input("CD", t0 + ms(400));
        let sent = s.take(t0 + ms(650)).unwrap();
        let r = s
            .answer(
                sent,
                Err(IbError::ConnectionLost("Tickersuche")),
                t0 + ms(700),
            )
            .unwrap();
        assert_eq!(r.matches, Err(SearchFailure::Offline));
        assert_eq!(s.offline(t0 + ms(700)), None, "schon gemeldet");
        assert_eq!(s.take(t0 + ms(700)).as_deref(), Some("CD"));
        assert_eq!(
            SearchFailure::Offline.to_string(),
            "keine Verbindung zur TWS"
        );
    }

    #[test]
    fn the_worker_answers_offline_without_starting_a_connection() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let hub = Arc::new(Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        }));
        let seen: Arc<Mutex<Vec<SearchResult>>> = Arc::default();
        let sink = seen.clone();
        let mut worker = SearchWorker::start(hub.clone(), move |r| {
            sink.lock().unwrap().push(r);
            true
        })
        .unwrap();
        worker.search("A");
        worker.search("AB");
        worker.search("");
        worker.search("ABC");
        let deadline = Instant::now() + Duration::from_secs(3);
        while seen.lock().unwrap().len() < 2 && Instant::now() < deadline {
            thread::sleep(ms(20));
        }
        let got = seen.lock().unwrap().clone();
        assert_eq!(
            got,
            [
                SearchResult {
                    query: String::new(),
                    matches: Ok(vec![]),
                },
                SearchResult {
                    query: "ABC".into(),
                    matches: Err(SearchFailure::Offline),
                },
            ]
        );
        assert_eq!(hub.current(), None, "kein eigener Verbindungsversuch");
        worker.close();
    }
}
