//! Vorladen (Funktion „Schneller“): Reihen der Watchlist vorab in den
//! Cache, damit ein Klick in der Liste die Kerzen sofort zeigt.
//!
//! - Ein Thread für alle Fenster ([`Prefetcher`]). Er hängt sich wie die
//!   Kurse ([`crate::quotes`]) an die gemeinsame Verbindung, beginnt aber
//!   nie selbst einen Versuch ([`Hub::current`]).
//! - Wunschliste ([`Prefetcher::set_wanted`]): die Symbole der Watchlist
//!   mal die Kerzengrößen der offenen Fenster, in dieser Reihenfolge.
//! - Kontrakte nur aus dem Hub: Kurs-Thread und Charts lösen sie auf und
//!   merken sie dort. Der Vorlader sucht selbst keine.
//! - Fehlende und veraltete Reihen der offenen Kerzengrößen werden vorab
//!   abgeglichen. In der Regel reicht das Delta mit geprüftem Überlapp.
//!   Einmal zum Start und nach Sitzungswechseln, kein laufendes Polling.
//! - Nur bei freier Bremse und im gemeinsamen Hintergrund-Takt
//!   ([`Session::background_turn_when_quiet`]). Charts haben Vorrang.
//!   Stream, Epoche und Schreibrevision schützen zwischenzeitliche Änderungen
//!   ([`Hub::adopt_series`], [`Hub::refresh_series`]).
//! - Scheitert eine Reihe, kommt sie nach [`RETRY`] wieder dran.
//! - Jahreseröffnungen ([`crate::year_open`]) der Charts mit dem Indikator
//!   ([`Prefetcher::set_year_opens`]) gehen allem anderen vor, je Abfrage
//!   im selben Takt ([`year_open::step`]); ändert sich ein gezeigter Wert,
//!   ruft er `on_year_open(con_id)`.
//! - Ohne Cache (`--record`, kein Benutzerordner) lädt er nichts vor.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::cache::{self, CachedSeries, Fetch, Mismatch};
use kw_core::weekend::{
    WeekendWindow, anchor_time_of, match_instrument, weekend_refresh_bar_size, weekend_window,
    weekend_window_for,
};
use kw_core::{BarSize, Instrument};

use crate::cache::SeriesKey;
use crate::feed::{ib_duration, seconds_allowed};
use crate::hub::Hub;
use crate::ib::{HistoryRequest, Session};
use crate::quotes::QUIET;
use crate::select::InstrumentSpec;
use crate::year_open;

/// Takt des Threads ohne Befehle.
pub const TICK: Duration = Duration::from_millis(500);
/// Nach einem Fehler kommt eine Reihe so viel später wieder dran.
pub const RETRY: Duration = Duration::from_secs(600);
/// Kurze Wartezeit, wenn eine Wochenend-Auffrischung wegen eines laufenden
/// Streams oder gleichzeitigen Backfills übersprungen wurde und noch kein
/// Freitagsanker vorliegt.
pub const WEEKEND_SKIP_RETRY: Duration = Duration::from_secs(30);
/// Abstand, in dem der Thread ohne Verbindung nach einer fragt.
pub const RECONNECT: Duration = Duration::from_secs(2);
/// Kerzengrößen, aus denen ein gültiger IB-Freitagsschluss für das Wochenende
/// gelesen werden kann (alle außer `1W`).
const ANCHOR_SIZES: [BarSize; 7] = [
    BarSize::M1,
    BarSize::M5,
    BarSize::M15,
    BarSize::M30,
    BarSize::H1,
    BarSize::H4,
    BarSize::D1,
];

pub mod market;

enum Command {
    Market(Vec<crate::quotes::Listed>, market::Needs),
    Wanted(Vec<InstrumentSpec>, Vec<BarSize>),
    YearOpens(Vec<(Instrument, i16)>),
    ExtendedHours(bool),
    Weekend {
        enabled: bool,
        specs: Vec<InstrumentSpec>,
        active_coins: Vec<String>,
    },
    Close,
}

/// Der Thread des Vorladens.
pub struct Prefetcher {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Prefetcher {
    pub fn start(hub: Arc<Hub>) -> std::io::Result<Prefetcher> {
        Prefetcher::start_with_notify(hub, |_| {})
    }

    /// Wie [`Self::start`], ruft aber `on_updated(con_id)` nach jeder
    /// erfolgreich gespeicherten Cache-Reihe (`!= 1W`) auf, damit der
    /// Wochenend-Worker gezielt nur die betroffene Watchlist-Zeile ohne
    /// Wartezeit nachlädt.
    pub fn start_with_notify(
        hub: Arc<Hub>,
        on_updated: impl Fn(i64) + Send + 'static,
    ) -> std::io::Result<Prefetcher> {
        Prefetcher::start_with(hub, on_updated, |_| {})
    }

    /// Wie [`Self::start_with_notify`], dazu `on_year_open(con_id)` nach
    /// jeder neu gemerkten Jahreseröffnung ([`Hub::year_open`]).
    pub fn start_with(
        hub: Arc<Hub>,
        on_updated: impl Fn(i64) + Send + 'static,
        on_year_open: impl Fn(i64) + Send + 'static,
    ) -> std::io::Result<Prefetcher> {
        Self::start_with_market(hub, on_updated, on_year_open, |_| {})
    }

