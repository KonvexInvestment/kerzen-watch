//! Kurse der Watchlist (Funktion „Watchlist“): letzter Kurs und Schluss
//! des Vortags je Symbol, über die gemeinsame Verbindung ([`Hub`]).
//!
//! - Ein eigener Thread ([`QuoteWorker`]) für alle Fenster. Er hängt sich
//!   wie ein Chart an die Verbindung, beginnt aber nie selbst einen
//!   Versuch ([`Hub::current`]): Verbinden, Wartezeiten und Lebenszeichen
//!   sind Sache der Charts. Eine getrennte Verbindung sieht er an
//!   `is_connected` und hängt sich an die nächste.
//! - Kontrakte: zuerst aus dem Speicher des Hubs (ein Chart hat das Symbol
//!   gerade aufgelöst), sonst selbst gesucht, aber nur, wenn die Bremse
//!   [`QUIET`] lang frei war. So gehen Charts beim Start und beim Wechsel
//!   vor, und die Watchlist füllt sich in den Pausen. Gesucht wird in einem
//!   Hilfsthread an einer eigenen Session, damit eine langsame Suche die
//!   Kurse nicht anhält; reihum, damit ein scheiterndes Symbol die übrigen
//!   nicht aufhält (Codex Watchlist R1).
//! - Kurse: ein laufendes Abo (`reqMktData`) je Symbol, im Abstand
//!   [`SUBSCRIBE_GAP`]; nicht über die Bremse, die den Abfragen von Historie
//!   und Kontrakten gilt. Den Marktdatentyp schaltet das Programm nicht um
//!   (keine Einstellungen über die API): Fehlt ein Kursabo bei IB, steht
//!   „kein Abo“ in der Liste; liefert die TWS verzögerte Kurse, sind sie
//!   so markiert ([`QuoteRow::delayed`]).
//! - Veraltet ([`QuoteRow::stale`]) sind alle Kurse ohne Verbindung, nach
//!   1100 bis 1101/1102 und solange eine Kursfarm gestört ist (2103 bis
//!   2104). Nach 1101 (Daten verloren) wird jedes Abo neu gestellt, im
//!   selben Abstand wie neue Abos; ein neues Abo beginnt ohne alte Werte,
//!   damit kein neuer Kurs mit einem alten Schluss verrechnet wird.
//! - Die Vorschau der eigenen Watchlist aus `kurse.json` und vorhandenen
//!   Kerzen bleibt bis zum ersten Kurs getrennt vom Abo ([`QuoteStatus::Saved`]).
//! - Scheitert ein Symbol, versucht der Thread es nach [`RETRY`] erneut.
//!   Beantwortet die TWS die Kontraktsuche an der laufenden Verbindung mit
//!   „No security definition“ ([`NO_SECURITY_DEFINITION`], nicht die
//!   Meldung „ambiguous“ mit derselben Kennung) oder ohne einen Treffer,
//!   ruht das Symbol bis zur nächsten Verbindung (`Entry::parked`), statt
//!   jede Minute erneut anzufragen. Alle anderen Fehler, auch 321
//!   (ungültige Anfrage) und Fehler eines Abos, bleiben beim Takt von
//!   [`RETRY`]. Ein
//!   Futures-Kontrakt wird nach seinem Handelsende neu gesucht; bei einem
//!   festen Kontrakt über seine conId ([`InstrumentSpec::Contract`]) ergibt
//!   das einen Fehler („unbekannt“), keinen anderen Monat.
//! - Die Liste geht höchstens alle [`EMIT_EVERY`] an die Fenster, als
//!   ganzer Stand in der Reihenfolge der Watchlist.
//! - Symbole nur aus der Gruppe „Depot“ ([`Listed::background`]) gehören
//!   zum Hintergrund: Suche und Abo erst, wenn er dran ist und die Bremse
//!   [`QUIET`] lang frei war ([`Session::background_turn_when_quiet`]: 30 s
//!   nach dem Verbinden, dann höchstens alle 2,5 s, geteilt mit Vorladen und
//!   Positionen; Ruhe und Takt unter einer Sperre). Ein solches Symbol hält
//!   die Abos der eigenen Gruppen nicht auf ([`next_subscription`]). In der
//!   US-Vorbörse laufen die Abos bereits aufgelöster US-Aktien und ETFs im
//!   normalen Watchlist-Takt. Die Kontraktsuche bleibt im Hintergrund.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ibapi::contracts::tick_types::TickType;
use ibapi::market_data::MarketDataType;
use ibapi::market_data::realtime::TickTypes;
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use jiff::Timestamp;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use kw_core::Instrument;

use crate::hub::Hub;
use crate::ib::{IbError, ResolveError, Session};
use crate::lines::{Line, METER};
use crate::live::{Fault, Notice};
use crate::select::{InstrumentSpec, SelectError};

mod saved;

/// So lange muss die Bremse frei sein, bevor die Watchlist einen Kontrakt
/// sucht oder das Vorladen eine Reihe lädt ([`crate::prefetch`]). Die
/// Abfragen eines Charts (Auflösen, Stream) folgen ohne Pause aufeinander
/// (Funktion „Schneller“); bis dahin waren es 2,5 s, länger als die 2 s
/// zwischen zwei Abfragen nach der alten Bremse.
pub const QUIET: Duration = Duration::from_secs(1);
/// Abstand zwischen zwei Kursabos (auch beim Erneuern: Abbruch und neues
/// Abo zusammen).
pub const SUBSCRIBE_GAP: Duration = Duration::from_millis(250);
/// Nach einem Fehler wird ein Symbol so viel später erneut versucht.
pub const RETRY: Duration = Duration::from_secs(60);

/// Kennung der TWS für „No security definition has been found“; dieselbe
/// Kennung trägt auch „… is ambiguous“.
pub const NO_SECURITY_DEFINITION: i32 = 200;

/// `true`, wenn die TWS bestätigt, dass es den Kontrakt nicht gibt:
/// [`NO_SECURITY_DEFINITION`] mit dem Text dazu, nicht „ambiguous“
/// (Codex Kurse R2). Erkannt wird der englische Text, den die TWS hier
/// liefert; ein übersetzter Text fällt auf den Takt von [`RETRY`] zurück,
/// das Verhalten vor dieser Regel (Codex Kurse R3).
fn says_no_contract(err: &IbError) -> bool {
    matches!(err, IbError::Tws { code, message, .. }
        if *code == NO_SECURITY_DEFINITION
            && message.to_ascii_lowercase().contains("no security definition"))
}
/// Höchstens so oft geht der Stand an die Fenster.
pub const EMIT_EVERY: Duration = Duration::from_millis(250);
/// Abstand, in dem der Thread ohne Verbindung nach einer fragt.
pub const RECONNECT: Duration = Duration::from_secs(1);
/// Takt des Threads ohne Ereignisse.
const TICK: Duration = Duration::from_millis(100);
/// Meldungen der TWS zu einem Abo ohne Kursrechte. 10090 und 10091 sind
/// Hinweise, das Abo bleibt. Mit 10089 endet es als Fehler
/// ([`crate::classify`]); `ibapi` bricht es dann selbst ab.
pub(crate) const NO_ENTITLEMENT: [i32; 3] = [10089, 10090, 10091];
/// Hinweis der TWS: Eine andere Sitzung desselben Nutzers bekommt die Kurse.
const COMPETING_SESSION: i32 = 10197;
/// Hinweis der TWS: Es kommen verzögerte Kurse.
pub(crate) const DELAYED_NOTICE: i32 = 10167;

/// Was ein Kursabo liefert, solange es gilt.
pub enum QuoteItem {
    Tick(TickTypes),
    Notice(ibapi::notices::Notice),
}

/// Ordnet ein Ereignis eines Kursabos ein. Ein Fehler heißt: Das Abo endet
/// und kommt nach [`RETRY`] neu. Dazu zählen auch eine Lücke und
/// [`COMPETING_SESSION`], bei denen `ibapi` das Abo offen lässt: So bleibt
/// kein alter Kurs als laufender stehen, und Alarme vergleichen nicht über
/// die Lücke hinweg.
pub fn quote_item(
    item: Result<SubscriptionItem<TickTypes>, ibapi::Error>,
    what: &'static str,
) -> Result<QuoteItem, IbError> {
    match item {
        Ok(SubscriptionItem::Data(tick)) => Ok(QuoteItem::Tick(tick)),
        Ok(SubscriptionItem::Notice(n)) if n.code == COMPETING_SESSION => {
            Err(IbError::from_notice(n))
        }
        Ok(SubscriptionItem::Notice(n)) => Ok(QuoteItem::Notice(n)),
        Ok(SubscriptionItem::Gap(gap)) => Err(IbError::from_gap(gap)),
        Err(e) => Err(IbError::from_api(e, what)),
    }
}

/// Letzter Kurs und Schluss des Vortags.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Quote {
    pub last: Option<f64>,
    pub close: Option<f64>,
}

