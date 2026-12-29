//! Gemeinsamer Hintergrund-Thread für den Wochenendhandel über Hyperliquid.
//!
//! Ein einziger Thread ([`WeekendWorker`]) bedient alle offenen Fenster und
//! die Watchlist:
//! - Unter der Woche (kein Chart und keine Watchlist-Zeile im Wochenendfenster)
//!   oder wenn ausgeschaltet bleibt er im Leerlauf ohne Verbindung, ohne
//!   Abfragen und ohne Plattenzugriffe.
//! - Im Wochenendfenster lädt er einmal `allPerpMetas` (aktive Coins ohne
//!   delistete), sucht je `(Coin, Ankerzeit)` einmal den 1m-Referenzpreis am
//!   Freitagsschluss, holt die Wochenendkerzen (`candleSnapshot`), schlägt
//!   Watchlist-Referenzen ohne offenen Chart im Hintergrund im IB-Plattencache
//!   nach und hält eine gemeinsame WebSocket-Verbindung (`candle` + `allMids`)
//!   mit `ping`-Takt.
//! - Nach Erstaufbau, Abo-Wechsel, Abriss oder Ruhezustand gleicht er die
//!   letzte Lücke per REST nach (`needs_resync`), sodass keine Kerzen zwischen
//!   Snapshot und WebSocket-Abo verloren gehen.
//! - Laufende WebSocket-Kerzen rechnen nur den betroffenen Eimer um
//!   ([`kw_core::weekend::transform_weekend_bucket`]), nie die gesamte Historie.
//! - Sobald IB nach dem Wochenende eine neue Kerze liefert oder das Fenster
//!   endet, sendet er [`WeekendEvent::ChartClear`] und trennt den WebSocket.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::weekend::{
    Anchor, MarketMatch, MatchKind, WeekendWindow, anchor_time_of, hl_interval, match_instrument,
    transform_weekend_bars, transform_weekend_bucket, weekend_refresh_bar_size, weekend_window,
    weekend_window_for,
};
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, Tick};

use crate::api::{HlError, InfoApi, MarketDataSource, WS_URL};
use crate::wire::{WsMessage, WsSub};
use crate::ws::WsConn;

mod preload;

/// Takt im Leerlauf (unter der Woche oder ausgeschaltet).
const IDLE_TICK: Duration = Duration::from_secs(2);
/// Takt im Wochenendbetrieb, solange kein WebSocket liest.
const ACTIVE_TICK: Duration = Duration::from_millis(250);
/// Gültigkeit der Marktliste aus `allPerpMetas`.
const META_TTL: Duration = Duration::from_secs(15 * 60);
/// Abstand, in dem fehlende oder gecachte Watchlist-Referenzen im Hintergrund
/// neu im IB-Plattencache geprüft werden (nimmt nachlaufendes Prefetching auf).
const CACHE_LOOKUP_TTL: Duration = Duration::from_secs(30);
/// Wartezeit nach einem Fehler beim Abruf von Marktliste, Anker oder Kerzen.
const FETCH_RETRY: Duration = Duration::from_secs(30);
/// Wartezeit nach einem fehlenden Anker (z. B. neu gelisteter Coin).
const ANCHOR_MISSING_RETRY: Duration = Duration::from_secs(60);
/// Abstand der `ping`-Lebenszeichen auf dem WebSocket.
const PING_EVERY: Duration = Duration::from_secs(30);
/// Stille auf dem WebSocket, ab der getrennt und neu verbunden wird.
const WS_SILENCE: Duration = Duration::from_secs(75);
/// Höchstens so oft gehen Watchlist-Kurse an die Fenster.
const EMIT_QUOTES_EVERY: Duration = Duration::from_millis(250);
/// Wartezeiten beim Neuaufbau des WebSockets.
const WS_BACKOFF: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];
/// Obergrenze des Anker-Caches im Speicher.
const MAX_CACHED_ANCHORS: usize = 256;

/// Ein offener Live-Chart, den der Worker am Wochenende begleitet.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartWatch {
    pub chart: u64,
    pub generation: u64,
    pub instrument: Instrument,
    pub bar_size: BarSize,
    /// Letzte IB-Kerze (aus Cache oder Snapshot); `None`, solange leer.
    pub last_ib_bar: Option<Bar>,
    /// Zeitpunkt (Unix-Sekunden), bis zu dem IB-Daten diese Reihe abdecken
    /// (Snapshot/Update oder `CachedSeries::saved_at`).
    pub ib_covered_at: Option<i64>,
    /// `true`, solange ein aktiver IB-Live-Stream läuft (deckt die laufende
    /// Wanduhrzeit ab, auch wenn nach Schluss kein neuer Tick mehr kommt).
    pub ib_live: bool,
    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen (`1m`–`4h`):
    /// das Wochenendfenster startet erst Fr 20:00 ET und endet Mo 04:00 ET.
    pub extended_hours: bool,
}

impl ChartWatch {
    fn covered_at(&self, wall: Timestamp) -> Option<i64> {
        if self.ib_live {
            Some(wall.as_second().max(self.ib_covered_at.unwrap_or(i64::MIN)))
        } else {
            self.ib_covered_at
        }
    }
}

/// Aufgelöstes IB-Instrument samt seiner letzten datierten IB-Kerze (`!= 1W`)
/// und dem Nachweis, bis wann IB-Daten sie abdecken.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRef {
    pub instrument: Instrument,
    pub bar: Bar,
    pub bar_size: BarSize,
    pub ib_covered_at: Option<i64>,
    pub ib_live: bool,
}

impl QuoteRef {
    fn covered_at(&self, wall: Timestamp) -> Option<i64> {
        if self.ib_live {
            Some(wall.as_second().max(self.ib_covered_at.unwrap_or(i64::MIN)))
        } else {
            self.ib_covered_at
        }
    }
}

/// Eine Zeile der Watchlist für den Wochenend-Worker.
///
/// Ein offener Chart liefert seine datierte IB-Kerze direkt mit (`open_pane`);
/// für reine Watchlist-Einträge ohne offenen Chart schlägt der Worker im
/// Hintergrund den IB-Plattencache nach (nie auf dem UI-Thread und nie über
/// undatierte `QuoteRow`-Kurse).
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteWatch {
    pub key: String,
    pub open_pane: Option<QuoteRef>,
}

/// Metadaten einer aktiven Wochenendüberlagerung für Titel und Statuskasten.
#[derive(Debug, Clone, PartialEq)]
pub struct WeekendInfo {
    pub coin: String,
    pub kind: MatchKind,
    pub anchor: Anchor,
    pub window: WeekendWindow,
    pub stale: bool,
}

/// Impliziter Wochenendkurs für eine Zeile der Watchlist.
#[derive(Debug, Clone, PartialEq)]
pub struct WeekendQuote {
    pub key: String,
    pub coin: String,
    pub price: f64,
    pub change_percent: f64,
    pub min_tick: f64,
    pub stale: bool,
}

/// Ereignisse vom [`WeekendWorker`] an die App.
#[derive(Debug, Clone, PartialEq)]
pub enum WeekendEvent {
    /// Vollständige implizite Wochenendkerzen ab dem Freitagsanker.
    ChartSnapshot {
        chart: u64,
        generation: u64,
        info: WeekendInfo,
        bars: Vec<Bar>,
    },
    /// Laufende Aktualisierung einer impliziten Wochenendkerze (Tail oder
    /// berichtigter früherer Eimer).
    ChartUpdate {
        chart: u64,
        generation: u64,
        bar: Bar,
        stale: bool,
    },
    /// Wochenendüberlagerung für diesen Chart beenden.
    ChartClear { chart: u64, generation: u64 },
    /// Implizite Wochenendkurse der Watchlist (leer außerhalb des Wochenendes).
    Quotes(Vec<WeekendQuote>),
    /// Geladene aktive Hyperliquid-Perps (`allPerpMetas`), etwa damit der
    /// IB-Vorlader am Wochenende gezielt passende Watchlist-Anker auffrischt.
    ActiveCoins(Vec<String>),
}

/// Hintergrund-Nachschlagen datierter IB-Referenzen aus dem Plattencache
/// (läuft nur im Worker-Thread und nur im Wochenendfenster).
pub trait QuoteCacheLookup: Send {
    fn lookup(&mut self, key: &str, wall: Timestamp) -> Option<QuoteRef>;

    /// Nachschlagen direkt über ein aufgelöstes Instrument (z. B. feiner
    /// `5m`-Feiertagsanker für einen groben `1h`-Futures-Chart am Black Friday).
    fn lookup_instrument(
        &mut self,
        _instrument: &Instrument,
        _wall: Timestamp,
    ) -> Option<QuoteRef> {
        None
    }
}

impl<F> QuoteCacheLookup for F
where
    F: FnMut(&str, Timestamp) -> Option<QuoteRef> + Send,
{
    fn lookup(&mut self, key: &str, wall: Timestamp) -> Option<QuoteRef> {
        self(key, wall)
    }
}

/// Leerer Cache-Nachschläger (z. B. in Unit-Tests).
#[derive(Default)]
pub struct NoCacheLookup;

impl QuoteCacheLookup for NoCacheLookup {
    fn lookup(&mut self, _key: &str, _wall: Timestamp) -> Option<QuoteRef> {
        None
    }
}

enum Command {
    Enabled(bool),
    Charts(Vec<ChartWatch>, Vec<(u64, u64)>),
    Quotes(Vec<QuoteWatch>),
    RefreshCacheFor { con_id: i64, keys: Vec<String> },
    Close,
}

