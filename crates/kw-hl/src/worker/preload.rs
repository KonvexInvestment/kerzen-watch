//! Wochenendkerzen der Watchlist für das erste Bild nach einem Wechsel.
//! Nur bestätigte Watchlist-Anker und echte Rohkerzen. Ein bereits laufendes
//! Kerzen-Abo schließt die Lücke während des Hintergrundabrufs.
use super::*;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const MAX_STREAMS: usize = 50;
const REQUEST_GAP: Duration = Duration::from_secs(1);

#[derive(Clone, PartialEq)]
pub(super) struct Target {
    pub con_id: i64,
    pub market: MarketMatch,
    pub window: WeekendWindow,
    pub anchor: Anchor,
}

struct Series {
    sub: WsSub,
    window: WeekendWindow,
    bars: Vec<Bar>,
    ready: bool,
    retry: Option<Instant>,
    loading: Option<Receiver<Result<Vec<Bar>, HlError>>>,
}

impl Series {
    fn accepts(&self, market: &MarketMatch, interval: &str, window: WeekendWindow) -> bool {
        self.window == window
            && matches!(&self.sub, WsSub::Candle {coin, interval: i}
            if coin == &market.coin && i == interval)
    }

    fn complete(&mut self, result: Result<Vec<Bar>, HlError>, now: Instant) {
        self.loading = None;
        let mut bars = match result {
            Ok(bars) => bars,
            Err(e) => {
                log::warn!("Hyperliquid Vorladen {:?}: {e}", self.sub);
                Vec::new()
            }
        };
        bars.retain(|b| self.window.contains(b.time) && b.validate().is_ok());
        if bars.is_empty() {
            self.retry = Some(now + FETCH_RETRY);
            self.bars.clear();
            return;
        }
        // Vom Socket während des Abrufs eingetroffene Kerzen haben Vorrang.
        for b in self.bars.drain(..) {
            upsert_raw_bar(&mut bars, b);
        }
        self.bars = bars;
        self.ready = true;
        log::info!(
            "Hyperliquid vorgeladen {:?}: {} Kerzen",
            self.sub,
            self.bars.len()
        );
    }
}

pub(super) struct Job {
    pub coin: String,
    pub interval: String,
    pub start: i64,
    pub end: i64,
    pub reply: Sender<Result<Vec<Bar>, HlError>>,
}

impl Job {
    pub fn spawn(self, source: InfoApi) -> std::io::Result<JoinHandle<()>> {
        thread::Builder::new()
            .name("kw-hl-vorladen".into())
            .spawn(move || {
                let result =
                    source.candle_snapshot(&self.coin, &self.interval, self.start, self.end);
                let _ = self.reply.send(result);
            })
    }
}

#[derive(Default)]
pub(super) struct Cache {
    targets: Vec<Target>,
    interval: Option<&'static str>,
    series: Vec<Series>,
    next_fetch: Option<Instant>,
}

pub(super) type Shared = Arc<Mutex<Cache>>;

pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, Cache> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Cache {
    pub fn plan(&mut self, charts: &[ChartWatch], targets: Vec<Target>) {
        // Beim Umschalten fehlt kurz das aufgelöste Instrument. Dabei die
        // Zeitreihe behalten, abgemeldete Symbole aber trotzdem entfernen.
        let interval = if charts.is_empty() {
            self.interval
        } else {
            charts
                .iter()
                .filter(|c| !c.extended_hours)
                .find_map(|c| hl_interval(c.bar_size))
        };
        if self.interval == interval && self.targets == targets {
            return;
        }
        self.interval = interval;
        self.targets = targets;
        let Some(interval) = interval else {
            self.series.clear();
            return;
        };
        self.series.retain(|s| {
            self.targets
                .iter()
                .any(|t| s.accepts(&t.market, interval, t.window))
        });
        for t in &self.targets {
            if self.series.len() == MAX_STREAMS {
                break;
            }
            if self
                .series
                .iter()
                .any(|s| s.accepts(&t.market, interval, t.window))
            {
                continue;
            }
            self.series.push(Series {
                sub: WsSub::Candle {
                    coin: t.market.coin.clone(),
                    interval: interval.into(),
                },
                window: t.window,
                bars: Vec::new(),
                ready: false,
                retry: None,
                loading: None,
            });
        }
    }

    /// Einen bereits abgeglichenen offenen Chart beim Zurückwechseln
    /// wiederverwenden, ohne dieselbe Historie ein zweites Mal anzufragen.
    pub fn remember(&mut self, chart: &ActiveChart) {
        if chart.stale || chart.resync_from.is_some() || chart.raw_hl_bars.is_empty() {
            return;
        }
        if let Some(s) = self
            .series
            .iter_mut()
            .find(|s| !s.ready && s.accepts(&chart.matched, chart.interval, chart.window))
        {
            s.bars.clone_from(&chart.raw_hl_bars);
            s.loading = None;
            s.ready = true;
        }
    }

    pub fn subscriptions(&self, wall: Timestamp, subs: &mut BTreeSet<WsSub>) {
        subs.extend(
            self.series
                .iter()
                .filter(|s| s.window.contains(wall.as_second()))
                .map(|s| s.sub.clone()),
        );
    }

    pub fn update(&mut self, coin: &str, interval: &str, bar: Bar) {
        for s in &mut self.series {
            if (s.ready || s.loading.is_some())
                && s.window.contains(bar.time)
                && matches!(&s.sub, WsSub::Candle {coin: c, interval: i} if c == coin && i == interval)
            {
                upsert_raw_bar(&mut s.bars, bar);
            }
        }
    }

    /// Höchstens ein Abruf gleichzeitig. Weder der WebSocket noch das
    /// Fenster warten auf HTTP. Beim Entfernen einer Reihe wird auch der
    /// Empfänger verworfen, also keine alte Antwort nach einem Reconnect.
    pub fn poll(
        &mut self,
        subscribed: &BTreeSet<WsSub>,
        wall: Timestamp,
        now: Instant,
    ) -> Option<Job> {
        for s in &mut self.series {
            let Some(rx) = &s.loading else { continue };
            match rx.try_recv() {
                Ok(result) => s.complete(result, now),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    s.complete(Err(HlError::Http("Vorladen unterbrochen".into())), now);
                }
            }
        }
        if self.next_fetch.is_some_and(|t| now < t) {
            return None;
        }
        let end = wall.as_second();
        let s = self.series.iter_mut().find(|s| {
            !s.ready
                && s.window.contains(end)
                && subscribed.contains(&s.sub)
                && s.retry.is_none_or(|t| now >= t)
        })?;
        let WsSub::Candle { coin, interval } = s.sub.clone() else {
            return None;
        };
        let (reply, rx) = mpsc::channel();
        s.loading = Some(rx);
        self.next_fetch = Some(now + REQUEST_GAP);
        Some(Job {
            coin,
            interval,
            start: s.window.start,
            end,
            reply,
        })
    }

    pub fn raw(
        &self,
        market: &MarketMatch,
        interval: &str,
        window: WeekendWindow,
    ) -> Option<Vec<Bar>> {
        self.series
            .iter()
            .find(|s| s.ready && s.accepts(market, interval, window))
            .map(|s| s.bars.clone())
    }
}

/// Der Chart übernimmt nur die Rohdaten des passenden Markts. Schlusskurs,
/// Zeit, Rundung und Gültigkeit werden für seine eigene IB-Reihe bestimmt.
pub(super) fn preview(
    shared: &Shared,
    watch: &ChartWatch,
    wall: Timestamp,
) -> Option<WeekendEvent> {
    let inst = &watch.instrument;
    if inst.is_early() || watch.extended_hours {
        return None;
    }
    let last = watch.last_ib_bar?;
    let interval = hl_interval(watch.bar_size)?;
    let window = weekend_window(inst.kind, &inst.currency, wall)?;
    let tz = inst.exchange_time_zone()?;
    let time = anchor_time_of(
        &last,
        watch.bar_size,
        inst.kind,
        &inst.currency,
        &tz,
        watch.covered_at(wall),
        window,
    )?;
    let (market, anchor, raw) = {
        // Im Fenster nie auf einen Hintergrundzugriff warten.
        let cache = shared.try_lock().ok()?;
        let target = cache
            .targets
            .iter()
            .find(|t| t.con_id == inst.con_id && t.window == window && t.anchor.time == time)?;
        let market = &target.market;
        let anchor = Anchor::new(time, last.close, target.anchor.hl_price, market.inverted)?;
        if !anchor.sanity_check(market.kind) {
            return None;
        }
        (market.clone(), anchor, cache.raw(market, interval, window)?)
    };
    let decimals = Tick::of(inst.min_tick).map_or(2, |t| t.decimals());
    let bars = transform_weekend_bars(
        anchor,
        watch.bar_size,
        &tz,
        last.time,
        window,
        &raw,
        decimals,
    );
    if bars.is_empty() {
        return None;
    }
    Some(WeekendEvent::ChartSnapshot {
        chart: watch.chart,
        generation: watch.generation,
        info: WeekendInfo {
            coin: market.coin,
            kind: market.kind,
            anchor,
            window,
            stale: false,
        },
        bars,
    })
}
