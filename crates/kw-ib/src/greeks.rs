//! Laufende Kennzahlen der Optionen im Depot (Paket „Options-Vorteil“):
//! implizite Volatilität, Delta, Gamma, Theta, Modellpreis, Kurs des
//! Basiswerts sowie Bid, Ask und Last je Option, über die gemeinsame
//! Verbindung ([`Hub`]).
//!
//! - Ein eigener Thread ([`OptionQuoteWorker`]) für alle Fenster, nach dem
//!   Muster der Kurse der Watchlist ([`crate::quotes`]): Er hängt sich an die
//!   Verbindung ([`Hub::current`], [`Hub::poll`]) und beginnt nie selbst
//!   einen Versuch.
//! - Je Option ein laufendes Abo (`reqMktData` ohne Zusatz-Ticks,
//!   [`Session::option_market_data`]) mit conId, Art und Börse aus den
//!   Kontraktdetails ([`kw_core::Holding::exchange`], [`OptionListed::of`]).
//!   Höchstens [`MAX_OPTION_QUOTES`] Abos; weitere Optionen stehen mit
//!   [`TOO_MANY`] in der Liste und bekommen keines.
//! - Die Abos gehören zum Hintergrund wie die Kurse, die nur das Depot
//!   braucht: eines je Takt ([`Session::background_turn_when_quiet`]: 30 s
//!   nach dem Verbinden, dann höchstens alle 2,5 s, geteilt mit Vorladen,
//!   Angaben der Optionen und Depot-Kursen) und nur, wenn die Bremse
//!   [`QUIET`] lang frei war, geprüft und festgehalten unter einer Sperre;
//!   nie dichter als [`SUBSCRIBE_GAP`]. Das Abo selbst zählt nicht in der
//!   Bremse, die den Abfragen von Historie und Kontrakten gilt.
//! - Reihenfolge der Abos: zuerst Optionen, die noch nie eines hatten, dann
//!   reihum, damit Optionen, deren Abo immer wieder scheitert, die übrigen
//!   nicht aufhalten.
//! - Kennzahlen aus den Berechnungen der TWS ([`OptionState`]): Die des
//!   Modells (`TickType` 13, verzögert 83) gehen je Feld vor; fehlt dort ein
//!   Feld, gilt der Wert der letzten Berechnung zu Bid, Ask oder Last (10 bis
//!   12, verzögert 80 bis 82). Der Modellpreis kommt nur aus dem Modell.
//!   Ein Feld, das die TWS (noch) nicht berechnet hat (`ibapi` macht aus
//!   ihren Platzhaltern `None`), überschreibt keinen bekannten Wert; erst ein
//!   neues Abo beginnt ohne alte Werte. Die implizite Volatilität gilt nur
//!   renditebasiert (Anteil je Jahr, [`RETURN_BASED`]). Fehlt die Angabe
//!   der Konvention, gilt wie bei IB üblich renditebasiert; eine andere
//!   (preisbasiert) geht nicht hinaus und nimmt eine bekannte zurück. Delta
//!   und die übrigen Kennzahlen bleiben.
//! - Geld, Brief und Last: -1 (bei IB „keiner“) löscht die Seite, damit
//!   keine alte Mitte stehen bleibt und der Preis auf Modell oder Last
//!   zurückfällt.
//! - Laufende, eingefrorene und verzögerte Werte stehen nie nebeneinander:
//!   Wechselt die Art, beginnen die Werte neu; nur laufende, die einfrieren,
//!   bleiben. Eingefroren und verzögert heißen beide
//!   [`OptionQuote::delayed`].
//! - Veraltet ([`OptionQuote::stale`]) wie bei den Kursen ([`Feed`]): ohne
//!   Verbindung, nach 1100 bis 1101/1102 und solange eine Kursfarm gestört
//!   ist (2103 bis 2104), auch eine schon vor dem Anhängen gestörte
//!   ([`Feed::seeded`]). Nach 1101 wird jedes Abo neu gestellt, im Takt.
//!   Fehlt die Berechtigung (10089 bis 10091 als Hinweis, 354 als Fehler),
//!   steht „kein Abo“ in der Zeile; nach einem Fehler folgt nach [`RETRY`]
//!   ein neuer Versuch.
//! - Der Stand geht nur bei Änderung an die Fenster, höchstens alle
//!   [`EMIT_EVERY`], als ganze Liste in der Reihenfolge von
//!   [`OptionQuoteWorker::set_list`].
//! - Ins Log gehen nur Anzahlen und Kennungen der TWS, keine Symbole,
//!   Strikes, conIds oder Beträge; Texte der TWS auch nicht, denn sie können
//!   den Kontrakt nennen.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ibapi::contracts::OptionComputation;
use ibapi::contracts::tick_types::TickType;
use ibapi::market_data::MarketDataType;
use ibapi::market_data::realtime::TickTypes;
use ibapi::subscriptions::Subscription;
use kw_core::{Holding, HoldingKind};

use crate::hub::Hub;
use crate::ib::{IbError, Session};
use crate::lines::{Line, METER};
use crate::live::{Fault, Notice};
use crate::quotes::{
    DELAYED_NOTICE, Feed, NO_ENTITLEMENT, QUIET, QuoteItem, QuoteStatus, RECONNECT, RETRY,
    SUBSCRIBE_GAP, failure_text, quote_item, rotate,
};

/// Konvention der Volatilität einer Berechnung (`tick_attribute` der TWS):
/// 0 renditebasiert, als Anteil je Jahr; 1 preisbasiert, eine absolute
/// Größe in Preiseinheiten. Ohne Angabe gilt 0: Das Feld kam erst mit
/// späteren Server-Versionen dazu, und davor war jede IV renditebasiert.
pub const RETURN_BASED: i32 = 0;

/// Höchstens so viele Optionen bekommen ein Abo.
pub const MAX_OPTION_QUOTES: usize = 40;
/// Höchstens so oft geht der Stand an die Fenster.
pub const EMIT_EVERY: Duration = Duration::from_millis(500);
/// Kurzer Grund für Optionen über [`MAX_OPTION_QUOTES`].
pub const TOO_MANY: &str = "zu viele";
/// Takt des Threads ohne Ereignisse.
const TICK: Duration = Duration::from_millis(100);

/// Eine Option, deren Kennzahlen laufen sollen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionListed {
    pub con_id: i64,
    /// [`HoldingKind::Option`] (OPT) oder [`HoldingKind::FutureOption`] (FOP).
    pub kind: HoldingKind,
    /// Börse für das Kursabo, etwa `SMART` oder `CME`.
    pub exchange: String,
}

impl OptionListed {
    /// Aus einer Position: nur Optionen mit lesbaren Bedingungen, gültiger
    /// conId und bekannter Börse ([`Holding::exchange`]).
    pub fn of(h: &Holding) -> Option<OptionListed> {
        let option =
            matches!(h.kind, HoldingKind::Option | HoldingKind::FutureOption) && h.option.is_some();
        let valid = (1..=i64::from(i32::MAX)).contains(&h.con_id);
        let exchange = h
            .exchange
            .as_deref()
            .map(str::trim)
            .filter(|x| !x.is_empty())?;
        (option && valid).then(|| OptionListed {
            con_id: h.con_id,
            kind: h.kind,
            exchange: exchange.to_owned(),
        })
    }
}

/// Stand einer Option für die Fenster. Preise je Einheit des Basiswerts,
/// ohne Multiplikator, wie die TWS sie meldet.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionQuote {
    pub con_id: i64,
    /// Implizite Volatilität als Anteil je Jahr (0.18 = 18 %).
    pub implied_vol: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    /// Wertverlust je Tag, wie die TWS ihn meldet.
    pub theta: Option<f64>,
    /// Preis der Option laut Modell der TWS.
    pub model_price: Option<f64>,
    /// Kurs des Basiswerts, mit dem die TWS gerechnet hat.
    pub underlying_price: Option<f64>,
    /// Geld; 0 heißt: kein Käufer. `None`: keins bekannt oder von der TWS
    /// zurückgezogen (-1), ebenso bei Brief und Last.
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    /// Die Werte sind nicht laufend: verzögert oder eingefroren (etwa nach
    /// Handelsschluss). Alle Werte einer Zeile sind von derselben Art.
    pub delayed: bool,
    /// Die Werte können alt sein: keine Verbindung, kein laufendes Abo, 1100
    /// oder Kursfarm gestört.
    pub stale: bool,
    pub status: QuoteStatus,
}

