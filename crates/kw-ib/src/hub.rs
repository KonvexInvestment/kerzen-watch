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
//!   Neuaufbau hinweg.
//! - Gemeinsamer Stream (Funktion „Leistung“, [`Hub::tap`]): Charts mit
//!   derselben Reihe auf derselben Verbindung hängen an einem Abo
//!   ([`crate::feed`]). Ein zweites Fenster mit demselben Chart fragt so
//!   nicht noch einmal ab.
//! - Aufgelöste Instrumente merkt sich der Hub, Futures höchstens bis zum
//!   Handelsende des Kontrakts ([`Hub::instrument`]): ohne Cache
//!   [`INSTRUMENT_TTL`] lang, mit Cache ([`Hub::with_cache`]) Aktien
//!   [`STOCK_TTL`] lang, auch auf der Platte. Ein fester Kontrakt über seine
//!   conId ([`InstrumentSpec::Contract`]) gilt wie die Art, zu der er sich
//!   auflöst ([`InstrumentSpec::trading_end`]). Löst ein Chart gerade
//!   dasselbe auf, wartet ein zweiter darauf ([`Hub::claim`]).
//! - Cache der Reihen (mit [`Hub::with_cache`]): die zuletzt genutzten
//!   [`RAM_SERIES`] im Speicher, alle auf der Platte
//!   ([`crate::cache::DiskCache`]). Die Charts zeigen ihn sofort
//!   ([`Hub::cached_series`]), der Stream fragt nur die Lücke ab.
//!   `--record` ([`Hub::exclusive`]) hat keinen Cache.
//!
//! Sperren: erst der Hub, dann ein Stream; der Thread eines Streams ruft
//! den Hub nie, während er seine eigene Sperre hält.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use kw_core::hours::MarketHours;
use kw_core::{Bar, BarSize, CachedSeries, Instrument, InstrumentKind};

use crate::cache::{DiskCache, SeriesKey, StoredInstrument, spec_key};
use crate::feed::{self, Feed, Tap};
use crate::ib::{Connecting, Endpoint, IbError, Session};
use crate::live::{Fault, ID_GRACE, Notice};
use crate::select::InstrumentSpec;
use crate::throttle::Throttle;

/// So lange gilt ein aufgelöstes Instrument ohne Cache für weitere Charts.
pub const INSTRUMENT_TTL: Duration = Duration::from_secs(10 * 60);
/// So lange gilt eine aufgelöste Aktie mit Cache (Bennetts Wahl, Funktion
/// „Leistung“); Futures gelten bis zum Handelsende.
pub const STOCK_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// So viele Reihen hält der Hub im Speicher.
pub const RAM_SERIES: usize = 32;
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
    /// Stand der Verbindung als Meldungen: 1100 und je gestörte Farm ihre
    /// Meldung, 2103 für eine Kursfarm, 2105 für eine Historienfarm (HMDS).
    /// Charts zählen beide ([`crate::live::Supervisor`]), die Kurse nur
    /// Kursfarmen ([`crate::quotes::Feed::seeded`]).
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
#[derive(Debug, Clone)]
struct Known {
    /// [`spec_key`] der Anfrage.
    spec: String,
    month: Option<String>,
    /// Gilt bis dann.
    until: Timestamp,
    instrument: Instrument,
}

impl Known {
    fn stored(&self) -> StoredInstrument {
        StoredInstrument {
            spec: self.spec.clone(),
            month: self.month.clone(),
            until: self.until.as_second(),
            instrument: self.instrument.clone(),
        }
    }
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
    /// Stand der stehenden Verbindung aus ihren Meldungen.
    seen: Seen,
    /// Bis dann kann eine eigene frühere Verbindung die Client-ID halten.
    id_held_until: Option<Instant>,
    instruments: Vec<Known>,
    /// Die Kontrakte der Platte sind gelesen.
    instruments_loaded: bool,
    /// Wer gerade welches Instrument auflöst, seit wann.
    claims: Vec<(InstrumentSpec, Option<String>, Instant)>,
    /// Zuletzt genutzte Reihen, mit Zeit der letzten Nutzung.
    series: Vec<(SeriesKey, CachedSeries, Instant)>,
    /// Laufende Streams.
    feeds: Vec<Arc<Feed>>,
    /// Je Reihe der Stream, der den Cache schreiben darf: der zuletzt
    /// geladene der laufenden Epoche. Ein älterer, der noch andere Charts
    /// bedient, überschreibt so keinen berichtigten Stand (Codex Leistung
    /// R1, R2).
    writers: Vec<(SeriesKey, u64)>,
    /// Epoche je Reihe, hochgezählt bei jedem verworfenen Cache (Überlapp
    /// geändert). Ein Chart mit Daten einer älteren ersetzt beim nächsten
    /// Snapshot alles (Codex Leistung R2).
    epochs: Vec<(SeriesKey, u64)>,
    /// Schreib-Revision je Reihe, hochgezählt bei jedem Speichern (Stream,
    /// Vorladen, Nachladen älterer Kerzen) und Verwerfen, damit ein
    /// Hintergrund-Refresh nie zwischenzeitliche Backfills überschreibt.
    revisions: Vec<(SeriesKey, u64)>,
    /// Verworfene Reihen, deren Datei nicht mehr gelesen wird, bis ein
    /// neuer Stand gespeichert ist; auch wenn das Löschen scheiterte
    /// (Codex Leistung R3).
    unread: Vec<SeriesKey>,
    /// Vergessene Kontrakte (Schlüssel, Monat, conId): Steht einer noch auf
    /// der Platte, weil das Schreiben scheiterte, kommt er nicht zurück
    /// (Codex Leistung R3).
    forgotten: Vec<(String, Option<String>, i64)>,
    /// Zuletzt versuchte Handelszeiten-Auffrischung je `con_id`, damit
    /// fehlende oder abgelaufene Kalender nicht in Schleifen abgefragt werden.
    hours_refreshed: Vec<(i64, Instant)>,
}

/// Stand einer Verbindung aus den Meldungen der Session des Aufbaus.
#[derive(Debug, Default)]
struct Seen {
    /// Gestörte Farmen mit der Meldung, die sie gestört nannte (2103
    /// Kursfarm, 2105 Historienfarm), damit der Stand beim Anhängen die Art
    /// behält ([`Joined::seed`]).
    broken_farms: BTreeSet<(i32, String)>,
    /// 1100 bis 1101 oder 1102.
    lost: bool,
}

impl Seen {
    /// Führt den Stand mit allen bisher eingegangenen Meldungen der Session
    /// `s`.
    fn read(&mut self, s: &Session) {
        for n in s.drain_notices() {
            self.note(Notice::new(n.code, &n.message));
        }
    }

    /// Führt den Stand mit einer Meldung. Eine zurückgemeldete Farm (2104
    /// bis 2108) gilt wieder, gleich unter welcher Meldung sie gestört war,
    /// wie im Supervisor.
    fn note(&mut self, n: Notice) {
        match n.code {
            1100 => self.lost = true,
            1101 | 1102 => self.lost = false,
            2103 | 2105 => {
                self.broken_farms.insert((n.code, n.farm));
            }
            2104 | 2106 | 2107 | 2108 => {
                self.broken_farms.retain(|(_, farm)| *farm != n.farm);
            }
            _ => {}
        }
    }

    fn seed(&self) -> Vec<Notice> {
        let lost = self.lost.then(|| Notice {
            code: 1100,
            farm: String::new(),
        });
        lost.into_iter()
            .chain(self.broken_farms.iter().map(|(code, farm)| Notice {
                code: *code,
                farm: farm.clone(),
            }))
            .collect()
    }
}

/// Neue Session mit dem Stand der Verbindung als Seed: erst anhängen
/// (`attach` abonniert die künftigen Meldungen), dann die bisherigen lesen
/// und den Seed bilden (`seed`). So steht jede Meldung im Seed oder im
/// Strom der neuen Session, auch eine, die genau dazwischen kommt. Andersherum
/// ginge sie verloren: Eine Kursfarm, die sich dazwischen erholt, bliebe für
/// den Neuen gestört (Codex Optionen R2). Steht eine Meldung in beiden,
/// schadet das nicht; gestörte Farmen zählen als Menge.
fn attach_then_seed<S>(
    attach: impl FnOnce() -> Result<S, Failure>,
    seed: impl FnOnce() -> Vec<Notice>,
) -> Result<(S, Vec<Notice>), Failure> {
    let session = attach()?;
    Ok((session, seed()))
}

impl Inner {
    /// Liest die Meldungen der Session des Aufbaus und führt den Stand.
    fn read_notices(&mut self) {
        if let State::Up(s) = &self.state {
            self.seen.read(s);
        }
    }

    /// Die stehende Verbindung fällt weg: Die TWS kann die ID noch halten.
    fn down(&mut self, now: Instant) {
        if let State::Up(s) = &self.state {
            self.throttle = s.throttle();
            self.id_held_until = Some(now + ID_GRACE);
        }
        self.state = State::Down;
        self.seen = Seen::default();
    }

