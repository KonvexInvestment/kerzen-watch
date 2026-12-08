//! Kurse der Watchlist (Funktion „Watchlist“): letzter Kurs und Schluss
//! des Vortags je Symbol, über die gemeinsame Verbindung ([`Hub`]).
//!
//! - Ein eigener Thread ([`QuoteWorker`]) für alle Fenster. Er hängt sich
//!   wie ein Chart an die Verbindung, beginnt aber nie selbst einen
//!   Versuch ([`Hub::current`]): Verbinden, Wartezeiten und Lebenszeichen
//!   sind Sache der Charts. Eine getrennte Verbindung sieht er an
//!   `is_connected` und hängt sich an die nächste.
//! - Kontrakte: zuerst aus dem Speicher des Hubs (ein Chart hat das Symbol
//!   gerade aufgelöst), sonst selbst gesucht, aber nur, wenn die Bremse
//!   [`QUIET`] lang frei war. So gehen Charts beim Start und beim Wechsel
//!   vor, und die Watchlist füllt sich in den Pausen. Gesucht wird in einem
//!   Hilfsthread an einer eigenen Session, damit eine langsame Suche die
//!   Kurse nicht anhält; reihum, damit ein scheiterndes Symbol die übrigen
//!   nicht aufhält (Codex Watchlist R1).
//! - Kurse: ein laufendes Abo (`reqMktData`) je Symbol, im Abstand
//!   [`SUBSCRIBE_GAP`]; nicht über die Bremse, die den Abfragen von Historie
//!   und Kontrakten gilt. Den Marktdatentyp schaltet das Programm nicht um
//!   (keine Einstellungen über die API): Fehlt ein Kursabo bei IB, steht
//!   „kein Abo“ in der Liste; liefert die TWS verzögerte Kurse, sind sie
//!   so markiert ([`QuoteRow::delayed`]).
//! - Veraltet ([`QuoteRow::stale`]) sind alle Kurse ohne Verbindung, nach
//!   1100 bis 1101/1102 und solange eine Kursfarm gestört ist (2103 bis
//!   2104). Nach 1101 (Daten verloren) wird jedes Abo neu gestellt, im
//!   selben Abstand wie neue Abos; ein neues Abo beginnt ohne alte Werte,
//!   damit kein neuer Kurs mit einem alten Schluss verrechnet wird.
//! - Scheitert ein Symbol, versucht der Thread es nach [`RETRY`] erneut. Ein
//!   Futures-Kontrakt wird nach seinem Handelsende neu gesucht; bei einem
//!   festen Kontrakt über seine conId ([`InstrumentSpec::Contract`]) ergibt
//!   das einen Fehler („unbekannt“), keinen anderen Monat.
//! - Die Liste geht höchstens alle [`EMIT_EVERY`] an die Fenster, als
//!   ganzer Stand in der Reihenfolge der Watchlist.
//! - Symbole nur aus der Gruppe „Depot“ ([`Listed::background`]) gehören
//!   zum Hintergrund: Suche und Abo erst, wenn er dran ist
//!   ([`Session::background_turn`]: 30 s nach dem Verbinden, dann höchstens
//!   alle 2,5 s, geteilt mit Vorladen und Positionen).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ibapi::contracts::tick_types::TickType;
use ibapi::market_data::MarketDataType;
use ibapi::market_data::realtime::TickTypes;
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use jiff::Timestamp;
use kw_core::Instrument;

use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session};
use crate::live::{Fault, Notice};
use crate::select::{InstrumentSpec, SelectError};

/// So lange muss die Bremse frei sein, bevor die Watchlist einen Kontrakt
/// sucht oder das Vorladen eine Reihe lädt ([`crate::prefetch`]). Die
/// Abfragen eines Charts (Auflösen, Stream) folgen ohne Pause aufeinander
/// (Funktion „Schneller“); bis dahin waren es 2,5 s, länger als die 2 s
/// zwischen zwei Abfragen nach der alten Bremse.
pub const QUIET: Duration = Duration::from_secs(1);
/// Abstand zwischen zwei Kursabos (auch beim Erneuern: Abbruch und neues
/// Abo zusammen).
pub const SUBSCRIBE_GAP: Duration = Duration::from_millis(250);
/// Nach einem Fehler wird ein Symbol so viel später erneut versucht.
pub const RETRY: Duration = Duration::from_secs(60);
/// Höchstens so oft geht der Stand an die Fenster.
pub const EMIT_EVERY: Duration = Duration::from_millis(250);
/// Abstand, in dem der Thread ohne Verbindung nach einer fragt.
pub const RECONNECT: Duration = Duration::from_secs(1);
/// Takt des Threads ohne Ereignisse.
const TICK: Duration = Duration::from_millis(100);
/// Hinweise der TWS zu einem Abo ohne Kursrechte (`ibapi`: Hinweise, kein
/// Abbruch des Abos).
const NO_ENTITLEMENT: [i32; 3] = [10089, 10090, 10091];
/// Hinweis der TWS: Es kommen verzögerte Kurse.
const DELAYED_NOTICE: i32 = 10167;