/// Art der Werte eines Abos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freshness {
    Live,
    /// Die letzten laufenden Werte, etwa nach Handelsschluss (Marktdatentyp
    /// „eingefroren“). Die TWS meldet sie mit den Tick-Arten laufender
    /// Werte.
    Frozen,
    /// Verzögerte Tick-Arten, Marktdatentyp „verzögert“ (auch eingefroren)
    /// oder Hinweis 10167.
    Delayed,
}

/// Implizite Volatilität einer Berechnung nach ihrer Konvention.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Vol {
    /// Keine brauchbare Angabe: Die bekannte bleibt.
    Missing,
    /// Renditebasiert, als Anteil je Jahr: Sie gilt.
    Return(f64),
    /// Preisbasiert oder ohne Konvention: nicht als Anteil je Jahr zu
    /// lesen. Sie geht nicht hinaus und nimmt eine bekannte zurück, damit
    /// keine alte neben neuen Kennzahlen steht.
    Other,
}

impl Vol {
    fn of(c: &OptionComputation) -> Vol {
        match c.implied_volatility.filter(|v| v.is_finite() && *v > 0.0) {
            None => Vol::Missing,
            Some(v) if c.tick_attribute.unwrap_or(RETURN_BASED) == RETURN_BASED => Vol::Return(v),
            Some(_) => Vol::Other,
        }
    }
}

/// Werte einer Berechnung der TWS, nur die brauchbaren.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Computed {
    implied_vol: Option<f64>,
    delta: Option<f64>,
    gamma: Option<f64>,
    theta: Option<f64>,
    price: Option<f64>,
    underlying: Option<f64>,
}

impl Computed {
    /// Übernimmt nur endliche Werte im möglichen Bereich: Kurs des
    /// Basiswerts > 0, Preis ≥ 0, Delta in [-1, 1], Gamma ≥ 0. Die
    /// Volatilität kommt nach ihrer Konvention getrennt ([`Vol::of`]).
    fn of(c: &OptionComputation) -> Computed {
        let finite = |v: Option<f64>| v.filter(|x| x.is_finite());
        Computed {
            implied_vol: None,
            delta: finite(c.delta).filter(|d| (-1.0..=1.0).contains(d)),
            gamma: finite(c.gamma).filter(|g| *g >= 0.0),
            theta: finite(c.theta),
            price: finite(c.option_price).filter(|p| *p >= 0.0),
            underlying: finite(c.underlying_price).filter(|p| *p > 0.0),
        }
    }

    /// Bekannte Werte von `new` ersetzen die alten, fehlende lassen sie
    /// stehen; die Volatilität nach [`Vol`]. `true`, wenn sich etwas
    /// geändert hat.
    fn merge(&mut self, new: Computed, vol: Vol) -> bool {
        let mut changed = false;
        match vol {
            Vol::Return(v) if self.implied_vol != Some(v) => {
                self.implied_vol = Some(v);
                changed = true;
            }
            Vol::Other if self.implied_vol.is_some() => {
                self.implied_vol = None;
                changed = true;
            }
            _ => {}
        }
        for (slot, value) in [
            (&mut self.delta, new.delta),
            (&mut self.gamma, new.gamma),
            (&mut self.theta, new.theta),
            (&mut self.price, new.price),
            (&mut self.underlying, new.underlying),
        ] {
            if let Some(v) = value
                && *slot != Some(v)
            {
                *slot = Some(v);
                changed = true;
            }
        }
        changed
    }

    fn any(&self) -> bool {
        [
            self.implied_vol,
            self.delta,
            self.gamma,
            self.theta,
            self.price,
            self.underlying,
        ]
        .iter()
        .any(Option::is_some)
    }
}

/// Woher eine Berechnung stammt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Modell der TWS (13, verzögert 83).
    Model,
    /// Zu Bid, Ask oder Last (10 bis 12, verzögert 80 bis 82).
    Market,
}

