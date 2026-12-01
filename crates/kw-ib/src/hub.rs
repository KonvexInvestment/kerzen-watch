//! Eine TWS-Verbindung für alle Charts eines Programms (Funktion „Mehrere
//! Charts“). Je Rechner gibt es nur eine Client-ID; ein zweites Programm
//! oder eine zweite Verbindung bekäme „Client-ID belegt“.
//!
//! - Jeder Chart hat seinen eigenen [`crate::worker::Worker`] mit eigenem
//!   [`crate::live::Supervisor`]. Wo der bisher verband, fragt er den Hub:
//!   [`Hub::join`] gibt eine Marke, [`Hub::poll`] das Ergebnis.
//! - Steht die Verbindung, bekommt der Chart sofort eine eigene
//!   [`Session`] daran ([`Session::attach`]). Läuft ein Versuch, wartet er
//!   auf denselben; sonst beginnt er einen. Ein gescheiterter Versuch
//!   scheitert für alle, die auf ihn warten, mit demselben Grund.
//! - Meldungen zur Verbindung (1100, gestörte Farmen) liest der Hub aus
//!   der Session des Aufbaus mit, auch die vom Verbindungsaufbau. Jeder
//!   Chart bekommt beim Anhängen den Stand als Startmeldungen
//!   ([`Joined::seed`]), sonst zeigte ein Chart, der während einer Störung
//!   dazukommt, „live“ (Codex Mehrere Charts R1).
//! - Neustart eines Charts (Abo gestört, 1101, Farm zurück) baut nur seine
//!   Session ab; die Verbindung bleibt und der nächste Versuch hängt sich
//!   gleich wieder an. Ausnahme [`Hub::exclusive`] (`--record`): Jeder
//!   Neustart verbindet neu wie in S5, damit der Mitschnitt je Verbindung
//!   eine Sitzung bleibt.
//! - Ist die Verbindung selbst gestört (Lebenszeichen ohne Antwort), meldet
//!   der Chart das mit [`Hub::lost`]: Der Hub trennt, jedes Abo aller Charts
//!   endet, und jeder Chart startet neu. Eine Verbindung, deren Socket schon
//!   zu ist, gibt der Hub nicht mehr aus.
//! - Client-ID: Nach einer eigenen Verbindung oder einem Versuch ohne
//!   Antwort kann die TWS die ID noch halten ([`crate::live::ID_GRACE`]).
//!   Der Hub merkt sich das für alle Charts ([`Hub::id_held_until`]), auch
//!   für einen, der erst später dazukommt.
//! - Bremse: Alle Sessions einer Verbindung teilen sie, auch über einen
//!   Neuaufbau hinweg. Zwei Fenster mit demselben Chart fragen den Stream
//!   so nicht binnen 15 s doppelt ab.
//! - Aufgelöste Instrumente merkt sich der Hub [`INSTRUMENT_TTL`] lang,
//!   Futures höchstens bis zum Handelsende des Kontrakts
//!   ([`Hub::instrument`]). Löst ein Chart gerade dasselbe auf, wartet ein
//!   zweiter darauf ([`Hub::claim`]). Zwei Fenster mit demselben Symbol in
//!   anderer Kerzengröße suchen den Kontrakt so nur einmal, statt 15 s auf
//!   die Bremse zu warten.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use kw_core::Instrument;

use crate::ib::{Connecting, Endpoint, IbError, Session};
use crate::live::{Fault, ID_GRACE, Notice};
use crate::select::{InstrumentSpec, expires_at};
use crate::throttle::Throttle;

/// So lange gilt ein aufgelöstes Instrument für weitere Charts.
pub const INSTRUMENT_TTL: Duration = Duration::from_secs(10 * 60);
/// So lange hält ein Chart das Auflösen eines Instruments für sich, falls
/// er dabei verschwindet.
pub const CLAIM_TTL: Duration = Duration::from_secs(30);

/// Abstand, in dem ein Wartender den laufenden Versuch abfragt.
const POLL_STEP: Duration = Duration::from_millis(50);
/// So viele gescheiterte Versuche bleiben für späte Wartende.
const FAILURES_KEPT: usize = 8;

/// Ein gescheiterter Versuch: Folge für den Supervisor und Text fürs Log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub fault: Fault,
    pub message: String,
}

