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
//!   vor, und die Watchlist füllt sich in den Pausen.
//! - Kurse: ein laufendes Abo (`reqMktData`) je Symbol, im Abstand
//!   [`SUBSCRIBE_GAP`]; nicht über die Bremse, die den Abfragen von Historie
//!   und Kontrakten gilt. Den Marktdatentyp schaltet das Programm nicht um
//!   (keine Einstellungen über die API): Fehlt ein Kursabo bei IB, steht
//!   „kein Abo“ in der Liste.
//! - Scheitert ein Symbol, versucht der Thread es nach [`RETRY`] erneut.
//!   Nach 1101 (Verbindung zurück, Daten verloren) werden alle Abos neu
//!   gestellt. Ein Futures-Kontrakt wird nach seinem Handelsende neu
//!   gesucht.
//! - Die Liste geht höchstens alle [`EMIT_EVERY`] an die Fenster, als
//!   ganzer Stand in der Reihenfolge der Watchlist.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ibapi::contracts::tick_types::TickType;
use ibapi::market_data::realtime::TickTypes;
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use jiff::Timestamp;
use kw_core::Instrument;

use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session};
use crate::live::Fault;
use crate::select::{InstrumentSpec, expires_at};

/// So lange muss die Bremse frei sein, bevor die Watchlist einen Kontrakt
/// sucht; länger als der Abstand zwischen zwei Abfragen eines Charts.
pub const QUIET: Duration = Duration::from_millis(2_500);
/// Abstand zwischen zwei Kursabos.
pub const SUBSCRIBE_GAP: Duration = Duration::from_millis(250);
/// Nach einem Fehler wird ein Symbol so viel später erneut versucht.
pub const RETRY: Duration = Duration::from_secs(60);
/// Höchstens so oft geht der Stand an die Fenster.
pub const EMIT_EVERY: Duration = Duration::from_millis(250);
/// Abstand, in dem der Thread ohne Verbindung nach einer fragt.
pub const RECONNECT: Duration = Duration::from_secs(1);
/// Takt des Threads ohne Ereignisse.
const TICK: Duration = Duration::from_millis(100);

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
}

/// Ein Symbol der Watchlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub spec: InstrumentSpec,
}

/// Kurzer Grund für die Liste.
pub fn failure_text(fault: Fault) -> &'static str {
    match fault {
        Fault::NoPermission => "kein Abo",
        Fault::UnknownContract => "unbekannt",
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
    quote: Quote,
    status: QuoteStatus,
    /// Nach einem Fehler erst ab dann wieder.
    retry_at: Option<Instant>,
}

impl Entry {
    fn new(l: &Listed) -> Entry {
        Entry {
            key: l.key.clone(),
            spec: l.spec.clone(),
            instrument: None,
            expires: None,
            sub: None,
            quote: Quote::default(),
            status: QuoteStatus::Waiting,
            retry_at: None,
        }
    }

