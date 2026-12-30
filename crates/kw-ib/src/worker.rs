//! Thread je Chart, der die Live-Verbindung hält (Plan S5.1).
//!
//! Der Thread fragt den [`Supervisor`] nach dem nächsten Schritt, führt ihn
//! mit einer [`Session`] aus und meldet das Ergebnis zurück. Alles, was das
//! Fenster braucht, geht als [`LiveEvent`] an den Rückruf des Aufrufers (in
//! der App über `EventLoopProxy`); jedes Datenereignis trägt die Nummer
//! seiner Sitzung, damit das Fenster Daten alter Sitzungen verwerfen kann.
//!
//! - Gelesen wird mit Fristen: das Abo höchstens [`READ_SLICE`] am Stück,
//!   globale Meldungen ohne Warten, Befehle ohne Warten. Ein laufender
//!   Verbindungsversuch wird in denselben kurzen Abständen abgefragt.
//! - Abbau einer Sitzung: Abo abbrechen und trennen in einem abgelösten
//!   Thread, ohne darauf zu warten. Die Bremse geht an die nächste Sitzung.
//! - Schließen ([`Worker::close`] oder Drop): Der Thread endet beim
//!   nächsten Blick auf die Befehle, auch während eines hängenden
//!   Verbindungsversuchs; der Aufrufer wartet nicht darauf.
//! - Ein Snapshot wird vor dem Senden als Reihe geprüft ([`kw_core::Series::new`]);
//!   ist er ungültig, gilt das als Fehler auf dem Abo (Neustart). Mit ihm
//!   geht der Zeitraum, den IB mit `End` meldet ([`Span`]). Das prüft und
//!   verteilt der gemeinsame Stream der Reihe ([`crate::feed`]).
//! - Je Runde erst [`Supervisor::step`], dann Abbau, Zustand und
//!   Sitzungsnummer: `step` beginnt nach der Wartezeit die neue Sitzung,
//!   und ihr Ergebnis muss diese Nummer tragen (Codex und Gemini S5 R1).
//! - Die Bremse ([`crate::throttle::Throttle`]) wird vor dem Auflösen hier
//!   und vor dem Stream im Thread des Streams unterbrechbar abgewartet.
//! - Wechsel ([`Worker::switch`]): anderes Symbol oder andere Kerzengröße
//!   über dieselbe Verbindung. Der Thread übernimmt ihn zwischen zwei
//!   Schritten, bricht das Abo ab und meldet [`LiveEvent::Switched`]; alle
//!   Ereignisse danach gehören zur neuen Anfrage, alle davor zur alten.
//! - Mehrere Charts: Die Verbindung kommt vom [`Hub`], den alle Worker
//!   eines Programms teilen. Charts mit derselben Reihe hängen an einem
//!   Stream ([`Hub::tap`]). Der Abbau einer Sitzung verlässt nur den
//!   eigenen Stream ([`crate::feed::Tap::abandon`]); getrennt wird, wenn
//!   das Lebenszeichen ausbleibt ([`Hub::lost`]), dann für alle Charts.
//! - Cache (Funktion „Leistung“): Sind Instrument und Reihe im Cache des
//!   Hubs, gehen sie beim Start und nach jedem Wechsel sofort ans Fenster
//!   ([`LiveEvent::Cached`]), noch vor der Verbindung. Meldet die TWS den
//!   Kontrakt eines gemerkten Instruments als unbekannt, wird er vergessen
//!   und einmal neu aufgelöst.
//! - Fortlaufend ([`LiveRequest::continuous`], [`crate::continuous`]): Für
//!   eine Futures-Wurzel ohne festen Monat hängt der Chart an der
//!   fortlaufenden Reihe des aktuellen Kontrakts ([`Hub::tap_continuous`]).
//!   Vor dem Stream sorgt der Thread für die Kette (aus dem Hub, aus der
//!   eigenen Auflösung oder eine Kontraktsuche, je Wurzel nur eine zugleich)
//!   und meldet die bekannten Rolls ([`LiveEvent::Rolls`]). Welche Reihe
//!   der Chart tatsächlich zeigt, meldet [`LiveEvent::Series`]; das
//!   Nachladen folgt ihr ([`crate::backfill::OlderRequest::series`]). Mit
//!   `--record` ([`Hub::is_exclusive`]) gilt der rohe Kontrakt.
//! - Aktueller Kontrakt der fortlaufenden Reihe: Die Auflösung liefert den
//!   nächsten nicht abgelaufenen ([`Run::raw`]); der Chart zeigt den, der
//!   nach der Roll-Regel gilt ([`Chain::continuous_front`]), wie das
//!   Nachladen. Zwischen Roll und Verfall ist das schon der nächste. Kommt
//!   der Roll, während der Stream läuft, wechselt der Chart auf den neuen
//!   Kontrakt ([`Run::follow_roll`]); [`LiveEvent::Instrument`] meldet ihn
//!   (Codex R3).
//! - Die Rolls gehen vor jedem Snapshot neu ans Fenster, wenn sich die
//!   bekannten geändert haben: Hat ein anderer Chart derselben Reihe über
//!   einen Roll nachgeladen, enthält der Snapshot dessen Kerzen und der Hub
//!   dessen Versatz (Codex R3).

use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use jiff::Timestamp;
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, Span};

use crate::cache::SeriesKey;
use crate::classify::classify;
use crate::continuous::{Chain, ChainFailure, HubOffsets, adopt_candidates, chain_for, roll_marks};
use crate::feed::{Tap, Tapped};
use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session};
use crate::live::{Fault, Input, Notice, READ_SLICE, Status, Step, Supervisor};
use crate::select::{FutureRoot, InstrumentSpec};
use kw_core::continuous::RollMark;

/// Was der Chart live zeigen soll.
#[derive(Debug, Clone)]
pub struct LiveRequest {
    pub spec: InstrumentSpec,
    /// Futures: Kontraktmonat `JJJJ-MM`; sonst der nächste nicht abgelaufene.
    pub month: Option<String>,
    pub bar_size: BarSize,
    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen (`1m`–`4h`).
    pub extended_hours: bool,
    /// Fortlaufender Chart einer Futures-Wurzel ([`crate::continuous`]);
    /// gilt nur ohne `month` und nicht mit `--record`.
    pub continuous: bool,
}

/// Nur reguläre Handelszeit bei Aktien und Indizes, volle Zeit bei
/// EARLY und Futures (wie `kw-probe fetch`). Die Dauer des Snapshots ist
/// [`default_duration`](crate::ib::default_duration).
pub fn use_rth(instrument: &Instrument) -> bool {
    instrument.kind != InstrumentKind::Future && !instrument.is_early()
}

/// Handelszeit einer Reihe: EARLY und Futures immer voll (`false`), Indizes immer
/// regulär (`true`), US-Aktien/ETFs ([`Instrument::supports_us_eth`]) regulär
/// außer mit Vor-/Nachbörse (`extended_hours`) auf Intraday-Zeiträumen
/// (`1m`–`4h`). Nicht-US-Aktien bleiben stets bei regulärer Handelszeit.
pub fn use_rth_for(instrument: &Instrument, bar_size: BarSize, extended_hours: bool) -> bool {
    use_rth(instrument) && !(extended_hours && !bar_size.is_dated() && instrument.supports_us_eth())
}

/// Ereignis für das Fenster.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// Das Instrument ist aufgelöst (einmal je Lauf).
    Instrument(Box<Instrument>),
    Status(Status),
    /// Kerzen der Reihe aus dem Cache, bis der Snapshot kommt; kommt
    /// höchstens einmal je Start und Wechsel, nach [`Self::Instrument`].
    /// `epoch`: höchstens diese Epoche der Reihe ([`Hub::epoch`]).
    /// `saved_at`: Zeitpunkt der letzten IB-Abfrage (`None` bei älterem Cache).
    Cached {
        bars: Vec<Bar>,
        epoch: u64,
        saved_at: Option<i64>,
    },
    /// Vollständiger, geprüfter Snapshot der Sitzung `session` über den
    /// Zeitraum `span`; `rejected` Kerzen verletzten eine Prüfregel und
    /// fehlen. `epoch` der Reihe ([`Hub::epoch`]): Zeigt der Chart Daten
    /// einer anderen, ersetzt der Snapshot alles (Cache verworfen).
    Snapshot {
        session: u64,
        span: Span,
        bars: Vec<Bar>,
        rejected: u32,
        epoch: u64,
    },
    /// Ab hier gehören alle Ereignisse zum Wechsel `generation`
    /// ([`Worker::switch`]).
    Switched {
        generation: u64,
    },
    /// Update der laufenden Kerze.
    Update {
        session: u64,
        bar: Bar,
    },
    /// Ein Update verletzte eine Prüfregel und fehlt; zählt für
    /// `rejected_bars` der `chart.json` (Codex S5 R1).
    Rejected {
        session: u64,
    },
    /// Reihe, an der der Chart hängt: roh oder fortlaufend
    /// ([`SeriesKey::continuous`]). Kommt je Start und Wechsel, sobald sie
    /// feststeht, vor den Kerzen; wechselt sie (etwa auf den rohen
    /// Kontrakt, weil die Kette unbrauchbar ist), kommt sie neu. Das
    /// Fenster gibt sie dem Nachladen mit
    /// ([`crate::backfill::OlderRequest::series`]).
    ///
    /// `own_from`: fortlaufend der Beginn der Kerzen des aktuellen
    /// Kontrakts ([`crate::continuous::Section::from`]); alles davor ist
    /// zurückgerechnete Historie. Endet die Reihe vor dieser Zeit, hat der
    /// aktuelle Kontrakt noch keine Kerze: Ein Kurs für Alarme und
    /// Preislinie ist das nicht (Codex R3). `None`: alle Kerzen sind eigene.
    Series {
        key: SeriesKey,
        own_from: Option<i64>,
    },
    /// Fortlaufender Chart: Rolls mit bekanntem Versatz, älteste zuerst
    /// ([`crate::continuous::roll_marks`]); ersetzt die bisherigen. Kommt je
    /// Start und Wechsel, sobald die Kette bekannt ist. Weitere bringt das
    /// Nachladen ([`crate::backfill::OlderBars::rolls`]).
    Rolls(Vec<RollMark>),
}

/// Anderes Symbol, andere Kerzengröße oder andere Handelszeit im selben Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    /// Nummer des Wechsels, vom Fenster vergeben und steigend.
    pub generation: u64,
    pub spec: InstrumentSpec,
    /// Futures: Kontraktmonat `JJJJ-MM`; sonst der nächste nicht abgelaufene.
    pub month: Option<String>,
    pub bar_size: BarSize,
    /// Vor-/Nachbörse (`ETH`) für Aktien auf Intraday-Zeiträumen (`1m`–`4h`).
    pub extended_hours: bool,
    /// Fortlaufender Chart ([`LiveRequest::continuous`]).
    pub continuous: bool,
}

enum Command {
    Close,
    Switch(Switch),
}

/// Der Thread einer Live-Verbindung.
pub struct Worker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Startet den Thread an der gemeinsamen Verbindung `hub`. `emit`
    /// bekommt jedes Ereignis; gibt es `false` zurück (Fenster weg), endet
    /// der Thread.
    pub fn start(
        hub: Arc<Hub>,
        request: LiveRequest,
        emit: impl FnMut(LiveEvent) -> bool + Send + 'static,
    ) -> std::io::Result<Worker> {
        let (commands, rx) = crossbeam_channel::unbounded();
        let thread = thread::Builder::new()
            .name("kw-ib-live".into())
            .spawn(move || run(hub, request, rx, emit))?;
        Ok(Worker {
            commands,
            thread: Some(thread),
        })
    }

    /// Wechselt Symbol oder Kerzengröße; die Verbindung bleibt. Das
    /// Fenster erkennt an [`LiveEvent::Switched`] mit derselben Nummer, ab
    /// wann die Ereignisse zur neuen Anfrage gehören.
    pub fn switch(&self, switch: Switch) {
        let _ = self.commands.send(Command::Switch(switch));
    }

    /// Beendet die Verbindung, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }

    /// `true`, sobald der Thread beendet ist (für Tests).
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Eine verbundene Sitzung samt Stream. Der Stream steht vorn: Er fällt
/// vor der Sitzung weg.
struct Conn {
    sub: Option<Tap>,
    session: Session,
    /// Nummer der Verbindung im [`Hub`].
    link: u64,
}

