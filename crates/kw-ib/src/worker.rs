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

use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use jiff::Timestamp;
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, Span};

use crate::classify::classify;
use crate::feed::{Tap, Tapped};
use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session};
use crate::live::{Fault, Input, Notice, READ_SLICE, Status, Step, Supervisor};
use crate::select::InstrumentSpec;

/// Was der Chart live zeigen soll.
#[derive(Debug, Clone)]
pub struct LiveRequest {
    pub spec: InstrumentSpec,
    /// Futures: Kontraktmonat `JJJJ-MM`; sonst der nächste nicht abgelaufene.
    pub month: Option<String>,
    pub bar_size: BarSize,
    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen (`1m`–`4h`).
    pub extended_hours: bool,
}

/// Nur reguläre Handelszeit bei Aktien und Indizes, volle Zeit bei
/// Futures (wie `kw-probe fetch`). Die Dauer des Snapshots ist
/// [`default_duration`](crate::ib::default_duration).
pub fn use_rth(instrument: &Instrument) -> bool {
    instrument.kind != InstrumentKind::Future
}

/// Handelszeit einer Reihe: Futures immer voll (`false`), Indizes immer
/// regulär (`true`), US-Aktien/ETFs ([`Instrument::supports_us_eth`]) regulär
/// außer mit Vor-/Nachbörse (`extended_hours`) auf Intraday-Zeiträumen
/// (`1m`–`4h`). Nicht-US-Aktien bleiben stets bei regulärer Handelszeit.
pub fn use_rth_for(instrument: &Instrument, bar_size: BarSize, extended_hours: bool) -> bool {
    match instrument.kind {
        InstrumentKind::Future => false,
        InstrumentKind::Index => true,
        InstrumentKind::Stock => {
            !(extended_hours && !bar_size.is_dated() && instrument.supports_us_eth())
        }
    }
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
    instrument: Option<Instrument>,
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
}