    fn due(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|t| now >= t)
    }

    fn set_instrument(&mut self, instrument: Instrument) {
        self.expires = match (&self.spec, instrument.last_trade_date) {
            (InstrumentSpec::Future(root), Some(date)) => expires_at(date, root.rules().close).ok(),
            _ => None,
        };
        self.instrument = Some(instrument);
        self.retry_at = None;
    }

    fn fail(&mut self, now: Instant, fault: Fault, why: &dyn std::fmt::Display) {
        log::warn!("Kurse {}: {why}", self.key);
        self.sub = None;
        self.status = QuoteStatus::Failed(failure_text(fault));
        self.retry_at = Some(now + RETRY);
    }

    fn row(&self) -> QuoteRow {
        QuoteRow {
            key: self.key.clone(),
            quote: self.quote,
            min_tick: self.instrument.as_ref().map(|i| i.min_tick),
            status: self.status.clone(),
        }
    }

    /// Liest alles Eingegangene; `true`, wenn sich der Stand geändert hat.
    fn read(&mut self, now: Instant) -> bool {
        let Some(sub) = self.sub.as_ref() else {
            return false;
        };
        let mut changed = false;
        let mut failed: Option<IbError> = None;
        while let Some(item) = sub.try_next() {
            match item {
                Ok(SubscriptionItem::Data(tick)) => {
                    changed |= self.quote.apply(&tick);
                    if self.status != QuoteStatus::Live
                        && (self.quote.last.is_some() || self.quote.close.is_some())
                    {
                        self.status = QuoteStatus::Live;
                        changed = true;
                    }
                }
                Ok(SubscriptionItem::Notice(n)) => {
                    log::info!("Kurse {}: TWS {} {}", self.key, n.code, n.message);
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
        if let Some(e) = failed {
            self.fail(now, Fault::of(e.class()), &e);
            changed = true;
        }
        changed
    }
}

/// Erster Eintrag, dessen Kontrakt fehlt und der dran ist.
fn next_to_resolve(entries: &mut [Entry], now: Instant) -> Option<&mut Entry> {
    entries
        .iter_mut()
        .find(|e| e.instrument.is_none() && e.due(now))
}

fn run(
    hub: Arc<Hub>,
    list: Vec<Listed>,
    rx: Receiver<Command>,
    mut emit: impl FnMut(Vec<QuoteRow>) -> bool,
) {
    let mut entries = reconcile(Vec::new(), &list, |e: &Entry| &e.key, Entry::new);
    let mut conn: Option<Session> = None;
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let mut last_subscribe: Option<Instant> = None;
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
                    dirty = true;
                }
            }
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Kurse: Verbindung weg");
            conn = None;
        }
        if conn.is_none() {
            for e in &mut entries {
                if e.sub.take().is_some() || e.status == QuoteStatus::Live {
                    e.status = QuoteStatus::Waiting;
                    dirty = true;
                }
            }
        }
        if conn.is_none() && !entries.is_empty() {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Kurse: an Verbindung {}", joined.link);
                        conn = Some(joined.session);
                        joining = None;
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
            // Daten verloren und wieder da: alle Abos neu.
            if session.drain_notices().iter().any(|n| n.code == 1101) {
                log::info!("Kurse: 1101, Abos neu");
                for e in &mut entries {
                    e.sub = None;
                }
            }
            let wall = Timestamp::now();
            for e in &mut entries {
                if e.expires.is_some_and(|t| wall >= t) {
                    log::info!("Kurse {}: Kontrakt abgelaufen, neu suchen", e.key);
                    *e = Entry::new(&Listed {
                        key: e.key.clone(),
                        spec: e.spec.clone(),
                    });
                    dirty = true;
                }
            }
            if let Some(e) = next_to_resolve(&mut entries, now) {
                if let Some(instrument) = hub.instrument(&e.spec, None) {
                    e.set_instrument(instrument);
                    dirty = true;
                } else if session.idle().is_none_or(|d| d >= QUIET)
                    && session.wait_before_resolve(&e.spec).is_zero()
                    && hub.claim(&e.spec, None)
                {
                    match session.resolve(&e.spec, None, None) {
                        Ok(instrument) => {
                            log::info!(
                                "Kurse {}: {} aufgelöst (conId {})",
                                e.key,
                                instrument.local_symbol,
                                instrument.con_id
                            );
                            hub.remember(&e.spec, None, &instrument);
                            e.set_instrument(instrument);
                        }
                        Err(err) => {
                            hub.release(&e.spec, None);
                            let fault = match &err {
                                ResolveError::Ib(i) => Fault::of(i.class()),
                                _ => Fault::UnknownContract,
                            };
                            e.fail(Instant::now(), fault, &err);
                        }
                    }
                    dirty = true;
                }
            }
            let gap_over = last_subscribe.is_none_or(|t| now >= t + SUBSCRIBE_GAP);
            if gap_over
                && let Some(e) = entries
                    .iter_mut()
                    .find(|e| e.instrument.is_some() && e.sub.is_none() && e.due(now))
                && let Some(instrument) = e.instrument.as_ref()
            {
                match session.market_data(instrument) {
                    Ok(sub) => {
                        e.sub = Some(sub);
                        e.retry_at = None;
                    }
                    Err(err) => e.fail(now, Fault::of(err.class()), &err),
                }
                last_subscribe = Some(now);
                dirty = true;
            }
        }
        for e in &mut entries {
            dirty |= e.read(now);
        }
        if dirty && last_emit.is_none_or(|t| now >= t + EMIT_EVERY) {
            if !emit(entries.iter().map(Entry::row).collect()) {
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
    fn a_new_list_keeps_existing_entries_in_the_new_order() {
        let listed = |k: &str| Listed {
            key: k.into(),
            spec: InstrumentSpec::parse(k, None),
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
    fn failures_read_short() {
        assert_eq!(failure_text(Fault::NoPermission), "kein Abo");
        assert_eq!(failure_text(Fault::UnknownContract), "unbekannt");
        assert_eq!(failure_text(Fault::Other), "Fehler");
    }
}