/// Stream verlassen und die Session abgeben, in einem abgelösten Thread.
/// Mit `abandon` (Neustart) nimmt der Stream keine neuen Charts mehr an.
/// Die Verbindung trennt erst, wenn niemand mehr an ihr hängt.
fn teardown(conn: Option<Conn>, abandon: bool) {
    let Some(mut c) = conn else { return };
    if let Some(tap) = c.sub.take()
        && abandon
    {
        tap.abandon();
    }
    let spawned = thread::Builder::new()
        .name("kw-ib-teardown".into())
        .spawn(move || drop(c));
    if let Err(e) = spawned {
        log::warn!("Abbau ohne eigenen Thread nicht möglich: {e}");
    }
}

/// Befehle des Fensters. Ein Wechsel wird gemerkt und zwischen zwei
/// Schritten übernommen; mehrere in Folge zählen nur mit dem letzten.
/// Wartet der Worker auf Daten, wartet er zugleich auf Befehle
/// ([`Self::next`]): Ein Wechsel wirkt sofort, nicht erst nach dem
/// Leseschritt (Funktion „Schneller“).
struct Inbox {
    rx: Receiver<Command>,
    switch: Option<Switch>,
    /// Schließen kam beim Warten auf Daten; gilt für [`Self::closing`].
    closed: bool,
}

/// Ergebnis von [`Inbox::next`].
#[derive(Debug)]
enum Next {
    Item(Tapped),
    /// Frist um oder Stream zu ([`Tap::is_terminated`]).
    Idle,
    /// Ein Befehl ist gemerkt ([`Inbox::closing`], [`Inbox::switch`]).
    Command,
}

/// Warum ein Warten endete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Woke {
    Timeout,
    /// Ein Wechsel ist gekommen: Schritt abbrechen und übernehmen.
    Switch,
    Close,
}

impl Inbox {
    fn new(rx: Receiver<Command>) -> Inbox {
        Inbox {
            rx,
            switch: None,
            closed: false,
        }
    }

    fn take(&mut self, command: Command) -> Woke {
        match command {
            Command::Close => {
                self.closed = true;
                Woke::Close
            }
            Command::Switch(s) => {
                self.switch = Some(s);
                Woke::Switch
            }
        }
    }

    /// `true`, wenn das Fenster schließen will (Befehl oder Kanal zu).
    /// Wechsel werden dabei gemerkt.
    fn closing(&mut self) -> bool {
        if self.closed {
            return true;
        }
        loop {
            match self.rx.try_recv() {
                Ok(c) => {
                    if self.take(c) == Woke::Close {
                        return true;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.closed = true;
                    return true;
                }
                Err(TryRecvError::Empty) => return false,
            }
        }
    }

    /// Wartet höchstens `wait` auf einen Befehl.
    fn wait(&mut self, wait: Duration) -> Woke {
        if self.closing() {
            return Woke::Close;
        }
        if self.switch.is_some() {
            return Woke::Switch;
        }
        match self.rx.recv_timeout(wait) {
            Ok(c) => self.take(c),
            Err(RecvTimeoutError::Disconnected) => {
                self.closed = true;
                Woke::Close
            }
            Err(RecvTimeoutError::Timeout) => Woke::Timeout,
        }
    }

    /// `true`, wenn ein Befehl wartet oder gemerkt ist.
    fn pending(&self) -> bool {
        self.closed || self.switch.is_some() || !self.rx.is_empty()
    }

    /// Nächstes Element von `tap`, höchstens `wait` abgewartet; ein Befehl
    /// beendet das Warten sofort.
    fn next(&mut self, tap: &Tap, wait: Duration) -> Next {
        if self.closing() || self.switch.is_some() {
            return Next::Command;
        }
        crossbeam_channel::select! {
            recv(self.rx) -> c => {
                match c {
                    Ok(c) => {
                        self.take(c);
                    }
                    Err(_) => self.closed = true,
                }
                Next::Command
            },
            recv(tap.receiver()) -> item => match tap.received(item) {
                Some(item) => Next::Item(item),
                None => Next::Idle,
            },
            default(wait) => Next::Idle,
        }
    }

    /// Wartet `wait` ab, in kurzen Stücken, damit Schließen und Wechsel
    /// sofort wirken.
    fn pause(&mut self, wait: Duration) -> Woke {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Woke::Timeout;
            }
            match self.wait(left.min(Duration::from_millis(200))) {
                Woke::Timeout => {}
                woke => return woke,
            }
        }
    }
}

/// [`Run::probe`] an der Sitzung `ib` der Verbindung `link`.
fn probe(hub: &Hub, ib: &mut Session, link: u64, e: &IbError) {
    if !matches!(e, IbError::Timeout(_) | IbError::Api(_)) {
        return;
    }
    match ib.heartbeat() {
        Ok(()) | Err(IbError::Tws { .. }) => {}
        Err(p) => {
            log::warn!("Verbindung {link} antwortet nicht: {p}");
            hub.lost(link);
        }
    }
}

/// Symbol für das Log.
fn describe(spec: &InstrumentSpec) -> String {
    spec.symbol()
}

fn resolve_fault(e: &ResolveError) -> Fault {
    match e {
        ResolveError::Ib(e) => Fault::of(e.class()),
        ResolveError::Select(_) | ResolveError::TimeZone(_) => Fault::UnknownContract,
    }
}

/// Zustand des Threads.
struct Run<E> {
    hub: Arc<Hub>,
    request: LiveRequest,
    emit: E,
    sup: Supervisor,
    conn: Option<Conn>,
    /// Kontrakt, den der Chart zeigt und streamt.
    instrument: Option<Instrument>,
    /// Kontrakt aus der Auflösung (der nächste nicht abgelaufene); der
    /// fortlaufende Chart zeigt ab dem Roll schon den nächsten
    /// ([`Self::refront`]).
    raw: Option<Instrument>,
    /// Der Cache ging für diesen Start bzw. Wechsel schon ans Fenster.
    primed: bool,
    /// Das Instrument kam aus dem Hub, nicht aus eigenem Auflösen.
    remembered: bool,
    /// Ein gemerktes Instrument wurde schon einmal neu aufgelöst.
    reresolved: bool,
    /// Elemente des Streams, die schon vor „gesendet“ kamen.
    pending: VecDeque<Tapped>,
    /// Zeitpunkt der letzten Kalender-Ablaufprüfung auf einem laufenden Stream.
    last_hours_check: Instant,
    /// Das Fenster nimmt keine Ereignisse mehr an.
    gone: bool,
    /// Fortlaufend: Kette mit dem Instrument; `None`, bis sie bekannt ist.
    chain: Option<Chain>,
    /// Fortlaufend: Die Kette war unbrauchbar; bis zum nächsten Wechsel
    /// zeigt der Chart den rohen Kontrakt.
    plain: bool,
    /// Zuletzt ans Fenster gemeldete Rolls dieses Starts bzw. Wechsels.
    rolls_sent: Option<Vec<RollMark>>,
    /// Zuletzt gemeldete Reihe ([`LiveEvent::Series`]) mit dem Beginn der
    /// eigenen Kerzen.
    announced: Option<(SeriesKey, Option<i64>)>,
    /// Zeitpunkt des letzten Blicks auf einen Roll ([`Self::follow_roll`]).
    last_roll_check: Instant,
}

/// So oft sieht ein laufender fortlaufender Chart nach, ob sein Kontrakt
/// gerollt ist ([`Run::follow_roll`]).
const ROLL_CHECK_GAP: Duration = Duration::from_secs(2);

/// Wanduhr in Unix-Sekunden. Gelesen wird sie nur an den Aufrufstellen;
/// die Roll-Entscheidung ([`Run::refront`]) bekommt die Zeit übergeben.
fn wall() -> i64 {
    Timestamp::now().as_second()
}

impl<E: FnMut(LiveEvent) -> bool> Run<E> {
    fn new(hub: Arc<Hub>, request: LiveRequest, emit: E) -> Run<E> {
        Run {
            hub,
            request,
            emit,
            sup: Supervisor::new(),
            conn: None,
            instrument: None,
            raw: None,
            primed: false,
            remembered: false,
            reresolved: false,
            pending: VecDeque::new(),
            last_hours_check: Instant::now(),
            gone: false,
            chain: None,
            plain: false,
            rolls_sent: None,
            announced: None,
            last_roll_check: Instant::now(),
        }
    }

    fn send(&mut self, event: LiveEvent) {
        if !self.gone && !(self.emit)(event) {
            self.gone = true;
        }
    }

    fn on(&mut self, session: u64, input: Input) {
        self.sup.on(session, input, Instant::now());
    }

    /// Sendet das Instrument, falls es neu ist.
    fn show_instrument(&mut self, instrument: Instrument) {
        // Aufgefrischte Handelszeiten gelten auch für den aufgelösten.
        if let Some(raw) = self.raw.as_mut()
            && raw.con_id == instrument.con_id
        {
            *raw = instrument.clone();
        }
        if self.instrument.as_ref() != Some(&instrument) {
            self.instrument = Some(instrument.clone());
            self.send(LiveEvent::Instrument(Box::new(instrument)));
        }
    }

    /// Der Kontrakt ist aufgelöst (oder aus dem Hub): Der Chart zeigt ihn
    /// oder, fortlaufend, den, der nach der Roll-Regel gilt.
    fn resolved(&mut self, instrument: Instrument) {
        self.raw = Some(instrument);
        self.refront(wall());
    }

    /// Kontrakt des Charts aus dem aufgelösten ([`Self::raw`]): fortlaufend
    /// mit Kette der, der zur Zeit `now` (Unix-Sekunden) nach der Roll-Regel
    /// gilt ([`Chain::continuous_front`]), sonst der aufgelöste. Meldet ihn,
    /// wenn er neu ist; `true`, wenn er einen anderen Kontrakt ablöst.
    fn refront(&mut self, now: i64) -> bool {
        let Some(raw) = self.raw.clone() else {
            return false;
        };
        let target = self.front_of(&raw, now).unwrap_or(raw);
        match &self.instrument {
            Some(shown) if shown.con_id == target.con_id => false,
            Some(_) => {
                log::info!(
                    "Fortlaufend: Kontrakt {} (conId {}) nach der Roll-Regel",
                    target.local_symbol,
                    target.con_id
                );
                self.show_instrument(target);
                true
            }
            None => {
                self.show_instrument(target);
                false
            }
        }
    }

    /// Fortlaufend mit Kette: der Kontrakt, der zur Zeit `now` nach der
    /// Roll-Regel gilt, wenn es nicht `raw` ist; mit den Handelszeiten, die
    /// der Hub für ihn kennt (die Kette hat keine).
    fn front_of(&self, raw: &Instrument, now: i64) -> Option<Instrument> {
        self.continuous_root()?;
        let chain = self.chain.as_ref()?;
        let from = chain.position(raw.con_id)?;
        let index = chain.continuous_front(from, now, self.request.bar_size);
        if index == from {
            return None;
        }
        let mut front = chain.links()[index].instrument.clone();
        if let Some(shown) = self
            .instrument
            .as_ref()
            .filter(|i| i.con_id == front.con_id)
        {
            front = shown.clone();
        } else if let Some((liquid, trading)) = self.hub.cached_hours(&front) {
            front.liquid_hours = liquid;
            front.trading_hours = trading;
        }
        Some(front)
    }

    /// Zeigt den Cache sofort: das Instrument, falls der Hub es kennt, und
    /// die Kerzen der Reihe. Höchstens einmal je Start und Wechsel.
    fn prime(&mut self) {
        self.prime_at(wall());
    }

