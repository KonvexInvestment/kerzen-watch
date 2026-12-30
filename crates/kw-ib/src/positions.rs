//! Offene Positionen (Funktion „Optionen im Chart“) über die gemeinsame
//! Verbindung ([`Hub`]).
//!
//! - Ein eigener Thread ([`PositionWorker`]) für alle Fenster. Er hängt
//!   sich wie die Kurse der Watchlist an die Verbindung, beginnt aber nie
//!   selbst einen Versuch ([`Hub::current`]).
//! - Abo `reqPositions` ([`Session::positions`]): zuerst der ganze Stand bis
//!   `PositionEnd`, danach jede Änderung als neuer Stand einer Position. Je
//!   Konto und conId gilt die letzte Meldung; das Konto steht dabei nur als
//!   unkenntliche Kennung ([`PositionEvent::Holding`]). Zusammengefasst über
//!   alle Konten wird mit [`kw_core::holdings::aggregate`].
//! - Bei Optionen fehlen Basiswert, tatsächlicher Verfall, die Börse für
//!   Kursabos ([`Holding::exchange`]) und manchmal der Multiplikator. Sie
//!   kommen aus den Kontraktdetails der Option
//!   ([`Session::option_details`]), einmal je conId und nur, wenn die
//!   Bremse [`QUIET`] lang frei war und der Hintergrund dran ist
//!   ([`Session::background_turn_when_quiet`]: erst 30 s nach dem
//!   Verbinden, dann höchstens alle 2,5 s; Ruhe und Takt unter einer
//!   Sperre), in einem Hilfsthread an einer eigenen Session. Gemerkt werden sie für die Laufzeit des Programms.
//! - Nach dem Verlust der Verbindung bleibt der letzte Stand stehen; an der
//!   nächsten Verbindung kommt ein neues Abo, und sein Stand ersetzt den
//!   alten, sobald er vollständig ist. Ebenso nach 1101 (Verbindung zu IB
//!   zurück, Daten verloren), denn eine Änderung kann dabei gefehlt haben
//!   (Codex Optionen R1).
//! - Ins Log gehen nur Anzahlen, keine Symbole, Strikes oder Konten.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kw_core::holdings::aggregate;
use kw_core::{Holding, HoldingKind};

use crate::hub::Hub;
use crate::ib::{IbError, OptionDetails, PositionEvent, PositionFeed, Session};
use crate::quotes::{QUIET, RECONNECT, RETRY};

/// Takt des Threads ohne Ereignisse.
const TICK: Duration = Duration::from_millis(100);
/// Höchstens so oft geht der Stand an die Fenster.
pub const EMIT_EVERY: Duration = Duration::from_millis(250);

enum Command {
    Close,
}

/// Der Thread der Positionen.
pub struct PositionWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl PositionWorker {
    /// Startet den Thread an der gemeinsamen Verbindung. `emit` bekommt den
    /// zusammengefassten Stand; gibt es `false` zurück (Programm endet),
    /// endet der Thread.
    pub fn start(
        hub: Arc<Hub>,
        emit: impl FnMut(Vec<Holding>) -> bool + Send + 'static,
    ) -> std::io::Result<PositionWorker> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-positionen".into())
            .spawn(move || run(hub, rx, emit))?;
        Ok(PositionWorker {
            commands,
            thread: Some(thread),
        })
    }

    /// Beendet den Thread, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for PositionWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Stand der Positionen je Konto und conId, mit den gemerkten Basiswerten.
#[derive(Debug, Default)]
pub struct Book {
    /// Letzter vollständiger Stand.
    shown: HashMap<(u64, i64), Holding>,
    /// Stand des laufenden Abos bis `PositionEnd`; danach gilt er.
    incoming: HashMap<(u64, i64), Holding>,
    complete: bool,
    /// Angaben je conId einer Option aus ihren Kontraktdetails.
    details: HashMap<i64, OptionDetails>,
    /// Nach einem Fehler erst ab dann wieder.
    retry: HashMap<i64, Instant>,
}

impl Book {
    /// Ein neues Abo beginnt: Sein Stand ersetzt den alten erst, wenn er
    /// vollständig ist.
    pub fn restart(&mut self) {
        self.incoming.clear();
        self.complete = false;
    }

