//! Adapter zu `ibapi` 6.3 (sync), nur lesend.
//!
//! Alle Aufrufe an die TWS laufen über [`Session`]: sie setzt die Bremse
//! ([`crate::throttle`]) und die Fristen aus dem Plan (S1.5) durch. Der
//! `ibapi`-Client ist privat, damit außerhalb dieses Moduls niemand eine
//! andere Methode aufrufen kann; der Quelltexttest `tests/read_only.rs`
//! prüft die erlaubten Aufrufe hier.

use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ibapi::Error;
use ibapi::accounts::{Position, PositionUpdate};
use ibapi::client::blocking::Client;
use ibapi::contracts::{
    Contract, ContractDescription, ContractDetails, ContractDetailsWithLastTrade, Currency,
    Exchange, Expiry, OptionRight, SecurityType, Symbol,
};
use ibapi::market_data::TradingHours;
use ibapi::market_data::historical::{
    Bar as IbBar, BarSize as IbBarSize, BarTimestamp, Duration as IbDuration, HistoricalDataFrame,
    Schedule, WhatToShow,
};
use ibapi::market_data::realtime::TickTypes;
use ibapi::notices::{DroppedFrame, Notice, NoticeEvent, NoticeStream};
use ibapi::subscriptions::{Gap, Subscription, SubscriptionItem};
use jiff::Timestamp;
use kw_core::{
    Bar, BarSize, Holding, HoldingKind, Instrument, InstrumentKind, MarketHours, OptionTerms,
    Right, Series, Session as KwSession, Span, TradingSchedule,
};

use crate::classify::{ErrorClass, classify};
use crate::lines::{Kind, Line, METER};
use crate::select::{
    Candidate, ContractQuery, InstrumentSpec, SelectError, select_contract, select_future,
    select_index, select_stock,
};
use crate::throttle::{SEARCH_PREFIX, Throttle};
use kw_core::bar::clean_volume;
use kw_core::tz::{exchange_zone, normalize_time_zone};

/// Frist für den Verbindungsaufbau.
pub const CONNECT_DEADLINE: Duration = Duration::from_secs(10);
/// Frist für die Kontraktsuche.
pub const CONTRACT_DEADLINE: Duration = Duration::from_secs(10);
/// Frist für einen Snapshot bis `End`.
pub const SNAPSHOT_DEADLINE: Duration = Duration::from_secs(30);
/// Frist für Einmalabfragen (`fetch()`, `historical_schedule`).
pub const ONE_SHOT_TIMEOUT: Duration = Duration::from_secs(30);
/// Frist für das Lebenszeichen einer Live-Sitzung (Plan S5.1). In einer
/// Live-Sitzung ist es die einzige Einmalabfrage.
pub const HEARTBEAT_DEADLINE: Duration = Duration::from_secs(5);

/// Fehler aus der IB-Anbindung.
#[derive(Debug, Clone)]
pub enum IbError {
    /// Kein Verbindungsaufbau innerhalb der Frist.
    ConnectTimeout(Duration),
    /// Client-ID belegt.
    ClientIdInUse(i32),
    /// Die TWS meldet einen Fehler mit Kennung.
    Tws {
        code: i32,
        message: String,
        class: ErrorClass,
    },
    /// Frist einer Abfrage abgelaufen.
    Timeout(&'static str),
    /// Die Verbindung zur TWS ist weg (Socket geschlossen, Client beendet).
    ConnectionLost(&'static str),
    /// conId fehlt oder passt nicht in den IB-Wertebereich.
    InvalidConId(i64),
    /// Die Antwort verletzt eine Regel (etwa doppelte Zeitstempel).
    Data(String),
    /// Alles andere aus `ibapi`.
    Api(String),
}

impl std::fmt::Display for IbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IbError::ConnectTimeout(d) => write!(f, "keine Verbindung binnen {} s", d.as_secs()),
            IbError::ClientIdInUse(id) => write!(
                f,
                "Client-ID {} ist belegt",
                crate::local::client_id_label(*id)
            ),
            IbError::Tws {
                code,
                message,
                class,
            } => write!(f, "TWS {code} ({class:?}): {message}"),
            IbError::Timeout(what) => write!(f, "Frist abgelaufen: {what}"),
            IbError::ConnectionLost(what) => write!(f, "Verbindung weg: {what}"),
            IbError::InvalidConId(id) => write!(f, "ungültige conId {id}"),
            IbError::Data(e) => write!(f, "Daten: {e}"),
            IbError::Api(e) => write!(f, "ibapi: {e}"),
        }
    }
}

impl std::error::Error for IbError {}

impl IbError {
    pub fn class(&self) -> Option<ErrorClass> {
        match self {
            IbError::ClientIdInUse(_) => Some(ErrorClass::ClientIdInUse),
            IbError::Tws { class, .. } => Some(*class),
            IbError::ConnectionLost(_) => Some(ErrorClass::Connection),
            _ => None,
        }
    }

    /// Eine Meldung der TWS als Fehler, mit Kennung und Klasse.
    pub fn from_notice(n: Notice) -> IbError {
        IbError::Tws {
            class: classify(n.code, &n.message),
            code: n.code,
            message: n.message,
        }
    }

    /// Eine Lücke im Abo. `ibapi` meldet sie nur nach eigener
    /// Wiederverbindung, und die ist aus ([`spawn_connect`]); käme doch
    /// eine, wird das Abo neu gestellt statt über sie hinweg gelesen.
    pub fn from_gap(gap: Gap) -> IbError {
        IbError::Data(format!("Lücke im Abo: {gap}"))
    }

    /// Wandelt einen `ibapi`-Fehler; TWS-Meldungen behalten Kennung und Klasse.
    pub fn from_api(e: Error, what: &'static str) -> IbError {
        match e {
            Error::Notice(n) => IbError::from_notice(n),
            Error::Gap(gap) => IbError::from_gap(gap),
            Error::ClientIdInUse { client_id } => IbError::ClientIdInUse(client_id),
            Error::Timeout => IbError::Timeout(what),
            Error::ConnectionFailed | Error::Shutdown => IbError::ConnectionLost(what),
            other if other.is_connection_lost() => IbError::ConnectionLost(what),
            other => IbError::Api(format!("{what}: {}", api_error_text(&other))),
        }
    }
}

/// Text zu einem `ibapi`-Fehler. Varianten, die rohe Nachrichtenteile
/// tragen (`errors.rs`), werden nur mit ihrer Art genannt, damit
/// keine Felder einer Antwort in Ausgaben oder Berichte gelangen.
fn api_error_text(e: &Error) -> String {
    match e {
        Error::Parse { field, .. } => match field {
            Some(field) => format!("Antwort nicht lesbar (Feld {field})"),
            None => "Antwort nicht lesbar".into(),
        },
        Error::UnexpectedResponse(_) => "unerwartete Antwort".into(),
        Error::UnexpectedWireFormat(_) => "unerwartetes Nachrichtenformat".into(),
        Error::InvalidFrame(_) | Error::ProtobufDecode(_) => "Nachricht nicht lesbar".into(),
        other => other.to_string(),
    }
}

/// Fehler bei der Auflösung eines Instruments.
#[derive(Debug)]
pub enum ResolveError {
    Ib(IbError),
    Select(SelectError),
    /// IB meldet eine Zeitzone, die die mitgelieferte Datenbank nicht kennt.
    TimeZone(String),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResolveError::Ib(e) => e.fmt(f),
            ResolveError::Select(e) => e.fmt(f),
            ResolveError::TimeZone(z) => write!(f, "unbekannte Zeitzone {z:?}"),
        }
    }
}

impl std::error::Error for ResolveError {}

/// Verbindungsangaben.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub client_id: i32,
}

/// Verbindet ohne automatische Wiederverbindung mit [`CONNECT_DEADLINE`].
/// Privat: außerhalb dieses Moduls gibt es den Client nur hinter [`Session`].
fn connect(endpoint: &Endpoint) -> Result<(Client, NoticeStream), IbError> {
    connect_within(endpoint, CONNECT_DEADLINE)
}

/// Ergebnis eines Verbindungsversuchs aus dem Hilfsthread.
type ConnectResult = Result<(Client, NoticeStream), Error>;

/// Startet einen Verbindungsversuch ohne automatische Wiederverbindung in
/// einem Hilfsthread, weil der TCP-Aufbau in `ibapi` keine eigene Frist hat
/// (`transport/sync.rs`). Wartet niemand mehr auf das Ergebnis (Frist
/// abgelaufen oder Versuch verworfen), trennt der Hilfsthread eine späte
/// Verbindung sofort.
fn spawn_connect(
    endpoint: &Endpoint,
    one_shot: Duration,
) -> Result<mpsc::Receiver<ConnectResult>, IbError> {
    let (tx, rx) = mpsc::channel();
    let address = format!("{}:{}", endpoint.host, endpoint.port);
    let client_id = endpoint.client_id;
    thread::Builder::new()
        .name("kw-ib-connect".into())
        .spawn(move || {
            let sent = tx.send(
                Client::builder()
                    .address(address)
                    .client_id(client_id)
                    .max_reconnect_attempts(0)
                    .one_shot_timeout(one_shot)
                    .connect_with_notice_stream(),
            );
            if let Err(mpsc::SendError(Ok((client, _notices)))) = sent {
                client.disconnect();
            }
        })
        .map_err(|e| IbError::Api(format!("Hilfsthread: {e}")))?;
    Ok(rx)
}

/// Verbindet ohne automatische Wiederverbindung mit Frist `deadline`.
fn connect_within(
    endpoint: &Endpoint,
    deadline: Duration,
) -> Result<(Client, NoticeStream), IbError> {
    let rx = spawn_connect(endpoint, ONE_SHOT_TIMEOUT)?;
    match rx.recv_timeout(deadline) {
        Ok(result) => result.map_err(|e| IbError::from_api(e, "Verbinden")),
        Err(_) => Err(IbError::ConnectTimeout(deadline)),
    }
}

/// Ein laufender Verbindungsversuch für eine Live-Sitzung (Plan S5.1). Der
/// Aufrufer fragt ihn in kurzen Abständen ab und kann ihn jederzeit
/// verwerfen, etwa beim Schließen des Fensters; eine späte Verbindung
/// trennt dann der Hilfsthread.
pub struct Connecting {
    rx: mpsc::Receiver<ConnectResult>,
    deadline: Instant,
    throttle: Throttle,
}

impl Connecting {
    /// Startet den Versuch mit [`CONNECT_DEADLINE`]. Die Sitzung bekommt
    /// [`HEARTBEAT_DEADLINE`] als Frist für Einmalabfragen und übernimmt die
    /// Bremse der vorigen Sitzung, damit deren Abfragen weiter zählen.
    pub fn start(endpoint: &Endpoint, throttle: Throttle) -> Result<Connecting, IbError> {
        Ok(Connecting {
            rx: spawn_connect(endpoint, HEARTBEAT_DEADLINE)?,
            deadline: Instant::now() + CONNECT_DEADLINE,
            throttle,
        })
    }

    /// Wartet höchstens `wait` auf das Ergebnis. `None`: noch offen.
    pub fn poll(&mut self, wait: Duration) -> Option<Result<Session, IbError>> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(wait.min(left)) {
            Ok(Ok((client, notices))) => Some(Ok(Session::new(
                client,
                notices,
                std::mem::take(&mut self.throttle),
            ))),
            Ok(Err(e)) => Some(Err(IbError::from_api(e, "Verbinden"))),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < self.deadline => None,
            Err(_) => Some(Err(IbError::ConnectTimeout(CONNECT_DEADLINE))),
        }
    }
}

/// Ergebnis einer Historienabfrage: geprüfte Reihe und Zahl der abgewiesenen Kerzen.
#[derive(Debug, Clone)]
pub struct History {
    pub series: Series,
    pub span: Span,
    pub rejected: u32,
}

/// Zahl der gesendeten Anfragen je Art, zum Abgleich mit dem Mitschnitt
/// (Beweis 12). Abbrüche schickt `ibapi` selbst; sie sind nicht gezählt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SentRequests {
    /// Kennung 9 (`RequestContractData`).
    pub contract_details: u32,
    /// Kennung 20 (`RequestHistoricalData`): Historie, Handelszeitplan, Stream.
    pub historical: u32,
    /// Kennung 1 (`RequestMarketData`): Kurse der Watchlist und der Optionen
    /// ([`Session::option_market_data`]).
    pub market_data: u32,
    /// Kennung 61 (`RequestPositions`): offene Positionen.
    pub positions: u32,
    /// Kennung 81 (`RequestMatchingSymbols`): Tickersuche.
    pub matching_symbols: u32,
}

/// Die Verbindung selbst, geteilt von allen [`Session`]s, die an ihr
/// hängen: Client, Bremse und Zähler. Fällt die letzte weg, wird getrennt.
struct Link {
    client: Client,
    throttle: Mutex<Throttle>,
    sent: Mutex<SentRequests>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.client.disconnect();
    }
}

/// Sperre ohne Abbruch: Ein Thread, der beim Halten abstürzte, hinterlässt
/// nur Zahlen, die weiter gelten.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Eine Verbindung mit Bremse. Mehrere Charts teilen sich eine Verbindung
/// über [`Session::attach`]: Jede Session hat ihren eigenen Strom globaler
/// Meldungen, Bremse und Zähler sind gemeinsam (Funktion „Mehrere Charts“).
pub struct Session {
    link: Arc<Link>,
    notices: NoticeStream,
}