    /// Wie [`Self::prime`]; der fortlaufende Chart wählt seinen Kontrakt
    /// nach der Roll-Regel zur Zeit `now` (Unix-Sekunden), derselben wie die
    /// Entscheidung davor ([`Self::follow_roll`]).
    fn prime_at(&mut self, now: i64) {
        if self.primed || !self.hub.has_cache() {
            return;
        }
        if self.raw.is_none()
            && let Some(instrument) = self
                .hub
                .instrument(&self.request.spec, self.request.month.as_deref())
        {
            self.remembered = true;
            self.raw = Some(instrument);
        }
        if self.raw.is_none() {
            // Eine abgelaufene Zuordnung darf die alte Reihe zeigen,
            // aber weder die Kontraktsuche noch ein Abo vorwegnehmen.
            if let Some(instrument) = self
                .hub
                .display_instrument(&self.request.spec, self.request.month.as_deref())
            {
                let key = Hub::series_key_for(
                    &instrument,
                    self.request.bar_size,
                    self.request.extended_hours,
                );
                self.send_preview(key, Some(instrument));
            }
            return;
        }
        self.known_chain();
        self.refront(now);
        // Ohne Kette kein Cache: Erst mit ihr steht fest, dass die Reihe die
        // fortlaufende bleibt ([`Self::plain`]). Bis dahin bleibt der Cache
        // offen; nach der Kette zeigt ihn [`Self::settle_series`] (Codex R2).
        let Some(key) = self.announce() else {
            return;
        };
        self.primed = true;
        self.send_rolls();
        self.send_preview(key, None);
    }

    fn send_preview(&mut self, key: SeriesKey, display_only: Option<Instrument>) {
        if let Some((cached, epoch)) = self.hub.preview_series(&key) {
            if let Some(instrument) = display_only {
                self.send(LiveEvent::Instrument(Box::new(instrument)));
                self.send(LiveEvent::Series {
                    key,
                    own_from: None,
                });
            }
            log::info!("Reihe {key}: {} Kerzen aus dem Cache", cached.bars().len());
            self.send(LiveEvent::Cached {
                bars: cached.bars().to_vec(),
                epoch,
                saved_at: cached.saved_at(),
            });
        }
    }

    /// Fortlaufend ohne Kette: die des Hubs, wenn sie den aufgelösten
    /// Kontrakt enthält.
    fn known_chain(&mut self) {
        let (Some(root), Some(raw), None) = (self.continuous_root(), &self.raw, &self.chain) else {
            return;
        };
        self.chain = self
            .hub
            .chain(root)
            .filter(|c| c.position(raw.con_id).is_some());
    }

    /// Wurzel des fortlaufenden Charts, wenn er gilt: Futures-Wurzel ohne
    /// festen Monat, nicht mit `--record`, Kette nicht unbrauchbar.
    fn continuous_root(&self) -> Option<FutureRoot> {
        match (&self.request.spec, &self.request.month) {
            (InstrumentSpec::Future(root), None)
                if self.request.continuous && !self.plain && !self.hub.is_exclusive() =>
            {
                Some(*root)
            }
            _ => None,
        }
    }

    /// Reihe des Charts, sobald sie feststeht: die fortlaufende, wenn sie
    /// gilt und die Kette den Kontrakt enthält; die rohe, wenn sie nicht
    /// gilt; sonst noch keine.
    fn series_key(&self) -> Option<SeriesKey> {
        let instrument = self.instrument.as_ref()?;
        match self.continuous_root() {
            Some(_) => self
                .chain
                .as_ref()
                .filter(|c| c.position(instrument.con_id).is_some())
                .map(|_| Hub::continuous_key(instrument, self.request.bar_size)),
            None => Some(Hub::series_key_for(
                instrument,
                self.request.bar_size,
                self.request.extended_hours,
            )),
        }
    }

    /// Meldet die Reihe ([`LiveEvent::Series`]), wenn sie feststeht und neu
    /// ist; gibt sie zurück.
    fn announce(&mut self) -> Option<SeriesKey> {
        let key = self.series_key()?;
        let own_from = match (key.continuous, &self.chain) {
            (true, Some(chain)) => chain
                .position(key.con_id)
                .and_then(|i| chain.section(i, self.request.bar_size).from),
            _ => None,
        };
        if self.announced != Some((key, own_from)) {
            log::info!("Reihe {key} für den Chart");
            self.announced = Some((key, own_from));
            self.send(LiveEvent::Series { key, own_from });
        }
        Some(key)
    }

    /// Meldet die Rolls der Kette mit bekanntem Versatz, wenn sie sich seit
    /// der letzten Meldung dieses Starts bzw. Wechsels geändert haben.
    fn send_rolls(&mut self) {
        let (Some(chain), Some(instrument), Some(root)) =
            (&self.chain, &self.instrument, self.continuous_root())
        else {
            return;
        };
        let Some(front) = chain.position(instrument.con_id) else {
            return;
        };
        let marks = roll_marks(
            chain,
            front,
            self.request.bar_size,
            &HubOffsets {
                hub: &self.hub,
                root,
            },
        );
        if self.rolls_sent.as_ref() == Some(&marks) {
            return;
        }
        log::info!("Fortlaufend: {} Rolls bekannt", marks.len());
        self.rolls_sent = Some(marks.clone());
        self.send(LiveEvent::Rolls(marks));
    }

    /// Sorgt vor dem Stream für die Kette ([`chain_for`]); die Kontraktsuche
    /// wartet die Bremse unterbrechbar ab. `Err(true)`: Wechsel oder
    /// Schließen kam dazwischen; `Err(false)`: Fehler, schon an den
    /// Supervisor gemeldet. Ist die Antwort unbrauchbar, zeigt der Chart
    /// den rohen Kontrakt ([`Self::plain`]). Die Kette kommt bei jedem
    /// Anlauf frisch aus dem Hub: Hat sie sich geändert (ein Vorgänger kam
    /// dazu), beginnt der neue Stream an der neuen Grenze, und die Rolls
    /// gehen neu ans Fenster (Codex R2).
    fn ensure_chain(&mut self, session: u64, inbox: &mut Inbox) -> Result<(), bool> {
        let Some(root) = self.continuous_root() else {
            return Ok(());
        };
        let Some(con_id) = self.raw.as_ref().map(|i| i.con_id) else {
            return Ok(());
        };
        let known = self
            .hub
            .chain(root)
            .filter(|c| c.position(con_id).is_some());
        if let (Some(fresh), Some(had)) = (&known, &self.chain)
            && fresh != had
        {
            log::info!("Sitzung {session}: Kette {} geändert", root.symbol());
        }
        if known.is_none()
            && self
                .chain
                .as_ref()
                .is_some_and(|c| c.position(con_id).is_some())
        {
            return Ok(());
        }
        let found = match known {
            Some(chain) => Ok(chain),
            None => {
                let Some(c) = self.conn.as_mut() else {
                    self.on(session, Input::StreamFailed(Fault::Other));
                    return Err(false);
                };
                // Bremse und andere Frager unterbrechbar abwarten.
                let mut wait = |d: Duration| inbox.pause(d) == Woke::Timeout;
                chain_for(&self.hub, &mut c.session, root, con_id, &mut wait)
            }
        };
        match found {
            Ok(chain) => {
                log::info!(
                    "Sitzung {session}: Kette {} mit {} Kontrakten",
                    root.symbol(),
                    chain.len()
                );
                self.chain = Some(chain);
                Ok(())
            }
            Err(ChainFailure::Aborted) => Err(true),
            Err(ChainFailure::Ib(e)) => {
                log::warn!("Sitzung {session}: Kette {}: {e}", root.symbol());
                self.probe(&e);
                self.on(session, Input::StreamFailed(Fault::of(e.class())));
                Err(false)
            }
            Err(ChainFailure::Chain(e)) => {
                log::warn!(
                    "Sitzung {session}: Kette {} unbrauchbar ({e}), zeige den Kontrakt",
                    root.symbol()
                );
                self.plain = true;
                Ok(())
            }
        }
    }

    /// Vor dem Stream: die Kette ([`Self::ensure_chain`]), dann die Reihe
    /// melden. Steht sie erst jetzt fest (gemerktes Instrument, aber keine
    /// Kette auf der Platte), zeigt der Chart nun ihren Cache
    /// ([`Self::prime`], Codex R2). Reihenfolge der Ereignisse wie beim
    /// Start: Reihe, Rolls, Kerzen.
    /// Gilt nach der Kette ein anderer Kontrakt ([`Self::refront`]), zeigt
    /// der Chart dessen Cache und frischt seine Handelszeiten auf.
    fn settle_series(&mut self, session: u64, inbox: &mut Inbox) -> Result<(), bool> {
        self.ensure_chain(session, inbox)?;
        let now = wall();
        if self.refront(now) {
            self.new_front();
        }
        self.prime_at(now);
        self.announce();
        self.send_rolls();
        if self.raw.as_ref().map(|r| r.con_id) != self.instrument.as_ref().map(|i| i.con_id)
            && !self.sync_hours(session, inbox, true)
        {
            return Err(true);
        }
        Ok(())
    }

    /// Ein anderer Kontrakt gilt: Reihe, Rolls und Cache melden sich neu.
    fn new_front(&mut self) {
        self.announced = None;
        self.rolls_sent = None;
        self.primed = false;
        self.pending.clear();
    }

    /// Während der Stream läuft: Gilt nach der Roll-Regel zur Zeit `now`
    /// (Unix-Sekunden) der nächste Kontrakt, verlässt der Chart den Stream
    /// und beginnt eine neue Sitzung mit ihm, ohne neue Auflösung (Codex R3).
    /// Die Kette kommt dazu frisch aus dem Hub. `true`, wenn das geschah.
    fn follow_roll(&mut self, now: i64) -> bool {
        let Some(root) = self.continuous_root() else {
            return false;
        };
        if self.last_roll_check.elapsed() < ROLL_CHECK_GAP
            || !self.conn.as_ref().is_some_and(|c| c.sub.is_some())
        {
            return false;
        }
        self.last_roll_check = Instant::now();
        let Some(con_id) = self.raw.as_ref().map(|i| i.con_id) else {
            return false;
        };
        if let Some(fresh) = self
            .hub
            .chain(root)
            .filter(|c| c.position(con_id).is_some())
        {
            self.chain = Some(fresh);
        }
        if !self.refront(now) {
            return false;
        }
        self.new_front();
        drop(self.conn.as_mut().and_then(|c| c.sub.take()));
        self.sup.switch(true);
        self.prime_at(now);
        true
    }

    /// Sendet einen Snapshot ([`LiveEvent::Snapshot`]). Er kann Kerzen
    /// enthalten, die ein anderer Chart derselben Reihe über einen Roll
    /// nachlud; dessen Marken gehen vorher mit (Codex R3).
    fn snapshot(&mut self, snapshot: LiveEvent) {
        if let LiveEvent::Snapshot {
            session,
            bars,
            rejected,
            epoch,
            ..
        } = &snapshot
        {
            log::info!(
                "Sitzung {session}: Snapshot mit {} Kerzen, {rejected} abgewiesen, Epoche {epoch}",
                bars.len(),
            );
        }
        self.send_rolls();
        self.send(snapshot);
    }

    /// Verarbeitet ein Element des Streams und gibt die Eingabe für den
    /// Supervisor zurück.
    fn item(&mut self, ib: &mut Session, link: u64, session: u64, item: Tapped) -> Input {
        match item {
            // Rückfall auf die volle Abfrage: Frist ruht, bis sie gesendet
            // ist, und beginnt dann neu.
            Tapped::Redo => Input::StreamRedo,
            Tapped::Sent => Input::StreamStarted,
            Tapped::Snapshot {
                span,
                bars,
                rejected,
                epoch,
            } => {
                self.snapshot(LiveEvent::Snapshot {
                    session,
                    span,
                    bars,
                    rejected,
                    epoch,
                });
                Input::End
            }
            Tapped::Update(bar) => {
                self.send(LiveEvent::Update { session, bar });
                Input::Update
            }
            Tapped::Rejected => {
                self.send(LiveEvent::Rejected { session });
                Input::Update
            }
            Tapped::Notice(n) => {
                log::info!(
                    "Sitzung {session}: Meldung auf dem Abo [{}] {:?}: {}",
                    n.code,
                    classify(n.code, &n.message),
                    n.message
                );
                Input::Notice(Notice::new(n.code, &n.message))
            }
            Tapped::Failed(e) => {
                log::warn!("Sitzung {session}: {e}");
                probe(&self.hub, ib, link, &e);
                Input::StreamFailed(Fault::of(e.class()))
            }
            Tapped::Error(e) => {
                log::warn!("Sitzung {session}: {e}");
                Input::StreamError(Fault::of(e.class()))
            }
        }
    }