    /// Eine Meldung; `true`, wenn sich der gezeigte Stand geändert hat.
    pub fn apply(&mut self, slot: u64, holding: Holding) -> bool {
        let key = (slot, holding.con_id);
        let target = if self.complete {
            &mut self.shown
        } else {
            &mut self.incoming
        };
        if holding.quantity == 0.0 {
            target.remove(&key).is_some() && self.complete
        } else {
            target.insert(key, holding.clone()).as_ref() != Some(&holding) && self.complete
        }
    }

    /// `PositionEnd`: der Stand des Abos ist vollständig und gilt.
    pub fn end(&mut self) -> bool {
        if self.complete {
            return false;
        }
        self.shown = std::mem::take(&mut self.incoming);
        self.complete = true;
        true
    }

    /// Option, deren Basiswert noch zu suchen ist (fällig zu `now`).
    pub fn next_lookup(&self, now: Instant) -> Option<Holding> {
        let mut open: Vec<&Holding> = self
            .shown
            .values()
            .filter(|h| h.option.is_some())
            .filter(|h| !self.details.contains_key(&h.con_id))
            .filter(|h| self.retry.get(&h.con_id).is_none_or(|t| now >= *t))
            .collect();
        open.sort_by_key(|h| h.con_id);
        open.first().map(|h| (*h).clone())
    }

    /// Ergebnis einer Suche; `true`, wenn der Stand sich dadurch ändert.
    pub fn found(&mut self, con_id: i64, result: Result<OptionDetails, ()>, now: Instant) -> bool {
        match result {
            Ok(d) => {
                let known = d != OptionDetails::default();
                self.details.insert(con_id, d);
                self.retry.remove(&con_id);
                known
            }
            Err(()) => {
                self.retry.insert(con_id, now + RETRY);
                false
            }
        }
    }

    /// Die Bremse war doch nicht frei: dieselbe Suche nach [`QUIET`] noch
    /// einmal, ohne Fehler.
    pub fn busy(&mut self, con_id: i64, now: Instant) {
        self.retry.insert(con_id, now + QUIET);
    }

    /// Zeile fürs Log, nur mit Anzahlen.
    pub fn summary(&self) -> String {
        let holdings = self.holdings();
        let options = holdings.iter().filter(|h| h.option.is_some()).count();
        let open = holdings.iter().filter(|h| h.needs_underlying()).count();
        // Ohne Chart: andere Arten und Optionen ohne lesbare Bedingungen.
        let mut other: Vec<i64> = self
            .shown
            .values()
            .filter(|h| {
                h.kind == HoldingKind::Other
                    || (matches!(h.kind, HoldingKind::Option | HoldingKind::FutureOption)
                        && h.option.is_none())
            })
            .map(|h| h.con_id)
            .collect();
        other.sort_unstable();
        other.dedup();
        format!(
            "{} Positionen, davon {options} Optionen ({open} ohne Basiswert); {} ohne Chart",
            holdings.len(),
            other.len()
        )
    }

    /// Zusammengefasster Stand mit den bekannten Angaben der Optionen:
    /// Basiswert, Börse für Kursabos, tatsächlicher Verfall statt letztem
    /// Handelstag und, wenn die Position keine nennt, Multiplikator und
    /// Handelsklasse.
    pub fn holdings(&self) -> Vec<Holding> {
        aggregate(self.shown.values().cloned().map(|mut h| {
            if let Some(o) = h.option.as_mut() {
                let d = self.details.get(&h.con_id).cloned().unwrap_or_default();
                h.underlying = d.underlying;
                h.exchange = d.exchange;
                if let Some(expiry) = d.expiry {
                    o.expiry = expiry;
                }
                if !h.knows_multiplier()
                    && let Some(m) = d.multiplier
                {
                    h.multiplier = m;
                }
                if h.trading_class.is_none() {
                    h.trading_class = d.trading_class;
                }
            }
            h
        }))
    }
}

/// Eine laufende Suche nach den Angaben einer Option im Hilfsthread;
/// `Ok(None)`: Die Bremse war doch nicht frei, nichts gesendet.
struct Lookup {
    con_id: i64,
    result: Receiver<Result<Option<OptionDetails>, IbError>>,
}

fn start_lookup(session: &Session, holding: Holding) -> Result<Lookup, IbError> {
    let mut own = session.attach()?;
    let (tx, rx) = mpsc::channel();
    let con_id = holding.con_id;
    thread::Builder::new()
        .name("kw-ib-positionen-basis".into())
        .spawn(move || {
            let _ = tx.send(own.option_details(&holding, Some(QUIET)));
        })
        .map_err(|e| IbError::Api(format!("Suche nicht gestartet: {e}")))?;
    Ok(Lookup { con_id, result: rx })
}

