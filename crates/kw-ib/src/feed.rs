//! Gemeinsamer Stream einer Reihe (Funktion „Leistung“).
//!
//! Je Verbindung und Reihe ([`SeriesKey`]: conId, Kerzengröße, reguläre
//! Handelszeit) gibt es höchstens einen Stream. Ein eigener Thread hält das
//! Abo, führt die Reihe und verteilt alles an die Charts, die ihn abonniert
//! haben ([`Tap`]). Ein Chart, der dazukommt (Befehl + N), bekommt sofort
//! den Stand als Snapshot, ohne eigene Abfrage. Jeder Chart behält seinen Supervisor, seine
//! Sitzungsnummern und seine Neustarts ([`crate::worker`]).
//!
//! - **Abfrage:** voll ([`default_duration`]) oder nur die Lücke seit dem
//!   Cache ([`kw_core::cache::plan`], erst beim Belegen der Bremse
//!   gerechnet); die Bremse wird unterbrechbar abgewartet. Lehnt die TWS
//!   die kurze Abfrage ab, wird einmal voll abgefragt ([`Tapped::Redo`]);
//!   eine abgelehnte Dauer in Sekunden gilt für den Rest des Programms als
//!   nicht nutzbar.
//! - **Snapshot:** Kerzen bis `End` wie bisher geprüft ([`Series::new`]).
//!   Nach einer kurzen Abfrage prüft [`kw_core::cache::merge`] den Überlapp
//!   und führt Cache und Antwort zusammen, nach einer vollen
//!   [`kw_core::cache::agrees`]. Weicht eine bestätigte Kerze ab (etwa
//!   Split), gilt der Cache der Reihe nicht mehr: Der Hub zählt ihre
//!   Epoche hoch ([`Hub::invalidate`]), nach einer kurzen Abfrage wird
//!   voll nachgeladen. Jeder Snapshot trägt die Epoche; ein Chart mit
//!   Daten einer älteren ersetzt alles.
//! - **Verteilen:** Snapshot, Updates, abgewiesene Updates, Meldungen und
//!   Fehler des Abos gehen an jeden Abonnenten. Ein Fehler oder das Ende des
//!   Abos beendet den Stream; die Charts starten neu.
//! - **Neustart:** Verlässt ein Chart den Stream wegen eines Neustarts
//!   ([`Tap::abandon`]), nimmt der Stream keine neuen Abonnenten mehr an;
//!   der nächste Versuch fragt neu ab, statt sich an einen gestörten Stream
//!   zu hängen. Die übrigen Abonnenten behalten ihn, bis sie selbst gehen.
//! - **Ende:** ohne Abonnenten bricht der Thread das Abo ab und endet.
//! - **Cache:** Nach dem Snapshot, danach höchstens alle [`SAVE_EVERY`] bei
//!   Änderungen und am Ende geht die Reihe an den Hub (Speicher und Platte,
//!   [`Hub::store_series`]); mit `--record` hat der Hub keinen Cache, und
//!   jede Abfrage ist voll wie bisher.
//! - **Fortlaufend** ([`crate::continuous`], [`Hub::tap_continuous`]): Der
//!   Stream führt nur Kerzen des aktuellen Kontrakts in seinem Abschnitt
//!   ([`Start::section`]): ab seiner Grenze und vor der Grenze des nächsten
//!   Rolls, im Snapshot wie in Updates ([`continuous::Section`]); Abfrage
//!   ab Cache und Prüfung gelten nur diesem Teil.
//!   Die zurückgerechneten Vormonate aus dem Cache ([`Start::older`]) kommen
//!   mit dem ersten Snapshot wieder davor, wenn er an sie anschließt
//!   ([`continuous::joins`]).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use ibapi::market_data::historical::{Duration as IbDuration, HistoricalDataFrame};
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use kw_core::cache::{self, CachedSeries, Fetch, Lookback};
use kw_core::{Bar, Instrument, LiveSeries, Series, Span};

use crate::cache::SeriesKey;
use crate::classify::ErrorClass;
use crate::continuous;
use crate::hub::Hub;
use crate::ib::{IbError, Session, default_duration, map_bars};
use crate::lines::{Line, METER};

/// So lange liest der Thread am Stück; danach schaut er nach Abonnenten.
const SLICE: Duration = Duration::from_millis(100);
/// Eine laufende Reihe wird höchstens so oft gespeichert.
pub const SAVE_EVERY: Duration = Duration::from_secs(60);

/// Die TWS hat eine Dauer in Sekunden abgelehnt: ab dann Tage.
static SECONDS_REFUSED: AtomicBool = AtomicBool::new(false);
static NEXT_TAP: AtomicU64 = AtomicU64::new(1);

/// `false`, sobald die TWS eine Dauer in Sekunden einmal abgelehnt hat.
pub fn seconds_allowed() -> bool {
    !SECONDS_REFUSED.load(Ordering::Relaxed)
}