    fn fail(&mut self, link: u64, f: Failure) {
        self.failed.push((link, f));
        if self.failed.len() > FAILURES_KEPT {
            self.failed.remove(0);
        }
    }

    fn joined(&mut self, link: u64) -> Result<Joined, Failure> {
        let State::Up(s) = &self.state else {
            return Err(Failure::gone(link));
        };
        if !s.is_connected() {
            log::info!("Verbindung {link} ist zu");
            self.down(Instant::now());
            return Err(Failure::gone(link));
        }
        let seen = &mut self.seen;
        let (session, seed) = attach_then_seed(
            || s.attach().map_err(|e| Failure::of(&e)),
            || {
                seen.read(s);
                seen.seed()
            },
        )?;
        Ok(Joined {
            session,
            link,
            seed,
        })
    }
}

impl Inner {
    /// Der Stream, der den Cache der Reihe schreiben darf.
    fn writer(&self, key: &SeriesKey) -> Option<u64> {
        self.writers.iter().find(|w| w.0 == *key).map(|w| w.1)
    }

    fn epoch(&self, key: &SeriesKey) -> u64 {
        self.epochs.iter().find(|e| e.0 == *key).map_or(0, |e| e.1)
    }

    fn revision(&self, key: &SeriesKey) -> u64 {
        self.revisions
            .iter()
            .find(|r| r.0 == *key)
            .map_or(0, |r| r.1)
    }

    fn bump_revision(&mut self, key: &SeriesKey) -> u64 {
        let next = self.revision(key) + 1;
        self.revisions.retain(|r| r.0 != *key);
        self.revisions.push((*key, next));
        next
    }
}

/// Nimmt gespeicherte Kontrakte auf, die gültig sind und noch fehlen; ein
/// ungültiger (etwa conId 0) wird normal aufgelöst (Codex Leistung R1).
fn adopt(instruments: &mut Vec<Known>, stored: Vec<StoredInstrument>) {
    for st in stored {
        if let Err(e) = st.instrument.validate() {
            log::warn!("Kontrakt {} im Cache verworfen: {e}", st.spec);
            continue;
        }
        if instruments
            .iter()
            .any(|k| k.spec == st.spec && k.month == st.month)
        {
            continue;
        }
        let Ok(until) = Timestamp::from_second(st.until) else {
            continue;
        };
        instruments.push(Known {
            spec: st.spec,
            month: st.month,
            until,
            instrument: st.instrument,
        });
    }
}

/// Die gemeinsame Verbindung.
pub struct Hub {
    endpoint: Endpoint,
    exclusive: bool,
    /// Cache auf der Platte; ohne ihn auch keiner im Speicher.
    cache: Option<DiskCache>,
    /// Lesen und Schreiben der Kontrakte auf der Platte, nacheinander; wer
    /// liest, wartet, bis die Datei geladen ist (Codex Leistung R1).
    disk: Mutex<()>,
    /// Speichern und Verwerfen von Reihen nacheinander, damit ein Stream
    /// eine eben verworfene Reihe nicht wieder schreibt (Gemini Leistung R1).
    series_io: Mutex<()>,
    inner: Mutex<Inner>,
}

impl Hub {
    pub fn new(endpoint: Endpoint) -> Hub {
        Hub {
            endpoint,
            exclusive: false,
            cache: None,
            disk: Mutex::new(()),
            series_io: Mutex::new(()),
            inner: Mutex::new(Inner {
                link: 0,
                state: State::Down,
                failed: Vec::new(),
                throttle: Throttle::new(),
                seen: Seen::default(),
                id_held_until: None,
                instruments: Vec::new(),
                instruments_loaded: false,
                claims: Vec::new(),
                series: Vec::new(),
                feeds: Vec::new(),
                writers: Vec::new(),
                epochs: Vec::new(),
                revisions: Vec::new(),
                unread: Vec::new(),
                forgotten: Vec::new(),
                hours_refreshed: Vec::new(),
            }),
        }
    }

    /// Nur ein Chart (`--record`): Jeder Neustart verbindet neu, ohne Cache.
    pub fn exclusive(mut self) -> Hub {
        self.exclusive = true;
        self.cache = None;
        self
    }

    /// Cache der Kontrakte und Reihen im Ordner `dir`, außer bei
    /// [`Self::exclusive`].
    pub fn with_cache(mut self, dir: PathBuf) -> Hub {
        if !self.exclusive {
            self.cache = Some(DiskCache::new(dir));
        }
        self
    }

