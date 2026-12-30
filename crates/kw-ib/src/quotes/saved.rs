//! Letzter empfangener IB-Kurs je Kontrakt der eigenen Watchlist.
//! Getrennt von Kerzen, Abozustand, Alarm-Ticks und Depot.

use super::{Entry, Hub, Listed, Quote};
use crate::cache::SERIES_MAX_AGE;
use crate::local::write_atomic;
use jiff::Timestamp;
use kw_core::{BarSize, Instrument};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const VERSION: u32 = 1;
const WRITE_GAP: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Price {
    at: i64,
    value: f64,
    delayed: bool,
    last: bool,
}

impl Price {
    fn valid(&self, now: i64) -> bool {
        self.value.is_finite()
            && self.value > 0.0
            && self.at <= now
            && now.saturating_sub(self.at) <= SERIES_MAX_AGE.as_secs() as i64
    }

    fn quote(self) -> Quote {
        Quote {
            last: self.last.then_some(self.value),
            close: (!self.last).then_some(self.value),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    prices: BTreeMap<i64, Price>,
}

#[derive(Default)]
struct State {
    prices: BTreeMap<i64, Price>,
    dirty: bool,
    written: Option<Instant>,
}

/// Ein Schreiber im Kurs-Thread. Beim Beenden sichert das Fenster den
/// letzten Stand unter derselben Sperre, ohne auf IB warten zu müssen.
pub(super) struct Store {
    path: Option<PathBuf>,
    state: Mutex<State>,
}

pub(super) struct Preview {
    pub con_id: i64,
    pub min_tick: f64,
    pub quote: Quote,
    pub delayed: bool,
}

impl Store {
    pub fn new(hub: &Hub) -> Self {
        Self {
            path: hub.cache_dir().map(|dir| dir.join("kurse.json")),
            state: Mutex::default(),
        }
    }

    pub fn load(&self) {
        let Some(path) = &self.path else { return };
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                log::warn!("Gespeicherte Kurse nicht lesbar: {e}");
                return;
            }
        };
        match serde_json::from_slice::<File>(&bytes) {
            Ok(mut file) if file.version == VERSION => {
                let now = Timestamp::now().as_second();
                file.prices.retain(|id, p| *id > 0 && p.valid(now));
                self.state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .prices = file.prices;
            }
            _ => log::warn!("Unbekanntes oder defektes Kursformat in kurse.json"),
        }
    }

    pub fn preview(&self, hub: &Hub, listed: &Listed) -> Option<Preview> {
        if listed.background {
            return None;
        }
        let instrument = hub.display_instrument(&listed.spec, None)?;
        let saved = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .prices
            .get(&instrument.con_id)
            .copied();
        let price = newest_bar(hub, &instrument, saved)?;
        Some(Preview {
            con_id: instrument.con_id,
            min_tick: instrument.min_tick,
            quote: price.quote(),
            delayed: price.delayed,
        })
    }

    /// Nur der Kurs-Thread ruft diese Methode für frische IB-Daten auf.
    pub fn remember(&self, entry: &mut Entry, at: i64) {
        let Some(i) = &entry.instrument else { return };
        let Some(value) = entry.quote.last.or(entry.quote.close) else {
            return;
        };
        if self.path.is_none()
            || entry.background
            || entry.renew
            || entry.status != super::QuoteStatus::Live
        {
            return;
        }
        let price = Price {
            at,
            value,
            delayed: entry.delayed,
            last: entry.quote.last.is_some(),
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        // Ein neuer Vortagsschluss allein ersetzt keinen letzten Handel.
        if !price.last && state.prices.get(&i.con_id).is_some_and(|p| p.last) {
            return;
        }
        state.prices.insert(i.con_id, price);
        state.dirty = true;
        entry.preview = Some(Preview {
            con_id: i.con_id,
            min_tick: i.min_tick,
            quote: price.quote(),
            delayed: price.delayed,
        });
    }

    pub fn flush(&self, force: bool) {
        let Some(path) = &self.path else { return };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.dirty || (!force && state.written.is_some_and(|t| t.elapsed() < WRITE_GAP)) {
            return;
        }
        state.written = Some(Instant::now());
        let file = File {
            version: VERSION,
            prices: state.prices.clone(),
        };
        match serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_atomic(path, &bytes))
        {
            Ok(()) => state.dirty = false,
            Err(e) => log::warn!("Kurse nicht gespeichert: {e}"),
        }
    }
}

/// Auch vor dem ersten Start mit Kursspeicher sind oft bereits Kerzen
/// vorhanden. Nie eine zurückgerechnete Futures-Reihe als Kurs verwenden.
fn newest_bar(hub: &Hub, instrument: &Instrument, mut best: Option<Price>) -> Option<Price> {
    for size in BarSize::ALL {
        let regular = Hub::series_key(instrument, size);
        let extended = Hub::series_key_for(instrument, size, true);
        for key in [Some(regular), (extended != regular).then_some(extended)]
            .into_iter()
            .flatten()
        {
            let Some((series, _)) = hub.preview_series(&key) else {
                continue;
            };
            let Some(bar) = series.bars().last() else {
                continue;
            };
            // Ein späterer Abruf einer alten Kerze macht ihren Schluss
            // nicht jünger als das Ende des Intervalls.
            let at = series
                .saved_at()
                .unwrap_or(bar.time)
                .min(bar.time.saturating_add(size.seconds()));
            if best.is_none_or(|p| p.at < at) {
                best = Some(Price {
                    value: bar.close,
                    at,
                    delayed: false,
                    last: false,
                });
            }
        }
    }
    best
}