/// Dauer der IB-Abfrage.
pub fn ib_duration(fetch: Fetch, bar_size: kw_core::BarSize) -> IbDuration {
    let n = |v: i64| i32::try_from(v).unwrap_or(i32::MAX);
    match fetch {
        Fetch::Full => default_duration(bar_size),
        Fetch::Delta { lookback, .. } => match lookback {
            Lookback::Seconds(s) => IbDuration::seconds(n(s)),
            Lookback::Days(d) => IbDuration::days(n(d)),
            Lookback::Weeks(w) => IbDuration::weeks(n(w)),
        },
    }
}

/// Was ein Abonnent bekommt.
#[derive(Debug, Clone)]
pub enum Tapped {
    /// Die Abfrage ist an die TWS gesendet; erst ab jetzt läuft die Frist
    /// für den Snapshot (Codex Leistung R1). Kommt nach einem Rückfall auf
    /// die volle Abfrage noch einmal.
    Sent,
    /// Die Abfrage wird voll wiederholt; die Frist beginnt neu, bis
    /// [`Self::Sent`] wieder kommt (Codex Leistung R2).
    Redo,
    /// Ganze Reihe bis zur Abfragezeit; `epoch` der Reihe im Hub
    /// ([`Hub::epoch`]): Zeigt ein Chart Daten einer anderen, gilt
    /// dort alles Bisherige nicht mehr.
    Snapshot {
        span: Span,
        bars: Vec<Bar>,
        rejected: u32,
        epoch: u64,
    },
    Update(Bar),
    /// Ein Update verletzte eine Prüfregel.
    Rejected,
    /// Meldung auf dem Abo, die es nicht beendet.
    Notice(ibapi::notices::Notice),
    /// Die Abfrage des Streams scheiterte.
    Failed(IbError),
    /// Fehler, der das Abo beendet.
    Error(IbError),
}

/// Stand nach dem ersten Snapshot.
struct Ready {
    series: LiveSeries,
    span: Span,
    epoch: u64,
    verified: i64,
    /// Zeitpunkt (Unix-Sekunden) der jüngsten IB-Live-/Snapshot-Antwort.
    fetched_at: i64,
    /// Zählt jede Änderung; `saved` ist der zuletzt sicher gespeicherte.
    revision: u64,
    saved: u64,
}

/// So viele verschiedene Meldungen hebt der Stream für spätere Charts auf.
const KEPT_NOTICES: usize = 32;

struct State {
    subscribers: Vec<(u64, Sender<Tapped>)>,
    /// Keine neuen Abonnenten mehr (Neustart eines Charts, letzter
    /// Abonnent weg, Fehler).
    closed: bool,
    ended: bool,
    /// Die laufende Abfrage ist gesendet.
    sent: bool,
    /// Meldungen auf der laufenden Abfrage, je Code die letzte, etwa
    /// „verzögerte Daten“: Ein Chart, der später dazukommt, bekommt sie
    /// auch (Codex Leistung R1, R2).
    notices: Vec<ibapi::notices::Notice>,
    ready: Option<Ready>,
}

static NEXT_FEED: AtomicU64 = AtomicU64::new(1);

/// Ein Stream einer Reihe auf einer Verbindung.
pub struct Feed {
    id: u64,
    key: SeriesKey,
    link: u64,
    state: Mutex<State>,
}

impl Feed {
    pub(crate) fn new(key: SeriesKey, link: u64) -> Feed {
        Feed {
            id: NEXT_FEED.fetch_add(1, Ordering::Relaxed),
            key,
            link,
            state: Mutex::new(State {
                subscribers: Vec::new(),
                closed: false,
                ended: false,
                sent: false,
                notices: Vec::new(),
                ready: None,
            }),
        }
    }