impl Quote {
    /// Übernimmt einen Tick; `true`, wenn sich etwas geändert hat.
    /// Verzögerte Kurse zählen wie laufende; Preise ≤ 0 (bei IB „keiner“)
    /// nicht.
    pub fn apply(&mut self, tick: &TickTypes) -> bool {
        let Some((kind, price)) = price_tick(tick) else {
            return false;
        };
        let slot = match kind {
            TickType::Last | TickType::DelayedLast => &mut self.last,
            TickType::Close | TickType::DelayedClose => &mut self.close,
            _ => return false,
        };
        let changed = *slot != Some(price);
        *slot = Some(price);
        changed
    }

    /// Änderung gegen den Schluss des Vortags in Prozent.
    pub fn change_percent(&self) -> Option<f64> {
        let (last, close) = (self.last?, self.close?);
        (close > 0.0).then(|| (last - close) / close * 100.0)
    }
}

fn price_tick(tick: &TickTypes) -> Option<(&TickType, f64)> {
    let (kind, price) = match tick {
        TickTypes::Price(p) => (&p.tick_type, p.price),
        TickTypes::PriceSize(p) => (&p.price_tick_type, p.price),
        _ => return None,
    };
    (price.is_finite() && price > 0.0).then_some((kind, price))
}

/// Echtzeit-Handelskurs (`TickType::Last`, nie verzögert) für die
/// ungepufferte Alarm-Auswertung vor dem 250-ms-UI-Batching.
fn realtime_last_price(tick: &TickTypes) -> Option<f64> {
    let (kind, price) = price_tick(tick)?;
    matches!(kind, TickType::Last).then_some(price)
}

/// `true` bei einem Tick mit verzögertem Kurs oder der Meldung, dass
/// verzögerte Kurse kommen; `false` bei laufenden; `None`, wenn der Tick
/// nichts darüber sagt.
fn delayed_tick(tick: &TickTypes) -> Option<bool> {
    let kind = match tick {
        TickTypes::Price(p) => &p.tick_type,
        TickTypes::PriceSize(p) => &p.price_tick_type,
        TickTypes::MarketDataType(t) => {
            return match t {
                MarketDataType::Delayed | MarketDataType::DelayedFrozen => Some(true),
                MarketDataType::Realtime | MarketDataType::Frozen => Some(false),
                _ => None,
            };
        }
        _ => return None,
    };
    match kind {
        TickType::DelayedLast | TickType::DelayedClose => Some(true),
        TickType::Last | TickType::Close => Some(false),
        _ => None,
    }
}

/// Beginn der laufenden US-Vorbörse in Unix-Sekunden. Die Uhrzeit allein
/// ist kein Kursnachweis: erst ein Handel aus diesem Fenster zählt.
pub fn premarket_start(now: Timestamp) -> Option<i64> {
    let ny = TimeZone::get("America/New_York").ok()?;
    let dt = ny.to_datetime(now);
    let minutes = i32::from(dt.hour()) * 60 + i32::from(dt.minute());
    if matches!(dt.weekday(), Weekday::Saturday | Weekday::Sunday)
        || !(4 * 60..9 * 60 + 30).contains(&minutes)
    {
        return None;
    }
    Some(ny.to_timestamp(dt.date().at(4, 0, 0, 0)).ok()?.as_second())
}

/// IB liefert den Preis und die Handelszeit (Tick 45) getrennt. Beides
/// muss aus demselben laufenden Abo kommen, unabhängig von der Reihenfolge.
#[derive(Default)]
struct Trade {
    last: bool,
    at: Option<i64>,
    frozen: bool,
}

impl Trade {
    fn in_premarket(&self, start: Option<i64>, now: Timestamp) -> bool {
        self.last
            && !self.frozen
            && start
                .zip(self.at)
                .is_some_and(|(start, at)| (start..=now.as_second()).contains(&at))
    }

    fn reset(&mut self) {
        self.last = false;
        self.at = None;
    }
}

/// Zustand eines Symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteStatus {
    /// Noch kein Kurs: Verbindung, Kontraktsuche oder Abo laufen.
    Waiting,
    /// Keine Verbindung und kein Kurs auf diesem Rechner.
    Offline,
    /// Lokaler Stand für die Anzeige, niemals für Alarme.
    Saved,
    Live,
    /// Kurz für die Liste, etwa „kein Abo“; der Grund steht im Log.
    Failed(&'static str),
}

/// Stand eines Symbols für die Fenster.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRow {
    /// Wie in der Watchlist, etwa `VX` oder `SPY@ARCA`.
    pub key: String,
    /// Tatsächlich abonnierter Kontrakt, auch bei wechselnden Futures.
    pub con_id: Option<i64>,
    pub quote: Quote,
    /// Tick des Kontrakts für die Stellen des Kurses.
    pub min_tick: Option<f64>,
    pub status: QuoteStatus,
    /// Der Kurs kann alt sein: keine Verbindung, 1100 oder Kursfarm gestört.
    pub stale: bool,
    /// Die TWS liefert verzögerte Kurse.
    pub delayed: bool,
    /// Bestätigter Echtzeit-Handel in der heutigen US-Vorbörse.
    pub premarket: bool,
    /// Name des Kontrakts bei IB (`localSymbol`), etwa `ESZ6`; erst nach
    /// dem Auflösen.
    pub name: Option<String>,
    /// Die TWS kennt den Kontrakt nicht, bestätigt durch ihre Antwort (nicht
    /// nur mehrdeutig oder mit unbekannter Zeitzone): Die Gruppe „Depot“
    /// zeigt die Zeile nicht (Codex Raster R2).
    pub unknown: bool,
    /// Alle seit dem vorigen Batch empfangenen Echtzeit-`Last`-Kurse in
    /// Eingangsreihenfolge (ohne verzögerte Kurse), damit Alarme auch schnelle
    /// Spitzen innerhalb von [`EMIT_EVERY`] erfassen.
    pub last_ticks: Vec<f64>,
    /// Nummer des Abos, aus dem die Kurse stammen; neu bei jedem Abo, im
    /// ganzen Programm eindeutig (0 = noch keins). Wechselt sie (neues Abo
    /// nach 1101 oder Verbindungsverlust, neuer vorderer Kontrakt), ist der
    /// erste Kurs für Alarme nur die neue Basis (Codex Abschluss R3).
    pub generation: u64,
}

impl QuoteRow {
    /// Nur ein bestätigter Echtzeitkurs darf eine Wochenendquelle ablösen.
    pub fn premarket_price(&self) -> Option<f64> {
        self.quote.last.filter(|p| {
            self.premarket
                && !self.stale
                && !self.delayed
                && self.status == QuoteStatus::Live
                && p.is_finite()
                && *p > 0.0
        })
    }
}

/// Nächste Nummer eines Abos ([`QuoteRow::generation`]).
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Ein Symbol der Watchlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: String,
    pub spec: InstrumentSpec,
    /// Depot und reine Alarm-Symbole laufen im Hintergrund. Ausnahme sind
    /// aufgelöste US-Aktien und ETFs bei der Kursversorgung vorbörslich.
    pub background: bool,
}

/// Kurzer Grund für einen Kontrakt, den die TWS nicht kennt.
pub const UNKNOWN: &str = "unbekannt";

/// Kurzer Grund, wenn alle Datenlinien belegt sind; die Leiste erklärt ihn.
pub const LINES_FULL: &str = kw_core::sidebar::LINES_FULL;

/// Kurzer Grund für die Liste.
pub fn failure_text(fault: Fault) -> &'static str {
    match fault {
        Fault::NoPermission => "kein Abo",
        Fault::UnknownContract => UNKNOWN,
        Fault::NoData => "keine Daten",
        Fault::LineLimit => LINES_FULL,
        _ => "Fehler",
    }
}

/// Neue Liste aus der alten: Einträge mit gleichem Schlüssel bleiben samt
/// Abo, neue entstehen mit `make`, die übrigen fallen weg (ihr Abo endet).
/// Doppelte Schlüssel zählen einmal.
pub fn reconcile<T>(
    mut old: Vec<T>,
    list: &[Listed],
    key: impl Fn(&T) -> &str,
    make: impl Fn(&Listed) -> T,
) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(list.len());
    let mut seen: Vec<&str> = Vec::new();
    for l in list {
        if seen.contains(&l.key.as_str()) {
            continue;
        }
        seen.push(&l.key);
        match old.iter().position(|o| key(o) == l.key) {
            Some(i) => out.push(old.swap_remove(i)),
            None => out.push(make(l)),
        }
    }
    out
}

/// Suche und Abo im Hintergrund wechseln sich ab, wenn beide warten
/// (Codex Review Takt); sonst darf, wer wartet. `(Suche, Abo)`.
pub fn background_share(
    lookup_waits: bool,
    subscribe_waits: bool,
    last_was_lookup: bool,
) -> (bool, bool) {
    if lookup_waits && subscribe_waits {
        (!last_was_lookup, last_was_lookup)
    } else {
        (lookup_waits, subscribe_waits)
    }
}