    pub fn has_cache(&self) -> bool {
        self.cache.is_some()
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

    /// Instrument zu `spec` und `month`, wenn ein Chart es aufgelöst hat
    /// und es noch gilt: ohne Cache [`INSTRUMENT_TTL`] lang, mit Cache aus
    /// Speicher oder Platte, Aktien [`STOCK_TTL`] lang; Futures höchstens
    /// bis zum Handelsende.
    pub fn instrument(&self, spec: &InstrumentSpec, month: Option<&str>) -> Option<Instrument> {
        self.instrument_at(spec, month, Timestamp::now())
    }

    fn instrument_at(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        now: Timestamp,
    ) -> Option<Instrument> {
        self.load_instruments();
        let key = spec_key(spec);
        let mut inner = self.inner();
        inner.instruments.retain(|k| now < k.until);
        inner
            .instruments
            .iter()
            .find(|k| k.spec == key && k.month.as_deref() == month)
            .map(|k| k.instrument.clone())
    }

    /// Liest beim ersten Mal die Kontrakte von der Platte; wer zugleich
    /// fragt, wartet darauf.
    fn load_instruments(&self) {
        let Some(cache) = self.cache.as_ref() else {
            return;
        };
        let _disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if self.inner().instruments_loaded {
            return;
        }
        let stored = cache.load_instruments();
        let mut inner = self.inner();
        adopt(&mut inner.instruments, stored);
        inner.instruments_loaded = true;
    }

    /// Schreibt die Kontrakte, die bei `now` gelten, auf die Platte; der
    /// Aufrufer hält die Sperre `disk` seit seiner Änderung, damit niemand
    /// dazwischen den alten Stand von der Platte zurückholt (Codex Leistung
    /// R2). Was dort sonst liegt, bleibt (außer `removed`).
    fn persist(
        &self,
        _disk: &MutexGuard<'_, ()>,
        removed: Option<(&str, Option<&str>)>,
        now: Timestamp,
    ) {
        let Some(cache) = self.cache.as_ref() else {
            return;
        };
        let on_disk: Vec<StoredInstrument> = cache
            .load_instruments()
            .into_iter()
            .filter(|st| removed.is_none_or(|(spec, month)| !st.is(spec, month)))
            .collect();
        let stored: Vec<StoredInstrument> = {
            let mut inner = self.inner();
            let on_disk: Vec<StoredInstrument> = on_disk
                .into_iter()
                .filter(|st| {
                    !inner.forgotten.iter().any(|(spec, month, con_id)| {
                        st.is(spec, month.as_deref()) && st.instrument.con_id == *con_id
                    })
                })
                .collect();
            adopt(&mut inner.instruments, on_disk);
            inner
                .instruments
                .iter()
                .filter(|k| now < k.until)
                .map(Known::stored)
                .collect()
        };
        cache.save_instruments(&stored);
    }

    /// Bis wann ein eben aufgelöstes Instrument gilt.
    fn valid_until(
        &self,
        spec: &InstrumentSpec,
        instrument: &Instrument,
        now: Timestamp,
    ) -> Timestamp {
        let expires = spec.trading_end(instrument);
        let ttl = if self.cache.is_some() && instrument.kind != InstrumentKind::Future {
            STOCK_TTL
        } else {
            INSTRUMENT_TTL
        };
        let by_ttl = SignedDuration::try_from(ttl)
            .ok()
            .and_then(|d| now.checked_add(d).ok())
            .unwrap_or(now);
        match expires {
            // Mit Cache gilt ein Future bis zum Handelsende.
            Some(t) if self.cache.is_some() => t,
            Some(t) => t.min(by_ttl),
            None => by_ttl,
        }
    }

    /// Merkt sich ein aufgelöstes Instrument für andere Charts und gibt
    /// das Auflösen frei; mit Cache auch auf der Platte.
    pub fn remember(&self, spec: &InstrumentSpec, month: Option<&str>, instrument: &Instrument) {
        self.remember_at(spec, month, instrument, Timestamp::now());
    }

    /// Reserviert eine einmalige Auffrischung der IB-Handelszeiten für `con_id`
    /// (höchstens einmal je Stunde), ohne den gecachten Kontrakt zu verwerfen.
    pub fn claim_hours_refresh(&self, con_id: i64) -> bool {
        const COOLDOWN: Duration = Duration::from_secs(3600);
        let now = Instant::now();
        let mut inner = self.inner();
        inner
            .hours_refreshed
            .retain(|&(_, at)| now.duration_since(at) < COOLDOWN);
        if inner.hours_refreshed.iter().any(|&(id, _)| id == con_id) {
            return false;
        }
        inner.hours_refreshed.push((con_id, now));
        true
    }

    /// Gibt eine nicht gestartete Handelszeiten-Auffrischung wieder frei (z. B.
    /// bei Abbruch durch Symbolwechsel vor der Anfrage).
    pub fn release_hours_refresh(&self, con_id: i64) {
        self.inner().hours_refreshed.retain(|&(id, _)| id != con_id);
    }

    /// Aktualisiert `liquid_hours` und `trading_hours` aller gecachten Einträge
    /// für `con_id` (Speicher und `kontrakte.json`), ohne Kontrakt-Identität
    /// oder Gültigkeitsdauer (`until`) anzutasten.
    pub fn update_hours(
        &self,
        con_id: i64,
        liquid_hours: Option<MarketHours>,
        trading_hours: Option<MarketHours>,
    ) {
        self.load_instruments();
        let now = Timestamp::now();
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let mut changed = false;
        {
            let mut inner = self.inner();
            for k in &mut inner.instruments {
                if k.instrument.con_id == con_id
                    && (k.instrument.liquid_hours != liquid_hours
                        || k.instrument.trading_hours != trading_hours)
                {
                    k.instrument.liquid_hours = liquid_hours.clone();
                    k.instrument.trading_hours = trading_hours.clone();
                    changed = true;
                }
            }
        }
        if changed {
            self.persist(&disk, None, now);
        }
    }

    /// Liefert die aktuell im Hub gecachten Handelszeiten (`liquid_hours`,
    /// `trading_hours`) zu `con_id` rein aus dem Speicher (ohne Platten-I/O),
    /// sodass alle parallel laufenden Charts aufgefrischte Kalender übernehmen.
    pub fn cached_hours(&self, con_id: i64) -> Option<(Option<MarketHours>, Option<MarketHours>)> {
        let inner = self.inner();
        inner
            .instruments
            .iter()
            .find(|k| k.instrument.con_id == con_id)
            .map(|k| {
                (
                    k.instrument.liquid_hours.clone(),
                    k.instrument.trading_hours.clone(),
                )
            })
    }

    fn remember_at(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
        instrument: &Instrument,
        now: Timestamp,
    ) {
        self.load_instruments();
        let until = self.valid_until(spec, instrument, now);
        let key = spec_key(spec);
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let mut inner = self.inner();
        inner
            .instruments
            .retain(|k| !(k.spec == key && k.month.as_deref() == month));
        inner
            .forgotten
            .retain(|f| !(f.0 == key && f.1.as_deref() == month && f.2 == instrument.con_id));
        inner.instruments.push(Known {
            spec: key,
            month: month.map(str::to_owned),
            until,
            instrument: instrument.clone(),
        });
        drop(inner);
        self.persist(&disk, None, now);
        drop(disk);
        self.release(spec, month);
    }

    /// Vergisst ein Instrument mit der conId `con_id`, etwa wenn die TWS
    /// den Kontrakt aus dem Cache nicht mehr kennt. Hat ein anderer Chart
    /// inzwischen einen anderen Kontrakt gemerkt, bleibt der.
    pub fn forget(&self, spec: &InstrumentSpec, month: Option<&str>, con_id: i64) {
        self.load_instruments();
        let key = spec_key(spec);
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let mut inner = self.inner();
        let before = inner.instruments.len();
        inner.instruments.retain(|k| {
            !(k.spec == key && k.month.as_deref() == month && k.instrument.con_id == con_id)
        });
        let removed = inner.instruments.len() != before;
        if removed {
            inner
                .forgotten
                .push((key.clone(), month.map(str::to_owned), con_id));
        }
        drop(inner);
        if removed {
            log::info!("Kontrakt {key} (conId {con_id}) vergessen");
            self.persist(&disk, Some((&key, month)), Timestamp::now());
        }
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

    /// Aufgelöstes Instrument aus dem Speicher (ohne Plattenzugriff), für
    /// schnelle Zuordnungen auf dem UI-Thread.
    pub fn instrument_in_memory(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
    ) -> Option<Instrument> {
        let key = spec_key(spec);
        let now = Timestamp::now();
        self.inner()
            .instruments
            .iter()
            .find(|k| k.spec == key && k.month.as_deref() == month && k.until > now)
            .map(|k| k.instrument.clone())
    }

    /// Schlüssel der Reihe eines Instruments (Standard-Handelszeit).
    pub fn series_key(instrument: &Instrument, bar_size: BarSize) -> SeriesKey {
        Self::series_key_for(instrument, bar_size, false)
    }

    /// Schlüssel der Reihe eines Instruments mit wahlweiser Vor-/Nachbörse
    /// ([`crate::worker::use_rth_for`]).
    pub fn series_key_for(
        instrument: &Instrument,
        bar_size: BarSize,
        extended_hours: bool,
    ) -> SeriesKey {
        SeriesKey {
            con_id: instrument.con_id,
            bar_size,
            use_rth: crate::worker::use_rth_for(instrument, bar_size, extended_hours),
        }
    }

    /// Stand der Reihe aus dem Cache: aus einem laufenden Stream, aus dem
    /// Speicher oder von der Platte, mit der Epoche ([`Self::epoch`]), zu
    /// der er gehört. `None` ohne Cache.
    pub fn cached_series(&self, key: &SeriesKey) -> Option<(CachedSeries, u64)> {
        match self.cached(key) {
            (Some(series), epoch) => Some((series, epoch)),
            (None, _) => None,
        }
    }

    /// Stand der Reihe aus dem Cache samt Epoche und Schreib-Revision.
    pub fn cached_series_versioned(&self, key: &SeriesKey) -> Option<(CachedSeries, u64, u64)> {
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (series, epoch) = self.cached_locked(key);
        let rev = self.inner().revision(key);
        series.map(|s| (s, epoch, rev))
    }

    /// Letzte Kerze, `saved_at`, Epoche und Schreib-Revision einer Reihe aus
    /// dem Cache, ohne im Speicher den ganzen Kerzenvektor zu klonen.
    pub fn series_tail(&self, key: &SeriesKey) -> Option<(Bar, Option<i64>, u64, u64)> {
        let cache = self.cache.as_ref()?;
        {
            let inner = self.inner();
            let epoch = inner.epoch(key);
            let rev = inner.revision(key);
            let writer = inner.writer(key);
            if let Some((last, fetched_at)) = inner
                .feeds
                .iter()
                .filter(|f| f.key() == *key && Some(f.id()) == writer)
                .find_map(|f| f.tail())
            {
                return Some((last, Some(fetched_at), epoch, rev));
            }
            if let Some(e) = inner.series.iter().find(|e| e.0 == *key) {
                return e
                    .1
                    .bars()
                    .last()
                    .copied()
                    .map(|b| (b, e.1.saved_at(), epoch, rev));
            }
            if inner.unread.contains(key) {
                return None;
            }
        }
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (epoch, rev, unread, mem) = {
            let inner = self.inner();
            let epoch = inner.epoch(key);
            let rev = inner.revision(key);
            let mem = inner
                .series
                .iter()
                .find(|e| e.0 == *key)
                .map(|e| (e.1.bars().last().copied(), e.1.saved_at()));
            (epoch, rev, inner.unread.contains(key), mem)
        };
        if let Some((last, saved_at)) = mem {
            return last.map(|b| (b, saved_at, epoch, rev));
        }
        if unread {
            return None;
        }
        let loaded = cache.load_series(key)?;
        let tail = loaded.bars().last().copied();
        let saved_at = loaded.saved_at();
        self.keep_series(key, loaded);
        tail.map(|b| (b, saved_at, epoch, rev))
    }

    /// Wie [`Self::cached_series`], die Epoche auch ohne Stand.
    fn cached(&self, key: &SeriesKey) -> (Option<CachedSeries>, u64) {
        if self.cache.is_none() {
            return (None, self.epoch(key));
        }
        if let Some(found) = self.in_memory(key) {
            return found;
        }
        // Von der Platte unter `series_io`: Dazwischen verwirft niemand die
        // Reihe und speichert niemand einen neueren Stand, den der alte von
        // der Platte im Speicher überschriebe (Gemini Leistung R2).
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.cached_locked(key)
    }

    fn cached_locked(&self, key: &SeriesKey) -> (Option<CachedSeries>, u64) {
        let Some(cache) = self.cache.as_ref() else {
            return (None, self.epoch(key));
        };
        if let Some(found) = self.in_memory(key) {
            return found;
        }
        let (epoch, unread) = {
            let inner = self.inner();
            (inner.epoch(key), inner.unread.contains(key))
        };
        if unread {
            return (None, epoch);
        }
        let loaded = cache.load_series(key);
        if let Some(series) = &loaded {
            self.keep_series(key, series.clone());
        }
        (loaded, epoch)
    }

    /// Stand aus dem schreibenden Stream oder dem Speicher, mit der Epoche
    /// in einem Zug gelesen.
    fn in_memory(&self, key: &SeriesKey) -> Option<(Option<CachedSeries>, u64)> {
        let mut inner = self.inner();
        let epoch = inner.epoch(key);
        let writer = inner.writer(key);
        let live = inner
            .feeds
            .iter()
            .filter(|f| f.key() == *key && Some(f.id()) == writer)
            .find_map(|f| f.current());
        if live.is_some() {
            return Some((live, epoch));
        }
        let e = inner.series.iter_mut().find(|e| e.0 == *key)?;
        e.2 = Instant::now();
        Some((Some(e.1.clone()), epoch))
    }

    /// Im Speicher halten, die am längsten ungenutzten fallen weg.
    fn keep_series(&self, key: &SeriesKey, series: CachedSeries) {
        let mut inner = self.inner();
        inner.series.retain(|e| e.0 != *key);
        inner.series.push((*key, series, Instant::now()));
        while inner.series.len() > RAM_SERIES {
            let oldest = inner
                .series
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.2)
                .map(|(i, _)| i);
            if let Some(i) = oldest {
                inner.series.remove(i);
            }
        }
    }

    /// Neuer Stand einer Reihe: Speicher und Platte. `false`, wenn die
    /// Platte ihn nicht nahm.
    pub fn store_series(&self, key: &SeriesKey, series: CachedSeries) -> bool {
        let Some(cache) = self.cache.as_ref() else {
            return true;
        };
        let saved = cache.save_series(key, &series);
        self.keep_series(key, series);
        let mut inner = self.inner();
        inner.bump_revision(key);
        if saved {
            inner.unread.retain(|k| k != key);
        }
        saved
    }

    /// Vorladen ([`crate::prefetch`]): `true`, wenn die Reihe einen Stand
    /// im Cache hat (schreibender Stream, Speicher oder Platte). Ohne Cache
    /// immer `true`: Es gibt nichts vorzuladen.
    pub fn has_series(&self, key: &SeriesKey) -> bool {
        self.cache.is_none() || self.cached(key).0.is_some()
    }

    /// `true`, wenn ein Stream die Reihe zeigt oder lädt; er schreibt sie
    /// dann selbst ([`Self::adopt_series`]).
    pub fn streaming(&self, key: &SeriesKey) -> bool {
        self.inner().feeds.iter().any(|f| f.key() == *key)
    }

    /// Vorladen: übernimmt `series` als Stand der Reihe, wenn sie dann noch
    /// keinen hat, kein Stream sie lädt und ihre Epoche noch `seen` ist
    /// (gelesen vor der Abfrage). Sonst bleibt der vorhandene Stand, und
    /// das Ergebnis `false`. Unter `series_io` wie jedes Speichern: Kein
    /// Verwerfen und kein Stream-Speichern läuft dazwischen.
    pub fn adopt_series(&self, key: &SeriesKey, series: CachedSeries, seen: u64) -> bool {
        let Some(cache) = self.cache.as_ref() else {
            return false;
        };
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let unread = {
            let inner = self.inner();
            if inner.epoch(key) != seen
                || inner.feeds.iter().any(|f| f.key() == *key)
                || inner.series.iter().any(|e| e.0 == *key)
            {
                return false;
            }
            inner.unread.contains(key)
        };
        // Ein verworfener Stand auf der Platte zählt nicht.
        if !unread && cache.load_series(key).is_some() {
            return false;
        }
        self.store_series(key, series)
    }

    /// Verwirft einen nachweislich geänderten Cache aus dem Hintergrund
    /// (`Mismatch::Changed`), solange kein Stream die Reihe lädt und weder
    /// Epoche noch Revision sich seit dem Lesen geändert haben. Gibt bei
    /// Erfolg die neue `(Epoche, Revision)` zurück; so bleibt kein
    /// nachweislich falscher Cache erhalten, auch wenn ein anschließendes
    /// volles Nachladen scheitert.
    pub fn invalidate_series(
        &self,
        key: &SeriesKey,
        seen_epoch: u64,
        seen_rev: u64,
    ) -> Option<(u64, u64)> {
        let cache = self.cache.as_ref()?;
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (epoch, rev) = {
            let mut inner = self.inner();
            if inner.epoch(key) != seen_epoch
                || inner.revision(key) != seen_rev
                || inner.feeds.iter().any(|f| f.key() == *key)
            {
                return None;
            }
            let epoch = seen_epoch + 1;
            inner.epochs.retain(|e| e.0 != *key);
            inner.epochs.push((*key, epoch));
            let rev = inner.bump_revision(key);
            inner.writers.retain(|w| w.0 != *key);
            inner.series.retain(|e| e.0 != *key);
            if !inner.unread.contains(key) {
                inner.unread.push(*key);
            }
            (epoch, rev)
        };
        cache.remove_series(key);
        Some((epoch, rev))
    }

    /// Aktualisiert eine zwischengespeicherte Reihe aus dem Hintergrund (z. B.
    /// Wochenend-Anker-Auffrischung im Vorlader), solange kein Stream sie lädt
    /// und weder Epoche noch Schreib-Revision (inkl. Backfill durch
    /// [`Self::extend_older`]) sich seit dem Lesen geändert haben. Bei
    /// `invalidated` (Überlapp abgewichen) wird die Epoche hochgezählt und
    /// der alte Stand verworfen.
    pub fn refresh_series(
        &self,
        key: &SeriesKey,
        series: CachedSeries,
        seen_epoch: u64,
        seen_rev: u64,
        invalidated: bool,
    ) -> bool {
        let Some(cache) = self.cache.as_ref() else {
            return false;
        };
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        {
            let mut inner = self.inner();
            if inner.epoch(key) != seen_epoch
                || inner.revision(key) != seen_rev
                || inner.feeds.iter().any(|f| f.key() == *key)
            {
                return false;
            }
            if invalidated {
                let epoch = seen_epoch + 1;
                inner.epochs.retain(|e| e.0 != *key);
                inner.epochs.push((*key, epoch));
                inner.bump_revision(key);
                inner.writers.retain(|w| w.0 != *key);
                inner.series.retain(|e| e.0 != *key);
                if !inner.unread.contains(key) {
                    inner.unread.push(*key);
                }
            }
        }
        if invalidated {
            cache.remove_series(key);
        }
        self.store_series(key, series)
    }

    /// Ältere Kerzen bis `before` ([`crate::backfill`]) in den Cache der
    /// Reihe: in jeden Stream der Reihe mit Snapshot (der schreibende
    /// speichert sie mit), sonst in den gespeicherten Stand. Nur in der
    /// Epoche `epoch`, aus der die Anfrage kam, und nur in einen Stand, der
    /// nicht nach `before` beginnt; sonst bliebe eine Lücke (Gemini
    /// Schneller R1). Unter `series_io` wie jedes Speichern. Zahl der neuen
    /// Kerzen im Cache.
    pub fn extend_older(&self, key: &SeriesKey, epoch: u64, before: i64, bars: &[Bar]) -> usize {
        let Some(cache) = self.cache.as_ref() else {
            return 0;
        };
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (feeds, writer, stored, unread) = {
            let inner = self.inner();
            if inner.epoch(key) != epoch {
                return 0;
            }
            let feeds: Vec<Arc<Feed>> = inner
                .feeds
                .iter()
                .filter(|f| f.key() == *key)
                .cloned()
                .collect();
            let stored = inner
                .series
                .iter()
                .find(|e| e.0 == *key)
                .map(|e| e.1.clone());
            (feeds, inner.writer(key), stored, inner.unread.contains(key))
        };
        let mut added = 0;
        for f in &feeds {
            let n = f.prepend(before, bars);
            if Some(f.id()) == writer {
                added = n;
            }
        }
        if writer.is_some_and(|w| feeds.iter().any(|f| f.id() == w)) {
            return added;
        }
        let stored = stored.or_else(|| (!unread).then(|| cache.load_series(key)).flatten());
        let Some(mut series) =
            stored.filter(|s| s.bars().first().is_some_and(|b| b.time <= before))
        else {
            return 0;
        };
        let n = series.prepend(bars);
        if n > 0 {
            self.store_series(key, series);
        }
        n
    }

    /// Wie [`Self::store_series`], aber nur vom Stream `feed`, wenn er die
    /// Reihe schreiben darf. `true`, wenn nichts mehr zu tun ist.
    #[cfg(test)]
    fn store_from(&self, feed: u64, key: &SeriesKey, series: CachedSeries) -> bool {
        let io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.store_locked(&io, feed, key, series)
    }

    /// [`Self::store_from`] unter der schon gehaltenen Sperre `series_io`.
    fn store_locked(
        &self,
        _io: &MutexGuard<'_, ()>,
        feed: u64,
        key: &SeriesKey,
        series: CachedSeries,
    ) -> bool {
        // Ohne Schreibrecht gilt nichts als gespeichert: Der Stream kann es
        // gleich nach dem Snapshot bekommen (Codex Leistung R3).
        if self.inner().writer(key) != Some(feed) {
            return false;
        }
        self.store_series(key, series)
    }

    /// Speichert den Stand von `feed`, falls er neu ist und der Stream die
    /// Reihe schreiben darf. Entnehmen und Schreiben unter einer Sperre:
    /// Kein älterer Stand überholt einen neueren, und [`Self::flush`]
    /// wartet, bis ein laufendes Speichern fertig ist (Gemini Leistung R2).
    pub(crate) fn save_feed(&self, feed: &Feed) {
        if self.cache.is_none() {
            return;
        }
        let io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Ohne Schreibrecht nichts kopieren (Gemini Leistung R3).
        if self.inner().writer(&feed.key()) != Some(feed.id()) {
            return;
        }
        let Some((series, revision)) = feed.unsaved() else {
            return;
        };
        if self.store_locked(&io, feed.id(), &feed.key(), series) {
            feed.mark_saved(revision);
        }
    }

    /// Epoche der Reihe: zählt jeden verworfenen Cache ([`Self::invalidate`]).
    pub fn epoch(&self, key: &SeriesKey) -> u64 {
        self.inner().epoch(key)
    }

    /// Monotone Schreib-Revision der Reihe (steigt bei jedem Speichern, Backfill
    /// und Verwerfen).
    pub fn series_revision(&self, key: &SeriesKey) -> u64 {
        self.inner().revision(key)
    }

    /// Der Stream `feed` hat die Reihe in der Epoche `epoch` geladen: Er
    /// schreibt ab jetzt ihren Cache, wenn das die laufende ist; ein Stream
    /// einer älteren schreibt nie mehr (Codex Leistung R2).
    pub(crate) fn loaded(&self, feed: u64, key: &SeriesKey, epoch: u64) {
        let mut inner = self.inner();
        if inner.epoch(key) != epoch {
            return;
        }
        inner.writers.retain(|w| w.0 != *key);
        inner.writers.push((*key, feed));
    }

    /// Der Stream `by` fand die Reihe der Epoche `seen` geändert
    /// (Überlapp): Cache löschen, Epoche hochzählen und die neue
    /// zurückgeben. Andere Streams der Reihe nehmen niemanden mehr auf; ihre
    /// Charts behalten sie bis zum nächsten Neustart. Ist die Reihe seit
    /// `seen` schon verworfen worden, galt der Vergleich einem alten Stand:
    /// nichts tun, die laufende Epoche zurückgeben (Codex Leistung R3).
    pub(crate) fn invalidate(&self, by: u64, key: &SeriesKey, seen: u64) -> u64 {
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let epoch = {
            let mut inner = self.inner();
            let current = inner.epoch(key);
            if current != seen {
                return current;
            }
            let epoch = current + 1;
            inner.epochs.retain(|e| e.0 != *key);
            inner.epochs.push((*key, epoch));
            inner.bump_revision(key);
            inner.writers.retain(|w| w.0 != *key);
            inner.series.retain(|e| e.0 != *key);
            if !inner.unread.contains(key) {
                inner.unread.push(*key);
            }
            for f in inner
                .feeds
                .iter()
                .filter(|f| f.key() == *key && f.id() != by)
            {
                f.close();
            }
            epoch
        };
        if let Some(cache) = self.cache.as_ref() {
            cache.remove_series(key);
        }
        epoch
    }

    /// Speichert jede geänderte laufende Reihe, etwa vor dem Programmende;
    /// die Threads der Streams wartet das Programm nicht ab. Ein Stream
    /// meldet sich erst nach seinem letzten Speichern ab (Codex Leistung R2).
    pub fn flush(&self) {
        if self.cache.is_none() {
            return;
        }
        let feeds = self.inner().feeds.clone();
        for f in feeds {
            self.save_feed(&f);
        }
    }

    /// Ein Stream ist zu Ende.
    pub(crate) fn feed_ended(&self, feed: &Arc<Feed>) {
        self.inner().feeds.retain(|f| !Arc::ptr_eq(f, feed));
    }

    /// Abonniert die Reihe von `instrument` in `bar_size` auf der
    /// Verbindung `link`: am laufenden Stream, sonst an einem neuen, den
    /// eine eigene Session an `session` abfragt. Der neue fragt nur die
    /// Lücke seit dem Cache ab ([`kw_core::cache::plan`]).
    pub fn tap(
        self: &Arc<Self>,
        link: u64,
        session: &Session,
        instrument: &Instrument,
        bar_size: BarSize,
    ) -> Result<Tap, IbError> {
        self.tap_for(link, session, instrument, bar_size, false)
    }

    /// Wie [`Self::tap`], aber mit wahlweiser Vor-/Nachbörse (`extended_hours`)
    /// für Intraday-Aktien.
    pub fn tap_for(
        self: &Arc<Self>,
        link: u64,
        session: &Session,
        instrument: &Instrument,
        bar_size: BarSize,
        extended_hours: bool,
    ) -> Result<Tap, IbError> {
        let key = Hub::series_key_for(instrument, bar_size, extended_hours);
        // Beendete Streams bleiben in der Liste, bis sie sich nach ihrem
        // letzten Speichern abmelden ([`Self::flush`]).
        let join = |inner: &mut Inner| {
            inner
                .feeds
                .iter()
                .filter(|f| f.link() == link && f.key() == key)
                .find_map(|f| f.subscribe())
        };
        if let Some(tap) = join(&mut self.inner()) {
            log::info!("Reihe {key}: am laufenden Stream");
            return Ok(tap);
        }
        let (mut base, mut epoch) = self.cached(&key);
        let own = session.attach()?;
        let new = Arc::new(Feed::new(key, link));
        let Some(tap) = new.subscribe() else {
            return Err(IbError::Data("neuer Stream nimmt nichts an".into()));
        };
        {
            let mut inner = self.inner();
            // Ein anderer Chart war schneller.
            if let Some(other) = join(&mut inner) {
                return Ok(other);
            }
            // Inzwischen verworfen: ohne den alten Stand und in der neuen
            // Epoche starten (Codex Leistung R3).
            let now = inner.epoch(&key);
            if now != epoch {
                base = None;
                epoch = now;
            }
            inner.feeds.push(new.clone());
        }
        let started = feed::spawn(feed::Start {
            hub: self.clone(),
            feed: new.clone(),
            session: own,
            instrument: instrument.clone(),
            base,
            epoch,
        });
        if let Err(e) = started {
            // Wer inzwischen beitrat, erfährt das Ende (Gemini Leistung R1).
            new.end();
            self.feed_ended(&new);
            return Err(IbError::Api(format!("Stream ohne eigenen Thread: {e}")));
        }
        Ok(tap)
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

    fn vix(last_trade_date: Option<jiff::civil::Date>) -> Instrument {
        Instrument {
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
            last_trade_date,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn spy() -> Instrument {
        Instrument {
            con_id: 2,
            kind: kw_core::InstrumentKind::Stock,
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
        }
    }

    fn after(t: Timestamp, d: Duration) -> Timestamp {
        t.checked_add(SignedDuration::try_from(d).unwrap()).unwrap()
    }

    #[test]
    fn a_resolved_instrument_serves_other_charts_for_a_while() {
        let hub = hub(1);
        let vx = InstrumentSpec::parse("VX", None);
        let spy_spec = InstrumentSpec::parse("SPY", None);
        let t0: Timestamp = "2026-12-01T15:00:00Z".parse().unwrap();
        hub.remember_at(&vx, None, &vix(None), t0);
        assert_eq!(hub.instrument_at(&vx, None, t0), Some(vix(None)));
        assert_eq!(hub.instrument_at(&vx, Some("2027-01"), t0), None);
        assert_eq!(hub.instrument_at(&spy_spec, None, t0), None);
        let later = after(t0, INSTRUMENT_TTL);
        assert_eq!(hub.instrument_at(&vx, None, later), None, "abgelaufen");
        assert!(hub.inner().instruments.is_empty());
        // Futures höchstens bis zum Handelsende (Codex Mehrere Charts R1).
        let expiring = vix(Some(jiff::civil::date(2026, 12, 16)));
        let before: Timestamp = "2026-12-16T13:59:00Z".parse().unwrap();
        let end: Timestamp = "2026-12-16T14:00:00Z".parse().unwrap();
        hub.remember_at(&vx, None, &expiring, after(before, Duration::ZERO));
        assert!(hub.instrument_at(&vx, None, before).is_some());
        assert_eq!(hub.instrument_at(&vx, None, end), None);
        // Ohne Cache auch Aktien nur zehn Minuten.
        hub.remember_at(&spy_spec, None, &spy(), t0);
        assert_eq!(
            hub.instrument_at(&spy_spec, None, after(t0, INSTRUMENT_TTL)),
            None
        );
    }

    #[test]
    fn with_a_cache_instruments_last_longer_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let vx = InstrumentSpec::parse("VX", None);
        let spy_spec = InstrumentSpec::parse("SPY", None);
        let t0: Timestamp = "2026-12-01T15:00:00Z".parse().unwrap();
        let expiring = vix(Some(jiff::civil::date(2026, 12, 16)));
        {
            let hub = hub(1).with_cache(dir.path().to_path_buf());
            hub.remember_at(&spy_spec, None, &spy(), t0);
            hub.remember_at(&vx, None, &expiring, t0);
        }
        // Ein neues Programm liest die Platte.
        let hub = hub(1).with_cache(dir.path().to_path_buf());
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(
            hub.instrument_at(&spy_spec, None, after(t0, 6 * day)),
            Some(spy())
        );
        // Futures bis zum Handelsende, länger als zehn Minuten.
        let before: Timestamp = "2026-12-16T13:59:00Z".parse().unwrap();
        let end: Timestamp = "2026-12-16T14:00:00Z".parse().unwrap();
        assert_eq!(hub.instrument_at(&vx, None, before), Some(expiring));
        assert_eq!(hub.instrument_at(&vx, None, end), None);
        assert_eq!(
            hub.instrument_at(&spy_spec, None, after(t0, STOCK_TTL)),
            None,
            "nach sieben Tagen neu suchen"
        );
        // Vergessen nur mit passender conId, dann auch auf der Platte.
        let hub = hub_with(dir.path());
        hub.forget(&spy_spec, None, spy().con_id + 1);
        assert!(
            hub_with(dir.path())
                .instrument_at(&spy_spec, None, t0)
                .is_some()
        );
        hub.forget(&spy_spec, None, spy().con_id);
        assert_eq!(hub.instrument_at(&spy_spec, None, t0), None);
        assert_eq!(
            hub_with(dir.path()).instrument_at(&spy_spec, None, t0),
            None
        );
        // `--record` hat keinen Cache.
        let record = self::hub(1)
            .exclusive()
            .with_cache(dir.path().to_path_buf());
        assert!(!record.has_cache());
        assert_eq!(record.instrument_at(&vx, None, t0), None);
    }

    #[test]
    fn a_contract_by_con_id_lasts_like_the_kind_it_resolves_to() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(1).with_cache(dir.path().to_path_buf());
        let t0: Timestamp = "2026-12-01T15:00:00Z".parse().unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        // Aktie über die conId: sieben Tage wie über das Symbol, aber unter
        // eigenem Schlüssel.
        let stock = InstrumentSpec::Contract(spy().con_id);
        hub.remember_at(&stock, None, &spy(), t0);
        assert_eq!(
            hub.instrument_at(&stock, None, after(t0, 6 * day)),
            Some(spy())
        );
        assert_eq!(
            hub.instrument_at(&InstrumentSpec::parse("SPY", None), None, t0),
            None
        );
        assert_eq!(hub.instrument_at(&stock, None, after(t0, STOCK_TTL)), None);
        // Future über die conId: bis zum Handelsende, 08:00 Chicago.
        let future = InstrumentSpec::Contract(1);
        hub.remember_at(
            &future,
            None,
            &vix(Some(jiff::civil::date(2026, 12, 16))),
            t0,
        );
        let before: Timestamp = "2026-12-16T13:59:00Z".parse().unwrap();
        let end: Timestamp = "2026-12-16T14:00:00Z".parse().unwrap();
        assert!(hub.instrument_at(&future, None, before).is_some());
        assert_eq!(hub.instrument_at(&future, None, end), None);
        // Auch nach einem Neustart von der Platte.
        assert!(
            hub_with(dir.path())
                .instrument_at(&future, None, before)
                .is_some()
        );
    }

    fn hub_with(dir: &std::path::Path) -> Hub {
        hub(1).with_cache(dir.to_path_buf())
    }

    #[test]
    fn series_are_kept_in_memory_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let key = |con_id| SeriesKey {
            con_id,
            bar_size: BarSize::M1,
            use_rth: false,
        };
        let series = CachedSeries::new(
            BarSize::M1,
            vec![kw_core::Bar {
                time: 1_800_000_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 0.0,
            }],
            1_800_000_000,
        )
        .unwrap();
        let none = hub(1);
        none.store_series(&key(1), series.clone());
        assert_eq!(none.cached_series(&key(1)), None, "ohne Cache nichts");
        let hub = hub_with(dir.path());
        assert_eq!(hub.cached_series(&key(1)), None);
        for id in 0..(RAM_SERIES as i64 + 3) {
            hub.store_series(&key(id), series.clone());
        }
        assert_eq!(hub.inner().series.len(), RAM_SERIES);
        assert!(!hub.inner().series.iter().any(|e| e.0 == key(0)));
        // Aus dem Speicher gefallen, aber auf der Platte.
        assert_eq!(hub.cached_series(&key(0)), Some((series.clone(), 0)));
        assert_eq!(
            hub_with(dir.path()).cached_series(&key(5)),
            Some((series.clone(), 0))
        );
        assert_eq!(hub.invalidate(1, &key(5), 0), 1);
        assert_eq!(hub.cached_series(&key(5)), None);
        assert_eq!(hub_with(dir.path()).cached_series(&key(5)), None);
        // Codex Leistung R3: Scheitert das Löschen, liest der Hub die Datei
        // trotzdem nicht mehr, bis ein neuer Stand gespeichert ist.
        hub.store_series(&key(6), series.clone());
        let path = dir
            .path()
            .join(crate::cache::SERIES_DIR)
            .join("6-1m-voll.json");
        assert!(path.exists(), "{path:?}");
        assert_eq!(hub.invalidate(1, &key(6), 0), 1);
        std::fs::write(&path, series.to_json("6-1m-voll")).unwrap();
        assert_eq!(hub.cached_series(&key(6)), None, "Datei gilt nicht mehr");
        hub.store_series(&key(6), series.clone());
        assert_eq!(hub.cached_series(&key(6)), Some((series, 1)));
    }

    #[test]
    fn prefetched_series_fill_only_an_empty_slot_of_the_current_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let key = |con_id| SeriesKey {
            con_id,
            bar_size: BarSize::H1,
            use_rth: true,
        };
        let series = CachedSeries::new(
            BarSize::H1,
            vec![kw_core::Bar {
                time: 1_800_000_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 0.0,
            }],
            1_800_000_000,
        )
        .unwrap();
        // Ohne Cache gibt es nichts vorzuladen.
        let none = hub(1);
        assert!(none.has_series(&key(1)));
        assert!(!none.adopt_series(&key(1), series.clone(), 0));
        let hub = hub_with(dir.path());
        assert!(!hub.has_series(&key(1)));
        assert!(hub.adopt_series(&key(1), series.clone(), 0));
        assert!(hub.has_series(&key(1)));
        assert_eq!(hub.cached_series(&key(1)), Some((series.clone(), 0)));
        // Ein vorhandener Stand bleibt, auch wenn er nur auf der Platte liegt.
        assert!(!hub.adopt_series(&key(1), series.clone(), 0));
        let fresh = hub_with(dir.path());
        assert!(!fresh.adopt_series(&key(1), series.clone(), 0));
        // Verworfen, während die Abfrage lief: Das Ergebnis gilt nicht.
        assert_eq!(hub.invalidate(1, &key(1), 0), 1);
        assert!(!hub.has_series(&key(1)));
        assert!(!hub.adopt_series(&key(1), series.clone(), 0));
        assert!(hub.adopt_series(&key(1), series.clone(), 1));
        assert_eq!(hub.cached_series(&key(1)), Some((series.clone(), 1)));
        // Lädt ein Stream die Reihe, schreibt er sie selbst; bis zu seinem
        // Snapshot hat sie keinen Stand (Gemini Schneller R1).
        hub.inner()
            .feeds
            .push(Arc::new(crate::feed::Feed::new(key(2), 1)));
        assert!(hub.streaming(&key(2)));
        assert!(!hub.has_series(&key(2)));
        assert!(!hub.adopt_series(&key(2), series, 0));
        assert_eq!(hub.cached_series(&key(2)), None);
    }