    /// Nummer des Streams, eindeutig im Programm.
    pub fn id(&self) -> u64 {
        self.id
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn key(&self) -> SeriesKey {
        self.key
    }

    pub fn link(&self) -> u64 {
        self.link
    }

    /// `false`, sobald der Stream endete.
    #[cfg(test)]
    pub(crate) fn is_alive(&self) -> bool {
        !self.lock().ended
    }

    /// Neuer Abonnent; was er verpasst hat (gesendet, Meldungen,
    /// Snapshot), kommt sofort. `None`, wenn der Stream keine Abonnenten
    /// mehr annimmt.
    pub(crate) fn subscribe(self: &Arc<Self>) -> Option<Tap> {
        let mut st = self.lock();
        if st.closed || st.ended {
            return None;
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        if st.sent {
            let _ = tx.send(Tapped::Sent);
            for n in &st.notices {
                let _ = tx.send(Tapped::Notice(n.clone()));
            }
        }
        if let Some(r) = &st.ready {
            let bars = r.series.bars().to_vec();
            let to = bars.last().map_or(r.span.to, |b| b.time.max(r.span.to));
            let _ = tx.send(Tapped::Snapshot {
                span: Span {
                    from: r.span.from,
                    to,
                },
                bars,
                rejected: 0,
                epoch: r.epoch,
            });
        }
        let id = NEXT_TAP.fetch_add(1, Ordering::Relaxed);
        st.subscribers.push((id, tx));
        Some(Tap {
            id,
            rx,
            feed: self.clone(),
            terminated: Cell::new(false),
        })
    }

    #[cfg(test)]
    fn has_subscribers(&self) -> bool {
        !self.lock().subscribers.is_empty()
    }

    /// Ohne Abonnenten: keine neuen mehr annehmen und `true`. In einem
    /// Schritt, damit keiner einem Stream beitritt, der gerade aufgibt
    /// (Codex Leistung R1).
    fn close_if_alone(&self) -> bool {
        let mut st = self.lock();
        if st.subscribers.is_empty() {
            st.closed = true;
        }
        st.closed && st.subscribers.is_empty()
    }

    /// Letztes Element (Fehler): verteilen und keine neuen Abonnenten mehr.
    fn finish(&self, item: Tapped) {
        let mut st = self.lock();
        Feed::send_all(&mut st, &item);
        st.closed = true;
    }

    /// Die Abfrage ist gesendet.
    fn dispatched(&self) {
        let mut st = self.lock();
        st.sent = true;
        Feed::send_all(&mut st, &Tapped::Sent);
    }

    /// Eine neue Abfrage folgt (Rückfall auf voll). Ihre Meldungen gelten
    /// für sich; die Charts setzen „verzögert“ beim nächsten
    /// [`Tapped::Sent`] zurück (Codex und Gemini Leistung R2).
    fn redo(&self) {
        let mut st = self.lock();
        st.sent = false;
        st.notices.clear();
        Feed::send_all(&mut st, &Tapped::Redo);
    }

    /// Keine neuen Abonnenten mehr (Abo zu Ende, Reihe verworfen).
    pub(crate) fn close(&self) {
        self.lock().closed = true;
    }

    /// Meldung auf dem Abo: verteilen und für spätere Charts merken, je
    /// Code die letzte.
    fn notice(&self, n: ibapi::notices::Notice) {
        let mut st = self.lock();
        st.notices.retain(|k| k.code != n.code);
        if st.notices.len() < KEPT_NOTICES {
            st.notices.push(n.clone());
        }
        Feed::send_all(&mut st, &Tapped::Notice(n));
    }

    fn is_ready(&self) -> bool {
        self.lock().ready.is_some()
    }

    fn send_all(st: &mut State, item: &Tapped) {
        st.subscribers
            .retain(|(_, tx)| tx.send(item.clone()).is_ok());
    }

    fn broadcast(&self, item: Tapped) {
        Feed::send_all(&mut self.lock(), &item);
    }

    /// Der Snapshot ist da: merken und verteilen.
    pub(crate) fn ready(
        &self,
        series: LiveSeries,
        span: Span,
        rejected: u32,
        epoch: u64,
        verified: i64,
    ) {
        let mut st = self.lock();
        let item = Tapped::Snapshot {
            span,
            bars: series.bars().to_vec(),
            rejected,
            epoch,
        };
        st.ready = Some(Ready {
            series,
            span,
            epoch,
            verified,
            fetched_at: jiff::Timestamp::now().as_second(),
            revision: 1,
            saved: 0,
        });
        Feed::send_all(&mut st, &item);
    }

    fn update(&self, bar: Bar) {
        let mut st = self.lock();
        if let Some(r) = st.ready.as_mut()
            && r.series.update(1, bar) == Ok(true)
        {
            r.fetched_at = jiff::Timestamp::now().as_second();
            r.revision += 1;
        }
        Feed::send_all(&mut st, &Tapped::Update(bar));
    }

    /// Ältere Kerzen bis `before` vor den Anfang der Reihe
    /// ([`crate::backfill`]); sie kommen mit dem nächsten Speichern in den
    /// Cache und mit dem Snapshot zu später dazukommenden Charts. Nur, wenn
    /// die Reihe nicht nach `before` beginnt: sonst bliebe eine Lücke
    /// (Gemini Schneller R1). Zahl der neuen Kerzen; vor dem Snapshot keine.
    pub(crate) fn prepend(&self, before: i64, bars: &[Bar]) -> usize {
        let mut st = self.lock();
        let Some(r) = st.ready.as_mut() else {
            return 0;
        };
        if r.series.bars().first().is_none_or(|b| b.time > before) {
            return 0;
        }
        match r.series.prepend(bars.to_vec()) {
            Ok(0) | Err(_) => 0,
            Ok(n) => {
                r.revision += 1;
                n
            }
        }
    }

    /// Stand der Reihe für den Cache; `None` vor dem Snapshot.
    pub(crate) fn current(&self) -> Option<CachedSeries> {
        let st = self.lock();
        let r = st.ready.as_ref()?;
        Some(CachedSeries::of(&r.series, r.verified).with_saved_at(Some(r.fetched_at)))
    }

    /// Letzte Kerze und Zeitpunkt der jüngsten IB-Antwort, ohne den ganzen
    /// Kerzenvektor zu kopieren.
    pub(crate) fn tail(&self) -> Option<(Bar, i64)> {
        let st = self.lock();
        let r = st.ready.as_ref()?;
        Some((*r.series.bars().last()?, r.fetched_at))
    }

    /// Stand mit seiner Nummer, wenn er noch nicht gespeichert ist.
    pub(crate) fn unsaved(&self) -> Option<(CachedSeries, u64)> {
        let st = self.lock();
        let r = st.ready.as_ref()?;
        (r.revision != r.saved).then(|| {
            (
                CachedSeries::of(&r.series, r.verified).with_saved_at(Some(r.fetched_at)),
                r.revision,
            )
        })
    }

    /// Der Stand `revision` ist gespeichert; erst nach Erfolg (Codex
    /// Leistung R2).
    pub(crate) fn mark_saved(&self, revision: u64) {
        if let Some(r) = self.lock().ready.as_mut() {
            r.saved = r.saved.max(revision);
        }
    }

    pub(crate) fn end(&self) {
        let mut st = self.lock();
        st.ended = true;
        st.subscribers.clear();
    }
}

/// Abonnement eines Charts. Fallen gelassen verlässt es den Stream.
pub struct Tap {
    id: u64,
    rx: Receiver<Tapped>,
    feed: Arc<Feed>,
    terminated: Cell<bool>,
}

impl Tap {
    /// Nächstes Element, höchstens `wait` abgewartet; `None` bei Frist oder
    /// Ende ([`Self::is_terminated`]).
    pub fn next_timeout(&self, wait: Duration) -> Option<Tapped> {
        match self.rx.recv_timeout(wait) {
            Ok(item) => Some(item),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.terminated.set(true);
                None
            }
        }
    }

    /// Empfänger, damit der Worker zugleich auf Befehle warten kann
    /// ([`crate::worker`]); danach [`Self::received`].
    pub(crate) fn receiver(&self) -> &Receiver<Tapped> {
        &self.rx
    }

    /// Ergebnis eines Empfangs über [`Self::receiver`]; ein geschlossener
    /// Kanal gilt als Ende ([`Self::is_terminated`]).
    pub(crate) fn received(
        &self,
        item: Result<Tapped, crossbeam_channel::RecvError>,
    ) -> Option<Tapped> {
        match item {
            Ok(item) => Some(item),
            Err(_) => {
                self.terminated.set(true);
                None
            }
        }
    }

    /// Nächstes Element ohne Warten.
    pub fn try_next(&self) -> Option<Tapped> {
        match self.rx.try_recv() {
            Ok(item) => Some(item),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.terminated.set(true);
                None
            }
        }
    }