/// Nächstes Symbol für ein Abo: von denen, die eines wollen, das am längsten
/// nicht versuchte, bei Gleichstand das erste. Sonst hielten Symbole, deren
/// Abo gleich wieder scheitert (kein Marktdaten-Abo, 10089), im
/// Hintergrund-Takt alle hinter ihnen auf. Ein Hintergrundabo
/// nur mit `background_ok` (Hintergrund kann dran sein, Bremse
/// [`QUIET`] lang frei, das Abo ist im Wechsel mit der Suche an der Reihe).
/// So wartet kein Abo der eigenen Gruppen hinter einem Depot-Symbol auf
/// Ruhe.
fn next_subscription(
    entries: &[Entry],
    now: Instant,
    background_ok: bool,
    premarket: bool,
) -> Option<usize> {
    (0..entries.len())
        .filter(|&i| {
            let e = &entries[i];
            e.wants_subscription(now) && (background_ok || !e.background_subscription(premarket))
        })
        .min_by_key(|&i| (entries[i].tried_at, i))
}

/// Erster Index ab `cursor` (reihum), für den `pick` gilt.
pub fn rotate(n: usize, cursor: usize, pick: impl Fn(usize) -> bool) -> Option<usize> {
    (0..n).map(|k| (cursor + k) % n).find(|&i| pick(i))
}

/// Zustand der Kursdaten der Verbindung aus den Meldungen der TWS.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    /// 1100 bis 1101 oder 1102.
    lost: bool,
    /// Gestörte Kursfarmen (2103 bis 2104).
    broken: BTreeSet<String>,
}

/// Folge einer Leerung von Meldungen für die Abos ([`Feed::notices`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FeedChange {
    /// Darunter war 1101: Jedes Abo ist neu zu stellen.
    pub renew: bool,
    /// Die Zeilen ändern sich und müssen hinaus: „veraltet“ wechselt, oder
    /// Abos sind neu zu stellen und bis dahin veraltet. Auch wenn 1100 und
    /// 1101 in derselben Leerung kamen und „veraltet“ vorher wie nachher aus
    /// ist (Codex Optionen R2).
    pub changed: bool,
}

impl Feed {
    /// Stand beim Anhängen an die Verbindung aus ihren Startmeldungen
    /// ([`crate::hub::Joined::seed`]): 1100 und gestörte Kursfarmen (2103)
    /// gelten; eine gestörte Historienfarm (2105) betrifft die Kurse nicht.
    /// Sonst kämen Kurse während einer Störung, die vor dem Anhängen begann,
    /// als frisch (Codex Optionen R2).
    pub fn seeded(seed: &[Notice]) -> Feed {
        let mut feed = Feed::default();
        feed.notices(seed);
        feed
    }

    /// Übernimmt Meldungen der Reihe nach ([`FeedChange`]).
    pub fn notices(&mut self, notices: &[Notice]) -> FeedChange {
        let was = self.stale();
        let mut renew = false;
        for n in notices {
            renew |= self.notice(n);
        }
        FeedChange {
            renew,
            changed: renew || self.stale() != was,
        }
    }

    /// Übernimmt eine Meldung; `true` bei 1101: Jedes Abo ist neu zu
    /// stellen.
    pub fn notice(&mut self, n: &Notice) -> bool {
        match n.code {
            1100 => self.lost = true,
            1101 => {
                self.lost = false;
                return true;
            }
            1102 => self.lost = false,
            2103 => {
                self.broken.insert(n.farm.clone());
            }
            2104 | 2108 => {
                self.broken.remove(&n.farm);
            }
            _ => {}
        }
        false
    }

    pub fn stale(&self) -> bool {
        self.lost || !self.broken.is_empty()
    }
}

enum Command {
    List(Vec<Listed>),
    Close,
}

/// Der Thread der Kurse.
pub struct QuoteWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    saved: Arc<saved::Store>,
}

impl QuoteWorker {
    /// Startet den Thread an der gemeinsamen Verbindung. `emit` bekommt den
    /// Stand; gibt es `false` zurück (Programm endet), endet der Thread.
    pub fn start(
        hub: Arc<Hub>,
        list: Vec<Listed>,
        emit: impl FnMut(Vec<QuoteRow>) -> bool + Send + 'static,
    ) -> std::io::Result<QuoteWorker> {
        let (commands, rx) = mpsc::channel();
        let saved = Arc::new(saved::Store::new(&hub));
        let store = saved.clone();
        let thread = thread::Builder::new()
            .name("kw-ib-kurse".into())
            .spawn(move || run(hub, list, rx, emit, store))?;
        Ok(QuoteWorker {
            commands,
            thread: Some(thread),
            saved,
        })
    }

    /// Neue Watchlist; bestehende Abos bleiben.
    pub fn set_list(&self, list: Vec<Listed>) {
        let _ = self.commands.send(Command::List(list));
    }

    /// Sichert die letzten Kurse, ohne auf die Verbindung zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.saved.flush(true);
        self.thread.take();
    }
}

impl Drop for QuoteWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

struct Entry {
    key: String,
    spec: InstrumentSpec,
    /// Nur für die Anzeige. Weder in `quote` noch im Strom der Alarm-Ticks.
    preview: Option<saved::Preview>,
    instrument: Option<Instrument>,
    /// Handelsende bei Futures.
    expires: Option<Timestamp>,
    sub: Option<Line<Subscription<TickTypes>>>,
    /// Das Abo ist neu zu stellen (nach 1101).
    renew: bool,
    quote: Quote,
    trade: Trade,
    delayed: bool,
    status: QuoteStatus,
    /// Nach einem Fehler erst ab dann wieder.
    retry_at: Option<Instant>,
    /// Letzter Versuch eines Abos ([`next_subscription`]).
    tried_at: Option<Instant>,
    /// Die TWS kennt den Kontrakt mit dieser conId nicht (mehr): im Hub
    /// vergessen und neu suchen (Codex Leistung R1).
    forget: Option<i64>,
    /// Wie [`Listed::background`].
    background: bool,
    /// Wie [`QuoteRow::unknown`], solange `status` ein Fehler ist.
    unknown: bool,
    /// Die TWS hat bestätigt, dass es den Kontrakt nicht gibt: keine Suche
    /// und kein Abo mehr bis zur nächsten Verbindung ([`Self::unpark`]).
    parked: bool,
    /// Gesammelte Echtzeit-`Last`-Kurse seit dem letzten `take_row`.
    pending_last: Vec<f64>,
    /// Wie [`QuoteRow::generation`].
    generation: u64,
}

impl Entry {
    fn new(l: &Listed) -> Entry {
        Entry {
            key: l.key.clone(),
            spec: l.spec.clone(),
            preview: None,
            instrument: None,
            expires: None,
            sub: None,
            renew: false,
            quote: Quote::default(),
            trade: Trade::default(),
            delayed: false,
            status: QuoteStatus::Waiting,
            retry_at: None,
            tried_at: None,
            forget: None,
            background: l.background,
            unknown: false,
            parked: false,
            pending_last: Vec::new(),
            generation: 0,
        }
    }

    fn due(&self, now: Instant) -> bool {
        !self.parked && self.retry_at.is_none_or(|t| now >= t)
    }

    /// Kein neuer Versuch bis zur nächsten Verbindung.
    fn park(&mut self) {
        if !self.parked {
            log::info!(
                "Kurse {}: Die TWS kennt den Kontrakt nicht; neuer Versuch erst bei der nächsten Verbindung",
                self.key
            );
        }
        self.parked = true;
        self.retry_at = None;
    }

    /// Neue Verbindung: ein ruhendes Symbol darf es noch einmal versuchen.
    fn unpark(&mut self) {
        self.parked = false;
    }

    /// Kontrakt bekannt, aber (noch) kein gültiges Abo.
    /// Fertig aufgelöste US-Depotwerte sollen zur Vorbörse schon vor
    /// dem Anklicken einen Kurs erhalten. SUBSCRIBE_GAP gilt weiterhin.
    fn background_subscription(&self, premarket: bool) -> bool {
        self.background
            && !(premarket
                && self
                    .instrument
                    .as_ref()
                    .is_some_and(Instrument::supports_us_eth))
    }

    fn wants_subscription(&self, now: Instant) -> bool {
        self.instrument.is_some() && (self.sub.is_none() || self.renew) && self.due(now)
    }

