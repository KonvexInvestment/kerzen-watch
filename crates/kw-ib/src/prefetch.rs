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
//! - Je Reihe ohne Stand im Cache ([`Hub::has_series`]) und ohne Stream
//!   ([`Hub::streaming`]) eine einmalige Abfrage der Historie über die
//!   volle Länge ([`default_duration`], nach einem Zeitablauf kürzer:
//!   [`Session::history_or_shorter`]), eine zur Zeit und nur, wenn die
//!   Bremse [`QUIET`] lang frei war und der Hintergrund dran ist
//!   ([`Session::background_turn`]: erst 30 s nach dem Verbinden, dann
//!   höchstens alle 2,5 s): Charts gehen vor. Die Abfrage ist
//!   dieselbe wie die volle eines Charts, nur ohne `keepUpToDate`; IB nur
//!   lesend. Als erledigt gilt eine Reihe mit Stand je Epoche; verwirft der
//!   Hub sie, kommt sie wieder dran.
//! - Das Ergebnis übernimmt der Hub nur, wenn die Reihe dann noch keinen
//!   Stand hat, kein Stream sie lädt und ihre Epoche dieselbe ist
//!   ([`Hub::adopt_series`]). Der Chart, der sie später zeigt, fragt nur
//!   noch die Lücke ab und prüft dabei den Überlapp wie bei jedem Cache.
//! - Scheitert eine Reihe, kommt sie nach [`RETRY`] wieder dran.
//! - Ohne Cache (`--record`, kein Benutzerordner) lädt er nichts vor.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kw_core::cache::CachedSeries;
use kw_core::{BarSize, Instrument};

use crate::cache::SeriesKey;
use crate::hub::Hub;
use crate::ib::{HistoryRequest, Session, default_duration};
use crate::quotes::QUIET;
use crate::select::InstrumentSpec;
use crate::worker::use_rth;

/// Takt des Threads ohne Befehle.
pub const TICK: Duration = Duration::from_millis(500);
/// Nach einem Fehler kommt eine Reihe so viel später wieder dran.
pub const RETRY: Duration = Duration::from_secs(600);
/// Abstand, in dem der Thread ohne Verbindung nach einer fragt.
pub const RECONNECT: Duration = Duration::from_secs(2);

enum Command {
    Wanted(Vec<InstrumentSpec>, Vec<BarSize>),
    Close,
}

/// Der Thread des Vorladens.
pub struct Prefetcher {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Prefetcher {
    pub fn start(hub: Arc<Hub>) -> std::io::Result<Prefetcher> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-vorladen".into())
            .spawn(move || run(hub, rx))?;
        Ok(Prefetcher {
            commands,
            thread: Some(thread),
        })
    }

    /// Neue Wunschliste: Symbole (Reihenfolge der Watchlist) und
    /// Kerzengrößen (Reihenfolge der Fenster).
    pub fn set_wanted(&self, specs: Vec<InstrumentSpec>, sizes: Vec<BarSize>) {
        let _ = self.commands.send(Command::Wanted(specs, sizes));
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
    mut skip: impl FnMut(&SeriesKey) -> bool,
) -> Option<(Instrument, SeriesKey)> {
    for spec in specs {
        let Some(instrument) = known(spec) else {
            continue;
        };
        for &bar_size in sizes {
            let key = SeriesKey {
                con_id: instrument.con_id,
                bar_size,
                use_rth: use_rth(&instrument),
            };
            if !skip(&key) {
                return Some((instrument, key));
            }
        }
    }
    None
}

/// Lädt die Reihe `key` voll und gibt sie dem Hub.
fn fetch(hub: &Hub, session: &mut Session, instrument: Instrument, key: SeriesKey) -> bool {
    let epoch = hub.epoch(&key);
    let started = Instant::now();
    let request = HistoryRequest {
        instrument,
        bar_size: key.bar_size,
        use_rth: key.use_rth,
        duration: default_duration(key.bar_size),
        end: None,
    };
    let history = match session.history_or_shorter(&request) {
        Ok(h) => h,
        Err(e) => {
            log::info!("Vorladen {key}: {e}");
            return false;
        }
    };
    let bars = history.series.bars().to_vec();
    let count = bars.len();
    // Wie beim vollen Snapshot eines Streams: alles vor der letzten Kerze
    // ist bestätigt ([`crate::feed`]).
    let verified = bars.last().map_or(i64::MIN, |b| b.time);
    let series = match CachedSeries::new(key.bar_size, bars, verified) {
        Ok(s) => s.with_saved_at(Some(jiff::Timestamp::now().as_second())),
        Err(e) => {
            log::warn!("Vorladen {key}: {e}");
            return false;
        }
    };
    if hub.adopt_series(&key, series, epoch) {
        log::info!(
            "Vorladen {key}: {count} Kerzen in {} ms",
            started.elapsed().as_millis()
        );
    } else {
        log::info!("Vorladen {key}: nicht übernommen, die Reihe hat schon einen Stand");
    }
    true
}

fn run(hub: Arc<Hub>, rx: Receiver<Command>) {
    let mut specs: Vec<InstrumentSpec> = Vec::new();
    let mut sizes: Vec<BarSize> = Vec::new();
    let mut conn: Option<Session> = None;
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    // Reihen mit Stand, je Epoche: nicht mehr nachsehen. Gescheiterte: erst
    // wieder ab.
    let mut done: HashMap<SeriesKey, u64> = HashMap::new();
    let mut retry: HashMap<SeriesKey, Instant> = HashMap::new();
    'run: loop {
        let mut command = match rx.recv_timeout(TICK) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        while let Some(c) = command.take().or_else(|| rx.try_recv().ok()) {
            match c {
                Command::Close => break 'run,
                Command::Wanted(s, z) => {
                    specs = s;
                    sizes = z;
                }
            }
        }
        if specs.is_empty() || sizes.is_empty() || !hub.has_cache() {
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
        // Charts gehen vor: nur, wenn die Bremse eine Weile frei war.
        if session.idle().is_some_and(|d| d < QUIET) {
            continue;
        }
        let job = next_job(
            &specs,
            &sizes,
            |spec| hub.instrument(spec, None),
            |key| {
                let epoch = hub.epoch(key);
                if done.get(key) == Some(&epoch) || retry.get(key).is_some_and(|&t| now < t) {
                    return true;
                }
                // Ein Stream lädt sie: jetzt nicht, aber nicht erledigt; er
                // kann vor seinem Snapshot enden (Gemini Schneller R1).
                if hub.streaming(key) {
                    return true;
                }
                if hub.has_series(key) {
                    done.insert(*key, epoch);
                    return true;
                }
                false
            },
        );
        let Some((instrument, key)) = job else {
            continue;
        };
        if !session.background_turn() {
            continue;
        }
        let epoch = hub.epoch(&key);
        if fetch(&hub, session, instrument, key) {
            done.insert(key, epoch);
        } else {
            retry.insert(key, Instant::now() + RETRY);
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
        }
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
            use_rth: true,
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
}