    /// `true`, sobald der Stream endete und alles gelesen ist.
    pub fn is_terminated(&self) -> bool {
        self.terminated.get()
    }

    pub fn key(&self) -> SeriesKey {
        self.feed.key
    }

    /// Verlassen wegen eines Neustarts: Der Stream nimmt keine neuen
    /// Abonnenten mehr an.
    pub fn abandon(self) {
        self.feed.lock().closed = true;
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        let id = self.id;
        self.feed.lock().subscribers.retain(|(i, _)| *i != id);
    }
}

/// Was der Thread zum Start braucht.
pub(crate) struct Start {
    pub hub: Arc<Hub>,
    pub feed: Arc<Feed>,
    /// Eigene Session an der Verbindung.
    pub session: Session,
    pub instrument: Instrument,
    /// Cache der Reihe: Grundlage der kurzen Abfrage und Prüfung der
    /// vollen. Bei einer fortlaufenden Reihe nur der Teil ab [`Self::trim`].
    pub base: Option<CachedSeries>,
    /// Epoche der Reihe im Hub beim Start.
    pub epoch: u64,
    /// Fortlaufende Reihe: Abschnitt des aktuellen Kontrakts in dieser
    /// Kerzengröße ([`crate::continuous::Chain::section`]). Kerzen außerhalb
    /// fallen weg, im Snapshot und in Updates.
    pub section: Option<continuous::Section>,
    /// Fortlaufende Reihe: Kerzen des Caches vor dem Abschnitt, die
    /// zurückgerechneten Vormonate.
    pub older: Vec<Bar>,
}

pub(crate) fn spawn(start: Start) -> std::io::Result<()> {
    thread::Builder::new()
        .name("kw-ib-feed".into())
        .spawn(move || run(start))
        .map(|_| ())
}