impl Failure {
    fn of(e: &IbError) -> Failure {
        // Auch die Frist des Handshakes in `ibapi` (Gemini S5 R3): Die TWS
        // kann die ID schon eingetragen haben.
        let fault = match e {
            IbError::ConnectTimeout(_) | IbError::Timeout(_) => Fault::Timeout,
            e => Fault::of(e.class()),
        };
        Failure {
            fault,
            message: e.to_string(),
        }
    }

    fn gone(link: u64) -> Failure {
        Failure {
            fault: Fault::Other,
            message: format!("Verbindung {link} ist nicht mehr da"),
        }
    }
}

/// Eine Session für einen Chart, mit der Nummer ihrer Verbindung für
/// [`Hub::lost`].
pub struct Joined {
    pub session: Session,
    pub link: u64,
    /// Stand der Verbindung als Meldungen für den Supervisor: 1100 und je
    /// gestörte Farm 2103.
    pub seed: Vec<Notice>,
}

enum State {
    Down,
    Connecting(Connecting),
    /// Die Verbindung mit der Session des Aufbaus; ihre Meldungen liest
    /// nur der Hub. Charts bekommen Anhänge.
    Up(Session),
}

/// Ein aufgelöstes Instrument.
struct Known {
    spec: InstrumentSpec,
    month: Option<String>,
    at: Instant,
    /// Handelsende bei Futures.
    expires: Option<Timestamp>,
    instrument: Instrument,
}

struct Inner {
    /// Nummer des laufenden oder letzten Versuchs.
    link: u64,
    state: State,
    /// Ergebnisse der letzten gescheiterten Versuche für die, die noch
    /// darauf warten.
    failed: Vec<(u64, Failure)>,
    /// Bremse für den nächsten Versuch.
    throttle: Throttle,
    /// Gestörte Farmen und 1100 der stehenden Verbindung.
    broken_farms: BTreeSet<String>,
    lost: bool,
    /// Bis dann kann eine eigene frühere Verbindung die Client-ID halten.
    id_held_until: Option<Instant>,
    instruments: Vec<Known>,
    /// Wer gerade welches Instrument auflöst, seit wann.
    claims: Vec<(InstrumentSpec, Option<String>, Instant)>,
}

impl Inner {
    /// Liest die Meldungen der Session des Aufbaus und führt den Stand.
    fn read_notices(&mut self) {
        let State::Up(s) = &self.state else { return };
        for n in s.drain_notices() {
            let n = Notice::new(n.code, &n.message);
            match n.code {
                1100 => self.lost = true,
                1101 | 1102 => self.lost = false,
                2103 | 2105 => {
                    self.broken_farms.insert(n.farm);
                }
                2104 | 2106 | 2107 | 2108 => {
                    self.broken_farms.remove(&n.farm);
                }
                _ => {}
            }
        }
    }

    fn seed(&self) -> Vec<Notice> {
        let lost = self.lost.then(|| Notice {
            code: 1100,
            farm: String::new(),
        });
        lost.into_iter()
            .chain(self.broken_farms.iter().map(|farm| Notice {
                code: 2103,
                farm: farm.clone(),
            }))
            .collect()
    }

    /// Die stehende Verbindung fällt weg: Die TWS kann die ID noch halten.
    fn down(&mut self, now: Instant) {
        if let State::Up(s) = &self.state {
            self.throttle = s.throttle();
            self.id_held_until = Some(now + ID_GRACE);
        }
        self.state = State::Down;
        self.broken_farms.clear();
        self.lost = false;
    }

    fn fail(&mut self, link: u64, f: Failure) {
        self.failed.push((link, f));
        if self.failed.len() > FAILURES_KEPT {
            self.failed.remove(0);
        }
    }

    fn joined(&mut self, link: u64) -> Result<Joined, Failure> {
        self.read_notices();
        let State::Up(s) = &self.state else {
            return Err(Failure::gone(link));
        };
        if !s.is_connected() {
            log::info!("Verbindung {link} ist zu");
            self.down(Instant::now());
            return Err(Failure::gone(link));
        }
        let session = s.attach().map_err(|e| Failure::of(&e))?;
        Ok(Joined {
            session,
            link,
            seed: self.seed(),
        })
    }
}

/// Die gemeinsame Verbindung.
pub struct Hub {
    endpoint: Endpoint,
    exclusive: bool,
    inner: Mutex<Inner>,
}