    /// Kennt die TWS den Kontrakt eines gemerkten Instruments nicht mehr
    /// (etwa ein abgelaufener im Cache), wird er vergessen und einmal neu
    /// aufgelöst; `true`, wenn das geschah.
    fn reresolve(&mut self, input: &Input) -> bool {
        let unknown = matches!(
            input,
            Input::StreamFailed(Fault::UnknownContract)
                | Input::StreamError(Fault::UnknownContract)
        );
        if !unknown || !self.remembered || self.reresolved {
            return false;
        }
        log::warn!("Kontrakt aus dem Cache unbekannt, löse neu auf");
        if let Some(old) = &self.raw {
            self.hub.forget(
                &self.request.spec,
                self.request.month.as_deref(),
                old.con_id,
            );
        }
        self.reresolved = true;
        self.forget_contract();
        self.sup.switch(false);
        true
    }

    /// Übernimmt einen Wechsel: Abo abbrechen, Anfrage tauschen, neue
    /// Sitzung im Supervisor, dann [`LiveEvent::Switched`]. Bleibt das
    /// Instrument, folgt es gleich noch einmal für den neuen Chart.
    fn switch(&mut self, switch: Switch) {
        let now = wall();
        let keep = switch.spec == self.request.spec
            && switch.month == self.request.month
            && !self.contract_ended(now);
        log::info!(
            "Wechsel {}: {} {}{}",
            switch.generation,
            describe(&switch.spec),
            switch.bar_size.as_str(),
            if switch.extended_hours { " ETH" } else { "" },
        );
        // Meldungen, die vor dem Wechsel kamen, gehören zur alten Sitzung;
        // was die Verbindung betrifft (Farmen, 1100), bleibt über den
        // Wechsel (Codex Alltag R1).
        let notices = self
            .conn
            .as_ref()
            .map(|c| c.session.drain_notices())
            .unwrap_or_default();
        let old = self.sup.session();
        self.notices(old, notices);
        self.request.spec = switch.spec;
        self.request.month = switch.month;
        self.request.bar_size = switch.bar_size;
        self.request.extended_hours = switch.extended_hours;
        self.request.continuous = switch.continuous;
        if !keep {
            self.raw = None;
            self.remembered = false;
            self.reresolved = false;
            self.chain = None;
        }
        // Der Chart zeigt den Kontrakt neu, fortlaufend womöglich einen
        // anderen als zuvor (Schalter „fortl.“).
        self.instrument = None;
        self.plain = false;
        self.rolls_sent = None;
        self.announced = None;
        // Den Stream verlassen; ohne andere Charts endet er.
        drop(self.conn.as_mut().and_then(|c| c.sub.take()));
        self.pending.clear();
        self.primed = false;
        self.sup.switch(keep);
        self.send(LiveEvent::Switched {
            generation: switch.generation,
        });
        self.known_chain();
        self.refront(now);
        self.prime_at(now);
    }

    /// Ist der aufgelöste Kontrakt einer Futures-Wurzel zur Zeit `now`
    /// (Unix-Sekunden) am Handelsende und muss ein neuer her? Ein fester
    /// Monat und eine conId bleiben, was sie sind, ebenso ein Chart mit
    /// `--record`. Der fortlaufende Chart zeigt seit dem Roll schon den
    /// nächsten: Dann rückt nur der aufgelöste nach, der Stream läuft weiter.
    fn contract_ended(&mut self, now: i64) -> bool {
        if !matches!(self.request.spec, InstrumentSpec::Future(_))
            || self.request.month.is_some()
            || self.hub.is_exclusive()
        {
            return false;
        }
        let ended = |i: &Instrument| {
            let end = self.request.spec.trading_end(i);
            end.is_some_and(|end| now >= end.as_second())
        };
        if !self.raw.as_ref().is_some_and(ended) {
            return false;
        }
        if self.continuous_root().is_some()
            && let Some(shown) = self.instrument.as_ref().filter(|i| !ended(i))
        {
            self.raw = Some(shown.clone());
            return false;
        }
        true
    }

    /// Nach dem Verfall verlässt der Chart den Stream und löst die Wurzel
    /// neu auf: Es gilt der nächste Kontrakt. `true`, wenn das geschah. Gilt
    /// in jedem Zustand: Der alte Stream kann schon mit einem Fehler geendet
    /// haben, oder der Rechner schlief.
    fn follow_expiry(&mut self, now: i64) -> bool {
        if !self.contract_ended(now) {
            return false;
        }
        if let Some(old) = &self.raw {
            log::info!("{} ist verfallen, löse neu auf", old.local_symbol);
        }
        drop(self.conn.as_mut().and_then(|c| c.sub.take()));
        self.forget_contract();
        self.reresolved = false;
        self.sup.switch(false);
        true
    }

    /// Vergisst Kontrakt, Kette und Gemeldetes; der nächste Kontrakt hat eine
    /// eigene Reihe im Cache.
    fn forget_contract(&mut self) {
        self.instrument = None;
        self.raw = None;
        self.remembered = false;
        self.chain = None;
        self.rolls_sent = None;
        self.announced = None;
        self.primed = false;
        self.pending.clear();
    }

    /// Nach einem Fehler ohne Antwort der TWS (Frist, Socket): Antwortet
    /// die Verbindung auch auf ein Lebenszeichen nicht, wird sie für alle
    /// Charts getrennt. Sonst hinge ein Chart, der noch nie bis zum Stream
    /// kam, sich bei jedem Neustart wieder an eine tote Verbindung (Codex
    /// Mehrere Charts R1).
    fn probe(&mut self, e: &IbError) {
        if let Some(c) = self.conn.as_mut() {
            probe(&self.hub, &mut c.session, c.link, e);
        }
    }

    /// Gibt Meldungen der TWS an den Supervisor.
    fn notices(&mut self, session: u64, notices: Vec<ibapi::notices::Notice>) {
        for n in notices {
            log::info!(
                "Sitzung {session}: Meldung [{}] {:?}: {}",
                n.code,
                classify(n.code, &n.message),
                n.message
            );
            self.on(session, Input::Notice(Notice::new(n.code, &n.message)));
        }
    }

    /// Übernimmt im Hub bereits aufgefrischte Handelszeiten für `con_id`
    /// (Propagierung an alle parallelen Charts) und stößt bei abgelaufener
    /// Abdeckung eine gedrosselte Aktualisierung über die feste `con_id` an.
    /// Gibt `false` zurück, wenn während des Wartens ein Wechsel oder Schließen
    /// eintraf.
    fn sync_hours(&mut self, session: u64, inbox: &mut Inbox, force_check: bool) -> bool {
        const STREAM_CHECK_GAP: Duration = Duration::from_secs(60);
        let Some(mut instrument) = self.instrument.clone() else {
            return true;
        };
        if let Some((lh, th)) = self.hub.cached_hours(&instrument)
            && (instrument.liquid_hours != lh || instrument.trading_hours != th)
        {
            instrument.liquid_hours = lh;
            instrument.trading_hours = th;
            self.show_instrument(instrument.clone());
        }
        let now_inst = Instant::now();
        if !force_check && now_inst.duration_since(self.last_hours_check) < STREAM_CHECK_GAP {
            return true;
        }
        self.last_hours_check = now_inst;
        if !instrument.hours_need_refresh(Timestamp::now().as_second(), self.request.extended_hours)
        {
            return true;
        }
        if !self.hub.claim_hours_refresh(&instrument) {
            return true;
        }
        let Some(c) = self.conn.as_mut() else {
            self.hub.release_hours_refresh(&instrument);
            return true;
        };
        // Eine Abfrage nur nach conId würde den SMART-Kalender liefern.
        let calendar = if instrument.is_early() {
            self.request.spec.clone()
        } else {
            InstrumentSpec::Contract(instrument.con_id)
        };
        match inbox.pause(c.session.wait_before_resolve(&calendar)) {
            Woke::Timeout => match c.session.resolve(&calendar, None, None) {
                Ok(fresh) if fresh.con_id == instrument.con_id => {
                    // Den aktuellen Kontrakt der fortlaufenden Reihe nennt
                    // die Kette, nicht der Kontrakt-Cache: gemerkt, damit
                    // seine Zeiten beim nächsten Start da sind
                    // ([`Self::front_of`]).
                    if self.hub.cached_hours(&fresh).is_none() {
                        self.hub.remember(&calendar, None, &fresh);
                    }
                    instrument.liquid_hours = fresh.liquid_hours.clone();
                    instrument.trading_hours = fresh.trading_hours.clone();
                    self.hub
                        .update_hours(&instrument, fresh.liquid_hours, fresh.trading_hours);
                    self.show_instrument(instrument);
                }
                Ok(_) => {}
                Err(e) => {
                    log::debug!(
                        "Sitzung {session}: Handelszeiten-Refresh für conId {} übersprungen: {e}",
                        instrument.con_id
                    );
                }
            },
            Woke::Switch | Woke::Close => {
                self.hub.release_hours_refresh(&instrument);
                return false;
            }
        }
        true
    }

    /// Liest Meldungen und Abo bis höchstens `until`; ein Befehl in
    /// `inbox` beendet das Lesen sofort.
    fn read(&mut self, inbox: &mut Inbox, session: u64, until: Instant) {
        if self.follow_roll(wall()) {
            return;
        }
        if !self.sync_hours(session, inbox, false) {
            return;
        }
        let Some(mut conn) = self.conn.take() else {
            self.on(session, Input::StreamEnded);
            return;
        };
        self.notices(session, conn.session.drain_notices());
        if self.sup.teardown_pending() {
            // Eine Meldung hat die Sitzung schon beendet.
        } else if let Some(sub) = conn.sub.as_ref() {
            let wait = until.saturating_duration_since(Instant::now());
            let mut next = match self.pending.pop_front() {
                Some(item) => Some(item),
                None => match inbox.next(sub, wait) {
                    Next::Item(item) => Some(item),
                    Next::Idle | Next::Command => None,
                },
            };
            while let Some(item) = next {
                let input = self.item(&mut conn.session, conn.link, session, item);
                if self.reresolve(&input) {
                    break;
                }
                self.on(session, input);
                // Auch bei dauernd eintreffenden Daten an der Frist oder bei
                // einem Befehl aufhören, damit Befehle und Lebenszeichen
                // drankommen.
                if self.sup.teardown_pending() || Instant::now() >= until || inbox.pending() {
                    break;
                }
                next = match self.pending.pop_front() {
                    Some(item) => Some(item),
                    None => sub.try_next(),
                };
            }
            if sub.is_terminated() && !self.sup.teardown_pending() && session == self.sup.session()
            {
                self.on(session, Input::StreamEnded);
            }
        } else {
            inbox.wait(until.saturating_duration_since(Instant::now()));
        }
        // Neu auflösen ([`Self::reresolve`]): den alten Stream verlassen.
        if session != self.sup.session()
            && let Some(tap) = conn.sub.take()
        {
            tap.abandon();
        }
        self.conn = Some(conn);
    }
}

