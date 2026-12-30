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
//! - Fortlaufende Futures ([`crate::continuous`]): Die Kette jeder Wurzel
//!   samt gerechneter Versätze an den Rolls hält der Hub im Speicher und mit
//!   Cache in `ketten.json` ([`Hub::chain`], [`Hub::roll_offset`]). Die
//!   Reihe hat einen eigenen Schlüssel ([`Hub::continuous_key`]) und einen
//!   eigenen Stream, der nur Kerzen ab der Grenze des aktuellen Kontrakts
//!   führt ([`Hub::tap_continuous`]). Je Wurzel fragt nur ein Thread die
//!   Kette ([`Hub::claim_chain`]). Eine geänderte Kette verwirft die
//!   betroffenen Reihen im selben Schritt, in dem sie gilt; ein Stream
//!   beginnt nur mit dem Abschnitt der Kette, die bei seiner Anmeldung gilt
//!   ([`Hub::chain_revision`]). Die Dateien fortlaufender Reihen tragen die
//!   Grundlage ihrer Kette ([`Chain::basis_tag`]); passt sie nicht, gelten
//!   sie nicht (Codex R3).
//!
//! Sperren: erst der Hub, dann ein Stream; der Thread eines Streams ruft
//! den Hub nie, während er seine eigene Sperre hält.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use kw_core::hours::MarketHours;
use kw_core::{Bar, BarSize, CachedSeries, Instrument, InstrumentKind};

use crate::cache::{
    DiskCache, SERIES_MAX_AGE, SeriesKey, StoredChain, StoredInstrument, StoredYearOpens, spec_key,
};
use crate::continuous::{self, Chain, Offsets, RollOffset, Section};
use crate::feed::{self, Feed, Tap};
use crate::ib::{Connecting, Endpoint, IbError, Session};
use crate::live::{Fault, ID_GRACE, Notice};
use crate::select::{FutureRoot, InstrumentSpec};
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

/// So oft rechnet [`Hub::tap_continuous`] den Abschnitt neu, wenn sich die
/// Kette bei der Anmeldung geändert hat.
const TAP_TRIES: usize = 3;

/// Antwort von [`Hub::claim_chain`].
#[derive(Debug, Clone, PartialEq)]
pub enum ChainTurn {
    /// Die gemerkte Kette enthält den Kontrakt; keine Abfrage nötig.
    Known(Chain),
    /// Dieser Aufrufer fragt die Kette und gibt sie danach frei
    /// ([`Hub::release_chain`]).
    Mine,
    /// Ein anderer fragt gerade.
    Busy,
}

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
    /// Aktien und Indizes bleiben nach Ablauf der Auflösung für alte
    /// Kerzen auffindbar. Ein abgelaufener Future wäre ein anderer Monat.
    fn for_display(&self, now: Timestamp) -> bool {
        self.until > now
            || (self.instrument.kind != InstrumentKind::Future
                && now.as_second() - self.until.as_second() < SERIES_MAX_AGE.as_secs() as i64)
    }

    fn stored(&self) -> StoredInstrument {
        StoredInstrument {
            spec: self.spec.clone(),
            month: self.month.clone(),
            until: self.until.as_second(),
            instrument: self.instrument.clone(),
        }
    }
}

/// Kette einer Futures-Wurzel mit den schon gerechneten Versätzen.
struct ChainEntry {
    chain: Chain,
    offsets: Vec<RollOffset>,
    /// Kennung auf der Platte ([`StoredChain::id`]).
    id: u64,
}