/// Hintergrund-Thread für Hyperliquid-Wochenenddaten.
pub struct WeekendWorker {
    preload: preload::Shared,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl WeekendWorker {
    /// Startet den Thread. `lookup_cache` liest im Wochenendfenster bei Bedarf
    /// zwischengespeicherte IB-Referenzen off-thread; `emit` liefert Ereignisse
    /// an die Ereignisschleife (`false` beendet den Thread).
    pub fn start(
        enabled: bool,
        lookup_cache: impl QuoteCacheLookup + 'static,
        emit: impl FnMut(WeekendEvent) -> bool + Send + 'static,
    ) -> std::io::Result<WeekendWorker> {
        let (commands, rx) = mpsc::channel();
        let preload = preload::Shared::default();
        let cache = preload.clone();
        let thread = thread::Builder::new()
            .name("kw-hl-wochenende".into())
            .spawn(move || run(enabled, rx, lookup_cache, cache, emit))?;
        Ok(WeekendWorker {
            preload,
            commands,
            thread: Some(thread),
        })
    }

    /// Schaltet den Wochenendhandel ein oder aus.
    pub fn set_enabled(&self, enabled: bool) {
        if !enabled {
            *preload::lock(&self.preload) = preload::Cache::default();
        }
        let _ = self.commands.send(Command::Enabled(enabled));
    }

    /// Aktuelle Liste aller offenen Live-Charts.
    pub fn set_charts(&self, charts: Vec<ChartWatch>) {
        self.set_charts_with_previews(charts, |_| false);
    }

    /// Bereits laufende Watchlist-Kerzen für das erste Bild, noch vor dem
    /// nächsten WebSocket-Takt. Die normale Anmeldung bestätigt die Anzeige.
    pub fn set_charts_with_previews(
        &self,
        charts: Vec<ChartWatch>,
        needs_preview: impl Fn(&ChartWatch) -> bool,
    ) -> Vec<WeekendEvent> {
        let wall = Timestamp::now();
        let mut shown = Vec::new();
        let mut events = Vec::new();
        for watch in &charts {
            if needs_preview(watch)
                && let Some(event) = preload::preview(&self.preload, watch, wall)
            {
                shown.push((watch.chart, watch.generation));
                events.push(event);
            }
        }
        if self.commands.send(Command::Charts(charts, shown)).is_err() {
            events.clear();
        }
        events
    }

    /// Aktuelle Liste der Watchlist-Symbole (mit optionaler offener Chart-Kerze).
    pub fn set_quotes(&self, quotes: Vec<QuoteWatch>) {
        let _ = self.commands.send(Command::Quotes(quotes));
    }

    /// Verwirft gezielt nur den Feiertags-Chart-Anker von `con_id` und die
    /// genannten Watchlist-Schlüssel im lokalen Hintergrund-Cache, damit frisch
    /// von IB nachgeladene Freitagsanker ohne Neu-Lesen der gesamten Liste
    /// übernommen werden.
    pub fn refresh_cache_for(&self, con_id: i64, keys: Vec<String>) {
        let _ = self
            .commands
            .send(Command::RefreshCacheFor { con_id, keys });
    }

    /// Beendet den Thread, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for WeekendWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Eindeutige Kennung eines Chart-Ankers; ändert sich eines der Felder, wird
/// neu verankert und frisch geladen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChartSignature {
    con_id: i64,
    bar_size: BarSize,
    anchor_time: i64,
    ib_price_bits: u64,
    window: WeekendWindow,
}

impl ChartSignature {
    fn of(watch: &ChartWatch, anchor_time: i64, ib_price: f64, window: WeekendWindow) -> Self {
        ChartSignature {
            con_id: watch.instrument.con_id,
            bar_size: watch.bar_size,
            anchor_time,
            ib_price_bits: ib_price.to_bits(),
            window,
        }
    }
}

#[derive(Debug, Clone)]
enum AnchorCache {
    Found(f64),
    Missing(Instant),
}

struct ActiveChart {
    generation: u64,
    signature: ChartSignature,
    matched: MarketMatch,
    interval: &'static str,
    anchor: Anchor,
    window: WeekendWindow,
    last_ib_time: i64,
    decimals: u32,
    tz: TimeZone,
    bar_size: BarSize,
    /// Aufsteigend sortierte, deduplizierte Rohkerzen aus Hyperliquid.
    raw_hl_bars: Vec<Bar>,
    /// Zuletzt gemeldete implizite Kerzen je Eimer-Zeitstempel.
    emitted: HashMap<i64, Bar>,
    /// Zeitstempel der jüngsten gemeldeten Kerze (für `stale`-Hinweis).
    last_emitted_time: Option<i64>,
    stale: bool,
    /// Beginn einer offenen Lücke (Unix-Sekunden), ab der nach Abo/Wiederaufbau
    /// per REST nachgeladen werden muss. Bleibt bei fehlgeschlagenen Versuchen
    /// erhalten, damit eintreffende WS-Kerzen den Lückenanfang nicht verschieben.
    resync_from: Option<i64>,
}

impl ActiveChart {
    fn mark_resync(&mut self) {
        let start = self
            .raw_hl_bars
            .last()
            .map_or(self.window.start.max(self.anchor.time), |b| b.time);
        self.resync_from = Some(self.resync_from.map_or(start, |prev| prev.min(start)));
    }
}

/// Kernzustand des Workers, ohne Threads und ohne echte Netzwerkaufrufe testbar.
pub struct Engine<S: MarketDataSource, C: QuoteCacheLookup = NoCacheLookup> {
    source: S,
    preload: Option<preload::Shared>,
    cache_lookup: C,
    enabled: bool,
    charts: Vec<ChartWatch>,
    quotes: Vec<QuoteWatch>,
    /// Hintergrund-Cache für `QuoteWatch` ohne offenen Chart: `(Ergebnis, Stand)`.
    quote_cache: HashMap<String, (Option<QuoteRef>, Instant)>,
    /// Hintergrund-Cache für feine Feiertagsanker grober Futures-Charts je `con_id`.
    chart_anchor_cache: HashMap<i64, (Option<QuoteRef>, Instant)>,
    active_coins: Option<(Vec<String>, Instant)>,
    meta_retry_at: Option<Instant>,
    anchors: HashMap<(String, i64), AnchorCache>,
    chart_states: HashMap<u64, ActiveChart>,
    chart_retry: HashMap<(u64, u64), Instant>,
    /// Gemerkte abgelehnte Basis-Prüfungen je Chart, um Log-Spam und
    /// Wiederholungen bei unveränderten Eingaben zu vermeiden.
    rejected_charts: HashMap<u64, (u64, ChartSignature, MarketMatch)>,
    mids: HashMap<String, f64>,
    mids_loaded: HashSet<Option<String>>,
    mids_retry: HashMap<Option<String>, Instant>,
    last_quotes: Vec<WeekendQuote>,
    last_quotes_emit: Option<Instant>,
    quotes_dirty: bool,
    ws_connected: bool,
    ws_subscribed: BTreeSet<WsSub>,
    ws_failures: usize,
    ws_retry_at: Option<Instant>,
}

impl<S: MarketDataSource> Engine<S, NoCacheLookup> {
    pub fn new(source: S, enabled: bool) -> Engine<S, NoCacheLookup> {
        Engine::with_cache(source, NoCacheLookup, enabled)
    }
}

impl<S: MarketDataSource, C: QuoteCacheLookup> Engine<S, C> {
    pub fn with_cache(source: S, cache_lookup: C, enabled: bool) -> Engine<S, C> {
        Engine {
            source,
            preload: None,
            cache_lookup,
            enabled,
            charts: Vec::new(),
            quotes: Vec::new(),
            quote_cache: HashMap::new(),
            chart_anchor_cache: HashMap::new(),
            active_coins: None,
            meta_retry_at: None,
            anchors: HashMap::new(),
            chart_states: HashMap::new(),
            chart_retry: HashMap::new(),
            rejected_charts: HashMap::new(),
            mids: HashMap::new(),
            mids_loaded: HashSet::new(),
            mids_retry: HashMap::new(),
            last_quotes: Vec::new(),
            last_quotes_emit: None,
            quotes_dirty: false,
            ws_connected: false,
            ws_subscribed: BTreeSet::new(),
            ws_failures: 0,
            ws_retry_at: None,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, events: &mut Vec<WeekendEvent>) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.clear_all(events);
        } else {
            self.quotes_dirty = true;
        }
    }

    pub fn set_charts(&mut self, charts: Vec<ChartWatch>, events: &mut Vec<WeekendEvent>) {
        let current: HashMap<u64, u64> = charts.iter().map(|c| (c.chart, c.generation)).collect();
        // Geschlossene oder umgeschaltete Charts entfernen (ohne Clear für alte Generation).
        self.chart_states
            .retain(|id, st| current.get(id) == Some(&st.generation));
        self.chart_retry
            .retain(|(id, g), _| current.get(id) == Some(g));
        self.rejected_charts
            .retain(|id, (g, _, _)| current.get(id) == Some(g));
        let con_ids: HashSet<i64> = charts.iter().map(|c| c.instrument.con_id).collect();
        self.chart_anchor_cache.retain(|id, _| con_ids.contains(id));
        if self.preload.is_some() {
            self.quotes_dirty = true;
        }
        self.charts = charts;
        let _ = events;
    }

    pub fn set_quotes(&mut self, quotes: Vec<QuoteWatch>) {
        if self.quotes != quotes {
            let keys: HashSet<&str> = quotes.iter().map(|q| q.key.as_str()).collect();
            self.quote_cache.retain(|k, _| keys.contains(k.as_str()));
            self.quotes = quotes;
            self.quotes_dirty = true;
        }
    }

    /// Entfernt gezielt nur `con_id` (Feiertags-Chart-Anker) und die
    /// betroffenen Watchlist-Schlüssel aus dem Zwischenspeicher, damit ein
    /// aktualisiertes Symbol sofort neu gelesen wird, ohne Plattenzugriffe für
    /// alle übrigen Zeilen auszulösen.
    pub fn refresh_cache_for(&mut self, con_id: i64, keys: &[String]) {
        self.chart_anchor_cache.remove(&con_id);
        let mut hit = false;
        for key in keys {
            if self.quote_cache.remove(key).is_some() || self.quotes.iter().any(|q| q.key == *key) {
                hit = true;
            }
        }
        if hit {
            self.quotes_dirty = true;
        }
    }

    /// `true`, wenn gerade mindestens ein Chart oder eine Watchlist-Zeile im
    /// Wochenendfenster liegen kann und der Wochenendhandel eingeschaltet ist.
    pub fn in_weekend(&self, wall: Timestamp) -> bool {
        if !self.enabled {
            return false;
        }
        let any_chart = self.charts.iter().any(|c| {
            weekend_window_for(
                c.instrument.kind,
                &c.instrument.currency,
                c.extended_hours && !c.bar_size.is_dated(),
                wall,
            )
            .is_some()
                && c.last_ib_bar.is_some()
        });
        if any_chart {
            return true;
        }
        self.quotes.iter().any(|q| match &q.open_pane {
            Some(r) => weekend_window(r.instrument.kind, &r.instrument.currency, wall).is_some(),
            // Aktien-Wochenendfenster ist Obermenge des Futures-Fensters; unter
            // der Woche (Mo 09:30 bis Fr 16:00 ET) immer false → null Plattenzugriff.
            None => weekend_window(InstrumentKind::Stock, "USD", wall).is_some(),
        })
    }

    /// Gewünschte WebSocket-Abonnements für den aktuellen Stand.
    pub fn wanted_subs(&self, wall: Timestamp) -> BTreeSet<WsSub> {
        let mut subs = BTreeSet::new();
        if !self.enabled {
            return subs;
        }
        if let Some(cache) = &self.preload {
            preload::lock(cache).subscriptions(wall, &mut subs);
        }
        for st in self.chart_states.values() {
            if st.window.contains(wall.as_second()) {
                subs.insert(WsSub::Candle {
                    coin: st.matched.coin.clone(),
                    interval: st.interval.to_owned(),
                });
            }
        }
        if let Some((coins, _)) = &self.active_coins {
            for q in &self.quotes {
                let Some(r) = self.resolved_quote_ref(q) else {
                    continue;
                };
                if weekend_window(r.instrument.kind, &r.instrument.currency, wall).is_none() {
                    continue;
                }
                if let Some(m) = match_instrument(&r.instrument, coins) {
                    subs.insert(WsSub::AllMids { dex: m.dex });
                }
            }
        }
        subs
    }