/// Bricht das Abo ab, in einem abgelösten Thread.
fn cancel(sub: Line<Subscription<HistoricalDataFrame>>) {
    let spawned = thread::Builder::new()
        .name("kw-ib-cancel".into())
        .spawn(move || {
            sub.cancel();
            drop(sub);
        });
    if let Err(e) = spawned {
        log::warn!("Abbruch des Abos ohne eigenen Thread nicht möglich: {e}");
    }
}

/// Speichert die Reihe im Hub, falls sie sich geändert hat und der
/// Stream sie schreiben darf ([`Hub::save_feed`]).
fn save(s: &Start) {
    s.hub.save_feed(&s.feed);
}

/// Was das Lesen eines Abos beendete.
enum Next {
    /// Alles vorbei; der Stream endet.
    Stop,
    /// Voll neu abfragen.
    Again,
}

fn describe(fetch: Fetch, duration: IbDuration) -> String {
    match fetch {
        Fetch::Full => format!("voll ({duration})"),
        Fetch::Delta { .. } => format!("ab Cache ({duration})"),
    }
}

fn run(mut s: Start) {
    let key = s.feed.key;
    let mut full = false;
    let mut fell_back = false;
    let mut epoch = s.epoch;
    loop {
        // Die Bremse unterbrechbar abwarten und den Platz in einem Schritt
        // belegen: Gehen alle Charts, fragt der Stream nicht mehr. Die Lücke
        // wird erst hier gerechnet, damit sie nach langem Warten noch bis
        // zum Anker reicht (Codex Leistung R2).
        let paced = loop {
            s.session.drain_notices();
            if s.feed.close_if_alone() {
                break None;
            }
            // Ohne Verbindung nicht weiter an der Bremse warten (Gemini
            // Leistung R2); die Charts starten neu.
            if !s.session.is_connected() {
                s.feed
                    .finish(Tapped::Error(IbError::ConnectionLost("Stream")));
                break None;
            }
            let fetch = if full {
                Fetch::Full
            } else {
                cache::plan(
                    s.base.as_ref(),
                    jiff::Timestamp::now().as_second(),
                    seconds_allowed(),
                )
            };
            let duration = ib_duration(fetch, key.bar_size);
            match s
                .session
                .reserve_stream(&s.instrument, key.bar_size, key.use_rth(), duration)
            {
                Ok(()) => break Some((fetch, duration)),
                Err(wait) => thread::sleep(wait.min(SLICE)),
            }
        };
        let Some((fetch, duration)) = paced else {
            break;
        };
        let sub =
            match s
                .session
                .stream_reserved(&s.instrument, key.bar_size, key.use_rth(), duration)
            {
                Ok(sub) => sub,
                Err(e) => {
                    log::warn!("Reihe {key}: {e}");
                    s.feed.finish(Tapped::Failed(e));
                    break;
                }
            };
        s.feed.dispatched();
        log::info!("Reihe {key}: Stream {}", describe(fetch, duration));
        match read(&mut s, sub, fetch, &mut epoch, &mut fell_back) {
            Next::Stop => break,
            Next::Again => full = true,
        }
    }
    // Erst speichern, dann abmelden: Das Programmende ([`Hub::flush`])
    // sieht den Stream, bis sein letzter Stand sicher ist (Codex Leistung R2).
    s.feed.end();
    save(&s);
    s.hub.feed_ended(&s.feed);
}