    #[test]
    fn older_bars_extend_the_stored_series_or_the_writing_feed() {
        let dir = tempfile::tempdir().unwrap();
        let key = SeriesKey {
            con_id: 1,
            bar_size: BarSize::H1,
            use_rth: true,
        };
        let bar = |time: i64| kw_core::Bar {
            time,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        };
        let h = 3_600;
        let t0 = 1_800_000_000 - 1_800_000_000 % h;
        let series = CachedSeries::new(BarSize::H1, vec![bar(t0)], t0).unwrap();
        let older = [bar(t0 - 2 * h), bar(t0 - h), bar(t0)];
        // Ohne Cache und ohne Stand nichts.
        assert_eq!(hub(1).extend_older(&key, 0, t0, &older), 0);
        let hub = hub_with(dir.path());
        assert_eq!(hub.extend_older(&key, 0, t0, &older), 0);
        // Gespeicherter Stand, auch nur auf der Platte.
        hub.store_series(&key, series.clone());
        let fresh = hub_with(dir.path());
        // Beginnt der Stand nach dem Ende der Abfrage, bliebe eine Lücke.
        let early = [bar(t0 - 4 * h), bar(t0 - 3 * h)];
        assert_eq!(fresh.extend_older(&key, 0, t0 - 2 * h, &early), 0);
        // Aus einer anderen Epoche nichts.
        assert_eq!(fresh.extend_older(&key, 1, t0, &older), 0);
        assert_eq!(fresh.extend_older(&key, 0, t0, &older), 2);
        let (stored, _) = hub_with(dir.path()).cached_series(&key).unwrap();
        assert_eq!(stored.bars().len(), 3);
        assert_eq!(fresh.extend_older(&key, 0, t0, &older), 0);
        // Ein schreibender Stream nimmt sie selbst und speichert sie mit.
        let feed = Arc::new(crate::feed::Feed::new(key, 1));
        let mut live = kw_core::LiveSeries::new(BarSize::H1);
        live.snapshot(
            1,
            kw_core::Span {
                from: t0,
                to: t0 + h,
            },
            vec![bar(t0)],
        )
        .unwrap();
        feed.ready(
            live,
            kw_core::Span {
                from: t0,
                to: t0 + h,
            },
            0,
            0,
            t0,
        );
        let dir2 = tempfile::tempdir().unwrap();
        let other = hub_with(dir2.path());
        other.inner().feeds.push(feed.clone());
        other.loaded(feed.id(), &key, 0);
        assert_eq!(other.extend_older(&key, 0, t0 - h, &older[..2]), 0, "Lücke");
        assert_eq!(other.extend_older(&key, 0, t0, &older), 2);
        assert_eq!(feed.current().unwrap().bars().len(), 3);
        assert!(feed.unsaved().is_some());
    }