    fn resolved_quote_ref<'a>(&'a self, q: &'a QuoteWatch) -> Option<&'a QuoteRef> {
        q.open_pane
            .as_ref()
            .or_else(|| self.quote_cache.get(&q.key).and_then(|(v, _)| v.as_ref()))
    }

    /// WebSocket wurde verbunden: Abos werden gleich synchronisiert und
    /// anschließende Lückenabgleiche über [`Self::on_ws_subs_synced`] angestoßen.
    pub fn on_ws_connected(&mut self) {
        self.ws_connected = true;
        self.ws_subscribed.clear();
        self.ws_failures = 0;
        self.ws_retry_at = None;
        self.mids_loaded.clear();
        self.quotes_dirty = true;
    }

    /// Meldet die erfolgreich am WebSocket gesetzten Abos. Jedes neu gesetzte
    /// Kerzen-Abo merkt den Lückenanfang vor den ersten neuen WS-Kerzen, damit
    /// zwischen Snapshot/Abriss und Abo nichts verloren geht.
    pub fn on_ws_subs_synced(&mut self, active: &BTreeSet<WsSub>) {
        for sub in active {
            if !self.ws_subscribed.contains(sub)
                && let WsSub::Candle { coin, interval } = sub
            {
                for st in self.chart_states.values_mut() {
                    if st.matched.coin == *coin && st.interval == interval.as_str() {
                        st.mark_resync();
                    }
                }
            }
        }
        self.ws_subscribed = active.clone();
    }

    /// WebSocket ist weg (oder Server hat Abo abgelehnt): Lückenanfang sofort
    /// sichern, bestehende Überlagerungen als veraltet markieren und Neuaufbau
    /// planen.
    pub fn on_ws_disconnected(&mut self, now: Instant, events: &mut Vec<WeekendEvent>) {
        self.ws_connected = false;
        if let Some(cache) = &self.preload {
            *preload::lock(cache) = preload::Cache::default();
        }
        self.ws_subscribed.clear();
        let wait = WS_BACKOFF[self.ws_failures.min(WS_BACKOFF.len() - 1)];
        self.ws_failures = self.ws_failures.saturating_add(1);
        self.ws_retry_at = Some(now + wait);
        for (&chart, st) in &mut self.chart_states {
            st.mark_resync();
            if !st.stale {
                st.stale = true;
                if let Some(tail) = st
                    .last_emitted_time
                    .and_then(|t| st.emitted.get(&t))
                    .copied()
                {
                    events.push(WeekendEvent::ChartUpdate {
                        chart,
                        generation: st.generation,
                        bar: tail,
                        stale: true,
                    });
                }
            }
        }
        self.quotes_dirty = true;
    }

    pub fn ws_should_connect(&self, wall: Timestamp, now: Instant) -> bool {
        !self.ws_connected
            && !self.wanted_subs(wall).is_empty()
            && self.ws_retry_at.is_none_or(|t| now >= t)
    }

    /// Verarbeitet eine eingehende WebSocket-Nachricht.
    /// Gibt `true` zurück, wenn der Server einen Fehler (`channel: "error"`,
    /// z. B. abgelehntes Abo) gemeldet hat und die Verbindung neu aufgebaut
    /// werden muss.
    pub fn on_ws_message(
        &mut self,
        msg: WsMessage,
        wall: Timestamp,
        events: &mut Vec<WeekendEvent>,
    ) -> bool {
        match msg {
            WsMessage::Candle {
                coin,
                interval,
                bar,
            } => {
                if bar.validate().is_err() {
                    return false;
                }
                let now_sec = wall.as_second();
                if let Some(cache) = &self.preload {
                    preload::lock(cache).update(&coin, &interval, bar);
                }
                for (&chart, st) in &mut self.chart_states {
                    if st.matched.coin != coin || st.interval != interval {
                        continue;
                    }
                    if !st.window.contains(now_sec)
                        || bar.time < st.window.start.max(st.anchor.time)
                        || bar.time >= st.window.end
                    {
                        continue;
                    }
                    upsert_raw_bar(&mut st.raw_hl_bars, bar);
                    if let Some(implied) = transform_weekend_bucket(
                        st.anchor,
                        st.bar_size,
                        &st.tz,
                        st.last_ib_time,
                        st.window,
                        &st.raw_hl_bars,
                        bar,
                        st.decimals,
                    ) && (st.emitted.get(&implied.time) != Some(&implied) || st.stale)
                    {
                        st.emitted.insert(implied.time, implied);
                        st.last_emitted_time = Some(
                            st.last_emitted_time
                                .map_or(implied.time, |t| t.max(implied.time)),
                        );
                        // Nur als frisch markieren, wenn kein Lückenabgleich mehr aussteht.
                        if st.resync_from.is_none() {
                            st.stale = false;
                        }
                        events.push(WeekendEvent::ChartUpdate {
                            chart,
                            generation: st.generation,
                            bar: implied,
                            stale: st.stale,
                        });
                    }
                }
                false
            }
            WsMessage::AllMids(mids) => {
                let mut changed = false;
                for (coin, price) in mids {
                    if self.mids.get(&coin) != Some(&price) {
                        self.mids.insert(coin, price);
                        changed = true;
                    }
                }
                if changed {
                    self.quotes_dirty = true;
                }
                false
            }
            WsMessage::Error(e) => {
                log::warn!("Hyperliquid WebSocket-Fehler: {e}");
                true
            }
            WsMessage::Pong | WsMessage::Ignored => false,
        }
    }

    /// Ein Arbeitsschritt: Marktliste laden, Charts synchronisieren,
    /// Watchlist-Anker und Kurse nachführen.
    pub fn step(&mut self, wall: Timestamp, now: Instant, events: &mut Vec<WeekendEvent>) {
        if !self.enabled || !self.in_weekend(wall) {
            self.clear_all(events);
            return;
        }
        if !self.ensure_meta(now, events) {
            return;
        }
        self.sync_charts(wall, now, events);
        self.sync_quotes(wall, now, events);
    }

    fn clear_all(&mut self, events: &mut Vec<WeekendEvent>) {
        if let Some(cache) = &self.preload {
            *preload::lock(cache) = preload::Cache::default();
        }
        if !self.chart_states.is_empty() {
            let mut cleared: Vec<(u64, u64)> = self
                .chart_states
                .drain()
                .map(|(chart, st)| (chart, st.generation))
                .collect();
            cleared.sort_unstable();
            for (chart, generation) in cleared {
                events.push(WeekendEvent::ChartClear { chart, generation });
            }
        }
        self.chart_retry.clear();
        self.rejected_charts.clear();
        self.quote_cache.clear();
        self.chart_anchor_cache.clear();
        self.mids.clear();
        self.mids_loaded.clear();
        self.mids_retry.clear();
        self.ws_subscribed.clear();
        if !self.last_quotes.is_empty() {
            self.last_quotes.clear();
            events.push(WeekendEvent::Quotes(Vec::new()));
        }
        self.quotes_dirty = false;
    }