impl Session {
    fn new(client: Client, notices: NoticeStream, mut throttle: Throttle) -> Session {
        throttle.connected(Instant::now());
        Session {
            link: Arc::new(Link {
                client,
                throttle: Mutex::new(throttle),
                sent: Mutex::new(SentRequests::default()),
            }),
            notices,
        }
    }

    pub fn open(endpoint: &Endpoint) -> Result<Session, IbError> {
        let (client, notices) = connect(endpoint)?;
        Ok(Session::new(client, notices, Throttle::new()))
    }

    /// Weitere Session auf derselben Verbindung, mit eigenem Strom globaler
    /// Meldungen ab jetzt; Meldungen vom Verbindungsaufbau sieht sie nicht.
    pub fn attach(&self) -> Result<Session, IbError> {
        let notices = self.link.client.notice_stream();
        Ok(Session {
            link: self.link.clone(),
            notices,
        })
    }

    /// `true`, solange die Verbindung steht (Socket offen, nicht getrennt).
    pub fn is_connected(&self) -> bool {
        self.link.client.is_connected()
    }

    /// Trennt die Verbindung für alle Sessions daran: Jedes Abo endet.
    pub fn disconnect(&self) {
        self.link.client.disconnect();
    }

    /// Bisher gesendete Anfragen, über alle Sessions der Verbindung.
    pub fn sent(&self) -> SentRequests {
        *locked(&self.link.sent)
    }

    /// Stand der Bremse, für die nächste Verbindung ([`Connecting::start`]).
    pub fn throttle(&self) -> Throttle {
        locked(&self.link.throttle).clone()
    }

    /// Wartezeit der Bremse vor dem Auflösen von `spec`. Der Worker wartet
    /// sie vorher unterbrechbar ab, sonst schliefe [`Self::resolve`] am
    /// Stück (Gemini S5 R1).
    pub fn wait_before_resolve(&self, spec: &InstrumentSpec) -> Duration {
        locked(&self.link.throttle).wait_before(Instant::now(), &contract_key(spec))
    }

    /// Wartezeit der Bremse vor [`Self::stream`] mit denselben Angaben.
    pub fn wait_before_stream(
        &self,
        instrument: &Instrument,
        bar_size: BarSize,
        use_rth: bool,
        duration: IbDuration,
    ) -> Duration {
        let key = Self::stream_key(instrument, bar_size, use_rth, duration);
        locked(&self.link.throttle).wait_before(Instant::now(), &key)
    }

    /// Lebenszeichen: fragt die Serverzeit ab (`server_time()`), mit der
    /// Frist für Einmalabfragen dieser Sitzung ([`HEARTBEAT_DEADLINE`] bei
    /// [`Connecting`]). Es ist keine Datenabfrage und läuft nicht über die
    /// Bremse.
    pub fn heartbeat(&mut self) -> Result<(), IbError> {
        self.link
            .client
            .server_time()
            .map(|_| ())
            .map_err(|e| IbError::from_api(e, "Lebenszeichen"))
    }

    pub fn server_version(&self) -> i32 {
        self.link.client.server_version()
    }

    /// Zeit seit der letzten Abfrage über die Bremse, über alle Sessions
    /// der Verbindung; `None`, wenn es noch keine gab.
    pub fn idle(&self) -> Option<Duration> {
        locked(&self.link.throttle).idle(Instant::now())
    }

    /// Ob jetzt eine Abfrage im Hintergrund los dürfte
    /// ([`crate::throttle::START_QUIET`], [`crate::throttle::BACKGROUND_GAP`]),
    /// ohne sie zu zählen.
    pub fn background_ready(&self) -> bool {
        locked(&self.link.throttle)
            .background_wait(Instant::now())
            .is_zero()
    }

    /// Wie [`Self::background_ready`], hält die Abfrage aber fest, wenn sie
    /// los darf; unter einer Sperre, damit zwei Threads nicht zugleich gehen.
    pub fn background_turn(&self) -> bool {
        let mut throttle = locked(&self.link.throttle);
        let now = Instant::now();
        if !throttle.background_wait(now).is_zero() {
            return false;
        }
        throttle.record_background(now);
        true
    }

    /// Wie [`Self::background_turn`], aber nur, wenn die Bremse zudem
    /// mindestens `quiet` lang frei war, damit nichts mitten in eine Welle
    /// von Chartabfragen geht. Ruhe prüfen und Takt festhalten unter einer
    /// Sperre wie bei `pace_when_quiet`; `false`: nichts
    /// festgehalten.
    pub fn background_turn_when_quiet(&self, quiet: Duration) -> bool {
        locked(&self.link.throttle).background_turn_when_quiet(Instant::now(), quiet)
    }

    /// Wie lange die Bremse eine Abfrage mit Schlüssel `key` noch zurückhält.
    pub fn wait_before(&self, key: &str) -> Duration {
        locked(&self.link.throttle).wait_before(Instant::now(), key)
    }

    /// Hält die Abfrage `key` fest, wenn die Bremse mindestens `quiet` lang
    /// frei war und sie sofort erlaubt; beides unter derselben Sperre, damit
    /// kein Chart dazwischen kommt (Codex Optionen R1). `false`: nichts
    /// festgehalten.
    fn pace_when_quiet(&mut self, key: &str, quiet: Duration) -> bool {
        let mut throttle = locked(&self.link.throttle);
        let now = Instant::now();
        if throttle.idle(now).is_some_and(|d| d < quiet)
            || !throttle.wait_before(now, key).is_zero()
        {
            return false;
        }
        throttle.record(now, key);
        true
    }

    /// Wartet, bis die Bremse die Abfrage `key` erlaubt, und hält sie fest.
    /// Mehrere Sessions einer Verbindung: geschlafen wird ohne Sperre,
    /// gezählt erst, wenn die Bremse unter der Sperre frei ist.
    fn pace(&mut self, key: &str) {
        loop {
            let wait = {
                let mut throttle = locked(&self.link.throttle);
                let wait = throttle.wait_before(Instant::now(), key);
                if wait.is_zero() {
                    throttle.record(Instant::now(), key);
                    return;
                }
                wait
            };
            thread::sleep(wait);
        }
    }

    fn count(&self, f: impl FnOnce(&mut SentRequests)) {
        f(&mut locked(&self.link.sent));
    }

    /// Kontraktsuche per `contract_details` mit Frist. Verwerfen des
    /// Abos vor dem Ende schickt den Abbruch (ab Server 215). Futures werden
    /// mit `include_expired` gesucht, damit eine datierte Abfrage auch einen
    /// inzwischen abgelaufenen Kontrakt findet (IB: bis zwei Jahre zurück);
    /// die Wahl filtert abgelaufene Kontrakte über die Bezugszeit. Ein fester
    /// Kontrakt ([`InstrumentSpec::Contract`]) wird nur mit seiner conId
    /// gefragt ([`query_contract`]); eine ungültige conId scheitert, bevor
    /// etwas gesendet wird.
    pub fn contract_details(
        &mut self,
        spec: &InstrumentSpec,
    ) -> Result<Vec<ContractDetails>, IbError> {
        let rows = self.contract_details_with_last_trade(spec)?;
        Ok(rows.into_iter().map(|row| row.details).collect())
    }

    /// Wie [`Self::contract_details`], dazu das Handelsende samt Zeitzone, wie
    /// die TWS es sendet. Die Zone hängt von einer Einstellung der TWS ab und
    /// ist nicht immer die des Kontrakts.
    pub fn contract_details_with_last_trade(
        &mut self,
        spec: &InstrumentSpec,
    ) -> Result<Vec<ContractDetailsWithLastTrade>, IbError> {
        let (symbol, query) = spec.query();
        let contract = query_contract(&symbol, &query)?;
        self.pace(&contract_key(spec));
        self.count(|s| s.contract_details += 1);
        let subscription = self
            .link
            .client
            .contract_details(&contract)
            .subscribe_with_last_trade()
            .map_err(|e| IbError::from_api(e, "Kontraktsuche"))?;
        subscription
            .collect_to_end_within(CONTRACT_DEADLINE)
            .map_err(|e| IbError::from_api(e, "Kontraktsuche"))
    }

    /// Löst ein Instrument auf: Kontraktsuche, Filter, Wahl.
    ///
    /// `reference` ist der Zeitpunkt, zu dem ein Futures-Kontrakt noch nicht
    /// abgelaufen sein darf. Ohne Angabe gilt „jetzt“, gelesen erst nach dem
    /// Eingang der Kandidaten, damit eine Suche über die Schlusszeit hinweg
    /// nicht den gerade abgelaufenen Kontrakt wählt.
    pub fn resolve(
        &mut self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        reference: Option<Timestamp>,
    ) -> Result<Instrument, ResolveError> {
        self.resolve_with_candidates(spec, month, reference)
            .map(|(instrument, _)| instrument)
    }

    /// Wie [`Self::resolve`], dazu alle Kandidaten der Kontraktsuche: Bei
    /// einer Futures-Wurzel samt abgelaufener ist das schon die Kette des
    /// fortlaufenden Charts ([`crate::continuous::Chain::from_candidates`]),
    /// ohne zweite Abfrage.
    pub fn resolve_with_candidates(
        &mut self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        reference: Option<Timestamp>,
    ) -> Result<(Instrument, Vec<Candidate>), ResolveError> {
        let details = self.contract_details(spec).map_err(ResolveError::Ib)?;
        let candidates: Vec<Candidate> = details.iter().map(candidate_from_details).collect();
        let now = reference.unwrap_or_else(Timestamp::now);
        resolve_candidates(spec, &candidates, month, now).map(|i| (i, candidates))
    }

    /// Einmalige Historie (TRADES) für eine feste conId. Die Antwort wird
    /// geprüft: ungültige Kerzen werden gezählt und fehlen, doppelte oder
    /// fallende Zeitstempel ergeben einen Fehler.
    pub fn history(&mut self, request: &HistoryRequest) -> Result<History, IbError> {
        let contract = con_id_contract(&request.instrument, request.end.is_some())?;
        self.pace(&request.key());
        self.count(|s| s.historical += 1);
        METER.history();
        let builder = self
            .link
            .client
            .historical_data(&contract, ib_bar_size(request.bar_size))
            .what_to_show(WhatToShow::Trades)
            .trading_hours(TradingHours::from_use_rth(request.use_rth))
            .duration(request.duration);
        let data = match request.end {
            Some(end) => builder.ending(end).fetch(),
            None => builder.fetch(),
        }
        .map_err(|e| IbError::from_api(e, "Historie"))?;
        let zone = request.instrument.exchange_time_zone();
        let mut history = to_history(request.bar_size, &data.bars, zone.as_ref())?;
        let from = data.start.unix_timestamp();
        let to = data.end.unix_timestamp();
        if to >= from {
            history.span = Span { from, to };
        }
        Ok(history)
    }

    /// Wie [`Self::history`], für Abfragen im Hintergrund an der
    /// gemeinsamen Verbindung. Deren Frist für Einmalabfragen ist die des
    /// Lebenszeichens ([`HEARTBEAT_DEADLINE`]), nicht [`ONE_SHOT_TIMEOUT`]:
    /// `ibapi` kennt sie nur je Client, und das Lebenszeichen braucht die
    /// kurze, um einen stillen Abriss rechtzeitig zu merken. Läuft die volle
    /// Länge in die Frist, kommt einmal die kürzere ([`short_duration`])
    /// (Gemini Schneller R1), aber nur, wenn sie wirklich kürzer ist
    /// ([`shortens`]): Eine kurze Abfrage (etwa der Vergleich am Roll) würde
    /// sonst durch eine längere ersetzt.
    pub fn history_or_shorter(&mut self, request: &HistoryRequest) -> Result<History, IbError> {
        self.history_or_shorter_asked(request).1
    }

    /// Wie [`Self::history_or_shorter`], dazu die Dauer der Abfrage, deren
    /// Antwort es ist: nach einem Zeitablauf die kürzere. So kennt der
    /// Aufrufer den Beginn des abgefragten Zeitraums auch dann, wenn die
    /// TWS keine Daten und keinen Zeitraum meldet (Codex R2).
    pub fn history_or_shorter_asked(
        &mut self,
        request: &HistoryRequest,
    ) -> (IbDuration, Result<History, IbError>) {
        let answer = self.history(request);
        let short = match (&answer, shorter_retry(request)) {
            (Err(IbError::Timeout(_)), Some(short)) => short,
            _ => return (request.duration, answer),
        };
        log::info!(
            "Historie {} {} über {} lief in die Frist, nun {}",
            request.instrument.local_symbol,
            request.bar_size.as_str(),
            request.duration,
            short
        );
        let answer = self.history(&HistoryRequest {
            duration: short,
            ..request.clone()
        });
        (short, answer)
    }