impl Hub {
    pub fn new(endpoint: Endpoint) -> Hub {
        Hub {
            endpoint,
            exclusive: false,
            inner: Mutex::new(Inner {
                link: 0,
                state: State::Down,
                failed: Vec::new(),
                throttle: Throttle::new(),
                broken_farms: BTreeSet::new(),
                lost: false,
                id_held_until: None,
                instruments: Vec::new(),
                claims: Vec::new(),
            }),
        }
    }

    /// Nur ein Chart (`--record`): Jeder Neustart verbindet neu.
    pub fn exclusive(mut self) -> Hub {
        self.exclusive = true;
        self
    }

    pub fn is_exclusive(&self) -> bool {
        self.exclusive
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ein Chart will verbinden. Die Marke gilt für [`Self::poll`]: die
    /// stehende Verbindung, den laufenden Versuch oder einen neuen. `Err`,
    /// wenn kein neuer Versuch beginnen konnte.
    pub fn join(&self) -> Result<u64, IbError> {
        let mut guard = self.inner();
        let inner = &mut *guard;
        inner.read_notices();
        match &inner.state {
            State::Up(s) if s.is_connected() => return Ok(inner.link),
            State::Connecting(_) => return Ok(inner.link),
            State::Up(_) => {
                log::info!("Verbindung {} ist zu", inner.link);
                inner.down(Instant::now());
            }
            State::Down => {}
        }
        let attempt = Connecting::start(&self.endpoint, inner.throttle.clone())?;
        inner.link += 1;
        log::info!("Verbindung {}: Versuch", inner.link);
        inner.state = State::Connecting(attempt);
        Ok(inner.link)
    }

    /// Marke der stehenden Verbindung oder des laufenden Versuchs, ohne
    /// selbst einen zu beginnen; `None`, wenn keiner läuft. Für die Kurse
    /// der Watchlist ([`crate::quotes`]): Verbinden ist Sache der Charts und
    /// ihrer Wartezeiten.
    pub fn current(&self) -> Option<u64> {
        let mut guard = self.inner();
        let inner = &mut *guard;
        inner.read_notices();
        match &inner.state {
            State::Up(s) if s.is_connected() => Some(inner.link),
            State::Connecting(_) => Some(inner.link),
            _ => None,
        }
    }

    /// Ergebnis für die Marke `link`, höchstens `wait` lang abgewartet;
    /// `None`: noch offen.
    pub fn poll(&self, link: u64, wait: Duration) -> Option<Result<Joined, Failure>> {
        let until = Instant::now() + wait;
        loop {
            if let Some(result) = self.try_poll(link) {
                return Some(result);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            thread::sleep(left.min(POLL_STEP));
        }
    }

    fn try_poll(&self, link: u64) -> Option<Result<Joined, Failure>> {
        let mut guard = self.inner();
        let inner = &mut *guard;
        if let Some((_, f)) = inner.failed.iter().find(|(l, _)| *l == link) {
            return Some(Err(f.clone()));
        }
        if inner.link != link {
            // Die Verbindung kam und ist schon wieder weg: neu versuchen.
            return Some(Err(Failure::gone(link)));
        }
        match &mut inner.state {
            State::Up(_) => Some(inner.joined(link)),
            State::Connecting(attempt) => match attempt.poll(Duration::ZERO)? {
                Ok(session) => {
                    log::info!(
                        "Verbindung {link}: verbunden, Server {}",
                        session.server_version()
                    );
                    inner.state = State::Up(session);
                    Some(inner.joined(link))
                }
                Err(e) => {
                    let f = Failure::of(&e);
                    log::warn!("Verbindung {link}: {}", f.message);
                    if f.fault == Fault::Timeout {
                        inner.id_held_until = Some(Instant::now() + ID_GRACE);
                    }
                    inner.state = State::Down;
                    inner.fail(link, f.clone());
                    Some(Err(f))
                }
            },
            State::Down => Some(Err(Failure::gone(link))),
        }
    }

    /// Bis dann kann eine eigene frühere Verbindung die Client-ID halten;
    /// für „Client-ID belegt“ (Codex Mehrere Charts R1).
    pub fn id_held_until(&self) -> Option<Instant> {
        self.inner().id_held_until
    }

    /// Die Verbindung `link` ist gestört: trennen, damit jedes Abo aller
    /// Charts endet und jeder neu startet. Eine ältere Nummer bewirkt nichts.
    pub fn lost(&self, link: u64) {
        let mut guard = self.inner();
        let inner = &mut *guard;
        if inner.link != link {
            return;
        }
        if let State::Up(s) = &inner.state {
            if !self.exclusive {
                log::warn!("Verbindung {link} gestört, wird für alle Charts getrennt");
            }
            s.disconnect();
            inner.down(Instant::now());
        }
    }

    /// Instrument zu `spec` und `month`, wenn ein Chart es vor weniger als
    /// [`INSTRUMENT_TTL`] aufgelöst hat und es noch gehandelt wird.
    pub fn instrument(&self, spec: &InstrumentSpec, month: Option<&str>) -> Option<Instrument> {
        self.instrument_at(spec, month, Instant::now(), Timestamp::now())
    }

    fn instrument_at(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        now: Instant,
        wall: Timestamp,
    ) -> Option<Instrument> {
        let mut inner = self.inner();
        inner.instruments.retain(|k| {
            now.saturating_duration_since(k.at) < INSTRUMENT_TTL
                && k.expires.is_none_or(|t| wall < t)
        });
        inner
            .instruments
            .iter()
            .find(|k| k.spec == *spec && k.month.as_deref() == month)
            .map(|k| k.instrument.clone())
    }

    /// Merkt sich ein aufgelöstes Instrument für andere Charts und gibt
    /// das Auflösen frei.
    pub fn remember(&self, spec: &InstrumentSpec, month: Option<&str>, instrument: &Instrument) {
        self.remember_at(spec, month, instrument, Instant::now());
    }

    fn remember_at(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        instrument: &Instrument,
        now: Instant,
    ) {
        let expires = match (spec, instrument.last_trade_date) {
            (InstrumentSpec::Future(root), Some(date)) => expires_at(date, root.rules().close).ok(),
            _ => None,
        };
        let mut inner = self.inner();
        inner
            .instruments
            .retain(|k| !(k.spec == *spec && k.month.as_deref() == month));
        inner.instruments.push(Known {
            spec: spec.clone(),
            month: month.map(str::to_owned),
            at: now,
            expires,
            instrument: instrument.clone(),
        });
        drop(inner);
        self.release(spec, month);
    }

    /// `true`: Der Chart löst `spec` selbst auf und gibt es danach mit
    /// [`Self::remember`] oder [`Self::release`] frei. `false`: Ein
    /// anderer Chart löst es gerade auf; kurz warten und
    /// [`Self::instrument`] erneut fragen.
    pub fn claim(&self, spec: &InstrumentSpec, month: Option<&str>) -> bool {
        self.claim_at(spec, month, Instant::now())
    }

    fn claim_at(&self, spec: &InstrumentSpec, month: Option<&str>, now: Instant) -> bool {
        let mut inner = self.inner();
        inner
            .claims
            .retain(|(_, _, at)| now.saturating_duration_since(*at) < CLAIM_TTL);
        if inner
            .claims
            .iter()
            .any(|(s, m, _)| s == spec && m.as_deref() == month)
        {
            return false;
        }
        inner
            .claims
            .push((spec.clone(), month.map(str::to_owned), now));
        true
    }

    /// Gibt das Auflösen von `spec` frei, auch ohne Ergebnis.
    pub fn release(&self, spec: &InstrumentSpec, month: Option<&str>) {
        self.inner()
            .claims
            .retain(|(s, m, _)| !(s == spec && m.as_deref() == month));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn hub(port: u16) -> Hub {
        Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        })
    }

    /// Server, der annimmt und gleich schließt; zählt die Verbindungen.
    fn closing_server() -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        thread::spawn(move || {
            for socket in listener.incoming() {
                counter.fetch_add(1, Ordering::SeqCst);
                drop(socket);
            }
        });
        (port, count)
    }