    #[test]
    fn only_the_latest_loaded_feed_of_the_current_epoch_writes() {
        // Codex Leistung R1, R2: Ein älterer Stream, der noch ein Fenster
        // bedient, überschreibt den berichtigten Cache nicht, auch wenn er
        // nach der Berichtigung als letzter lädt.
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let key = SeriesKey {
            con_id: 7,
            bar_size: BarSize::M5,
            use_rth: true,
        };
        let series = |close: f64| {
            CachedSeries::new(
                BarSize::M5,
                vec![kw_core::Bar {
                    time: 1_800_000_000,
                    open: 1.0,
                    high: 2.0,
                    low: 0.5,
                    close,
                    volume: 0.0,
                }],
                0,
            )
            .unwrap()
        };
        assert!(!hub.store_from(1, &key, series(1.5)));
        assert_eq!(hub.cached_series(&key), None, "ohne Schreibrecht nichts");
        hub.loaded(1, &key, 0);
        hub.store_from(1, &key, series(1.5));
        assert_eq!(hub.cached_series(&key), Some((series(1.5), 0)));
        // Split: Stream 2 verwirft die Reihe und lädt sie in Epoche 1.
        assert_eq!(hub.invalidate(2, &key, 0), 1);
        assert_eq!(hub.epoch(&key), 1);
        // Codex Leistung R3: Stream 4 verglich noch mit Epoche 0 und fand
        // die Abweichung auch; die Reihe ist schon verworfen.
        assert_eq!(hub.invalidate(4, &key, 0), 1);
        hub.store_from(1, &key, series(1.6));
        assert_eq!(hub.cached_series(&key), None);
        assert!(
            !hub.store_from(2, &key, series(0.75)),
            "noch ohne Schreibrecht"
        );
        hub.loaded(2, &key, 1);
        assert!(hub.store_from(2, &key, series(0.75)));
        // Stream 3 begann vor dem Split (Epoche 0) und lädt als letzter: Er
        // wird nicht Schreiber.
        hub.loaded(3, &key, 0);
        hub.store_from(3, &key, series(1.8));
        hub.store_from(1, &key, series(1.7));
        assert_eq!(hub.cached_series(&key), Some((series(0.75), 1)));
        assert_eq!(
            hub_with(dir.path()).cached_series(&key),
            Some((series(0.75), 0)),
            "ein neuer Lauf zählt von vorn; die Platte hat nur den berichtigten Stand"
        );
    }