    pub fn start_with_market(
        hub: Arc<Hub>,
        on_updated: impl Fn(i64) + Send + 'static,
        on_year_open: impl Fn(i64) + Send + 'static,
        on_market: impl Fn(market::Update) + Send + 'static,
    ) -> std::io::Result<Prefetcher> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-vorladen".into())
            .spawn(move || run(hub, rx, on_updated, on_year_open, on_market))?;
        Ok(Prefetcher {
            commands,
            thread: Some(thread),
        })
    }

    pub fn market(&self, list: Vec<crate::quotes::Listed>, needs: market::Needs) {
        let _ = self.commands.send(Command::Market(list, needs));
    }

    /// Neue Wunschliste: Symbole (Reihenfolge der Watchlist) und
    /// Kerzengrößen (Reihenfolge der Fenster).
    pub fn set_wanted(&self, specs: Vec<InstrumentSpec>, sizes: Vec<BarSize>) {
        let _ = self.commands.send(Command::Wanted(specs, sizes));
    }

    /// Kontrakte der Charts mit Jahreseröffnung ([`crate::year_open`]), je
    /// mit dem Jahr der ersten Kerze ihrer Charts.
    pub fn set_year_opens(&self, instruments: Vec<(Instrument, i16)>) {
        let _ = self.commands.send(Command::YearOpens(instruments));
    }

    /// Vor-/Nachbörse (`ETH`) für das Vorladen von Intraday-Aktienreihen.
    pub fn set_extended_hours(&self, extended_hours: bool) {
        let _ = self.commands.send(Command::ExtendedHours(extended_hours));
    }

    /// Wochenend-Auffrischung: am Wochenende fehlende oder veraltete
    /// IB-Freitagsanker für Watchlist- und Depot-Symbole mit aktivem
    /// Hyperliquid-Pendant im Hintergrund aus der TWS nachladen.
    pub fn set_weekend(
        &self,
        enabled: bool,
        specs: Vec<InstrumentSpec>,
        active_coins: Vec<String>,
    ) {
        let _ = self.commands.send(Command::Weekend {
            enabled,
            specs,
            active_coins,
        });
    }