/// Quelle einer Berechnung und ob sie verzögert ist; `None` für andere
/// Arten (etwa eigene Berechnungen, 53), die nicht zählen.
fn computation_source(t: TickType) -> Option<(Source, bool)> {
    match t {
        TickType::ModelOption => Some((Source::Model, false)),
        TickType::DelayedModelOption => Some((Source::Model, true)),
        TickType::BidOption | TickType::AskOption | TickType::LastOption => {
            Some((Source::Market, false))
        }
        TickType::DelayedBidOption | TickType::DelayedAskOption | TickType::DelayedLastOption => {
            Some((Source::Market, true))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Bid,
    Ask,
    Last,
}

/// Seite eines Preis-Ticks und ob er verzögert ist.
fn price_side(t: TickType) -> Option<(Side, bool)> {
    match t {
        TickType::Bid => Some((Side::Bid, false)),
        TickType::DelayedBid => Some((Side::Bid, true)),
        TickType::Ask => Some((Side::Ask, false)),
        TickType::DelayedAsk => Some((Side::Ask, true)),
        TickType::Last => Some((Side::Last, false)),
        TickType::DelayedLast => Some((Side::Last, true)),
        _ => None,
    }
}

/// Stand eines Abos aus den Ticks der TWS; die reine Abbildung von `ibapi`
/// auf [`OptionQuote`], ohne Verbindung prüfbar.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionState {
    model: Computed,
    market: Computed,
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    /// Art aller gespeicherten Werte.
    freshness: Freshness,
    status: QuoteStatus,
}

impl Default for OptionState {
    fn default() -> OptionState {
        OptionState {
            model: Computed::default(),
            market: Computed::default(),
            bid: None,
            ask: None,
            last: None,
            freshness: Freshness::Live,
            status: QuoteStatus::Waiting,
        }
    }
}

impl OptionState {
    fn failed(why: &'static str) -> OptionState {
        OptionState {
            status: QuoteStatus::Failed(why),
            ..OptionState::default()
        }
    }

    /// Übernimmt einen Tick; `true`, wenn sich der Stand geändert hat.
    ///
    /// - Berechnungen ([`TickTypes::OptionComputation`]): je Quelle (Modell
    ///   oder Bid/Ask/Last) ersetzen bekannte Felder die alten; fehlende
    ///   lassen sie stehen.
    /// - Preise: Bid ≥ 0 (0 = kein Käufer), Ask und Last > 0 gelten. Andere
    ///   (bei IB -1 für „keiner“, etwa ein zurückgezogenes Geld) löschen die
    ///   Seite, damit keine alte Mitte stehen bleibt. Nicht endliche ändern
    ///   nichts.
    /// - Art der Werte: verzögerte Ticks und der Marktdatentyp „verzögert“
    ///   machen sie verzögert, der Marktdatentyp „eingefroren“ eingefroren,
    ///   laufende Ticks (außer eingefroren) und „laufend“ laufend. Wechselt
    ///   die Art, beginnen die Werte neu, bevor der Tick gilt
    ///   ([`Self::switch`]).
    pub fn apply(&mut self, tick: &TickTypes) -> bool {
        let mut changed = match tick {
            TickTypes::OptionComputation(c) => match computation_source(c.tick_type) {
                Some((source, delayed)) => {
                    let switched = self.switch(self.kind_of_tick(delayed));
                    let slot = match source {
                        Source::Model => &mut self.model,
                        Source::Market => &mut self.market,
                    };
                    slot.merge(Computed::of(c), Vol::of(c)) | switched
                }
                None => false,
            },
            TickTypes::Price(p) => self.price(p.tick_type, p.price),
            TickTypes::PriceSize(p) => self.price(p.price_tick_type, p.price),
            TickTypes::MarketDataType(t) => match t {
                MarketDataType::Realtime => self.switch(Freshness::Live),
                MarketDataType::Frozen => self.switch(Freshness::Frozen),
                MarketDataType::Delayed | MarketDataType::DelayedFrozen => {
                    self.switch(Freshness::Delayed)
                }
                _ => false,
            },
            _ => false,
        };
        if self.status != QuoteStatus::Live && self.has_value() {
            self.status = QuoteStatus::Live;
            changed = true;
        }
        changed
    }

    /// Hinweis der TWS zum Abo (nur die Kennung); `true` bei Änderung.
    /// Fehlende Berechtigung (10089 bis 10091) gilt nur, solange kein Wert
    /// kam; das Abo bleibt, kommen doch Werte, gelten sie. 10167: Es kommen
    /// verzögerte Kurse.
    pub fn notice(&mut self, code: i32) -> bool {
        if NO_ENTITLEMENT.contains(&code) && self.status != QuoteStatus::Live {
            let failed = QuoteStatus::Failed(failure_text(Fault::NoPermission));
            let changed = self.status != failed;
            self.status = failed;
            changed
        } else if code == DELAYED_NOTICE {
            self.switch(Freshness::Delayed)
        } else {
            false
        }
    }

    /// Stand für die Fenster: je Feld das Modell vor Bid/Ask/Last, der
    /// Modellpreis nur aus dem Modell.
    pub fn quote(&self, con_id: i64, stale: bool) -> OptionQuote {
        let (m, k) = (&self.model, &self.market);
        OptionQuote {
            con_id,
            implied_vol: m.implied_vol.or(k.implied_vol),
            delta: m.delta.or(k.delta),
            gamma: m.gamma.or(k.gamma),
            theta: m.theta.or(k.theta),
            model_price: m.price,
            underlying_price: m.underlying.or(k.underlying),
            bid: self.bid,
            ask: self.ask,
            last: self.last,
            delayed: self.freshness != Freshness::Live,
            stale,
            status: self.status.clone(),
        }
    }

    fn price(&mut self, kind: TickType, price: f64) -> bool {
        let Some((side, delayed)) = price_side(kind) else {
            return false;
        };
        let mut changed = self.switch(self.kind_of_tick(delayed));
        if !price.is_finite() {
            return changed;
        }
        let valid = match side {
            Side::Bid => price >= 0.0,
            Side::Ask | Side::Last => price > 0.0,
        };
        let slot = match side {
            Side::Bid => &mut self.bid,
            Side::Ask => &mut self.ask,
            Side::Last => &mut self.last,
        };
        // Ungültig heißt bei IB „keiner“ (-1): Die Seite ist weg.
        let new = valid.then_some(price);
        if *slot != new {
            *slot = new;
            changed = true;
        }
        changed
    }

    /// Art eines Werte-Ticks: verzögerte Tick-Arten sind verzögert; laufende
    /// gelten als eingefroren, solange die TWS das angesagt hat, sonst als
    /// laufend.
    fn kind_of_tick(&self, delayed: bool) -> Freshness {
        match (delayed, self.freshness) {
            (true, _) => Freshness::Delayed,
            (false, Freshness::Frozen) => Freshness::Frozen,
            (false, _) => Freshness::Live,
        }
    }

    /// Wechselt die Art der Werte; `true` bei Wechsel. Die bisherigen Werte
    /// bleiben nur, wenn laufende einfrieren (es sind die letzten
    /// laufenden). Sonst beginnen sie neu, damit keine Mitte aus zwei Zeiten
    /// und keine verzögerte Kennzahl als laufend erscheint (Codex Optionen
    /// R2); „live“ gilt dann erst wieder mit dem ersten brauchbaren Wert,
    /// und bis dahin zählt ein Hinweis auf fehlende Berechtigung (R3).
    fn switch(&mut self, to: Freshness) -> bool {
        if self.freshness == to {
            return false;
        }
        if !(self.freshness == Freshness::Live && to == Freshness::Frozen) {
            self.model = Computed::default();
            self.market = Computed::default();
            self.bid = None;
            self.ask = None;
            self.last = None;
            if self.status == QuoteStatus::Live {
                self.status = QuoteStatus::Waiting;
            }
        }
        self.freshness = to;
        true
    }

    fn has_value(&self) -> bool {
        self.model.any()
            || self.market.any()
            || self.bid.is_some()
            || self.ask.is_some()
            || self.last.is_some()
    }
}

/// Fehler fürs Log ohne Text der TWS und ohne conId.
fn brief(e: &IbError) -> String {
    match e {
        IbError::Tws { code, .. } => format!("TWS {code}"),
        IbError::InvalidConId(_) => "ungültige conId".into(),
        other => other.to_string(),
    }
}

/// Eine Option der Liste mit ihrem Abo `S` (im Thread ein
/// `Subscription<TickTypes>`, in den Tests `()`).
#[derive(Debug)]
struct Entry<S> {
    listed: OptionListed,
    state: OptionState,
    sub: Option<S>,
    /// Das Abo ist neu zu stellen (nach 1101).
    renew: bool,
    /// Nach einem Fehler erst ab dann wieder.
    retry_at: Option<Instant>,
    /// Über [`MAX_OPTION_QUOTES`]: kein Abo.
    over: bool,
    /// Hatte schon einmal ein Abo oder einen Versuch; nie versuchte gehen
    /// vor ([`Board::next_due`]).
    tried: bool,
}

impl<S> Entry<S> {
    fn new(listed: &OptionListed) -> Entry<S> {
        Entry {
            listed: listed.clone(),
            state: OptionState::default(),
            sub: None,
            renew: false,
            retry_at: None,
            over: false,
            tried: false,
        }
    }

    fn wants_subscription(&self, now: Instant) -> bool {
        !self.over && (self.sub.is_none() || self.renew) && self.retry_at.is_none_or(|t| now >= t)
    }

    fn set_over(&mut self, over: bool) {
        if over == self.over {
            return;
        }
        self.over = over;
        self.sub = None;
        self.renew = false;
        self.retry_at = None;
        self.tried = false;
        self.state = if over {
            OptionState::failed(TOO_MANY)
        } else {
            OptionState::default()
        };
    }

    fn fail(&mut self, now: Instant, fault: Fault, why: &IbError) {
        log::warn!("Optionskurse: Abo gescheitert ({})", brief(why));
        if fault == Fault::LineLimit {
            METER.refused();
        }
        self.sub = None;
        self.renew = false;
        self.tried = true;
        self.state.status = QuoteStatus::Failed(failure_text(fault));
        self.retry_at = Some(now + RETRY);
    }

    fn row(&self, stale: bool) -> OptionQuote {
        // Nach 1101 gilt das alte Abo erst nach der Erneuerung wieder.
        let stale = stale || self.sub.is_none() || self.renew;
        self.state.quote(self.listed.con_id, stale)
    }
}

/// Die Liste der Optionen mit ihren Abos; der ganze Zustand des Threads
/// außer der Verbindung.
#[derive(Debug)]
struct Board<S> {
    entries: Vec<Entry<S>>,
    /// Ab hier sucht [`Board::next_due`] reihum: hinter der zuletzt
    /// begonnenen Option.
    cursor: usize,
}

impl<S> Board<S> {
    fn new() -> Board<S> {
        Board {
            entries: Vec::new(),
            cursor: 0,
        }
    }

    /// Neue Liste aus der alten: Einträge mit gleicher conId, Art und Börse
    /// bleiben samt Abo und Werten, neue entstehen ohne, die übrigen fallen
    /// weg (ihr Abo endet). Doppelte conIds zählen einmal, die erste gilt.
    /// Ab [`MAX_OPTION_QUOTES`] gibt es kein Abo.
    fn set_list(&mut self, list: &[OptionListed]) {
        let mut old = std::mem::take(&mut self.entries);
        let mut seen: Vec<i64> = Vec::with_capacity(list.len());
        for l in list {
            if seen.contains(&l.con_id) {
                continue;
            }
            seen.push(l.con_id);
            let entry = match old.iter().position(|o| o.listed == *l) {
                Some(i) => old.swap_remove(i),
                None => Entry::new(l),
            };
            self.entries.push(entry);
        }
        for (i, e) in self.entries.iter_mut().enumerate() {
            e.set_over(i >= MAX_OPTION_QUOTES);
        }
    }

    /// (Optionen der Liste, davon ohne Abo, weil über der Grenze).
    fn counts(&self) -> (usize, usize) {
        let over = self.entries.iter().filter(|e| e.over).count();
        (self.entries.len(), over)
    }

    /// Gibt es eine Option, die ein Abo will (und damit die Verbindung)?
    fn wants_connection(&self) -> bool {
        self.entries.iter().any(|e| !e.over)
    }

    /// Die Verbindung ist weg: Jedes Abo endet, die Werte bleiben (veraltet).
    /// `true`, wenn ein Abo endete.
    fn disconnected(&mut self) -> bool {
        let mut changed = false;
        for e in &mut self.entries {
            changed |= e.sub.take().is_some();
            e.renew = false;
        }
        changed
    }

    /// 1101: Jedes laufende Abo ist neu zu stellen.
    fn renew_all(&mut self) {
        for e in &mut self.entries {
            e.renew = e.sub.is_some();
        }
    }

    /// Option, die jetzt ein (neues) Abo will: zuerst eine, die noch nie
    /// eines hatte, in der Reihenfolge der Liste; sonst reihum hinter der
    /// zuletzt begonnenen. Sonst würden Optionen vorn, deren Abo immer
    /// wieder scheitert, nach [`RETRY`] erneut fällig, bevor der Takt die
    /// übrigen erreicht (Codex Optionen R2).
    fn next_due(&self, now: Instant) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| !e.tried && e.wants_subscription(now))
            .or_else(|| {
                rotate(self.entries.len(), self.cursor, |i| {
                    self.entries[i].wants_subscription(now)
                })
            })
    }

    /// Vor einem neuen Abo: das alte endet, die Werte beginnen neu, damit
    /// kein neuer Kurs neben einer alten Kennzahl steht.
    fn begin(&mut self, i: usize) -> OptionListed {
        self.cursor = i + 1;
        let e = &mut self.entries[i];
        e.sub = None;
        e.renew = false;
        e.tried = true;
        e.state = OptionState::default();
        e.listed.clone()
    }

    fn subscribed(&mut self, i: usize, sub: S) {
        let e = &mut self.entries[i];
        e.sub = Some(sub);
        e.tried = true;
        e.retry_at = None;
    }

    fn rows(&self, stale: bool) -> Vec<OptionQuote> {
        self.entries.iter().map(|e| e.row(stale)).collect()
    }
}