/// Letzter Kurs und Schluss des Vortags.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Quote {
    pub last: Option<f64>,
    pub close: Option<f64>,
}

impl Quote {
    /// Übernimmt einen Tick; `true`, wenn sich etwas geändert hat.
    /// Verzögerte Kurse zählen wie laufende; Preise ≤ 0 (bei IB „keiner“)
    /// nicht.
    pub fn apply(&mut self, tick: &TickTypes) -> bool {
        let (kind, price) = match tick {
            TickTypes::Price(p) => (&p.tick_type, p.price),
            TickTypes::PriceSize(p) => (&p.price_tick_type, p.price),
            _ => return false,
        };
        if !(price.is_finite() && price > 0.0) {
            return false;
        }
        let slot = match kind {
            TickType::Last | TickType::DelayedLast => &mut self.last,
            TickType::Close | TickType::DelayedClose => &mut self.close,
            _ => return false,
        };
        let changed = *slot != Some(price);
        *slot = Some(price);
        changed
    }

    /// Änderung gegen den Schluss des Vortags in Prozent.
    pub fn change_percent(&self) -> Option<f64> {
        let (last, close) = (self.last?, self.close?);
        (close > 0.0).then(|| (last - close) / close * 100.0)
    }
}

/// Echtzeit-Handelskurs (`TickType::Last`, nie verzögert) für die
/// ungepufferte Alarm-Auswertung vor dem 250-ms-UI-Batching.
fn realtime_last_price(tick: &TickTypes) -> Option<f64> {
    let (kind, price) = match tick {
        TickTypes::Price(p) => (&p.tick_type, p.price),
        TickTypes::PriceSize(p) => (&p.price_tick_type, p.price),
        _ => return None,
    };
    (matches!(kind, TickType::Last) && price.is_finite() && price > 0.0).then_some(price)
}

/// `true` bei einem Tick mit verzögertem Kurs oder der Meldung, dass
/// verzögerte Kurse kommen; `false` bei laufenden; `None`, wenn der Tick
/// nichts darüber sagt.
fn delayed_tick(tick: &TickTypes) -> Option<bool> {
    let kind = match tick {
        TickTypes::Price(p) => &p.tick_type,
        TickTypes::PriceSize(p) => &p.price_tick_type,
        TickTypes::MarketDataType(t) => {
            return match t {
                MarketDataType::Delayed | MarketDataType::DelayedFrozen => Some(true),
                MarketDataType::Realtime | MarketDataType::Frozen => Some(false),
                _ => None,
            };
        }
        _ => return None,
    };
    match kind {
        TickType::DelayedLast | TickType::DelayedClose => Some(true),
        TickType::Last | TickType::Close => Some(false),
        _ => None,
    }
}

/// Zustand eines Symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteStatus {
    /// Noch kein Kurs: Verbindung, Kontraktsuche oder Abo laufen.
    Waiting,
    Live,
    /// Kurz für die Liste, etwa „kein Abo“; der Grund steht im Log.
    Failed(&'static str),
}

