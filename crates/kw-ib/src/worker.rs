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
//! - Ein Snapshot wird vor dem Senden als Reihe geprüft ([`Series::new`]);
//!   ist er ungültig, gilt das als Fehler auf dem Abo (Neustart). Mit ihm
//!   geht der Zeitraum, den IB mit `End` meldet ([`Span`]).
//! - Je Runde erst [`Supervisor::step`], dann Abbau, Zustand und
//!   Sitzungsnummer: `step` beginnt nach der Wartezeit die neue Sitzung,
//!   und ihr Ergebnis muss diese Nummer tragen (Codex und Gemini S5 R1).
//! - Die Bremse ([`Throttle`]) wird vor dem Auflösen und vor dem Stream
//!   unterbrechbar abgewartet.
//! - Wechsel ([`Worker::switch`]): anderes Symbol oder andere Kerzengröße
//!   über dieselbe Verbindung. Der Thread übernimmt ihn zwischen zwei
//!   Schritten, bricht das Abo ab und meldet [`LiveEvent::Switched`]; alle
//!   Ereignisse danach gehören zur neuen Anfrage, alle davor zur alten.
//! - Mehrere Charts: Die Verbindung kommt vom [`Hub`], den alle Worker
//!   eines Programms teilen. Der Abbau einer Sitzung bricht nur das eigene
//!   Abo ab; getrennt wird, wenn das Lebenszeichen ausbleibt
//!   ([`Hub::lost`]), dann für alle Charts.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ibapi::market_data::historical::HistoricalBarUpdate;
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, Series, Span};

use crate::classify::classify;
use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session, default_duration, map_bars};
use crate::live::{Fault, Input, Notice, READ_SLICE, Status, Step, Supervisor};
use crate::select::InstrumentSpec;

/// Was der Chart live zeigen soll.
#[derive(Debug, Clone)]
pub struct LiveRequest {
    pub spec: InstrumentSpec,
    /// Futures: Kontraktmonat `JJJJ-MM`; sonst der nächste nicht abgelaufene.
    pub month: Option<String>,
    pub bar_size: BarSize,
}

/// Nur reguläre Handelszeit bei Aktien, volle Zeit bei Futures (wie
/// `kw-probe fetch`). Die Dauer des Snapshots ist
/// [`default_duration`](crate::ib::default_duration).
pub fn use_rth(instrument: &Instrument) -> bool {
    instrument.kind == InstrumentKind::Stock
}