fn run(hub: Arc<Hub>, rx: Receiver<Command>, mut emit: impl FnMut(Vec<Holding>) -> bool) {
    let mut book = Book::default();
    let mut conn: Option<Session> = None;
    let mut sub: Option<PositionFeed> = None;
    let mut retry_sub: Option<Instant> = None;
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let mut lookup: Option<Lookup> = None;
    let mut last_emit: Option<Instant> = None;
    let mut dirty = false;
    loop {
        match rx.recv_timeout(TICK) {
            Ok(Command::Close) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if let Some(l) = lookup.as_ref() {
            let done = match l.result.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(IbError::Data("Suche ohne Ergebnis beendet".into())))
                }
            };
            if let Some(result) = done {
                match result {
                    Ok(Some(d)) => dirty |= book.found(l.con_id, Ok(d), now),
                    Ok(None) => book.busy(l.con_id, now),
                    Err(e) => {
                        log::warn!("Positionen: Angaben einer Option nicht gefunden: {e}");
                        book.found(l.con_id, Err(()), now);
                    }
                }
                lookup = None;
            }
        }
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Positionen: Verbindung weg, letzter Stand bleibt");
            conn = None;
            sub = None;
        }
        if conn.is_none() {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Positionen: an Verbindung {}", joined.link);
                        conn = Some(joined.session);
                        joining = None;
                        retry_sub = None;
                    }
                    Some(Err(f)) => {
                        log::info!("Positionen: keine Verbindung ({})", f.message);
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
            // 1101: Verbindung zu IB zurück, Daten verloren. Eine Änderung
            // kann gefehlt haben: neues Abo, sein Stand ersetzt den alten,
            // sobald er vollständig ist.
            if session.drain_notices().iter().any(|n| n.code == 1101) && sub.is_some() {
                log::info!("Positionen: 1101, Abo neu");
                sub = None;
                retry_sub = None;
            }
            if sub.is_none() && retry_sub.is_none_or(|t| now >= t) {
                match session.positions() {
                    Ok(s) => {
                        book.restart();
                        sub = Some(s);
                    }
                    Err(e) => {
                        log::warn!("Positionen: Abo nicht möglich: {e}");
                        retry_sub = Some(now + RETRY);
                    }
                }
            }
            if lookup.is_none()
                && session.idle().is_none_or(|d| d >= QUIET)
                && let Some(h) = book.next_lookup(now)
                && session.background_turn_when_quiet(QUIET)
            {
                let con_id = h.con_id;
                match start_lookup(session, h) {
                    Ok(l) => lookup = Some(l),
                    Err(e) => {
                        log::warn!("Positionen: {e}");
                        book.found(con_id, Err(()), now);
                    }
                }
            }
        }
        if let Some(s) = sub.as_ref() {
            let mut failed: Option<IbError> = None;
            while let Some(item) = s.try_next() {
                match item {
                    Ok(PositionEvent::Holding { slot, holding }) => {
                        dirty |= book.apply(slot, holding);
                    }
                    Ok(PositionEvent::End) => {
                        if book.end() {
                            log::info!("Positionen: {}", book.summary());
                            dirty = true;
                        }
                    }
                    // Nur die Kennung: Der Text könnte ein Konto nennen.
                    Ok(PositionEvent::Notice(code)) => log::info!("Positionen: TWS {code}"),
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            if failed.is_none() && s.is_terminated() {
                failed = Some(IbError::Data("Abo beendet".into()));
            }
            if let Some(e) = failed {
                log::warn!("Positionen: {e}");
                sub = None;
                retry_sub = Some(now + RETRY);
            }
        }
        if dirty && last_emit.is_none_or(|t| now >= t + EMIT_EVERY) {
            if !emit(book.holdings()) {
                break;
            }
            last_emit = Some(now);
            dirty = false;
        }
    }
    log::info!("Positionen: Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use kw_core::{OptionTerms, Right};

    fn put(con_id: i64, quantity: f64) -> Holding {
        Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id,
            kind: HoldingKind::Option,
            symbol: "SPY".into(),
            quantity,
            avg_cost: 100.0,
            multiplier: 100.0,
            option: Some(OptionTerms {
                right: Right::Put,
                strike: 540.0,
                expiry: date(2026, 12, 19),
            }),
            underlying: None,
            exchange: None,
        }
    }

    #[test]
    fn the_state_counts_once_complete_and_per_account() {
        let mut b = Book::default();
        b.restart();
        assert!(!b.apply(1, put(10, -1.0)), "vor PositionEnd nicht gezeigt");
        assert!(!b.apply(2, put(10, -2.0)));
        assert!(b.holdings().is_empty());
        assert!(b.end());
        assert!(!b.end());
        assert_eq!(b.holdings()[0].quantity, -3.0);
        // Neuer Stand eines Kontos ersetzt nur dessen Zeile.
        assert!(b.apply(1, put(10, -4.0)));
        assert_eq!(b.holdings()[0].quantity, -6.0);
        assert!(!b.apply(1, put(10, -4.0)), "gleich: keine Änderung");
        // Geschlossen.
        assert!(b.apply(2, put(10, 0.0)));
        assert!(b.apply(1, put(10, 0.0)));
        assert!(b.holdings().is_empty());
        assert!(!b.apply(1, put(10, 0.0)));
    }

    #[test]
    fn a_new_subscription_replaces_the_state_when_complete() {
        let mut b = Book::default();
        b.restart();
        b.apply(1, put(10, -1.0));
        b.end();
        b.restart();
        b.apply(1, put(11, -1.0));
        // Bis PositionEnd gilt der alte Stand.
        assert_eq!(b.holdings()[0].con_id, 10);
        assert!(b.end());
        assert_eq!(b.holdings()[0].con_id, 11);
    }

    #[test]
    fn underlyings_are_looked_up_once_and_retried_after_errors() {
        let now = Instant::now();
        let mut b = Book::default();
        b.restart();
        b.apply(1, put(10, -1.0));
        b.apply(1, put(11, -1.0));
        assert!(b.next_lookup(now).is_none(), "erst nach PositionEnd");
        b.end();
        assert_eq!(b.next_lookup(now).unwrap().con_id, 10);
        assert!(b.found(10, Ok(details(Some(756_733))), now));
        assert_eq!(b.next_lookup(now).unwrap().con_id, 11);
        assert!(!b.found(11, Err(()), now));
        assert!(
            b.next_lookup(now).is_none(),
            "wartet bis zum nächsten Versuch"
        );
        assert_eq!(b.next_lookup(now + RETRY).unwrap().con_id, 11);
        let h = b.holdings();
        let known: Vec<_> = h.iter().map(|h| (h.con_id, h.underlying)).collect();
        assert_eq!(known, [(10, Some(756_733)), (11, None)]);
        // Kein Basiswert bei IB: nicht erneut suchen.
        assert!(!b.found(11, Ok(details(None)), now));
        assert!(b.next_lookup(now + RETRY).is_none());
    }

    fn details(underlying: Option<i64>) -> OptionDetails {
        OptionDetails {
            underlying,
            ..OptionDetails::default()
        }
    }

    #[test]
    fn details_replace_expiry_and_a_missing_multiplier_and_busy_waits_briefly() {
        let now = Instant::now();
        let mut b = Book::default();
        b.restart();
        let mut fop = put(20, -1.0);
        fop.kind = HoldingKind::FutureOption;
        fop.multiplier = 0.0;
        b.apply(1, fop);
        b.end();
        // Bremse belegt: kein Fehler, nach QUIET noch einmal.
        b.busy(20, now);
        assert!(b.next_lookup(now).is_none());
        assert_eq!(b.next_lookup(now + QUIET).unwrap().con_id, 20);
        assert!(b.found(
            20,
            Ok(OptionDetails {
                underlying: Some(5),
                expiry: Some(date(2026, 12, 18)),
                multiplier: Some(50.0),
                exchange: Some("CME".into()),
                trading_class: Some("E1A".into()),
            }),
            now
        ));
        let h = &b.holdings()[0];
        assert_eq!(h.underlying, Some(5));
        assert_eq!(h.exchange.as_deref(), Some("CME"));
        assert_eq!(h.option.unwrap().expiry, date(2026, 12, 18));
        assert_eq!(h.multiplier, 50.0);
        assert_eq!(h.unit_cost(), Some(2.0));
        assert_eq!(h.trading_class.as_deref(), Some("E1A"));
    }

    #[test]
    fn the_trading_class_comes_from_the_position_or_else_its_details() {
        let now = Instant::now();
        let mut b = Book::default();
        b.restart();
        // Gleiches Datum, andere Klasse (etwa AM- und PM-Verfall).
        let mut am = put(30, -1.0);
        am.trading_class = Some("XYZ".into());
        let mut pm = put(31, -1.0);
        pm.trading_class = Some("XYZW".into());
        b.apply(1, am);
        b.apply(1, pm);
        b.apply(1, put(32, -1.0));
        b.end();
        let class = |b: &Book, con_id: i64| {
            b.holdings()
                .into_iter()
                .find(|h| h.con_id == con_id)
                .and_then(|h| h.trading_class)
        };
        assert_eq!(class(&b, 30).as_deref(), Some("XYZ"));
        assert_eq!(class(&b, 31).as_deref(), Some("XYZW"));
        assert_eq!(class(&b, 32), None, "noch unbekannt");
        // Die Details ergänzen eine fehlende Klasse, ersetzen aber keine.
        for con_id in [31, 32] {
            assert!(b.found(
                con_id,
                Ok(OptionDetails {
                    trading_class: Some("XYZ".into()),
                    ..details(Some(5))
                }),
                now
            ));
        }
        assert_eq!(class(&b, 31).as_deref(), Some("XYZW"));
        assert_eq!(class(&b, 32).as_deref(), Some("XYZ"));
    }

    #[test]
    fn details_wait_for_a_quiet_throttle_and_the_background_turn() {
        use crate::throttle::{START_QUIET, Throttle};
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.connected(t0);
        let mut b = Book::default();
        b.restart();
        b.apply(1, put(20, -1.0));
        b.end();
        assert_eq!(b.next_lookup(t0).unwrap().con_id, 20);
        // Erst 30 s nach dem Verbinden.
        assert!(!th.background_turn_when_quiet(t0, QUIET));
        // Ein Chart sucht eben einen Kontrakt: Die Angaben der Option warten,
        // bis die Bremse QUIET frei war.
        let chart = t0 + START_QUIET;
        th.record(chart, "contract:SPY:STK:SMART");
        assert!(!th.background_turn_when_quiet(chart + QUIET / 2, QUIET));
        assert!(th.background_turn_when_quiet(chart + QUIET, QUIET));
        // Die Abfrage selbst ist dann in ihrer Spur frei.
        assert!(th.wait_before(chart + QUIET, "contract:id:20").is_zero());
    }

    #[test]
    fn an_unreadable_option_stays_without_lookup() {
        let now = Instant::now();
        let mut b = Book::default();
        b.restart();
        b.apply(1, put(40, -1.0));
        b.apply(
            1,
            Holding {
                option: None,
                trading_class: Some("XYZW".into()),
                ..put(41, -1.0)
            },
        );
        b.end();
        // Keine Detailabfrage für die unlesbare, auch nicht nach Fristen.
        assert_eq!(b.next_lookup(now).unwrap().con_id, 40);
        b.found(40, Ok(details(Some(5))), now);
        assert!(b.next_lookup(now + RETRY).is_none());
        // Sie bleibt im Stand, mit Art, Klasse und Multiplikator, ohne
        // Bedingungen; Details ändern sie nicht.
        let holdings = b.holdings();
        let u = holdings.iter().find(|h| h.con_id == 41).unwrap();
        assert_eq!((u.kind, u.option), (HoldingKind::Option, None));
        assert_eq!(u.trading_class.as_deref(), Some("XYZW"));
        assert_eq!((u.multiplier, u.underlying), (100.0, None));
        assert!(!u.needs_underlying());
        assert_eq!(
            b.summary(),
            "2 Positionen, davon 1 Optionen (0 ohne Basiswert); 1 ohne Chart"
        );
        // Kein Kursabo für Kennzahlen, auch mit bekannter Börse.
        let listed = Holding {
            exchange: Some("SMART".into()),
            ..u.clone()
        };
        assert_eq!(crate::greeks::OptionListed::of(&listed), None);
    }

    #[test]
    fn the_log_line_has_counts_only() {
        let now = Instant::now();
        let mut b = Book::default();
        b.restart();
        b.apply(1, put(10, -1.0));
        b.apply(1, put(11, -2.0));
        b.apply(
            1,
            Holding {
                kind: HoldingKind::Other,
                ..put(12, 5.0)
            },
        );
        b.end();
        b.found(10, Ok(details(Some(1))), now);
        let line = b.summary();
        assert_eq!(
            line,
            "2 Positionen, davon 2 Optionen (1 ohne Basiswert); 1 ohne Chart"
        );
        assert!(!line.contains("SPY") && !line.contains("540"));
    }
}