    #[test]
    fn flush_saves_running_feeds_and_counts_only_what_reached_the_disk() {
        // Codex Leistung R2: Ein Stand gilt erst als gespeichert, wenn die
        // Platte ihn nahm; sonst versucht es das nächste Speichern wieder.
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let key = SeriesKey {
            con_id: 9,
            bar_size: BarSize::M1,
            use_rth: false,
        };
        let feed = Arc::new(Feed::new(key, 1));
        hub.inner().feeds.push(feed.clone());
        let mut series = kw_core::LiveSeries::new(BarSize::M1);
        let span = kw_core::Span {
            from: 1_800_000_000,
            to: 1_800_000_090,
        };
        let bars = vec![
            kw_core::Bar {
                time: 1_800_000_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 0.0,
            },
            kw_core::Bar {
                time: 1_800_000_060,
                open: 1.5,
                high: 2.0,
                low: 0.5,
                close: 1.0,
                volume: 0.0,
            },
        ];
        series.snapshot(1, span, bars).unwrap();
        feed.ready(series, span, 0, 0, 1_800_000_060);
        // Codex Leistung R3: Vor dem Schreibrecht gilt nichts als gespeichert.
        hub.flush();
        assert!(feed.unsaved().is_some());
        hub.loaded(feed.id(), &key, 0);
        // Der Ordner der Reihen ist eine Datei: Schreiben scheitert.
        std::fs::write(dir.path().join(crate::cache::SERIES_DIR), b"x").unwrap();
        hub.flush();
        assert!(
            feed.unsaved().is_some(),
            "nicht auf der Platte, nicht gesichert"
        );
        std::fs::remove_file(dir.path().join(crate::cache::SERIES_DIR)).unwrap();
        hub.flush();
        assert!(feed.unsaved().is_none());
        assert_eq!(
            hub_with(dir.path())
                .cached_series(&key)
                .map(|c| c.0.bars().len()),
            Some(2)
        );
    }