    /// Handelszeitplan über `historical_schedule`.
    pub fn schedule(
        &mut self,
        instrument: &Instrument,
        use_rth: bool,
        duration: IbDuration,
        end: Option<time::OffsetDateTime>,
    ) -> Result<TradingSchedule, IbError> {
        let contract = con_id_contract(instrument, end.is_some())?;
        let end_key = end.map(|e| e.unix_timestamp());
        self.pace(&format!(
            "schedule:{}:{use_rth}:{duration}:{end_key:?}",
            instrument.con_id
        ));
        self.count(|s| s.historical += 1);
        METER.history();
        let mut builder = self
            .link
            .client
            .historical_schedule(&contract, duration)
            .trading_hours(TradingHours::from_use_rth(use_rth));
        if let Some(end) = end {
            builder = builder.ending(end);
        }
        let schedule = builder
            .fetch()
            .map_err(|e| IbError::from_api(e, "Handelszeitplan"))?;
        Ok(map_schedule(&schedule))
    }

    /// Aktuelle Handelszeiten aus den Kontraktdetails der conId:
    /// `liquidHours` für die reguläre Zeit, sonst `tradingHours`. Sie
    /// reichen über die nächsten Tage, anders als `historical_schedule`, das
    /// nur bis „jetzt“ geht; so ist der Status auch vor der Eröffnung bekannt.
    pub fn hours(
        &mut self,
        instrument: &Instrument,
        use_rth: bool,
    ) -> Result<MarketHours, IbError> {
        let contract = con_id_contract(instrument, false)?;
        self.pace(&format!("hours:{}", instrument.con_id));
        self.count(|s| s.contract_details += 1);
        let details = self
            .link
            .client
            .contract_details(&contract)
            .subscribe()
            .map_err(|e| IbError::from_api(e, "Handelszeiten"))?
            .collect_to_end_within(CONTRACT_DEADLINE)
            .map_err(|e| IbError::from_api(e, "Handelszeiten"))?;
        market_hours(instrument, &details, use_rth)
    }

    /// Schlüssel, unter dem [`Session::stream`] gebremst wird.
    pub fn stream_key(
        instrument: &Instrument,
        bar_size: BarSize,
        use_rth: bool,
        duration: IbDuration,
    ) -> String {
        format!(
            "stream:{}:{}:{bar_size}:{use_rth}:{duration}",
            instrument.con_id, instrument.exchange
        )
    }

    /// Startet `subscribe_with_updates()` (keepUpToDate) für eine feste conId.
    pub fn stream(
        &mut self,
        instrument: &Instrument,
        bar_size: BarSize,
        use_rth: bool,
        duration: IbDuration,
    ) -> Result<Line<Subscription<HistoricalDataFrame>>, IbError> {
        con_id_contract(instrument, false)?;
        self.pace(&Self::stream_key(instrument, bar_size, use_rth, duration));
        self.stream_reserved(instrument, bar_size, use_rth, duration)
    }

    /// Belegt den Platz der Bremse für einen Stream, wenn er frei ist;
    /// sonst die Wartezeit. Danach [`Self::stream_reserved`] (gemeinsamer
    /// Stream, [`crate::feed`]).
    pub fn reserve_stream(
        &self,
        instrument: &Instrument,
        bar_size: BarSize,
        use_rth: bool,
        duration: IbDuration,
    ) -> Result<(), Duration> {
        let key = Self::stream_key(instrument, bar_size, use_rth, duration);
        let mut throttle = locked(&self.link.throttle);
        let now = Instant::now();
        let wait = throttle.wait_before(now, &key);
        if wait.is_zero() {
            throttle.record(now, &key);
            Ok(())
        } else {
            Err(wait)
        }
    }

    /// Stream ohne eigenes Warten an der Bremse: Der Platz ist schon
    /// belegt ([`Self::stream`], [`Self::reserve_stream`]).
    pub fn stream_reserved(
        &mut self,
        instrument: &Instrument,
        bar_size: BarSize,
        use_rth: bool,
        duration: IbDuration,
    ) -> Result<Line<Subscription<HistoricalDataFrame>>, IbError> {
        let contract = con_id_contract(instrument, false)?;
        self.count(|s| s.historical += 1);
        METER.history();
        self.link
            .client
            .historical_data(&contract, ib_bar_size(bar_size))
            .what_to_show(WhatToShow::Trades)
            .trading_hours(TradingHours::from_use_rth(use_rth))
            .duration(duration)
            .subscribe_with_updates()
            .map(|sub| METER.line(Kind::Bars, sub))
            .map_err(|e| IbError::from_api(e, "Stream"))
    }

    /// Laufende Kurse (`reqMktData`, Marktdatentyp der TWS, ohne Zusatz-
    /// Ticks) für eine feste conId; Verwerfen des Abos beendet es. Nicht
    /// über die Bremse: Sie gilt den Abfragen von Historie und Kontrakten
    /// (Plan S1.5); den Abstand zwischen Abos hält der Aufrufer
    /// ([`crate::quotes`]).
    pub fn market_data(
        &mut self,
        instrument: &Instrument,
    ) -> Result<Line<Subscription<TickTypes>>, IbError> {
        let contract = con_id_contract(instrument, false)?;
        self.count(|s| s.market_data += 1);
        self.link
            .client
            .market_data(&contract)
            .subscribe()
            .map(|sub| METER.line(Kind::Quote, sub))
            .map_err(|e| IbError::from_api(e, "Kurse"))
    }

    /// Laufende Kurse und Kennzahlen einer Option (`reqMktData` ohne
    /// Zusatz-Ticks, Marktdatentyp der TWS, nur lesend; Paket
    /// „Options-Vorteil“): Bid, Ask, Last und die Berechnungen der TWS
    /// (implizite Volatilität, Delta, Gamma, Theta, Modellpreis, Kurs des
    /// Basiswerts), siehe [`crate::greeks`]. Gefragt wird mit conId, Art (OPT
    /// oder FOP) und Börse ([`OptionDetails::exchange`]), ohne Währung wie
    /// bei `by_con_id`: `ibapi` lässt leere Felder auf dem Draht weg. Wie
    /// [`Self::market_data`] nicht über die Bremse; den Abstand zwischen Abos
    /// hält der Aufrufer. Eine ungültige conId, eine leere Börse oder eine
    /// Art, die keine Option ist, scheitern, bevor etwas gesendet wird.
    pub fn option_market_data(
        &mut self,
        con_id: i64,
        kind: HoldingKind,
        exchange: &str,
    ) -> Result<Line<Subscription<TickTypes>>, IbError> {
        let contract = option_contract(con_id, kind, exchange)?;
        self.count(|s| s.market_data += 1);
        self.link
            .client
            .market_data(&contract)
            .subscribe()
            .map(|sub| METER.line(Kind::Option, sub))
            .map_err(|e| IbError::from_api(e, "Optionskurse"))
    }

    /// Laufende Positionen aller Konten (`reqPositions`, nur lesend):
    /// zuerst der ganze Stand bis `PositionEnd`, danach jede Änderung.
    /// Nicht über die Bremse; es gibt höchstens ein solches Abo je
    /// Verbindung ([`crate::positions`]). Die Kontonummer liest das Programm
    /// nie: [`PositionFeed`] gibt nur Kontrakt, Stückzahl und Einstand
    /// weiter, das Konto nur als unkenntliche Kennung.
    pub fn positions(&mut self) -> Result<PositionFeed, IbError> {
        self.count(|s| s.positions += 1);
        let sub = self
            .link
            .client
            .positions()
            .map_err(|e| without_text(IbError::from_api(e, "Positionen")))?;
        Ok(PositionFeed {
            sub,
            keys: AccountKeys::new(),
        })
    }

    /// Angaben einer Option aus den Kontraktdetails ihrer conId: Basiswert
    /// (`underConId`), tatsächlicher Verfall und Multiplikator; über die
    /// Spur der Kontraktsuche der Bremse. Gefragt wird nur mit der conId,
    /// ohne Börse und Währung (sonst schickte `Contract::default()` SMART
    /// und USD mit, Codex Optionen R1). Mit `quiet` nur, wenn die Bremse so
    /// lang frei war, geprüft und reserviert unter einer Sperre; sonst
    /// `Ok(None)` ohne Anfrage.
    pub fn option_details(
        &mut self,
        holding: &Holding,
        quiet: Option<Duration>,
    ) -> Result<Option<OptionDetails>, IbError> {
        let contract = by_con_id(
            holding.con_id,
            Some(match holding.kind {
                HoldingKind::FutureOption => SecurityType::FuturesOption,
                _ => SecurityType::Option,
            }),
        )?;
        let key = format!("contract:id:{}", holding.con_id);
        match quiet {
            Some(q) => {
                if !self.pace_when_quiet(&key, q) {
                    return Ok(None);
                }
            }
            None => self.pace(&key),
        }
        self.count(|s| s.contract_details += 1);
        let details = self
            .link
            .client
            .contract_details(&contract)
            .subscribe()
            .map_err(|e| IbError::from_api(e, "Basiswert"))?
            .collect_to_end_within(CONTRACT_DEADLINE)
            .map_err(|e| IbError::from_api(e, "Basiswert"))?;
        Ok(Some(option_details_of(&details)))
    }

    /// Tickersuche (`reqMatchingSymbols`, nur lesend, Paket „Ticker und
    /// Watchlist“): bis zu 16 Treffer zum Anfang eines Symbols oder zu einem
    /// Wort aus dem Namen. Über die Spur der Kontraktsuche der Bremse, dazu
    /// höchstens eine Suche je [`crate::throttle::SEARCH_GAP`], wie IB es
    /// verlangt. Frist ist die für Einmalabfragen dieser Sitzung. Eine leere
    /// Eingabe fragt nicht und ergibt keine Treffer.
    pub fn matching_symbols(&mut self, pattern: &str) -> Result<Vec<SymbolMatch>, IbError> {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return Ok(Vec::new());
        }
        self.pace(&search_key(pattern));
        self.count(|s| s.matching_symbols += 1);
        let found = self
            .link
            .client
            .matching_symbols(pattern)
            .map_err(|e| IbError::from_api(e, "Tickersuche"))?;
        Ok(found.iter().map(symbol_match).collect())
    }

    /// Alle bisher eingegangenen globalen Meldungen, ohne zu warten.
    /// Meldungen mit Kontobezug verlieren ihren Text ([`without_account`]).
    pub fn drain_notices(&self) -> Vec<Notice> {
        std::iter::from_fn(|| self.notices.try_next())
            .filter_map(notice_of)
            .collect()
    }
}

fn contract_key(spec: &InstrumentSpec) -> String {
    let (symbol, query) = spec.query();
    match query.con_id {
        Some(con_id) => format!("contract:id:{con_id}"),
        None => format!("contract:{symbol}:{}:{}", query.sec_type, query.exchange),
    }
}

/// Schlüssel der Bremse für eine Tickersuche nach `pattern`: Spur der
/// Kontraktsuche, mit eigenem Mindestabstand ([`SEARCH_PREFIX`]).
pub fn search_key(pattern: &str) -> String {
    format!("{SEARCH_PREFIX}{}", pattern.trim())
}

/// Ein Treffer der Tickersuche ([`Session::matching_symbols`]), ohne
/// ibapi-Typen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolMatch {
    pub con_id: i64,
    pub symbol: String,
    /// Art wie bei IB: `STK`, `IND` …
    pub sec_type: String,
    pub primary_exchange: String,
    pub currency: String,
    /// Name, etwa des Unternehmens.
    pub description: String,
    /// Arten der Derivate darauf, etwa `OPT` oder `FUT`.
    pub derivative_sec_types: Vec<String>,
}

impl SymbolMatch {
    /// Anfrage für einen Chart genau dieses Kontrakts über seine conId;
    /// `None`, wenn der Chart die Art nicht zeigt (nur Aktie, Index,
    /// Future) oder die conId ungültig ist.
    pub fn spec(&self) -> Option<InstrumentSpec> {
        let chartable = matches!(self.sec_type.as_str(), "STK" | "IND" | "FUT");
        let valid = (1..=i64::from(i32::MAX)).contains(&self.con_id);
        (chartable && valid).then_some(InstrumentSpec::Contract(self.con_id))
    }
}

/// Art eines Kontrakts wie bei IB (`STK`, `FUT` …); leer ohne Angabe.
fn sec_type_of(c: &Contract) -> String {
    c.security_type
        .as_ref()
        .map_or_else(String::new, |t| t.as_str().to_owned())
}

/// Treffer der Tickersuche von IB → [`SymbolMatch`].
pub fn symbol_match(d: &ContractDescription) -> SymbolMatch {
    let c = &d.contract;
    SymbolMatch {
        con_id: i64::from(c.contract_id),
        symbol: c.symbol.0.clone(),
        sec_type: sec_type_of(c),
        primary_exchange: c.primary_exchange.0.clone(),
        currency: c.currency.0.clone(),
        description: c.description.clone(),
        derivative_sec_types: d
            .derivative_security_types
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect(),
    }
}