    fn ensure_meta(&mut self, now: Instant, events: &mut Vec<WeekendEvent>) -> bool {
        let fresh = self
            .active_coins
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) < META_TTL);
        if fresh {
            return true;
        }
        if self.meta_retry_at.is_some_and(|t| now < t) {
            return self.active_coins.is_some();
        }
        match self.source.active_coins() {
            Ok(coins) => {
                log::info!("Hyperliquid: {} aktive Perps geladen", coins.len());
                let changed = self.active_coins.as_ref().map(|(old, _)| old) != Some(&coins);
                if changed {
                    events.push(WeekendEvent::ActiveCoins(coins.clone()));
                }
                self.active_coins = Some((coins, now));
                self.meta_retry_at = None;
                self.quotes_dirty = true;
                true
            }
            Err(e) => {
                log::warn!("Hyperliquid Marktliste: {e}");
                self.meta_retry_at = Some(now + FETCH_RETRY);
                self.active_coins.is_some()
            }
        }
    }

    fn lookup_anchor(&mut self, coin: &str, anchor_time: i64, now: Instant) -> Option<f64> {
        let key = (coin.to_owned(), anchor_time);
        if let Some(entry) = self.anchors.get(&key) {
            return match entry {
                AnchorCache::Found(p) => Some(*p),
                AnchorCache::Missing(retry) if now < *retry => None,
                AnchorCache::Missing(_) => self.fetch_anchor(coin, anchor_time, now),
            };
        }
        self.fetch_anchor(coin, anchor_time, now)
    }

    fn fetch_anchor(&mut self, coin: &str, anchor_time: i64, now: Instant) -> Option<f64> {
        if self.anchors.len() >= MAX_CACHED_ANCHORS {
            self.anchors.clear();
        }
        let key = (coin.to_owned(), anchor_time);
        match self.source.anchor_price(coin, anchor_time) {
            Ok(Some(price)) if price.is_finite() && price > 0.0 => {
                self.anchors.insert(key, AnchorCache::Found(price));
                Some(price)
            }
            Ok(_) => {
                log::info!("Hyperliquid Anker für {coin} bei {anchor_time} fehlt");
                self.anchors
                    .insert(key, AnchorCache::Missing(now + ANCHOR_MISSING_RETRY));
                None
            }
            Err(e) => {
                log::warn!("Hyperliquid Anker {coin}: {e}");
                self.anchors
                    .insert(key, AnchorCache::Missing(now + FETCH_RETRY));
                None
            }
        }
    }

    fn resolve_quote_watch(
        &mut self,
        q: &QuoteWatch,
        wall: Timestamp,
        now: Instant,
    ) -> Option<QuoteRef> {
        if let Some(r) = &q.open_pane
            && let Some(window) = weekend_window(r.instrument.kind, &r.instrument.currency, wall)
        {
            let tz = r.instrument.exchange_time_zone().unwrap_or(TimeZone::UTC);
            if anchor_time_of(
                &r.bar,
                r.bar_size,
                r.instrument.kind,
                &r.instrument.currency,
                &tz,
                r.covered_at(wall),
                window,
            )
            .is_some()
            {
                return Some(r.clone());
            }
        }
        let needs_refresh = match self.quote_cache.get(&q.key) {
            Some((_, at)) => now.saturating_duration_since(*at) >= CACHE_LOOKUP_TTL,
            None => true,
        };
        if needs_refresh {
            let fresh = self.cache_lookup.lookup(&q.key, wall);
            let changed = self.quote_cache.get(&q.key).map(|(old, _)| old) != Some(&fresh);
            self.quote_cache.insert(q.key.clone(), (fresh, now));
            if changed {
                self.quotes_dirty = true;
            }
        }
        self.quote_cache.get(&q.key).and_then(|(v, _)| v.clone())
    }

    fn resolve_holiday_anchor(
        &mut self,
        instrument: &Instrument,
        wall: Timestamp,
        now: Instant,
    ) -> Option<QuoteRef> {
        let needs_refresh = match self.chart_anchor_cache.get(&instrument.con_id) {
            Some((_, at)) => now.saturating_duration_since(*at) >= CACHE_LOOKUP_TTL,
            None => true,
        };
        if needs_refresh {
            let fresh = self.cache_lookup.lookup_instrument(instrument, wall);
            self.chart_anchor_cache
                .insert(instrument.con_id, (fresh, now));
        }
        self.chart_anchor_cache
            .get(&instrument.con_id)
            .and_then(|(v, _)| v.clone())
    }

    fn sync_charts(&mut self, wall: Timestamp, now: Instant, events: &mut Vec<WeekendEvent>) {
        let Some((coins, _)) = self.active_coins.clone() else {
            return;
        };
        // Auch beim Blick auf spätere Charts jeden Markt nur einmal suchen,
        // im laufenden Betrieb weiter erst nach Prüfung des IB-Ankers.
        let watches: Vec<_> = self
            .charts
            .iter()
            .map(|watch| (watch.clone(), OnceCell::new()))
            .collect();
        let mut snapshots = HashMap::<_, Vec<Bar>>::new();
        for (i, (watch, matched)) in watches.iter().enumerate() {
            let clear = |states: &mut HashMap<u64, ActiveChart>, events: &mut Vec<WeekendEvent>| {
                if let Some(old) = states.remove(&watch.chart) {
                    events.push(WeekendEvent::ChartClear {
                        chart: watch.chart,
                        generation: old.generation,
                    });
                }
            };
            let Some(window) = weekend_window_for(
                watch.instrument.kind,
                &watch.instrument.currency,
                watch.extended_hours && !watch.bar_size.is_dated(),
                wall,
            ) else {
                clear(&mut self.chart_states, events);
                continue;
            };
            let Some(last_ib) = watch.last_ib_bar else {
                clear(&mut self.chart_states, events);
                continue;
            };
            let Some(interval) = hl_interval(watch.bar_size) else {
                clear(&mut self.chart_states, events);
                continue;
            };
            let tz = watch
                .instrument
                .exchange_time_zone()
                .unwrap_or(TimeZone::UTC);
            let (anchor_time, ib_close) = match anchor_time_of(
                &last_ib,
                watch.bar_size,
                watch.instrument.kind,
                &watch.instrument.currency,
                &tz,
                watch.covered_at(wall),
                window,
            ) {
                Some(t) => (t, last_ib.close),
                // Verkürzter Futures-Feiertag (z. B. Black Friday 12:15 CST):
                // grobe 30m/1h/4h/1D-Charts nutzen den validierten feinen
                // Cache-Anker (5m/1m/15m) desselben Kontrakts und zeichnen
                // dennoch in ihrer gewählten Kerzengröße weiter.
                None if weekend_refresh_bar_size(watch.instrument.kind, window) != BarSize::H1 => {
                    let Some(fine) = self.resolve_holiday_anchor(&watch.instrument, wall, now)
                    else {
                        clear(&mut self.chart_states, events);
                        continue;
                    };
                    let fine_tz = fine
                        .instrument
                        .exchange_time_zone()
                        .unwrap_or(TimeZone::UTC);
                    let Some(t) = anchor_time_of(
                        &fine.bar,
                        fine.bar_size,
                        fine.instrument.kind,
                        &fine.instrument.currency,
                        &fine_tz,
                        fine.covered_at(wall),
                        window,
                    ) else {
                        clear(&mut self.chart_states, events);
                        continue;
                    };
                    (t, fine.bar.close)
                }
                None => {
                    clear(&mut self.chart_states, events);
                    continue;
                }
            };
            let Some(matched) = matched.get_or_init(|| match_instrument(&watch.instrument, &coins))
            else {
                clear(&mut self.chart_states, events);
                continue;
            };
            let sig = ChartSignature::of(watch, anchor_time, ib_close, window);
            let same_identity = self.chart_states.get(&watch.chart).is_some_and(|st| {
                st.generation == watch.generation && st.signature == sig && &st.matched == matched
            });
            // Hat sich Anker, Generation oder zugeordneter Markt geändert,
            // veraltete Überlagerung sofort räumen, bevor der neue Abruf
            // gestartet (oder verzögert) wird.
            if !same_identity {
                clear(&mut self.chart_states, events);
            }
            if self
                .rejected_charts
                .get(&watch.chart)
                .is_some_and(|(g, s, m)| *g == watch.generation && *s == sig && m == matched)
            {
                continue;
            }
            if same_identity && self.chart_states[&watch.chart].resync_from.is_none() {
                continue;
            }
            let retry_key = (watch.chart, watch.generation);
            if self.chart_retry.get(&retry_key).is_some_and(|t| now < *t) {
                continue;
            }

            let end_sec = wall.as_second().min(window.end);
            // Nur erfolgreiche Antworten dieses Durchlaufs teilen, nie Anker
            // oder Wiederholungsfristen. Nur dann eine Kopie behalten, wenn
            // ein weiterer Chart denselben Perp im selben Rohintervall braucht.
            let mut fetch = |source: &S, from: i64, to: i64| -> Result<Vec<Bar>, HlError> {
                let key = (matched.coin.as_str(), interval, from, to);
                if let Some(bars) = snapshots.get(&key) {
                    return Ok(bars.clone());
                }
                let bars = source.candle_snapshot(&matched.coin, interval, from, to)?;
                if watches[i + 1..].iter().any(|(other, market)| {
                    hl_interval(other.bar_size) == Some(interval)
                        && market
                            .get_or_init(|| match_instrument(&other.instrument, &coins))
                            .as_ref()
                            .is_some_and(|m| m.coin == matched.coin)
                }) {
                    snapshots.insert(key, bars.clone());
                }
                Ok(bars)
            };

            // Kurzer Lückenabgleich ab dem gesicherten `resync_from` (bleibt
            // bei fehlgeschlagenen Versuchen unverändert, auch wenn der WS
            // inzwischen neuere Kerzen geliefert hat).
            if let Some(gap_start) = same_identity
                .then(|| self.chart_states[&watch.chart].resync_from)
                .flatten()
            {
                let fetch_end = end_sec.max(gap_start.saturating_add(1)).min(window.end);
                let delta = match fetch(&self.source, gap_start, fetch_end) {
                    Ok(bars) => bars,
                    Err(e) => {
                        log::warn!("Hyperliquid Lückenabgleich {}: {e}", matched.coin);
                        self.chart_retry.insert(retry_key, now + FETCH_RETRY);
                        continue;
                    }
                };
                self.chart_retry.remove(&retry_key);
                let st = self.chart_states.get_mut(&watch.chart).unwrap();
                for b in delta {
                    if b.validate().is_ok() {
                        upsert_raw_bar(&mut st.raw_hl_bars, b);
                    }
                }
                let implied = transform_weekend_bars(
                    st.anchor,
                    st.bar_size,
                    &st.tz,
                    st.last_ib_time,
                    st.window,
                    &st.raw_hl_bars,
                    st.decimals,
                );
                st.emitted = implied.iter().map(|&b| (b.time, b)).collect();
                st.last_emitted_time = implied.last().map(|b| b.time);
                st.stale = !self.ws_connected;
                st.resync_from = None;
                let info = WeekendInfo {
                    coin: st.matched.coin.clone(),
                    kind: st.matched.kind,
                    anchor: st.anchor,
                    window: st.window,
                    stale: st.stale,
                };
                events.push(WeekendEvent::ChartSnapshot {
                    chart: watch.chart,
                    generation: watch.generation,
                    info,
                    bars: implied,
                });
                continue;
            }

            let Some(hl_anchor) = self.lookup_anchor(&matched.coin, anchor_time, now) else {
                continue;
            };
            let Some(anchor) = Anchor::new(anchor_time, ib_close, hl_anchor, matched.inverted)
            else {
                clear(&mut self.chart_states, events);
                continue;
            };
            if !anchor.sanity_check(matched.kind) {
                log::warn!(
                    "Hyperliquid Basis-Prüfung abgelehnt für {} → {} (IB {}, HL {})",
                    watch.instrument.symbol,
                    matched.coin,
                    ib_close,
                    hl_anchor
                );
                self.rejected_charts
                    .insert(watch.chart, (watch.generation, sig, matched.clone()));
                clear(&mut self.chart_states, events);
                continue;
            }
            self.rejected_charts.remove(&watch.chart);
            let start_sec = window.start.max(anchor_time);
            // Nur beim Erstaufbau. Ein offener Lückenabgleich oben
            // braucht immer die echte Antwort ab dem Lückenanfang.
            let warm = self
                .preload
                .as_ref()
                .and_then(|cache| preload::lock(cache).raw(matched, interval, window));
            let mut raw_hl_bars =
                match warm.map_or_else(|| fetch(&self.source, start_sec, end_sec), Ok) {
                    Ok(bars) => bars,
                    Err(e) => {
                        log::warn!("Hyperliquid Kerzen {}: {e}", matched.coin);
                        self.chart_retry.insert(retry_key, now + FETCH_RETRY);
                        continue;
                    }
                };
            self.chart_retry.remove(&retry_key);
            raw_hl_bars.retain(|b| b.validate().is_ok());
            raw_hl_bars.sort_by_key(|b| b.time);
            raw_hl_bars.dedup_by_key(|b| b.time);
            let decimals = Tick::of(watch.instrument.min_tick).map_or(2, |t| t.decimals());
            let implied = transform_weekend_bars(
                anchor,
                watch.bar_size,
                &tz,
                last_ib.time,
                window,
                &raw_hl_bars,
                decimals,
            );
            let emitted: HashMap<i64, Bar> = implied.iter().map(|&b| (b.time, b)).collect();
            let last_emitted_time = implied.last().map(|b| b.time);
            let sub = WsSub::Candle {
                coin: matched.coin.clone(),
                interval: interval.to_owned(),
            };
            let sub_live = self.ws_connected && self.ws_subscribed.contains(&sub);
            let stale = !sub_live;
            let info = WeekendInfo {
                coin: matched.coin.clone(),
                kind: matched.kind,
                anchor,
                window,
                stale,
            };
            log::info!(
                "Hyperliquid {} → {} ({}): {} Wochenendkerzen, Anker IB {} / HL {}",
                watch.instrument.local_symbol,
                matched.coin,
                interval,
                implied.len(),
                ib_close,
                hl_anchor
            );
            self.chart_states.insert(
                watch.chart,
                ActiveChart {
                    generation: watch.generation,
                    signature: sig,
                    matched: matched.clone(),
                    interval,
                    anchor,
                    window,
                    last_ib_time: last_ib.time,
                    decimals,
                    tz,
                    bar_size: watch.bar_size,
                    raw_hl_bars,
                    emitted,
                    last_emitted_time,
                    stale,
                    resync_from: None,
                },
            );
            events.push(WeekendEvent::ChartSnapshot {
                chart: watch.chart,
                generation: watch.generation,
                info,
                bars: implied,
            });
        }
    }

    fn sync_quotes(&mut self, wall: Timestamp, now: Instant, events: &mut Vec<WeekendEvent>) {
        let Some((coins, _)) = self.active_coins.clone() else {
            return;
        };
        let mut needed_dexes: BTreeSet<Option<String>> = BTreeSet::new();
        let watches = self.quotes.clone();
        let mut matched_quotes: Vec<(String, QuoteRef, MarketMatch, WeekendWindow)> = Vec::new();
        for q in &watches {
            let Some(r) = self.resolve_quote_watch(q, wall, now) else {
                continue;
            };
            let Some(window) = weekend_window(r.instrument.kind, &r.instrument.currency, wall)
            else {
                continue;
            };
            if !(r.bar.close.is_finite() && r.bar.close > 0.0) {
                continue;
            }
            let Some(m) = match_instrument(&r.instrument, &coins) else {
                continue;
            };
            needed_dexes.insert(m.dex.clone());
            matched_quotes.push((q.key.clone(), r, m, window));
        }
        for dex in needed_dexes {
            if self.mids_loaded.contains(&dex) {
                continue;
            }
            if self.mids_retry.get(&dex).is_some_and(|t| now < *t) {
                continue;
            }
            match self.source.all_mids(dex.as_deref()) {
                Ok(map) => {
                    for (coin, price) in map {
                        self.mids.insert(coin, price);
                    }
                    self.mids_loaded.insert(dex.clone());
                    self.mids_retry.remove(&dex);
                    self.quotes_dirty = true;
                }
                Err(e) => {
                    log::warn!("Hyperliquid allMids ({dex:?}): {e}");
                    self.mids_retry.insert(dex, now + FETCH_RETRY);
                }
            }
        }
        if !self.quotes_dirty {
            return;
        }
        if !self.last_quotes.is_empty()
            && self
                .last_quotes_emit
                .is_some_and(|t| now.saturating_duration_since(t) < EMIT_QUOTES_EVERY)
        {
            return;
        }
        let mut out = Vec::new();
        let mut targets = Vec::new();
        let stale = !self.ws_connected;
        for (key, r, m, window) in matched_quotes {
            let tz = r.instrument.exchange_time_zone().unwrap_or(TimeZone::UTC);
            let Some(anchor_time) = anchor_time_of(
                &r.bar,
                r.bar_size,
                r.instrument.kind,
                &r.instrument.currency,
                &tz,
                r.covered_at(wall),
                window,
            ) else {
                continue;
            };
            if anchor_time >= window.end {
                continue;
            }
            let Some(hl_anchor) = self.lookup_anchor(&m.coin, anchor_time, now) else {
                continue;
            };
            let Some(anchor) = Anchor::new(anchor_time, r.bar.close, hl_anchor, m.inverted) else {
                continue;
            };
            if !anchor.sanity_check(m.kind) {
                continue;
            }
            if self.preload.is_some() && !r.instrument.is_early() {
                targets.push(preload::Target {
                    con_id: r.instrument.con_id,
                    market: m.clone(),
                    window,
                    anchor,
                });
            }
            let Some(&hl_now) = self.mids.get(&m.coin) else {
                continue;
            };
            let decimals = Tick::of(r.instrument.min_tick).map_or(2, |t| t.decimals());
            let (Some(price), Some(change_percent)) = (
                anchor.implied_price(hl_now, decimals),
                anchor.change_percent(hl_now),
            ) else {
                continue;
            };
            out.push(WeekendQuote {
                key,
                coin: m.coin,
                price,
                change_percent,
                min_tick: r.instrument.min_tick,
                stale,
            });
        }
        if let Some(cache) = &self.preload {
            let mut cache = preload::lock(cache);
            cache.plan(&self.charts, targets);
            for chart in self.chart_states.values() {
                cache.remember(chart);
            }
        }
        self.quotes_dirty = false;
        if out != self.last_quotes {
            self.last_quotes = out.clone();
            self.last_quotes_emit = Some(now);
            events.push(WeekendEvent::Quotes(out));
        }
    }
}