/// Stand eines Symbols für die Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRow {
    /// Wie in der Watchlist, etwa `VX` oder `SPY@ARCA`.
    pub key: String,
    pub quote: Quote,
    /// Tick des Kontrakts für die Stellen des Kurses.
    pub min_tick: Option<f64>,
    pub status: QuoteStatus,
    /// Der Kurs kann alt sein: keine Verbindung, 1100 oder Kursfarm gestört.
    pub stale: bool,
    /// Die TWS liefert verzögerte Kurse.
    pub delayed: bool,
    /// Name des Kontrakts bei IB (`localSymbol`), etwa `ESZ6`; erst nach
    /// dem Auflösen.
    pub name: Option<String>,
    /// Die TWS kennt den Kontrakt nicht, bestätigt durch ihre Antwort (nicht
    /// nur mehrdeutig oder mit unbekannter Zeitzone): Die Gruppe „Depot“
    /// zeigt die Zeile nicht (Codex Raster R2).
    pub unknown: bool,
    /// Alle seit dem vorigen Batch empfangenen Echtzeit-`Last`-Kurse in
    /// Eingangsreihenfolge (ohne verzögerte Kurse), damit Alarme auch schnelle
    /// Spitzen innerhalb von [`EMIT_EVERY`] erfassen.
    pub last_ticks: Vec<f64>,
    /// Nummer des Abos, aus dem die Kurse stammen; neu bei jedem Abo, im
    /// ganzen Programm eindeutig (0 = noch keins). Wechselt sie (neues Abo
    /// nach 1101 oder Verbindungsverlust, neuer vorderer Kontrakt), ist der
    /// erste Kurs für Alarme nur die neue Basis (Codex Abschluss R3).
    pub generation: u64,
}

/// Nächste Nummer eines Abos ([`QuoteRow::generation`]).
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Ein Symbol der Watchlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub spec: InstrumentSpec,
    /// Nur für die Gruppe „Depot“: Suche und Abo im Takt des Hintergrunds.
    pub background: bool,
}

/// Kurzer Grund für einen Kontrakt, den die TWS nicht kennt.
pub const UNKNOWN: &str = "unbekannt";

/// Kurzer Grund für die Liste.
pub fn failure_text(fault: Fault) -> &'static str {
    match fault {
        Fault::NoPermission => "kein Abo",
        Fault::UnknownContract => UNKNOWN,
        Fault::NoData => "keine Daten",
        _ => "Fehler",
    }
}

/// Neue Liste aus der alten: Einträge mit gleichem Schlüssel bleiben samt
/// Abo, neue entstehen mit `make`, die übrigen fallen weg (ihr Abo endet).
/// Doppelte Schlüssel zählen einmal.
pub fn reconcile<T>(
    mut old: Vec<T>,
    list: &[Listed],
    key: impl Fn(&T) -> &str,
    make: impl Fn(&Listed) -> T,
) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(list.len());
    let mut seen: Vec<&str> = Vec::new();
    for l in list {
        if seen.contains(&l.key.as_str()) {
            continue;
        }
        seen.push(&l.key);
        match old.iter().position(|o| key(o) == l.key) {
            Some(i) => out.push(old.swap_remove(i)),
            None => out.push(make(l)),
        }
    }
    out
}

/// Suche und Abo im Hintergrund wechseln sich ab, wenn beide warten
/// (Codex Review Takt); sonst darf, wer wartet. `(Suche, Abo)`.
pub fn background_share(
    lookup_waits: bool,
    subscribe_waits: bool,
    last_was_lookup: bool,
) -> (bool, bool) {
    if lookup_waits && subscribe_waits {
        (!last_was_lookup, last_was_lookup)
    } else {
        (lookup_waits, subscribe_waits)
    }
}

/// Erster Index ab `cursor` (reihum), für den `pick` gilt.
pub fn rotate(n: usize, cursor: usize, pick: impl Fn(usize) -> bool) -> Option<usize> {
    (0..n).map(|k| (cursor + k) % n).find(|&i| pick(i))
}

/// Zustand der Kursdaten der Verbindung aus den Meldungen der TWS.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    /// 1100 bis 1101 oder 1102.
    lost: bool,
    /// Gestörte Kursfarmen (2103 bis 2104).
    broken: BTreeSet<String>,
}

impl Feed {
    /// Übernimmt eine Meldung; `true` bei 1101: Jedes Abo ist neu zu
    /// stellen.
    pub fn notice(&mut self, n: &Notice) -> bool {
        match n.code {
            1100 => self.lost = true,
            1101 => {
                self.lost = false;
                return true;
            }
            1102 => self.lost = false,
            2103 => {
                self.broken.insert(n.farm.clone());
            }
            2104 | 2108 => {
                self.broken.remove(&n.farm);
            }
            _ => {}
        }
        false
    }

    pub fn stale(&self) -> bool {
        self.lost || !self.broken.is_empty()
    }
}

enum Command {
    List(Vec<Listed>),
    Close,
}