/// Wahl aus fertigen Kandidaten mit Zeitpunkt `now`; prüft danach conId
/// und Zeitzone des gewählten Kontrakts.
pub fn resolve_candidates(
    spec: &InstrumentSpec,
    candidates: &[Candidate],
    month: Option<&str>,
    now: Timestamp,
) -> Result<Instrument, ResolveError> {
    let (chosen, kind) = match spec {
        InstrumentSpec::Stock { exchange, .. } => {
            select_stock(candidates, exchange.as_deref()).map(|c| (c, InstrumentKind::Stock))
        }
        InstrumentSpec::Future(root) => {
            select_future(*root, candidates, month, now).map(|c| (c, InstrumentKind::Future))
        }
        InstrumentSpec::Index(root) => {
            select_index(*root, candidates).map(|c| (c, InstrumentKind::Index))
        }
        // Der Monat steckt in der conId.
        InstrumentSpec::Contract(con_id) => select_contract(*con_id, candidates, now),
    }
    .map_err(ResolveError::Select)?;
    let mut instrument = chosen.to_instrument(kind);
    // Die explizit gewählte Route auch nach einer OVERNIGHT-Antwort für
    // Kursabo, Kerzen und Kalender beibehalten.
    if spec.is_early() {
        instrument.exchange = "EARLY".into();
    }
    instrument.time_zone = normalize_time_zone(&instrument.time_zone)
        .ok_or_else(|| ResolveError::TimeZone(instrument.time_zone.clone()))?
        .to_owned();
    con_id_contract(&instrument, false).map_err(ResolveError::Ib)?;
    Ok(instrument)
}

/// Eine Historienabfrage.
#[derive(Debug, Clone)]
pub struct HistoryRequest {
    pub instrument: Instrument,
    pub bar_size: BarSize,
    pub use_rth: bool,
    pub duration: IbDuration,
    pub end: Option<time::OffsetDateTime>,
}

impl HistoryRequest {
    /// Schlüssel für die Bremse: identisch heißt gleiche Angaben.
    pub fn key(&self) -> String {
        format!(
            "history:{}:{}:{}:{}:{}:{:?}",
            self.instrument.con_id,
            self.instrument.exchange,
            self.bar_size,
            self.use_rth,
            self.duration,
            self.end.map(|e| e.unix_timestamp())
        )
    }
}

/// Feste Historienlänge je Kerzengröße (Plan, Annahmen).
pub fn default_duration(bar_size: BarSize) -> IbDuration {
    match bar_size {
        BarSize::M1 => IbDuration::days(2),
        BarSize::M5 => IbDuration::days(10),
        BarSize::M15 => IbDuration::days(20),
        BarSize::M30 => IbDuration::months(2),
        BarSize::H1 => IbDuration::months(3),
        BarSize::H4 => IbDuration::years(1),
        // Ein Futures-Kontrakt hat oft weniger; IB liefert, was es gibt.
        BarSize::D1 => IbDuration::years(5),
        BarSize::W1 => IbDuration::years(10),
    }
}

/// Kürzere Länge für Abfragen im Hintergrund (Vorladen, ältere Kerzen),
/// wenn die volle in die Frist der gemeinsamen Verbindung lief
/// ([`Session::history_or_shorter`]): etwa ein Drittel bis die Hälfte von
/// [`default_duration`].
pub fn short_duration(bar_size: BarSize) -> IbDuration {
    match bar_size {
        BarSize::M1 => IbDuration::days(1),
        BarSize::M5 => IbDuration::days(4),
        BarSize::M15 => IbDuration::days(8),
        BarSize::M30 => IbDuration::months(1),
        BarSize::H1 => IbDuration::months(1),
        BarSize::H4 => IbDuration::months(4),
        BarSize::D1 => IbDuration::years(2),
        BarSize::W1 => IbDuration::years(4),
    }
}

/// Ungefähre Länge einer IB-Dauer in Sekunden (Monat 30, Jahr 365
/// Tage); `None` bei unbekannter Einheit.
pub fn nominal_seconds(duration: IbDuration) -> Option<i64> {
    let text = duration.to_string();
    let (value, unit) = text.split_once(' ')?;
    let value: i64 = value.parse().ok()?;
    let unit = match unit {
        "S" => 1,
        "D" => 86_400,
        "W" => 7 * 86_400,
        "M" => 30 * 86_400,
        "Y" => 365 * 86_400,
        _ => return None,
    };
    value.checked_mul(unit)
}

/// Dauer, mit der [`Session::history_or_shorter`] nach einem Zeitablauf
/// wiederholt; `None`, wenn [`short_duration`] nicht kürzer wäre.
pub fn shorter_retry(request: &HistoryRequest) -> Option<IbDuration> {
    let short = short_duration(request.bar_size);
    shortens(request.duration, short).then_some(short)
}

/// Ob `shorter` kürzer ist als `requested` (nach [`nominal_seconds`]).
pub fn shortens(requested: IbDuration, shorter: IbDuration) -> bool {
    matches!(
        (nominal_seconds(requested), nominal_seconds(shorter)),
        (Some(r), Some(s)) if s < r
    )
}

/// Kerzengröße der Kommandozeile → IB-Kerzengröße.
pub fn ib_bar_size(bar_size: BarSize) -> IbBarSize {
    match bar_size {
        BarSize::M1 => IbBarSize::Min,
        BarSize::M5 => IbBarSize::Min5,
        BarSize::M15 => IbBarSize::Min15,
        BarSize::M30 => IbBarSize::Min30,
        BarSize::H1 => IbBarSize::Hour,
        BarSize::H4 => IbBarSize::Hour4,
        BarSize::D1 => IbBarSize::Day,
        BarSize::W1 => IbBarSize::Week,
    }
}

/// Vertrag für `contract_details` aus einer Abfrage ohne ibapi-Typen.
///
/// Mit conId ([`InstrumentSpec::Contract`]) geht nur sie mit: Die Art des
/// Kontrakts kennt das Programm erst aus der Antwort. Sie bleibt deshalb
/// `None`, Börse und Währung bleiben leer: `ibapi` lässt solche Felder ganz
/// weg (`proto/encoders.rs`). Mit `Contract::default()` gingen dagegen SMART
/// und USD mit (`contracts/mod.rs`); das widerspräche der conId eines Futures oder Index, und die TWS fände
/// nichts. `include_expired` bleibt aus: Einen abgelaufenen Future meldet
/// die TWS dann als unbekannt, einen, den sie noch führt, weist die Wahl
/// ab ([`select_contract`]). Ob die TWS eine Abfrage nur mit conId und
/// ohne Art annimmt, bestätigt erst der Live-Test
/// (`kw-probe resolve '#<conId>'`).
fn query_contract(symbol: &str, q: &ContractQuery) -> Result<Contract, IbError> {
    if let Some(con_id) = q.con_id {
        return by_con_id(con_id, None);
    }
    Ok(Contract {
        symbol: Symbol::from(symbol),
        security_type: Some(match q.sec_type {
            "FUT" => SecurityType::Future,
            "IND" => SecurityType::Index,
            _ => SecurityType::Stock,
        }),
        exchange: Exchange::from(q.exchange),
        currency: Currency::from(q.currency),
        include_expired: q.sec_type == "FUT",
        ..Default::default()
    })
}

/// Vertrag für das Kursabo einer Option ([`Session::option_market_data`]):
/// conId, Art und Börse, ohne Währung.
fn option_contract(con_id: i64, kind: HoldingKind, exchange: &str) -> Result<Contract, IbError> {
    let security_type = match kind {
        HoldingKind::Option => SecurityType::Option,
        HoldingKind::FutureOption => SecurityType::FuturesOption,
        _ => return Err(IbError::Data("Kursabo nur für Optionen".into())),
    };
    let exchange = exchange.trim();
    if exchange.is_empty() {
        return Err(IbError::Data("Börse der Option fehlt".into()));
    }
    Ok(Contract {
        exchange: Exchange::from(exchange),
        ..by_con_id(con_id, Some(security_type))?
    })
}

/// Vertrag nur mit conId und Art, ohne Börse und Währung (sonst schickte
/// `Contract::default()` SMART und USD mit, Codex Optionen R1). Eine conId
/// ≤ 0 oder außerhalb von `i32` wird abgewiesen, bevor etwas gesendet wird
/// (siehe [`con_id_contract`]).
fn by_con_id(con_id: i64, security_type: Option<SecurityType>) -> Result<Contract, IbError> {
    let contract_id = i32::try_from(con_id)
        .ok()
        .filter(|&id| id > 0)
        .ok_or(IbError::InvalidConId(con_id))?;
    Ok(Contract {
        contract_id,
        security_type,
        exchange: Exchange::from(""),
        currency: Currency::from(""),
        ..Default::default()
    })
}

/// Nach der Auflösung wird nur noch über die feste conId abgefragt. Art,
/// Börse und Währung gehen mit, damit sie der conId nicht widersprechen.
/// Eine conId ≤ 0 oder außerhalb von `i32` wird abgewiesen, bevor etwas
/// gesendet wird: `ibapi` ließe eine conId 0 sonst still weg
/// (`proto/encoders.rs`) und die Abfrage wäre nicht mehr festgelegt.
/// `dated` (Abfrage mit festem Ende) setzt bei Futures `include_expired`
/// (`proto/encoders.rs`), damit die Historie eines inzwischen
/// abgelaufenen Kontrakts abrufbar bleibt.
pub fn con_id_contract(instrument: &Instrument, dated: bool) -> Result<Contract, IbError> {
    let contract_id = i32::try_from(instrument.con_id)
        .ok()
        .filter(|&id| id > 0)
        .ok_or(IbError::InvalidConId(instrument.con_id))?;
    Ok(Contract {
        contract_id,
        security_type: Some(match instrument.kind {
            InstrumentKind::Stock => SecurityType::Stock,
            InstrumentKind::Future => SecurityType::Future,
            InstrumentKind::Index => SecurityType::Index,
        }),
        exchange: Exchange::from(instrument.exchange.as_str()),
        currency: Currency::from(instrument.currency.as_str()),
        include_expired: dated && instrument.kind == InstrumentKind::Future,
        ..Default::default()
    })
}

fn to_jiff_date(d: time::Date) -> Option<jiff::civil::Date> {
    jiff::civil::Date::new(
        d.year().try_into().ok()?,
        u8::from(d.month()) as i8,
        d.day() as i8,
    )
    .ok()
}

/// Letzter Handelstag aus `last_trade_date` oder, falls leer, aus
/// `last_trade_date_or_contract_month` im Format `JJJJMMTT`.
fn last_trade_date(contract: &Contract) -> Option<jiff::civil::Date> {
    if let Some(d) = contract.last_trade_date {
        return to_jiff_date(d);
    }
    expiry_date(contract.last_trade_date_or_contract_month.as_ref())
}

/// `ContractDetails` → [`Candidate`].
pub fn candidate_from_details(d: &ContractDetails) -> Candidate {
    let c = &d.contract;
    let zone = exchange_zone(&d.time_zone_id);
    let liquid_hours = zone
        .as_ref()
        .and_then(|z| MarketHours::parse(&d.liquid_hours, z).ok());
    let trading_hours = zone
        .as_ref()
        .and_then(|z| MarketHours::parse(&d.trading_hours, z).ok());
    Candidate {
        con_id: i64::from(c.contract_id),
        sec_type: sec_type_of(c),
        symbol: c.symbol.0.clone(),
        local_symbol: c.local_symbol.clone(),
        exchange: c.exchange.0.clone(),
        primary_exchange: c.primary_exchange.0.clone(),
        currency: c.currency.0.clone(),
        trading_class: c.trading_class.clone(),
        multiplier: c.multiplier.map(|m| m.to_string()).unwrap_or_default(),
        contract_month: d
            .contract_month
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
        last_trade_date: last_trade_date(c),
        min_tick: d.min_tick,
        time_zone: d.time_zone_id.clone(),
        liquid_hours,
        trading_hours,
    }
}

/// Meldung des Positions-Abos, ohne Konto (Funktion „Optionen im Chart“).
#[derive(Debug, Clone, PartialEq)]
pub enum PositionEvent {
    /// Stand einer Position. `slot` trennt die Konten: ein Hash mit
    /// zufälligem Schlüssel je Abo, aus dem die Nummer nicht folgt.
    Holding { slot: u64, holding: Holding },
    /// Der Stand des Abos ist vollständig.
    End,
    /// Meldung der TWS zum Abo; nur ihre Kennung, denn ihr Text könnte ein
    /// Konto nennen.
    Notice(i32),
}

/// Abo der Positionen ([`Session::positions`]). Rohdaten von IB, auch das
/// Konto und ganze `Position`-Werte, verlassen dieses Modul nicht (Codex
/// Optionen R1; Test `read_only.rs`).
pub struct PositionFeed {
    sub: Subscription<PositionUpdate>,
    keys: AccountKeys,
}

impl PositionFeed {
    /// Nächste Meldung, ohne zu warten.
    pub fn try_next(&self) -> Option<Result<PositionEvent, IbError>> {
        self.sub.try_next().map(|item| self.event(item))
    }

    /// Nächste Meldung, höchstens `wait` lang gewartet.
    pub fn next_timeout(&self, wait: Duration) -> Option<Result<PositionEvent, IbError>> {
        self.sub.next_timeout(wait).map(|item| self.event(item))
    }

    pub fn is_terminated(&self) -> bool {
        self.sub.is_terminated()
    }