/// Neue Kennung einer Kette ([`StoredChain::id`]).
fn new_chain_id() -> u64 {
    Timestamp::now().as_nanosecond().unsigned_abs() as u64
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
    /// Zuletzt versuchte Handelszeiten-Auffrischung je Markt, damit
    /// fehlende oder abgelaufene Kalender nicht in Schleifen abgefragt werden.
    hours_refreshed: Vec<((i64, bool), Instant)>,
    /// Ketten fortlaufender Futures, je Wurzel eine.
    chains: Vec<ChainEntry>,
    /// Wurzeln, deren Kette gerade jemand fragt, seit wann.
    chain_claims: Vec<(FutureRoot, Instant)>,
    /// Die Ketten der Platte sind gelesen.
    chains_loaded: bool,
    /// Jahreseröffnungen je Kontrakt ([`crate::year_open`]), beim ersten
    /// Fragen von der Platte.
    year_opens: Vec<StoredYearOpens>,
    year_opens_loaded: bool,
    /// Revision je Wurzel, hochgezählt bei jeder geänderten Kette.
    chain_revisions: Vec<(FutureRoot, u64)>,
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

    fn chain_revision(&self, root: FutureRoot) -> u64 {
        self.chain_revisions
            .iter()
            .find(|r| r.0 == root)
            .map_or(0, |r| r.1)
    }

    /// Ob die Kette `(Wurzel, Revision)`, aus der ein Stream gerechnet
    /// ist, noch gilt; ohne Kette immer.
    fn chain_unchanged(&self, chain: Option<(FutureRoot, u64)>) -> bool {
        chain.is_none_or(|(root, revision)| self.chain_revision(root) == revision)
    }

    /// Name einer Reihe in ihrer Datei: bei einer fortlaufenden samt
    /// Grundlage ([`Chain::basis_tag`]) und Kennung ([`StoredChain::id`])
    /// der Kette; ohne Kette mit dem Kontrakt keiner, die Reihe wird dann
    /// weder gelesen noch geschrieben (Codex R3).
    fn disk_name(&self, key: &SeriesKey) -> Option<String> {
        if !key.continuous {
            return Some(key.name());
        }
        self.chains.iter().find_map(|e| {
            let index = e.chain.position(key.con_id)?;
            Some(format!(
                "{}@{}#{}",
                key.name(),
                e.chain.basis_tag(index),
                e.id
            ))
        })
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
    /// Zählt jede Änderung der Jahreseröffnungen; die App vergleicht ihn
    /// ohne Sperre ([`Self::year_opens_revision`]).
    year_opens_revision: AtomicU64,
}

impl Hub {
    pub fn new(endpoint: Endpoint) -> Hub {
        Hub {
            endpoint,
            exclusive: false,
            cache: None,
            disk: Mutex::new(()),
            series_io: Mutex::new(()),
            year_opens_revision: AtomicU64::new(0),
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
                chains: Vec::new(),
                chain_claims: Vec::new(),
                chains_loaded: false,
                year_opens: Vec::new(),
                year_opens_loaded: false,
                chain_revisions: Vec::new(),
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

    pub(crate) fn cache_dir(&self) -> Option<&std::path::Path> {
        self.cache.as_ref().map(DiskCache::dir)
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
        inner
            .instruments
            .retain(|k| now < k.until || (self.has_cache() && k.for_display(now)));
        inner
            .instruments
            .iter()
            .find(|k| now < k.until && k.spec == key && k.month.as_deref() == month)
            .map(|k| k.instrument.clone())
    }

    /// Ausschließlich für lokale Anzeigen. Die IB-Auflösung und alle
    /// Abos verwenden weiterhin `instrument` mit der normalen Frist.
    pub(crate) fn display_instrument(
        &self,
        spec: &InstrumentSpec,
        month: Option<&str>,
    ) -> Option<Instrument> {
        self.cache.as_ref()?;
        self.load_instruments();
        let key = spec_key(spec);
        let now = Timestamp::now();
        self.inner()
            .instruments
            .iter()
            .find(|k| k.spec == key && k.month.as_deref() == month && k.for_display(now))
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

    /// Schreibt die für Abos oder Vorschau gültigen Kontrakte auf die Platte. Der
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
                .filter(|k| k.for_display(now))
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

    // Aktie und EARLY teilen die conId, aber nicht die Öffnungszeiten.
    fn hours_key(i: &Instrument) -> (i64, bool) {
        (i.con_id, i.is_early())
    }

    /// Reserviert eine einmalige Auffrischung der IB-Handelszeiten je Markt
    /// (höchstens einmal je Stunde), ohne den gecachten Kontrakt zu verwerfen.
    pub fn claim_hours_refresh(&self, instrument: &Instrument) -> bool {
        let key = Self::hours_key(instrument);
        const COOLDOWN: Duration = Duration::from_secs(3600);
        let now = Instant::now();
        let mut inner = self.inner();
        inner
            .hours_refreshed
            .retain(|&(_, at)| now.duration_since(at) < COOLDOWN);
        if inner.hours_refreshed.iter().any(|&(id, _)| id == key) {
            return false;
        }
        inner.hours_refreshed.push((key, now));
        true
    }

    /// Gibt eine nicht gestartete Handelszeiten-Auffrischung wieder frei (z. B.
    /// bei Abbruch durch Symbolwechsel vor der Anfrage).
    pub fn release_hours_refresh(&self, instrument: &Instrument) {
        let key = Self::hours_key(instrument);
        self.inner().hours_refreshed.retain(|&(id, _)| id != key);
    }

    /// Aktualisiert `liquid_hours` und `trading_hours` aller gecachten Einträge
    /// dieses Marktes (Speicher und `kontrakte.json`), ohne Kontrakt-Identität
    /// oder Gültigkeitsdauer (`until`) anzutasten.
    pub fn update_hours(
        &self,
        instrument: &Instrument,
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
                if Self::hours_key(&k.instrument) == Self::hours_key(instrument)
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
    /// `trading_hours`) für diesen Markt aus dem Speicher (ohne Platten-I/O),
    /// sodass alle parallel laufenden Charts aufgefrischte Kalender übernehmen.
    pub fn cached_hours(
        &self,
        instrument: &Instrument,
    ) -> Option<(Option<MarketHours>, Option<MarketHours>)> {
        let now = Timestamp::now();
        let inner = self.inner();
        inner
            .instruments
            .iter()
            .find(|k| {
                k.until > now && Self::hours_key(&k.instrument) == Self::hours_key(instrument)
            })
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

    /// Gemerkte Jahreseröffnungen des Kontrakts `con_id`, ohne Abfrage;
    /// was noch fehlt, plant [`crate::year_open::plan`]. Einmal geladen,
    /// ohne die Sperre der Platte.
    pub fn year_opens(&self, con_id: i64) -> Option<StoredYearOpens> {
        self.load_year_opens();
        self.inner()
            .year_opens
            .iter()
            .find(|o| o.con_id == con_id)
            .cloned()
    }

    /// Zähler der Änderungen an den Jahreseröffnungen.
    pub fn year_opens_revision(&self) -> u64 {
        self.year_opens_revision.load(Ordering::Acquire)
    }

    /// Merkt die Jahreseröffnungen eines Kontrakts und schreibt die Datei,
    /// nur wenn der Eintrag noch `before` ist (so, wie er vor den Abfragen
    /// gelesen wurde): Hat ihn inzwischen ein Verwerfen der Reihe
    /// ([`Self::doubt_year_opens`]) geändert, gilt das Ergebnis nicht, und
    /// der Aufrufer plant neu. Ohne Cache (`--record`) nichts.
    pub fn commit_year_opens(
        &self,
        before: Option<&StoredYearOpens>,
        opens: StoredYearOpens,
    ) -> bool {
        if self.cache.is_none() {
            return false;
        }
        self.load_year_opens();
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut inner = self.inner();
            let now = inner.year_opens.iter().find(|o| o.con_id == opens.con_id);
            if now != before {
                return false;
            }
            inner.year_opens.retain(|o| o.con_id != opens.con_id);
            inner.year_opens.push(opens);
        }
        self.persist_year_opens(&disk);
        true
    }

    /// Eine Reihe des Kontrakts wurde als geändert verworfen: Alle seine
    /// Jahreseröffnungen werden nachgeprüft ([`StoredYearOpens::verify`]),
    /// auch wenn eine Prüfung schon lief.
    /// Der Aufrufer hält höchstens `series_io` (Reihenfolge `series_io`,
    /// `disk`, `inner`).
    fn doubt_year_opens(&self, con_id: i64) {
        if self.cache.is_none() {
            return;
        }
        self.load_year_opens();
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut inner = self.inner();
            let Some(o) = inner.year_opens.iter_mut().find(|o| o.con_id == con_id) else {
                return;
            };
            if o.verify && o.checked.is_empty() {
                return;
            }
            o.verify = true;
            o.checked.clear();
        }
        self.persist_year_opens(&disk);
    }

    fn persist_year_opens(&self, _disk: &MutexGuard<'_, ()>) {
        let all = self.inner().year_opens.clone();
        if let Some(cache) = self.cache.as_ref() {
            cache.save_year_opens(&all);
        }
        self.year_opens_revision.fetch_add(1, Ordering::AcqRel);
    }

    fn load_year_opens(&self) {
        if self.inner().year_opens_loaded {
            return;
        }
        let _disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if self.inner().year_opens_loaded {
            return;
        }
        let stored = self
            .cache
            .as_ref()
            .map(DiskCache::load_year_opens)
            .unwrap_or_default();
        {
            let mut inner = self.inner();
            for o in stored {
                if !inner.year_opens.iter().any(|e| e.con_id == o.con_id) {
                    inner.year_opens.push(o);
                }
            }
            inner.year_opens_loaded = true;
        }
        self.year_opens_revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Liest beim ersten Mal die Ketten von der Platte; wer zugleich fragt,
    /// wartet darauf.
    fn load_chains(&self) {
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if self.inner().chains_loaded {
            return;
        }
        let stored = self
            .cache
            .as_ref()
            .map(DiskCache::load_chains)
            .unwrap_or_default();
        let mut fresh_ids = false;
        {
            let mut inner = self.inner();
            for s in &stored {
                let Some((chain, offsets)) = Chain::from_stored(s) else {
                    continue;
                };
                if !inner.chains.iter().any(|e| e.chain.root() == chain.root()) {
                    let id = s.id.unwrap_or_else(|| {
                        fresh_ids = true;
                        new_chain_id()
                    });
                    inner.chains.push(ChainEntry { chain, offsets, id });
                }
            }
            inner.chains_loaded = true;
        }
        // Ältere Datei ohne Kennung: die neue gleich festhalten, sonst
        // verlöre jeder Start die eben gespeicherten Reihen.
        if fresh_ids {
            self.persist_chains(&disk);
        }
    }

    /// Schreibt die Ketten auf die Platte; der Aufrufer hält `disk` seit
    /// seiner Änderung.
    fn persist_chains(&self, _disk: &MutexGuard<'_, ()>) {
        let Some(cache) = self.cache.as_ref() else {
            return;
        };
        let stored: Vec<StoredChain> = self
            .inner()
            .chains
            .iter()
            .map(|e| e.chain.stored(&e.offsets, e.id))
            .collect();
        cache.save_chains(&stored);
    }

    /// Kette der Wurzel `root` aus Speicher oder Platte, ohne Abfrage; ob
    /// sie den aktuellen Kontrakt enthält, prüft der Aufrufer
    /// ([`Chain::position`]) und fragt sonst neu ([`Self::store_chain`]).
    pub fn chain(&self, root: FutureRoot) -> Option<Chain> {
        self.load_chains();
        self.inner()
            .chains
            .iter()
            .find(|e| e.chain.root() == root)
            .map(|e| e.chain.clone())
    }

    /// Übernimmt eine frisch gefragte Kette: zusammen mit der gemerkten
    /// ([`Chain::merged`]), damit abgelaufene Kontrakte, die IB nicht mehr
    /// meldet, bleiben; Versätze bleiben auch. Ergebnis ist die gemerkte.
    ///
    /// Ändert sich dabei die Grundlage der fortlaufenden Reihe eines
    /// Kontrakts ([`Chain::rebased`]), werden seine fortlaufenden Reihen in
    /// allen Kerzengrößen verworfen wie ein falscher Cache
    /// ([`Self::invalidate`]): neue Epoche, kein Schreibrecht für laufende
    /// Streams, Datei weg (Codex R2). Erst nach dem Ablegen der Kette: Ein
    /// Stream, der dazwischen mit der alten beginnt, gehört zur alten
    /// Epoche und schreibt nie.
    pub fn store_chain(&self, fresh: Chain) -> Chain {
        self.load_chains();
        // Kette, Revision und verworfene Reihen in einem Schritt unter
        // `series_io`: Wer eine Reihe liest oder einen Stream anmeldet, sieht
        // entweder alte Kette und alte Epoche oder beide neu (Codex R3).
        let io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let root = fresh.root();
        let (merged, rebased) = {
            let mut inner = self.inner();
            let (merged, rebased, changed) =
                match inner.chains.iter_mut().find(|e| e.chain.root() == root) {
                    Some(e) => {
                        let old = e.chain.clone();
                        e.chain = old.merged(&fresh).unwrap_or_else(|err| {
                            log::warn!("Kette {} neu statt zusammengeführt: {err}", root.symbol());
                            fresh.clone()
                        });
                        // Ein verschobener Roll macht seine Messung ungültig
                        // (Codex R3).
                        let chain = e.chain.clone();
                        e.offsets.retain(|o| chain.fits(o));
                        let changed = e.chain != old;
                        (e.chain.clone(), e.chain.rebased(&old), changed)
                    }
                    None => {
                        inner.chains.push(ChainEntry {
                            chain: fresh.clone(),
                            offsets: Vec::new(),
                            id: new_chain_id(),
                        });
                        (fresh, Vec::new(), true)
                    }
                };
            if changed {
                let next = inner.chain_revision(root) + 1;
                inner.chain_revisions.retain(|r| r.0 != root);
                inner.chain_revisions.push((root, next));
            }
            (merged, rebased)
        };
        self.persist_chains(&disk);
        drop(disk);
        if !rebased.is_empty() {
            log::info!(
                "Kette {}: Grundlage von {} Kontrakten geändert, fortlaufende Reihen verworfen",
                root.symbol(),
                rebased.len()
            );
        }
        for instrument in &rebased {
            for bar_size in BarSize::ALL {
                let key = Self::continuous_key(instrument, bar_size);
                // Kein Stream hat die Kennung 0: Alle derselben Reihe
                // nehmen keine Charts mehr an.
                self.invalidate_locked(&io, 0, &key, self.epoch(&key));
            }
        }
        merged
    }

    /// Revision der Kette von `root`: steigt mit jeder Änderung
    /// ([`Self::store_chain`]).
    pub fn chain_revision(&self, root: FutureRoot) -> u64 {
        self.inner().chain_revision(root)
    }

    /// Kette von `root` mit dem Kontrakt `con_id`, oder sonst die Abfrage
    /// für sich. Nachsehen und Anspruch geschehen unter einer Sperre: Wer
    /// nach einem anderen kommt, der die Kette eben abgelegt und
    /// freigegeben hat, findet sie und fragt nicht noch einmal (Codex R2).
    /// Ein Anspruch verfällt nach [`CLAIM_TTL`].
    pub fn claim_chain(&self, root: FutureRoot, con_id: i64) -> ChainTurn {
        self.claim_chain_at(root, con_id, Instant::now())
    }

    fn claim_chain_at(&self, root: FutureRoot, con_id: i64, now: Instant) -> ChainTurn {
        self.load_chains();
        let mut inner = self.inner();
        if let Some(e) = inner
            .chains
            .iter()
            .find(|e| e.chain.root() == root && e.chain.position(con_id).is_some())
        {
            return ChainTurn::Known(e.chain.clone());
        }
        inner
            .chain_claims
            .retain(|(_, at)| now.saturating_duration_since(*at) < CLAIM_TTL);
        if inner.chain_claims.iter().any(|(r, _)| *r == root) {
            return ChainTurn::Busy;
        }
        inner.chain_claims.push((root, now));
        ChainTurn::Mine
    }

    /// Gibt die Abfrage der Kette von `root` frei, auch ohne Ergebnis.
    pub fn release_chain(&self, root: FutureRoot) {
        self.inner().chain_claims.retain(|(r, _)| *r != root);
    }

    /// Gemerkter Versatz am Roll von `from` auf `to` (conIds) in `bar_size`,
    /// gemessen an der Grenze `cut`.
    pub fn roll_offset(
        &self,
        root: FutureRoot,
        from: i64,
        to: i64,
        bar_size: BarSize,
        cut: i64,
    ) -> Option<RollOffset> {
        self.load_chains();
        self.inner()
            .chains
            .iter()
            .find(|e| e.chain.root() == root)?
            .offsets
            .offset(from, to, bar_size, cut)
    }

    /// Merkt einen gerechneten Versatz, auch auf der Platte; ohne Kette der
    /// Wurzel nichts.
    pub fn store_roll_offset(&self, root: FutureRoot, offset: RollOffset) {
        self.load_chains();
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut inner = self.inner();
            let Some(e) = inner.chains.iter_mut().find(|e| e.chain.root() == root) else {
                return;
            };
            // Gemessen an einer Kette, die inzwischen anders rollt: nicht
            // merken (Codex R3).
            if !e.chain.fits(&offset) {
                return;
            }
            e.offsets.remember(offset);
        }
        self.persist_chains(&disk);
    }

    /// Schlüssel der fortlaufenden Reihe ([`crate::continuous`]), deren
    /// aktueller Kontrakt `instrument` ist.
    pub fn continuous_key(instrument: &Instrument, bar_size: BarSize) -> SeriesKey {
        SeriesKey {
            continuous: true,
            ..Self::series_key_for(instrument, bar_size, false)
        }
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
        SeriesKey::new(
            instrument,
            bar_size,
            crate::worker::use_rth_for(instrument, bar_size, extended_hours),
        )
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

    /// Für den ersten Bildaufbau, auch ohne Verbindung. Vorschauen von
    /// der Platte gelangen nie in den gemeinsamen Vorrat für Live-Abfragen.
    pub(crate) fn preview_series(&self, key: &SeriesKey) -> Option<(CachedSeries, u64)> {
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (series, epoch) = self.cached_locked(key, true);
        series.map(|s| (s, epoch))
    }

    /// Stand der Reihe aus dem Cache samt Epoche und Schreib-Revision.
    pub fn cached_series_versioned(&self, key: &SeriesKey) -> Option<(CachedSeries, u64, u64)> {
        let _io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (series, epoch) = self.cached_locked(key, false);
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
        let loaded = self.load_disk(cache, key)?;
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
        self.cached_locked(key, false)
    }

    fn cached_locked(&self, key: &SeriesKey, preview: bool) -> (Option<CachedSeries>, u64) {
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
        if preview {
            let series = self
                .disk_name(key)
                .and_then(|name| cache.read_series(key, &name, true));
            return (series, epoch);
        }
        let loaded = self.load_disk(cache, key);
        if let Some(series) = &loaded {
            self.keep_series(key, series.clone());
        }
        (loaded, epoch)
    }

    /// Reihe von der Platte; eine fortlaufende nur, wenn ihre Datei die
    /// Grundlage der heutigen Kette trägt ([`Inner::disk_name`]).
    fn load_disk(&self, cache: &DiskCache, key: &SeriesKey) -> Option<CachedSeries> {
        let name = self.disk_name(key)?;
        cache.load_series_as(key, &name)
    }

    /// [`Inner::disk_name`], die Ketten der Platte vorher gelesen.
    fn disk_name(&self, key: &SeriesKey) -> Option<String> {
        if key.continuous {
            self.load_chains();
        }
        self.inner().disk_name(key)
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
        let saved = match self.disk_name(key) {
            Some(name) => cache.save_series_as(key, &name, &series),
            None => false,
        };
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
        if !unread && self.load_disk(cache, key).is_some() {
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
        self.doubt_year_opens(key.con_id);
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
            self.doubt_year_opens(key.con_id);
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
        let stored = stored.or_else(|| (!unread).then(|| self.load_disk(cache, key)).flatten());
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
        let io = self
            .series_io
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.invalidate_locked(&io, by, key, seen)
    }

    /// [`Self::invalidate`] unter der schon gehaltenen Sperre `series_io`.
    fn invalidate_locked(
        &self,
        _io: &MutexGuard<'_, ()>,
        by: u64,
        key: &SeriesKey,
        seen: u64,
    ) -> u64 {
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
        self.doubt_year_opens(key.con_id);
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
        self.tap_key(link, session, instrument, key, None)?
            .ok_or_else(|| IbError::Data("Stream ohne Kette abgelehnt".into()))
    }

    /// Wie [`Self::tap`] für die fortlaufende Reihe
    /// ([`Self::continuous_key`]) des aktuellen Kontrakts `instrument`:
    /// Sein Stream führt nur Kerzen seines Abschnitts in der Kette des Hubs
    /// ([`Chain::section`], [`Section::keep`], [`Section::admits`]); was der
    /// Cache davor hat, die zurückgerechneten Vormonate, bleibt davor
    /// stehen. Der Abschnitt gilt nur, wenn die Kette bei der Anmeldung noch
    /// dieselbe ist; sonst wird mit der neuen gerechnet (Codex R3).
    pub fn tap_continuous(
        self: &Arc<Self>,
        link: u64,
        session: &Session,
        instrument: &Instrument,
        bar_size: BarSize,
    ) -> Result<Tap, IbError> {
        let key = Hub::continuous_key(instrument, bar_size);
        let root = continuous::root_of(instrument)
            .ok_or_else(|| IbError::Data("keine Futures-Wurzel".into()))?;
        for _ in 0..TAP_TRIES {
            let (section, revision) = self.section_of(root, instrument.con_id, bar_size)?;
            if let Some(tap) = self.tap_key(
                link,
                session,
                instrument,
                key,
                Some((section, root, revision)),
            )? {
                return Ok(tap);
            }
            log::info!("Reihe {key}: Kette geändert, Abschnitt neu");
        }
        Err(IbError::Data("Kette ändert sich laufend".into()))
    }

    /// Abschnitt des Kontrakts `con_id` in der Kette von `root` mit ihrer
    /// Revision, in einem Zug gelesen.
    fn section_of(
        &self,
        root: FutureRoot,
        con_id: i64,
        bar_size: BarSize,
    ) -> Result<(Section, u64), IbError> {
        self.load_chains();
        let inner = self.inner();
        let chain = inner
            .chains
            .iter()
            .find(|e| e.chain.root() == root)
            .map(|e| &e.chain)
            .ok_or_else(|| IbError::Data("keine Kette".into()))?;
        let index = chain
            .position(con_id)
            .ok_or_else(|| IbError::Data(format!("conId {con_id} fehlt in der Kette")))?;
        Ok((chain.section(index, bar_size), inner.chain_revision(root)))
    }

    /// Meldet einen Stream an. Fortlaufend (`chain`: Abschnitt, Wurzel und
    /// Revision der Kette, aus der er gerechnet ist): `Ok(None)`, wenn die
    /// Kette inzwischen eine andere ist.
    fn tap_key(
        self: &Arc<Self>,
        link: u64,
        session: &Session,
        instrument: &Instrument,
        key: SeriesKey,
        chain: Option<(Section, FutureRoot, u64)>,
    ) -> Result<Option<Tap>, IbError> {
        let section = chain.map(|c| c.0);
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
            return Ok(Some(tap));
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
                return Ok(Some(other));
            }
            // Die Kette änderte sich, seit der Abschnitt gerechnet wurde:
            // Mit ihm schriebe der Stream in die neue Epoche Kerzen, die
            // nicht zu ihr passen (Codex R3).
            if !inner.chain_unchanged(chain.map(|c| (c.1, c.2))) {
                return Ok(None);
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
        let (older, base) = match (section, base) {
            (Some(section), Some(cached)) => section.split(&cached),
            (_, base) => (Vec::new(), base),
        };
        let started = feed::spawn(feed::Start {
            hub: self.clone(),
            feed: new.clone(),
            session: own,
            instrument: instrument.clone(),
            base,
            epoch,
            section,
            older,
        });
        if let Err(e) = started {
            // Wer inzwischen beitrat, erfährt das Ende (Gemini Leistung R1).
            new.end();
            self.feed_ended(&new);
            return Err(IbError::Api(format!("Stream ohne eigenen Thread: {e}")));
        }
        Ok(Some(tap))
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
            hours: crate::cache::SeriesHours::Full,
            continuous: false,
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
    fn chains_and_roll_offsets_survive_a_restart_and_keep_expired_contracts() {
        use crate::continuous::tests::{es, es_chain};
        use jiff::civil::date;
        let dir = tempfile::tempdir().unwrap();
        let first = hub_with(dir.path());
        assert_eq!(first.chain(FutureRoot::Es), None);
        let chain = es_chain();
        assert_eq!(first.store_chain(chain.clone()), chain);
        let cut = chain.bar_cut(15, BarSize::H1).unwrap();
        let offset = RollOffset {
            from: 14,
            to: 15,
            bar_size: BarSize::H1,
            offset: 12.5,
            compared_at: Some(1_800_000_000),
            cut: Some(cut),
        };
        first.store_roll_offset(FutureRoot::Es, offset.clone());
        let es_offset = |hub: &Hub, bar_size| {
            let cut = chain.bar_cut(15, bar_size).unwrap();
            hub.roll_offset(FutureRoot::Es, 14, 15, bar_size, cut)
        };
        assert_eq!(es_offset(&first, BarSize::H1), Some(offset.clone()));
        assert_eq!(es_offset(&first, BarSize::D1), None, "je Kerzengröße");
        // Ohne Kette der Wurzel wird nichts gemerkt.
        first.store_roll_offset(FutureRoot::Nq, offset.clone());
        assert_eq!(
            first.roll_offset(FutureRoot::Nq, 14, 15, BarSize::H1, cut),
            None
        );
        // Neuer Start: von der Platte.
        let again = hub_with(dir.path());
        assert_eq!(again.chain(FutureRoot::Es), Some(chain.clone()));
        assert_eq!(es_offset(&again, BarSize::H1), Some(offset.clone()));
        // Eine frische Kette ohne die ältesten Kontrakte behält diese und
        // die Versätze.
        let fresh = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESZ6", "202612", date(2026, 12, 18), 15),
                es("ESH7", "202703", date(2027, 3, 19), 16),
                es("ESM7", "202706", date(2027, 6, 18), 17),
            ],
        )
        .unwrap();
        assert_eq!(again.store_chain(fresh).len(), 7);
        let third = hub_with(dir.path());
        let kept = third.chain(FutureRoot::Es).unwrap();
        assert_eq!(
            (kept.len(), kept.position(11), kept.position(17)),
            (7, Some(0), Some(6))
        );
        assert_eq!(es_offset(&third, BarSize::H1), Some(offset));
        // Ohne Cache nur im Speicher.
        let none = hub(1);
        assert_eq!(none.store_chain(chain.clone()), chain);
        assert_eq!(none.chain(FutureRoot::Es), Some(chain));
    }

    #[test]
    fn one_claim_per_chain_root_until_released_or_stale() {
        let hub = hub(1);
        let (es, nq) = (FutureRoot::Es, FutureRoot::Nq);
        assert_eq!(hub.claim_chain(es, 15), ChainTurn::Mine);
        assert_eq!(
            hub.claim_chain(es, 15),
            ChainTurn::Busy,
            "schon beansprucht"
        );
        assert_eq!(hub.claim_chain(nq, 15), ChainTurn::Mine, "andere Wurzel");
        hub.release_chain(es);
        assert_eq!(hub.claim_chain(es, 15), ChainTurn::Mine);
        // Ein liegengebliebener Anspruch verfällt.
        let later = Instant::now() + CLAIM_TTL;
        assert_eq!(hub.claim_chain_at(es, 15, later), ChainTurn::Mine);
        // Legt der Fragende die Kette ab, findet sie jeder danach, auch
        // bevor er freigibt, und fragt nicht selbst (Codex R2).
        let chain = crate::continuous::tests::es_chain();
        hub.store_chain(chain.clone());
        assert_eq!(hub.claim_chain(es, 15), ChainTurn::Known(chain.clone()));
        hub.release_chain(es);
        assert_eq!(hub.claim_chain(es, 15), ChainTurn::Known(chain));
        // Ein Kontrakt, der der Kette fehlt, braucht eine neue Abfrage.
        assert_eq!(hub.claim_chain(es, 999), ChainTurn::Mine);
    }

    #[test]
    fn a_new_predecessor_discards_the_continuous_series_it_changes() {
        use crate::continuous::Chain;
        use crate::continuous::tests::es;
        use jiff::civil::date;
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(1).with_cache(dir.path().to_path_buf());
        let m6 = es("ESM6", "202606", date(2026, 6, 19), 13);
        let u6 = es("ESU6", "202609", date(2026, 9, 18), 14);
        let z6 = es("ESZ6", "202612", date(2026, 12, 18), 15);
        let h6 = es("ESH6", "202603", date(2026, 3, 20), 12);
        let h7 = es("ESH7", "202703", date(2027, 3, 19), 16);
        let chain = |list: &[crate::select::Candidate]| {
            Chain::from_candidates(FutureRoot::Es, list).unwrap()
        };
        // ESM6 beginnt den Block; die Reihe von ESZ6 reicht in ihn hinein.
        let first = hub.store_chain(chain(&[m6.clone(), u6.clone(), z6.clone()]));
        let front = first.links()[2].instrument.clone();
        let fort = Hub::continuous_key(&front, BarSize::H1);
        let raw = Hub::series_key_for(&front, BarSize::H1, false);
        let bars = CachedSeries::new(
            BarSize::H1,
            vec![kw_core::Bar {
                time: 1_780_000_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 0.0,
            }],
            0,
        )
        .unwrap();
        hub.store_series(&fort, bars.clone());
        hub.store_series(&raw, bars.clone());
        let epoch = hub.epoch(&fort);
        // Ein späterer Kontrakt ändert nichts an ihr.
        hub.store_chain(chain(&[u6.clone(), z6.clone(), h7]));
        assert_eq!(hub.epoch(&fort), epoch);
        assert!(hub.cached_series(&fort).is_some());
        // Ein Vorgänger vor ESM6: Die Reihe könnte rohe Kerzen von vor
        // seinem Roll halten; sie geht, mit neuer Epoche, auch von der
        // Platte. Die rohe bleibt.
        let merged = hub.store_chain(chain(&[h6, m6]));
        assert_eq!(merged.len(), 5);
        assert!(merged.roll_start(13).is_some());
        assert_eq!(hub.epoch(&fort), epoch + 1);
        assert!(hub.cached_series(&fort).is_none());
        assert!(hub.cached_series(&raw).is_some());
        let restarted = Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 1,
            client_id: 81,
        })
        .with_cache(dir.path().to_path_buf());
        assert!(restarted.cached_series(&fort).is_none());
    }

    #[test]
    fn a_continuous_stream_starts_only_with_the_chain_it_was_cut_from() {
        // Codex R3: Ein Stream rechnet seinen Abschnitt aus der Kette des
        // Hubs. Ändert ein anderer Chart sie, bevor er sich anmeldet, gilt
        // der Abschnitt nicht; der neue kommt aus der neuen Kette.
        use crate::continuous::Chain;
        use crate::continuous::tests::es;
        use jiff::civil::date;
        let hub = hub(1);
        let chain = |list: &[crate::select::Candidate]| {
            Chain::from_candidates(FutureRoot::Es, list).unwrap()
        };
        let m6 = es("ESM6", "202606", date(2026, 6, 19), 13);
        let u6 = es("ESU6", "202609", date(2026, 9, 18), 14);
        let z6 = es("ESZ6", "202612", date(2026, 12, 18), 15);
        assert!(
            hub.section_of(FutureRoot::Es, 15, BarSize::D1).is_err(),
            "ohne Kette"
        );
        let first = hub.store_chain(chain(&[m6.clone(), u6.clone(), z6.clone()]));
        let (section, revision) = hub.section_of(FutureRoot::Es, 15, BarSize::D1).unwrap();
        assert_eq!(section, first.section(2, BarSize::D1));
        assert!(
            hub.inner()
                .chain_unchanged(Some((FutureRoot::Es, revision)))
        );
        assert!(hub.inner().chain_unchanged(None), "rohe Reihe");
        // Dieselbe Kette noch einmal: nichts geändert.
        hub.store_chain(chain(&[u6.clone(), z6.clone()]));
        assert_eq!(hub.chain_revision(FutureRoot::Es), revision);
        // Ein Vorgänger kommt dazu: neue Revision, der alte Abschnitt gilt
        // nicht mehr.
        hub.store_chain(chain(&[es("ESH6", "202603", date(2026, 3, 20), 12), m6]));
        assert_eq!(hub.chain_revision(FutureRoot::Es), revision + 1);
        assert!(
            !hub.inner()
                .chain_unchanged(Some((FutureRoot::Es, revision)))
        );
        let (again, now) = hub.section_of(FutureRoot::Es, 15, BarSize::D1).unwrap();
        assert_eq!(now, revision + 1);
        assert_eq!(
            again,
            hub.chain(FutureRoot::Es).unwrap().section(3, BarSize::D1)
        );
        assert!(hub.section_of(FutureRoot::Es, 99, BarSize::D1).is_err());
    }

    #[test]
    fn continuous_files_count_only_with_the_chain_they_were_built_on() {
        // Codex R3: Fehlt `ketten.json`, entsteht die Kette neu; eine
        // fortlaufende Reihe von früher kann Kerzen von vor einem Roll
        // halten oder mit verlorenen Versätzen verschoben sein. Sie gilt
        // nicht, die rohe schon.
        use crate::cache::CHAINS_FILE;
        let dir = tempfile::tempdir().unwrap();
        let first = hub_with(dir.path());
        let chain = crate::continuous::tests::es_chain();
        first.store_chain(chain.clone());
        let front = chain.links()[4].instrument.clone();
        let fort = Hub::continuous_key(&front, BarSize::H1);
        let raw = Hub::series_key_for(&front, BarSize::H1, false);
        let series = CachedSeries::new(
            BarSize::H1,
            vec![kw_core::Bar {
                time: chain.bar_cut(15, BarSize::H1).unwrap(),
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 0.0,
            }],
            0,
        )
        .unwrap();
        assert!(first.store_series(&fort, series.clone()));
        assert!(first.store_series(&raw, series.clone()));
        // Neuer Start mit der Kettendatei: beide gelten.
        let again = hub_with(dir.path());
        assert_eq!(
            again.cached_series(&fort).map(|c| c.0),
            Some(series.clone())
        );
        // Ohne Kettendatei: ohne Kette keine fortlaufende Reihe, und auch
        // die frisch gefragte Kette macht die alte Datei nicht gültig.
        std::fs::remove_file(dir.path().join(CHAINS_FILE)).unwrap();
        let fresh = hub_with(dir.path());
        assert_eq!(fresh.cached_series(&fort), None);
        fresh.store_chain(chain.clone());
        assert_eq!(fresh.cached_series(&fort), None);
        assert_eq!(fresh.cached_series(&raw).map(|c| c.0), Some(series.clone()));
        // Was danach gespeichert wird, gilt wieder.
        assert!(fresh.store_series(&fort, series.clone()));
        let later = hub_with(dir.path());
        assert_eq!(later.cached_series(&fort).map(|c| c.0), Some(series));
    }

    #[test]
    fn a_moved_roll_drops_the_offset_measured_at_the_old_cut() {
        // Codex R3: Ein aufgefrischter Verfall verschiebt den Roll zwischen
        // denselben conIds; die Messung an der alten Grenze gilt nicht.
        use crate::continuous::Chain;
        use crate::continuous::tests::es;
        use jiff::civil::date;
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let chain = |u6_last| {
            Chain::from_candidates(
                FutureRoot::Es,
                &[
                    es("ESU6", "202609", u6_last, 14),
                    es("ESZ6", "202612", date(2026, 12, 18), 15),
                ],
            )
            .unwrap()
        };
        let before = hub.store_chain(chain(date(2026, 9, 18)));
        let cut = before.bar_cut(15, BarSize::H1).unwrap();
        let offset = RollOffset {
            from: 14,
            to: 15,
            bar_size: BarSize::H1,
            offset: 5.0,
            compared_at: Some(cut - 3600),
            cut: Some(cut),
        };
        hub.store_roll_offset(FutureRoot::Es, offset.clone());
        assert_eq!(
            hub.roll_offset(FutureRoot::Es, 14, 15, BarSize::H1, cut),
            Some(offset.clone())
        );
        // Eine Messung an einer Grenze, die die Kette nicht hat, wird nicht
        // gemerkt.
        hub.store_roll_offset(
            FutureRoot::Es,
            RollOffset {
                cut: Some(cut - 3600),
                ..offset.clone()
            },
        );
        assert_eq!(
            hub.roll_offset(FutureRoot::Es, 14, 15, BarSize::H1, cut - 3600),
            None
        );
        // ESU6 endet nun eine Woche später: anderer Roll.
        let after = hub.store_chain(chain(date(2026, 9, 25)));
        let moved = after.bar_cut(15, BarSize::H1).unwrap();
        assert_ne!(moved, cut);
        assert_eq!(
            hub.roll_offset(FutureRoot::Es, 14, 15, BarSize::H1, cut),
            None
        );
        assert_eq!(
            hub.roll_offset(FutureRoot::Es, 14, 15, BarSize::H1, moved),
            None
        );
        let restarted = hub_with(dir.path());
        assert_eq!(
            restarted.roll_offset(FutureRoot::Es, 14, 15, BarSize::H1, cut),
            None,
            "auch nicht auf der Platte"
        );
    }

    #[test]
    fn the_continuous_series_has_its_own_key() {
        let future = crate::continuous::tests::es_chain().links()[4]
            .instrument
            .clone();
        let raw = Hub::series_key_for(&future, BarSize::H1, false);
        let fort = Hub::continuous_key(&future, BarSize::H1);
        assert_ne!(raw, fort);
        assert!(fort.continuous && !fort.use_rth());
        assert_eq!(raw.name(), "15-1h-voll");
        assert_eq!(fort.name(), "15-1h-voll-fort");
    }

    #[test]
    fn prefetched_series_fill_only_an_empty_slot_of_the_current_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let key = |con_id| SeriesKey {
            con_id,
            bar_size: BarSize::H1,
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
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
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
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
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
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
            hours: crate::cache::SeriesHours::Full,
            continuous: false,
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
    fn a_dropped_series_wins_over_a_year_open_fetched_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let key = SeriesKey {
            con_id: 2,
            bar_size: BarSize::H1,
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
        };
        let bar = |time, close| Bar {
            time,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        };
        let opens = |years: &[i16]| StoredYearOpens {
            con_id: 2,
            opens: years
                .iter()
                .map(|&year| kw_core::YearOpen {
                    year,
                    time: 0,
                    open: 100.0,
                })
                .collect(),
            ..StoredYearOpens::default()
        };
        let r0 = hub.year_opens_revision();
        assert!(hub.commit_year_opens(None, opens(&[2026])));
        assert!(hub.year_opens_revision() > r0);
        // Der Vorlader liest, fragt IB, und währenddessen verwirft ein
        // Auffrischen die Reihe als geändert.
        let read = hub.year_opens(2).unwrap();
        let old =
            CachedSeries::new(BarSize::H1, vec![bar(1_796_200_000, 100.0)], 1_796_200_000).unwrap();
        assert!(hub.store_series(&key, old.clone()));
        let (_, epoch, rev) = hub.cached_series_versioned(&key).unwrap();
        assert!(hub.refresh_series(&key, old, epoch, rev, true));
        let doubted = hub.year_opens(2).unwrap();
        assert!(doubted.verify && doubted.checked.is_empty());
        // Das Ergebnis aus dem alten Stand gilt nicht, die Prüfung bleibt.
        assert!(!hub.commit_year_opens(Some(&read), opens(&[2025, 2026])));
        assert_eq!(hub.year_opens(2), Some(doubted.clone()));
        // Ein neues Verwerfen während der Prüfung beginnt sie von vorn.
        let mut halfway = doubted.clone();
        halfway.checked.push(2026);
        assert!(hub.commit_year_opens(Some(&doubted), halfway));
        let (_, epoch, rev) = hub.cached_series_versioned(&key).unwrap();
        assert!(hub.invalidate_series(&key, epoch, rev).is_some());
        assert!(hub.year_opens(2).unwrap().checked.is_empty());
        // Und eine neue Sitzung liest den Stand von der Platte.
        drop(hub);
        let again = hub_with(dir.path());
        assert!(again.year_opens(2).unwrap().verify);
    }

    #[test]
    fn refresh_series_updates_stale_cache_without_overwriting_newer_or_streaming() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let key = SeriesKey {
            con_id: 2,
            bar_size: BarSize::H1,
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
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
    fn early_has_its_own_stream_cache_and_calendar_for_the_same_stock() {
        let dir = tempfile::tempdir().unwrap();
        let hub = hub_with(dir.path());
        let mut stock = spy();
        stock.time_zone = "US/Eastern".into();
        let early = Instrument {
            exchange: "EARLY".into(),
            ..stock.clone()
        };
        let rth = Hub::series_key(&stock, BarSize::M5);
        let eth = Hub::series_key_for(&stock, BarSize::M5, true);
        let weekend = Hub::series_key(&early, BarSize::M5);
        assert!(rth.use_rth() && !eth.use_rth() && !weekend.use_rth());
        assert_ne!(weekend, eth);
        assert!(weekend.name().ends_with("-early"));
        assert!(eth.name().ends_with("-voll"));
        assert_eq!(weekend, Hub::series_key_for(&early, BarSize::M5, true));
        assert!(!Hub::series_key(&early, BarSize::D1).use_rth());
        let normal = InstrumentSpec::parse("SPY", None);
        let routed = InstrumentSpec::parse("SPY", Some("EARLY"));
        hub.remember(&normal, None, &stock);
        hub.remember(&routed, None, &early);
        assert!(hub.claim_hours_refresh(&stock));
        assert!(hub.claim_hours_refresh(&early));
        assert!(!hub.claim_hours_refresh(&early));
        let hours = MarketHours::parse(
            &["20261218:2000-20261220:2100"],
            &stock.exchange_time_zone().unwrap(),
        )
        .unwrap();
        hub.update_hours(&early, None, Some(hours.clone()));
        assert_eq!(hub.cached_hours(&early), Some((None, Some(hours.clone()))));
        assert_eq!(
            hub.cached_hours(&stock),
            Some((stock.liquid_hours.clone(), stock.trading_hours.clone()))
        );
        let reloaded = hub_with(dir.path());
        assert_eq!(reloaded.instrument(&normal, None), Some(stock));
        assert_eq!(
            reloaded.instrument(&routed, None).unwrap().trading_hours,
            Some(hours)
        );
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
        assert!(hub.claim_hours_refresh(&inst));
        assert!(!hub.claim_hours_refresh(&inst));
        hub.update_hours(&inst, None, Some(new_hours.clone()));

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