/// Der Thread der Kurse.
pub struct QuoteWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl QuoteWorker {
    /// Startet den Thread an der gemeinsamen Verbindung. `emit` bekommt den
    /// Stand; gibt es `false` zurück (Programm endet), endet der Thread.
    pub fn start(
        hub: Arc<Hub>,
        list: Vec<Listed>,
        emit: impl FnMut(Vec<QuoteRow>) -> bool + Send + 'static,
    ) -> std::io::Result<QuoteWorker> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-kurse".into())
            .spawn(move || run(hub, list, rx, emit))?;
        Ok(QuoteWorker {
            commands,
            thread: Some(thread),
        })
    }

    /// Neue Watchlist; bestehende Abos bleiben.
    pub fn set_list(&self, list: Vec<Listed>) {
        let _ = self.commands.send(Command::List(list));
    }

    /// Beendet den Thread, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for QuoteWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

struct Entry {
    key: String,
    spec: InstrumentSpec,
    instrument: Option<Instrument>,
    /// Handelsende bei Futures.
    expires: Option<Timestamp>,
    sub: Option<Subscription<TickTypes>>,
    /// Das Abo ist neu zu stellen (nach 1101).
    renew: bool,
    quote: Quote,
    delayed: bool,
    status: QuoteStatus,
    /// Nach einem Fehler erst ab dann wieder.
    retry_at: Option<Instant>,
    /// Die TWS kennt den Kontrakt mit dieser conId nicht (mehr): im Hub
    /// vergessen und neu suchen (Codex Leistung R1).
    forget: Option<i64>,
    /// Wie [`Listed::background`].
    background: bool,
    /// Wie [`QuoteRow::unknown`], solange `status` ein Fehler ist.
    unknown: bool,
    /// Gesammelte Echtzeit-`Last`-Kurse seit dem letzten `take_row`.
    pending_last: Vec<f64>,
    /// Wie [`QuoteRow::generation`].
    generation: u64,
}

impl Entry {
    fn new(l: &Listed) -> Entry {
        Entry {
            key: l.key.clone(),
            spec: l.spec.clone(),
            instrument: None,
            expires: None,
            sub: None,
            renew: false,
            quote: Quote::default(),
            delayed: false,
            status: QuoteStatus::Waiting,
            retry_at: None,
            forget: None,
            background: l.background,
            unknown: false,
            pending_last: Vec::new(),
            generation: 0,
        }
    }

    fn due(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|t| now >= t)
    }

    /// Kontrakt bekannt, aber (noch) kein gültiges Abo.
    fn wants_subscription(&self, now: Instant) -> bool {
        self.instrument.is_some() && (self.sub.is_none() || self.renew) && self.due(now)
    }

    fn set_instrument(&mut self, instrument: Instrument) {
        self.expires = self.spec.trading_end(&instrument);
        self.instrument = Some(instrument);
        self.retry_at = None;
    }

    fn fail(&mut self, now: Instant, fault: Fault, why: &dyn std::fmt::Display) {
        log::warn!("Kurse {}: {why}", self.key);
        self.sub = None;
        self.renew = false;
        self.pending_last.clear();
        self.status = QuoteStatus::Failed(failure_text(fault));
        self.unknown = fault == Fault::UnknownContract;
        self.retry_at = Some(now + RETRY);
        // Ein gemerkter Kontrakt, etwa aus dem Cache, kann veraltet sein.
        if fault == Fault::UnknownContract
            && let Some(old) = self.instrument.take()
        {
            self.expires = None;
            self.forget = Some(old.con_id);
        }
    }

    fn take_row(&mut self, stale: bool) -> QuoteRow {
        let is_stale = stale || self.sub.is_none() || self.renew;
        let last_ticks = if is_stale || self.delayed {
            self.pending_last.clear();
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_last)
        };
        QuoteRow {
            key: self.key.clone(),
            quote: self.quote,
            min_tick: self.instrument.as_ref().map(|i| i.min_tick),
            status: self.status.clone(),
            // Nach 1101 gilt das alte Abo erst nach der Erneuerung wieder
            // (Codex Review Takt): Depot-Zeilen warten darauf im Takt.
            stale: is_stale,
            delayed: self.delayed,
            name: self.instrument.as_ref().map(|i| i.local_symbol.clone()),
            unknown: self.unknown && matches!(self.status, QuoteStatus::Failed(_)),
            last_ticks,
            generation: self.generation,
        }
    }

    /// Übernimmt einen einzelnen Marktdaten-Tick (auch direkt in Unit-Tests nutzbar).
    fn apply_tick(&mut self, tick: &TickTypes) -> bool {
        let mut changed = self.quote.apply(tick);
        if let Some(d) = delayed_tick(tick).filter(|d| *d != self.delayed) {
            log::info!(
                "Kurse {}: {}",
                self.key,
                if d { "verzögert" } else { "laufend" }
            );
            self.delayed = d;
            if d {
                self.pending_last.clear();
            }
            changed = true;
        }
        if !self.delayed
            && let Some(p) = realtime_last_price(tick)
            && self.pending_last.last() != Some(&p)
            && self.pending_last.len() < 256
        {
            self.pending_last.push(p);
            changed = true;
        }
        if self.status != QuoteStatus::Live
            && (self.quote.last.is_some() || self.quote.close.is_some())
        {
            self.status = QuoteStatus::Live;
            changed = true;
        }
        changed
    }

    /// Liest alles Eingegangene; `true`, wenn sich der Stand geändert hat.
    fn read(&mut self, now: Instant) -> bool {
        let Some(sub) = self.sub.take() else {
            return false;
        };
        let mut changed = false;
        let mut failed: Option<IbError> = None;
        while let Some(item) = sub.try_next() {
            match item {
                Ok(SubscriptionItem::Data(tick)) => {
                    changed |= self.apply_tick(&tick);
                }
                Ok(SubscriptionItem::Notice(n)) => {
                    log::info!("Kurse {}: TWS {} {}", self.key, n.code, n.message);
                    if NO_ENTITLEMENT.contains(&n.code) && self.status != QuoteStatus::Live {
                        // Das Abo bleibt; kommen doch Kurse, gelten sie.
                        self.status = QuoteStatus::Failed(failure_text(Fault::NoPermission));
                        changed = true;
                    } else if n.code == DELAYED_NOTICE && !self.delayed {
                        self.delayed = true;
                        self.pending_last.clear();
                        changed = true;
                    }
                }
                Err(e) => {
                    failed = Some(IbError::from_api(e, "Kurse"));
                    break;
                }
            }
        }
        if failed.is_none() && sub.is_terminated() {
            failed = Some(IbError::Data("Abo beendet".into()));
        }
        self.sub = Some(sub);
        if let Some(e) = failed {
            self.fail(now, Fault::of(e.class()), &e);
            changed = true;
        }
        changed
    }
}