impl<E: FnMut(LiveEvent) -> bool> Run<E> {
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
        if self.instrument.as_ref() != Some(&instrument) {
            self.instrument = Some(instrument.clone());
            self.send(LiveEvent::Instrument(Box::new(instrument)));
        }
    }

    /// Zeigt den Cache sofort: das Instrument, falls der Hub es kennt, und
    /// die Kerzen der Reihe. Höchstens einmal je Start und Wechsel.
    fn prime(&mut self) {
        if self.primed || !self.hub.has_cache() {
            return;
        }
        if self.instrument.is_none()
            && let Some(instrument) = self
                .hub
                .instrument(&self.request.spec, self.request.month.as_deref())
        {
            self.remembered = true;
            self.show_instrument(instrument);
        }
        let Some(instrument) = &self.instrument else {
            return;
        };
        self.primed = true;
        let key = Hub::series_key_for(
            instrument,
            self.request.bar_size,
            self.request.extended_hours,
        );
        if let Some((cached, epoch)) = self.hub.cached_series(&key) {
            log::info!("Reihe {key}: {} Kerzen aus dem Cache", cached.bars().len());
            self.send(LiveEvent::Cached {
                bars: cached.bars().to_vec(),
                epoch,
                saved_at: cached.saved_at(),
            });
        }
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
                log::info!(
                    "Sitzung {session}: Snapshot mit {} Kerzen, {rejected} abgewiesen, Epoche {epoch}",
                    bars.len(),
                );
                self.send(LiveEvent::Snapshot {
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
        if let Some(old) = &self.instrument {
            self.hub.forget(
                &self.request.spec,
                self.request.month.as_deref(),
                old.con_id,
            );
        }
        self.reresolved = true;
        self.remembered = false;
        self.instrument = None;
        // Der neue Kontrakt hat eine eigene Reihe im Cache.
        self.primed = false;
        self.pending.clear();
        self.sup.switch(false);
        true
    }

    /// Übernimmt einen Wechsel: Abo abbrechen, Anfrage tauschen, neue
    /// Sitzung im Supervisor, dann [`LiveEvent::Switched`]. Bleibt das
    /// Instrument, folgt es gleich noch einmal für den neuen Chart.
    fn switch(&mut self, switch: Switch) {
        let keep = switch.spec == self.request.spec && switch.month == self.request.month;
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
        if !keep {
            self.instrument = None;
            self.remembered = false;
            self.reresolved = false;
        }
        // Den Stream verlassen; ohne andere Charts endet er.
        drop(self.conn.as_mut().and_then(|c| c.sub.take()));
        self.pending.clear();
        self.primed = false;
        self.sup.switch(keep);
        self.send(LiveEvent::Switched {
            generation: switch.generation,
        });
        if let Some(instrument) = self.instrument.clone() {
            self.send(LiveEvent::Instrument(Box::new(instrument)));
        }
        self.prime();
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
    fn notices(&mut self, session: u64, notices: Vec<ibapi::Notice>) {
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
        if let Some((lh, th)) = self.hub.cached_hours(instrument.con_id)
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
        if !self.hub.claim_hours_refresh(instrument.con_id) {
            return true;
        }
        let Some(c) = self.conn.as_mut() else {
            self.hub.release_hours_refresh(instrument.con_id);
            return true;
        };
        let by_id = InstrumentSpec::Contract(instrument.con_id);
        match inbox.pause(c.session.wait_before_resolve(&by_id)) {
            Woke::Timeout => match c.session.resolve(&by_id, None, None) {
                Ok(fresh) if fresh.con_id == instrument.con_id => {
                    instrument.liquid_hours = fresh.liquid_hours.clone();
                    instrument.trading_hours = fresh.trading_hours.clone();
                    self.hub.update_hours(
                        instrument.con_id,
                        fresh.liquid_hours,
                        fresh.trading_hours,
                    );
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
                self.hub.release_hours_refresh(instrument.con_id);
                return false;
            }
        }
        true
    }

    /// Liest Meldungen und Abo bis höchstens `until`; ein Befehl in
    /// `inbox` beendet das Lesen sofort.
    fn read(&mut self, inbox: &mut Inbox, session: u64, until: Instant) {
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
    let mut r = Run {
        hub,
        request,
        emit,
        sup: Supervisor::new(),
        conn: None,
        instrument: None,
        primed: false,
        remembered: false,
        reresolved: false,
        pending: VecDeque::new(),
        last_hours_check: Instant::now(),
        gone: false,
    };
    r.prime();
    let mut shown: Option<Status> = None;
    'run: while !inbox.closing() {
        if let Some(switch) = inbox.switch.take() {
            r.switch(switch);
            // Der neue Chart beginnt ohne Zustand: ihn sicher senden.
            shown = None;
        }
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
                    r.show_instrument(instrument);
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
                let resolved = c.session.resolve(spec, month, None);
                match resolved {
                    Ok(instrument) => {
                        log::info!(
                            "Sitzung {session}: {} aufgelöst (conId {})",
                            instrument.local_symbol,
                            instrument.con_id
                        );
                        r.hub.remember(spec, month, &instrument);
                        r.remembered = false;
                        r.show_instrument(instrument);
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
                // Am laufenden Stream der Reihe oder an einem neuen; die
                // Bremse wartet dessen Thread ab.
                let started = match (r.conn.as_ref(), r.instrument.as_ref()) {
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
                    // (`transport/sync.rs:686`). Die TWS hat damit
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
                use_rth: false,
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
        assert!(key.use_rth, "Aktie: reguläre Handelszeit");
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
            LiveEvent::Cached {
                bars,
                epoch: 0,
                saved_at: None,
            }
        );
        assert_eq!(seen[2], LiveEvent::Status(Status::Loading));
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
            !seen[at..]
                .iter()
                .any(|e| matches!(e, LiveEvent::Cached { .. }))
        );
        worker.close();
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