/// Liest ein Abo bis zu seinem Ende, einem Fehler oder dem letzten
/// Abonnenten.
fn read(
    s: &mut Start,
    sub: Line<Subscription<HistoricalDataFrame>>,
    fetch: Fetch,
    epoch: &mut u64,
    fell_back: &mut bool,
) -> Next {
    let key = s.feed.key;
    let zone = s.instrument.exchange_time_zone();
    let mut chunk: Vec<Bar> = Vec::new();
    let mut rejected = 0u32;
    let mut saved = Instant::now();
    loop {
        // Die eigene Session hat einen Strom globaler Meldungen; die Charts
        // lesen dieselben über ihre.
        s.session.drain_notices();
        if s.feed.close_if_alone() {
            cancel(sub);
            return Next::Stop;
        }
        let item = match sub.next_timeout(SLICE) {
            Some(item) => item,
            None if sub.is_terminated() => {
                log::info!("Reihe {key}: Abo beendet");
                s.feed.close();
                return Next::Stop;
            }
            None => {
                if saved.elapsed() >= SAVE_EVERY {
                    save(s);
                    saved = Instant::now();
                }
                continue;
            }
        };
        match item {
            Ok(SubscriptionItem::Data(HistoricalDataFrame::Bars(bars))) => {
                let mapped = map_bars(&bars, key.bar_size, zone.as_ref());
                rejected += mapped.rejected;
                chunk.extend(mapped.bars);
            }
            Ok(SubscriptionItem::Data(HistoricalDataFrame::End { start, end })) => {
                let span = Span {
                    from: start.unix_timestamp(),
                    to: end.unix_timestamp(),
                };
                if span.to < span.from {
                    // Die Reihe nähme den Snapshot nicht an und bliebe bei
                    // der alten Sitzung stehen (Codex S5 R2): neu anfragen.
                    s.feed.finish(Tapped::Error(IbError::Data(
                        "Snapshot mit umgekehrtem Zeitraum".into(),
                    )));
                    cancel(sub);
                    return Next::Stop;
                }
                let fresh = match Series::new(key.bar_size, std::mem::take(&mut chunk)) {
                    Ok(f) => f,
                    Err(e) => {
                        s.feed.finish(Tapped::Error(IbError::Data(format!(
                            "Snapshot ungültig: {e}"
                        ))));
                        cancel(sub);
                        return Next::Stop;
                    }
                };
                let asked_from = span.from;
                let (fresh, span) = match s.section {
                    Some(section) => {
                        let (kept, trimmed) = section.keep(fresh.bars(), span);
                        match Series::new(key.bar_size, kept) {
                            Ok(f) => (f, trimmed),
                            // Teil einer geprüften Reihe; kommt nicht vor.
                            Err(_) => (fresh, span),
                        }
                    }
                    None => (fresh, span),
                };
                let merged = match (fetch, s.base.as_ref()) {
                    (Fetch::Delta { anchor, .. }, Some(base)) => {
                        match cache::merge(base, anchor, span, fresh.bars()) {
                            Ok(m) => Some(m),
                            Err(e) => {
                                // Nur eine geänderte Kerze belegt, dass der
                                // Cache falsch ist; sonst voll laden und
                                // dort prüfen (Codex Leistung R2).
                                if matches!(e, cache::Mismatch::Changed { .. }) {
                                    log::warn!("Reihe {key}: Cache verworfen ({e}), lade voll");
                                    *epoch = s.hub.invalidate(s.feed.id, &key, *epoch);
                                    s.base = None;
                                    s.older.clear();
                                } else {
                                    log::warn!("Reihe {key}: {e}, lade voll");
                                }
                                s.feed.redo();
                                cancel(sub);
                                return Next::Again;
                            }
                        }
                    }
                    (Fetch::Full, Some(base)) => {
                        // Auch eine volle Antwort muss zum Cache passen;
                        // sonst ersetzt sie in den Charts alles.
                        if let Err(e) = cache::agrees(base, fresh.bars()) {
                            log::warn!("Reihe {key}: Cache verworfen ({e})");
                            *epoch = s.hub.invalidate(s.feed.id, &key, *epoch);
                            s.base = None;
                            s.older.clear();
                        }
                        None
                    }
                    _ => None,
                };
                let with_cache = merged.is_some();
                let (mut series, mut span, verified) = match merged {
                    Some(m) => (m.series, m.span, m.verified),
                    None => {
                        let mut series = LiveSeries::new(key.bar_size);
                        let verified = fresh.bars().last().map_or(i64::MIN, |b| b.time);
                        if let Err(e) = series.snapshot(1, span, fresh.bars().to_vec()) {
                            log::warn!("Reihe {key}: {e}");
                        }
                        (series, span, verified)
                    }
                };
                // Fortlaufend: die Vormonate aus dem Cache wieder davor.
                let older = std::mem::take(&mut s.older);
                if let (Some(cut), false) = (s.section.and_then(|c| c.from), older.is_empty()) {
                    if continuous::joins(with_cache, asked_from, cut) {
                        if let Err(e) = continuous::put_older(&mut series, &mut span, older) {
                            log::warn!("Reihe {key}: Vormonate verworfen: {e}");
                        }
                    } else {
                        log::info!(
                            "Reihe {key}: {} Kerzen der Vormonate ohne Anschluss verworfen",
                            older.len()
                        );
                    }
                }
                log::info!(
                    "Reihe {key}: Snapshot mit {} Kerzen, davon {} abgefragt, {rejected} abgewiesen",
                    series.bars().len(),
                    fresh.len()
                );
                // Der Cache ist geprüft und eingeflossen.
                s.base = None;
                // Erst das Schreibrecht, dann der Stand: Ein Speichern
                // dazwischen (`flush`) findet ihn so schon schreibbar
                // (Gemini Leistung R3).
                s.hub.loaded(s.feed.id, &key, *epoch);
                s.feed.ready(series, span, rejected, *epoch, verified);
                rejected = 0;
                save(s);
                saved = Instant::now();
            }
            Ok(SubscriptionItem::Data(HistoricalDataFrame::Update(b))) => {
                let mapped = map_bars(&[b], key.bar_size, zone.as_ref());
                match mapped.bars.first() {
                    // Fortlaufend: Eine Kerze vor der Grenze gehört dem
                    // Vormonat, eine ab der Grenze des nächsten Rolls dem
                    // nächsten Kontrakt; der Snapshot hat sie auch nicht.
                    Some(bar) if s.section.is_some_and(|c| !c.admits(bar)) => {
                        log::debug!("Reihe {key}: Update außerhalb des Abschnitts übergangen");
                    }
                    Some(&bar) => s.feed.update(bar),
                    None => {
                        log::warn!("Reihe {key}: Update verletzt eine Prüfregel");
                        s.feed.broadcast(Tapped::Rejected);
                    }
                }
            }
            Ok(SubscriptionItem::Notice(n)) => s.feed.notice(n),
            Ok(SubscriptionItem::Gap(gap)) => {
                let e = IbError::from_gap(gap);
                log::warn!("Reihe {key}: {e}");
                s.feed.finish(Tapped::Error(e));
                cancel(sub);
                return Next::Stop;
            }
            Err(e) => {
                let e = IbError::from_api(e, "Stream");
                // Die TWS lehnt die kurze Abfrage ab (ungültig, 321) oder
                // hat für sie keine Daten: einmal voll. Bei unbekanntem
                // Kontrakt (200), Tempo, Berechtigung, Abbruch oder
                // Verbindung hülfe das nicht.
                let code = match &e {
                    IbError::Tws { code, .. } => Some(*code),
                    _ => None,
                };
                let refused = code == Some(321)
                    || (code.is_some()
                        && matches!(
                            e.class(),
                            None | Some(ErrorClass::NoData | ErrorClass::HmdsOther)
                        ));
                if let Fetch::Delta { lookback, .. } = fetch
                    && !*fell_back
                    && !s.feed.is_ready()
                    && refused
                {
                    log::warn!("Reihe {key}: Abfrage ab Cache abgelehnt ({e}), lade voll");
                    // Nur 321 sagt etwas über die Dauer in Sekunden.
                    if matches!(lookback, Lookback::Seconds(_)) && code == Some(321) {
                        SECONDS_REFUSED.store(true, Ordering::Relaxed);
                    }
                    *fell_back = true;
                    s.feed.redo();
                    cancel(sub);
                    return Next::Again;
                }
                log::warn!("Reihe {key}: {e}");
                if e.class() == Some(ErrorClass::LineLimit) {
                    METER.refused();
                }
                s.feed.finish(Tapped::Error(e));
                cancel(sub);
                return Next::Stop;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::BarSize;

    fn key() -> SeriesKey {
        SeriesKey {
            con_id: 1,
            bar_size: BarSize::M1,
            hours: crate::cache::SeriesHours::Full,
            continuous: false,
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 20.0,
            low: 5.0,
            close,
            volume: 0.0,
        }
    }

    fn snapshot(tap: &Tap) -> Option<(Span, Vec<Bar>, u64)> {
        match tap.next_timeout(Duration::from_millis(50))? {
            Tapped::Snapshot {
                span, bars, epoch, ..
            } => Some((span, bars, epoch)),
            other => panic!("Snapshot erwartet: {other:?}"),
        }
    }

    #[test]
    fn a_late_subscriber_gets_the_current_series_at_once() {
        let feed = Arc::new(Feed::new(key(), 1));
        let a = feed.subscribe().unwrap();
        assert!(a.try_next().is_none(), "vor dem Snapshot nichts");
        let mut series = LiveSeries::new(BarSize::M1);
        let span = Span { from: 0, to: 125 };
        series
            .snapshot(1, span, vec![bar(0, 10.0), bar(60, 11.0)])
            .unwrap();
        feed.ready(series, span, 2, 3, 60);
        assert_eq!(snapshot(&a).unwrap().1.len(), 2);
        feed.update(bar(120, 12.0));
        assert!(matches!(a.try_next(), Some(Tapped::Update(_))));
        // Der zweite Chart sieht die Kerze aus dem Update gleich mit.
        let b = feed.subscribe().unwrap();
        let (span, bars, epoch) = snapshot(&b).unwrap();
        assert_eq!(bars.len(), 3);
        assert_eq!(span, Span { from: 0, to: 125 });
        assert_eq!(epoch, 3);
        // Beide bekommen das nächste Update.
        feed.update(bar(120, 12.5));
        assert!(matches!(a.try_next(), Some(Tapped::Update(_))));
        assert!(matches!(b.try_next(), Some(Tapped::Update(_))));
        let (cached, revision) = feed.unsaved().unwrap();
        assert_eq!(cached.bars().len(), 3);
        assert_eq!(cached.verified(), 60);
        // Erst nach dem Speichern gilt der Stand als gesichert.
        assert!(feed.unsaved().is_some());
        feed.mark_saved(revision);
        assert_eq!(feed.unsaved(), None, "unverändert seit dem Speichern");
        assert!(feed.current().is_some());
    }

    #[test]
    fn leaving_and_abandoning_a_feed() {
        let feed = Arc::new(Feed::new(key(), 1));
        let a = feed.subscribe().unwrap();
        let b = feed.subscribe().unwrap();
        drop(a);
        assert!(feed.has_subscribers());
        // Ein Neustart: keine neuen Abonnenten mehr, b bleibt.
        b.abandon();
        assert!(!feed.has_subscribers());
        assert!(feed.subscribe().is_none());
        let feed = Arc::new(Feed::new(key(), 1));
        let c = feed.subscribe().unwrap();
        feed.broadcast(Tapped::Rejected);
        feed.end();
        assert!(matches!(c.try_next(), Some(Tapped::Rejected)));
        assert!(!c.is_terminated());
        assert!(c.try_next().is_none());
        assert!(c.is_terminated(), "Stream zu, alles gelesen");
        assert!(!feed.is_alive());
        assert!(feed.subscribe().is_none());
    }

    fn notice(code: i32) -> ibapi::notices::Notice {
        ibapi::notices::Notice {
            request_id: None,
            code,
            message: "test".into(),
            error_time: None,
            advanced_order_reject_json: None,
        }
    }

    #[test]
    fn a_late_subscriber_learns_what_the_others_saw() {
        // Codex Leistung R1: „gesendet“ und Meldungen wie „verzögert“
        // kommen auch bei einem Chart an, der später dazukommt.
        let feed = Arc::new(Feed::new(key(), 1));
        let a = feed.subscribe().unwrap();
        feed.dispatched();
        assert!(matches!(a.try_next(), Some(Tapped::Sent)));
        feed.notice(notice(10167));
        assert!(matches!(a.try_next(), Some(Tapped::Notice(_))));
        let mut series = LiveSeries::new(BarSize::M1);
        let span = Span { from: 0, to: 65 };
        series.snapshot(1, span, vec![bar(0, 10.0)]).unwrap();
        feed.ready(series, span, 0, 0, 0);
        let b = feed.subscribe().unwrap();
        assert!(matches!(b.try_next(), Some(Tapped::Sent)));
        assert!(matches!(b.try_next(), Some(Tapped::Notice(n)) if n.code == 10167));
        assert!(matches!(b.try_next(), Some(Tapped::Snapshot { .. })));
        // Je Code die letzte Meldung, auch nach vielen (Codex Leistung R2).
        let feed = Arc::new(Feed::new(key(), 1));
        let a = feed.subscribe().unwrap();
        feed.dispatched();
        for _ in 0..40 {
            feed.notice(notice(2104));
        }
        feed.notice(notice(10167));
        let codes = |tap: &Tap| -> Vec<i32> {
            std::iter::from_fn(|| tap.try_next())
                .filter_map(|t| match t {
                    Tapped::Notice(n) => Some(n.code),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(codes(&feed.subscribe().unwrap()), vec![2104, 10167]);
        // Rückfall auf voll: Wer da ist, erfährt es; wer jetzt kommt, wartet
        // auf „gesendet“. Meldungen gelten je Abfrage (Codex und Gemini
        // Leistung R2).
        feed.redo();
        let seen: Vec<Tapped> = std::iter::from_fn(|| a.try_next()).collect();
        assert!(matches!(seen.last(), Some(Tapped::Redo)));
        let c = feed.subscribe().unwrap();
        assert!(c.try_next().is_none());
        feed.dispatched();
        assert!(matches!(a.try_next(), Some(Tapped::Sent)));
        assert!(matches!(c.try_next(), Some(Tapped::Sent)));
        feed.notice(notice(10167));
        assert_eq!(codes(&feed.subscribe().unwrap()), vec![10167]);
    }

    #[test]
    fn a_feed_closes_admission_when_it_gives_up() {
        // Codex Leistung R1: Kein Chart tritt einem Stream bei, der gerade
        // ohne Abonnenten aufgibt oder mit einem Fehler endet.
        let feed = Arc::new(Feed::new(key(), 1));
        let a = feed.subscribe().unwrap();
        assert!(!feed.close_if_alone());
        drop(a);
        assert!(feed.close_if_alone());
        assert!(feed.subscribe().is_none());
        let feed = Arc::new(Feed::new(key(), 1));
        let b = feed.subscribe().unwrap();
        feed.finish(Tapped::Error(IbError::Data("weg".into())));
        assert!(matches!(b.try_next(), Some(Tapped::Error(_))));
        assert!(feed.subscribe().is_none());
    }

    #[test]
    fn durations_of_the_requests() {
        let delta = |lookback| Fetch::Delta {
            lookback,
            anchor: 0,
        };
        assert_eq!(
            ib_duration(Fetch::Full, BarSize::M5).to_string(),
            default_duration(BarSize::M5).to_string()
        );
        assert_eq!(
            ib_duration(delta(Lookback::Seconds(1200)), BarSize::M1).to_string(),
            "1200 S"
        );
        assert_eq!(
            ib_duration(delta(Lookback::Days(3)), BarSize::M5).to_string(),
            "3 D"
        );
        assert_eq!(
            ib_duration(delta(Lookback::Weeks(4)), BarSize::W1).to_string(),
            "4 W"
        );
    }
}