/// Ereignis für das Fenster.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// Das Instrument ist aufgelöst (einmal je Lauf).
    Instrument(Box<Instrument>),
    Status(Status),
    /// Vollständiger, geprüfter Snapshot der Sitzung `session` über den
    /// Zeitraum `span`; `rejected` Kerzen verletzten eine Prüfregel und
    /// fehlen.
    Snapshot {
        session: u64,
        span: Span,
        bars: Vec<Bar>,
        rejected: u32,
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

/// Anderes Symbol oder andere Kerzengröße im selben Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    /// Nummer des Wechsels, vom Fenster vergeben und steigend.
    pub generation: u64,
    pub spec: InstrumentSpec,
    /// Futures: Kontraktmonat `JJJJ-MM`; sonst der nächste nicht abgelaufene.
    pub month: Option<String>,
    pub bar_size: BarSize,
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
        let (commands, rx) = mpsc::channel();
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

/// Eine verbundene Sitzung samt Abo. Das Abo steht vorn: Es fällt vor der
/// Sitzung weg, solange die Verbindung den Abbruch noch senden kann.
struct Conn {
    sub: Option<Subscription<HistoricalBarUpdate>>,
    session: Session,
    /// Nummer der Verbindung im [`Hub`].
    link: u64,
}

/// Abo abbrechen und die Session abgeben, in einem abgelösten Thread. Die
/// Verbindung trennt erst, wenn niemand mehr an ihr hängt.
fn teardown(conn: Option<Conn>) {
    let Some(c) = conn else { return };
    let spawned = thread::Builder::new()
        .name("kw-ib-teardown".into())
        .spawn(move || {
            if let Some(sub) = &c.sub {
                sub.cancel();
            }
            drop(c);
        });
    if let Err(e) = spawned {
        log::warn!("Abbau ohne eigenen Thread nicht möglich: {e}");
    }
}

/// Befehle des Fensters. Ein Wechsel wird gemerkt und zwischen zwei
/// Schritten übernommen; mehrere in Folge zählen nur mit dem letzten.
struct Inbox {
    rx: Receiver<Command>,
    switch: Option<Switch>,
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
    fn take(&mut self, command: Command) -> Woke {
        match command {
            Command::Close => Woke::Close,
            Command::Switch(s) => {
                self.switch = Some(s);
                Woke::Switch
            }
        }
    }

    /// `true`, wenn das Fenster schließen will (Befehl oder Kanal zu).
    /// Wechsel werden dabei gemerkt.
    fn closing(&mut self) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(c) => {
                    if self.take(c) == Woke::Close {
                        return true;
                    }
                }
                Err(TryRecvError::Disconnected) => return true,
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
            Err(RecvTimeoutError::Disconnected) => Woke::Close,
            Err(RecvTimeoutError::Timeout) => Woke::Timeout,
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

/// Bricht nur das Abo ab, in einem abgelösten Thread; die Verbindung
/// bleibt (Wechsel).
fn cancel(sub: Subscription<HistoricalBarUpdate>) {
    let spawned = thread::Builder::new()
        .name("kw-ib-cancel".into())
        .spawn(move || {
            sub.cancel();
            drop(sub);
        });
    if let Err(e) = spawned {
        log::warn!("Abbruch des Abos ohne eigenen Thread nicht möglich: {e}");
    }
}

/// Symbol für das Log.
fn describe(spec: &InstrumentSpec) -> String {
    match spec {
        InstrumentSpec::Stock { symbol, .. } => symbol.clone(),
        InstrumentSpec::Future(root) => format!("{root:?}").to_ascii_uppercase(),
    }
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
    snapshot: Vec<Bar>,
    rejected: u32,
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

    /// Börsenzeitzone des Instruments: Tages- und Wochenkerzen beginnen um
    /// Mitternacht dort ([`map_bars`]).
    fn zone(&self) -> Option<jiff::tz::TimeZone> {
        self.instrument
            .as_ref()
            .and_then(Instrument::exchange_time_zone)
    }

    /// Verarbeitet ein Element des Abos und gibt die Eingabe für den
    /// Supervisor zurück.
    fn item(
        &mut self,
        session: u64,
        item: Result<SubscriptionItem<HistoricalBarUpdate>, ibapi::Error>,
    ) -> Input {
        match item {
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::Historical(h))) => {
                let mapped = map_bars(&h.bars, self.request.bar_size, self.zone().as_ref());
                self.rejected += mapped.rejected;
                self.snapshot.extend(mapped.bars);
                Input::Historical
            }
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::End { start, end })) => {
                let bars = std::mem::take(&mut self.snapshot);
                let span = Span {
                    from: start.unix_timestamp(),
                    to: end.unix_timestamp(),
                };
                if span.to < span.from {
                    // Die Reihe nähme den Snapshot nicht an und bliebe bei
                    // der alten Sitzung stehen (Codex S5 R2): neu anfragen.
                    log::warn!("Sitzung {session}: Snapshot mit umgekehrtem Zeitraum");
                    return Input::StreamError(Fault::Other);
                }
                match Series::new(self.request.bar_size, bars) {
                    Ok(series) => {
                        log::info!(
                            "Sitzung {session}: Snapshot mit {} Kerzen, {} abgewiesen",
                            series.len(),
                            self.rejected
                        );
                        let rejected = std::mem::take(&mut self.rejected);
                        self.send(LiveEvent::Snapshot {
                            session,
                            span,
                            bars: series.bars().to_vec(),
                            rejected,
                        });
                        Input::End
                    }
                    Err(e) => {
                        log::warn!("Sitzung {session}: Snapshot ungültig: {e}");
                        Input::StreamError(Fault::Other)
                    }
                }
            }
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::Update(b))) => {
                let mapped = map_bars(&[b], self.request.bar_size, self.zone().as_ref());
                match mapped.bars.first() {
                    Some(&bar) => self.send(LiveEvent::Update { session, bar }),
                    None => {
                        log::warn!("Sitzung {session}: Update verletzt eine Prüfregel");
                        self.send(LiveEvent::Rejected { session });
                    }
                }
                Input::Update
            }
            Ok(SubscriptionItem::Notice(n)) => {
                log::info!(
                    "Sitzung {session}: Meldung auf dem Abo [{}] {:?}: {}",
                    n.code,
                    classify(n.code, &n.message),
                    n.message
                );
                Input::Notice(Notice::new(n.code, &n.message))
            }
            Err(e) => {
                let e = IbError::from_api(e, "Stream");
                log::warn!("Sitzung {session}: {e}");
                Input::StreamError(Fault::of(e.class()))
            }
        }
    }

    /// Übernimmt einen Wechsel: Abo abbrechen, Anfrage tauschen, neue
    /// Sitzung im Supervisor, dann [`LiveEvent::Switched`]. Bleibt das
    /// Instrument, folgt es gleich noch einmal für den neuen Chart.
    fn switch(&mut self, switch: Switch) {
        let keep = switch.spec == self.request.spec && switch.month == self.request.month;
        log::info!(
            "Wechsel {}: {} {}",
            switch.generation,
            describe(&switch.spec),
            switch.bar_size.as_str()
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
        if !keep {
            self.instrument = None;
        }
        if let Some(sub) = self.conn.as_mut().and_then(|c| c.sub.take()) {
            cancel(sub);
        }
        self.snapshot.clear();
        self.rejected = 0;
        self.sup.switch(keep);
        self.send(LiveEvent::Switched {
            generation: switch.generation,
        });
        if let Some(instrument) = self.instrument.clone() {
            self.send(LiveEvent::Instrument(Box::new(instrument)));
        }
    }

    /// Nach einem Fehler ohne Antwort der TWS (Frist, Socket): Antwortet
    /// die Verbindung auch auf ein Lebenszeichen nicht, wird sie für alle
    /// Charts getrennt. Sonst hinge ein Chart, der noch nie bis zum Stream
    /// kam, sich bei jedem Neustart wieder an eine tote Verbindung (Codex
    /// Mehrere Charts R1).
    fn probe(&mut self, e: &IbError) {
        if !matches!(e, IbError::Timeout(_) | IbError::Api(_)) {
            return;
        }
        let Some(c) = self.conn.as_mut() else { return };
        match c.session.heartbeat() {
            Ok(()) | Err(IbError::Tws { .. }) => {}
            Err(p) => {
                log::warn!("Verbindung {} antwortet nicht: {p}", c.link);
                self.hub.lost(c.link);
            }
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

    /// Liest Meldungen und Abo bis höchstens `until`.
    fn read(&mut self, session: u64, until: Instant) {
        let Some(conn) = self.conn.take() else {
            self.on(session, Input::StreamEnded);
            return;
        };
        self.notices(session, conn.session.drain_notices());
        if self.sup.teardown_pending() {
            // Eine Meldung hat die Sitzung schon beendet.
        } else if let Some(sub) = conn.sub.as_ref() {
            let wait = until.saturating_duration_since(Instant::now());
            let mut next = sub.next_timeout(wait);
            while let Some(item) = next {
                let input = self.item(session, item);
                self.on(session, input);
                // Auch bei dauernd eintreffenden Daten an der Frist aufhören,
                // damit Befehle und Lebenszeichen drankommen.
                if self.sup.teardown_pending() || Instant::now() >= until {
                    break;
                }
                next = sub.try_next();
            }
            if sub.is_terminated() && !self.sup.teardown_pending() {
                self.on(session, Input::StreamEnded);
            }
        } else {
            thread::sleep(until.saturating_duration_since(Instant::now()));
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
    let mut inbox = Inbox { rx, switch: None };
    let mut r = Run {
        hub,
        request,
        emit,
        sup: Supervisor::new(),
        conn: None,
        instrument: None,
        snapshot: Vec::new(),
        rejected: 0,
        gone: false,
    };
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
            teardown(r.conn.take());
            r.snapshot.clear();
            r.rejected = 0;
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
                        "Sitzung {session}: {} wie im anderen Chart (conId {})",
                        instrument.local_symbol,
                        instrument.con_id
                    );
                    r.instrument = Some(instrument.clone());
                    r.send(LiveEvent::Instrument(Box::new(instrument)));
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
                        r.instrument = Some(instrument.clone());
                        r.send(LiveEvent::Instrument(Box::new(instrument)));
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
                let duration = default_duration(bar_size);
                let started = match (r.conn.as_mut(), r.instrument.as_ref()) {
                    (Some(c), Some(instrument)) => {
                        let use_rth = use_rth(instrument);
                        let wait = c
                            .session
                            .wait_before_stream(instrument, bar_size, use_rth, duration);
                        match inbox.pause(wait) {
                            Woke::Timeout => {}
                            Woke::Switch => continue,
                            Woke::Close => break,
                        }
                        c.session
                            .stream(instrument, bar_size, use_rth, duration)
                            .map(|sub| c.sub = Some(sub))
                    }
                    _ => Err(IbError::Data("keine Sitzung oder kein Instrument".into())),
                };
                match started {
                    Ok(()) => {
                        r.snapshot.clear();
                        r.rejected = 0;
                        r.on(session, Input::StreamStarted);
                    }
                    Err(e) => {
                        log::warn!("Sitzung {session}: {e}");
                        r.probe(&e);
                        r.on(session, Input::StreamFailed(Fault::of(e.class())));
                    }
                }
            }
            Step::Read { until } => r.read(session, until),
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
    teardown(r.conn.take());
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
        }
    }

    #[test]
    fn the_inbox_keeps_the_last_switch_and_wakes_for_it() {
        let (tx, rx) = mpsc::channel();
        let mut inbox = Inbox { rx, switch: None };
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
}