    #[test]
    fn instruments_on_disk_are_checked_merged_and_loaded_once_for_all() {
        let dir = tempfile::tempdir().unwrap();
        let spy_spec = InstrumentSpec::parse("SPY", None);
        let qqq_spec = InstrumentSpec::parse("QQQ", None);
        let t0 = Timestamp::now();
        // Ein anderes Programm hat QQQ abgelegt, dieses SPY.
        let other = hub_with(dir.path());
        let a = hub_with(dir.path());
        a.instrument_at(&spy_spec, None, t0);
        let qqq = Instrument {
            con_id: 3,
            symbol: "QQQ".into(),
            local_symbol: "QQQ".into(),
            ..spy()
        };
        other.remember_at(&qqq_spec, None, &qqq, t0);
        a.remember_at(&spy_spec, None, &spy(), t0);
        let fresh = hub_with(dir.path());
        assert_eq!(fresh.instrument_at(&qqq_spec, None, t0), Some(qqq.clone()));
        assert_eq!(fresh.instrument_at(&spy_spec, None, t0), Some(spy()));
        // Eine conId 0 auf der Platte gilt nicht.
        let path = dir.path().join(crate::cache::INSTRUMENTS_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("\"con_id\": 2", "\"con_id\": 0")).unwrap();
        assert_eq!(hub_with(dir.path()).instrument(&spy_spec, None), None);
        // Mehrere Charts zugleich beim Start sehen alle die Datei.
        std::fs::write(&path, &text).unwrap();
        let hub = Arc::new(hub_with(dir.path()));
        let seen: Vec<_> = (0..8)
            .map(|_| {
                let hub = hub.clone();
                let spec = spy_spec.clone();
                std::thread::spawn(move || hub.instrument(&spec, None))
            })
            .collect();
        for t in seen {
            assert_eq!(t.join().unwrap(), Some(spy()));
        }
        // Codex Leistung R3: Ein vergessener Kontrakt kommt nicht von der
        // Platte zurück, auch wenn das Schreiben nach dem Vergessen
        // scheiterte und später ein anderer gespeichert wird.
        hub.forget(&spy_spec, None, spy().con_id);
        std::fs::write(&path, &text).unwrap();
        hub.remember(&qqq_spec, None, &qqq);
        assert_eq!(hub.instrument(&spy_spec, None), None);
        assert_eq!(hub_with(dir.path()).instrument(&spy_spec, None), None);
        assert_eq!(hub_with(dir.path()).instrument(&qqq_spec, None), Some(qqq));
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
        assert!(inner.seen.seed().is_empty());
        inner.seen.note(Notice::new(
            2103,
            "Market data farm connection is broken:usfarm",
        ));
        inner.seen.note(Notice::new(
            2105,
            "HMDS data farm connection is broken:ushmds",
        ));
        inner.seen.note(Notice::new(
            1100,
            "Connectivity between IB and TWS has been lost.",
        ));
        let codes = |inner: &Inner| -> Vec<(i32, String)> {
            inner
                .seen
                .seed()
                .into_iter()
                .map(|n| (n.code, n.farm))
                .collect()
        };
        // Die Art der Farm bleibt: Kurse zählen nur 2103 (Codex Optionen R2).
        assert_eq!(
            codes(&inner),
            [
                (1100, String::new()),
                (2103, "usfarm".into()),
                (2105, "ushmds".into())
            ]
        );
        inner
            .seen
            .note(Notice::new(1102, "restored - data maintained"));
        inner.seen.note(Notice::new(
            2104,
            "Market data farm connection is OK:usfarm",
        ));
        assert_eq!(codes(&inner), [(2105, "ushmds".into())]);
        // „inaktiv, bei Bedarf verfügbar“ gilt als zurück.
        inner.seen.note(Notice::new(
            2107,
            "HMDS data farm connection is inactive but should be available upon demand.ushmds",
        ));
        assert!(inner.seen.seed().is_empty());
        inner.seen.note(Notice::new(
            2103,
            "Market data farm connection is broken:eufarm",
        ));
        inner.seen.lost = true;
        inner.down(Instant::now());
        assert!(inner.seen.seed().is_empty());
    }