    fn set_instrument(&mut self, instrument: Instrument) {
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.con_id != instrument.con_id)
        {
            self.preview = None;
        }
        self.expires = self.spec.trading_end(&instrument);
        self.instrument = Some(instrument);
        self.retry_at = None;
        self.parked = false;
    }

    fn fail(&mut self, now: Instant, fault: Fault, why: &dyn std::fmt::Display) {
        log::warn!("Kurse {}: {why}", self.key);
        if fault == Fault::LineLimit {
            METER.refused();
        }
        self.sub = None;
        self.renew = false;
        self.pending_last.clear();
        self.status = QuoteStatus::Failed(failure_text(fault));
        self.unknown = fault == Fault::UnknownContract;
        self.retry_at = Some(now + RETRY);
        // Ein gemerkter Kontrakt, etwa aus dem Cache, kann veraltet sein.
        if fault == Fault::UnknownContract
            && let Some(old) = self.instrument.take()
        {
            self.expires = None;
            self.forget = Some(old.con_id);
        }
    }

    /// Die Suche nach dem Kontrakt ist gescheitert. Bestätigt unbekannt
    /// nur nach einer Antwort der TWS ohne Kontrakt; mehrdeutige Treffer
    /// und eine unbekannte Zeitzone heißen nur so (Codex Raster R2). „No
    /// security definition“ ([`says_no_contract`]) oder eine leere Antwort
    /// an der laufenden Verbindung (`current`) gilt für die ganze
    /// Verbindung: Das Symbol ruht. Eine Antwort aus einer früheren
    /// Verbindung legt es nicht still (Codex Kurse R1).
    fn lookup_failed(&mut self, now: Instant, err: &ResolveError, current: bool) {
        let (fault, sure) = match err {
            ResolveError::Ib(i) => (Fault::of(i.class()), true),
            ResolveError::Select(SelectError::NoMatch { received: 0 }) => {
                (Fault::UnknownContract, true)
            }
            _ => (Fault::UnknownContract, false),
        };
        self.fail(now, fault, err);
        self.unknown &= sure;
        let no_contract = match err {
            ResolveError::Ib(i) => says_no_contract(i),
            ResolveError::Select(SelectError::NoMatch { received: 0 }) => true,
            _ => false,
        };
        if current && no_contract {
            self.park();
        }
    }

    fn take_row(
        &mut self,
        offline: bool,
        stale: bool,
        start: Option<i64>,
        wall: Timestamp,
    ) -> QuoteRow {
        let failed_offline =
            offline && !self.unknown && matches!(self.status, QuoteStatus::Failed(_));
        if (self.status == QuoteStatus::Waiting || failed_offline)
            && let Some(p) = &self.preview
        {
            self.pending_last.clear();
            return QuoteRow {
                key: self.key.clone(),
                con_id: Some(p.con_id),
                quote: p.quote,
                min_tick: Some(p.min_tick),
                status: QuoteStatus::Saved,
                stale: true,
                delayed: p.delayed,
                premarket: false,
                name: None,
                unknown: false,
                last_ticks: Vec::new(),
                generation: self.generation,
            };
        }
        let is_stale = offline || stale || self.sub.is_none() || self.renew || self.trade.frozen;
        let premarket = !is_stale
            && !self.delayed
            && self.status == QuoteStatus::Live
            && self.trade.in_premarket(start, wall)
            && self
                .instrument
                .as_ref()
                .is_some_and(Instrument::supports_us_eth);
        let last_ticks = if is_stale || self.delayed {
            self.pending_last.clear();
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_last)
        };
        QuoteRow {
            key: self.key.clone(),
            con_id: self.instrument.as_ref().map(|i| i.con_id),
            quote: self.quote,
            min_tick: self.instrument.as_ref().map(|i| i.min_tick),
            status: if offline && self.status == QuoteStatus::Waiting {
                QuoteStatus::Offline
            } else {
                self.status.clone()
            },
            // Nach 1101 gilt das alte Abo erst nach der Erneuerung wieder
            // (Codex Review Takt): Depot-Zeilen warten darauf im Takt.
            stale: is_stale,
            premarket,
            delayed: self.delayed,
            name: self.instrument.as_ref().map(|i| i.local_symbol.clone()),
            unknown: self.unknown && matches!(self.status, QuoteStatus::Failed(_)),
            last_ticks,
            generation: self.generation,
        }
    }

    /// Übernimmt einen einzelnen Marktdaten-Tick (auch direkt in Unit-Tests nutzbar).
    fn apply_tick(&mut self, tick: &TickTypes) -> bool {
        let mut changed = self.quote.apply(tick);
        if let TickTypes::MarketDataType(t) = tick {
            let frozen = matches!(t, MarketDataType::Frozen | MarketDataType::DelayedFrozen);
            if frozen != self.trade.frozen {
                self.trade.frozen = frozen;
                self.trade.reset();
                self.pending_last.clear();
                changed = true;
            }
        }
        if let Some(d) = delayed_tick(tick).filter(|d| *d != self.delayed) {
            log::info!(
                "Kurse {}: {}",
                self.key,
                if d { "verzögert" } else { "laufend" }
            );
            self.delayed = d;
            if d {
                self.trade.reset();
                self.pending_last.clear();
            }
            changed = true;
        }
        if !self.delayed && !self.trade.frozen {
            if let TickTypes::String(t) = tick
                && t.tick_type == TickType::LastTimestamp
            {
                let at = t.value.parse().ok();
                changed |= self.trade.at != at;
                self.trade.at = at;
            }
            if let Some(p) = realtime_last_price(tick) {
                self.trade.last = true;
                if self.pending_last.last() != Some(&p) && self.pending_last.len() < 256 {
                    self.pending_last.push(p);
                    changed = true;
                }
            }
        }
        if self.status != QuoteStatus::Live
            && (self.quote.last.is_some() || self.quote.close.is_some())
        {
            self.status = QuoteStatus::Live;
            changed = true;
        }
        changed
    }

    /// Liest alles Eingegangene und meldet Änderungen und Kurs-Empfang
    /// getrennt. Auch ein unveränderter letzter Handel ist ein neuer Stand.
    fn read(&mut self, now: Instant) -> (bool, bool) {
        let Some(sub) = self.sub.take() else {
            return (false, false);
        };
        let mut changed = false;
        let mut received = false;
        let mut failed: Option<IbError> = None;
        while let Some(item) = sub.try_next() {
            match quote_item(item, "Kurse") {
                Ok(QuoteItem::Tick(tick)) => {
                    // Eine neue Meldung zum Vortagsschluss frischt den
                    // Zeitstempel eines älteren Handels nicht auf.
                    received |= match price_tick(&tick) {
                        Some((TickType::Last | TickType::DelayedLast, _)) => true,
                        Some((TickType::Close | TickType::DelayedClose, _)) => {
                            self.quote.last.is_none()
                        }
                        _ => false,
                    };
                    changed |= self.apply_tick(&tick);
                }
                Ok(QuoteItem::Notice(n)) => {
                    log::info!("Kurse {}: TWS {} {}", self.key, n.code, n.message);
                    if NO_ENTITLEMENT.contains(&n.code) && self.status != QuoteStatus::Live {
                        // Das Abo bleibt; kommen doch Kurse, gelten sie.
                        self.status = QuoteStatus::Failed(failure_text(Fault::NoPermission));
                        changed = true;
                    } else if n.code == DELAYED_NOTICE && !self.delayed {
                        self.delayed = true;
                        self.trade.reset();
                        self.pending_last.clear();
                        changed = true;
                    }
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if failed.is_none() && sub.is_terminated() {
            failed = Some(IbError::Data("Abo beendet".into()));
        }
        self.sub = Some(sub);
        if let Some(e) = failed {
            self.fail(now, Fault::of(e.class()), &e);
            changed = true;
        }
        (changed, received)
    }
}

/// Eine laufende Kontraktsuche im Hilfsthread.
struct Lookup {
    key: String,
    spec: InstrumentSpec,
    /// Nummer der Verbindung, an der die Suche begann.
    connection: u64,
    result: Receiver<Result<Instrument, ResolveError>>,
}

/// Startet die Suche nach `spec` an einer eigenen Session derselben
/// Verbindung.
fn start_lookup(
    session: &Session,
    connection: u64,
    key: &str,
    spec: &InstrumentSpec,
) -> Result<Lookup, IbError> {
    let mut own = session.attach()?;
    let (tx, rx) = mpsc::channel();
    let wanted = spec.clone();
    thread::Builder::new()
        .name("kw-ib-kurse-suche".into())
        .spawn(move || {
            let _ = tx.send(own.resolve(&wanted, None, None));
        })
        .map_err(|e| IbError::Api(format!("Suche nicht gestartet: {e}")))?;
    Ok(Lookup {
        key: key.to_owned(),
        spec: spec.clone(),
        connection,
        result: rx,
    })
}

fn run(
    hub: Arc<Hub>,
    list: Vec<Listed>,
    rx: Receiver<Command>,
    mut emit: impl FnMut(Vec<QuoteRow>) -> bool,
    saved: Arc<saved::Store>,
) {
    saved.load();
    let make = |l: &Listed| Entry {
        preview: saved.preview(&hub, l),
        ..Entry::new(l)
    };
    let mut entries = reconcile(Vec::new(), &list, |e: &Entry| &e.key, make);
    let mut conn: Option<Session> = None;
    let mut feed = Feed::default();
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let mut lookup: Option<Lookup> = None;
    // Zählt die Verbindungen, damit eine Antwort aus einer früheren kein
    // Symbol der laufenden stilllegt.
    let mut connection: u64 = 0;
    let mut cursor = 0usize;
    let mut last_subscribe: Option<Instant> = None;
    // Hat zuletzt eine Suche im Hintergrund den Takt genommen?
    let mut last_bg_lookup = false;
    let mut last_emit: Option<Instant> = None;
    let mut dirty = true;
    let mut premarket = premarket_start(Timestamp::now());
    'run: loop {
        let mut command = match rx.recv_timeout(TICK) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        while let Some(c) = command.take().or_else(|| rx.try_recv().ok()) {
            match c {
                Command::Close => break 'run,
                Command::List(list) => {
                    entries = reconcile(entries, &list, |e: &Entry| &e.key, make);
                    for e in &mut entries {
                        if let Some(listed) = list.iter().find(|l| l.key == e.key) {
                            if listed.background {
                                e.preview = None;
                            } else if e.background {
                                e.preview = saved.preview(&hub, listed);
                            }
                            e.background = listed.background;
                        }
                    }
                    dirty = true;
                }
            }
        }
        // Ergebnis der laufenden Suche, auch für ein inzwischen entferntes
        // Symbol: Der Hub merkt es sich bzw. gibt die Suche frei.
        if let Some(l) = lookup.as_ref() {
            let done = match l.result.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(ResolveError::Ib(IbError::Data(
                    "Suche ohne Ergebnis beendet".into(),
                )))),
            };
            if let Some(result) = done {
                let entry = entries
                    .iter_mut()
                    .find(|e| e.key == l.key && e.spec == l.spec && e.instrument.is_none());
                match result {
                    Ok(instrument) => {
                        log::info!(
                            "Kurse {}: {} aufgelöst (conId {})",
                            l.key,
                            instrument.local_symbol,
                            instrument.con_id
                        );
                        hub.remember(&l.spec, None, &instrument);
                        if let Some(e) = entry {
                            e.set_instrument(instrument);
                        }
                    }
                    Err(err) => {
                        hub.release(&l.spec, None);
                        match entry {
                            Some(e) => e.lookup_failed(
                                Instant::now(),
                                &err,
                                conn.is_some() && l.connection == connection,
                            ),
                            None => log::info!("Kurse {}: {err}", l.key),
                        }
                    }
                }
                lookup = None;
                dirty = true;
            }
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Kurse: Verbindung weg");
            conn = None;
            feed = Feed::default();
            saved.flush(true);
            dirty = true;
        }
        if conn.is_none() {
            for e in &mut entries {
                if e.sub.take().is_some() {
                    dirty = true;
                }
                e.renew = false;
                e.pending_last.clear();
            }
        }
        if conn.is_none() && !entries.is_empty() {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Kurse: an Verbindung {}", joined.link);
                        // Stand der Verbindung: 1100 und gestörte Kursfarmen.
                        feed = Feed::seeded(&joined.seed);
                        conn = Some(joined.session);
                        connection += 1;
                        for e in &mut entries {
                            e.unpark();
                        }
                        joining = None;
                        dirty = true;
                    }
                    Some(Err(f)) => {
                        log::info!("Kurse: keine Verbindung ({})", f.message);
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
        }
        if let Some(session) = conn.as_mut() {
            let notices: Vec<Notice> = session
                .drain_notices()
                .iter()
                .map(|n| Notice::new(n.code, &n.message))
                .collect();
            let change = feed.notices(&notices);
            if change.renew {
                log::info!("Kurse: 1101, Abos neu");
                for e in &mut entries {
                    e.renew = e.sub.is_some();
                }
            }
            // Auch 1100 und 1101 in einer Leerung: Die Zeilen sind bis zum
            // neuen Abo veraltet und gehen hinaus.
            dirty |= change.changed;
            let wall = Timestamp::now();
            for e in &mut entries {
                if e.expires.is_some_and(|t| wall >= t) {
                    log::info!("Kurse {}: Kontrakt abgelaufen, neu suchen", e.key);
                    *e = Entry::new(&Listed {
                        key: e.key.clone(),
                        spec: e.spec.clone(),
                        background: e.background,
                    });
                    dirty = true;
                }
            }
            // Was ein Chart schon aufgelöst hat, gilt sofort für alle.
            for e in entries.iter_mut().filter(|e| e.instrument.is_none()) {
                if let Some(instrument) = hub.instrument(&e.spec, None) {
                    e.set_instrument(instrument);
                    dirty = true;
                }
            }
            let quiet = session.idle().is_none_or(|d| d >= QUIET);
            let gap_over = last_subscribe.is_none_or(|t| Instant::now() >= t + SUBSCRIBE_GAP);
            let in_premarket = premarket.is_some();
            let (bg_lookup, bg_subscribe) = background_share(
                lookup.is_none()
                    && quiet
                    && entries
                        .iter()
                        .any(|e| e.background && e.instrument.is_none() && e.due(now)),
                gap_over
                    && quiet
                    && entries.iter().any(|e| {
                        e.wants_subscription(now) && e.background_subscription(in_premarket)
                    }),
                last_bg_lookup,
            );
            let ready = session.background_ready();
            if lookup.is_none()
                && quiet
                && let Some(i) = rotate(entries.len(), cursor, |i| {
                    let e = &entries[i];
                    e.instrument.is_none()
                        && e.due(now)
                        && (!e.background || (ready && bg_lookup))
                        && session.wait_before_resolve(&e.spec).is_zero()
                })
                && (!entries[i].background || session.background_turn_when_quiet(QUIET))
            {
                cursor = i + 1;
                if entries[i].background {
                    last_bg_lookup = true;
                }
                let e = &mut entries[i];
                if hub.claim(&e.spec, None) {
                    match start_lookup(session, connection, &e.key, &e.spec) {
                        Ok(l) => lookup = Some(l),
                        Err(err) => {
                            hub.release(&e.spec, None);
                            e.fail(now, Fault::Other, &err);
                            dirty = true;
                        }
                    }
                }
            }
            let ready = session.background_ready();
            let quiet = session.idle().is_none_or(|d| d >= QUIET);
            if gap_over
                && let Some(i) =
                    next_subscription(&entries, now, ready && quiet && bg_subscribe, in_premarket)
                && (!entries[i].background_subscription(in_premarket)
                    || session.background_turn_when_quiet(QUIET))
                && let Some(instrument) = entries[i].instrument.clone()
            {
                let e = &mut entries[i];
                if e.background_subscription(in_premarket) {
                    last_bg_lookup = false;
                }
                // Erst das alte Abo beenden, dann ohne alte Werte neu.
                e.sub = None;
                e.renew = false;
                e.tried_at = Some(now);
                e.quote = Quote::default();
                e.trade = Trade::default();
                e.delayed = false;
                e.pending_last.clear();
                e.status = QuoteStatus::Waiting;
                match session.market_data(&instrument) {
                    Ok(sub) => {
                        e.sub = Some(sub);
                        e.retry_at = None;
                        e.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(err) => e.fail(now, Fault::of(err.class()), &err),
                }
                last_subscribe = Some(Instant::now());
                dirty = true;
            }
        }
        let now = Instant::now();
        for e in &mut entries {
            let (changed, received) = e.read(now);
            dirty |= changed;
            if received && conn.is_some() && !feed.stale() {
                saved.remember(e, Timestamp::now().as_second());
            }
            if let Some(con_id) = e.forget.take() {
                hub.forget(&e.spec, None, con_id);
            }
        }
        saved.flush(false);
        // Auch ohne Tick zum Sitzungswechsel die Preislinie zurücknehmen.
        let wall = Timestamp::now();
        let start = premarket_start(wall);
        dirty |= start != premarket;
        premarket = start;
        if dirty && last_emit.is_none_or(|t| now >= t + EMIT_EVERY) {
            let (offline, stale) = (conn.is_none(), feed.stale());
            if !emit(
                entries
                    .iter_mut()
                    .map(|e| e.take_row(offline, stale, start, wall))
                    .collect(),
            ) {
                break;
            }
            last_emit = Some(now);
            dirty = false;
        }
    }
    saved.flush(true);
    log::info!("Kurse: Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::ErrorClass;
    use ibapi::market_data::realtime::{TickAttribute, TickPrice, TickPriceSize, TickSize};
    use ibapi::subscriptions::Gap;

    #[test]
    fn a_subscription_ends_where_no_quotes_follow() {
        let notice = |code: i32| ibapi::notices::Notice {
            request_id: Some(9000),
            code,
            message: "Text der TWS".into(),
            error_time: None,
            advanced_order_reject_json: None,
        };
        let tick = price(TickType::Last, 10.0);
        assert!(matches!(
            quote_item(Ok(SubscriptionItem::Data(tick)), "Kurse"),
            Ok(QuoteItem::Tick(_))
        ));
        // Hinweise, nach denen das Abo weiterläuft.
        for code in [10090, 10091, DELAYED_NOTICE] {
            assert!(matches!(
                quote_item(Ok(SubscriptionItem::Notice(notice(code))), "Kurse"),
                Ok(QuoteItem::Notice(n)) if n.code == code
            ));
        }
        // `ibapi` ließe diese offen; der alte Kurs bliebe als laufender stehen.
        let competing = quote_item(Ok(SubscriptionItem::Notice(notice(10197))), "Kurse");
        assert_eq!(
            competing.err().and_then(|e| e.class()),
            Some(ErrorClass::CompetingSession)
        );
        assert!(quote_item(Ok(SubscriptionItem::Gap(Gap::Reconnected)), "Kurse").is_err());
        // 10089 kommt als Fehler und heißt „kein Abo“, nicht „Fehler“.
        let denied = quote_item(Err(ibapi::Error::Notice(notice(10089))), "Kurse")
            .err()
            .unwrap();
        assert_eq!(failure_text(Fault::of(denied.class())), "kein Abo");
    }

    fn price(tick_type: TickType, price: f64) -> TickTypes {
        TickTypes::Price(TickPrice {
            tick_type,
            price,
            attributes: TickAttribute::default(),
        })
    }

    #[test]
    fn offline_watchlist_restores_quotes_and_bars_without_starting_a_connection() {
        use kw_core::{Bar, BarSize, CachedSeries};
        let dir = tempfile::tempdir().unwrap();
        let open = || {
            Arc::new(
                Hub::new(crate::ib::Endpoint {
                    host: "127.0.0.1".into(),
                    port: 1,
                    client_id: 81,
                })
                .with_cache(dir.path().to_owned()),
            )
        };
        let listed = |symbol: &str| Listed {
            key: symbol.to_owned(),
            spec: InstrumentSpec::parse(symbol, None),
            background: false,
        };
        let (spy, qqq, empty) = (listed("SPY"), listed("QQQ"), listed("AAA"));
        let instrument = crate::cache::tests::instrument();
        let other = Instrument {
            con_id: 2,
            symbol: "QQQ".into(),
            local_symbol: "QQQ".into(),
            ..instrument.clone()
        };
        let now = Timestamp::now().as_second();
        {
            let hub = open();
            hub.remember(&spy.spec, None, &instrument);
            hub.remember(&qqq.spec, None, &other);
            let saved = saved::Store::new(&hub);
            let mut e = Entry::new(&spy);
            e.set_instrument(instrument.clone());
            e.apply_tick(&price(TickType::Last, 51.25));
            saved.remember(&mut e, now - 60);
            saved.flush(false);
            e.apply_tick(&price(TickType::Last, 52.75));
            saved.remember(&mut e, now);
            saved.flush(true);
            // Für die zweite Zeile existieren nur Kerzen. Die jüngste
            // ist hier eine Intraday-Kerze, nicht die Tageskerze.
            for (size, time, p) in [
                (BarSize::M5, now - 300, 65.0),
                (BarSize::D1, now - 86400, 50.0),
            ] {
                let bar = Bar {
                    time,
                    open: p,
                    high: p,
                    low: p,
                    close: p,
                    volume: 0.0,
                };
                let series = CachedSeries::new(size, vec![bar], time).unwrap();
                assert!(hub.store_series(&Hub::series_key(&other, size), series));
            }
        }
        let hub = open();
        let (tx, rx) = mpsc::channel();
        let mut worker = QuoteWorker::start(hub.clone(), vec![spy.clone(), qqq], move |rows| {
            tx.send(rows).is_ok()
        })
        .unwrap();
        let rows = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|q| q.status == QuoteStatus::Saved
            && q.stale
            && q.last_ticks.is_empty()
            && q.generation == 0));
        assert_eq!(rows[0].quote.last, Some(52.75));
        assert_eq!(rows[1].quote.close, Some(65.0));
        assert_eq!(rows[1].quote.last, None);
        worker.set_list(vec![empty, spy.clone()]);
        let rows = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(rows[0].status, QuoteStatus::Offline);
        assert_eq!(rows[1].quote.last, Some(52.75));
        worker.set_list(vec![Listed {
            background: true,
            ..spy.clone()
        }]);
        let rows = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(rows[0].status, QuoteStatus::Offline);
        assert_eq!(rows[0].quote, Quote::default());
        worker.set_list(vec![spy.clone()]);
        let rows = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(rows[0].status, QuoteStatus::Saved);
        assert_eq!(rows[0].quote.last, Some(52.75));
        assert_eq!(hub.current(), None);
        worker.close();

        // Der Wechsel ins Abo darf keine alten Werte in den Livezustand
        // übernehmen. Ein anderer Kontrakt verliert die alte Vorschau.
        let saved = saved::Store::new(&hub);
        saved.load();
        let mut e = Entry::new(&spy);
        e.preview = saved.preview(&hub, &spy);
        e.set_instrument(instrument);
        assert_eq!(
            e.take_row(false, false, None, Timestamp::now()).status,
            QuoteStatus::Saved
        );
        assert_eq!(e.quote, Quote::default());
        e.set_instrument(other);
        assert_eq!(
            e.take_row(false, false, None, Timestamp::now()).status,
            QuoteStatus::Waiting
        );
        e.apply_tick(&price(TickType::Last, 80.0));
        assert_eq!(e.quote.last, Some(80.0));
        assert_eq!(e.quote.change_percent(), None);
        assert_eq!(e.pending_last, [80.0]);
    }

    #[test]
    fn connection_failure_preserves_a_known_quote_but_respects_ib_errors() {
        let mut e = entry_of("SPY");
        e.background = false;
        let instrument = crate::cache::tests::instrument();
        e.preview = Some(saved::Preview {
            con_id: instrument.con_id,
            min_tick: instrument.min_tick,
            quote: Quote {
                last: Some(12.25),
                close: None,
            },
            delayed: false,
        });
        e.set_instrument(instrument);
        e.fail(Instant::now(), Fault::NoPermission, &"Test");
        assert!(matches!(
            e.take_row(false, false, None, Timestamp::now()).status,
            QuoteStatus::Failed(_)
        ));
        let offline = e.take_row(true, false, None, Timestamp::now());
        assert_eq!(offline.status, QuoteStatus::Saved);
        assert_eq!(offline.quote.last, Some(12.25));
        assert!(offline.stale && offline.last_ticks.is_empty());
        e.fail(Instant::now(), Fault::UnknownContract, &"Test");
        let unknown = e.take_row(true, false, None, Timestamp::now());
        assert!(unknown.unknown);
        assert!(matches!(unknown.status, QuoteStatus::Failed(_)));
    }

    #[test]
    fn saved_quotes_ignore_background_symbols_and_damaged_or_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(crate::ib::Endpoint {
            host: "127.0.0.1".into(),
            port: 1,
            client_id: 81,
        })
        .with_cache(dir.path().to_owned());
        let instrument = crate::cache::tests::instrument();
        let listed = Listed {
            key: "SPY".into(),
            spec: InstrumentSpec::parse("SPY", None),
            background: false,
        };
        hub.remember(&listed.spec, None, &instrument);
        let mut e = entry_of("SPY");
        e.set_instrument(instrument);
        e.apply_tick(&price(TickType::DelayedLast, 88.5));
        let path = dir.path().join("kurse.json");
        let saved = saved::Store::new(&hub);
        let now = Timestamp::now().as_second();
        saved.remember(&mut e, now);
        saved.flush(true);
        assert!(!path.exists());
        e.background = false;
        saved.remember(&mut e, now);
        saved.flush(true);
        let fresh = saved::Store::new(&hub);
        fresh.load();
        assert!(fresh.preview(&hub, &listed).unwrap().delayed);
        let text = std::fs::read_to_string(&path).unwrap();
        for bad in [
            "{".into(),
            text.replace("\"version\":1", "\"version\":99"),
            text.replace("88.5", "-1.0"),
            text.replace(&now.to_string(), &(now + 3600).to_string()),
            text.replace(&now.to_string(), &(now - 70 * 86400).to_string()),
        ] {
            std::fs::write(&path, bad).unwrap();
            let saved = saved::Store::new(&hub);
            saved.load();
            assert!(saved.preview(&hub, &listed).is_none());
        }
    }

    #[test]
    fn premarket_uses_new_york_hours_in_winter_and_summer() {
        let start = |s: &str| premarket_start(s.parse().unwrap());
        for (day, first, last, regular) in [
            ("2026-12-28", "09:00:00", "14:29:59", "14:30:00"),
            ("2026-07-07", "08:00:00", "13:29:59", "13:30:00"),
        ] {
            let at = |t| format!("{day}T{t}Z");
            let begin: Timestamp = at(first).parse().unwrap();
            assert_eq!(start(&at(first)), Some(begin.as_second()));
            assert_eq!(start(&at(last)), Some(begin.as_second()));
            assert_eq!(start(&at(regular)), None);
        }
        assert_eq!(start("2026-12-28T08:59:59Z"), None);
        assert_eq!(start("2026-12-27T13:00:00Z"), None);
        assert_eq!(start("2026-12-26T13:00:00Z"), None);
    }

    #[test]
    fn premarket_requires_real_last_and_matching_trade_time_in_either_order() {
        let now: Timestamp = "2026-12-28T13:00:00Z".parse().unwrap();
        let start = premarket_start(now);
        let timestamp = |at: &str| {
            TickTypes::String(ibapi::market_data::realtime::TickString {
                tick_type: TickType::LastTimestamp,
                value: at.parse::<Timestamp>().unwrap().as_second().to_string(),
            })
        };
        let active = |e: &Entry| e.trade.in_premarket(start, now);
        let last = price(TickType::Last, 105.);
        let trade = timestamp("2026-12-28T12:59:59Z");
        let mut e = entry_of("SPY");
        e.apply_tick(&price(TickType::Close, 100.));
        e.apply_tick(&trade);
        assert!(!active(&e));
        e.apply_tick(&last);
        assert!(active(&e));
        for old in [
            "2026-12-24T18:00:00Z",
            "2026-12-28T08:59:59Z",
            "2026-12-28T13:01:00Z",
        ] {
            e.apply_tick(&timestamp(old));
            assert!(!active(&e));
        }
        e.apply_tick(&trade);
        assert!(active(&e));
        assert!(!e.take_row(false, true, start, now).premarket);
        e.apply_tick(&price(TickType::DelayedLast, 90.));
        assert!(!active(&e));
        e.apply_tick(&last);
        assert!(!active(&e));
        e.apply_tick(&trade);
        assert!(active(&e));
        e.apply_tick(&TickTypes::MarketDataType(MarketDataType::Frozen));
        e.apply_tick(&last);
        e.apply_tick(&trade);
        assert!(!active(&e));
        e.apply_tick(&TickTypes::MarketDataType(MarketDataType::Realtime));
        assert!(!active(&e));
    }

    #[test]
    fn last_and_previous_close_make_the_change() {
        let mut q = Quote::default();
        assert!(q.apply(&price(TickType::Close, 100.0)));
        assert_eq!(q.change_percent(), None, "ohne letzten Kurs");
        assert!(q.apply(&price(TickType::Last, 101.5)));
        assert!(
            !q.apply(&price(TickType::Last, 101.5)),
            "gleich: keine Änderung"
        );
        assert!((q.change_percent().unwrap() - 1.5).abs() < 1e-12);
        // Andere Ticks und fehlende Preise ändern nichts.
        assert!(!q.apply(&price(TickType::Bid, 101.0)));
        assert!(!q.apply(&price(TickType::Last, -1.0)));
        assert!(!q.apply(&price(TickType::Last, f64::NAN)));
        assert!(!q.apply(&TickTypes::Size(TickSize {
            tick_type: TickType::LastSize,
            size: 3.0,
        })));
        assert_eq!(q.last, Some(101.5));
        // Verzögerte Kurse und Preis mit Größe zählen wie laufende.
        assert!(q.apply(&price(TickType::DelayedLast, 99.0)));
        assert!(q.apply(&TickTypes::PriceSize(TickPriceSize {
            price_tick_type: TickType::DelayedClose,
            price: 90.0,
            attributes: TickAttribute::default(),
            size_tick_type: TickType::DelayedLastSize,
            size: 1.0,
        })));
        assert_eq!(
            q,
            Quote {
                last: Some(99.0),
                close: Some(90.0)
            }
        );
        assert_eq!(
            Quote {
                last: Some(1.0),
                close: None
            }
            .change_percent(),
            None
        );
    }

    #[test]
    fn realtime_ticks_are_preserved_in_order_and_delayed_ticks_are_excluded() {
        let mut entry = Entry::new(&Listed {
            key: "SPY".into(),
            spec: InstrumentSpec::parse("SPY", None),
            background: false,
        });
        entry.apply_tick(&price(TickType::Last, 99.0));
        entry.apply_tick(&price(TickType::Last, 101.0));
        entry.apply_tick(&price(TickType::Last, 99.0));
        assert_eq!(entry.pending_last, vec![99.0, 101.0, 99.0]);
        assert_eq!(entry.quote.last, Some(99.0));

        // Verzögerte Ticks leeren `pending_last` und fügen keine Echtzeit-Ticks an.
        entry.apply_tick(&price(TickType::DelayedLast, 102.0));
        assert!(entry.delayed);
        assert!(entry.pending_last.is_empty());
    }

    #[test]
    fn lookups_and_subscriptions_take_turns_in_the_background() {
        assert_eq!(background_share(true, true, false), (true, false));
        assert_eq!(background_share(true, true, true), (false, true));
        // Wartet nur eines, darf es, auch zweimal hintereinander.
        assert_eq!(background_share(true, false, true), (true, false));
        assert_eq!(background_share(false, true, false), (false, true));
        assert_eq!(background_share(false, false, true), (false, false));
    }

    #[test]
    fn a_new_list_keeps_existing_entries_in_the_new_order() {
        let listed = |k: &str| Listed {
            key: k.into(),
            spec: InstrumentSpec::parse(k, None),
            background: false,
        };
        // (Schlüssel, Nummer des Anlegens): Bleibende behalten ihre Nummer.
        let make = |l: &Listed| (l.key.clone(), 2);
        let old = vec![("SPY".to_string(), 1), ("VX".to_string(), 1)];
        let new = reconcile(
            old,
            &[listed("RTY"), listed("VX"), listed("RTY")],
            |e: &(String, i32)| &e.0,
            make,
        );
        assert_eq!(new, [("RTY".into(), 2), ("VX".into(), 1)]);
    }

    #[test]
    fn outages_make_quotes_stale_and_1101_renews_them() {
        let mut feed = Feed::default();
        assert!(!feed.stale());
        assert!(!feed.notice(&Notice::new(
            1100,
            "Connectivity between IB and TWS has been lost."
        )));
        assert!(feed.stale());
        assert!(
            feed.notice(&Notice::new(1101, "restored - data lost")),
            "1101: neu"
        );
        assert!(!feed.stale());
        feed.notice(&Notice::new(
            2103,
            "Market data farm connection is broken:usfarm",
        ));
        assert!(feed.stale());
        // Eine Historienfarm ändert nichts an den Kursen.
        feed.notice(&Notice::new(2106, "HMDS data farm connection is OK:ushmds"));
        assert!(feed.stale());
        feed.notice(&Notice::new(
            2104,
            "Market data farm connection is OK:usfarm",
        ));
        assert!(!feed.stale());
        feed.notice(&Notice::new(1100, ""));
        assert!(!feed.notice(&Notice::new(1102, "restored - data maintained")));
        assert!(!feed.stale());
        // Mehrere auf einmal: 1101 irgendwo darin heißt neu.
        assert!(
            feed.notices(&[
                Notice::new(2104, "Market data farm connection is OK:usfarm"),
                Notice::new(1101, ""),
                Notice::new(2106, "HMDS data farm connection is OK:ushmds"),
            ])
            .renew
        );
        assert_eq!(
            feed.notices(&[Notice::new(1102, "")]),
            FeedChange::default()
        );
        assert_eq!(feed.notices(&[]), FeedChange::default());
        // 1100 und 1101 in derselben Leerung: vorher wie nachher nicht
        // veraltet, aber die Abos sind neu und die Zeilen gehen hinaus.
        assert_eq!(
            feed.notices(&[Notice::new(1100, ""), Notice::new(1101, "")]),
            FeedChange {
                renew: true,
                changed: true
            }
        );
        assert!(!feed.stale());
        // Nur „veraltet“ wechselt: hinaus, ohne neue Abos.
        assert_eq!(
            feed.notices(&[Notice::new(1100, "")]),
            FeedChange {
                renew: false,
                changed: true
            }
        );
        // Gestört und zurück in einer Leerung: nichts zu tun.
        assert_eq!(
            feed.notices(&[Notice::new(1102, ""), Notice::new(1100, "")]),
            FeedChange::default()
        );
    }

    #[test]
    fn the_seed_of_the_hub_counts_quote_farms_but_not_history_farms() {
        let quote_farm = Notice {
            code: 2103,
            farm: "usfarm".into(),
        };
        let history_farm = Notice {
            code: 2105,
            farm: "ushmds".into(),
        };
        let lost = Notice {
            code: 1100,
            farm: String::new(),
        };
        assert!(!Feed::seeded(&[]).stale());
        assert!(!Feed::seeded(std::slice::from_ref(&history_farm)).stale());
        assert!(Feed::seeded(std::slice::from_ref(&lost)).stale());
        // Vor dem Anhängen gestört: veraltet, bis die Farm zurück ist.
        let mut feed = Feed::seeded(&[quote_farm, history_farm]);
        assert!(feed.stale());
        feed.notice(&Notice::new(2106, "HMDS data farm connection is OK:ushmds"));
        assert!(feed.stale());
        feed.notice(&Notice::new(
            2104,
            "Market data farm connection is OK:usfarm",
        ));
        assert!(!feed.stale());
    }

    #[test]
    fn lookups_go_round_so_one_symbol_does_not_block_the_others() {
        let open = [true, false, true, true];
        assert_eq!(rotate(4, 0, |i| open[i]), Some(0));
        assert_eq!(rotate(4, 1, |i| open[i]), Some(2));
        assert_eq!(rotate(4, 4, |i| open[i]), Some(0), "nach dem Ende von vorn");
        assert_eq!(rotate(4, 3, |i| i == 1), Some(1));
        assert_eq!(rotate(4, 2, |_| false), None);
        assert_eq!(rotate(0, 0, |_| true), None);
    }

    #[test]
    fn a_depot_subscription_waits_for_quiet_without_holding_up_own_groups() {
        use crate::throttle::{START_QUIET, Throttle};
        let instrument = Instrument {
            symbol: "XYZ".into(),
            kind: kw_core::InstrumentKind::Stock,
            con_id: 1,
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: "XYZ".into(),
            currency: "USD".into(),
            local_symbol: "XYZ".into(),
            min_tick: 0.01,
            multiplier: None,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        };
        let entry = |key: &str, background: bool| {
            let mut e = Entry::new(&Listed {
                key: key.into(),
                spec: InstrumentSpec::parse(key, None),
                background,
            });
            e.set_instrument(instrument.clone());
            e
        };
        // Vorn ein Symbol nur aus dem Depot, dahinter eines aus einer
        // eigenen Gruppe; beide wollen ein Abo.
        let entries = [entry("XYZ", true), entry("ABC", false)];
        let t0 = Instant::now();
        let mut th = Throttle::new();
        th.connected(t0);
        // Ein Chart fragt eben ab: Das Depot wartet auf Ruhe, die eigene
        // Gruppe nicht.
        let chart = t0 + START_QUIET;
        th.record(chart, "stream:1:5m:true:2 D");
        let now = chart + Duration::from_millis(500);
        let quiet = th.idle(now).is_none_or(|d| d >= QUIET);
        assert!(!quiet);
        assert_eq!(next_subscription(&entries, now, quiet, false), Some(1));
        assert_eq!(next_subscription(&entries, now, quiet, true), Some(0));
        assert!(!th.background_turn_when_quiet(now, QUIET));
        // Nach QUIET ist das Depot dran; der Takt ist dann festgehalten.
        let now = chart + QUIET;
        let quiet = th.idle(now).is_none_or(|d| d >= QUIET);
        assert_eq!(next_subscription(&entries, now, quiet, false), Some(0));
        assert!(th.background_turn_when_quiet(now, QUIET));
        assert!(!th.background_turn_when_quiet(now, QUIET), "Takt vergeben");
        // Ohne Abo-Wunsch keines.
        assert_eq!(next_subscription(&[], now, true, false), None);
        // Scheitert jedes Abo gleich wieder, kommen trotzdem alle dran, auch
        // wenn die Wartezeit der ersten vor dem letzten Platz endet.
        let mut entries: Vec<Entry> = (0..40).map(|k| entry(&format!("S{k}"), true)).collect();
        let mut order = Vec::new();
        for k in 0..80 {
            let now = now + crate::throttle::BACKGROUND_GAP * k;
            let i = next_subscription(&entries, now, true, false).unwrap();
            entries[i].tried_at = Some(now);
            entries[i].retry_at = Some(now + RETRY);
            order.push(i);
        }
        let all: Vec<usize> = (0..40).collect();
        assert_eq!((&order[..40], &order[40..]), (&all[..], &all[..]));
    }

    #[test]
    fn delayed_ticks_and_types_are_recognised() {
        assert_eq!(delayed_tick(&price(TickType::DelayedLast, 1.0)), Some(true));
        assert_eq!(delayed_tick(&price(TickType::Last, 1.0)), Some(false));
        assert_eq!(delayed_tick(&price(TickType::Bid, 1.0)), None);
        assert_eq!(
            delayed_tick(&TickTypes::MarketDataType(MarketDataType::DelayedFrozen)),
            Some(true)
        );
        assert_eq!(
            delayed_tick(&TickTypes::MarketDataType(MarketDataType::Realtime)),
            Some(false)
        );
    }

    fn entry_of(key: &str) -> Entry {
        Entry::new(&Listed {
            key: key.into(),
            spec: InstrumentSpec::parse(key, None),
            background: true,
        })
    }

    fn unknown_contract() -> ResolveError {
        ResolveError::Ib(IbError::Tws {
            code: 200,
            message: "No security definition has been found for the request".into(),
            class: ErrorClass::Contract,
        })
    }

    #[test]
    fn a_contract_the_tws_does_not_know_rests_until_the_next_connection() {
        let t0 = Instant::now();
        let later = t0 + RETRY * 10;
        // Die Suche bekommt 200: Das Symbol ruht, auch lange danach.
        let mut e = entry_of("ABC.CVR");
        e.lookup_failed(t0, &unknown_contract(), true);
        assert!(e.unknown);
        assert!(!e.due(later), "kein Versuch jede Minute");
        // Neue Verbindung: genau ein neuer Versuch.
        e.unpark();
        assert!(e.due(t0));
        e.lookup_failed(t0, &unknown_contract(), true);
        assert!(!e.due(later));
        // Ohne Treffer nach einer Antwort ebenso.
        let mut e = entry_of("ABC.CVR");
        e.lookup_failed(
            t0,
            &ResolveError::Select(SelectError::NoMatch { received: 0 }),
            true,
        );
        assert!(!e.due(later));
        // Eine Antwort, die noch aus der vorigen Verbindung kommt, legt die
        // neue nicht still.
        let mut e = entry_of("ABC.CVR");
        e.lookup_failed(t0, &unknown_contract(), false);
        assert!(e.due(t0 + RETRY));
    }

    #[test]
    fn unsure_or_passing_failures_keep_retrying_every_minute() {
        let t0 = Instant::now();
        // Mehrdeutig, unbekannte Zeitzone, Treffer weggefiltert, Pacing,
        // Frist: nach RETRY wieder, auch mehrmals.
        let faults = [
            ResolveError::Select(SelectError::Ambiguous(vec!["A".into(), "B".into()])),
            ResolveError::TimeZone("Mars/Base".into()),
            ResolveError::Select(SelectError::NoMatch { received: 3 }),
            ResolveError::Ib(IbError::Tws {
                code: 162,
                message: "pacing violation".into(),
                class: ErrorClass::Pacing,
            }),
            ResolveError::Ib(IbError::Timeout("Kontraktsuche")),
            // 200 mit „ambiguous“: Es gibt mehrere, nicht keinen.
            ResolveError::Ib(IbError::Tws {
                code: 200,
                message: "The contract description specified for ABC is ambiguous.".into(),
                class: ErrorClass::Contract,
            }),
            // 321: Die Anfrage war ungültig, nicht der Kontrakt unbekannt.
            ResolveError::Ib(IbError::Tws {
                code: 321,
                message: "Error validating request".into(),
                class: ErrorClass::Contract,
            }),
        ];
        for err in &faults {
            let mut e = entry_of("ABC");
            for _ in 0..3 {
                e.lookup_failed(t0, err, true);
            }
            assert!(!e.due(t0), "{err}: erst nach RETRY");
            assert!(e.due(t0 + RETRY), "{err}: dann wieder");
        }
    }

    #[test]
    fn a_failing_subscription_never_parks_but_its_new_lookup_may() {
        let t0 = Instant::now();
        let instrument = Instrument {
            con_id: 9,
            kind: kw_core::InstrumentKind::Stock,
            symbol: "ABC".into(),
            local_symbol: "ABC".into(),
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: "ABC".into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        };
        let no_definition = IbError::Tws {
            code: 200,
            message: "No security definition has been found for the request".into(),
            class: ErrorClass::Contract,
        };
        // Das Abo bekommt 200, auch mehrmals: Kontrakt vergessen (er kann
        // aus dem Cache veraltet sein), nach RETRY neu suchen.
        let mut e = entry_of("ABC");
        for k in 0..3 {
            e.set_instrument(instrument.clone());
            e.fail(t0, Fault::of(no_definition.class()), &no_definition);
            assert_eq!(e.forget.take(), Some(9), "Runde {k}");
            assert!(e.instrument.is_none());
            assert!(e.due(t0 + RETRY), "Runde {k}");
        }
        // Die neue Suche bestätigt: Das Symbol ruht.
        e.lookup_failed(t0 + RETRY, &unknown_contract(), true);
        assert!(!e.due(t0 + RETRY * 10));
        // Ein Chart löst ihn auf: Das ruhende Symbol versucht das Abo.
        e.set_instrument(instrument);
        assert!(e.wants_subscription(t0));
    }

    #[test]
    fn failures_read_short() {
        assert_eq!(failure_text(Fault::NoPermission), "kein Abo");
        assert_eq!(failure_text(Fault::UnknownContract), "unbekannt");
        assert_eq!(failure_text(Fault::LineLimit), "Linien voll");
        assert_eq!(failure_text(Fault::Other), "Fehler");
    }
}