    fn event(
        &self,
        item: Result<SubscriptionItem<PositionUpdate>, Error>,
    ) -> Result<PositionEvent, IbError> {
        match item {
            Ok(SubscriptionItem::Data(PositionUpdate::Position(p))) => Ok(PositionEvent::Holding {
                slot: self.keys.key(&p),
                holding: holding_of(&p),
            }),
            Ok(SubscriptionItem::Data(PositionUpdate::End)) => Ok(PositionEvent::End),
            Ok(SubscriptionItem::Notice(n)) => Ok(PositionEvent::Notice(n.code)),
            Ok(SubscriptionItem::Gap(gap)) => Err(IbError::from_gap(gap)),
            Err(e) => Err(without_text(IbError::from_api(e, "Positionen"))),
        }
    }
}

/// Die Meldung der TWS aus einem Ereignis des Meldungsstroms. Verworfene
/// Nachrichten und Lücken meldet `ibapi` selbst; sie stehen nur im Log, von
/// einer unlesbaren nur ihre Art, denn der Fehlertext könnte Teile der
/// Nachricht nennen.
fn notice_of(event: NoticeEvent) -> Option<Notice> {
    match event {
        NoticeEvent::Notice(n) => return Some(without_account(n)),
        NoticeEvent::Gap(gap) => log::warn!("Meldungen: Lücke ({gap})"),
        NoticeEvent::DroppedFrame(DroppedFrame::DecodeFailed { kind, .. }) => {
            log::warn!("Meldungen: Nachricht {kind:?} nicht lesbar");
        }
        NoticeEvent::DroppedFrame(frame) => log::warn!("Meldungen: {frame}"),
    }
    None
}

/// Eine globale Meldung, deren Text ein Konto nennen könnte, geht nur mit
/// ihrer Kennung weiter: Die Kontonummer bleibt in `ib.rs` (Codex Paket 2
/// R1). Erkannt am Wort „account“ im Text.
fn without_account(mut n: Notice) -> Notice {
    if n.message.to_ascii_lowercase().contains("account") {
        n.message = String::new();
    }
    n
}

/// Eine TWS-Meldung ohne ihren Text, der bei Positionen ein Konto nennen
/// könnte; Kennung und Klasse bleiben.
fn without_text(e: IbError) -> IbError {
    match e {
        IbError::Tws { class, code, .. } => IbError::Tws {
            class,
            code,
            message: String::new(),
        },
        other => other,
    }
}

/// Angaben einer Option aus ihren Kontraktdetails
/// ([`Session::option_details`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OptionDetails {
    /// conId des Basiswerts; `None`, wenn IB keinen nennt.
    pub underlying: Option<i64>,
    /// Tatsächlicher Verfall (`realExpirationDate`); er kann einen Tag nach
    /// dem letzten Handelstag liegen, etwa bei VIX-Optionen (Codex Optionen
    /// R1).
    pub expiry: Option<jiff::civil::Date>,
    /// Multiplikator laut Kontraktdetails.
    pub multiplier: Option<f64>,
    /// Börse für Kursabos der Option ([`option_exchange`]).
    pub exchange: Option<String>,
    /// Handelsklasse laut Kontraktdetails (`SPX`, `SPXW`), falls die
    /// Position keine nennt.
    pub trading_class: Option<String>,
}

/// Handelsklasse aus einem Textfeld von IB; leer heißt unbekannt.
fn trading_class_of(text: &str) -> Option<String> {
    let class = text.trim();
    (!class.is_empty()).then(|| class.to_owned())
}

fn option_details_of(details: &[ContractDetails]) -> OptionDetails {
    let first = details.first();
    OptionDetails {
        trading_class: first.and_then(|d| trading_class_of(&d.contract.trading_class)),
        underlying: details
            .iter()
            .map(|d| i64::from(d.underlying_contract_id))
            .find(|&id| id > 0),
        expiry: first.and_then(|d| expiry_date(d.real_expiration_date.as_ref())),
        multiplier: first.and_then(|d| positive(d.contract.multiplier)),
        exchange: first.and_then(option_exchange),
    }
}

/// Börse für das Kursabo einer Option aus ihren Kontraktdetails (Paket
/// „Options-Vorteil“): Optionen auf Futures (FOP) an ihrer eigenen Börse
/// (`CME`, `CBOT` …); andere Optionen über `SMART`, wenn die gültigen
/// Börsen der Details es nennen, sonst an ihrer eigenen. Ohne Angabe
/// `None`.
pub fn option_exchange(d: &ContractDetails) -> Option<String> {
    let own = d.contract.exchange.0.trim();
    let smart = d
        .valid_exchanges
        .iter()
        .any(|x| x.trim().eq_ignore_ascii_case("SMART"));
    let chosen = match d.contract.security_type {
        Some(SecurityType::FuturesOption) => own,
        _ if smart => "SMART",
        _ => own,
    };
    (!chosen.is_empty()).then(|| chosen.to_owned())
}

/// Volles Datum aus einem Verfall von IB; `None` bei einem Monat.
fn expiry_date(expiry: Option<&Expiry>) -> Option<jiff::civil::Date> {
    yyyymmdd(&expiry?.to_string())
}

/// Datum im Format `JJJJMMTT` (weitere Zeichen danach werden übergangen).
fn yyyymmdd(text: &str) -> Option<jiff::civil::Date> {
    let raw = text.trim().get(..8)?;
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    jiff::civil::Date::new(
        raw[..4].parse().ok()?,
        raw[4..6].parse().ok()?,
        raw[6..8].parse().ok()?,
    )
    .ok()
}

/// Positive Zahl aus einem Zahlenfeld von IB.
fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|m| m.is_finite() && *m > 0.0)
}

/// Kennung des Kontos einer Position, die nichts über die Nummer verrät:
/// Hash mit zufälligem Schlüssel je Abo. Sie trennt die Konten, solange das
/// Abo läuft ([`PositionFeed`]); die Nummer selbst wird nirgends
/// gespeichert oder geloggt und verlässt dieses Modul nicht (Test
/// `read_only.rs`).
struct AccountKeys(RandomState);

impl AccountKeys {
    fn new() -> AccountKeys {
        AccountKeys(RandomState::new())
    }

    fn key(&self, p: &Position) -> u64 {
        self.0.hash_one(p.account.as_str())
    }
}

/// Position aus IB → [`Holding`]. Übernommen werden nur Kontrakt (mit
/// Handelsklasse, damit etwa `SPX` und `SPXW` desselben Tags getrennt
/// bleiben), Stückzahl und Einstand; das Konto bleibt in `ibapi` (Funktion
/// „Optionen im Chart“, Datenschutz). Der Basiswert einer Option fehlt noch
/// ([`Session::option_details`]). Eine Option ohne lesbares Recht,
/// Strike oder vollen Verfall behält ihre Art mit `option: None`: Gezeichnet wird sie
/// nie, aber sie bleibt im Stand, damit der Kern sie als unlesbar sieht
/// (Codex Optionen R3). Fehlt bei einem Derivat der
/// Multiplikator, bleibt er unbekannt (0) statt 1, damit kein Einstand
/// erfunden wird (Codex Optionen R1).
fn holding_of(p: &Position) -> Holding {
    let c = &p.contract;
    let kind = match c.security_type {
        Some(SecurityType::Stock) => HoldingKind::Stock,
        Some(SecurityType::Future) => HoldingKind::Future,
        Some(SecurityType::Index) => HoldingKind::Index,
        Some(SecurityType::Option) => HoldingKind::Option,
        Some(SecurityType::FuturesOption) => HoldingKind::FutureOption,
        _ => HoldingKind::Other,
    };
    let option = match (kind, c.right, c.strike, last_trade_date(c)) {
        (
            HoldingKind::Option | HoldingKind::FutureOption,
            Some(right),
            Some(strike),
            Some(expiry),
        ) => Some(OptionTerms {
            right: match right {
                OptionRight::Put => Right::Put,
                OptionRight::Call => Right::Call,
            },
            strike,
            expiry,
        }),
        _ => None,
    };
    Holding {
        trading_class: trading_class_of(&c.trading_class),
        con_id: i64::from(c.contract_id),
        kind,
        symbol: c.symbol.0.to_ascii_uppercase(),
        currency: c.currency.0.to_ascii_uppercase(),
        quantity: p.position,
        avg_cost: p.average_cost,
        multiplier: positive(c.multiplier).unwrap_or(match kind {
            HoldingKind::Stock | HoldingKind::Index => 1.0,
            _ => 0.0,
        }),
        option,
        underlying: None,
        exchange: None,
    }
}

/// Ergebnis der Abbildung von IB-Kerzen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MappedBars {
    pub bars: Vec<Bar>,
    /// Kerzen, die eine Prüfregel verletzen oder keinen Zeitpunkt haben.
    pub rejected: u32,
}

/// Bildet IB-Kerzen auf `kw-core` ab. Fehlende OHLC-Felder kommen von
/// `ibapi` als 0 (`market_data/historical/common/decoders.rs`) und
/// fallen durch die Prüfregel „> 0“. Tages- und Wochenkerzen tragen nur ein
/// Datum: Ihre Zeit ist Mitternacht dieses Tages in der Börsenzeitzone
/// `zone`; ohne Zone werden sie abgewiesen. Eine Wochenkerze datiert IB auf
/// ihren letzten Handelstag, die laufende Woche auf den jüngsten; sie liegt
/// deshalb auf dem Montag ihrer Woche, damit ihre Zeit während der Woche
/// gleich bleibt (eigener Befund am Live-Abruf). Ihr Schluss ist bei Futures das
/// Settlement, und das kann außerhalb von Hoch und Tief des Handels liegen:
/// Dann reicht der Docht bis zum Settlement, statt dass die Kerze fehlt
/// (Codex Laufzeiten R1).
pub fn map_bars(
    bars: &[IbBar],
    bar_size: BarSize,
    zone: Option<&jiff::tz::TimeZone>,
) -> MappedBars {
    let mut out = MappedBars::default();
    for b in bars {
        let (time, dated) = match b.date {
            BarTimestamp::DateTime(t) => (Some(t.unix_timestamp()), false),
            BarTimestamp::Date(d) => {
                let day = if bar_size == BarSize::W1 {
                    monday(d)
                } else {
                    Some(d)
                };
                (day.zip(zone).and_then(|(d, z)| midnight(d, z)), true)
            }
        };
        let Some(time) = time else {
            out.rejected += 1;
            continue;
        };
        let mut bar = Bar {
            time,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            // Ohne Handelsdaten fehlt das Volumen (etwa bei Indizes).
            volume: b.volume.map_or(0.0, clean_volume),
        };
        if dated {
            // `max`/`min` übergehen NaN; die Prüfregel weist es danach ab.
            bar.high = bar.high.max(bar.open).max(bar.close);
            bar.low = bar.low.min(bar.open).min(bar.close);
        }
        if bar.validate().is_ok() {
            out.bars.push(bar);
        } else {
            out.rejected += 1;
        }
    }
    out
}

/// Montag der Woche von `d`.
fn monday(d: time::Date) -> Option<time::Date> {
    d.checked_sub(time::Duration::days(i64::from(
        d.weekday().number_days_from_monday(),
    )))
}

/// Mitternacht von `d` in `zone` als Unix-Sekunden.
fn midnight(d: time::Date, zone: &jiff::tz::TimeZone) -> Option<i64> {
    let start = to_jiff_date(d)?.at(0, 0, 0, 0);
    Some(zone.to_timestamp(start).ok()?.as_second())
}

/// Abbildung plus Prüfung der Reihe (streng steigende Zeiten). Eine leere
/// Antwort ist eine gültige, leere Reihe; ob sie reicht, entscheidet der Aufrufer.
pub fn to_history(
    bar_size: BarSize,
    bars: &[IbBar],
    zone: Option<&jiff::tz::TimeZone>,
) -> Result<History, IbError> {
    let mapped = map_bars(bars, bar_size, zone);
    let series = Series::new(bar_size, mapped.bars).map_err(|e| IbError::Data(e.to_string()))?;
    let from = series.bars().first().map_or(0, |b| b.time);
    let to = series.bars().last().map_or(from, |b| b.time);
    Ok(History {
        series,
        span: Span { from, to },
        rejected: mapped.rejected,
    })
}

/// Handelszeiten des Instruments aus seinen Kontraktdetails.
pub fn market_hours(
    instrument: &Instrument,
    details: &[ContractDetails],
    use_rth: bool,
) -> Result<MarketHours, IbError> {
    let d = details
        .iter()
        .find(|d| i64::from(d.contract.contract_id) == instrument.con_id)
        .ok_or_else(|| IbError::Data("Kontraktdetails ohne diese conId".into()))?;
    let zone = exchange_zone(&d.time_zone_id)
        .ok_or_else(|| IbError::Data(format!("Zeitzone {:?} unbekannt", d.time_zone_id)))?;
    let entries = if use_rth {
        &d.liquid_hours
    } else {
        &d.trading_hours
    };
    MarketHours::parse(entries, &zone).map_err(|e| IbError::Data(format!("Handelszeiten: {e}")))
}