fn upsert_raw_bar(bars: &mut Vec<Bar>, bar: Bar) {
    match bars.last_mut() {
        Some(last) if last.time == bar.time => *last = bar,
        Some(last) if last.time < bar.time => bars.push(bar),
        _ => match bars.binary_search_by_key(&bar.time, |b| b.time) {
            Ok(i) => bars[i] = bar,
            Err(i) => bars.insert(i, bar),
        },
    }
}

fn run(
    enabled: bool,
    rx: Receiver<Command>,
    lookup_cache: impl QuoteCacheLookup,
    preload: preload::Shared,
    mut emit: impl FnMut(WeekendEvent) -> bool,
) {
    let mut engine = Engine::with_cache(InfoApi::new(), lookup_cache, enabled);
    engine.preload = Some(preload.clone());
    let mut previews = Vec::new();
    let mut loading: Option<JoinHandle<()>> = None;
    let mut ws: Option<WsConn> = None;
    let mut last_ping = Instant::now();
    let mut last_rx = Instant::now();
    let mut last_wall = Timestamp::now();
    let mut events = Vec::new();

    'run: loop {
        let wait = if ws.is_some() {
            Duration::ZERO
        } else if engine.in_weekend(Timestamp::now()) {
            ACTIVE_TICK
        } else {
            IDLE_TICK
        };
        let first = if wait.is_zero() {
            rx.try_recv().ok()
        } else {
            match rx.recv_timeout(wait) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };
        let mut cmd = first;
        while let Some(c) = cmd.take().or_else(|| rx.try_recv().ok()) {
            match c {
                Command::Close => break 'run,
                Command::Enabled(on) => engine.set_enabled(on, &mut events),
                Command::Charts(charts, shown) => {
                    previews.extend(shown);
                    engine.set_charts(charts, &mut events);
                }
                Command::Quotes(quotes) => engine.set_quotes(quotes),
                Command::RefreshCacheFor { con_id, keys } => {
                    engine.refresh_cache_for(con_id, &keys);
                }
            }
        }

        let wall = Timestamp::now();
        let now = Instant::now();
        // Sprung der Systemuhr (z. B. nach dem Ruhezustand): WebSocket sofort
        // trennen und frisch abgleichen, damit keine Lücke bleibt.
        if (wall.as_second() - last_wall.as_second()).abs() > 90
            && let Some(conn) = ws.take()
        {
            log::info!("Hyperliquid WebSocket: Zeitsprung erkannt, baue neu auf");
            conn.close();
            engine.on_ws_disconnected(now, &mut events);
            engine.ws_retry_at = None;
        }
        last_wall = wall;
        engine.step(wall, now, &mut events);

        // Hat sich zwischen erstem Bild und Anmeldung z. B. das Fenster
        // geschlossen oder die Verbindung getrennt, keine Vorschau stehen lassen.
        for (chart, generation) in previews.drain(..) {
            if engine
                .chart_states
                .get(&chart)
                .is_none_or(|s| s.generation != generation)
            {
                events.push(WeekendEvent::ChartClear { chart, generation });
            }
        }
        let wanted = engine.wanted_subs(wall);
        if wanted.is_empty() {
            if let Some(conn) = ws.take() {
                log::info!("Hyperliquid WebSocket: Wochenendfenster beendet, trenne");
                conn.close();
                engine.ws_connected = false;
                engine.ws_subscribed.clear();
            }
        } else {
            if ws.is_none() && engine.ws_should_connect(wall, now) {
                match WsConn::connect(WS_URL) {
                    Ok(mut conn) => match conn.sync_subscriptions(&wanted) {
                        Ok(()) => {
                            log::info!("Hyperliquid WebSocket verbunden ({} Abos)", wanted.len());
                            ws = Some(conn);
                            last_ping = now;
                            last_rx = now;
                            engine.on_ws_connected();
                            engine.on_ws_subs_synced(&wanted);
                            // Lücke zwischen erstem Snapshot und Abo schließen.
                            engine.step(Timestamp::now(), Instant::now(), &mut events);
                        }
                        Err(e) => {
                            log::warn!("Hyperliquid WebSocket-Abo: {e}");
                            conn.close();
                            engine.on_ws_disconnected(now, &mut events);
                        }
                    },
                    Err(e) => {
                        log::warn!("{e}");
                        engine.on_ws_disconnected(now, &mut events);
                    }
                }
            }
            if let Some(conn) = ws.as_mut() {
                let mut broken: Option<HlError> = None;
                let subs_changed = wanted != engine.ws_subscribed;
                if subs_changed {
                    match conn.sync_subscriptions(&wanted) {
                        Ok(()) => {
                            engine.on_ws_subs_synced(&wanted);
                            engine.step(Timestamp::now(), Instant::now(), &mut events);
                        }
                        Err(e) => broken = Some(e),
                    }
                }
                if broken.is_none() && now.saturating_duration_since(last_ping) >= PING_EVERY {
                    if let Err(e) = conn.send_ping() {
                        broken = Some(e);
                    } else {
                        last_ping = now;
                    }
                }
                if broken.is_none() {
                    match conn.poll() {
                        Ok(Some(msg)) => {
                            last_rx = Instant::now();
                            if engine.on_ws_message(msg, Timestamp::now(), &mut events) {
                                broken = Some(HlError::Ws("Server hat Abo abgelehnt".into()));
                            }
                        }
                        Ok(None) => {
                            if now.saturating_duration_since(last_rx) >= WS_SILENCE {
                                broken =
                                    Some(HlError::Ws("keine Antwort (Zeitüberschreitung)".into()));
                            }
                        }
                        Err(e) => broken = Some(e),
                    }
                }
                if let Some(e) = broken {
                    log::warn!("Hyperliquid WebSocket getrennt: {e}");
                    if let Some(old) = ws.take() {
                        old.close();
                    }
                    engine.on_ws_disconnected(Instant::now(), &mut events);
                }
            }
        }

        if engine.ws_connected && loading.as_ref().is_none_or(JoinHandle::is_finished) {
            let job = preload::lock(&preload).poll(
                &engine.ws_subscribed,
                Timestamp::now(),
                Instant::now(),
            );
            if let Some(job) = job {
                match job.spawn(engine.source.clone()) {
                    Ok(handle) => loading = Some(handle),
                    Err(e) => log::warn!("Hyperliquid Vorladen konnte nicht starten: {e}"),
                }
            }
        }
        for ev in events.drain(..) {
            if !emit(ev) {
                break 'run;
            }
        }
    }
    if let Some(conn) = ws.take() {
        conn.close();
    }
    log::info!("Hyperliquid Wochenend-Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeSource {
        coins: Mutex<Vec<String>>,
        anchors: Mutex<HashMap<String, f64>>,
        candles: Mutex<HashMap<(String, String), Vec<Bar>>>,
        fail_candles: Mutex<bool>,
        mids: HashMap<String, f64>,
        calls: Mutex<Vec<String>>,
    }

    impl MarketDataSource for FakeSource {
        fn active_coins(&self) -> Result<Vec<String>, HlError> {
            self.calls.lock().unwrap().push("metas".into());
            Ok(self.coins.lock().unwrap().clone())
        }

        fn candle_snapshot(
            &self,
            coin: &str,
            interval: &str,
            start_sec: i64,
            end_sec: i64,
        ) -> Result<Vec<Bar>, HlError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("candles:{coin}:{interval}:{start_sec}:{end_sec}"));
            if *self.fail_candles.lock().unwrap() {
                return Err(HlError::Http("simulierter Fehler".into()));
            }
            Ok(self
                .candles
                .lock()
                .unwrap()
                .get(&(coin.to_owned(), interval.to_owned()))
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|b| b.time >= start_sec && b.time <= end_sec)
                .collect())
        }

        fn anchor_price(&self, coin: &str, _anchor_sec: i64) -> Result<Option<f64>, HlError> {
            self.calls.lock().unwrap().push(format!("anchor:{coin}"));
            Ok(self.anchors.lock().unwrap().get(coin).copied())
        }

        fn all_mids(&self, dex: Option<&str>) -> Result<HashMap<String, f64>, HlError> {
            self.calls.lock().unwrap().push(format!("mids:{dex:?}"));
            Ok(self.mids.clone())
        }
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn es_instrument() -> Instrument {
        Instrument {
            con_id: 42,
            kind: InstrumentKind::Future,
            symbol: "ES".into(),
            local_symbol: "ESZ6".into(),
            exchange: "CME".into(),
            primary_exchange: None,
            trading_class: "ES".into(),
            currency: "USD".into(),
            multiplier: Some(50.0),
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            contract_month: Some("202612".into()),
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn stock(con_id: i64, sym: &str) -> Instrument {
        Instrument {
            con_id,
            kind: InstrumentKind::Stock,
            symbol: sym.into(),
            local_symbol: sym.into(),
            exchange: "SMART".into(),
            primary_exchange: Some("NASDAQ".into()),
            trading_class: sym.into(),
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
    fn monday_switch_uses_live_watchlist_candles_before_the_first_frame() {
        // Freitag ist Feiertag. Donnerstag schließt die Börse um 13 Uhr ET.
        let close = ts("2026-12-24T18:00:00Z").as_second();
        let mon = ts("2026-12-28T12:43:00Z");
        let monday_hour = ts("2026-12-28T12:00:00Z").as_second();
        let bar = |time, price| Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        };
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:NVDA".into()]),
            anchors: Mutex::new(HashMap::from([("xyz:NVDA".into(), 100.0)])),
            candles: Mutex::new(HashMap::new()),
            fail_candles: Mutex::new(true),
            mids: HashMap::from([("xyz:NVDA".into(), 90.0)]),
            calls: Mutex::new(Vec::new()),
        };
        let mut engine = Engine::new(src, true);
        let shared = preload::Shared::default();
        engine.preload = Some(shared.clone());
        let mut events = Vec::new();
        let now = Instant::now();
        let watch = ChartWatch {
            chart: 1,
            generation: 2,
            instrument: stock(123, "NVDA"),
            bar_size: BarSize::D1,
            last_ib_bar: Some(bar(ts("2026-12-24T05:00:00Z").as_second(), 105.0)),
            ib_covered_at: Some(close),
            ib_live: false,
            extended_hours: false,
        };
        engine.set_charts(
            vec![ChartWatch {
                generation: 1,
                instrument: stock(321, "OTHER"),
                ..watch.clone()
            }],
            &mut events,
        );
        engine.set_quotes(vec![QuoteWatch {
            key: "NVDA".into(),
            open_pane: Some(QuoteRef {
                instrument: watch.instrument.clone(),
                bar: bar(close - 3600, 100.0),
                bar_size: BarSize::H1,
                ib_covered_at: Some(close),
                ib_live: false,
            }),
        }]);
        engine.step(mon, now, &mut events);
        assert!(preload::preview(&shared, &watch, mon).is_none());
        assert!(
            preload::lock(&shared)
                .poll(&BTreeSet::new(), mon, now)
                .is_none()
        );
        let subs = engine.wanted_subs(mon);
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&subs);
        let job = preload::lock(&shared).poll(&subs, mon, now).unwrap();
        assert_eq!(job.coin, "xyz:NVDA");
        assert_eq!(job.interval, "1h");
        assert_eq!((job.start, job.end), (close, mon.as_second()));
        let tick = |price| WsMessage::Candle {
            coin: "xyz:NVDA".into(),
            interval: "1h".into(),
            bar: bar(monday_hour, price),
        };
        engine.on_ws_message(tick(110.), mon, &mut events);
        job.reply.send(Ok(vec![bar(monday_hour, 109.)])).unwrap();
        assert!(preload::lock(&shared).poll(&subs, mon, now).is_none());
        let preview = preload::preview(&shared, &watch, mon).unwrap();
        // Tatsächliche Kerze, aktuellerer Socket-Tick und der Schluss des
        // Tagescharts. Weder der Mid noch der Schluss der Watchlist.
        assert!(
            matches!(&preview, WeekendEvent::ChartSnapshot { generation: 2, info, bars, .. }
            if !info.stale && bars.len() == 1 && bars[0].close == 115.5)
        );
        for other in [
            ChartWatch {
                ib_covered_at: Some(close - 1),
                ..watch.clone()
            },
            ChartWatch {
                instrument: stock(124, "NVDA"),
                ..watch.clone()
            },
            ChartWatch {
                extended_hours: true,
                ..watch.clone()
            },
            ChartWatch {
                bar_size: BarSize::W1,
                ..watch.clone()
            },
            ChartWatch {
                last_ib_bar: Some(bar(close - 3600, 500.0)),
                ..watch.clone()
            },
        ] {
            assert!(preload::preview(&shared, &other, mon).is_none());
        }
        assert!(preload::preview(&shared, &watch, ts("2026-12-28T14:30:00Z")).is_none());
        events.clear();
        engine.set_charts(vec![watch.clone()], &mut events);
        engine.step(mon, now + Duration::from_secs(2), &mut events);
        assert!(events.contains(&preview));
        assert!(
            !engine
                .source
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.starts_with("candles:"))
        );
        engine.on_ws_message(tick(111.), mon, &mut events);
        assert!(matches!(preload::preview(&shared, &watch, mon),
            Some(WeekendEvent::ChartSnapshot { bars, .. }) if bars[0].close == 116.55));
        engine.on_ws_disconnected(now, &mut events);
        assert!(preload::preview(&shared, &watch, mon).is_none());
    }

    #[test]
    fn engine_stays_idle_on_weekdays_and_streams_implied_weekend_bars() {
        // Fr 4.12.2026 22:00 UTC = 16:00 CST (Wochenendbeginn für ES).
        let fri_close = ts("2026-12-04T22:00:00Z").as_second();
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:SP500".into(), "xyz:NVDA".into()]),
            anchors: Mutex::new(HashMap::from([("xyz:SP500".into(), 6000.0)])),
            candles: Mutex::new(HashMap::from([(
                ("xyz:SP500".into(), "5m".into()),
                vec![Bar {
                    time: fri_close,
                    open: 6000.0,
                    high: 6000.0,
                    low: 5940.0,
                    close: 5940.0,
                    volume: 0.0,
                }],
            )])),
            fail_candles: Mutex::new(false),
            mids: HashMap::from([("xyz:SP500".into(), 5940.0)]),
            calls: Mutex::new(Vec::new()),
        };
        let mut engine = Engine::new(src, true);
        let mut events = Vec::new();
        let es = es_instrument();
        let fri_bar = Bar {
            time: fri_close - 300,
            open: 6045.0,
            high: 6055.0,
            low: 6040.0,
            close: 6050.0,
            volume: 0.0,
        };
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 1,
                instrument: es.clone(),
                bar_size: BarSize::M5,
                last_ib_bar: Some(fri_bar),
                ib_covered_at: Some(fri_close),
                ib_live: false,
                extended_hours: false,
            }],
            &mut events,
        );
        engine.set_quotes(vec![QuoteWatch {
            key: "ES".into(),
            open_pane: Some(QuoteRef {
                instrument: es.clone(),
                bar: fri_bar,
                bar_size: BarSize::M5,
                ib_covered_at: Some(fri_close),
                ib_live: false,
            }),
        }]);

        // Freitag vor Schluss: keine API-Aufrufe, keine Ereignisse.
        let t0 = Instant::now();
        engine.step(ts("2026-12-04T21:30:00Z"), t0, &mut events);
        assert!(events.is_empty());
        assert!(engine.source.calls.lock().unwrap().is_empty());

        // Samstag: Erst-Snapshot noch ohne WS-Abo → stale=true, dann WS-Abo
        // schließt die Lücke per Tail-Abgleich und setzt stale=false.
        let sat = ts("2026-12-05T12:00:00Z");
        engine.step(sat, t0, &mut events);
        assert_eq!(events.len(), 3, "{events:?}");
        assert!(matches!(&events[0], WeekendEvent::ActiveCoins(_)));
        assert!(matches!(
            &events[1],
            WeekendEvent::ChartSnapshot { info, .. } if info.stale
        ));
        events.clear();

        let wanted = engine.wanted_subs(sat);
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&wanted);
        engine.step(sat, t0 + Duration::from_secs(1), &mut events);
        match &events[0] {
            WeekendEvent::ChartSnapshot {
                chart,
                generation,
                info,
                bars,
            } => {
                assert_eq!((*chart, *generation), (1, 1));
                assert_eq!(info.coin, "xyz:SP500");
                assert_eq!(bars.len(), 1);
                // 6050 * 5940 / 6000 = 5989.50 (-1 %)
                assert_eq!(bars[0].open, 6050.0);
                assert_eq!(bars[0].close, 5989.5);
                assert!(!info.stale);
            }
            other => panic!("ChartSnapshot erwartet: {other:?}"),
        }
        assert!(events.iter().any(|e| matches!(
            e,
            WeekendEvent::Quotes(rows)
                if rows.len() == 1
                && rows[0].key == "ES"
                && rows[0].price == 5989.5
                && (rows[0].change_percent - (-1.0)).abs() < 1e-12
                && !rows[0].stale
        )));
        events.clear();

        // Live-WS-Kerze aktualisiert den Chart inkrementell und lässt `allMids` unberührt.
        assert!(!engine.on_ws_message(
            WsMessage::Candle {
                coin: "xyz:SP500".into(),
                interval: "5m".into(),
                bar: Bar {
                    time: fri_close + 300,
                    open: 5940.0,
                    high: 5970.0,
                    low: 5940.0,
                    close: 5970.0,
                    volume: 0.0,
                },
            },
            sat,
            &mut events,
        ));
        assert_eq!(events.len(), 1);
        match &events[0] {
            WeekendEvent::ChartUpdate { bar, stale, .. } => {
                assert_eq!(bar.time, fri_close + 300);
                // 6050 * 5970 / 6000 = 6019.75 (-0.5 %)
                assert_eq!(bar.close, 6019.75);
                assert!(!stale);
            }
            other => panic!("ChartUpdate erwartet: {other:?}"),
        }
        assert_eq!(
            engine.mids.get("xyz:SP500"),
            Some(&5940.0),
            "Kerzen-Trade überschreibt allMids nicht"
        );
        events.clear();

        // Server-Fehler auf WS meldet Störung zurück.
        assert!(engine.on_ws_message(WsMessage::Error("bad sub".into()), sat, &mut events));

        // Sonntag 17:00 CST (23:00 UTC): Wochenende vorbei → alles räumen.
        engine.step(
            ts("2026-12-06T23:00:00Z"),
            t0 + Duration::from_secs(10),
            &mut events,
        );
        assert!(events.contains(&WeekendEvent::ChartClear {
            chart: 1,
            generation: 1
        }));
        assert!(events.contains(&WeekendEvent::Quotes(Vec::new())));
    }

    #[test]
    fn engine_handles_market_switch_sanity_backoff_and_background_cache_retry() {
        let fri_close = ts("2026-12-04T21:00:00Z").as_second(); // Fr 16:00 EST
        let sat = ts("2026-12-05T12:00:00Z");
        let nvda = stock(77, "NVDA");
        let fri_bar = Bar {
            time: fri_close - 300,
            open: 150.0,
            high: 151.0,
            low: 149.0,
            close: 150.0,
            volume: 0.0,
        };
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:NVDA".into(), "para:NVDA".into()]),
            anchors: Mutex::new(HashMap::from([
                ("xyz:NVDA".into(), 150.0),
                ("para:NVDA".into(), 150.5),
            ])),
            candles: Mutex::new(HashMap::from([
                (
                    ("xyz:NVDA".into(), "5m".into()),
                    vec![Bar {
                        time: fri_close,
                        open: 150.0,
                        high: 152.0,
                        low: 150.0,
                        close: 151.5,
                        volume: 0.0,
                    }],
                ),
                (
                    ("para:NVDA".into(), "5m".into()),
                    vec![Bar {
                        time: fri_close,
                        open: 150.5,
                        high: 153.0,
                        low: 150.5,
                        close: 152.0,
                        volume: 0.0,
                    }],
                ),
            ])),
            fail_candles: Mutex::new(false),
            mids: HashMap::from([("xyz:NVDA".into(), 151.5), ("para:NVDA".into(), 152.0)]),
            calls: Mutex::new(Vec::new()),
        };

        // Hintergrund-Cache liefert beim ersten Versuch None (Prefetch noch nicht
        // fertig), nach Ablauf von CACHE_LOOKUP_TTL dann die Freitags-Kerze.
        let mut lookups = 0u32;
        let nvda_for_cache = nvda.clone();
        let cache = move |_key: &str, _wall: Timestamp| {
            lookups += 1;
            (lookups >= 2).then_some(QuoteRef {
                instrument: nvda_for_cache.clone(),
                bar: fri_bar,
                bar_size: BarSize::M5,
                ib_covered_at: Some(fri_close),
                ib_live: false,
            })
        };
        let mut engine = Engine::with_cache(src, cache, true);
        let mut events = Vec::new();
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 1,
                instrument: nvda.clone(),
                bar_size: BarSize::M5,
                last_ib_bar: Some(fri_bar),
                ib_covered_at: Some(fri_close),
                ib_live: false,
                extended_hours: false,
            }],
            &mut events,
        );
        engine.set_quotes(vec![QuoteWatch {
            key: "NVDA".into(),
            open_pane: None,
        }]);

        let t0 = Instant::now();
        engine.step(sat, t0, &mut events);
        assert!(events.iter().any(|e| matches!(
            e,
            WeekendEvent::ChartSnapshot { info, .. } if info.coin == "xyz:NVDA"
        )));
        // Watchlist-Cache war beim 1. Versuch noch leer → keine Quotes.
        assert!(!events.iter().any(|e| matches!(e, WeekendEvent::Quotes(_))));
        events.clear();

        // Nach CACHE_LOOKUP_TTL taucht die geprefetchte Referenz auf.
        let t1 = t0 + CACHE_LOOKUP_TTL + Duration::from_secs(1);
        engine.step(sat, t1, &mut events);
        assert!(events.iter().any(|e| matches!(
            e,
            WeekendEvent::Quotes(rows) if rows.len() == 1 && rows[0].coin == "xyz:NVDA"
        )));
        events.clear();

        // Nach META_TTL fällt xyz:NVDA weg → Chart baut auf para:NVDA um!
        *engine.source.coins.lock().unwrap() = vec!["para:NVDA".into()];
        let t2 = t1 + META_TTL + Duration::from_secs(1);
        engine.step(sat, t2, &mut events);
        assert!(events.iter().any(|e| matches!(
            e,
            WeekendEvent::ChartSnapshot { info, .. } if info.coin == "para:NVDA"
        )));
        events.clear();

        // Ändert IB den Freitagsschluss und der neue Abruf schlägt fehl, wird
        // die alte Überlagerung sofort geräumt (kein veralteter Anker bleibt aktiv).
        *engine.source.fail_candles.lock().unwrap() = true;
        let corrected_bar = Bar {
            close: 151.0,
            ..fri_bar
        };
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 1,
                instrument: nvda.clone(),
                bar_size: BarSize::M5,
                last_ib_bar: Some(corrected_bar),
                ib_covered_at: Some(fri_close),
                ib_live: false,
                extended_hours: false,
            }],
            &mut events,
        );
        engine.step(sat, t2 + Duration::from_secs(1), &mut events);
        assert!(
            events.contains(&WeekendEvent::ChartClear {
                chart: 1,
                generation: 1
            }),
            "alte Überlagerung muss bei geändertem Anker sofort weg"
        );
        *engine.source.fail_candles.lock().unwrap() = false;
        events.clear();

        // Basis-Ablehnung wird gemerkt und nicht auf jedem Takt neu geprüft.
        let bad_bar = Bar {
            time: fri_close - 300,
            open: 1000.0,
            high: 1000.0,
            low: 1000.0,
            close: 1000.0,
            volume: 0.0,
        };
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 2,
                instrument: nvda,
                bar_size: BarSize::M5,
                last_ib_bar: Some(bad_bar),
                ib_covered_at: Some(fri_close),
                ib_live: false,
                extended_hours: false,
            }],
            &mut events,
        );
        engine.source.calls.lock().unwrap().clear();
        engine.step(sat, t2 + Duration::from_secs(2), &mut events);
        let calls_after_first = engine.source.calls.lock().unwrap().len();
        engine.step(sat, t2 + Duration::from_secs(3), &mut events);
        assert_eq!(
            engine.source.calls.lock().unwrap().len(),
            calls_after_first,
            "abgelehnte Basis wird nicht auf jedem Takt wiederholt"
        );
    }

    #[test]
    fn only_identical_candles_are_shared_and_only_within_one_sync() {
        let start = ts("2026-12-04T21:00:00Z").as_second();
        let sat = ts("2026-12-05T12:00:00Z");
        let bar = |time, price| Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        };
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:SP500".into(), "xyz:XYZ100".into()]),
            anchors: Mutex::new(HashMap::from([
                ("xyz:SP500".into(), 100.0),
                ("xyz:XYZ100".into(), 100.0),
            ])),
            candles: Mutex::new(HashMap::from([(
                ("xyz:SP500".into(), "1h".into()),
                vec![bar(start, 100.0), bar(start + 3600, 110.0)],
            )])),
            fail_candles: Mutex::new(false),
            mids: HashMap::new(),
            calls: Mutex::new(Vec::new()),
        };
        let mut engine = Engine::new(src, true);
        let mut events = Vec::new();
        let watch = |chart, symbol, bar_size: BarSize, price| ChartWatch {
            chart,
            generation: 1,
            instrument: stock(chart as i64, symbol),
            bar_size,
            last_ib_bar: Some(bar(start - bar_size.seconds(), price)),
            ib_covered_at: Some(start),
            ib_live: false,
            extended_hours: false,
        };
        engine.set_charts(
            vec![
                watch(1, "SPY", BarSize::H1, 200.0),
                watch(2, "QQQ", BarSize::H1, 250.0),
                watch(3, "SPY", BarSize::M5, 200.0),
                watch(4, "VOO", BarSize::H4, 300.0),
                watch(5, "IVV", BarSize::H1, 400.0),
            ],
            &mut events,
        );
        let take_requests = |engine: &Engine<FakeSource>| {
            engine
                .source
                .calls
                .lock()
                .unwrap()
                .drain(..)
                .filter(|s| s.starts_with("candles:"))
                .count()
        };
        let t = Instant::now();
        engine.step(sat, t, &mut events);
        // H1 und H4 holen beide 1h. Andere Coins oder Intervalle bleiben getrennt.
        assert_eq!(take_requests(&engine), 3);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, WeekendEvent::ChartSnapshot { .. }))
                .count(),
            5
        );
        for (chart, close) in [(1, 220.0), (4, 330.0), (5, 440.0)] {
            assert!(events.iter().any(|e| matches!(e,
                WeekendEvent::ChartSnapshot { chart: id, info, bars, .. }
                if *id == chart && info.stale && bars.last().unwrap().close == close)));
        }
        let wanted = engine.wanted_subs(sat);
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&wanted);
        // Ein Chart braucht die ganze Lücke, die beiden anderen nur die letzte Stunde.
        engine.chart_states.get_mut(&1).unwrap().resync_from = Some(start);
        engine
            .source
            .candles
            .lock()
            .unwrap()
            .get_mut(&("xyz:SP500".into(), "1h".into()))
            .unwrap()[1] = bar(start + 3600, 120.0);
        events.clear();
        engine.step(sat, t + Duration::from_secs(1), &mut events);
        assert_eq!(take_requests(&engine), 4);
        for (chart, close) in [(1, 240.0), (4, 360.0), (5, 480.0)] {
            assert!(events.iter().any(|e| matches!(e,
                WeekendEvent::ChartSnapshot { chart: id, info, bars, .. }
                if *id == chart && !info.stale && bars.last().unwrap().close == close)));
        }

        // Bei einem Fehler darf der nächste Chart selbst anfragen. Jeder Chart
        // behält seinen Lückenanfang und die eigene Frist für den nächsten Versuch.
        let lost = t + Duration::from_secs(2);
        engine.on_ws_disconnected(lost, &mut events);
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&wanted);
        *engine.source.fail_candles.lock().unwrap() = true;
        events.clear();
        engine.step(sat, lost, &mut events);
        assert!(events.is_empty());
        assert_eq!(take_requests(&engine), 5);
        assert_eq!(engine.chart_retry.len(), 5);
        *engine.source.fail_candles.lock().unwrap() = false;
        engine.step(sat, lost + Duration::from_secs(1), &mut events);
        assert_eq!(take_requests(&engine), 0);
        engine.step(sat, lost + FETCH_RETRY, &mut events);
        assert_eq!(take_requests(&engine), 3);
        assert!(engine.chart_retry.is_empty());
        assert_eq!(events.len(), 5);
    }

    #[test]
    fn reconnect_gap_start_is_preserved_across_failed_backfill_retries() {
        let fri_close = ts("2026-12-04T22:00:00Z").as_second();
        let sat = ts("2026-12-05T12:00:00Z");
        let bar_at = |t: i64, p: f64| Bar {
            time: t,
            open: p,
            high: p,
            low: p,
            close: p,
            volume: 0.0,
        };
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:SP500".into()]),
            anchors: Mutex::new(HashMap::from([("xyz:SP500".into(), 6000.0)])),
            candles: Mutex::new(HashMap::from([(
                ("xyz:SP500".into(), "5m".into()),
                vec![bar_at(fri_close, 6000.0)],
            )])),
            fail_candles: Mutex::new(false),
            mids: HashMap::new(),
            calls: Mutex::new(Vec::new()),
        };
        let mut engine = Engine::new(src, true);
        let mut events = Vec::new();
        let es = es_instrument();
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 1,
                instrument: es,
                bar_size: BarSize::M5,
                last_ib_bar: Some(bar_at(fri_close - 300, 6050.0)),
                ib_covered_at: Some(fri_close),
                ib_live: false,
                extended_hours: false,
            }],
            &mut events,
        );
        let t0 = Instant::now();
        engine.step(sat, t0, &mut events);
        let wanted = engine.wanted_subs(sat);
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&wanted);
        engine.step(sat, t0 + Duration::from_secs(1), &mut events);
        events.clear();

        // Abriss: währenddessen entsteht eine Lücke (fri_close + 300 fehlt).
        engine.on_ws_disconnected(t0 + Duration::from_secs(2), &mut events);
        // Neuaufbau: erster REST-Backfill scheitert!
        *engine.source.fail_candles.lock().unwrap() = true;
        engine.on_ws_connected();
        engine.on_ws_subs_synced(&wanted);
        engine.step(sat, t0 + Duration::from_secs(5), &mut events);
        events.clear();

        // Während der Retry-Pause schickt WS bereits die übernächste Kerze (+600).
        engine.on_ws_message(
            WsMessage::Candle {
                coin: "xyz:SP500".into(),
                interval: "5m".into(),
                bar: bar_at(fri_close + 600, 6020.0),
            },
            sat,
            &mut events,
        );
        // Darf noch NICHT als frisch markiert sein!
        assert!(matches!(
            events.last(),
            Some(WeekendEvent::ChartUpdate { stale: true, .. })
        ));
        events.clear();

        // Beim nächsten Retry liefert REST die fehlende Kerze (+300) ab dem alten
        // Lückenanfang (fri_close), nicht erst ab +600!
        *engine.source.fail_candles.lock().unwrap() = false;
        engine
            .source
            .candles
            .lock()
            .unwrap()
            .get_mut(&("xyz:SP500".into(), "5m".into()))
            .unwrap()
            .extend([
                bar_at(fri_close + 300, 6010.0),
                bar_at(fri_close + 600, 6020.0),
            ]);
        let t_retry = t0 + Duration::from_secs(5) + FETCH_RETRY + Duration::from_secs(1);
        engine.step(sat, t_retry, &mut events);
        match events.last() {
            Some(WeekendEvent::ChartSnapshot { info, bars, .. }) => {
                assert!(!info.stale);
                let times: Vec<i64> = bars.iter().map(|b| b.time).collect();
                assert_eq!(times, vec![fri_close, fri_close + 300, fri_close + 600]);
            }
            other => panic!("ChartSnapshot mit geschlossener Lücke erwartet: {other:?}"),
        }
    }

    #[test]
    fn active_coins_emitted_and_refresh_cache_for_evicts_only_affected_symbol() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let sat: Timestamp = "2026-12-05T15:00:00Z".parse().unwrap();
        let fri_close: i64 = "2026-12-04T21:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        // Rein synthetische Kontrakt-IDs und Preise (keine Marktdaten).
        let ibit = stock(101, "IBIT");
        let ant = stock(102, "ANT");
        let src = FakeSource {
            coins: Mutex::new(vec!["BTC".into(), "xyz:ANT".into()]),
            anchors: Mutex::new(HashMap::from([
                ("BTC".into(), 100_000.0),
                ("xyz:ANT".into(), 100.0),
            ])),
            candles: Mutex::new(HashMap::new()),
            fail_candles: Mutex::new(false),
            mids: HashMap::from([("BTC".into(), 90_000.0), ("xyz:ANT".into(), 102.0)]),
            calls: Mutex::new(Vec::new()),
        };
        let ready = std::sync::Arc::new(AtomicBool::new(false));
        let ant_lookups = std::sync::Arc::new(AtomicUsize::new(0));
        let ready_cb = ready.clone();
        let ant_lookups_cb = ant_lookups.clone();
        let ibit_cb = ibit.clone();
        let ant_cb = ant.clone();
        let mut engine = Engine::with_cache(
            src,
            move |key: &str, _wall: Timestamp| match key {
                "ANT" => {
                    ant_lookups_cb.fetch_add(1, Ordering::Relaxed);
                    Some(QuoteRef {
                        instrument: ant_cb.clone(),
                        bar: Bar {
                            time: fri_close - 3600,
                            open: 100.0,
                            high: 100.0,
                            low: 100.0,
                            close: 100.0,
                            volume: 0.0,
                        },
                        bar_size: BarSize::H1,
                        ib_covered_at: Some(fri_close + 60),
                        ib_live: false,
                    })
                }
                "IBIT" if ready_cb.load(Ordering::Relaxed) => Some(QuoteRef {
                    instrument: ibit_cb.clone(),
                    bar: Bar {
                        time: fri_close - 3600,
                        open: 50.0,
                        high: 50.0,
                        low: 50.0,
                        close: 50.0,
                        volume: 0.0,
                    },
                    bar_size: BarSize::H1,
                    ib_covered_at: Some(fri_close + 60),
                    ib_live: false,
                }),
                _ => None,
            },
            true,
        );
        engine.set_quotes(vec![
            QuoteWatch {
                key: "ANT".into(),
                open_pane: None,
            },
            QuoteWatch {
                key: "IBIT".into(),
                open_pane: None,
            },
        ]);
        let mut events = Vec::new();
        let t0 = Instant::now();
        engine.step(sat, t0, &mut events);
        // ActiveCoins wird gemeldet; ANT ist sofort da, IBIT hat noch keinen IB-Cache.
        assert!(events.iter().any(|e| matches!(
            e,
            WeekendEvent::ActiveCoins(c)
                if c.contains(&"BTC".to_owned()) && c.contains(&"xyz:ANT".to_owned())
        )));
        assert_eq!(ant_lookups.load(Ordering::Relaxed), 1);
        events.clear();

        // IB-Vorlader frischt nur IBIT auf und invalidiert gezielt nur con_id 101 / "IBIT":
        // IBIT erscheint sofort (ohne 30s CACHE_LOOKUP_TTL), ANT wird NICHT erneut
        // von der Platte nachgeschlagen!
        ready.store(true, Ordering::Relaxed);
        engine.refresh_cache_for(101, &["IBIT".to_owned()]);
        engine.step(sat, t0 + EMIT_QUOTES_EVERY, &mut events);
        assert_eq!(ant_lookups.load(Ordering::Relaxed), 1);
        let quotes = events
            .iter()
            .find_map(|e| match e {
                WeekendEvent::Quotes(q) => Some(q),
                _ => None,
            })
            .expect("WeekendEvent::Quotes nach refresh_cache_for erwartet");
        let ibit_q = quotes.iter().find(|q| q.key == "IBIT").unwrap();
        assert_eq!(ibit_q.coin, "BTC");
        assert_eq!(ibit_q.price, 45.0);
    }

    #[test]
    fn coarse_future_chart_uses_fine_holiday_anchor_on_early_close() {
        struct HolidayCache {
            es: Instrument,
            fine: QuoteRef,
        }
        impl QuoteCacheLookup for HolidayCache {
            fn lookup(&mut self, _key: &str, _wall: Timestamp) -> Option<QuoteRef> {
                None
            }
            fn lookup_instrument(
                &mut self,
                instrument: &Instrument,
                _wall: Timestamp,
            ) -> Option<QuoteRef> {
                (instrument.con_id == self.es.con_id).then(|| self.fine.clone())
            }
        }
        // Black Friday 2026-11-27: ES schließt um 12:15 CST (18:15 UTC),
        // Wochenendfenster beginnt 16:00 CST (22:00 UTC).
        let sat = ts("2026-11-28T12:00:00Z");
        let anchor_sec = ts("2026-11-27T18:15:00Z").as_second();
        let win_start = ts("2026-11-27T22:00:00Z").as_second();
        let es = es_instrument();
        let src = FakeSource {
            coins: Mutex::new(vec!["xyz:SP500".into()]),
            anchors: Mutex::new(HashMap::from([("xyz:SP500".into(), 6000.0)])),
            candles: Mutex::new(HashMap::from([(
                ("xyz:SP500".into(), "1h".into()),
                vec![Bar {
                    time: win_start,
                    open: 6000.0,
                    high: 6060.0,
                    low: 5940.0,
                    close: 6060.0,
                    volume: 0.0,
                }],
            )])),
            fail_candles: Mutex::new(false),
            mids: HashMap::new(),
            calls: Mutex::new(Vec::new()),
        };
        let cache = HolidayCache {
            es: es.clone(),
            fine: QuoteRef {
                instrument: es.clone(),
                bar: Bar {
                    time: anchor_sec - 300,
                    open: 6050.0,
                    high: 6050.0,
                    low: 6050.0,
                    close: 6050.0,
                    volume: 0.0,
                },
                bar_size: BarSize::M5,
                ib_covered_at: Some(win_start + 60),
                ib_live: false,
            },
        };
        let mut engine = Engine::with_cache(src, cache, true);
        let mut events = Vec::new();
        // 1h-Chart endet mit der 12:00-CST-Kerze; ohne 5m-Cache würde anchor_time_of ablehnen.
        engine.set_charts(
            vec![ChartWatch {
                chart: 1,
                generation: 1,
                instrument: es,
                bar_size: BarSize::H1,
                last_ib_bar: Some(Bar {
                    time: ts("2026-11-27T18:00:00Z").as_second(),
                    open: 6040.0,
                    high: 6055.0,
                    low: 6040.0,
                    close: 6050.0,
                    volume: 0.0,
                }),
                ib_covered_at: Some(win_start + 60),
                ib_live: true,
                extended_hours: false,
            }],
            &mut events,
        );
        engine.step(sat, Instant::now(), &mut events);
        let snap = events.iter().find_map(|e| match e {
            WeekendEvent::ChartSnapshot { info, bars, .. } => Some((info, bars)),
            _ => None,
        });
        let (info, bars) = snap.expect("1h-Chart muss feinen 5m-Feiertagsanker übernehmen");
        assert_eq!(info.anchor.time, anchor_sec);
        assert_eq!(bars.len(), 1);
        // +1 % auf HL (6000 -> 6060) skaliert 6050 -> 6110.50.
        assert_eq!(bars[0].close, 6110.5);
    }
}