/// Wann der Stand an die Fenster geht: nur geändert und höchstens alle
/// [`EMIT_EVERY`].
#[derive(Debug, Default)]
struct Pacer {
    last: Option<Vec<OptionQuote>>,
    at: Option<Instant>,
}

impl Pacer {
    /// Ist seit dem letzten Stand [`EMIT_EVERY`] vergangen?
    fn ready(&self, now: Instant) -> bool {
        self.at.is_none_or(|t| now >= t + EMIT_EVERY)
    }

    /// `rows`, wenn sie jetzt an die Fenster gehen; `None`, wenn zu früh
    /// oder unverändert.
    fn take(&mut self, rows: Vec<OptionQuote>, now: Instant) -> Option<Vec<OptionQuote>> {
        if !self.ready(now) || self.last.as_ref() == Some(&rows) {
            return None;
        }
        self.last = Some(rows.clone());
        self.at = Some(now);
        Some(rows)
    }
}

enum Command {
    List(Vec<OptionListed>),
    Close,
}

/// Der Thread der Optionskennzahlen.
pub struct OptionQuoteWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl OptionQuoteWorker {
    /// Startet den Thread an der gemeinsamen Verbindung. `emit` bekommt den
    /// Stand aller Optionen der Liste; gibt es `false` zurück (Programm
    /// endet), endet der Thread.
    pub fn start(
        hub: Arc<Hub>,
        list: Vec<OptionListed>,
        emit: impl FnMut(Vec<OptionQuote>) -> bool + Send + 'static,
    ) -> std::io::Result<OptionQuoteWorker> {
        let (commands, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kw-ib-optionen".into())
            .spawn(move || run(hub, list, rx, emit))?;
        Ok(OptionQuoteWorker {
            commands,
            thread: Some(thread),
        })
    }

    /// Neue Liste; bestehende Abos mit gleicher conId, Art und Börse bleiben.
    pub fn set_list(&self, list: Vec<OptionListed>) {
        let _ = self.commands.send(Command::List(list));
    }

    /// Beendet den Thread, ohne zu warten.
    pub fn close(&mut self) {
        let _ = self.commands.send(Command::Close);
        self.thread.take();
    }
}

impl Drop for OptionQuoteWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Liest alles Eingegangene eines Abos; `true`, wenn sich der Stand
/// geändert hat.
fn read(e: &mut Entry<Line<Subscription<TickTypes>>>, now: Instant) -> bool {
    let Some(sub) = e.sub.take() else {
        return false;
    };
    let mut changed = false;
    let mut failed: Option<IbError> = None;
    while let Some(item) = sub.try_next() {
        match quote_item(item, "Optionskurse") {
            Ok(QuoteItem::Tick(tick)) => changed |= e.state.apply(&tick),
            Ok(QuoteItem::Notice(n)) => {
                // Nur die Kennung: Der Text kann den Kontrakt nennen.
                log::info!("Optionskurse: TWS {}", n.code);
                changed |= e.state.notice(n.code);
            }
            Err(err) => {
                failed = Some(err);
                break;
            }
        }
    }
    if failed.is_none() && sub.is_terminated() {
        failed = Some(IbError::Data("Abo beendet".into()));
    }
    e.sub = Some(sub);
    if let Some(err) = failed {
        e.fail(now, Fault::of(err.class()), &err);
        changed = true;
    }
    changed
}

/// Meldungen der Verbindung für die Tafel: Sie führen `feed`, und nach
/// 1101 ist jedes Abo neu zu stellen (bis dahin veraltet). `true`, wenn die
/// Zeilen hinaus müssen, auch bei 1100 und 1101 in derselben Leerung
/// (Codex Optionen R2).
fn take_notices<S>(feed: &mut Feed, board: &mut Board<S>, notices: &[Notice]) -> bool {
    let change = feed.notices(notices);
    if change.renew {
        log::info!("Optionskurse: 1101, Abos neu");
        board.renew_all();
    }
    change.changed
}

/// Loggt die Anzahlen der Liste, wenn sie sich geändert haben.
fn log_counts<S>(board: &Board<S>, before: Option<(usize, usize)>) -> Option<(usize, usize)> {
    let now = board.counts();
    if before != Some(now) {
        log::info!(
            "Optionskurse: {} Optionen, davon {} über der Grenze",
            now.0,
            now.1
        );
    }
    Some(now)
}

fn run(
    hub: Arc<Hub>,
    list: Vec<OptionListed>,
    rx: Receiver<Command>,
    mut emit: impl FnMut(Vec<OptionQuote>) -> bool,
) {
    let mut board: Board<Line<Subscription<TickTypes>>> = Board::new();
    board.set_list(&list);
    let mut counts = log_counts(&board, None);
    let mut conn: Option<Session> = None;
    let mut feed = Feed::default();
    let mut joining: Option<u64> = None;
    let mut next_connect = Instant::now();
    let mut last_subscribe: Option<Instant> = None;
    let mut pacer = Pacer::default();
    let mut dirty = true;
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
                    board.set_list(&list);
                    counts = log_counts(&board, counts);
                    dirty = true;
                }
            }
        }
        let now = Instant::now();
        if conn.as_ref().is_some_and(|s| !s.is_connected()) {
            log::info!("Optionskurse: Verbindung weg");
            conn = None;
            feed = Feed::default();
            dirty = true;
        }
        if conn.is_none() {
            dirty |= board.disconnected();
        }
        if conn.is_none() && board.wants_connection() {
            match joining {
                Some(link) => match hub.poll(link, Duration::ZERO) {
                    None => {}
                    Some(Ok(joined)) => {
                        log::info!("Optionskurse: an Verbindung {}", joined.link);
                        // Stand der Verbindung: 1100 und gestörte Kursfarmen;
                        // gestörte Historienfarmen zählen nicht.
                        feed = Feed::seeded(&joined.seed);
                        conn = Some(joined.session);
                        joining = None;
                        dirty = true;
                    }
                    Some(Err(f)) => {
                        log::info!("Optionskurse: keine Verbindung ({})", f.message);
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
            dirty |= take_notices(&mut feed, &mut board, &notices);
            // Charts gehen vor: nur nach Ruhe der Bremse, im Takt des
            // Hintergrunds, beides unter einer Sperre geprüft und gehalten.
            let gap_over = last_subscribe.is_none_or(|t| now >= t + SUBSCRIBE_GAP);
            if gap_over
                && let Some(i) = board.next_due(now)
                && session.background_turn_when_quiet(QUIET)
            {
                let listed = board.begin(i);
                match session.option_market_data(listed.con_id, listed.kind, &listed.exchange) {
                    Ok(sub) => board.subscribed(i, sub),
                    Err(err) => board.entries[i].fail(now, Fault::of(err.class()), &err),
                }
                last_subscribe = Some(Instant::now());
                dirty = true;
            }
        }
        let now = Instant::now();
        for e in &mut board.entries {
            dirty |= read(e, now);
        }
        if dirty && pacer.ready(now) {
            let stale = conn.is_none() || feed.stale();
            if let Some(rows) = pacer.take(board.rows(stale), now)
                && !emit(rows)
            {
                break;
            }
            dirty = false;
        }
    }
    log::info!("Optionskurse: Thread endet");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ibapi::market_data::realtime::{TickAttribute, TickPrice, TickPriceSize, TickSize};
    use jiff::civil::date;
    use kw_core::{OptionTerms, Right};

    fn price(tick_type: TickType, price: f64) -> TickTypes {
        TickTypes::Price(TickPrice {
            tick_type,
            price,
            attributes: TickAttribute::default(),
        })
    }

    /// Berechnung der TWS mit erfundenen Werten, renditebasiert; `None` wie
    /// „nicht berechnet“.
    fn computation(
        tick_type: TickType,
        iv: Option<f64>,
        delta: Option<f64>,
        option_price: Option<f64>,
        underlying: Option<f64>,
    ) -> TickTypes {
        with_basis(
            computation_raw(tick_type, iv, delta, option_price, underlying),
            Some(RETURN_BASED),
        )
    }

    /// Dieselbe Berechnung mit anderer Konvention der Volatilität.
    fn with_basis(tick: TickTypes, basis: Option<i32>) -> TickTypes {
        match tick {
            TickTypes::OptionComputation(mut c) => {
                c.tick_attribute = basis;
                TickTypes::OptionComputation(c)
            }
            other => other,
        }
    }

    fn computation_raw(
        tick_type: TickType,
        iv: Option<f64>,
        delta: Option<f64>,
        option_price: Option<f64>,
        underlying: Option<f64>,
    ) -> TickTypes {
        TickTypes::OptionComputation(OptionComputation {
            tick_type,
            tick_attribute: None,
            implied_volatility: iv,
            delta,
            option_price,
            present_value_dividend: None,
            gamma: delta.map(|_| 0.012),
            vega: None,
            theta: delta.map(|_| -0.35),
            underlying_price: underlying,
        })
    }

    fn listed(con_id: i64, exchange: &str) -> OptionListed {
        OptionListed {
            con_id,
            kind: HoldingKind::Option,
            exchange: exchange.into(),
        }
    }

    #[test]
    fn the_model_goes_first_and_bid_ask_last_fill_in_until_it_comes() {
        let mut s = OptionState::default();
        assert_eq!(s.quote(7, false).status, QuoteStatus::Waiting);
        // Zuerst nur die Berechnung zum Bid: Sie gilt, solange kein Modell kam.
        assert!(s.apply(&computation(
            TickType::BidOption,
            Some(0.21),
            Some(-0.31),
            Some(2.30),
            Some(101.0)
        )));
        let q = s.quote(7, false);
        assert_eq!(q.status, QuoteStatus::Live);
        assert_eq!(
            (q.implied_vol, q.delta, q.underlying_price),
            (Some(0.21), Some(-0.31), Some(101.0))
        );
        assert_eq!(q.model_price, None, "Modellpreis nur aus dem Modell");
        // Die letzte andere Berechnung zählt (Ask nach Bid).
        assert!(s.apply(&computation(
            TickType::AskOption,
            Some(0.23),
            None,
            Some(2.40),
            None
        )));
        let q = s.quote(7, false);
        assert_eq!((q.implied_vol, q.delta), (Some(0.23), Some(-0.31)));
        // Das Modell geht vor, je Feld; ohne IV im Modell bleibt die vom Ask.
        assert!(s.apply(&computation(
            TickType::ModelOption,
            None,
            Some(-0.28),
            Some(2.35),
            Some(100.5)
        )));
        let q = s.quote(7, false);
        assert_eq!(q.delta, Some(-0.28));
        assert_eq!(q.model_price, Some(2.35));
        assert_eq!(q.underlying_price, Some(100.5));
        assert_eq!(q.implied_vol, Some(0.23));
        assert_eq!((q.gamma, q.theta), (Some(0.012), Some(-0.35)));
        // Spätere Berechnungen zum Last ändern die Modellwerte nicht.
        s.apply(&computation(
            TickType::LastOption,
            Some(0.30),
            Some(-0.50),
            Some(2.0),
            Some(99.0),
        ));
        let q = s.quote(7, false);
        assert_eq!(
            (q.implied_vol, q.delta, q.underlying_price),
            (Some(0.30), Some(-0.28), Some(100.5))
        );
        // Kommt das Modell mit IV, gilt sie.
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.22),
            None,
            None,
            None,
        ));
        assert_eq!(s.quote(7, false).implied_vol, Some(0.22));
        // Eigene Berechnungen (53) und andere Ticks zählen nicht.
        let before = s.clone();
        assert!(!s.apply(&computation(
            TickType::CustOptionComputation,
            Some(0.9),
            Some(0.9),
            Some(9.0),
            Some(9.0)
        )));
        assert!(!s.apply(&TickTypes::Size(TickSize {
            tick_type: TickType::BidSize,
            size: 5.0,
        })));
        assert_eq!(s, before);
    }

    #[test]
    fn only_a_return_based_volatility_goes_out() {
        let mut s = OptionState::default();
        // Preisbasiert (1) oder unbekannt (2): keine IV, Delta und
        // Modellpreis gelten.
        for basis in [Some(1), Some(2)] {
            let mut t = OptionState::default();
            assert!(t.apply(&with_basis(
                computation(
                    TickType::ModelOption,
                    Some(4.5),
                    Some(0.3),
                    Some(2.0),
                    Some(100.0)
                ),
                basis
            )));
            let q = t.quote(1, false);
            assert_eq!(q.implied_vol, None, "Konvention {basis:?}");
            assert_eq!((q.delta, q.model_price), (Some(0.3), Some(2.0)));
            assert_eq!(q.status, QuoteStatus::Live);
        }
        // Renditebasiert gilt sie; eine preisbasierte danach nimmt sie
        // zurück, statt eine alte neben neuen Kennzahlen stehen zu lassen.
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.2),
            Some(0.3),
            Some(2.0),
            Some(100.0),
        ));
        assert_eq!(s.quote(1, false).implied_vol, Some(0.2));
        assert!(s.apply(&with_basis(
            computation(TickType::ModelOption, Some(4.5), Some(0.31), None, None),
            Some(1)
        )));
        let q = s.quote(1, false);
        assert_eq!((q.implied_vol, q.delta), (None, Some(0.31)));
        // Ohne IV in der Berechnung bleibt eine bekannte stehen.
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.22),
            None,
            None,
            None,
        ));
        assert!(!s.apply(&with_basis(
            computation(TickType::ModelOption, None, Some(0.31), None, None),
            Some(1)
        )));
        assert_eq!(s.quote(1, false).implied_vol, Some(0.22));
        // Je Quelle: Das Modell preisbasiert, Bid/Ask/Last renditebasiert.
        let mut m = OptionState::default();
        m.apply(&with_basis(
            computation(TickType::ModelOption, Some(4.5), Some(0.3), None, None),
            Some(1),
        ));
        m.apply(&computation(
            TickType::BidOption,
            Some(0.19),
            None,
            None,
            None,
        ));
        assert_eq!(m.quote(1, false).implied_vol, Some(0.19));
        // Ohne Angabe der Konvention gilt renditebasiert.
        let mut n = OptionState::default();
        n.apply(&with_basis(
            computation(TickType::ModelOption, Some(0.24), Some(0.3), None, None),
            None,
        ));
        assert_eq!(n.quote(1, false).implied_vol, Some(0.24));
    }

    #[test]
    fn unknown_values_never_erase_known_ones() {
        let mut s = OptionState::default();
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.2),
            Some(0.4),
            Some(3.1),
            Some(50.0),
        ));
        let known = s.quote(1, false);
        // „Nicht berechnet“ (None) und unmögliche Werte ändern nichts.
        assert!(!s.apply(&computation(TickType::ModelOption, None, None, None, None)));
        assert!(!s.apply(&computation(
            TickType::ModelOption,
            Some(f64::NAN),
            Some(-2.0),
            Some(-1.0),
            Some(0.0)
        )));
        assert!(!s.apply(&computation(
            TickType::ModelOption,
            Some(-1.0),
            Some(f64::INFINITY),
            Some(f64::NAN),
            Some(-1.0)
        )));
        assert_eq!(s.quote(1, false), known);
        // Preise: nicht endliche ändern nichts; Bid 0 ist ein Kurs (kein
        // Käufer).
        assert!(s.apply(&price(TickType::Bid, 0.05)));
        assert!(s.apply(&price(TickType::Ask, 0.10)));
        assert!(s.apply(&price(TickType::Last, 0.07)));
        assert!(!s.apply(&price(TickType::Last, f64::NAN)));
        assert!(!s.apply(&price(TickType::Bid, f64::INFINITY)));
        assert!(!s.apply(&price(TickType::Ask, f64::NEG_INFINITY)));
        assert!(!s.apply(&price(TickType::Ask, 0.10)), "gleich");
        assert!(s.apply(&price(TickType::Bid, 0.0)));
        assert!(s.apply(&TickTypes::PriceSize(TickPriceSize {
            price_tick_type: TickType::Last,
            price: 0.08,
            attributes: TickAttribute::default(),
            size_tick_type: TickType::LastSize,
            size: 2.0,
        })));
        let q = s.quote(1, false);
        assert_eq!((q.bid, q.ask, q.last), (Some(0.0), Some(0.10), Some(0.08)));
        // Andere Preise (Schluss) gehören nicht hierher.
        assert!(!s.apply(&price(TickType::Close, 3.0)));
    }

    #[test]
    fn a_withdrawn_bid_ask_or_last_is_cleared_so_no_old_mid_remains() {
        let mut s = OptionState::default();
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.2),
            Some(0.4),
            Some(2.05),
            Some(50.0),
        ));
        assert!(s.apply(&price(TickType::Bid, 2.00)));
        assert!(s.apply(&price(TickType::Ask, 2.20)));
        assert!(s.apply(&price(TickType::Last, 2.10)));
        // IB zieht das Geld zurück (-1): Ohne Bid gibt es keine Mitte aus
        // 2.00 und 2.20 mehr; der Preis fällt auf das Modell zurück.
        assert!(s.apply(&price(TickType::Bid, -1.0)));
        let q = s.quote(1, false);
        assert_eq!((q.bid, q.ask, q.last), (None, Some(2.20), Some(2.10)));
        assert_eq!(q.model_price, Some(2.05));
        assert!(!s.apply(&price(TickType::Bid, -1.0)), "schon weg");
        // Ebenso Brief und Last, auch als Preis mit Größe; 0 ist dort kein
        // Kurs.
        assert!(s.apply(&price(TickType::Ask, -1.0)));
        assert!(s.apply(&TickTypes::PriceSize(TickPriceSize {
            price_tick_type: TickType::Last,
            price: 0.0,
            attributes: TickAttribute::default(),
            size_tick_type: TickType::LastSize,
            size: 0.0,
        })));
        let q = s.quote(1, false);
        assert_eq!((q.bid, q.ask, q.last), (None, None, None));
        assert_eq!(q.status, QuoteStatus::Live, "Kennzahlen bleiben");
        assert_eq!(q.delta, Some(0.4));
        // Neue Kurse gelten wieder.
        assert!(s.apply(&price(TickType::Bid, 1.95)));
        assert!(s.apply(&price(TickType::Ask, 2.15)));
        assert_eq!(
            (s.quote(1, false).bid, s.quote(1, false).ask),
            (Some(1.95), Some(2.15))
        );
        // Bid 0 bleibt ein Kurs (kein Käufer), keine Rücknahme.
        assert!(s.apply(&price(TickType::Bid, 0.0)));
        assert_eq!(s.quote(1, false).bid, Some(0.0));
    }

    #[test]
    fn delayed_ticks_mark_the_quote() {
        let mut s = OptionState::default();
        assert!(s.apply(&computation(
            TickType::DelayedModelOption,
            Some(0.2),
            Some(0.4),
            Some(3.1),
            Some(50.0)
        )));
        let q = s.quote(1, false);
        assert!(q.delayed);
        assert_eq!(
            q.model_price,
            Some(3.1),
            "verzögertes Modell gilt als Modell"
        );
        // Verzögerte Bid/Ask/Last füllen dieselben Felder.
        s.apply(&price(TickType::DelayedBid, 3.0));
        s.apply(&price(TickType::DelayedAsk, 3.2));
        s.apply(&price(TickType::DelayedLast, 3.1));
        let q = s.quote(1, false);
        assert_eq!((q.bid, q.ask, q.last), (Some(3.0), Some(3.2), Some(3.1)));
        assert!(q.delayed);
        // Verzögerte Berechnung zum Bid zählt als Bid/Ask/Last.
        let mut b = OptionState::default();
        b.apply(&computation(
            TickType::DelayedBidOption,
            Some(0.3),
            None,
            None,
            None,
        ));
        assert_eq!(b.quote(1, false).implied_vol, Some(0.3));
        assert!(b.quote(1, false).delayed);
        // Der Marktdatentyp „verzögert“ und Hinweis 10167 markieren auch.
        let mut t = OptionState::default();
        assert!(t.apply(&TickTypes::MarketDataType(MarketDataType::DelayedFrozen)));
        assert!(t.quote(1, false).delayed);
        let mut u = OptionState::default();
        assert!(u.notice(10167));
        assert!(!u.notice(10167));
        assert!(u.quote(1, false).delayed);
        u.apply(&price(TickType::DelayedBid, 1.0));
        let q = u.quote(1, false);
        assert_eq!((q.bid, q.delayed), (Some(1.0), true), "Art gleich");
    }

    #[test]
    fn emptied_values_wait_again_and_let_a_missing_entitlement_show() {
        let mut s = OptionState::default();
        s.apply(&price(TickType::Bid, 2.0));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Live);
        // Laufend → verzögert angesagt: Werte leer, nicht mehr „live“.
        assert!(s.apply(&TickTypes::MarketDataType(MarketDataType::Delayed)));
        let q = s.quote(1, false);
        assert_eq!((q.bid, &q.status), (None, &QuoteStatus::Waiting));
        // Ein Hinweis auf fehlende Berechtigung zählt jetzt.
        assert!(s.notice(10089));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Failed("kein Abo"));
        // Der erste brauchbare Wert stuft wieder hoch.
        assert!(s.apply(&price(TickType::DelayedBid, 1.9)));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Live);
        // Ein verzögerter Tick nach laufenden Werten: leer, dann gleich
        // wieder „live“ mit dem neuen Wert; ein zurückgezogener bleibt leer.
        let mut t = OptionState::default();
        t.apply(&price(TickType::Ask, 2.2));
        assert!(t.apply(&price(TickType::DelayedAsk, -1.0)));
        assert_eq!(t.quote(1, false).status, QuoteStatus::Waiting);
        // Laufend, die einfrieren, bleiben „live“ (Werte stehen).
        let mut u = OptionState::default();
        u.apply(&price(TickType::Bid, 2.0));
        u.apply(&TickTypes::MarketDataType(MarketDataType::Frozen));
        assert_eq!(u.quote(1, false).status, QuoteStatus::Live);
        // Ein gescheiterter Stand bleibt gescheitert, bis Werte kommen.
        let mut f = OptionState::default();
        f.notice(10089);
        f.notice(10167);
        assert_eq!(f.quote(1, false).status, QuoteStatus::Failed("kein Abo"));
    }

    #[test]
    fn a_change_of_data_kind_never_mixes_two_times() {
        // Verzögert: Modell, Kennzahlen, Geld und Brief.
        let mut s = OptionState::default();
        s.apply(&computation(
            TickType::DelayedModelOption,
            Some(0.2),
            Some(0.4),
            Some(3.1),
            Some(50.0),
        ));
        s.apply(&price(TickType::DelayedBid, 3.0));
        s.apply(&price(TickType::DelayedAsk, 3.2));
        // Ein laufendes Geld: Der verzögerte Brief, Modellpreis, IV und Delta
        // gelten nicht mehr; keine Mitte aus zwei Zeiten.
        assert!(s.apply(&price(TickType::Bid, 3.05)));
        let q = s.quote(1, false);
        assert!(!q.delayed);
        assert_eq!((q.bid, q.ask), (Some(3.05), None));
        assert_eq!(
            (q.model_price, q.implied_vol, q.delta, q.underlying_price),
            (None, None, None, None)
        );
        assert_eq!(q.status, QuoteStatus::Live);
        // Laufendes Modell und Brief kommen dazu.
        s.apply(&computation(
            TickType::ModelOption,
            Some(0.21),
            Some(0.41),
            Some(3.12),
            Some(50.5),
        ));
        s.apply(&price(TickType::Ask, 3.25));
        // Eingefroren (etwa nach Handelsschluss): Die letzten laufenden Werte
        // bleiben, gelten aber nicht als laufend; eingefrorene Ticks kommen
        // mit laufenden Tick-Arten.
        assert!(s.apply(&TickTypes::MarketDataType(MarketDataType::Frozen)));
        let q = s.quote(1, false);
        assert!(q.delayed);
        assert_eq!(
            (q.bid, q.ask, q.model_price),
            (Some(3.05), Some(3.25), Some(3.12))
        );
        assert!(s.apply(&price(TickType::Bid, 3.1)));
        let q = s.quote(1, false);
        assert!(q.delayed, "eingefroren bleibt eingefroren");
        assert_eq!((q.bid, q.ask), (Some(3.1), Some(3.25)));
        // Wieder laufend: Eingefrorenes gilt nicht neben neuen Werten.
        assert!(s.apply(&TickTypes::MarketDataType(MarketDataType::Realtime)));
        let q = s.quote(1, false);
        assert!(!q.delayed);
        assert_eq!((q.bid, q.ask, q.delta), (None, None, None));
        // Eingefroren, dann verzögert: auch neu.
        s.apply(&price(TickType::Bid, 3.0));
        s.apply(&TickTypes::MarketDataType(MarketDataType::Frozen));
        assert!(s.apply(&computation(
            TickType::DelayedBidOption,
            Some(0.3),
            None,
            None,
            None
        )));
        let q = s.quote(1, false);
        assert!(q.delayed);
        assert_eq!((q.bid, q.implied_vol), (None, Some(0.3)));
    }

    #[test]
    fn missing_entitlement_shows_until_values_come() {
        let mut s = OptionState::default();
        assert!(s.notice(10089));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Failed("kein Abo"));
        assert!(!s.notice(10090), "schon so");
        assert!(!s.notice(2104), "andere Kennungen ändern nichts");
        // Kommen doch Werte, gelten sie; danach ändert der Hinweis nichts.
        assert!(s.apply(&price(TickType::Bid, 1.0)));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Live);
        assert!(!s.notice(10091));
        assert_eq!(s.quote(1, false).status, QuoteStatus::Live);
    }

    #[test]
    fn a_new_list_keeps_subscriptions_and_caps_them() {
        let mut b: Board<u32> = Board::new();
        b.set_list(&[listed(1, "SMART"), listed(2, "SMART"), listed(3, "CBOE")]);
        for i in 0..3 {
            b.subscribed(i, i as u32 + 10);
        }
        b.entries[0].state.apply(&price(TickType::Bid, 1.5));
        // Neue Reihenfolge, doppelte conId, andere Börse für 3: Option 1
        // behält Abo und Wert, 3 beginnt neu, 2 fällt weg.
        b.set_list(&[
            listed(3, "SMART"),
            listed(1, "SMART"),
            listed(1, "CBOE"),
            listed(4, "SMART"),
        ]);
        let ids: Vec<i64> = b.entries.iter().map(|e| e.listed.con_id).collect();
        assert_eq!(ids, [3, 1, 4]);
        assert_eq!(b.entries[1].sub, Some(10));
        assert_eq!(b.entries[1].state.quote(1, false).bid, Some(1.5));
        assert_eq!(b.entries[0].sub, None, "andere Börse: neues Abo");
        let now = Instant::now();
        assert_eq!(b.next_due(now), Some(0));
        // Über der Grenze: kein Abo, Zeile mit „zu viele“.
        let many: Vec<OptionListed> = (1..=MAX_OPTION_QUOTES as i64 + 2)
            .map(|id| listed(id, "SMART"))
            .collect();
        b.set_list(&many);
        assert_eq!(b.counts(), (MAX_OPTION_QUOTES + 2, 2));
        let rows = b.rows(false);
        assert_eq!(rows.len(), MAX_OPTION_QUOTES + 2);
        assert_eq!(
            rows[MAX_OPTION_QUOTES].status,
            QuoteStatus::Failed(TOO_MANY)
        );
        assert!(rows[MAX_OPTION_QUOTES].stale);
        for i in 0..MAX_OPTION_QUOTES {
            b.subscribed(i, 0);
        }
        assert_eq!(b.next_due(now), None, "über der Grenze nie");
        // Wird die Liste kürzer, rückt eine Option nach und wartet auf ihr Abo.
        b.set_list(&many[1..]);
        assert_eq!(b.counts(), (MAX_OPTION_QUOTES + 1, 1));
        assert_eq!(b.entries[MAX_OPTION_QUOTES - 1].listed.con_id, 41);
        assert_eq!(
            b.entries[MAX_OPTION_QUOTES - 1]
                .state
                .quote(41, false)
                .status,
            QuoteStatus::Waiting
        );
        assert_eq!(b.next_due(now), Some(MAX_OPTION_QUOTES - 1));
        // Leere Liste: keine Verbindung nötig.
        b.set_list(&[]);
        assert!(!b.wants_connection());
        assert!(b.rows(false).is_empty());
    }

    #[test]
    fn losing_the_connection_keeps_values_stale_and_1101_renews() {
        let now = Instant::now();
        let mut b: Board<()> = Board::new();
        b.set_list(&[listed(1, "SMART"), listed(2, "CME")]);
        assert!(b.wants_connection());
        assert_eq!(b.next_due(now), Some(0));
        let l = b.begin(0);
        assert_eq!(l, listed(1, "SMART"));
        b.subscribed(0, ());
        b.entries[0].state.apply(&computation(
            TickType::ModelOption,
            Some(0.2),
            Some(-0.3),
            Some(2.0),
            Some(100.0),
        ));
        assert_eq!(b.next_due(now), Some(1));
        b.subscribed(1, ());
        assert_eq!(b.next_due(now), None);
        assert!(b.rows(false).iter().all(|r| !r.stale));
        // Kursfarm gestört oder 1100: alle Zeilen veraltet, Werte bleiben.
        assert!(b.rows(true).iter().all(|r| r.stale));
        // 1101: Abos neu; bis dahin veraltet. Reihum hinter der zuletzt
        // begonnenen (0).
        b.renew_all();
        assert!(b.rows(false).iter().all(|r| r.stale));
        assert_eq!(b.next_due(now), Some(1));
        b.begin(1);
        b.subscribed(1, ());
        assert_eq!(b.next_due(now), Some(0));
        b.begin(0);
        assert_eq!(b.rows(false)[0].delta, None, "neues Abo ohne alte Werte");
        assert!(b.rows(false)[0].stale, "bis zum neuen Abo");
        b.subscribed(0, ());
        assert!(b.rows(false).iter().all(|r| !r.stale));
        assert_eq!(b.next_due(now), None);
        // Verbindung weg: Abos enden, Werte bleiben, veraltet.
        b.entries[0].state.apply(&price(TickType::Bid, 2.0));
        assert!(b.disconnected());
        assert!(!b.disconnected(), "schon ohne Abo");
        let rows = b.rows(false);
        assert!(rows.iter().all(|r| r.stale));
        assert_eq!(rows[0].bid, Some(2.0));
        assert_eq!(rows[0].status, QuoteStatus::Live);
        // Wiederkehr: jede Option will ein neues Abo, reihum ab der nächsten.
        assert_eq!(b.next_due(now), Some(1));
        b.renew_all();
        assert!(
            b.entries.iter().all(|e| !e.renew),
            "ohne Abo nichts zu erneuern"
        );
    }

    #[test]
    fn an_outage_and_its_end_in_one_drain_still_marks_the_rows_stale() {
        let now = Instant::now();
        let mut b: Board<()> = Board::new();
        b.set_list(&[listed(1, "SMART"), listed(2, "CME")]);
        for i in 0..2 {
            b.begin(i);
            b.subscribed(i, ());
            b.entries[i].state.apply(&price(TickType::Bid, 2.0));
        }
        let mut feed = Feed::default();
        assert!(b.rows(feed.stale()).iter().all(|r| !r.stale));
        // 1100 und 1101 in derselben Leerung: Die Verbindung ist danach wie
        // vorher nicht veraltet, die Werte von vor dem Verlust aber schon.
        let notices = [
            Notice::new(1100, "Connectivity between IB and TWS has been lost."),
            Notice::new(
                1101,
                "Connectivity between IB and TWS has been restored - data lost.",
            ),
        ];
        assert!(take_notices(&mut feed, &mut b, &notices));
        assert!(!feed.stale());
        let rows = b.rows(feed.stale());
        assert!(rows.iter().all(|r| r.stale));
        assert_eq!(rows[0].bid, Some(2.0), "Werte bleiben sichtbar");
        assert_eq!(b.next_due(now), Some(0));
        // Ohne Meldung von Bedeutung: nichts hinaus.
        assert!(!take_notices(&mut feed, &mut b, &[]));
        assert!(!take_notices(
            &mut feed,
            &mut b,
            &[Notice::new(2106, "HMDS data farm connection is OK:ushmds")]
        ));
    }

    #[test]
    fn failures_show_a_short_reason_and_wait_for_the_retry() {
        let now = Instant::now();
        let mut b: Board<()> = Board::new();
        b.set_list(&[listed(1, "SMART"), listed(2, "SMART")]);
        b.subscribed(0, ());
        b.entries[0].state.apply(&price(TickType::Ask, 1.0));
        let denied = IbError::Tws {
            code: 354,
            message: "Requested market data is not subscribed".into(),
            class: crate::classify::classify(354, ""),
        };
        b.entries[0].fail(now, Fault::of(denied.class()), &denied);
        let unknown = IbError::Tws {
            code: 200,
            message: String::new(),
            class: crate::classify::classify(200, ""),
        };
        b.entries[1].fail(now, Fault::of(unknown.class()), &unknown);
        let rows = b.rows(false);
        assert_eq!(rows[0].status, QuoteStatus::Failed("kein Abo"));
        assert_eq!(rows[1].status, QuoteStatus::Failed("unbekannt"));
        assert!(rows.iter().all(|r| r.stale));
        assert_eq!(rows[0].ask, Some(1.0), "letzter Wert bleibt sichtbar");
        assert_eq!(b.next_due(now), None);
        assert_eq!(b.next_due(now + RETRY), Some(0));
        // Fürs Log nur die Kennung, ohne Text und ohne conId.
        assert_eq!(brief(&denied), "TWS 354");
        assert!(!brief(&IbError::InvalidConId(4_242)).contains("4242"));
    }

    #[test]
    fn options_that_keep_failing_do_not_hold_up_the_rest() {
        // 40 Optionen, die ersten 30 scheitern immer wieder (kein Abo); ein
        // Versuch je Takt, nach RETRY wieder fällig.
        let t0 = Instant::now();
        let mut b: Board<()> = Board::new();
        let list: Vec<OptionListed> = (1..=MAX_OPTION_QUOTES as i64)
            .map(|id| listed(id, "SMART"))
            .collect();
        b.set_list(&list);
        let denied = IbError::Tws {
            code: 354,
            message: String::new(),
            class: crate::classify::classify(354, ""),
        };
        let mut order = Vec::new();
        for turn in 0..80u32 {
            let now = t0 + crate::throttle::BACKGROUND_GAP * turn;
            let Some(i) = b.next_due(now) else {
                continue;
            };
            b.begin(i);
            order.push(i);
            if i < 30 {
                b.entries[i].fail(now, Fault::of(denied.class()), &denied);
            } else {
                b.subscribed(i, ());
            }
        }
        let all: Vec<usize> = (0..MAX_OPTION_QUOTES).collect();
        // Nie versuchte zuerst: Jede Option kommt einmal dran, obwohl die
        // ersten nach 60 s (24 Takte) schon wieder fällig wären.
        assert_eq!(order[..MAX_OPTION_QUOTES], all[..]);
        assert!(b.entries[30..].iter().all(|e| e.sub.is_some()));
        // Dann reihum: Die zweite Runde geht 0 bis 29 durch, auch wenn 0
        // schon in Takt 64 wieder fällig ist; danach wieder 0.
        assert_eq!(order[40..70], all[..30]);
        assert_eq!(order[70], 0);
        // Nach dem Ende der Liste von vorn.
        assert_eq!(rotate(3, 3, |i| i == 0), Some(0));
    }

    #[test]
    fn the_state_goes_out_on_change_only_and_at_most_every_500_ms() {
        let t0 = Instant::now();
        let mut p = Pacer::default();
        let mut s = OptionState::default();
        let rows = |s: &OptionState| vec![s.quote(1, false)];
        assert!(p.take(rows(&s), t0).is_some(), "erster Stand");
        s.apply(&price(TickType::Bid, 1.0));
        assert!(!p.ready(t0 + Duration::from_millis(499)));
        assert!(p.take(rows(&s), t0 + Duration::from_millis(499)).is_none());
        assert!(p.take(rows(&s), t0 + EMIT_EVERY).is_some());
        // Unverändert: nichts, auch nach der Frist.
        assert!(p.take(rows(&s), t0 + EMIT_EVERY * 3).is_none());
        s.apply(&price(TickType::Bid, 1.1));
        assert!(p.take(rows(&s), t0 + EMIT_EVERY * 3).is_some());
    }

    #[test]
    fn positions_become_listed_options_with_a_known_exchange() {
        let put = Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id: 11,
            kind: HoldingKind::Option,
            symbol: "XYZ".into(),
            quantity: -1.0,
            avg_cost: 100.0,
            multiplier: 100.0,
            option: Some(OptionTerms {
                right: Right::Put,
                strike: 50.0,
                expiry: date(2026, 12, 18),
            }),
            underlying: Some(5),
            exchange: Some(" SMART ".into()),
        };
        assert_eq!(OptionListed::of(&put), Some(listed(11, "SMART")));
        let fop = Holding {
            kind: HoldingKind::FutureOption,
            exchange: Some("CME".into()),
            ..put.clone()
        };
        assert_eq!(
            OptionListed::of(&fop).map(|l| (l.kind, l.exchange)),
            Some((HoldingKind::FutureOption, "CME".into()))
        );
        for missing in [
            Holding {
                exchange: None,
                ..put.clone()
            },
            Holding {
                exchange: Some(String::new()),
                ..put.clone()
            },
            Holding {
                kind: HoldingKind::Stock,
                option: None,
                ..put.clone()
            },
            Holding {
                option: None,
                ..put.clone()
            },
            Holding {
                con_id: 0,
                ..put.clone()
            },
        ] {
            assert_eq!(OptionListed::of(&missing), None);
        }
    }
}