    fn wait(hub: &Hub, link: u64) -> Result<Joined, Failure> {
        loop {
            if let Some(r) = hub.poll(link, Duration::from_millis(250)) {
                return r;
            }
        }
    }

    #[test]
    fn charts_share_one_attempt_and_its_failure() {
        let (port, count) = closing_server();
        let hub = hub(port);
        let a = hub.join().unwrap();
        let b = hub.join().unwrap();
        assert_eq!(a, b, "der zweite Chart wartet auf denselben Versuch");
        let fa = wait(&hub, a).err().unwrap();
        let fb = wait(&hub, b).err().unwrap();
        assert_eq!(fa, fb);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // Danach beginnt der nächste Chart einen neuen Versuch.
        let c = hub.join().unwrap();
        assert_eq!(c, a + 1);
        assert!(wait(&hub, c).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_resolved_instrument_serves_other_charts_for_a_while() {
        let hub = hub(1);
        let vx = InstrumentSpec::parse("VX", None);
        let spy = InstrumentSpec::parse("SPY", None);
        let instrument = Instrument {
            con_id: 1,
            kind: kw_core::InstrumentKind::Future,
            symbol: "VIX".into(),
            local_symbol: "VXZ6".into(),
            exchange: "CFE".into(),
            primary_exchange: None,
            trading_class: "VX".into(),
            currency: "USD".into(),
            multiplier: Some(1000.0),
            min_tick: 0.05,
            time_zone: "US/Central".into(),
            contract_month: Some("202612".into()),
            last_trade_date: None,
        };
        let t0 = Instant::now();
        let wall = Timestamp::now();
        hub.remember_at(&vx, None, &instrument, t0);
        assert_eq!(
            hub.instrument_at(&vx, None, t0, wall),
            Some(instrument.clone())
        );
        assert_eq!(hub.instrument_at(&vx, Some("2027-01"), t0, wall), None);
        assert_eq!(hub.instrument_at(&spy, None, t0, wall), None);
        let later = t0 + INSTRUMENT_TTL;
        assert_eq!(
            hub.instrument_at(&vx, None, later, wall),
            None,
            "abgelaufen"
        );
        assert!(hub.inner().instruments.is_empty());
        // Futures höchstens bis zum Handelsende (Codex Mehrere Charts R1).
        let expiring = Instrument {
            last_trade_date: Some(jiff::civil::date(2026, 12, 16)),
            ..instrument
        };
        hub.remember_at(&vx, None, &expiring, t0);
        let before: Timestamp = "2026-12-16T13:59:00Z".parse().unwrap();
        let after: Timestamp = "2026-12-16T14:00:00Z".parse().unwrap();
        assert!(hub.instrument_at(&vx, None, t0, before).is_some());
        assert_eq!(hub.instrument_at(&vx, None, t0, after), None);
    }

    #[test]
    fn without_a_connection_the_quotes_do_not_start_one() {
        let hub = hub(1);
        assert_eq!(hub.current(), None);
        assert_eq!(hub.inner().link, 0, "kein Versuch");
    }

    #[test]
    fn one_chart_resolves_and_the_other_waits_for_it() {
        let hub = hub(1);
        let vx = InstrumentSpec::parse("VX", None);
        let t0 = Instant::now();
        assert!(hub.claim_at(&vx, None, t0));
        assert!(!hub.claim_at(&vx, None, t0), "zweiter Chart wartet");
        assert!(hub.claim_at(&vx, Some("2027-01"), t0), "anderer Monat");
        hub.release(&vx, None);
        assert!(hub.claim_at(&vx, None, t0));
        // Ein verschwundener Chart hält das Auflösen nicht ewig.
        assert!(hub.claim_at(&vx, None, t0 + CLAIM_TTL));
    }

    #[test]
    fn the_seed_reports_the_state_of_the_connection() {
        let hub = hub(1);
        let mut inner = hub.inner();
        assert!(inner.seed().is_empty());
        inner.broken_farms.insert("usfarm".into());
        inner.lost = true;
        let codes: Vec<(i32, String)> =
            inner.seed().into_iter().map(|n| (n.code, n.farm)).collect();
        assert_eq!(codes, [(1100, String::new()), (2103, "usfarm".into())]);
        inner.down(Instant::now());
        assert!(inner.seed().is_empty());
    }

    #[test]
    fn an_old_mark_fails_instead_of_waiting() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let hub = hub(port);
        let a = hub.join().unwrap();
        assert!(wait(&hub, a).is_err());
        let b = hub.join().unwrap();
        // Die Marke a gehört zum gescheiterten Versuch; sie bleibt beim
        // gemerkten Ergebnis, auch während b läuft.
        assert!(matches!(hub.poll(a, Duration::ZERO), Some(Err(_))));
        hub.lost(a);
        assert_eq!(
            hub.join().unwrap(),
            b,
            "lost mit alter Nummer bewirkt nichts"
        );
    }
}