/// IB-Handelszeitplan → `kw-core`.
pub fn map_schedule(s: &Schedule) -> TradingSchedule {
    TradingSchedule {
        time_zone: s.time_zone.clone(),
        sessions: s
            .sessions
            .iter()
            .filter_map(|x| {
                Some(KwSession {
                    ref_date: to_jiff_date(x.reference)?,
                    start: x.start.unix_timestamp(),
                    end: x.end.unix_timestamp(),
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    /// Verfall wie aus einer Antwort der TWS: Tag, Monat oder leer.
    fn expiry(text: &str) -> Option<Expiry> {
        (!text.is_empty()).then(|| text.parse().unwrap())
    }

    fn ib_bar(t: i64, o: f64, h: f64, l: f64, c: f64) -> IbBar {
        IbBar {
            date: BarTimestamp::DateTime(OffsetDateTime::from_unix_timestamp(t).unwrap()),
            open: o,
            high: h,
            low: l,
            close: c,
            volume: Some(0.0),
            wap: Some(0.0),
            count: None,
        }
    }

    #[test]
    fn bar_size_maps_to_ib_wire_strings() {
        let expected = [
            (BarSize::M1, "1 min"),
            (BarSize::M5, "5 mins"),
            (BarSize::M15, "15 mins"),
            (BarSize::M30, "30 mins"),
            (BarSize::H1, "1 hour"),
            (BarSize::H4, "4 hours"),
            (BarSize::D1, "1 day"),
            (BarSize::W1, "1 week"),
        ];
        for (size, wire) in expected {
            assert_eq!(ib_bar_size(size).to_string(), wire, "{size}");
        }
        // Vom Text der Kommandozeile bis zum Draht
        for (cli, wire) in [
            ("1m", "1 min"),
            ("5m", "5 mins"),
            ("15m", "15 mins"),
            ("1h", "1 hour"),
        ] {
            assert_eq!(ib_bar_size(cli.parse().unwrap()).to_string(), wire, "{cli}");
        }
    }

    #[test]
    fn default_durations_match_plan() {
        let got: Vec<String> = BarSize::ALL
            .iter()
            .map(|&s| default_duration(s).to_string())
            .collect();
        assert_eq!(
            got,
            ["2 D", "10 D", "20 D", "2 M", "3 M", "1 Y", "5 Y", "10 Y"]
        );
        // Die kürzeren für den Hintergrund sind wirklich kürzer.
        let short: Vec<String> = BarSize::ALL
            .iter()
            .map(|&s| short_duration(s).to_string())
            .collect();
        assert_eq!(
            short,
            ["1 D", "4 D", "8 D", "1 M", "1 M", "4 M", "2 Y", "4 Y"]
        );
    }

    #[test]
    fn mapping_keeps_valid_bars() {
        let m = map_bars(
            &[
                ib_bar(1_800_000_000, 10.0, 11.0, 9.5, 10.5),
                ib_bar(1_800_000_300, 10.5, 10.5, 10.5, 10.5),
            ],
            BarSize::M5,
            None,
        );
        assert_eq!(m.rejected, 0);
        assert_eq!(
            m.bars,
            [
                Bar {
                    time: 1_800_000_000,
                    open: 10.0,
                    high: 11.0,
                    low: 9.5,
                    close: 10.5,
                    volume: 0.0,
                },
                Bar {
                    time: 1_800_000_300,
                    open: 10.5,
                    high: 10.5,
                    low: 10.5,
                    close: 10.5,
                    volume: 0.0,
                },
            ]
        );
    }

    #[test]
    fn volume_is_taken_over_and_unknown_volume_is_zero() {
        let mut a = ib_bar(1_800_000_000, 10.0, 11.0, 9.5, 10.5);
        a.volume = Some(1234.0);
        let mut b = ib_bar(1_800_000_300, 10.5, 10.5, 10.5, 10.5);
        b.volume = None;
        let m = map_bars(&[a, b], BarSize::M5, None);
        assert_eq!(m.rejected, 0);
        assert_eq!(m.bars[0].volume, 1234.0);
        assert_eq!(m.bars[1].volume, 0.0, "IB meldet kein Volumen als -1");
    }

    #[test]
    fn missing_fields_as_zero_are_rejected_and_counted() {
        // So kommt eine Kerze an, wenn TWS OHLC-Felder weglässt.
        let m = map_bars(
            &[
                ib_bar(1, 0.0, 0.0, 0.0, 0.0),
                ib_bar(2, 10.0, 11.0, 0.0, 10.5),
                ib_bar(3, 10.0, 11.0, 9.0, 10.5),
                ib_bar(4, f64::NAN, 11.0, 9.0, 10.5),
            ],
            BarSize::M5,
            None,
        );
        assert_eq!(m.rejected, 3);
        assert_eq!(m.bars.len(), 1);
        assert_eq!(m.bars[0].time, 3);
    }

    #[test]
    fn empty_answer_maps_to_empty() {
        assert_eq!(map_bars(&[], BarSize::M5, None), MappedBars::default());
    }

    #[test]
    fn dated_bars_start_at_midnight_of_the_exchange() {
        let mut b = ib_bar(0, 10.0, 11.0, 9.0, 10.0);
        b.date = BarTimestamp::Date(
            time::Date::from_calendar_date(2026, time::Month::November, 27).unwrap(),
        );
        // Ohne Zone kein Zeitpunkt.
        assert_eq!(
            map_bars(std::slice::from_ref(&b), BarSize::D1, None),
            MappedBars {
                bars: vec![],
                rejected: 1
            }
        );
        let chicago = jiff::tz::TimeZone::get("America/Chicago").unwrap();
        let m = map_bars(&[b], BarSize::D1, Some(&chicago));
        assert_eq!(m.rejected, 0);
        // 27.11.2026 00:00 CST = 06:00 UTC.
        let want = jiff::tz::TimeZone::UTC
            .to_timestamp(jiff::civil::date(2026, 11, 27).at(6, 0, 0, 0))
            .unwrap()
            .as_second();
        assert_eq!(m.bars[0].time, want);
        // Eine Uhrzeit bleibt, wie sie ist, auch mit Zone.
        let t = ib_bar(1_800_000_000, 10.0, 11.0, 9.0, 10.0);
        assert_eq!(
            map_bars(&[t], BarSize::M5, Some(&chicago)).bars[0].time,
            1_800_000_000
        );
    }

    #[test]
    fn a_week_starts_on_monday_whatever_day_ib_names() {
        let chicago = jiff::tz::TimeZone::get("America/Chicago").unwrap();
        let on = |day: u8| {
            let mut b = ib_bar(0, 10.0, 11.0, 9.0, 10.0);
            b.date = BarTimestamp::Date(
                time::Date::from_calendar_date(2026, time::Month::November, day).unwrap(),
            );
            b
        };
        // Fertige Woche am Freitag, eine mit Feiertag am Mittwoch, die
        // laufende am Dienstag: immer Montag 00:00 der Woche.
        let m = map_bars(&[on(13), on(18), on(24)], BarSize::W1, Some(&chicago));
        let midnight = |day: i8| {
            chicago
                .to_timestamp(jiff::civil::date(2026, 11, day).at(0, 0, 0, 0))
                .unwrap()
                .as_second()
        };
        let times: Vec<i64> = m.bars.iter().map(|b| b.time).collect();
        assert_eq!(times, [midnight(9), midnight(16), midnight(23)]);
        // Eine Tageskerze bleibt an ihrem Tag.
        let d = map_bars(&[on(25)], BarSize::D1, Some(&chicago));
        assert_eq!(d.bars[0].time, midnight(25));
    }

    #[test]
    fn a_settlement_outside_the_range_stretches_the_wick() {
        let day = |o, h, l, c| {
            let mut b = ib_bar(0, o, h, l, c);
            b.date = BarTimestamp::Date(
                time::Date::from_calendar_date(2026, time::Month::November, 27).unwrap(),
            );
            b
        };
        let chicago = jiff::tz::TimeZone::get("America/Chicago").unwrap();
        // Settlement über dem Hoch und unter dem Tief: Die Kerze bleibt.
        let m = map_bars(
            &[day(10.0, 11.0, 9.0, 11.5), day(10.0, 11.0, 9.0, 8.75)],
            BarSize::D1,
            Some(&chicago),
        );
        assert_eq!(m.rejected, 0);
        let hl: Vec<(f64, f64, f64)> = m.bars.iter().map(|b| (b.high, b.low, b.close)).collect();
        assert_eq!(hl, [(11.5, 9.0, 11.5), (11.0, 8.75, 8.75)]);
        // Fehlende oder kaputte Preise bleiben abgewiesen.
        for bad in [
            day(10.0, 11.0, 9.0, 0.0),
            day(10.0, 11.0, 9.0, f64::NAN),
            day(10.0, 11.0, 0.0, 10.0),
        ] {
            assert_eq!(map_bars(&[bad], BarSize::D1, Some(&chicago)).rejected, 1);
        }
        // Mit Uhrzeit gilt die Prüfregel unverändert.
        assert_eq!(
            map_bars(
                &[ib_bar(1_800_000_000, 10.0, 11.0, 9.0, 11.5)],
                BarSize::M5,
                None
            )
            .rejected,
            1
        );
    }

    #[test]
    fn last_trade_date_from_both_fields() {
        let mut c = Contract {
            last_trade_date: Some(
                time::Date::from_calendar_date(2026, time::Month::December, 16).unwrap(),
            ),
            ..Default::default()
        };
        assert_eq!(last_trade_date(&c), Some(jiff::civil::date(2026, 12, 16)));
        c.last_trade_date = None;
        c.last_trade_date_or_contract_month = expiry("20261218");
        assert_eq!(last_trade_date(&c), Some(jiff::civil::date(2026, 12, 18)));
        c.last_trade_date_or_contract_month = expiry("202612");
        assert_eq!(last_trade_date(&c), None);
    }

    #[test]
    fn positions_keep_contract_quantity_and_cost_only() {
        let contract = Contract {
            contract_id: 123,
            symbol: Symbol::from("spy"),
            security_type: Some(SecurityType::Option),
            last_trade_date_or_contract_month: expiry("20261219"),
            strike: Some(540.0),
            right: Some(OptionRight::Put),
            multiplier: Some(100.0),
            trading_class: "SPY".into(),
            currency: ibapi::contracts::Currency::from("usd"),
            ..Default::default()
        };
        let p = Position {
            contract,
            position: -2.0,
            average_cost: 235.0,
            ..Default::default()
        };
        let h = holding_of(&p);
        assert_eq!(h.con_id, 123);
        assert_eq!(h.kind, HoldingKind::Option);
        assert_eq!(h.symbol, "SPY");
        assert_eq!(h.currency, "USD");
        assert_eq!((h.quantity, h.avg_cost, h.multiplier), (-2.0, 235.0, 100.0));
        assert_eq!(
            h.option,
            Some(OptionTerms {
                right: Right::Put,
                strike: 540.0,
                expiry: jiff::civil::date(2026, 12, 19),
            })
        );
        assert_eq!(h.underlying, None);
        assert_eq!(h.trading_class.as_deref(), Some("SPY"));
        // Handelsklasse: getrennt nach Klasse, leer heißt unbekannt.
        let mut weekly = p.clone();
        weekly.contract.trading_class = " SPXW ".into();
        assert_eq!(holding_of(&weekly).trading_class.as_deref(), Some("SPXW"));
        weekly.contract.trading_class = "  ".into();
        assert_eq!(holding_of(&weekly).trading_class, None);
        // Kennung des Kontos: gleich je Lauf, nicht die Nummer selbst.
        let keys = AccountKeys::new();
        assert_eq!(keys.key(&p), keys.key(&p));
        // Option ohne vollen Verfall oder ohne Recht: unlesbar, aber mit
        // Art, Symbol, Klasse und Multiplikator. Aktie: Multiplikator 1.
        let mut no_expiry = p.clone();
        no_expiry.contract.last_trade_date_or_contract_month = expiry("202612");
        let mut no_right = p.clone();
        no_right.contract.right = None;
        no_right.contract.security_type = Some(SecurityType::FuturesOption);
        for (broken, kind) in [
            (no_expiry, HoldingKind::Option),
            (no_right, HoldingKind::FutureOption),
        ] {
            let u = holding_of(&broken);
            assert_eq!((u.kind, u.option), (kind, None));
            assert_eq!(
                (u.symbol.as_str(), u.trading_class.as_deref(), u.multiplier),
                ("SPY", Some("SPY"), 100.0)
            );
            assert_eq!((u.quantity, u.con_id), (-2.0, 123));
        }
        let mut stock = p.clone();
        stock.contract.security_type = Some(SecurityType::Stock);
        stock.contract.multiplier = None;
        let s = holding_of(&stock);
        assert_eq!(
            (s.kind, s.multiplier, s.option),
            (HoldingKind::Stock, 1.0, None)
        );
        let mut fop = p.clone();
        fop.contract.security_type = Some(SecurityType::FuturesOption);
        assert_eq!(holding_of(&fop).kind, HoldingKind::FutureOption);
        // Derivat ohne Multiplikator: unbekannt, kein erfundener Einstand.
        let mut future = p;
        future.contract.security_type = Some(SecurityType::Future);
        future.contract.multiplier = None;
        let f = holding_of(&future);
        assert_eq!(
            (f.kind, f.multiplier, f.unit_cost()),
            (HoldingKind::Future, 0.0, None)
        );
    }

    #[test]
    fn option_details_take_underlying_real_expiry_and_multiplier() {
        let d = ContractDetails::default();
        let mut e = ContractDetails {
            underlying_contract_id: 13_455_763,
            real_expiration_date: expiry("20261216"),
            ..Default::default()
        };
        e.contract.multiplier = Some(100.0);
        e.contract.trading_class = "XYZW".into();
        // `Contract::default()` nennt SMART; `ibapi` dekodiert eine fehlende
        // Börse aber leer, deshalb hier ausdrücklich.
        e.contract.security_type = Some(SecurityType::Option);
        e.contract.exchange = Exchange::from("CBOE");
        e.valid_exchanges = vec!["SMART".into(), "CBOE".into()];
        let first_without = option_details_of(&[d, e.clone()]);
        assert_eq!(first_without.underlying, Some(13_455_763));
        let details = option_details_of(&[e]);
        assert_eq!(
            details,
            OptionDetails {
                underlying: Some(13_455_763),
                expiry: Some(jiff::civil::date(2026, 12, 16)),
                multiplier: Some(100.0),
                exchange: Some("SMART".into()),
                trading_class: Some("XYZW".into()),
            }
        );
        assert_eq!(option_details_of(&[]), OptionDetails::default());
        assert_eq!(yyyymmdd("2026121"), None);
        assert_eq!(
            yyyymmdd("20261219 16:00 US/Eastern"),
            Some(jiff::civil::date(2026, 12, 19))
        );
        assert_eq!(positive(None), None);
        assert_eq!(positive(Some(0.0)), None);
        assert_eq!(positive(Some(f64::NAN)), None);
        assert_eq!(positive(Some(50.0)), Some(50.0));
    }

    #[test]
    fn the_exchange_of_an_option_comes_from_its_details() {
        let option = |sec_type: SecurityType, own: &str, valid: &[&str]| {
            let mut d = ContractDetails::default();
            d.contract.security_type = Some(sec_type);
            d.contract.exchange = Exchange::from(own);
            d.valid_exchanges = valid.iter().map(|x| (*x).to_owned()).collect();
            d
        };
        // Option auf ETF oder Index: SMART, wenn gültig, sonst die eigene.
        let etf = option(SecurityType::Option, "CBOE", &["SMART", "AMEX", "CBOE"]);
        assert_eq!(option_exchange(&etf).as_deref(), Some("SMART"));
        let lower = option(SecurityType::Option, "CBOE", &[" smart "]);
        assert_eq!(option_exchange(&lower).as_deref(), Some("SMART"));
        let index = option(SecurityType::Option, "CBOE", &["CBOE"]);
        assert_eq!(option_exchange(&index).as_deref(), Some("CBOE"));
        // Option auf Future: immer die eigene Börse, auch wenn SMART dabei ist.
        let fop = option(SecurityType::FuturesOption, "CME", &["CME", "SMART"]);
        assert_eq!(option_exchange(&fop).as_deref(), Some("CME"));
        let fop = option(SecurityType::FuturesOption, "CBOT", &[]);
        assert_eq!(option_exchange(&fop).as_deref(), Some("CBOT"));
        // Keine Angabe: unbekannt.
        assert_eq!(
            option_exchange(&option(SecurityType::Option, "", &[])),
            None
        );
        assert_eq!(
            option_exchange(&option(SecurityType::FuturesOption, " ", &["SMART"])),
            None
        );
        // Über die Details der ersten Antwort.
        let mut first = option(SecurityType::Option, "CBOE", &["SMART"]);
        first.underlying_contract_id = 7;
        let d = option_details_of(&[first, option(SecurityType::Option, "AMEX", &[])]);
        assert_eq!(d.exchange.as_deref(), Some("SMART"));
        assert_eq!(d.underlying, Some(7));
    }

    #[test]
    fn an_option_quote_asks_with_con_id_kind_and_exchange_only() {
        let c = option_contract(123, HoldingKind::Option, "SMART").unwrap();
        assert_eq!(c.contract_id, 123);
        assert_eq!(c.security_type, Some(SecurityType::Option));
        assert_eq!(c.exchange.to_string(), "SMART");
        // Ohne Währung und Symbol: `ibapi` lässt sie auf dem Draht weg.
        assert_eq!(c.currency.to_string(), "");
        assert_eq!(c.symbol.to_string(), "");
        assert_eq!(c.primary_exchange.to_string(), "");
        assert!(!c.include_expired);
        let f = option_contract(456, HoldingKind::FutureOption, " CME ").unwrap();
        assert_eq!(f.security_type, Some(SecurityType::FuturesOption));
        assert_eq!(f.exchange.to_string(), "CME");
        // Scheitert vor dem Senden: ungültige conId, leere Börse, keine Option.
        assert!(matches!(
            option_contract(0, HoldingKind::Option, "SMART"),
            Err(IbError::InvalidConId(0))
        ));
        assert!(matches!(
            option_contract(i64::from(i32::MAX) + 1, HoldingKind::Option, "SMART"),
            Err(IbError::InvalidConId(_))
        ));
        assert!(matches!(
            option_contract(1, HoldingKind::Option, " "),
            Err(IbError::Data(_))
        ));
        for kind in [
            HoldingKind::Stock,
            HoldingKind::Future,
            HoldingKind::Index,
            HoldingKind::Other,
        ] {
            assert!(matches!(
                option_contract(1, kind, "SMART"),
                Err(IbError::Data(_))
            ));
        }
    }

    #[test]
    fn global_notices_about_accounts_lose_their_text() {
        let n = |message: &str| Notice {
            request_id: None,
            code: 2100,
            message: message.into(),
            error_time: None,
            advanced_order_reject_json: None,
        };
        assert_eq!(
            without_account(n("Unsubscribed from Account data X")).message,
            ""
        );
        assert_eq!(
            without_account(n("Market data farm connection is OK")).message,
            "Market data farm connection is OK"
        );
        assert_eq!(without_account(n("x")).code, 2100);
    }

    #[test]
    fn tws_notices_about_positions_lose_their_text() {
        let e = IbError::Tws {
            class: ErrorClass::Contract,
            code: 321,
            message: "Text mit Konto".into(),
        };
        assert!(!without_text(e).to_string().contains("Konto"));
    }

    #[test]
    fn early_accepts_the_overnight_alias_and_keeps_the_requested_route() {
        let spec = InstrumentSpec::parse("TEST", Some("early"));
        let (symbol, q) = spec.query();
        let mut d = ContractDetails {
            contract: query_contract(&symbol, &q).unwrap(),
            ..Default::default()
        };
        assert_eq!(d.contract.exchange.0, "EARLY");
        d.contract.contract_id = 42;
        d.contract.primary_exchange = Exchange::from("NASDAQ");
        d.min_tick = 0.01;
        d.time_zone_id = "US/Eastern".into();
        d.trading_hours = vec!["".into(), "20261218:2000-20261220:2100".into()];
        let now = "2026-12-20T08:00:00Z".parse().unwrap();
        for exchange in ["EARLY", "OVERNIGHT"] {
            d.contract.exchange = Exchange::from(exchange);
            let stock =
                resolve_candidates(&spec, &[candidate_from_details(&d)], None, now).unwrap();
            assert!(stock.is_early());
            assert!(!stock.supports_us_eth());
            assert_eq!(stock.primary_exchange.as_deref(), Some("NASDAQ"));
            assert!(stock.hours_for(false).unwrap().is_covered(now.as_second()));
            assert_eq!(con_id_contract(&stock, false).unwrap().exchange.0, "EARLY");
            assert_eq!(con_id_contract(&stock, true).unwrap().exchange.0, "EARLY");
        }
        d.contract.exchange = Exchange::from("SMART");
        let list = [candidate_from_details(&d)];
        assert!(resolve_candidates(&spec, &list, None, now).is_err());
        let normal = InstrumentSpec::parse("TEST", Some("NASDAQ"));
        assert_eq!(normal.query().1.exchange, "SMART");
        assert!(
            !resolve_candidates(&normal, &list, None, now)
                .unwrap()
                .is_early()
        );
    }

    #[test]
    fn details_map_to_candidate() {
        let mut d = ContractDetails::default();
        d.contract.contract_id = 42;
        d.contract.security_type = Some(SecurityType::Future);
        d.contract.symbol = Symbol::from("VIX");
        d.contract.local_symbol = "VXZ6".into();
        d.contract.exchange = Exchange::from("CFE");
        d.contract.trading_class = "VX".into();
        d.contract.multiplier = Some(1000.0);
        d.contract.last_trade_date_or_contract_month = expiry("20261216");
        d.contract_month = expiry("202612");
        d.min_tick = 0.05;
        d.time_zone_id = "US/Central".into();
        let c = candidate_from_details(&d);
        assert_eq!(c.con_id, 42);
        assert_eq!(c.sec_type, "FUT");
        assert_eq!(c.symbol, "VIX");
        assert_eq!(c.last_trade_date, Some(jiff::civil::date(2026, 12, 16)));
        assert_eq!(c.contract_month, "202612");
    }

    #[test]
    fn market_hours_come_from_the_details_of_this_con_id() {
        let inst = Candidate {
            con_id: 756733,
            sec_type: "STK".into(),
            symbol: "SPY".into(),
            local_symbol: "SPY".into(),
            exchange: "SMART".into(),
            primary_exchange: "ARCA".into(),
            currency: "USD".into(),
            trading_class: "SPY".into(),
            multiplier: String::new(),
            contract_month: String::new(),
            last_trade_date: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            liquid_hours: None,
            trading_hours: None,
        }
        .to_instrument(InstrumentKind::Stock);
        let mut other = ContractDetails::default();
        other.contract.contract_id = 1;
        let mut d = ContractDetails::default();
        d.contract.contract_id = 756733;
        d.time_zone_id = "US/Eastern".into();
        d.liquid_hours = vec!["20261130:0930-20261130:1600".into()];
        d.trading_hours = vec!["20261130:0400-20261130:2000".into()];
        let details = [other, d];
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        let rth = market_hours(&inst, &details, true).unwrap();
        let full = market_hours(&inst, &details, false).unwrap();
        // 09:00 New York = 14:00 UTC: regulär zu, mit Vor- und Nachbörse offen.
        assert_eq!(
            rth.status(at("2026-11-30T14:00:00Z")),
            kw_core::MarketStatus::Closed
        );
        assert_eq!(
            full.status(at("2026-11-30T14:00:00Z")),
            kw_core::MarketStatus::Open
        );
        let mut missing = inst.clone();
        missing.con_id = 2;
        assert!(market_hours(&missing, &details, true).is_err());
    }

    #[test]
    fn history_key_distinguishes_requests() {
        let candidate = Candidate {
            con_id: 1,
            sec_type: "STK".into(),
            symbol: "XYZ".into(),
            local_symbol: "XYZ".into(),
            exchange: "SMART".into(),
            primary_exchange: "ARCA".into(),
            currency: "USD".into(),
            trading_class: "XYZ".into(),
            multiplier: String::new(),
            contract_month: String::new(),
            last_trade_date: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            liquid_hours: None,
            trading_hours: None,
        };
        let a = HistoryRequest {
            instrument: candidate.to_instrument(InstrumentKind::Stock),
            bar_size: BarSize::M5,
            use_rth: true,
            duration: IbDuration::days(10),
            end: None,
        };
        let b = HistoryRequest {
            bar_size: BarSize::M15,
            ..a.clone()
        };
        assert_ne!(a.key(), b.key());
        assert_eq!(a.key(), a.clone().key());
    }

    fn vx(local: &str, class: &str, month: &str, last: jiff::civil::Date, id: i64) -> Candidate {
        Candidate {
            con_id: id,
            sec_type: "FUT".into(),
            symbol: "VIX".into(),
            local_symbol: local.into(),
            exchange: "CFE".into(),
            primary_exchange: String::new(),
            currency: "USD".into(),
            trading_class: class.into(),
            multiplier: "1000".into(),
            contract_month: month.into(),
            last_trade_date: Some(last),
            min_tick: 0.05,
            time_zone: "US/Central".into(),
            liquid_hours: None,
            trading_hours: None,
        }
    }

    #[test]
    fn resolve_normalizes_time_zone_and_checks_con_id() {
        use jiff::civil::date;
        let spec = InstrumentSpec::parse("VX", None);
        let list = [
            vx("VXZ6", "VX", "202612", date(2026, 12, 16), 866_999_753),
            vx("VXF7", "VX", "202701", date(2027, 1, 20), 875_284_917),
        ];
        let now: Timestamp = "2026-11-30T07:00:00Z".parse().unwrap();
        let inst = resolve_candidates(&spec, &list, None, now).unwrap();
        assert_eq!(inst.local_symbol, "VXZ6");
        assert_eq!(inst.time_zone, "America/Chicago");

        let mut bad = list.clone();
        bad[0].time_zone = "Mars/Olympus".into();
        assert!(matches!(
            resolve_candidates(&spec, &bad, None, now),
            Err(ResolveError::TimeZone(_))
        ));
        let mut bad = list.clone();
        bad[0].con_id = 0;
        assert!(matches!(
            resolve_candidates(&spec, &bad, None, now),
            Err(ResolveError::Ib(IbError::InvalidConId(0)))
        ));
        let mut bad = list;
        bad[0].con_id = i64::from(i32::MAX) + 1;
        assert!(resolve_candidates(&spec, &bad, None, now).is_err());
    }

    #[test]
    fn lookup_crossing_the_cutoff_uses_the_time_after_the_answer() {
        // Die Suche beginnt 07:59:59 Chicago, die Antwort kommt 08:00:01: die Wahl
        // nutzt den Zeitpunkt nach der Antwort und nimmt VXF7.
        use jiff::civil::date;
        let spec = InstrumentSpec::parse("VX", None);
        let list = [
            vx("VXZ6", "VX", "202612", date(2026, 12, 16), 1),
            vx("VXF7", "VX", "202701", date(2027, 1, 20), 2),
        ];
        let answered: Timestamp = "2026-12-16T14:00:01Z".parse().unwrap();
        assert_eq!(
            resolve_candidates(&spec, &list, None, answered)
                .unwrap()
                .local_symbol,
            "VXF7"
        );
    }

    #[test]
    fn the_shorter_fallback_only_ever_shortens() {
        assert_eq!(nominal_seconds(IbDuration::days(2)), Some(2 * 86_400));
        assert_eq!(nominal_seconds(IbDuration::weeks(4)), Some(28 * 86_400));
        assert_eq!(nominal_seconds(IbDuration::seconds(90)), Some(90));
        // Volle Längen werden kürzer.
        for size in BarSize::ALL {
            assert!(
                shortens(default_duration(size), short_duration(size)),
                "{size}"
            );
        }
        // Kurze Abfragen am Roll nicht: 10 D in Tagen nicht auf 2 Y, 4 W in
        // Wochen nicht auf 4 Y, 2 D in Stunden nicht auf 1 M. Nur 2 D in
        // Minuten wird wirklich kürzer (1 D).
        assert!(!shortens(IbDuration::days(10), short_duration(BarSize::D1)));
        assert!(!shortens(IbDuration::weeks(4), short_duration(BarSize::W1)));
        assert!(!shortens(IbDuration::days(2), short_duration(BarSize::H1)));
        assert!(shortens(IbDuration::days(2), short_duration(BarSize::M1)));
        // Die Wiederholung nennt ihre Dauer; ohne Wiederholung keine.
        let future = vx("VXZ6", "VX", "202612", jiff::civil::date(2026, 12, 16), 1)
            .to_instrument(InstrumentKind::Future);
        let request = |bar_size, duration| HistoryRequest {
            instrument: future.clone(),
            bar_size,
            use_rth: false,
            duration,
            end: None,
        };
        assert_eq!(
            shorter_retry(&request(BarSize::M5, IbDuration::days(10))),
            Some(IbDuration::days(4))
        );
        assert_eq!(
            shorter_retry(&request(BarSize::H1, IbDuration::days(2))),
            None
        );
    }

    #[test]
    fn con_id_contract_carries_kind_exchange_currency() {
        let inst = vx(
            "VXZ6",
            "VX",
            "202612",
            jiff::civil::date(2026, 12, 16),
            866_999_753,
        )
        .to_instrument(InstrumentKind::Future);
        let c = con_id_contract(&inst, false).unwrap();
        assert_eq!(c.contract_id, 866_999_753);
        assert!(!c.include_expired);
        assert!(con_id_contract(&inst, true).unwrap().include_expired);
        assert_eq!(c.security_type, Some(SecurityType::Future));
        assert_eq!(c.exchange.0, "CFE");
        assert_eq!(c.currency.0, "USD");
    }

    #[test]
    fn history_rejects_duplicate_times_and_allows_empty() {
        let dup = [
            ib_bar(600, 10.0, 11.0, 9.0, 10.0),
            ib_bar(600, 10.0, 11.0, 9.0, 10.0),
        ];
        assert!(matches!(
            to_history(BarSize::M5, &dup, None),
            Err(IbError::Data(_))
        ));
        let h = to_history(
            BarSize::M5,
            &[
                ib_bar(600, 0.0, 0.0, 0.0, 0.0),
                ib_bar(900, 10.0, 11.0, 9.0, 10.0),
            ],
            None,
        )
        .unwrap();
        assert_eq!((h.series.len(), h.rejected), (1, 1));
        assert!(
            to_history(BarSize::M5, &[], None)
                .unwrap()
                .series
                .is_empty()
        );
    }

    #[test]
    fn raw_payloads_never_reach_error_texts() {
        let secret = "PAYLOAD-WITH-FIELDS";
        for e in [
            Error::UnexpectedResponse(secret.into()),
            Error::UnexpectedWireFormat(secret.into()),
            Error::InvalidFrame(secret.into()),
            Error::Parse {
                field: None,
                value: secret.into(),
                reason: secret.into(),
            },
            Error::Parse {
                field: Some("date"),
                value: secret.into(),
                reason: secret.into(),
            },
        ] {
            let text = IbError::from_api(e, "Historie").to_string();
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[test]
    fn only_notices_of_the_tws_leave_the_notice_stream() {
        let notice = Notice {
            request_id: None,
            code: 1101,
            message: "Connectivity restored".into(),
            error_time: None,
            advanced_order_reject_json: None,
        };
        let kept = notice_of(NoticeEvent::Notice(notice)).unwrap();
        assert_eq!((kept.code, kept.message.is_empty()), (1101, false));
        for event in [
            NoticeEvent::Gap(Gap::Reconnected),
            NoticeEvent::DroppedFrame(DroppedFrame::UnknownType { message_id: None }),
        ] {
            assert!(notice_of(event).is_none());
        }
    }

    #[test]
    fn futures_lookups_include_expired_contracts() {
        let (symbol, query) = InstrumentSpec::parse("VX", None).query();
        assert!(query_contract(&symbol, &query).unwrap().include_expired);
        let (symbol, query) = InstrumentSpec::parse("SPY", None).query();
        assert!(!query_contract(&symbol, &query).unwrap().include_expired);
    }

    #[test]
    fn a_con_id_lookup_sends_the_con_id_alone() {
        let spec = InstrumentSpec::parse("#495512563", None);
        let (symbol, query) = spec.query();
        let c = query_contract(&symbol, &query).unwrap();
        assert_eq!(c.contract_id, 495_512_563);
        // Art, Börse, Währung und Symbol als leerer Text: `ibapi` lässt sie
        // auf dem Draht weg.
        assert_eq!(c.security_type, None);
        assert_eq!(c.exchange.to_string(), "");
        assert_eq!(c.currency.to_string(), "");
        assert_eq!(c.symbol.to_string(), "");
        assert!(!c.include_expired);
        assert_eq!(c.primary_exchange.to_string(), "");
        // Ungültige conIds scheitern vor dem Senden.
        for bad in [0, -1, i64::from(i32::MAX) + 1] {
            let (symbol, query) = InstrumentSpec::Contract(bad).query();
            assert!(matches!(
                query_contract(&symbol, &query),
                Err(IbError::InvalidConId(id)) if id == bad
            ));
        }
        // Eigene Spur der Bremse und eigener Schlüssel je conId.
        assert_eq!(contract_key(&spec), "contract:id:495512563");
        assert_eq!(
            crate::throttle::Lane::of(&contract_key(&spec)),
            crate::throttle::Lane::Contract
        );
        assert_eq!(
            contract_key(&InstrumentSpec::parse("SPY", None)),
            "contract:SPY:STK:SMART"
        );
    }

    fn details(
        con_id: i32,
        sec_type: SecurityType,
        exchange: &str,
        last: &str,
        zone: &str,
    ) -> ContractDetails {
        let mut d = ContractDetails::default();
        d.contract.contract_id = con_id;
        d.contract.security_type = Some(sec_type);
        d.contract.symbol = Symbol::from("XYZ");
        d.contract.local_symbol = "XYZ".into();
        d.contract.exchange = Exchange::from(exchange);
        d.contract.primary_exchange = Exchange::from("");
        d.contract.currency = Currency::from("USD");
        d.contract.last_trade_date_or_contract_month = expiry(last);
        d.min_tick = 0.01;
        d.time_zone_id = zone.into();
        d
    }

    #[test]
    fn a_con_id_resolves_to_its_kind_and_trading_hours() {
        let now: Timestamp = "2026-12-01T15:00:00Z".parse().unwrap();
        let resolve = |d: ContractDetails| {
            let id = i64::from(d.contract.contract_id);
            resolve_candidates(
                &InstrumentSpec::Contract(id),
                &[candidate_from_details(&d)],
                None,
                now,
            )
        };
        // Aktie: Börse aus der Antwort wird Primärbörse, gehandelt über SMART,
        // reguläre Handelszeit.
        let stock = resolve(details(7, SecurityType::Stock, "NASDAQ", "", "US/Eastern")).unwrap();
        assert_eq!(stock.kind, InstrumentKind::Stock);
        assert_eq!(stock.exchange, "SMART");
        assert_eq!(stock.primary_exchange.as_deref(), Some("NASDAQ"));
        assert_eq!(stock.time_zone, "America/New_York");
        assert!(crate::worker::use_rth(&stock));
        let index = resolve(details(8, SecurityType::Index, "CBOE", "", "US/Central")).unwrap();
        assert_eq!(index.kind, InstrumentKind::Index);
        assert!(crate::worker::use_rth(&index));
        // Ein Future in Euro ohne Wurzel hier: volle Handelszeit.
        let mut bund = details(
            9,
            SecurityType::Future,
            "EUREX",
            "20261208",
            "Europe/Berlin",
        );
        bund.contract.currency = Currency::from("EUR");
        bund.contract.multiplier = Some(1000.0);
        bund.contract_month = expiry("202612");
        let future = resolve(bund.clone()).unwrap();
        assert_eq!(future.kind, InstrumentKind::Future);
        assert_eq!(
            (future.exchange.as_str(), future.currency.as_str()),
            ("EUREX", "EUR")
        );
        assert!(!crate::worker::use_rth(&future));
        let request = con_id_contract(&future, false).unwrap();
        assert_eq!(request.security_type, Some(SecurityType::Future));
        // Abgelaufen: Fehler, kein anderer Monat.
        let late: Timestamp = "2026-12-09T00:00:00Z".parse().unwrap();
        assert!(matches!(
            resolve_candidates(
                &InstrumentSpec::Contract(9),
                &[candidate_from_details(&bund)],
                None,
                late
            ),
            Err(ResolveError::Select(SelectError::ContractExpired { .. }))
        ));
        // Optionen und Devisen zeigt der Chart nicht.
        assert!(matches!(
            resolve(details(10, SecurityType::Option, "SMART", "20261218", "US/Eastern")),
            Err(ResolveError::Select(SelectError::Unsupported(t))) if t == "OPT"
        ));
        assert!(matches!(
            resolve(details(11, SecurityType::ForexPair, "IDEALPRO", "", "US/Eastern")),
            Err(ResolveError::Select(SelectError::Unsupported(t))) if t == "CASH"
        ));
    }

    /// Treffer der Tickersuche, wie `ibapi` ihn dekodiert.
    fn hit(con_id: i32, security_type: Option<SecurityType>) -> ContractDescription {
        ContractDescription {
            contract: Contract {
                contract_id: con_id,
                symbol: Symbol::from("XYZ"),
                security_type,
                primary_exchange: Exchange::from("NASDAQ"),
                currency: Currency::from("USD"),
                description: "XYZ INC".into(),
                ..Default::default()
            },
            derivative_security_types: vec![SecurityType::Option, SecurityType::Warrant],
        }
    }

    #[test]
    fn search_hits_map_without_ibapi_types() {
        let m = symbol_match(&hit(265_598, Some(SecurityType::Stock)));
        assert_eq!(
            m,
            SymbolMatch {
                con_id: 265_598,
                symbol: "XYZ".into(),
                sec_type: "STK".into(),
                primary_exchange: "NASDAQ".into(),
                currency: "USD".into(),
                description: "XYZ INC".into(),
                derivative_sec_types: vec!["OPT".into(), "WAR".into()],
            }
        );
        assert_eq!(m.spec(), Some(InstrumentSpec::Contract(265_598)));
        // Ohne Art (so dekodiert `ibapi` ein fehlendes Feld), als Option
        // oder Anleihe: kein Chart. Ebenso ohne gültige conId.
        let none = symbol_match(&hit(1, None));
        assert_eq!((none.sec_type.as_str(), none.spec()), ("", None));
        for (t, ok) in [
            (SecurityType::Index, true),
            (SecurityType::Future, true),
            (SecurityType::Option, false),
            (SecurityType::Bond, false),
        ] {
            assert_eq!(symbol_match(&hit(1, Some(t))).spec().is_some(), ok);
        }
        assert_eq!(
            symbol_match(&hit(0, Some(SecurityType::Stock))).spec(),
            None
        );
        assert_eq!(search_key(" aapl "), "contract:search:aapl");
        assert_eq!(
            crate::throttle::Lane::of(&search_key("x")),
            crate::throttle::Lane::Contract
        );
    }

    #[test]
    fn connect_gives_up_at_the_deadline_on_a_silent_server() {
        // Ein Server, der annimmt, aber nie antwortet (hängender Handshake).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let holder = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(3));
            drop(socket);
        });
        let endpoint = Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        };
        let started = Instant::now();
        let result = connect_within(&endpoint, Duration::from_millis(300));
        let took = started.elapsed();
        assert!(
            matches!(result, Err(IbError::ConnectTimeout(_))),
            "{:?}",
            result.err()
        );
        assert!(took < Duration::from_secs(2), "{took:?}");
        holder.join().unwrap();
    }
}