    /// Beendet den Thread, ohne zu warten; eine laufende Abfrage endet mit
    /// ihrer Frist.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for Prefetcher {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Nächste Reihe zum Vorladen: Symbole in Reihenfolge, je Symbol die
/// Kerzengrößen in Reihenfolge. `known` gibt das Instrument (ohne: noch
/// nicht aufgelöst, später), `skip` sagt, ob die Reihe wegfällt.
pub fn next_job(
    specs: &[InstrumentSpec],
    sizes: &[BarSize],
    known: impl Fn(&InstrumentSpec) -> Option<Instrument>,
    skip: impl FnMut(&SeriesKey) -> bool,
) -> Option<(Instrument, SeriesKey)> {
    next_job_for(specs, sizes, false, known, skip)
}

/// Wie [`next_job`], aber mit wahlweiser Vor-/Nachbörse (`extended_hours`) für
/// Intraday-Aktien (`1m`–`4h`).
pub fn next_job_for(
    specs: &[InstrumentSpec],
    sizes: &[BarSize],
    extended_hours: bool,
    known: impl Fn(&InstrumentSpec) -> Option<Instrument>,
    mut skip: impl FnMut(&SeriesKey) -> bool,
) -> Option<(Instrument, SeriesKey)> {
    next_series(specs, sizes, extended_hours, known, |_, key| skip(key))
}

fn next_series(
    specs: &[InstrumentSpec],
    sizes: &[BarSize],
    extended_hours: bool,
    known: impl Fn(&InstrumentSpec) -> Option<Instrument>,
    mut skip: impl FnMut(&Instrument, &SeriesKey) -> bool,
) -> Option<(Instrument, SeriesKey)> {
    for spec in specs {
        let Some(instrument) = known(spec) else {
            continue;
        };
        for &bar_size in sizes {
            let key = Hub::series_key_for(&instrument, bar_size, extended_hours);
            if !skip(&instrument, &key) {
                return Some((instrument, key));
            }
        }
    }
    None
}

/// Nächstes Watchlist-/Depot-Symbol, das im Wochenendfenster `wall` ein
/// aktives Hyperliquid-Pendant hat, aber noch keinen gültigen IB-Freitagsanker
/// im Cache besitzt. Prüft günstige Ausschlussgründe (`skip`) vor dem Lesen
/// von Cache-Kerzen (`has_anchor`). Die Ziel-Kerzengröße kommt aus
/// [`weekend_refresh_bar_size`] (`1h` normal, `5m` an verkürzten
/// Futures-Feiertagen).
pub fn next_weekend_job(
    specs: &[InstrumentSpec],
    active_coins: &[String],
    wall: Timestamp,
    known: impl Fn(&InstrumentSpec) -> Option<Instrument>,
    skip: impl FnMut(&Instrument, &SeriesKey, WeekendWindow) -> bool,
    has_anchor: impl FnMut(&Instrument, WeekendWindow) -> bool,
) -> Option<(Instrument, SeriesKey, WeekendWindow)> {
    weekend_job(specs, active_coins, wall, false, known, skip, has_anchor)
}

fn weekend_job(
    specs: &[InstrumentSpec],
    active_coins: &[String],
    wall: Timestamp,
    daily: bool,
    known: impl Fn(&InstrumentSpec) -> Option<Instrument>,
    mut skip: impl FnMut(&Instrument, &SeriesKey, WeekendWindow) -> bool,
    mut has_anchor: impl FnMut(&Instrument, WeekendWindow) -> bool,
) -> Option<(Instrument, SeriesKey, WeekendWindow)> {
    if active_coins.is_empty() {
        return None;
    }
    for spec in specs {
        let Some(instrument) = known(spec) else {
            continue;
        };
        let Some(window) = weekend_window(instrument.kind, &instrument.currency, wall) else {
            continue;
        };
        if match_instrument(&instrument, active_coins).is_none() {
            continue;
        }
        // Tageschart und Watchlist mit derselben Anfrage versorgen. Bei
        // Futures kann das Settlement vom letzten Kurs abweichen,
        // daher dort wie bisher den Intraday-Anker verwenden.
        let size = match weekend_refresh_bar_size(instrument.kind, window) {
            BarSize::H1 if daily && instrument.kind != kw_core::InstrumentKind::Future => {
                BarSize::D1
            }
            size => size,
        };
        let key = Hub::series_key(&instrument, size);
        if skip(&instrument, &key, window) {
            continue;
        }
        if has_anchor(&instrument, window) {
            continue;
        }
        return Some((instrument, key, window));
    }
    None
}

/// Prüft über die schlanke Endkerzen-Abfrage [`Hub::series_tail`] (ohne
/// Klonen ganzer Reihen im Speicher), ob `instrument` bereits einen gültigen
/// Freitagsanker im Cache besitzt; gibt bei Treffer `(Schlüssel, Epoche,
/// Revision)` zur Memoisierung zurück.
fn find_weekend_anchor(
    hub: &Hub,
    instrument: &Instrument,
    window: WeekendWindow,
) -> Option<(SeriesKey, u64, u64)> {
    let tz = instrument.exchange_time_zone().unwrap_or(TimeZone::UTC);
    for &bs in &ANCHOR_SIZES {
        let key = Hub::series_key(instrument, bs);
        let Some((last, saved_at, epoch, rev)) = hub.series_tail(&key) else {
            continue;
        };
        if anchor_time_of(
            &last,
            bs,
            instrument.kind,
            &instrument.currency,
            &tz,
            saved_at,
            window,
        )
        .is_some()
        {
            return Some((key, epoch, rev));
        }
    }
    None
}

/// Eine alte Datei allein genügt nicht. Beim Start auch ohne aktuelle
/// Handelszeiten einmal nachziehen. Im laufenden Betrieb nur bei Wechsel
/// der Sitzung, am Wochenende genügt die Abdeckung bis zum Schluss.
fn fresh_since(instrument: &Instrument, key: &SeriesKey, started: i64, wall: Timestamp) -> i64 {
    let extended = !key.use_rth() && instrument.supports_us_eth();
    if !instrument.is_early()
        && let Some(window) =
            weekend_window_for(instrument.kind, &instrument.currency, extended, wall)
    {
        return window.start;
    }
    let mut since = started.saturating_sub(300);
    if let Some(hours) = instrument.hours_for(extended) {
        for &(start, end) in hours.sessions() {
            if start > wall.as_second() {
                break;
            }
            since = since.max(if end <= wall.as_second() { end } else { start });
        }
    }
    since
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefreshOutcome {
    /// Neuer IB-Stand wurde in den Hub geschrieben.
    Stored,
    /// Ein Stream oder gleichzeitiger Schreibvorgang (z. B. Backfill) war schneller.
    Skipped,
    /// Delta-Überlapp reichte nicht aus oder wich ab: im nächsten regulären
    /// Hintergrund-Takt (`background_turn`) voll nachladen.
    NeedFull,
    /// Abfragefehler oder leere/unvollständige Voll-Antwort; bestehender Cache
    /// (sofern nicht nachweislich ungültig) bleibt unberührt.
    Failed,
}

/// `true`, wenn `mismatch` eine nachweisliche Änderung einer bestätigten
/// IB-Kerze belegt. Fehlt eine Überlappkerze nur in einer Antwort mit
/// abgewiesenen/fehlerhaften Kerzen (`rejected > 0`), ist der Befund
/// unentschieden und darf keinen guten Cache vorab löschen.
fn is_confirmed_mismatch(mismatch: &Mismatch, rejected: u32) -> bool {
    match mismatch {
        Mismatch::Changed { fresh: Some(_), .. } => true,
        Mismatch::Changed { fresh: None, .. } => rejected == 0,
        Mismatch::NothingToCheck | Mismatch::Refused(_) => false,
    }
}

/// Frischt eine reine IB-Reihe für Chart, Wochenendanker oder Marktübersicht auf:
/// bei vorhandenem Cache möglichst nur die kurze Lücke (`cache::plan` +
/// `cache::merge`), sonst voll (mit `force_full` nach einem Delta-Mismatch
/// auf einem eigenen `background_turn`). Vermischt niemals Hyperliquid-Daten.
/// - Bei nachweislich geänderter bestätigter Kerze (`is_confirmed_mismatch`)
///   wird der Cache sofort verworfen (`Hub::invalidate_series`), noch bevor
///   das volle Nachladen im nächsten Takt läuft (wie `feed.rs`).
/// - Eine leere Voll-Antwort überschreibt niemals einen vorhandenen Cache.
fn refresh_history(
    hub: &Hub,
    session: &mut Session,
    instrument: Instrument,
    key: SeriesKey,
    force_full: bool,
) -> RefreshOutcome {
    let (base, epoch, rev) = match hub.cached_series_versioned(&key) {
        Some((s, e, r)) => (Some(s), e, r),
        None => (None, hub.epoch(&key), hub.series_revision(&key)),
    };
    let started = Instant::now();
    let plan = if force_full {
        Fetch::Full
    } else {
        cache::plan(
            base.as_ref(),
            Timestamp::now().as_second(),
            seconds_allowed(),
        )
    };
    let request = HistoryRequest {
        instrument: instrument.clone(),
        bar_size: key.bar_size,
        use_rth: key.use_rth(),
        duration: ib_duration(plan, key.bar_size),
        end: None,
    };
    let history = match plan {
        Fetch::Delta { .. } => session.history(&request),
        Fetch::Full => session.history_or_shorter(&request),
    };
    let history = match history {
        Ok(h) => h,
        Err(e) => {
            log::info!("Historienabgleich {key} ({}): {e}", instrument.local_symbol);
            return RefreshOutcome::Failed;
        }
    };
    let fetched_at = Timestamp::now().as_second();
    let (series, invalidated) = match (plan, base.as_ref()) {
        (Fetch::Delta { anchor, .. }, Some(cached)) => {
            match cache::merge(cached, anchor, history.span, history.series.bars()) {
                Ok(merged) => (
                    CachedSeries::of(&merged.series, merged.verified)
                        .with_saved_at(Some(fetched_at)),
                    false,
                ),
                Err(mismatch) => {
                    // Bestätigte Kerze nachweislich geändert: Cache sofort
                    // verwerfen (wie `feed.rs`), aber Voll-Retry erst im
                    // nächsten gemeinsamen Hintergrund-Takt senden.
                    if is_confirmed_mismatch(&mismatch, history.rejected) {
                        log::warn!(
                            "Historienabgleich {key}: Cache verworfen ({mismatch}), lade im nächsten Takt voll"
                        );
                        if hub.invalidate_series(&key, epoch, rev).is_none() {
                            return RefreshOutcome::Skipped;
                        }
                    } else {
                        log::warn!(
                            "Historienabgleich {key}: {mismatch} ({} abgewiesen), lade im nächsten Takt voll",
                            history.rejected
                        );
                    }
                    return RefreshOutcome::NeedFull;
                }
            }
        }
        (Fetch::Full, Some(cached)) => {
            let bars = history.series.bars().to_vec();
            if bars.is_empty() {
                log::warn!(
                    "Historienabgleich {key} ({}): keine nutzbaren Kerzen, behalte Cache",
                    instrument.local_symbol
                );
                return RefreshOutcome::Failed;
            }
            let invalidated = match cache::agrees(cached, &bars) {
                Ok(()) => false,
                Err(mismatch) if is_confirmed_mismatch(&mismatch, history.rejected) => true,
                Err(mismatch) => {
                    log::warn!(
                        "Historienabgleich {key} ({}): unklare Abweichung bei {} abgewiesenen Kerzen ({mismatch}), behalte Cache",
                        instrument.local_symbol,
                        history.rejected
                    );
                    return RefreshOutcome::Failed;
                }
            };
            let verified = bars.last().map_or(i64::MIN, |b| b.time);
            let Ok(s) = CachedSeries::new(key.bar_size, bars, verified) else {
                return RefreshOutcome::Failed;
            };
            (s.with_saved_at(Some(fetched_at)), invalidated)
        }
        (_, None) => {
            let bars = history.series.bars().to_vec();
            if bars.is_empty() {
                log::info!(
                    "Historienabgleich {key} ({}): noch keine Kerzen",
                    instrument.local_symbol
                );
                return RefreshOutcome::Failed;
            }
            let verified = bars.last().map_or(i64::MIN, |b| b.time);
            let Ok(s) = CachedSeries::new(key.bar_size, bars, verified) else {
                return RefreshOutcome::Failed;
            };
            (s.with_saved_at(Some(fetched_at)), false)
        }
    };
    let count = series.bars().len();
    let stored = if base.is_some() {
        hub.refresh_series(&key, series, epoch, rev, invalidated)
    } else {
        hub.adopt_series(&key, series, epoch)
    };
    if stored {
        log::info!(
            "Historienabgleich {key} ({}): {count} Kerzen in {} ms",
            instrument.local_symbol,
            started.elapsed().as_millis()
        );
        RefreshOutcome::Stored
    } else {
        log::info!(
            "Historienabgleich {key} ({}): übersprungen (Stream aktiv oder neuerer Stand)",
            instrument.local_symbol
        );
        RefreshOutcome::Skipped
    }
}

fn run(
    hub: Arc<Hub>,
    rx: Receiver<Command>,
    on_updated: impl Fn(i64),
    on_year_open: impl Fn(i64),
    on_market: impl Fn(market::Update),
) {
    let mut market = market::Queue::default();
    let mut specs: Vec<InstrumentSpec> = Vec::new();
    let mut year_targets: Vec<(Instrument, i16)> = Vec::new();
    let mut year_retry: HashMap<i64, Instant> = HashMap::new();
    // Zuletzt bedient, je Kontrakt: Bei gleicher Dringlichkeit kommt der am
    // längsten wartende dran.
    let mut year_served: HashMap<i64, Instant> = HashMap::new();
    let mut sizes: Vec<BarSize> = Vec::new();
    let mut extended_hours = false;
    let mut weekend_enabled = false;
    let mut weekend_specs: Vec<InstrumentSpec> = Vec::new();
    let mut active_coins: Vec<String> = Vec::new();
    let mut conn: Option<Session> = None;
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let started = Timestamp::now().as_second();
    // Einmal je Epoche und Sitzungswechsel prüfen, auch bei mehr Reihen
    // als im Speicher Platz haben.
    let mut done: HashMap<SeriesKey, (u64, i64)> = HashMap::new();
    // Memoisierte verifizierte Freitagsanker je `con_id`: verhindert im
    // Leerlauf wiederholtes Durchsuchen der Cache-Reihen.
    let mut weekend_anchored: HashMap<i64, (WeekendWindow, SeriesKey, u64, u64)> = HashMap::new();
    // Reihen, deren Delta-Überlapp nicht reichte und die im nächsten
    // Hintergrund-Takt einmal voll nachladen.
    let mut force_full_keys: HashSet<SeriesKey> = HashSet::new();
    let mut retry: HashMap<SeriesKey, Instant> = HashMap::new();
    'run: loop {
        let mut command = match rx.recv_timeout(TICK) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        while let Some(c) = command.take().or_else(|| rx.try_recv().ok()) {
            match c {
                Command::Market(list, needs) => market.set(list, needs),
                Command::Close => break 'run,
                Command::Wanted(s, z) => {
                    specs = s;
                    sizes = z;
                }
                Command::YearOpens(targets) => {
                    year_targets = targets;
                }
                Command::ExtendedHours(on) => {
                    extended_hours = on;
                }
                Command::Weekend {
                    enabled,
                    specs: wspecs,
                    active_coins: coins,
                } => {
                    weekend_enabled = enabled;
                    weekend_specs = wspecs;
                    active_coins = coins;
                }
            }
        }
        let has_regular = !specs.is_empty() && !sizes.is_empty();
        let has_weekend = weekend_enabled && !weekend_specs.is_empty() && !active_coins.is_empty();
        let has_year = !year_targets.is_empty();
        if (!has_regular && !has_weekend && !has_year && market.idle()) || !hub.has_cache() {
            continue;
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            conn = None;
        }
        let Some(session) = conn.as_mut() else {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Vorladen: an Verbindung {}", joined.link);
                        conn = Some(joined.session);
                        joining = None;
                    }
                    Some(Err(_)) => {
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
            continue;
        };
        // Charts gehen vor, und der gemeinsame Hintergrund-Takt schützt die TWS
        // (START_QUIET + BACKGROUND_GAP über Vorladen, Optionen und Depot-Kurse).
        if session.idle().is_some_and(|d| d < QUIET) || !session.background_ready() {
            continue;
        }
        // Jahreseröffnungen zuerst: Sie fehlen in einem offenen Chart. Erst
        // das laufende Jahr aller Charts, dann reihum die vergangenen
        // ([`year_open::urgency`]). Den Takt nimmt der Schritt je Abfrage
        // selbst.
        let wall = Timestamp::now().as_second();
        if let Some((instrument, from)) = year_targets
            .iter()
            .filter(|(i, _)| !year_retry.get(&i.con_id).is_some_and(|&t| now < t))
            .filter_map(|(i, from)| {
                let urgency = year_open::urgency(&hub, i, *from, wall)?;
                Some((urgency, year_served.get(&i.con_id).copied(), (i, *from)))
            })
            .min_by_key(|(urgency, served, _)| (*urgency, *served))
            .map(|(_, _, (i, from))| (i.clone(), from))
        {
            year_served.insert(instrument.con_id, Instant::now());
            match year_open::step(&hub, session, &instrument, from, wall) {
                Ok(true) => on_year_open(instrument.con_id),
                Ok(false) => {}
                Err(e) => {
                    log::info!("Jahreseröffnung: {e}");
                    year_retry.insert(instrument.con_id, Instant::now() + RETRY);
                }
            }
            continue;
        }
        // Am Wochenende fehlende IB-Freitagsanker zuerst auffrischen, damit
        // Watchlist und Depot ohne einzelnes Anklicken Hyperliquid-Kurse zeigen.
        if has_weekend {
            let wall = Timestamp::now();
            let mut newly_anchored = Vec::new();
            let job = weekend_job(
                &weekend_specs,
                &active_coins,
                wall,
                sizes.contains(&BarSize::D1),
                |spec| hub.instrument(spec, None),
                |inst, key, win| {
                    if let Some(&(m_win, m_key, m_ep, m_rev)) = weekend_anchored.get(&inst.con_id)
                        && m_win == win
                        && hub.epoch(&m_key) == m_ep
                        && hub.series_revision(&m_key) == m_rev
                    {
                        return true;
                    }
                    retry.get(key).is_some_and(|&t| now < t) || hub.streaming(key)
                },
                |inst, win| {
                    if let Some((ak, ep, rv)) = find_weekend_anchor(&hub, inst, win) {
                        newly_anchored.push((inst.con_id, (win, ak, ep, rv)));
                        true
                    } else {
                        false
                    }
                },
            );
            weekend_anchored.extend(newly_anchored);
            if let Some((instrument, key, window)) = job {
                if !session.background_turn_when_quiet(QUIET) {
                    continue;
                }
                let force_full = force_full_keys.remove(&key);
                let outcome = refresh_history(&hub, session, instrument.clone(), key, force_full);
                if outcome == RefreshOutcome::NeedFull {
                    force_full_keys.insert(key);
                    continue;
                }
                if outcome == RefreshOutcome::Stored {
                    on_updated(key.con_id);
                }
                if let Some((ak, ep, rv)) = find_weekend_anchor(&hub, &instrument, window) {
                    weekend_anchored.insert(instrument.con_id, (window, ak, ep, rv));
                } else {
                    let wait = match outcome {
                        RefreshOutcome::Skipped => WEEKEND_SKIP_RETRY,
                        RefreshOutcome::Stored | RefreshOutcome::Failed => RETRY,
                        RefreshOutcome::NeedFull => unreachable!(),
                    };
                    retry.insert(key, Instant::now() + wait);
                }
                continue;
            }
        }
        if market.step(&hub, session, &on_market) {
            continue;
        }
        if !has_regular {
            continue;
        }
        let stamp = Timestamp::now();
        let job = next_series(
            &specs,
            &sizes,
            extended_hours,
            |spec| hub.instrument(spec, None),
            |inst, key| {
                let epoch = hub.epoch(key);
                let since = fresh_since(inst, key, started, stamp);
                if done
                    .get(key)
                    .is_some_and(|&(ep, at)| ep == epoch && at >= since)
                    || retry.get(key).is_some_and(|&t| now < t)
                {
                    return true;
                }
                // Ein Stream lädt sie: jetzt nicht, aber nicht erledigt; er
                // kann vor seinem Snapshot enden (Gemini Schneller R1).
                if hub.streaming(key) {
                    return true;
                }
                if !force_full_keys.contains(key)
                    && let Some((_, Some(at), ep, _)) = hub.series_tail(key)
                    && (since..=stamp.as_second()).contains(&at)
                {
                    done.insert(*key, (ep, at));
                    return true;
                }
                false
            },
        );
        let Some((instrument, key)) = job else {
            continue;
        };
        if !session.background_turn_when_quiet(QUIET) {
            continue;
        }
        let epoch = hub.epoch(&key);
        let force = force_full_keys.remove(&key);
        match refresh_history(&hub, session, instrument, key, force) {
            RefreshOutcome::Stored => {
                done.insert(key, (epoch, stamp.as_second()));
                if key.bar_size != BarSize::W1 {
                    on_updated(key.con_id);
                }
            }
            RefreshOutcome::Skipped => {}
            RefreshOutcome::NeedFull => {
                force_full_keys.insert(key);
            }
            RefreshOutcome::Failed => {
                retry.insert(key, Instant::now() + RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::InstrumentKind;

    fn stock(con_id: i64, symbol: &str) -> Instrument {
        Instrument {
            con_id,
            kind: InstrumentKind::Stock,
            symbol: symbol.into(),
            local_symbol: symbol.into(),
            exchange: "SMART".into(),
            primary_exchange: Some("ARCA".into()),
            trading_class: symbol.into(),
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

    #[test]
    fn prefetching_waits_a_quiet_second_and_shares_the_turn() {
        use crate::throttle::{BACKGROUND_GAP, START_QUIET, Throttle};
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.connected(t0);
        // Ein Chart wechselt: Auflösen und Stream kurz nacheinander. Das
        // Vorladen wartet, bis die Bremse QUIET (1 s) frei war.
        let wave = t0 + START_QUIET;
        th.record(wave, "contract:SPY:STK:SMART");
        th.record(wave + Duration::from_millis(300), "stream:1:5m:true:2 D");
        let ms = |n: u64| wave + Duration::from_millis(n);
        assert!(!th.background_turn_when_quiet(ms(1_299), QUIET));
        assert!(th.background_turn_when_quiet(ms(1_300), QUIET));
        // Ein anderer Hintergrund-Thread im selben Augenblick bekommt den
        // Takt nicht, auch bei Ruhe.
        assert!(!th.background_turn_when_quiet(ms(1_300), QUIET));
        assert!(th.background_turn_when_quiet(ms(1_300) + BACKGROUND_GAP, QUIET));
    }

    #[test]
    fn jobs_follow_the_list_and_skip_unknown_and_present_series() {
        let specs = [
            InstrumentSpec::parse("AAA", None),
            InstrumentSpec::parse("BBB", None),
            InstrumentSpec::parse("CCC", None),
        ];
        let sizes = [BarSize::H1, BarSize::M5];
        // AAA ist noch nicht aufgelöst.
        let known = |spec: &InstrumentSpec| match spec {
            InstrumentSpec::Stock { symbol, .. } if symbol == "BBB" => Some(stock(2, "BBB")),
            InstrumentSpec::Stock { symbol, .. } if symbol == "CCC" => Some(stock(3, "CCC")),
            _ => None,
        };
        let key = |con_id, bar_size| SeriesKey {
            con_id,
            bar_size,
            hours: crate::cache::SeriesHours::Regular,
            continuous: false,
        };
        let job = next_job(&specs, &sizes, known, |_| false).unwrap();
        assert_eq!(job.1, key(2, BarSize::H1));
        // BBB 1h hat schon einen Stand: als Nächstes BBB 5m, dann CCC.
        let present = [key(2, BarSize::H1)];
        let job = next_job(&specs, &sizes, known, |k| present.contains(k)).unwrap();
        assert_eq!(job.1, key(2, BarSize::M5));
        let present = [key(2, BarSize::H1), key(2, BarSize::M5)];
        let job = next_job(&specs, &sizes, known, |k| present.contains(k)).unwrap();
        assert_eq!(job.0.con_id, 3);
        assert_eq!(job.1, key(3, BarSize::H1));
        assert!(next_job(&specs, &sizes, known, |_| true).is_none());
        assert!(next_job(&specs, &[], known, |_| false).is_none());
    }

    #[test]
    fn next_job_for_uses_eth_only_on_intraday_stocks() {
        let specs = [InstrumentSpec::parse("AAA", None)];
        let sizes = [BarSize::H1, BarSize::D1];
        let known = |_: &InstrumentSpec| Some(stock(1, "AAA"));
        let (_, intraday) = next_job_for(&specs, &sizes, true, known, |_| false).unwrap();
        assert!(
            !intraday.use_rth(),
            "Intraday-Aktie mit ETH nutzt volle Zeit"
        );
        let (_, daily) = next_job_for(&specs, &sizes, true, known, |k| *k == intraday).unwrap();
        assert!(
            daily.use_rth(),
            "Tageskerzen bleiben bei regulärer Handelszeit"
        );
    }

    #[test]
    fn an_old_daily_cache_needs_a_refresh_even_with_an_hourly_anchor() {
        let inst = stock(1, "NVDA");
        let day = Hub::series_key(&inst, BarSize::D1);
        let mon: Timestamp = "2026-12-28T12:43:00Z".parse().unwrap();
        let close = "2026-12-24T18:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(fresh_since(&inst, &day, mon.as_second(), mon), close);
        let intraday = Hub::series_key_for(&inst, BarSize::M5, true);
        assert!(fresh_since(&inst, &intraday, mon.as_second(), mon) > close);

        let specs = [InstrumentSpec::parse("NVDA", None)];
        let job = weekend_job(
            &specs,
            &["xyz:NVDA".into()],
            mon,
            true,
            |_| Some(inst.clone()),
            |_, _, _| false,
            |_, _| false,
        )
        .unwrap();
        assert_eq!(job.1, day, "fehlender Anker und Chart in einer Anfrage");
    }

    #[test]
    fn premarket_refresh_follows_the_selected_ib_session() {
        let mut inst = stock(1, "NVDA");
        let zone = inst.exchange_time_zone().unwrap();
        inst.trading_hours =
            Some(kw_core::MarketHours::parse(&["20261229:0400-2000"], &zone).unwrap());
        inst.liquid_hours =
            Some(kw_core::MarketHours::parse(&["20261229:0930-1600"], &zone).unwrap());
        let start = "2026-12-29T08:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let pre = "2026-12-29T09:15:00Z".parse::<Timestamp>().unwrap();
        let eth = Hub::series_key_for(&inst, BarSize::M5, true);
        let rth = Hub::series_key_for(&inst, BarSize::M5, false);
        assert_eq!(fresh_since(&inst, &eth, start, pre), pre.as_second() - 900);
        assert!(fresh_since(&inst, &rth, start, pre) < start);
    }

    #[test]
    fn weekend_jobs_pick_only_hl_matched_symbols_missing_friday_anchor() {
        let sat: Timestamp = "2026-12-05T15:00:00Z".parse().unwrap();
        let tue: Timestamp = "2026-12-08T15:00:00Z".parse().unwrap();
        let active_coins = vec![
            "BTC".to_owned(),
            "xyz:SP500".to_owned(),
            "xyz:ANT".to_owned(),
        ];
        let specs = [
            InstrumentSpec::parse("USHY", None),
            InstrumentSpec::parse("SPY", None),
            InstrumentSpec::parse("IBIT", None),
            InstrumentSpec::parse("ANT", None),
        ];
        let known = |spec: &InstrumentSpec| match spec {
            InstrumentSpec::Stock { symbol, .. } if symbol == "USHY" => Some(stock(1, "USHY")),
            InstrumentSpec::Stock { symbol, .. } if symbol == "SPY" => Some(stock(2, "SPY")),
            InstrumentSpec::Stock { symbol, .. } if symbol == "IBIT" => Some(stock(3, "IBIT")),
            InstrumentSpec::Stock { symbol, .. } if symbol == "ANT" => Some(stock(4, "ANT")),
            _ => None,
        };
        // Unter der Woche: keine Wochenend-Auffrischung.
        assert!(
            next_weekend_job(
                &specs,
                &active_coins,
                tue,
                known,
                |_, _, _| false,
                |_, _| false,
            )
            .is_none()
        );
        // USHY hat kein HL-Pendant → übersprungen; SPY kommt zuerst.
        let (inst, key, _) = next_weekend_job(
            &specs,
            &active_coins,
            sat,
            known,
            |_, _, _| false,
            |_, _| false,
        )
        .unwrap();
        assert_eq!(inst.symbol, "SPY");
        assert_eq!(key.bar_size, BarSize::H1);
        assert!(key.use_rth());
        // Hat SPY schon einen gültigen Anker, kommt IBIT dran (BTC-Proxy).
        let (inst, _, _) = next_weekend_job(
            &specs,
            &active_coins,
            sat,
            known,
            |_, _, _| false,
            |i, _| i.symbol == "SPY",
        )
        .unwrap();
        assert_eq!(inst.symbol, "IBIT");
        // Haben SPY und IBIT Anker, kommt ANT (xyz:ANT) dran.
        let (inst, _, _) = next_weekend_job(
            &specs,
            &active_coins,
            sat,
            known,
            |_, _, _| false,
            |i, _| i.symbol == "SPY" || i.symbol == "IBIT",
        )
        .unwrap();
        assert_eq!(inst.symbol, "ANT");

        // `skip` läuft vor `has_anchor`: übersprungene Symbole lesen keinen Cache.
        let mut anchor_probes = 0usize;
        assert!(
            next_weekend_job(
                &specs,
                &active_coins,
                sat,
                known,
                |_, _, _| true,
                |_, _| {
                    anchor_probes += 1;
                    false
                },
            )
            .is_none()
        );
        assert_eq!(anchor_probes, 0);

        // Verkürzter Futures-Feiertag (Black Friday 2026-11-27): Future fragt 5m an.
        let bf_sat: Timestamp = "2026-11-28T15:00:00Z".parse().unwrap();
        let es = Instrument {
            con_id: 99,
            kind: InstrumentKind::Future,
            symbol: "ES".into(),
            local_symbol: "ESZ6".into(),
            exchange: "CME".into(),
            primary_exchange: None,
            trading_class: "ES".into(),
            currency: "USD".into(),
            multiplier: Some(50.0),
            min_tick: 0.25,
            time_zone: "America/Chicago".into(),
            contract_month: Some("202612".into()),
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        };
        let fut_specs = [InstrumentSpec::parse("ES", None)];
        let (_, fut_key, _) = next_weekend_job(
            &fut_specs,
            &active_coins,
            bf_sat,
            |_| Some(es.clone()),
            |_, _, _| false,
            |_, _| false,
        )
        .unwrap();
        assert_eq!(fut_key.bar_size, BarSize::M5);
        assert!(!fut_key.use_rth());
    }

    #[test]
    fn confirmed_mismatch_ignores_missing_bars_when_response_had_rejections() {
        let bar = kw_core::Bar {
            time: 1_796_000_000,
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 0.0,
        };
        let other = kw_core::Bar {
            close: 50.25,
            ..bar
        };
        // Abweichende OHLC-Werte belegen immer eine echte Änderung.
        assert!(is_confirmed_mismatch(
            &Mismatch::Changed {
                cached: bar,
                fresh: Some(other),
            },
            3
        ));
        // Fehlende Kerze ohne Abweisungen ist eine bestätigte Änderung;
        // mit abgewiesenen Kerzen in der Antwort dagegen unentschieden.
        assert!(is_confirmed_mismatch(
            &Mismatch::Changed {
                cached: bar,
                fresh: None,
            },
            0
        ));
        assert!(!is_confirmed_mismatch(
            &Mismatch::Changed {
                cached: bar,
                fresh: None,
            },
            1
        ));
        assert!(!is_confirmed_mismatch(&Mismatch::NothingToCheck, 0));
    }
}