/// Eine laufende Kontraktsuche im Hilfsthread.
struct Lookup {
    key: String,
    spec: InstrumentSpec,
    result: Receiver<Result<Instrument, ResolveError>>,
}

/// Startet die Suche nach `spec` an einer eigenen Session derselben
/// Verbindung.
fn start_lookup(session: &Session, key: &str, spec: &InstrumentSpec) -> Result<Lookup, IbError> {
    let mut own = session.attach()?;
    let (tx, rx) = mpsc::channel();
    let wanted = spec.clone();
    thread::Builder::new()
        .name("kw-ib-kurse-suche".into())
        .spawn(move || {
            let _ = tx.send(own.resolve(&wanted, None, None));
        })
        .map_err(|e| IbError::Api(format!("Suche nicht gestartet: {e}")))?;
    Ok(Lookup {
        key: key.to_owned(),
        spec: spec.clone(),
        result: rx,
    })
}

fn run(
    hub: Arc<Hub>,
    list: Vec<Listed>,
    rx: Receiver<Command>,
    mut emit: impl FnMut(Vec<QuoteRow>) -> bool,
) {
    let mut entries = reconcile(Vec::new(), &list, |e: &Entry| &e.key, Entry::new);
    let mut conn: Option<Session> = None;
    let mut feed = Feed::default();
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let mut lookup: Option<Lookup> = None;
    let mut cursor = 0usize;
    let mut last_subscribe: Option<Instant> = None;
    // Hat zuletzt eine Suche im Hintergrund den Takt genommen?
    let mut last_bg_lookup = false;
    let mut last_emit: Option<Instant> = None;
    let mut dirty = true;
    'run: loop {
        let mut command = match rx.recv_timeout(TICK) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        while let Some(c) = command.take().or_else(|| rx.try_recv().ok()) {
            match c {
                Command::Close => break 'run,
                Command::List(list) => {
                    entries = reconcile(entries, &list, |e: &Entry| &e.key, Entry::new);
                    for e in &mut entries {
                        e.background = list
                            .iter()
                            .find(|l| l.key == e.key)
                            .is_some_and(|l| l.background);
                    }
                    dirty = true;
                }
            }
        }
        // Ergebnis der laufenden Suche, auch für ein inzwischen entferntes
        // Symbol: Der Hub merkt es sich bzw. gibt die Suche frei.
        if let Some(l) = lookup.as_ref() {
            let done = match l.result.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(ResolveError::Ib(IbError::Data(
                    "Suche ohne Ergebnis beendet".into(),
                )))),
            };
            if let Some(result) = done {
                let entry = entries
                    .iter_mut()
                    .find(|e| e.key == l.key && e.spec == l.spec && e.instrument.is_none());
                match result {
                    Ok(instrument) => {
                        log::info!(
                            "Kurse {}: {} aufgelöst (conId {})",
                            l.key,
                            instrument.local_symbol,
                            instrument.con_id
                        );
                        hub.remember(&l.spec, None, &instrument);
                        if let Some(e) = entry {
                            e.set_instrument(instrument);
                        }
                    }
                    Err(err) => {
                        hub.release(&l.spec, None);
                        // Bestätigt unbekannt nur nach einer Antwort der TWS
                        // ohne Kontrakt; mehrdeutige Treffer und eine
                        // unbekannte Zeitzone heißen nur so (Codex Raster R2).
                        let (fault, sure) = match &err {
                            ResolveError::Ib(i) => (Fault::of(i.class()), true),
                            ResolveError::Select(SelectError::NoMatch { received: 0 }) => {
                                (Fault::UnknownContract, true)
                            }
                            _ => (Fault::UnknownContract, false),
                        };
                        match entry {
                            Some(e) => {
                                e.fail(Instant::now(), fault, &err);
                                e.unknown &= sure;
                            }
                            None => log::info!("Kurse {}: {err}", l.key),
                        }
                    }
                }
                lookup = None;
                dirty = true;
            }
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Kurse: Verbindung weg");
            conn = None;
            feed = Feed::default();
        }
        if conn.is_none() {
            for e in &mut entries {
                if e.sub.take().is_some() {
                    dirty = true;
                }
                e.renew = false;
                e.pending_last.clear();
            }
        }
        if conn.is_none() && !entries.is_empty() {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Kurse: an Verbindung {}", joined.link);
                        // Nur 1100 aus dem Stand der Verbindung: Die
                        // gestörten Farmen dort mischen Kurs- und
                        // Historienfarmen.
                        for n in joined.seed.iter().filter(|n| n.code == 1100) {
                            feed.notice(n);
                        }
                        conn = Some(joined.session);
                        joining = None;
                        dirty = true;
                    }
                    Some(Err(f)) => {
                        log::info!("Kurse: keine Verbindung ({})", f.message);
                        joining = None;
                        next_connect = now + RECONNECT;
                    }
                },
                None if now >= next_connect => match hub.current() {
                    Some(link) => joining = Some(link),
                    None => next_connect = now + RECONNECT,
                },
                None => {}
            }
        }
        if let Some(session) = conn.as_mut() {
            for n in session.drain_notices() {
                let n = Notice::new(n.code, &n.message);
                let was = feed.stale();
                if feed.notice(&n) {
                    log::info!("Kurse: 1101, Abos neu");
                    for e in &mut entries {
                        e.renew = e.sub.is_some();
                    }
                }
                dirty |= feed.stale() != was;
            }
            let wall = Timestamp::now();
            for e in &mut entries {
                if e.expires.is_some_and(|t| wall >= t) {
                    log::info!("Kurse {}: Kontrakt abgelaufen, neu suchen", e.key);
                    *e = Entry::new(&Listed {
                        key: e.key.clone(),
                        spec: e.spec.clone(),
                        background: e.background,
                    });
                    dirty = true;
                }
            }
            // Was ein Chart schon aufgelöst hat, gilt sofort für alle.
            for e in entries.iter_mut().filter(|e| e.instrument.is_none()) {
                if let Some(instrument) = hub.instrument(&e.spec, None) {
                    e.set_instrument(instrument);
                    dirty = true;
                }
            }
            let quiet = session.idle().is_none_or(|d| d >= QUIET);
            let gap_over = last_subscribe.is_none_or(|t| Instant::now() >= t + SUBSCRIBE_GAP);
            let (bg_lookup, bg_subscribe) = background_share(
                lookup.is_none()
                    && quiet
                    && entries
                        .iter()
                        .any(|e| e.background && e.instrument.is_none() && e.due(now)),
                gap_over
                    && entries
                        .iter()
                        .any(|e| e.background && e.wants_subscription(now)),
                last_bg_lookup,
            );
            let ready = session.background_ready();
            if lookup.is_none()
                && quiet
                && let Some(i) = rotate(entries.len(), cursor, |i| {
                    let e = &entries[i];
                    e.instrument.is_none()
                        && e.due(now)
                        && (!e.background || (ready && bg_lookup))
                        && session.wait_before_resolve(&e.spec).is_zero()
                })
                && (!entries[i].background || session.background_turn())
            {
                cursor = i + 1;
                if entries[i].background {
                    last_bg_lookup = true;
                }
                let e = &mut entries[i];
                if hub.claim(&e.spec, None) {
                    match start_lookup(session, &e.key, &e.spec) {
                        Ok(l) => lookup = Some(l),
                        Err(err) => {
                            hub.release(&e.spec, None);
                            e.fail(now, Fault::Other, &err);
                            dirty = true;
                        }
                    }
                }
            }
            let ready = session.background_ready();
            if gap_over
                && let Some(e) = entries.iter_mut().find(|e| {
                    e.wants_subscription(now) && (!e.background || (ready && bg_subscribe))
                })
                && (!e.background || session.background_turn())
                && let Some(instrument) = e.instrument.clone()
            {
                if e.background {
                    last_bg_lookup = false;
                }
                // Erst das alte Abo beenden, dann ohne alte Werte neu.
                e.sub = None;
                e.renew = false;
                e.quote = Quote::default();
                e.delayed = false;
                e.pending_last.clear();
                e.status = QuoteStatus::Waiting;
                match session.market_data(&instrument) {
                    Ok(sub) => {
                        e.sub = Some(sub);
                        e.retry_at = None;
                        e.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(err) => e.fail(now, Fault::of(err.class()), &err),
                }
                last_subscribe = Some(Instant::now());
                dirty = true;
            }
        }
        let now = Instant::now();
        for e in &mut entries {
            dirty |= e.read(now);
            if let Some(con_id) = e.forget.take() {
                hub.forget(&e.spec, None, con_id);
            }
        }
        if dirty && last_emit.is_none_or(|t| now >= t + EMIT_EVERY) {
            let stale = conn.is_none() || feed.stale();
            if !emit(entries.iter_mut().map(|e| e.take_row(stale)).collect()) {
                break;
            }
            last_emit = Some(now);
            dirty = false;
        }
    }
    log::info!("Kurse: Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ibapi::market_data::realtime::{TickAttribute, TickPrice, TickPriceSize, TickSize};

    fn price(tick_type: TickType, price: f64) -> TickTypes {
        TickTypes::Price(TickPrice {
            tick_type,
            price,
            attributes: TickAttribute::default(),
        })
    }

    #[test]
    fn last_and_previous_close_make_the_change() {
        let mut q = Quote::default();
        assert!(q.apply(&price(TickType::Close, 100.0)));
        assert_eq!(q.change_percent(), None, "ohne letzten Kurs");
        assert!(q.apply(&price(TickType::Last, 101.5)));
        assert!(
            !q.apply(&price(TickType::Last, 101.5)),
            "gleich: keine Änderung"
        );
        assert!((q.change_percent().unwrap() - 1.5).abs() < 1e-12);
        // Andere Ticks und fehlende Preise ändern nichts.
        assert!(!q.apply(&price(TickType::Bid, 101.0)));
        assert!(!q.apply(&price(TickType::Last, -1.0)));
        assert!(!q.apply(&price(TickType::Last, f64::NAN)));
        assert!(!q.apply(&TickTypes::Size(TickSize {
            tick_type: TickType::LastSize,
            size: 3.0,
        })));
        assert_eq!(q.last, Some(101.5));
        // Verzögerte Kurse und Preis mit Größe zählen wie laufende.
        assert!(q.apply(&price(TickType::DelayedLast, 99.0)));
        assert!(q.apply(&TickTypes::PriceSize(TickPriceSize {
            price_tick_type: TickType::DelayedClose,
            price: 90.0,
            attributes: TickAttribute::default(),
            size_tick_type: TickType::DelayedLastSize,
            size: 1.0,
        })));
        assert_eq!(
            q,
            Quote {
                last: Some(99.0),
                close: Some(90.0)
            }
        );
        assert_eq!(
            Quote {
                last: Some(1.0),
                close: None
            }
            .change_percent(),
            None
        );
    }

    #[test]
    fn realtime_ticks_are_preserved_in_order_and_delayed_ticks_are_excluded() {
        let mut entry = Entry::new(&Listed {
            key: "SPY".into(),
            spec: InstrumentSpec::parse("SPY", None),
            background: false,
        });
        entry.apply_tick(&price(TickType::Last, 99.0));
        entry.apply_tick(&price(TickType::Last, 101.0));
        entry.apply_tick(&price(TickType::Last, 99.0));
        assert_eq!(entry.pending_last, vec![99.0, 101.0, 99.0]);
        assert_eq!(entry.quote.last, Some(99.0));

        // Verzögerte Ticks leeren `pending_last` und fügen keine Echtzeit-Ticks an.
        entry.apply_tick(&price(TickType::DelayedLast, 102.0));
        assert!(entry.delayed);
        assert!(entry.pending_last.is_empty());
    }

    #[test]
    fn lookups_and_subscriptions_take_turns_in_the_background() {
        assert_eq!(background_share(true, true, false), (true, false));
        assert_eq!(background_share(true, true, true), (false, true));
        // Wartet nur eines, darf es, auch zweimal hintereinander.
        assert_eq!(background_share(true, false, true), (true, false));
        assert_eq!(background_share(false, true, false), (false, true));
        assert_eq!(background_share(false, false, true), (false, false));
    }

    #[test]
    fn a_new_list_keeps_existing_entries_in_the_new_order() {
        let listed = |k: &str| Listed {
            key: k.into(),
            spec: InstrumentSpec::parse(k, None),
            background: false,
        };
        // (Schlüssel, Nummer des Anlegens): Bleibende behalten ihre Nummer.
        let make = |l: &Listed| (l.key.clone(), 2);
        let old = vec![("SPY".to_string(), 1), ("VX".to_string(), 1)];
        let new = reconcile(
            old,
            &[listed("RTY"), listed("VX"), listed("RTY")],
            |e: &(String, i32)| &e.0,
            make,
        );
        assert_eq!(new, [("RTY".into(), 2), ("VX".into(), 1)]);
    }

    #[test]
    fn outages_make_quotes_stale_and_1101_renews_them() {
        let mut feed = Feed::default();
        assert!(!feed.stale());
        assert!(!feed.notice(&Notice::new(
            1100,
            "Connectivity between IB and TWS has been lost."
        )));
        assert!(feed.stale());
        assert!(
            feed.notice(&Notice::new(1101, "restored - data lost")),
            "1101: neu"
        );
        assert!(!feed.stale());
        feed.notice(&Notice::new(
            2103,
            "Market data farm connection is broken:usfarm",
        ));
        assert!(feed.stale());
        // Eine Historienfarm ändert nichts an den Kursen.
        feed.notice(&Notice::new(2106, "HMDS data farm connection is OK:ushmds"));
        assert!(feed.stale());
        feed.notice(&Notice::new(
            2104,
            "Market data farm connection is OK:usfarm",
        ));
        assert!(!feed.stale());
        feed.notice(&Notice::new(1100, ""));
        assert!(!feed.notice(&Notice::new(1102, "restored - data maintained")));
        assert!(!feed.stale());
    }

    #[test]
    fn lookups_go_round_so_one_symbol_does_not_block_the_others() {
        let open = [true, false, true, true];
        assert_eq!(rotate(4, 0, |i| open[i]), Some(0));
        assert_eq!(rotate(4, 1, |i| open[i]), Some(2));
        assert_eq!(rotate(4, 4, |i| open[i]), Some(0), "nach dem Ende von vorn");
        assert_eq!(rotate(4, 3, |i| i == 1), Some(1));
        assert_eq!(rotate(4, 2, |_| false), None);
        assert_eq!(rotate(0, 0, |_| true), None);
    }

    #[test]
    fn delayed_ticks_and_types_are_recognised() {
        assert_eq!(delayed_tick(&price(TickType::DelayedLast, 1.0)), Some(true));
        assert_eq!(delayed_tick(&price(TickType::Last, 1.0)), Some(false));
        assert_eq!(delayed_tick(&price(TickType::Bid, 1.0)), None);
        assert_eq!(
            delayed_tick(&TickTypes::MarketDataType(MarketDataType::DelayedFrozen)),
            Some(true)
        );
        assert_eq!(
            delayed_tick(&TickTypes::MarketDataType(MarketDataType::Realtime)),
            Some(false)
        );
    }

    #[test]
    fn failures_read_short() {
        assert_eq!(failure_text(Fault::NoPermission), "kein Abo");
        assert_eq!(failure_text(Fault::UnknownContract), "unbekannt");
        assert_eq!(failure_text(Fault::Other), "Fehler");
    }
}
