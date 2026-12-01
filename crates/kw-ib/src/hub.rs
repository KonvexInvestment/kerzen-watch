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
//! - Neustart eines Charts (Abo gestört, 1101, Farm zurück) baut nur seine
//!   Session ab; die Verbindung bleibt und der nächste Versuch hängt sich
//!   gleich wieder an.
//! - Ist die Verbindung selbst gestört (Lebenszeichen ohne Antwort), meldet
//!   der Chart das mit [`Hub::lost`]: Der Hub trennt, jedes Abo aller Charts
//!   endet, und jeder Chart startet neu. Eine Verbindung, deren Socket schon
//!   zu ist, gibt der Hub nicht mehr aus.
//! - Bremse: Alle Sessions einer Verbindung teilen sie, auch über einen
//!   Neuaufbau hinweg. Zwei Fenster mit demselben Chart fragen den Stream
//!   so nicht binnen 15 s doppelt ab.
//! - Aufgelöste Instrumente merkt sich der Hub [`INSTRUMENT_TTL`] lang
//!   ([`Hub::instrument`]): Zwei Fenster mit demselben Symbol in anderer
//!   Kerzengröße suchen den Kontrakt so nur einmal, statt 15 s auf die
//!   Bremse zu warten. Danach sucht ein neues Fenster wieder, damit ein
//!   lange laufendes Programm keinen abgelaufenen Futures-Kontrakt wählt.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use kw_core::Instrument;

use crate::ib::{Connecting, Endpoint, IbError, Session};
use crate::live::Fault;
use crate::select::InstrumentSpec;
use crate::throttle::Throttle;

/// So lange gilt ein aufgelöstes Instrument für weitere Charts.
pub const INSTRUMENT_TTL: Duration = Duration::from_secs(10 * 60);

/// Abstand, in dem ein Wartender den laufenden Versuch abfragt.
const POLL_STEP: Duration = Duration::from_millis(50);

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
}

/// Eine Session für einen Chart, mit der Nummer ihrer Verbindung für
/// [`Hub::lost`].
pub struct Joined {
    pub session: Session,
    pub link: u64,
}

enum State {
    Down,
    Connecting(Connecting),
    /// Die Verbindung; der Hub hält eine eigene Session daran, deren
    /// Meldungen er nicht liest. Ausgegeben werden nur Anhänge.
    Up(Session),
}

struct Inner {
    /// Nummer des laufenden oder letzten Versuchs.
    link: u64,
    state: State,
    /// Ergebnis des letzten gescheiterten Versuchs für die, die noch darauf
    /// warten.
    failed: Option<(u64, Failure)>,
    /// Bremse für den nächsten Versuch.
    throttle: Throttle,
    /// Aufgelöste Instrumente: Anfrage, Monat, Zeitpunkt.
    instruments: Vec<(InstrumentSpec, Option<String>, Instant, Instrument)>,
}

/// Die gemeinsame Verbindung.
pub struct Hub {
    endpoint: Endpoint,
    inner: Mutex<Inner>,
}

impl Hub {
    pub fn new(endpoint: Endpoint) -> Hub {
        Hub {
            endpoint,
            inner: Mutex::new(Inner {
                link: 0,
                state: State::Down,
                failed: None,
                throttle: Throttle::new(),
                instruments: Vec::new(),
            }),
        }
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
        match &inner.state {
            State::Up(s) if s.is_connected() => return Ok(inner.link),
            State::Connecting(_) => return Ok(inner.link),
            State::Up(s) => {
                log::info!("Verbindung {} ist zu", inner.link);
                inner.throttle = s.throttle();
            }
            State::Down => {}
        }
        inner.state = State::Down;
        let attempt = Connecting::start(&self.endpoint, inner.throttle.clone())?;
        inner.link += 1;
        log::info!("Verbindung {}: Versuch", inner.link);
        inner.state = State::Connecting(attempt);
        Ok(inner.link)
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
        let mut inner = self.inner();
        if let Some((failed, f)) = &inner.failed
            && *failed == link
        {
            return Some(Err(f.clone()));
        }
        if inner.link != link {
            // Die Verbindung kam und ist schon wieder weg: neu versuchen.
            return Some(Err(Failure {
                fault: Fault::Other,
                message: format!("Verbindung {link} ist nicht mehr da"),
            }));
        }
        let joined = |s: &Session| {
            s.attach()
                .map(|session| Joined { session, link })
                .map_err(|e| Failure::of(&e))
        };
        match &mut inner.state {
            State::Up(s) => Some(joined(s)),
            State::Connecting(attempt) => match attempt.poll(Duration::ZERO)? {
                Ok(session) => {
                    log::info!(
                        "Verbindung {link}: verbunden, Server {}",
                        session.server_version()
                    );
                    let result = joined(&session);
                    inner.state = State::Up(session);
                    Some(result)
                }
                Err(e) => {
                    let f = Failure::of(&e);
                    log::warn!("Verbindung {link}: {}", f.message);
                    inner.state = State::Down;
                    inner.failed = Some((link, f.clone()));
                    Some(Err(f))
                }
            },
            State::Down => Some(Err(Failure {
                fault: Fault::Other,
                message: format!("Verbindung {link} ist nicht mehr da"),
            })),
        }
    }

    /// Instrument zu `spec` und `month`, wenn ein Chart es vor weniger als
    /// [`INSTRUMENT_TTL`] aufgelöst hat.
    pub fn instrument(&self, spec: &InstrumentSpec, month: Option<&str>) -> Option<Instrument> {
        self.instrument_at(spec, month, Instant::now())
    }

    fn instrument_at(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        now: Instant,
    ) -> Option<Instrument> {
        let mut inner = self.inner();
        inner
            .instruments
            .retain(|(_, _, at, _)| now.saturating_duration_since(*at) < INSTRUMENT_TTL);
        inner
            .instruments
            .iter()
            .find(|(s, m, _, _)| s == spec && m.as_deref() == month)
            .map(|(_, _, _, i)| i.clone())
    }

    /// Merkt sich ein aufgelöstes Instrument für andere Charts.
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
        let mut inner = self.inner();
        inner
            .instruments
            .retain(|(s, m, _, _)| !(s == spec && m.as_deref() == month));
        inner.instruments.push((
            spec.clone(),
            month.map(str::to_owned),
            now,
            instrument.clone(),
        ));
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
            log::warn!("Verbindung {link} gestört, wird für alle Charts getrennt");
            inner.throttle = s.throttle();
            s.disconnect();
            inner.state = State::Down;
        }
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
        hub.remember_at(&vx, None, &instrument, t0);
        assert_eq!(hub.instrument_at(&vx, None, t0), Some(instrument.clone()));
        assert_eq!(hub.instrument_at(&vx, Some("2027-01"), t0), None);
        assert_eq!(hub.instrument_at(&spy, None, t0), None);
        let later = t0 + INSTRUMENT_TTL;
        assert_eq!(hub.instrument_at(&vx, None, later), None, "abgelaufen");
        assert!(hub.inner().instruments.is_empty());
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