fn run(
    hub: Arc<Hub>,
    request: LiveRequest,
    rx: Receiver<Command>,
    emit: impl FnMut(LiveEvent) -> bool,
) {
    let mut inbox = Inbox::new(rx);
    let mut r = Run::new(hub, request, emit);
    r.prime();
    let mut shown: Option<Status> = None;
    'run: while !inbox.closing() {
        if let Some(switch) = inbox.switch.take() {
            r.switch(switch);
            // Der neue Chart beginnt ohne Zustand: ihn sicher senden.
            shown = None;
        }
        r.follow_expiry(wall());
        let now = Instant::now();
        let step = r.sup.step(now);
        if r.sup.take_teardown() {
            // `--record`: Jeder Neustart verbindet neu, damit der Mitschnitt
            // je Verbindung eine Sitzung bleibt (Codex Mehrere Charts R1).
            if r.hub.is_exclusive()
                && let Some(c) = &r.conn
            {
                r.hub.lost(c.link);
            }
            teardown(r.conn.take(), true);
            r.pending.clear();
        }
        let status = r.sup.status(now);
        if shown != Some(status) {
            log::info!("Status: {}", status.text());
            r.send(LiveEvent::Status(status));
            shown = Some(status);
        }
        if r.gone {
            break;
        }
        let session = r.sup.session();
        match step {
            Step::Connect => {
                let link = match r.hub.join() {
                    Ok(link) => link,
                    Err(e) => {
                        log::warn!("Sitzung {session}: {e}");
                        r.on(session, Input::ConnectFailed(Fault::Other));
                        continue;
                    }
                };
                let result = loop {
                    // Schließen oder Fenster weg (Windows-Abnahme S5): Der
                    // Versuch bleibt beim Hub; die anderen Charts warten
                    // weiter auf ihn.
                    if inbox.closing() || r.gone {
                        break 'run;
                    }
                    if let Some(result) = r.hub.poll(link, READ_SLICE) {
                        break result;
                    }
                };
                match result {
                    Ok(joined) => {
                        log::info!("Sitzung {session}: an Verbindung {}", joined.link);
                        r.conn = Some(Conn {
                            sub: None,
                            session: joined.session,
                            link: joined.link,
                        });
                        r.on(session, Input::Connected);
                        // Stand der Verbindung: 1100, gestörte Farmen.
                        for n in joined.seed {
                            r.on(session, Input::Notice(n));
                        }
                    }
                    Err(f) => {
                        log::warn!("Sitzung {session}: {}", f.message);
                        // Ein anderer Chart oder ein früherer Versuch kann
                        // die Client-ID noch halten.
                        if let Some(until) = r.hub.id_held_until() {
                            r.sup.hold_id(until);
                        }
                        r.on(session, Input::ConnectFailed(f.fault));
                    }
                }
            }
            Step::Resolve => {
                let request = r.request.clone();
                let (spec, month) = (&request.spec, request.month.as_deref());
                // Hat ein anderer Chart das Instrument gerade aufgelöst oder
                // löst er es gerade auf, gilt sein Ergebnis.
                let known = loop {
                    if let Some(instrument) = r.hub.instrument(spec, month) {
                        break Some(instrument);
                    }
                    if r.hub.claim(spec, month) {
                        break None;
                    }
                    match inbox.pause(Duration::from_millis(200)) {
                        Woke::Timeout => {}
                        Woke::Switch => continue 'run,
                        Woke::Close => break 'run,
                    }
                };
                if let Some(instrument) = known {
                    log::info!(
                        "Sitzung {session}: {} wie im anderen Chart oder Cache (conId {})",
                        instrument.local_symbol,
                        instrument.con_id
                    );
                    r.remembered = true;
                    r.resolved(instrument);
                    r.prime();
                    // Lang gecachte Kontrakte (z. B. Futures bis Verfall) behalten
                    // ihre Identität, frischen aber abgelaufene IB-Handelszeiten
                    // gezielt über ihre feste `con_id` auf (inkl. Propagierung).
                    if !r.sync_hours(session, &mut inbox, true) {
                        if inbox.closing() {
                            break 'run;
                        }
                        continue 'run;
                    }
                    r.on(session, Input::Resolved);
                    continue;
                }
                let Some(c) = r.conn.as_mut() else {
                    r.hub.release(spec, month);
                    r.on(session, Input::ResolveFailed(Fault::Other));
                    continue;
                };
                match inbox.pause(c.session.wait_before_resolve(spec)) {
                    Woke::Timeout => {}
                    Woke::Switch => {
                        r.hub.release(spec, month);
                        continue;
                    }
                    Woke::Close => {
                        r.hub.release(spec, month);
                        break;
                    }
                }
                let resolved = c.session.resolve_with_candidates(spec, month, None);
                match resolved {
                    Ok((instrument, candidates)) => {
                        log::info!(
                            "Sitzung {session}: {} aufgelöst (conId {})",
                            instrument.local_symbol,
                            instrument.con_id
                        );
                        r.hub.remember(spec, month, &instrument);
                        // Die Kontraktsuche einer Futures-Wurzel enthält
                        // schon die abgelaufenen: die Kette ohne zweite
                        // Abfrage.
                        if let InstrumentSpec::Future(root) = spec
                            && !r.hub.is_exclusive()
                        {
                            adopt_candidates(&r.hub, *root, &candidates);
                        }
                        r.remembered = false;
                        r.resolved(instrument);
                        r.prime();
                        r.on(session, Input::Resolved);
                    }
                    Err(e) => {
                        r.hub.release(spec, month);
                        log::warn!("Sitzung {session}: {e}");
                        if let ResolveError::Ib(e) = &e {
                            r.probe(e);
                        }
                        r.on(session, Input::ResolveFailed(resolve_fault(&e)));
                    }
                }
            }
            Step::Stream => {
                let bar_size = r.request.bar_size;
                let extended_hours = r.request.extended_hours;
                match r.settle_series(session, &mut inbox) {
                    Ok(()) => {}
                    Err(true) if inbox.closing() => break 'run,
                    Err(_) => continue 'run,
                }
                let continuous = r.continuous_root().is_some();
                // Am laufenden Stream der Reihe oder an einem neuen; die
                // Bremse wartet dessen Thread ab.
                let started = match (r.conn.as_ref(), r.instrument.as_ref()) {
                    (Some(c), Some(instrument)) if continuous => r
                        .hub
                        .tap_continuous(c.link, &c.session, instrument, bar_size),
                    (Some(c), Some(instrument)) => {
                        r.hub
                            .tap_for(c.link, &c.session, instrument, bar_size, extended_hours)
                    }
                    _ => Err(IbError::Data("keine Sitzung oder kein Instrument".into())),
                };
                let tap = match started {
                    Ok(tap) => tap,
                    Err(e) => {
                        log::warn!("Sitzung {session}: {e}");
                        r.probe(&e);
                        r.on(session, Input::StreamFailed(Fault::of(e.class())));
                        continue;
                    }
                };
                // Die Frist für den Snapshot beginnt erst, wenn der Stream
                // die Abfrage gesendet hat; bis dahin wartet er an der
                // Bremse (Codex Leistung R1). Meldungen der TWS und eine
                // getrennte Verbindung zählen auch beim Warten (Gemini
                // Leistung R2).
                let sent = loop {
                    if inbox.closing() || r.gone {
                        break 'run;
                    }
                    if inbox.switch.is_some() {
                        continue 'run;
                    }
                    let notices = r
                        .conn
                        .as_ref()
                        .map(|c| c.session.drain_notices())
                        .unwrap_or_default();
                    r.notices(session, notices);
                    if r.sup.teardown_pending() {
                        tap.abandon();
                        continue 'run;
                    }
                    let item = match inbox.next(&tap, Duration::from_millis(200)) {
                        Next::Item(item) => Some(item),
                        Next::Idle => None,
                        // Oben in der Schleife übernommen.
                        Next::Command => continue,
                    };
                    match item {
                        Some(Tapped::Sent) => break Ok(()),
                        Some(Tapped::Failed(e)) => {
                            log::warn!("Sitzung {session}: {e}");
                            r.probe(&e);
                            break Err(Input::StreamFailed(Fault::of(e.class())));
                        }
                        // Vor dem Senden aufgegeben (etwa Verbindung weg):
                        // nichts gesendet.
                        Some(Tapped::Error(e)) => {
                            log::warn!("Sitzung {session}: {e}");
                            r.probe(&e);
                            break Err(Input::StreamError(Fault::of(e.class())));
                        }
                        // Daten ohne „gesendet“ gibt es nicht; sicher ist
                        // sicher: aufheben, die Abfrage lief.
                        Some(other) => {
                            r.pending.push_back(other);
                            break Ok(());
                        }
                        None if tap.is_terminated() => {
                            let e = IbError::Data("Stream endete vor der Abfrage".into());
                            log::warn!("Sitzung {session}: {e}");
                            break Err(Input::StreamError(Fault::of(e.class())));
                        }
                        // Die Verbindung erst prüfen, wenn der Stream nichts
                        // mehr liefert: Was er vor dem Abbruch gesendet hat,
                        // kommt in Reihenfolge an (Codex Leistung R3).
                        None if !r.conn.as_ref().is_some_and(|c| c.session.is_connected()) => {
                            let e = IbError::ConnectionLost("Stream");
                            log::warn!("Sitzung {session}: {e}");
                            r.probe(&e);
                            break Err(Input::StreamError(Fault::of(e.class())));
                        }
                        None => {}
                    }
                };
                match sent {
                    Ok(()) => {
                        if let Some(c) = r.conn.as_mut() {
                            c.sub = Some(tap);
                        }
                        r.on(session, Input::StreamStarted);
                    }
                    // Ein unbekannter gemerkter Kontrakt wird auch hier neu
                    // aufgelöst (Gemini Leistung R2).
                    Err(input) => {
                        if !r.reresolve(&input) {
                            r.on(session, input);
                        }
                    }
                }
            }
            Step::Read { until } => r.read(&mut inbox, session, until),
            Step::Heartbeat => {
                let input = match r.conn.as_mut().map(|c| c.session.heartbeat()) {
                    Some(Ok(())) => Input::HeartbeatOk,
                    // Eine Meldung der TWS ohne Abfrage-Bezug lässt in
                    // `ibapi` auch wartende Einmalabfragen scheitern
                    // (`transport/sync.rs`). Die TWS hat damit
                    // geantwortet (Codex S5 R2). Die Meldung selbst steht
                    // dann schon im Meldungsstrom (`ibapi` sendet sie vor
                    // dem Fehler) und wird sofort bewertet, damit keine
                    // Frist im nächsten Schritt ihr zuvorkommt, etwa bei
                    // 10197 (Gemini S5 R3).
                    Some(Err(IbError::Tws { code, .. })) => {
                        log::info!(
                            "Sitzung {session}: Lebenszeichen mit Meldung [{code}] beantwortet"
                        );
                        let notices = r
                            .conn
                            .as_ref()
                            .map(|c| c.session.drain_notices())
                            .unwrap_or_default();
                        r.notices(session, notices);
                        Input::HeartbeatOk
                    }
                    Some(Err(e)) => {
                        log::warn!("Sitzung {session}: {e}");
                        // Die Verbindung antwortet nicht: für alle Charts
                        // trennen, sonst hingen sich die anderen beim
                        // Neustart wieder an sie.
                        if let Some(c) = &r.conn {
                            r.hub.lost(c.link);
                        }
                        Input::HeartbeatFailed(Fault::of(e.class()))
                    }
                    None => Input::HeartbeatFailed(Fault::Other),
                };
                r.on(session, input);
            }
            Step::Wait { until } => {
                // Kurz genug, dass der Countdown jede Sekunde stimmt.
                let wait = until
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(200));
                if inbox.wait(wait) == Woke::Close {
                    break;
                }
            }
            Step::Idle => {
                if inbox.wait(Duration::from_secs(1)) == Woke::Close {
                    break;
                }
            }
        }
    }
    teardown(r.conn.take(), false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn hub(port: u16) -> Arc<Hub> {
        Arc::new(Hub::new(crate::ib::Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        }))
    }

    fn request() -> LiveRequest {
        LiveRequest {
            spec: InstrumentSpec::parse("SPY", None),
            month: None,
            bar_size: BarSize::M5,
            extended_hours: false,
            continuous: false,
        }
    }

    fn collect() -> (
        Arc<Mutex<Vec<LiveEvent>>>,
        impl FnMut(LiveEvent) -> bool + Send + 'static,
    ) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        (events, move |e| {
            sink.lock().unwrap().push(e);
            true
        })
    }

    fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            if done() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    fn switch(generation: u64, symbol: &str) -> Switch {
        Switch {
            generation,
            spec: InstrumentSpec::parse(symbol, None),
            month: None,
            bar_size: BarSize::M1,
            extended_hours: false,
            continuous: false,
        }
    }

    #[test]
    fn the_inbox_keeps_the_last_switch_and_wakes_for_it() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut inbox = Inbox::new(rx);
        tx.send(Command::Switch(switch(1, "VX"))).unwrap();
        tx.send(Command::Switch(switch(2, "RTY"))).unwrap();
        assert!(!inbox.closing());
        assert_eq!(inbox.switch.as_ref().map(|s| s.generation), Some(2));
        // Ein gemerkter Wechsel bricht jedes Warten sofort ab.
        let t = Instant::now();
        assert_eq!(inbox.pause(Duration::from_secs(5)), Woke::Switch);
        assert!(t.elapsed() < Duration::from_millis(100));
        inbox.switch = None;
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            tx.send(Command::Switch(switch(3, "SPY"))).unwrap();
            tx
        });
        let t = Instant::now();
        assert_eq!(inbox.pause(Duration::from_secs(5)), Woke::Switch);
        assert!(t.elapsed() < Duration::from_secs(1));
        let tx = sender.join().unwrap();
        tx.send(Command::Close).unwrap();
        assert!(inbox.closing());
        drop(tx);
        inbox.switch = None;
        assert_eq!(inbox.wait(Duration::from_secs(5)), Woke::Close);
    }

    #[test]
    fn a_command_ends_the_wait_for_stream_data_at_once() {
        let feed = Arc::new(crate::feed::Feed::new(
            crate::cache::SeriesKey {
                con_id: 1,
                bar_size: BarSize::M1,
                hours: crate::cache::SeriesHours::Full,
                continuous: false,
            },
            1,
        ));
        let tap = feed.subscribe().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut inbox = Inbox::new(rx);
        // Ohne Befehl kommen die Daten des Streams.
        let mut series = kw_core::LiveSeries::new(BarSize::M1);
        let span = Span { from: 0, to: 65 };
        let bar = Bar {
            time: 0,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.5,
            volume: 0.0,
        };
        series.snapshot(1, span, vec![bar]).unwrap();
        feed.ready(series, span, 0, 0, 0);
        assert!(matches!(
            inbox.next(&tap, Duration::from_secs(1)),
            Next::Item(Tapped::Snapshot { .. })
        ));
        // Ein Wechsel beendet das Warten sofort, nicht erst nach der Frist.
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            tx.send(Command::Switch(switch(2, "QQQ"))).unwrap();
            tx
        });
        let t = Instant::now();
        assert!(matches!(
            inbox.next(&tap, Duration::from_secs(5)),
            Next::Command
        ));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(inbox.switch.as_ref().map(|s| s.generation), Some(2));
        assert!(inbox.pending());
        // Ein Schließen beim Warten bleibt gemerkt.
        let tx = sender.join().unwrap();
        inbox.switch = None;
        tx.send(Command::Close).unwrap();
        assert!(matches!(
            inbox.next(&tap, Duration::from_secs(5)),
            Next::Command
        ));
        assert!(inbox.closing());
    }

    #[test]
    fn a_switch_is_confirmed_while_waiting_for_the_tws() {
        // Niemand hört auf dem Port: Der Worker wartet auf den Neustart.
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let (events, emit) = collect();
        let mut worker = Worker::start(hub(port), request(), emit).unwrap();
        assert!(wait_until(Duration::from_secs(3), || events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(
                e,
                LiveEvent::Status(Status::Disconnected { .. })
            ))));
        let t = Instant::now();
        worker.switch(switch(1, "VX"));
        assert!(wait_until(Duration::from_secs(1), || events
            .lock()
            .unwrap()
            .contains(&LiveEvent::Switched { generation: 1 })));
        assert!(t.elapsed() < Duration::from_secs(1));
        // Nach dem Wechsel kommt der Zustand noch einmal für den neuen Chart.
        assert!(wait_until(Duration::from_secs(1), || {
            let e = events.lock().unwrap();
            let at = e
                .iter()
                .position(|e| *e == LiveEvent::Switched { generation: 1 })
                .unwrap();
            e[at..].iter().any(|e| matches!(e, LiveEvent::Status(_)))
        }));
        worker.close();
    }

    #[test]
    fn closing_during_a_hanging_connect_ends_at_once() {
        // Ein Server, der annimmt, aber nie antwortet (hängender Handshake).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let holder = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(3));
            drop(socket);
        });
        let (events, emit) = collect();
        let mut worker = Worker::start(hub(port), request(), emit).unwrap();
        // Der Verbindungsversuch läuft und hängt.
        assert!(wait_until(Duration::from_secs(2), || !events
            .lock()
            .unwrap()
            .is_empty()));
        thread::sleep(Duration::from_millis(300));
        let handle = worker.thread.take().unwrap();
        assert!(!handle.is_finished());
        let closed = Instant::now();
        let _ = worker.commands.send(Command::Close);
        assert!(
            wait_until(Duration::from_secs(1), || handle.is_finished()),
            "Thread endet nicht"
        );
        assert!(closed.elapsed() < READ_SLICE * 3, "{:?}", closed.elapsed());
        assert_eq!(
            events.lock().unwrap().first(),
            Some(&LiveEvent::Status(Status::Loading))
        );
        holder.join().unwrap();
    }

    #[test]
    fn a_refused_connection_waits_and_counts_down() {
        // Freier Port ohne Server: Verbindung abgelehnt, dann 2 s Wartezeit.
        // Unter Windows dauert die Ablehnung auf 127.0.0.1 selbst etwa 2 s
        // (zwei Wiederholungen des SYN nach dem RST, Windows-Abnahme S5).
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let (events, emit) = collect();
        let mut worker = Worker::start(hub(port), request(), emit).unwrap();
        assert!(wait_until(Duration::from_secs(6), || {
            events
                .lock()
                .unwrap()
                .contains(&LiveEvent::Status(Status::Disconnected { retry_in: 1 }))
        }));
        let seen = events.lock().unwrap().clone();
        assert_eq!(seen[0], LiveEvent::Status(Status::Loading));
        assert_eq!(
            seen[1],
            LiveEvent::Status(Status::Disconnected { retry_in: 2 })
        );
        worker.close();
    }

    #[test]
    fn dropping_the_worker_closes_it() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let (_events, emit) = collect();
        let mut worker = Worker::start(hub(port), request(), emit).unwrap();
        let handle = worker.thread.take().unwrap();
        drop(worker);
        assert!(wait_until(Duration::from_secs(1), || handle.is_finished()));
    }

    #[test]
    fn a_closed_window_ends_the_thread() {
        // Stummer Server: Der Verbindungsversuch hinge bis zur Frist. Das
        // Fenster nimmt schon das erste Ereignis nicht mehr an; der Thread
        // endet trotzdem sofort, ohne Schließen-Befehl (Windows-Abnahme S5).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut worker = Worker::start(hub(port), request(), |_| false).unwrap();
        let handle = worker.thread.take().unwrap();
        assert!(wait_until(Duration::from_secs(1), || handle.is_finished()));
        drop(listener);
    }

    #[test]
    fn a_retry_after_the_wait_is_one_attempt_of_the_new_session() {
        // Codex und Gemini S5 R1: Die Sitzungsnummer wurde vor `step` gelesen.
        // Das Ergebnis des ersten neuen Versuchs ging verloren, sofort folgte
        // ein zweiter, während die erste Verbindung noch offen war (326).
        // Server, der annimmt und gleich schließt: jeder Versuch scheitert
        // schnell. Erwartet: Versuch bei 0 s, Wartezeit 2 s, Versuch bei 2 s,
        // dann Wartezeit 5 s.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        thread::spawn(move || {
            for socket in listener.incoming() {
                counter.fetch_add(1, Ordering::SeqCst);
                drop(socket);
            }
        });
        let (events, emit) = collect();
        let worker = Worker::start(hub(port), request(), emit).unwrap();
        assert!(wait_until(Duration::from_secs(8), || {
            events
                .lock()
                .unwrap()
                .contains(&LiveEvent::Status(Status::Disconnected { retry_in: 5 }))
        }));
        thread::sleep(Duration::from_millis(500));
        drop(worker);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let seen = events.lock().unwrap().clone();
        // Nach dem Countdown „lädt“, nie „neuer Versuch in 0 s“.
        assert!(!seen.contains(&LiveEvent::Status(Status::Disconnected { retry_in: 0 })));
        let loading = seen
            .iter()
            .filter(|e| **e == LiveEvent::Status(Status::Loading))
            .count();
        assert_eq!(loading, 2, "{seen:?}");
    }

    #[test]
    fn expired_stock_and_old_ohlc_are_previewed_without_reusing_them_for_ib() {
        use crate::cache::{DiskCache, SERIES_DIR, StoredInstrument, spec_key};
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().to_owned());
        let spy = crate::cache::tests::instrument();
        let spec = request().spec;
        let key = Hub::series_key(&spy, BarSize::M5);
        cache.save_instruments(&[StoredInstrument {
            spec: spec_key(&spec),
            month: None,
            until: wall() - 1,
            instrument: spy.clone(),
        }]);
        let path = dir.path().join(SERIES_DIR).join(format!("{key}.json"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let legacy = format!(
            r#"{{"version":1,"key":"{key}","bar_size":"5m","verified":600,"bars":[[300,1,3,1,2]]}}"#
        );
        std::fs::write(&path, &legacy).unwrap();
        let open =
            || Arc::new(Hub::new(hub(1).endpoint().clone()).with_cache(dir.path().to_owned()));
        let first = open();
        assert!(first.instrument(&spec, None).is_none());
        first.remember(
            &InstrumentSpec::parse("QQQ", None),
            None,
            &Instrument {
                con_id: 2,
                symbol: "QQQ".into(),
                local_symbol: "QQQ".into(),
                ..spy.clone()
            },
        );
        let shared = open();
        let (events, emit) = collect();
        let mut r = Run::new(shared.clone(), request(), emit);
        r.prime();
        let seen = events.lock().unwrap().clone();
        assert_eq!(seen[0], LiveEvent::Instrument(Box::new(spy.clone())));
        assert!(
            matches!(&seen[2], LiveEvent::Cached { bars, .. } if bars[0].close == 2.0 && bars[0].volume == 0.0)
        );
        assert!(r.raw.is_none() && r.instrument.is_none());
        assert!(shared.instrument(&spec, None).is_none());
        assert!(shared.instrument_in_memory(&spec, None).is_none());
        assert!(shared.display_instrument(&spec, Some("2026-12")).is_none());
        assert!(
            shared
                .display_instrument(&InstrumentSpec::parse("SPY", Some("ARCA")), None)
                .is_none()
        );
        assert!(
            shared.cached_series(&key).is_none(),
            "Vollabfrage bleibt nötig"
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), legacy);
        r.on(1, Input::Connected);
        assert_eq!(r.sup.step(Instant::now()), Step::Resolve);
        let fresh = Instrument { con_id: 3, ..spy };
        r.resolved(fresh.clone());
        r.prime();
        assert_eq!(r.instrument, Some(fresh.clone()));
        assert_eq!(
            events.lock().unwrap()[3],
            LiveEvent::Instrument(Box::new(fresh))
        );
    }

    #[test]
    fn the_cache_is_shown_before_the_connection() {
        // Funktion „Leistung“: Instrument und Reihe im Cache gehen ans
        // Fenster, noch bevor die TWS antwortet (hier: niemand hört).
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(
            Hub::new(crate::ib::Endpoint {
                host: "127.0.0.1".into(),
                port,
                client_id: 81,
            })
            .with_cache(dir.path().to_path_buf()),
        );
        let instrument = crate::cache::tests::instrument();
        let spec = InstrumentSpec::parse("SPY", None);
        hub.remember(&spec, None, &instrument);
        let bars = vec![Bar {
            time: 1_800_000_000,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        }];
        let key = Hub::series_key(&instrument, BarSize::M5);
        assert!(key.use_rth(), "Aktie: reguläre Handelszeit");
        hub.store_series(
            &key,
            kw_core::CachedSeries::new(BarSize::M5, bars.clone(), 1_800_000_000).unwrap(),
        );
        let (events, emit) = collect();
        let mut worker = Worker::start(hub, request(), emit).unwrap();
        assert!(wait_until(Duration::from_secs(2), || events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, LiveEvent::Status(_)))));
        let seen = events.lock().unwrap().clone();
        assert_eq!(seen[0], LiveEvent::Instrument(Box::new(instrument)));
        assert_eq!(
            seen[1],
            LiveEvent::Series {
                key,
                own_from: None
            }
        );
        assert_eq!(
            seen[2],
            LiveEvent::Cached {
                bars,
                epoch: 0,
                saved_at: None,
            }
        );
        assert_eq!(seen[3], LiveEvent::Status(Status::Loading));
        // Ein Wechsel gilt ab dem Ergebnis des Verbindungsversuchs; unter
        // Windows dauert die Ablehnung auf 127.0.0.1 etwa 2 s
        // (Windows-Prüfung Leistung). Also erst „getrennt“ abwarten.
        assert!(wait_until(Duration::from_secs(6), || events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(
                e,
                LiveEvent::Status(Status::Disconnected { .. })
            ))));
        // Wechsel auf eine Kerzengröße ohne Cache: nur das Instrument.
        worker.switch(Switch {
            generation: 1,
            spec,
            month: None,
            bar_size: BarSize::M1,
            extended_hours: false,
            continuous: false,
        });
        assert!(wait_until(Duration::from_secs(1), || events
            .lock()
            .unwrap()
            .contains(&LiveEvent::Switched { generation: 1 })));
        thread::sleep(Duration::from_millis(100));
        let seen = events.lock().unwrap().clone();
        let at = seen
            .iter()
            .position(|e| *e == LiveEvent::Switched { generation: 1 })
            .unwrap();
        assert!(matches!(seen[at + 1], LiveEvent::Instrument(_)));
        assert!(
            matches!(seen[at + 2], LiveEvent::Series { key: k, .. } if k.bar_size == BarSize::M1)
        );
        assert!(
            !seen[at..]
                .iter()
                .any(|e| matches!(e, LiveEvent::Cached { .. }))
        );
        worker.close();
    }

    /// ES-Kette aus vier aufeinanderfolgenden Quartalsmonaten A bis D
    /// (conId 1 bis 4), der aktuelle (C) nach heute, damit sein Eintrag im
    /// Kontrakt-Cache gilt. Feste Abstände von drei Monaten an jedem Datum
    /// (Codex R2).
    fn quarterly_chain() -> crate::continuous::Chain {
        use crate::continuous::Chain;
        use crate::select::FutureRoot;
        let today = jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date();
        let candidates = [
            contract("A", -1, 1),
            contract("B", 0, 2),
            contract("C", 1, 3),
            contract("D", 2, 4),
        ];
        assert!(candidates[2].last_trade_date.unwrap() > today);
        let chain = Chain::from_candidates(FutureRoot::Es, &candidates).unwrap();
        assert!(
            (2..=4).all(|id| chain.roll_start(id).is_some()),
            "eine Kette ohne Lücke"
        );
        chain
    }

    /// ES-Kontrakt `k` Quartale nach dem laufenden Quartal (Verfall am 15.).
    fn contract(local: &str, k: i64, con_id: i64) -> crate::select::Candidate {
        let today = jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date();
        let quarter =
            jiff::civil::Date::new(today.year(), (today.month() - 1) / 3 * 3 + 1, 15).unwrap();
        let last = quarter
            .checked_add(jiff::Span::new().try_months(3 * k).unwrap())
            .unwrap();
        let month = format!("{:04}{:02}", last.year(), last.month());
        crate::continuous::tests::es(local, &month, last, con_id)
    }

    #[test]
    fn without_a_stored_chain_the_cache_follows_the_chain() {
        use crate::continuous::RollOffset;
        use crate::select::FutureRoot;
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(
            Hub::new(crate::ib::Endpoint {
                host: "127.0.0.1".into(),
                port: 9,
                client_id: 81,
            })
            .with_cache(dir.path().to_path_buf()),
        );
        let chain = quarterly_chain();
        let front = chain.links()[2].instrument.clone();
        let spec = InstrumentSpec::Future(FutureRoot::Es);
        // Instrument und fortlaufende Reihe im Cache, die Kette nicht.
        hub.remember(&spec, None, &front);
        let key = Hub::continuous_key(&front, BarSize::M5);
        let bars = vec![Bar {
            time: chain.roll_start(3).unwrap() + 300,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        }];
        hub.store_series(
            &key,
            kw_core::CachedSeries::new(BarSize::M5, bars.clone(), 0).unwrap(),
        );
        let (events, emit) = collect();
        let request = LiveRequest {
            spec,
            month: None,
            bar_size: BarSize::M5,
            extended_hours: false,
            continuous: true,
        };
        let mut r = Run::new(hub.clone(), request, emit);
        r.prime();
        assert_eq!(
            *events.lock().unwrap(),
            [LiveEvent::Instrument(Box::new(front.clone()))],
            "ohne Kette steht die Reihe nicht fest"
        );
        assert!(!r.primed);
        // Die Kette kommt (hier aus einem anderen Chart); vor dem Stream
        // folgen Reihe, Rolls und Cache.
        hub.store_chain(chain.clone());
        hub.store_roll_offset(
            FutureRoot::Es,
            RollOffset {
                from: 2,
                to: 3,
                bar_size: BarSize::M5,
                offset: 4.0,
                compared_at: Some(1),
                cut: chain.bar_cut(3, BarSize::M5),
            },
        );
        let (_tx, rx) = crossbeam_channel::unbounded();
        let mut inbox = Inbox::new(rx);
        assert_eq!(r.settle_series(1, &mut inbox), Ok(()));
        let seen = events.lock().unwrap().clone();
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(
            seen[1],
            LiveEvent::Series {
                key,
                own_from: chain.bar_cut(3, BarSize::M5)
            }
        );
        assert!(matches!(&seen[2], LiveEvent::Rolls(m) if m.len() == 1));
        assert!(matches!(&seen[3], LiveEvent::Cached { bars: b, .. } if *b == bars));
        // Einmal je Start: ein neuer Anlauf des Streams meldet nichts mehr.
        assert_eq!(r.settle_series(2, &mut inbox), Ok(()));
        assert_eq!(events.lock().unwrap().len(), 4);
        // Kommt ein Vorgänger dazu, verwirft der Hub die Reihe; der nächste
        // Anlauf nimmt die neue Kette (Codex R2). Die Rolls sind dieselben:
        // nichts Neues.
        let epoch = hub.epoch(&key);
        let revision = hub.chain_revision(FutureRoot::Es);
        hub.store_chain(
            crate::continuous::Chain::from_candidates(FutureRoot::Es, &[contract("Z", -2, 5)])
                .unwrap(),
        );
        assert_eq!(hub.epoch(&key), epoch + 1);
        assert_eq!(hub.chain_revision(FutureRoot::Es), revision + 1);
        assert_eq!(r.settle_series(3, &mut inbox), Ok(()));
        let longer = r.chain.clone().unwrap();
        assert_eq!(longer.len(), 5);
        assert_eq!(events.lock().unwrap().len(), 4);
        // Ein anderer Chart lädt über den Roll A→B nach: Sein Versatz liegt
        // im Hub, der Snapshot derselben Reihe enthält dessen Kerzen. Die
        // Marken kommen vor ihm neu, einmal (Codex R3).
        hub.store_roll_offset(
            FutureRoot::Es,
            RollOffset {
                from: 1,
                to: 2,
                bar_size: BarSize::M5,
                offset: -2.0,
                compared_at: Some(1),
                cut: longer.bar_cut(2, BarSize::M5),
            },
        );
        let snapshot = || LiveEvent::Snapshot {
            session: 3,
            span: Span { from: 0, to: 1 },
            bars: Vec::new(),
            rejected: 0,
            epoch: epoch + 1,
        };
        r.snapshot(snapshot());
        r.snapshot(snapshot());
        let seen = events.lock().unwrap().clone();
        assert_eq!(seen.len(), 7, "{seen:?}");
        let LiveEvent::Rolls(marks) = &seen[4] else {
            panic!("{seen:?}")
        };
        assert_eq!(
            marks.iter().map(|m| m.shift).collect::<Vec<_>>(),
            [2.0, 4.0]
        );
        assert_eq!(seen[5], snapshot());
        assert_eq!(seen[6], snapshot());
    }

    /// ES-Kette B, C, D, in der C in drei Tagen verfällt: Der Roll auf D
    /// (acht Tage vor dem Verfall) ist vorbei, die App wählt noch C.
    fn rolled_chain() -> (crate::continuous::Chain, [Instrument; 3]) {
        use crate::continuous::Chain;
        use crate::select::FutureRoot;
        let today = jiff::tz::TimeZone::UTC.to_datetime(Timestamp::now()).date();
        let last = today.checked_add(jiff::Span::new().days(3)).unwrap();
        let month = |k: i64| {
            let d = last
                .checked_add(jiff::Span::new().try_months(3 * k).unwrap())
                .unwrap();
            (format!("{:04}{:02}", d.year(), d.month()), d)
        };
        let candidates: Vec<_> = [("B", -1, 2), ("C", 0, 3), ("D", 1, 4)]
            .into_iter()
            .map(|(name, k, id)| {
                let (m, d) = month(k);
                crate::continuous::tests::es(name, &m, d, id)
            })
            .collect();
        let chain = Chain::from_candidates(FutureRoot::Es, &candidates).unwrap();
        let links = chain.links();
        let instruments = [0, 1, 2].map(|i| links[i].instrument.clone());
        (chain, instruments)
    }

    #[test]
    fn after_the_roll_the_continuous_chart_streams_the_next_contract() {
        // Codex R3: Zwischen Roll und Verfall liefert die Auflösung noch C;
        // der fortlaufende Chart zeigt und streamt D, wie das Nachladen.
        use crate::select::FutureRoot;
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(
            Hub::new(crate::ib::Endpoint {
                host: "127.0.0.1".into(),
                port: 9,
                client_id: 81,
            })
            .with_cache(dir.path().to_path_buf()),
        );
        let (chain, [_, c, d]) = rolled_chain();
        assert!(chain.roll_start(d.con_id).unwrap() < Timestamp::now().as_second());
        let spec = InstrumentSpec::Future(FutureRoot::Es);
        hub.remember(&spec, None, &c);
        hub.store_chain(chain.clone());
        let request = |continuous| LiveRequest {
            spec: spec.clone(),
            month: None,
            bar_size: BarSize::H1,
            extended_hours: false,
            continuous,
        };
        let (events, emit) = collect();
        let mut r = Run::new(hub.clone(), request(true), emit);
        r.prime();
        let seen = events.lock().unwrap().clone();
        assert_eq!(
            seen[0],
            LiveEvent::Instrument(Box::new(d.clone())),
            "{seen:?}"
        );
        assert_eq!(
            seen[1],
            LiveEvent::Series {
                key: Hub::continuous_key(&d, BarSize::H1),
                own_from: chain.bar_cut(d.con_id, BarSize::H1),
            }
        );
        assert_eq!(r.raw.as_ref().map(|i| i.con_id), Some(c.con_id));
        // Roh bleibt es bei C.
        let (events, emit) = collect();
        let mut raw = Run::new(hub.clone(), request(false), emit);
        raw.prime();
        assert_eq!(
            events.lock().unwrap()[0],
            LiveEvent::Instrument(Box::new(c.clone()))
        );
        // Der Schalter „fortl.“ im selben Chart: nach dem Wechsel D, aus
        // ohne neue Auflösung wieder C.
        let toggle = |r: &mut Run<_>, generation, continuous| {
            r.switch(Switch {
                generation,
                spec: spec.clone(),
                month: None,
                bar_size: BarSize::H1,
                extended_hours: false,
                continuous,
            });
        };
        toggle(&mut raw, 1, true);
        let seen = events.lock().unwrap().clone();
        let at = seen
            .iter()
            .position(|e| *e == LiveEvent::Switched { generation: 1 })
            .unwrap();
        assert_eq!(seen[at + 1], LiveEvent::Instrument(Box::new(d.clone())));
        toggle(&mut raw, 2, false);
        let seen = events.lock().unwrap().clone();
        let at = seen
            .iter()
            .position(|e| *e == LiveEvent::Switched { generation: 2 })
            .unwrap();
        assert_eq!(seen[at + 1], LiveEvent::Instrument(Box::new(c.clone())));
        // Kennt der Hub die Handelszeiten von D (etwa aus einem anderen
        // Chart), gelten sie gleich.
        let hours = kw_core::hours::MarketHours::parse(
            &["20261207:1700-20261208:1600"],
            &jiff::tz::TimeZone::get("America/Chicago").unwrap(),
        )
        .unwrap();
        let mut d_known = d.clone();
        d_known.liquid_hours = Some(hours.clone());
        hub.remember(&InstrumentSpec::Contract(d.con_id), None, &d_known);
        let (events, emit) = collect();
        let mut r = Run::new(hub, request(true), emit);
        r.prime();
        assert_eq!(
            events.lock().unwrap()[0],
            LiveEvent::Instrument(Box::new(d_known))
        );
    }

    #[test]
    fn the_continuous_chart_takes_the_next_contract_exactly_at_the_roll() {
        // ESZ6 auf ESH7: Roll am 09.12.2026 um 17:00 Chicago (23:00 UTC),
        // acht Kalendertage vor dem Verfall am 18.12. Die Entscheidung des
        // Threads bekommt die Zeit übergeben und ist ohne Wanduhr prüfbar.
        use crate::select::FutureRoot;
        let chain = crate::continuous::tests::es_chain();
        let z6 = chain.position(15).unwrap();
        let old = chain.links()[z6].instrument.clone();
        let new = chain.links()[z6 + 1].instrument.clone();
        assert_eq!((&*old.local_symbol, &*new.local_symbol), ("ESZ6", "ESH7"));
        let roll = chain.roll_start(new.con_id).unwrap();
        assert_eq!(
            roll,
            "2026-12-09T23:00:00Z"
                .parse::<Timestamp>()
                .unwrap()
                .as_second()
        );
        let endpoint = || crate::ib::Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        };
        let hub = Arc::new(Hub::new(endpoint()));
        let request = LiveRequest {
            spec: InstrumentSpec::Future(FutureRoot::Es),
            month: None,
            bar_size: BarSize::H1,
            extended_hours: false,
            continuous: true,
        };
        let run_at = |times: &[i64]| {
            let (events, emit) = collect();
            let mut r = Run::new(hub.clone(), request.clone(), emit);
            r.chain = Some(chain.clone());
            r.raw = Some(old.clone());
            let switched: Vec<bool> = times.iter().map(|&t| r.refront(t)).collect();
            let seen = events.lock().unwrap().clone();
            (switched, seen)
        };
        let shown = |i: &Instrument| LiveEvent::Instrument(Box::new(i.clone()));
        // Eine Sekunde vor dem Roll ESZ6; zum Roll löst ESH7 ihn ab, danach
        // bleibt es ohne neue Meldung bei ESH7.
        let (switched, seen) = run_at(&[roll - 1, roll, roll + 3600]);
        assert_eq!(switched, [false, true, false]);
        assert_eq!(seen, [shown(&old), shown(&new)]);
        // Ein Chart, der erst nach dem Roll startet, zeigt gleich ESH7; das
        // ist kein Wechsel.
        let (switched, seen) = run_at(&[roll]);
        assert_eq!(switched, [false]);
        assert_eq!(seen, [shown(&new)]);
        // Mit Cache: Das Vorladen wählt den Kontrakt zur selben Zeit wie die
        // Entscheidung davor, nicht nach der Wanduhr (Codex Audit R1). Vor
        // und nach dem Roll geprüft, damit es zu jeder Uhrzeit greift.
        let dir = tempfile::tempdir().unwrap();
        let cached = Arc::new(Hub::new(endpoint()).with_cache(dir.path().to_path_buf()));
        cached.store_chain(chain.clone());
        let series = |i: &Instrument| LiveEvent::Series {
            key: Hub::continuous_key(i, BarSize::H1),
            own_from: chain.bar_cut(i.con_id, BarSize::H1),
        };
        for (t, front) in [(roll - 1, &old), (roll, &new)] {
            let (events, emit) = collect();
            let mut r = Run::new(cached.clone(), request.clone(), emit);
            r.raw = Some(old.clone());
            r.prime_at(t);
            let seen = events.lock().unwrap().clone();
            assert_eq!(seen[..2], [shown(front), series(front)], "{seen:?}");
        }
    }

    #[test]
    fn a_plain_futures_chart_takes_the_next_contract_after_the_expiry() {
        // ESZ6 endet am 18.12.2026 um 08:30 Chicago (14:30 UTC).
        use crate::select::FutureRoot;
        let chain = crate::continuous::tests::es_chain();
        let old = chain.links()[chain.position(15).unwrap()]
            .instrument
            .clone();
        assert_eq!(old.local_symbol, "ESZ6");
        let end = "2026-12-18T14:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let endpoint = || crate::ib::Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        };
        let request = |spec: InstrumentSpec, month: Option<&str>| LiveRequest {
            spec,
            month: month.map(str::to_owned),
            bar_size: BarSize::H1,
            extended_hours: false,
            continuous: false,
        };
        let root = InstrumentSpec::Future(FutureRoot::Es);
        let run = |request: LiveRequest| {
            let (_, emit) = collect();
            let mut r = Run::new(Arc::new(Hub::new(endpoint())), request, emit);
            r.on(1, Input::Connected);
            r.raw = Some(old.clone());
            r.instrument = Some(old.clone());
            r.primed = true;
            r
        };
        let mut r = run(request(root.clone(), None));
        assert!(!r.follow_expiry(end - 1));
        assert!(r.raw.is_some());
        assert!(r.follow_expiry(end));
        assert!(r.raw.is_none() && r.instrument.is_none() && !r.primed);
        assert!(!r.follow_expiry(end + 60), "nur einmal");
        // Endete der alte Stream schon mit einem Endzustand, geht es weiter.
        let mut r = run(request(root.clone(), None));
        r.on(1, Input::ResolveFailed(Fault::UnknownContract));
        assert_eq!(r.sup.step(Instant::now()), Step::Idle);
        assert!(r.follow_expiry(end));
        assert_ne!(r.sup.step(Instant::now()), Step::Idle);
        // Der fortlaufende Chart zeigt seit dem Roll schon ESH7: Er bleibt
        // am Stream, nur der aufgelöste Kontrakt rückt nach.
        let new = chain.links()[chain.position(15).unwrap() + 1]
            .instrument
            .clone();
        let mut r = run(LiveRequest {
            continuous: true,
            ..request(root.clone(), None)
        });
        r.chain = Some(chain.clone());
        r.instrument = Some(new.clone());
        assert!(!r.follow_expiry(end));
        assert_eq!(r.raw.as_ref().map(|i| i.con_id), Some(new.con_id));
        assert_eq!(r.instrument.as_ref().map(|i| i.con_id), Some(new.con_id));
        assert!(r.primed, "nichts neu begonnen");
        // Fester Monat und conId bleiben beim Kontrakt.
        for r in [
            request(root, Some("2026-12")),
            request(InstrumentSpec::Contract(old.con_id), None),
        ] {
            assert!(!run(r).follow_expiry(end + 60));
        }
    }

    #[test]
    fn a_continuous_chart_shows_its_rolls_and_own_series_before_the_connection() {
        use crate::continuous::RollOffset;
        use crate::select::FutureRoot;
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(
            Hub::new(crate::ib::Endpoint {
                host: "127.0.0.1".into(),
                port,
                client_id: 81,
            })
            .with_cache(dir.path().to_path_buf()),
        );
        let chain = quarterly_chain();
        let front = chain.links()[2].instrument.clone();
        let spec = InstrumentSpec::Future(FutureRoot::Es);
        hub.remember(&spec, None, &front);
        hub.store_chain(chain.clone());
        hub.store_roll_offset(
            FutureRoot::Es,
            RollOffset {
                from: 2,
                to: 3,
                bar_size: BarSize::M5,
                offset: 4.0,
                compared_at: Some(1),
                cut: chain.bar_cut(3, BarSize::M5),
            },
        );
        let bars = vec![Bar {
            time: chain.roll_start(3).unwrap() - 300,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        }];
        hub.store_series(
            &Hub::continuous_key(&front, BarSize::M5),
            kw_core::CachedSeries::new(BarSize::M5, bars.clone(), 0).unwrap(),
        );
        let start = |continuous| {
            let (events, emit) = collect();
            let request = LiveRequest {
                spec: spec.clone(),
                month: None,
                bar_size: BarSize::M5,
                extended_hours: false,
                continuous,
            };
            let worker = Worker::start(hub.clone(), request, emit).unwrap();
            assert!(wait_until(Duration::from_secs(2), || events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, LiveEvent::Status(_)))));
            drop(worker);
            events.lock().unwrap().clone()
        };
        let seen = start(true);
        assert_eq!(seen[0], LiveEvent::Instrument(Box::new(front.clone())));
        // Die Reihe steht vor den Kerzen fest; das Nachladen folgt ihr.
        assert_eq!(
            seen[1],
            LiveEvent::Series {
                key: Hub::continuous_key(&front, BarSize::M5),
                own_from: chain.bar_cut(3, BarSize::M5),
            }
        );
        let LiveEvent::Rolls(marks) = &seen[2] else {
            panic!("{seen:?}")
        };
        assert_eq!(marks.len(), 1);
        assert_eq!(
            (marks[0].from.name.as_str(), marks[0].to.name.as_str()),
            ("B", "C")
        );
        assert_eq!((marks[0].offset, marks[0].shift), (4.0, 4.0));
        assert_eq!(marks[0].time, chain.bar_cut(3, BarSize::M5).unwrap());
        assert!(matches!(&seen[3], LiveEvent::Cached { bars: b, .. } if *b == bars));
        // Ohne den Schalter die rohe Reihe: nichts im Cache, keine Rolls.
        let seen = start(false);
        assert_eq!(seen[0], LiveEvent::Instrument(Box::new(front.clone())));
        assert_eq!(
            seen[1],
            LiveEvent::Series {
                key: Hub::series_key_for(&front, BarSize::M5, false),
                own_from: None,
            }
        );
        assert!(
            !seen
                .iter()
                .any(|e| matches!(e, LiveEvent::Rolls(_) | LiveEvent::Cached { .. })),
            "{seen:?}"
        );
    }

    #[test]
    fn two_charts_share_the_attempt_of_one_connection() {
        // Mehrere Charts: Server, der annimmt und gleich schließt. Beide
        // Worker hängen am selben Hub; der erste Versuch ist ein einziger,
        // und beide warten danach auf ihren Neustart.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        thread::spawn(move || {
            for socket in listener.incoming() {
                counter.fetch_add(1, Ordering::SeqCst);
                drop(socket);
            }
        });
        let hub = hub(port);
        let (a_events, a_emit) = collect();
        let (b_events, b_emit) = collect();
        let a = Worker::start(hub.clone(), request(), a_emit).unwrap();
        let b = Worker::start(hub, request(), b_emit).unwrap();
        let waiting = |events: &Arc<Mutex<Vec<LiveEvent>>>| {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, LiveEvent::Status(Status::Disconnected { .. })))
        };
        assert!(wait_until(Duration::from_secs(1), || waiting(&a_events)
            && waiting(&b_events)));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        drop((a, b));
    }

    #[test]
    fn use_rth_for_applies_eth_only_to_intraday_stocks() {
        let mut inst = Instrument {
            con_id: 1,
            kind: InstrumentKind::Stock,
            symbol: "SPY".into(),
            local_symbol: "SPY".into(),
            exchange: "SMART".into(),
            primary_exchange: Some("ARCA".into()),
            trading_class: "SPY".into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        };
        assert!(use_rth_for(&inst, BarSize::M5, false));
        assert!(!use_rth_for(&inst, BarSize::M5, true));
        assert!(!use_rth_for(&inst, BarSize::H4, true));
        assert!(use_rth_for(&inst, BarSize::D1, true));
        assert!(use_rth_for(&inst, BarSize::W1, true));
        let rth_key = Hub::series_key_for(&inst, BarSize::M5, false);
        let eth_key = Hub::series_key_for(&inst, BarSize::M5, true);
        assert_ne!(rth_key, eth_key);
        // Nicht-US-Aktie (EUR / Europe/Berlin) bleibt trotz ETH-Schalter regulär.
        let mut eur_stock = inst.clone();
        eur_stock.currency = "EUR".into();
        eur_stock.time_zone = "Europe/Berlin".into();
        assert!(use_rth_for(&eur_stock, BarSize::M5, true));
        inst.kind = InstrumentKind::Index;
        assert!(use_rth_for(&inst, BarSize::M5, true));
        inst.kind = InstrumentKind::Future;
        assert!(!use_rth_for(&inst, BarSize::M5, false));
        assert!(!use_rth_for(&inst, BarSize::D1, false));
    }
}