    #[test]
    fn a_new_session_misses_no_notice_while_it_attaches() {
        use crate::quotes::Feed;
        use std::cell::RefCell;
        // Ein Bus wie in `ibapi`: Jede Meldung geht an die Ströme, die gerade
        // abonniert sind, die der Session des Aufbaus und, ab dem Anhängen,
        // die der neuen.
        #[derive(Default)]
        struct Bus {
            hub: Vec<Notice>,
            new: Option<Vec<Notice>>,
        }
        impl Bus {
            fn send(&mut self, n: &Notice) {
                self.hub.push(n.clone());
                if let Some(new) = self.new.as_mut() {
                    new.push(n.clone());
                }
            }
        }
        let broken = Notice::new(2103, "Market data farm connection is broken:usfarm");
        let back = Notice::new(2104, "Market data farm connection is OK:usfarm");
        // Die Kursfarm ist gestört, bevor der Thread kommt, und erholt sich
        // vor, während oder nach dem Anhängen.
        for moment in 0..3 {
            let bus = RefCell::new(Bus::default());
            bus.borrow_mut().send(&broken);
            let mut seen = Seen::default();
            let ((), seed) = attach_then_seed(
                || {
                    if moment == 0 {
                        bus.borrow_mut().send(&back);
                    }
                    bus.borrow_mut().new = Some(Vec::new());
                    if moment == 1 {
                        bus.borrow_mut().send(&back);
                    }
                    Ok(())
                },
                || {
                    for n in std::mem::take(&mut bus.borrow_mut().hub) {
                        seen.note(n);
                    }
                    seen.seed()
                },
            )
            .unwrap();
            if moment == 2 {
                bus.borrow_mut().send(&back);
            }
            let mut feed = Feed::seeded(&seed);
            feed.notices(bus.borrow().new.as_deref().unwrap());
            assert!(!feed.stale(), "Erholung im Moment {moment} verloren");
        }
        // Scheitert das Anhängen, bleibt der Stand ungelesen.
        let mut read = false;
        let failed: Result<((), Vec<Notice>), Failure> = attach_then_seed(
            || Err(Failure::gone(1)),
            || {
                read = true;
                Vec::new()
            },
        );
        assert!(failed.is_err());
        assert!(!read);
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

    #[test]
    fn refresh_series_updates_stale_cache_without_overwriting_newer_or_streaming() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let key = SeriesKey {
            con_id: 2,
            bar_size: BarSize::H1,
            use_rth: true,
        };
        let bar = |time, close| Bar {
            time,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        };
        // Alter Cache ohne `saved_at` (vor Wochenend-Update).
        let old =
            CachedSeries::new(BarSize::H1, vec![bar(1_796_200_000, 100.0)], 1_796_200_000).unwrap();
        assert!(hub.store_series(&key, old));
        let (_, epoch0, rev0) = hub.cached_series_versioned(&key).unwrap();

        // Auffrischung mit passender Revision wird übernommen.
        let fresh = CachedSeries::new(
            BarSize::H1,
            vec![bar(1_796_200_000, 100.0), bar(1_796_414_400, 105.0)],
            1_796_414_400,
        )
        .unwrap()
        .with_saved_at(Some(1_796_500_000));
        assert!(hub.refresh_series(&key, fresh.clone(), epoch0, rev0, false));
        let (loaded, ep, rev1) = hub.cached_series_versioned(&key).unwrap();
        assert_eq!(ep, epoch0);
        assert!(rev1 > rev0);
        assert_eq!(loaded.bars().len(), 2);
        assert_eq!(loaded.saved_at(), Some(1_796_500_000));

        // Ein Backfill (`extend_older`) erhöht die Revision: weder normaler noch
        // invalidierender Refresh aus einer älteren Revision darf ihn überschreiben.
        assert_eq!(
            hub.extend_older(&key, ep, 1_796_200_000, &[bar(1_796_196_400, 99.5)]),
            1
        );
        let stale = CachedSeries::new(BarSize::H1, vec![bar(1_796_200_000, 99.0)], 1_796_200_000)
            .unwrap()
            .with_saved_at(Some(1_796_500_050));
        assert!(!hub.refresh_series(&key, stale.clone(), ep, rev1, false));
        assert!(!hub.refresh_series(&key, stale, ep, rev1, true));
        let (after_backfill, _, rev2) = hub.cached_series_versioned(&key).unwrap();
        assert_eq!(after_backfill.bars().len(), 3);
        assert_eq!(after_backfill.bars()[0].time, 1_796_196_400);

        // `invalidate_series` verwirft den Cache sofort (auch ohne anschließendes
        // Voll-Laden) und zählt Epoche + Revision hoch.
        let (ep1, rev3) = hub.invalidate_series(&key, ep, rev2).unwrap();
        assert_eq!(ep1, ep + 1);
        assert!(rev3 > rev2);
        assert!(hub.cached_series(&key).is_none());
        assert!(hub.series_tail(&key).is_none());

        // Voll-Ersatz in der neuen Epoche wird gespeichert.
        let split = CachedSeries::new(BarSize::H1, vec![bar(1_796_414_400, 52.5)], 1_796_414_400)
            .unwrap()
            .with_saved_at(Some(1_796_500_100));
        assert!(hub.refresh_series(&key, split, ep1, rev3, false));
        let (tail_bar, tail_saved, tail_ep, tail_rev) = hub.series_tail(&key).unwrap();
        assert_eq!(tail_ep, ep1);
        assert_eq!(tail_bar.close, 52.5);
        assert_eq!(tail_saved, Some(1_796_500_100));

        // Solange ein Stream läuft, schreibt `refresh_series` nicht.
        let feed = Arc::new(Feed::new(key, 1));
        hub.inner().feeds.push(feed);
        assert!(!hub.refresh_series(&key, fresh, ep1, tail_rev, false));
        assert!(hub.invalidate_series(&key, ep1, tail_rev).is_none());
    }

    #[test]
    fn update_hours_refreshes_schedule_without_changing_contract_identity() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let spec = InstrumentSpec::parse("ES", None);
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let old_hours = MarketHours::parse(&["20261201:0930-20261201:1600"], &ny).unwrap();
        let new_hours = MarketHours::parse(&["20261208:0930-20261208:1600"], &ny).unwrap();
        let mut inst = spy();
        inst.con_id = 900_001;
        inst.trading_hours = Some(old_hours);
        hub.remember(&spec, None, &inst);
        assert!(hub.claim_hours_refresh(inst.con_id));
        assert!(!hub.claim_hours_refresh(inst.con_id));
        hub.update_hours(inst.con_id, None, Some(new_hours.clone()));

        let loaded = hub.instrument(&spec, None).unwrap();
        assert_eq!(loaded.con_id, 900_001);
        assert_eq!(loaded.trading_hours, Some(new_hours.clone()));

        // Überlebt Neustart über `kontrakte.json`.
        let hub2 = hub_with(dir.path());
        let persisted = hub2.instrument(&spec, None).unwrap();
        assert_eq!(persisted.con_id, 900_001);
        assert_eq!(persisted.trading_hours, Some(new_hours));
    }
}
