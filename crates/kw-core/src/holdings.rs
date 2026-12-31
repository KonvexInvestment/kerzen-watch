//! Offene Positionen aus IB im Chart (Funktion „Optionen im Chart“).
//!
//! - [`Holding`] ist eine Position ohne Konto: Der IB-Adapter verwirft die
//!   Kontonummer beim Empfang; sie kommt nie bis hierher.
//! - [`aggregate`] fasst dieselbe conId aus mehreren Konten zusammen.
//! - [`position_lines`] wählt die Positionen eines Charts und macht daraus
//!   Linien ([`PriceLine`]); [`position_lines_with`] hängt an Optionen
//!   laufende Kennzahlen an ([`crate::option_view`]):
//!   - Optionen, deren Basiswert die conId des Charts hat (aus den
//!     Kontraktdetails der Option, [`Holding::underlying`]): eine Linie am
//!     Strike, bei verkauften Optionen dazu gestrichelt der Breakeven.
//!   - VIX-Optionen zusätzlich im Chart des VX-Futures mit demselben
//!     letzten Handelstag: Ihr Preis richtet sich nach diesem Future.
//!   - Aktien, Indizes und Futures mit der conId des Charts: eine Linie am
//!     Einstand.
//! - [`depot_targets`] macht aus den Positionen die Zeilen der Gruppe
//!   „Depot“ der Watchlist. Sie zeigen wie alle Zeilen die Tagesänderung;
//!   den Abstand zum verkauften Strike dort nahm Bennett nach dem Live-Test
//!   wieder heraus.
//!
//! Texte, etwa `-2 P 540 · 19.12. · 17 T · -4.2%`: Stückzahl mit
//! Vorzeichen, Put oder Call, Strike, Verfall, Kalendertage bis dahin und
//! der Abstand des Strikes vom letzten Kurs. Mit Kennzahlen der TWS folgen
//! Delta, Abstand in Standardabweichungen und Gewinn oder Verlust:
//! `-2 P 540 · 19.12. · 17 T · -4.2% · Δ -0.23 · 1.3σ · GuV +412`.

use std::collections::{HashMap, hash_map::Entry};

use jiff::civil::Date;

use crate::decimal::format_fixed;
use crate::instrument::{Instrument, InstrumentKind};
use crate::option_view::{OptionGreeks, figure_parts};
use crate::price_format::PriceFormat;
use crate::price_lines::{LineKind, PriceLine};

/// Put oder Call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    Put,
    Call,
}

/// Art des Kontrakts einer Position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldingKind {
    Stock,
    Future,
    Index,
    /// Option auf Aktie, ETF oder Index.
    Option,
    /// Option auf einen Future.
    FutureOption,
    /// Alles andere (Anleihen, Devisen …); wird nicht gezeichnet.
    Other,
}

/// Bedingungen einer Option.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OptionTerms {
    pub right: Right,
    pub strike: f64,
    /// Verfall (letzter Handelstag laut IB).
    pub expiry: Date,
}

/// Eine offene Position, ohne Konto.
#[derive(Debug, Clone, PartialEq)]
pub struct Holding {
    pub con_id: i64,
    pub kind: HoldingKind,
    /// Symbol wie bei IB; bei Optionen das des Basiswerts (`SPX`, `ES`).
    pub symbol: String,
    /// Währung wie bei IB (`USD`, `EUR`).
    pub currency: String,
    /// Stückzahl, negativ = verkauft.
    pub quantity: f64,
    /// Einstand je Stück, wie IB ihn meldet: bei Optionen und Futures mal
    /// Multiplikator.
    pub avg_cost: f64,
    /// Multiplikator; 1 bei Aktien. 0 = unbekannt (Derivat ohne Angabe):
    /// Dann gibt es keinen Einstand je Einheit ([`Holding::unit_cost`]).
    pub multiplier: f64,
    pub option: Option<OptionTerms>,
    /// conId des Basiswerts, bei Optionen aus ihren Kontraktdetails;
    /// `None`, solange sie fehlen.
    pub underlying: Option<i64>,
    /// Börse für Kursabos der Option, aus den Kontraktdetails; `None` bei
    /// Nicht-Optionen oder solange unbekannt.
    pub exchange: Option<String>,
    /// Handelsklasse wie bei IB (`SPX`, `SPXW`, `ES`, `E1A`); Optionen
    /// derselben Klasse und desselben Verfalls rechnen gleich ab. `None`,
    /// solange unbekannt.
    pub trading_class: Option<String>,
}

impl Holding {
    /// Option (auf Aktie, Index oder Future), deren Recht oder Verfall IB
    /// nicht lesbar geliefert hat: Art [`HoldingKind::Option`] bzw.
    /// [`HoldingKind::FutureOption`] ohne [`Holding::option`]. Sie wird nie
    /// gezeichnet, nie als Depot-Zeile oder Markierung gelistet und nie
    /// bewertet, hält aber das Profil eines Charts zurück, zu dem sie gehören
    /// könnte ([`may_belong_to`]).
    pub fn unreadable(&self) -> bool {
        matches!(self.kind, HoldingKind::Option | HoldingKind::FutureOption)
            && self.option.is_none()
    }

    /// Position in anderer Währung als US-Dollar. Ein Symbol allein meint
    /// überall den US-Kontrakt: `SAP` ist die Aktie in New York, nicht die in
    /// Frankfurt. Solche Positionen gelten nur über ihre conId.
    pub fn is_foreign(&self) -> bool {
        !self.currency.is_empty() && !self.currency.eq_ignore_ascii_case("USD")
    }

    /// Option, deren Basiswert noch nicht bekannt ist (lesbare Bedingungen,
    /// Kontraktdetails fehlen noch).
    pub fn needs_underlying(&self) -> bool {
        self.option.is_some() && self.underlying.is_none()
    }

    /// Der Multiplikator ist bekannt (positiv und endlich).
    pub fn knows_multiplier(&self) -> bool {
        self.multiplier.is_finite() && self.multiplier > 0.0
    }

    /// Preis je Einheit des Basiswerts: Einstand durch Multiplikator;
    /// `None` ohne bekannten Multiplikator, statt einen Preis zu erfinden
    /// (Codex Optionen R1).
    pub fn unit_cost(&self) -> Option<f64> {
        if !self.knows_multiplier() {
            return None;
        }
        let unit = self.avg_cost / self.multiplier;
        unit.is_finite().then_some(unit)
    }
}

/// Fasst Positionen derselben conId (aus mehreren Konten) zusammen: Die
/// Stückzahlen addieren sich mit Vorzeichen, ebenso die Kosten (Stückzahl
/// mal Einstand); der Einstand ist ihr Verhältnis. Gegenläufige Konten
/// verrechnen sich so wie in einem Konto: Zwei verkaufte Puts zu 3 und ein
/// gekaufter zu 1 sind einer zu 5 (Codex Optionen R1).
/// Positionen mit Stückzahl 0 (geschlossen) und der Art
/// [`HoldingKind::Other`] fallen weg. Reihenfolge: Symbol, Verfall,
/// Strike, conId.
pub fn aggregate(raw: impl IntoIterator<Item = Holding>) -> Vec<Holding> {
    // Je conId: Position und Summe der Kosten mit Vorzeichen.
    let raw = raw.into_iter();
    let mut by_id = HashMap::<i64, usize>::with_capacity(raw.size_hint().0);
    let mut sums: Vec<(Holding, f64)> = Vec::new();
    for h in raw {
        if h.kind == HoldingKind::Other || !h.quantity.is_finite() {
            continue;
        }
        let cost = h.quantity * h.avg_cost;
        match by_id.entry(h.con_id) {
            Entry::Occupied(entry) => {
                let (o, total) = &mut sums[*entry.get()];
                *total += cost;
                o.quantity += h.quantity;
                if o.underlying.is_none() {
                    o.underlying = h.underlying;
                }
                if o.exchange.is_none() {
                    o.exchange = h.exchange;
                }
                if o.currency.is_empty() {
                    o.currency = h.currency;
                }
                if o.trading_class.is_none() {
                    o.trading_class = h.trading_class;
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(sums.len());
                sums.push((h, cost));
            }
        }
    }
    let mut out: Vec<Holding> = sums
        .into_iter()
        .filter(|(h, _)| h.quantity != 0.0)
        .map(|(mut h, total)| {
            h.avg_cost = total / h.quantity;
            h
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |h: &Holding| {
            (
                h.option.map(|o| o.expiry),
                h.option.map_or(0.0, |o| o.strike),
            )
        };
        a.symbol
            .cmp(&b.symbol)
            .then(key(a).0.cmp(&key(b).0))
            .then(key(a).1.total_cmp(&key(b).1))
            .then(a.con_id.cmp(&b.con_id))
    });
    out
}

/// Gehört die Position in den Chart von `chart`? Optionen über ihren
/// Basiswert (VIX-Optionen auch im VX-Future), Aktien, Indizes und Futures
/// über die eigene conId. Unlesbare Optionen ([`Holding::unreadable`])
/// und [`HoldingKind::Other`] nie.
pub fn belongs_to(h: &Holding, chart: &Instrument) -> bool {
    match h.option {
        Some(o) => h.underlying == Some(chart.con_id) || vix_on_vx(h, o, chart),
        None => {
            matches!(
                h.kind,
                HoldingKind::Stock | HoldingKind::Future | HoldingKind::Index
            ) && h.con_id == chart.con_id
        }
    }
}

/// Könnte die offene Option `h` in den Chart von `chart` gehören? Offen
/// heißt: Ihre Kontraktdetails fehlen noch ([`Holding::needs_underlying`];
/// beim Start kommen sie eine nach der anderen, bis dahin fehlt ein Bein in
/// [`belongs_to`]), oder IB lieferte Recht oder Verfall nicht lesbar
/// ([`Holding::unreadable`]; sie wird nie ein Bein). Vorsichtige Regel: Sie
/// könnte gehören, solange nichts dagegen spricht.
/// - Gehört sie schon dazu ([`belongs_to`]), ist sie nicht offen.
/// - Ist ihr Basiswert bekannt (nur bei unlesbaren möglich), entscheidet
///   er; eine VIX-Option könnte zudem in jeden VX-Future gehören, denn ihr
///   Verfall ist unbekannt.
/// - VIX-Optionen ohne Details könnten in jeden VX-Future gehören: Bis die
///   Details den echten Verfall (Mittwoch) liefern, trägt die Position den
///   letzten Handelstag (Dienstag).
/// - Sonst spricht nur dagegen: Die Art passt nicht (Optionen auf Futures
///   haben einen Future als Basiswert, Optionen auf Aktien und Indizes nie;
///   die Aktie `ES` ist nicht der Future `ES`), oder beide Symbole sind
///   bekannt und verschieden (Groß- und Kleinschreibung egal; bei Optionen
///   ist das Symbol das des Basiswerts). Ein leeres Symbol auf einer Seite
///   schließt nichts aus.
pub fn may_belong_to(h: &Holding, chart: &Instrument) -> bool {
    let unreadable = h.unreadable();
    if !(unreadable || h.needs_underlying()) || belongs_to(h, chart) {
        return false;
    }
    if let Some(u) = h.underlying {
        return u == chart.con_id || vix_candidate(h, chart);
    }
    if vix_candidate(h, chart) {
        return true;
    }
    let kind_fits = match h.kind {
        HoldingKind::FutureOption => chart.kind == InstrumentKind::Future,
        HoldingKind::Option => chart.kind != InstrumentKind::Future,
        _ => false,
    };
    let (a, b) = (h.symbol.trim(), chart.symbol.trim());
    kind_fits && (a.is_empty() || b.is_empty() || a.eq_ignore_ascii_case(b))
}

/// Eine VIX-Option und der Chart eines VX-Futures.
fn vix_candidate(h: &Holding, chart: &Instrument) -> bool {
    h.kind == HoldingKind::Option
        && h.symbol.eq_ignore_ascii_case("VIX")
        && chart.kind == InstrumentKind::Future
        && chart.trading_class == "VX"
}

/// VIX-Optionen richten sich nach dem VX-Future, der am selben Tag
/// ausläuft; ihr Basiswert bei IB ist aber der Index. Erst mit den
/// Kontraktdetails (Basiswert bekannt): Vorher trägt die Position den
/// letzten Handelstag statt des echten Verfalls ([`may_belong_to`]).
fn vix_on_vx(h: &Holding, o: OptionTerms, chart: &Instrument) -> bool {
    vix_candidate(h, chart) && h.underlying.is_some() && chart.last_trade_date == Some(o.expiry)
}

/// Gibt es im Chart eine gekaufte Option derselben Art und desselben
/// Verfalls wie `o`, oder eine gekaufte offene, die dazugehören könnte
/// ([`may_belong_to`])? Dann bleibt der Breakeven weg, bis klar ist, ob das
/// verkaufte Bein Teil eines Spreads ist. Bei offenen zählt der Verfall
/// nicht (vor den Details der letzte Handelstag, der sich noch ändern kann),
/// bei unlesbaren auch die Art nicht (beides unbekannt).
fn has_long_leg(o: OptionTerms, holdings: &[Holding], chart: &Instrument) -> bool {
    holdings.iter().any(|g| {
        g.quantity > 0.0
            && match g.option {
                Some(t) if belongs_to(g, chart) => t.right == o.right && t.expiry == o.expiry,
                Some(t) => t.right == o.right && may_belong_to(g, chart),
                None => may_belong_to(g, chart),
            }
    })
}

/// Symbole mit Positionen, für die Markierung in der Watchlist und als
/// Symbol eines Charts: bei Optionen das des Basiswerts, bei VIX-Optionen
/// auch `VX` (ihre Linien stehen im VX-Future mit demselben Verfall,
/// [`belongs_to`]). Den VX-Future meldet IB mit dem Symbol `VIX`; sein
/// Chart heißt `VX` (Codex Optionen R1). Unlesbare Optionen
/// ([`Holding::unreadable`]) nicht, Positionen in anderer Währung auch
/// nicht ([`Holding::is_foreign`]): Das Symbol meint den US-Kontrakt.
pub fn held_symbols(holdings: &[Holding]) -> Vec<String> {
    let mut out: Vec<String> = holdings
        .iter()
        .filter(|h| h.kind != HoldingKind::Other && !h.unreadable() && !h.is_foreign())
        .flat_map(|h| {
            let symbol = h.symbol.to_ascii_uppercase();
            let vix = symbol == "VIX";
            let (main, vx) = match h.kind {
                HoldingKind::Future if vix => ("VX".to_owned(), None),
                HoldingKind::Option if vix => (symbol, Some("VX".to_owned())),
                _ => (symbol, None),
            };
            std::iter::once(main).chain(vx)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Was eine Zeile der Gruppe „Depot“ öffnet.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DepotKey {
    /// Ein Symbol wie in der Watchlist (Aktien, Indizes, Optionen darauf),
    /// in Großbuchstaben.
    Symbol(String),
    /// Genau dieser Kontrakt (Futures und der Future unter einer Option
    /// auf Futures): Solche Optionen laufen oft auf einen anderen Monat als
    /// den, den die App zu einem Symbol wählt.
    Contract(i64),
}

/// Eine Zeile der Gruppe „Depot“.
#[derive(Debug, Clone, PartialEq)]
pub struct DepotTarget {
    pub key: DepotKey,
    /// Symbol in Großbuchstaben; der VX-Future heißt `VX`, wie sein Chart.
    pub label: String,
    /// conId des Basiswerts, soweit bekannt: bei Aktien und Indizes die
    /// eigene, bei Optionen die des Basiswerts. Damit öffnet die App den
    /// genauen Kontrakt, wenn das Symbol allein etwas anderes träfe (eine
    /// Aktie `ES` statt des Futures; Codex Paket 2 R1).
    pub con_id: Option<i64>,
    /// Währung, wenn es nicht US-Dollar ist: `SAP` in Euro und `SAP` in
    /// New York wären sonst nicht zu unterscheiden.
    pub currency: Option<String>,
}

/// Ziel und Beschriftung einer Position; `None` für Positionen ohne Zeile
/// (auch unlesbare Optionen, [`Holding::unreadable`]).
fn depot_key(h: &Holding) -> Option<(DepotKey, String, Option<i64>)> {
    if h.unreadable() {
        return None;
    }
    let symbol = h.symbol.to_ascii_uppercase();
    let chart_name = |s: String| if s == "VIX" { "VX".to_owned() } else { s };
    match h.kind {
        HoldingKind::Stock | HoldingKind::Index | HoldingKind::Option if h.is_foreign() => {
            let id = match h.kind {
                HoldingKind::Option => h.underlying,
                _ => Some(h.con_id),
            };
            // Ohne conId gäbe es keinen Kontrakt zu öffnen.
            id.filter(|id| *id > 0)
                .map(|id| (DepotKey::Contract(id), symbol, Some(id)))
        }
        HoldingKind::Stock | HoldingKind::Index => {
            Some((DepotKey::Symbol(symbol.clone()), symbol, Some(h.con_id)))
        }
        HoldingKind::Option => Some((DepotKey::Symbol(symbol.clone()), symbol, h.underlying)),
        HoldingKind::Future => Some((
            DepotKey::Contract(h.con_id),
            chart_name(symbol),
            Some(h.con_id),
        )),
        HoldingKind::FutureOption => h
            .underlying
            .map(|u| (DepotKey::Contract(u), chart_name(symbol), Some(u))),
        HoldingKind::Other => None,
    }
}

/// Zeilen der Gruppe „Depot“: je Ziel eine, sortiert nach Beschriftung,
/// dann Schlüssel.
/// - Aktien, Indizes und Optionen darauf: [`DepotKey::Symbol`].
/// - Futures: [`DepotKey::Contract`] mit ihrer conId.
/// - Optionen auf Futures: [`DepotKey::Contract`] mit der conId des
///   Futures darunter; solange die fehlt, keine Zeile.
/// - Alles in anderer Währung ([`Holding::is_foreign`]) ebenso über die
///   conId, auch Aktien und Optionen darauf.
/// - [`HoldingKind::Other`], unlesbare Optionen ([`Holding::unreadable`])
///   und geschlossene Positionen: keine Zeile.
pub fn depot_targets(holdings: &[Holding]) -> Vec<DepotTarget> {
    let merge = |first: &mut DepotTarget, next: &DepotTarget| {
        if first.key != next.key {
            return false;
        }
        first.con_id = first.con_id.or(next.con_id);
        true
    };
    let mut out = Vec::new();
    for h in holdings {
        if h.quantity == 0.0 || !h.quantity.is_finite() {
            continue;
        }
        let Some((key, label, con_id)) = depot_key(h) else {
            continue;
        };
        let row = DepotTarget {
            key,
            label,
            con_id: con_id.filter(|c| *c > 0),
            currency: h.is_foreign().then(|| h.currency.to_ascii_uppercase()),
        };
        // Nach `aggregate` stehen Optionen desselben Symbols oft direkt
        // nebeneinander. Dann reicht schon hier eine einzige Zeile.
        if !out.last_mut().is_some_and(|first| merge(first, &row)) {
            out.push(row);
        }
    }
    // Stabil nach Schlüssel gruppieren: Die erste Beschriftung und die
    // erste positive conId zählen, auch wenn sie von anderen Positionen stammen.
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out.dedup_by(|next, first| merge(first, next));
    out.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.key.cmp(&b.key)));
    out
}

/// Fehlt in [`depot_targets`] noch eine Zeile, weil der Basiswert einer Option
/// erst nachgeschlagen wird? Dann ist die Gruppe „Depot“ noch nicht vollständig.
pub fn depot_incomplete(holdings: &[Holding]) -> bool {
    holdings.iter().any(|h| {
        h.quantity != 0.0
            && h.quantity.is_finite()
            && h.needs_underlying()
            && depot_key(h).is_none()
    })
}

/// Stückzahl mit Vorzeichen, ganze Zahlen ohne Stellen: `-2`, `+100`,
/// `+0.5`.
fn quantity_text(q: f64) -> String {
    if q.fract() == 0.0 && q.abs() < 1e15 {
        format!("{:+}", q as i64)
    } else {
        format!("{q:+}")
    }
}

/// Strike ohne überflüssige Stellen: `540`, `17.5`, `5402.25`.
pub fn strike_text(strike: f64) -> String {
    let text = format!("{strike}");
    if text.contains('e') {
        format_fixed(strike, 4)
    } else {
        text
    }
}

/// Verfall `19.12.`, in einem anderen Jahr als `today` mit Jahr: `16.01.27`.
pub(crate) fn expiry_text(expiry: Date, today: Date) -> String {
    if expiry.year() == today.year() {
        format!("{:02}.{:02}.", expiry.day(), expiry.month())
    } else {
        format!(
            "{:02}.{:02}.{:02}",
            expiry.day(),
            expiry.month(),
            expiry.year().rem_euclid(100)
        )
    }
}

/// Abstand in Prozent vom letzten Kurs, mit Vorzeichen: `-4.2%`.
fn distance_text(price: f64, last: Option<f64>) -> Option<String> {
    let last = last.filter(|l| l.is_finite() && *l > 0.0)?;
    let p = (price - last) / last * 100.0;
    p.is_finite().then(|| match format!("{p:+.1}%").as_str() {
        "+0.0%" | "-0.0%" => "0.0%".to_owned(),
        t => t.to_owned(),
    })
}

/// Linien der Positionen im Chart von `chart`. `last` ist der letzte
/// Kurs (für den Abstand), `today` das Datum in Börsenzeit (für die Tage
/// bis zum Verfall), `format` die Schreibweise der Preise im Chart.
/// Strikes stehen bei Anleihe-Futures in Zweiunddreißigsteln wie die Achse
/// (`111'16`), sonst ohne überflüssige Stellen ([`strike_text`]).
/// Ohne Kennzahlen; mit ihnen [`position_lines_with`].
pub fn position_lines(
    chart: &Instrument,
    holdings: &[Holding],
    last: Option<f64>,
    today: Date,
    format: PriceFormat,
) -> Vec<PriceLine> {
    position_lines_with(chart, holdings, last, today, format, &HashMap::new())
}

/// Wie [`position_lines`], dazu an den Strike-Linien der Optionen mit nicht
/// veralteten Kennzahlen (`greeks` je conId, [`OptionGreeks::stale`] nicht
/// gesetzt) nach dem Abstand: Delta je Kontrakt (`Δ -0.23`), Abstand des
/// Strikes in Standardabweichungen bis zum Verfall aus der IV dieser Option
/// (`1.3σ`, [`crate::option_view::sigma_distance`]) und Gewinn oder Verlust
/// der Position in ganzen Einheiten (`GuV +412`,
/// [`crate::option_view::position_pnl`]). Fehlt ein Wert, fällt nur er weg.
/// Verzögerte Kennzahlen beginnen mit `verz.` (`verz. Δ -0.23 · 1.3σ`):
/// Eine schmale Fläche kürzt Texte von hinten um ganze Teile; so steht der
/// Hinweis bei jeder Kennzahl, die übrig bleibt, und fehlt, wenn keine
/// mehr steht (etwa im Raster, [`crate::price_lines::plain_lines`]).
pub fn position_lines_with(
    chart: &Instrument,
    holdings: &[Holding],
    last: Option<f64>,
    today: Date,
    format: PriceFormat,
    greeks: &HashMap<i64, OptionGreeks>,
) -> Vec<PriceLine> {
    let strike_text = |s: f64| match format {
        PriceFormat::ThirtySeconds { .. } if format.is_exact(s) => format.text(s),
        _ => strike_text(s),
    };
    let mut out = Vec::new();
    for h in holdings.iter().filter(|h| belongs_to(h, chart)) {
        match h.option {
            Some(o) => {
                if !o.strike.is_finite() {
                    continue;
                }
                let short = h.quantity < 0.0;
                let kind = match (short, o.right) {
                    (true, Right::Put) => LineKind::ShortPut,
                    (true, Right::Call) => LineKind::ShortCall,
                    (false, _) => LineKind::LongOption,
                };
                let right = match o.right {
                    Right::Put => "P",
                    Right::Call => "C",
                };
                let days = (o.expiry - today).get_days();
                let mut text = format!(
                    "{} {right} {} · {} · {days} T",
                    quantity_text(h.quantity),
                    strike_text(o.strike),
                    expiry_text(o.expiry, today),
                );
                if let Some(d) = distance_text(o.strike, last) {
                    text.push_str(" · ");
                    text.push_str(&d);
                }
                if let Some(g) = greeks.get(&h.con_id).filter(|g| !g.stale) {
                    for part in figure_parts(h, o, g, last, days.into()) {
                        text.push_str(" · ");
                        text.push_str(&part);
                    }
                }
                out.push(PriceLine {
                    price: o.strike,
                    kind,
                    text,
                    dashed: false,
                });
                // Breakeven verkaufter Optionen: Strike minus (Put) bzw.
                // plus (Call) erhaltene Prämie je Einheit. Nicht, wenn eine
                // gekaufte Option gleicher Art und gleichen Verfalls im
                // selben Chart steht: Dann ist sie Teil eines Spreads oder
                // Butterflys, und der Breakeven des einzelnen Beins führt
                // in die Irre (eigener Befund am Live-Test).
                if let Some(premium) = h
                    .unit_cost()
                    .filter(|p| short && *p > 0.0 && !has_long_leg(o, holdings, chart))
                {
                    let be = match o.right {
                        Right::Put => o.strike - premium,
                        Right::Call => o.strike + premium,
                    };
                    if be.is_finite() {
                        let mut text = format!("BE {right} {}", strike_text(o.strike));
                        if let Some(d) = distance_text(be, last) {
                            text.push_str(" · ");
                            text.push_str(&d);
                        }
                        out.push(PriceLine {
                            price: be,
                            kind,
                            text,
                            dashed: true,
                        });
                    }
                }
            }
            None => {
                let Some(entry) = h.unit_cost().filter(|p| *p > 0.0) else {
                    continue;
                };
                out.push(PriceLine {
                    price: entry,
                    kind: LineKind::Entry,
                    text: format!(
                        "{} @ {}",
                        quantity_text(h.quantity),
                        format.exact_text(entry)
                    ),
                    dashed: false,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn instrument(con_id: i64, kind: InstrumentKind, class: &str) -> Instrument {
        Instrument {
            con_id,
            kind,
            symbol: "X".into(),
            local_symbol: "X".into(),
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: class.into(),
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

    #[allow(clippy::too_many_arguments)]
    fn option(
        con_id: i64,
        symbol: &str,
        right: Right,
        strike: f64,
        expiry: Date,
        quantity: f64,
        avg_cost: f64,
        underlying: Option<i64>,
    ) -> Holding {
        Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id,
            kind: HoldingKind::Option,
            symbol: symbol.into(),
            quantity,
            avg_cost,
            multiplier: 100.0,
            option: Some(OptionTerms {
                right,
                strike,
                expiry,
            }),
            underlying,
            exchange: None,
        }
    }

    const TODAY: Date = date(2026, 12, 2);

    #[test]
    fn a_short_put_gets_its_strike_and_breakeven() {
        let spy = instrument(756_733, InstrumentKind::Stock, "SPY");
        // -2 Puts 540, 19.12., Prämie 2,35 je Aktie (235 je Kontrakt).
        let h = option(
            1,
            "SPY",
            Right::Put,
            540.0,
            date(2026, 12, 19),
            -2.0,
            235.0,
            Some(756_733),
        );
        let lines = position_lines(&spy, &[h], Some(563.7), TODAY, PriceFormat::Decimal(2));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].price, 540.0);
        assert_eq!(lines[0].kind, LineKind::ShortPut);
        assert!(!lines[0].dashed);
        assert_eq!(lines[0].text, "-2 P 540 · 19.12. · 17 T · -4.2%");
        assert!((lines[1].price - 537.65).abs() < 1e-9);
        assert!(lines[1].dashed);
        assert_eq!(lines[1].kind, LineKind::ShortPut);
        assert_eq!(lines[1].text, "BE P 540 · -4.6%");
        // Im Chart eines Anleihe-Futures stehen Strike und Einstand in
        // Zweiunddreißigsteln wie die Achse.
        let mut zn = instrument(756_733, InstrumentKind::Stock, "SPY");
        zn.min_tick = 1.0 / 64.0;
        let h = option(
            1,
            "SPY",
            Right::Put,
            111.5,
            date(2026, 12, 19),
            -2.0,
            50.0,
            Some(756_733),
        );
        let format = PriceFormat::ThirtySeconds { parts: 2 };
        let lines = position_lines(&zn, &[h], None, TODAY, format);
        assert_eq!(lines[0].text, "-2 P 111'16 · 19.12. · 17 T");
        assert_eq!(lines[1].text, "BE P 111'16");
    }

    #[test]
    fn calls_long_options_and_other_charts() {
        let spx = instrument(416_904, InstrumentKind::Index, "SPX");
        let call = option(
            2,
            "SPX",
            Right::Call,
            6200.0,
            date(2027, 1, 15),
            -1.0,
            1250.0,
            Some(416_904),
        );
        let long = option(
            3,
            "SPX",
            Right::Put,
            5500.0,
            date(2027, 1, 15),
            1.0,
            900.0,
            Some(416_904),
        );
        let elsewhere = option(
            4,
            "SPY",
            Right::Put,
            540.0,
            TODAY,
            -1.0,
            100.0,
            Some(756_733),
        );
        let lines = position_lines(
            &spx,
            &[call, long, elsewhere],
            None,
            TODAY,
            PriceFormat::Decimal(2),
        );
        let kinds: Vec<_> = lines.iter().map(|l| (l.kind, l.dashed)).collect();
        assert_eq!(
            kinds,
            [
                (LineKind::ShortCall, false),
                (LineKind::ShortCall, true),
                (LineKind::LongOption, false)
            ]
        );
        // Anderes Jahr: Verfall mit Jahr; ohne Kurs kein Abstand.
        assert_eq!(lines[0].text, "-1 C 6200 · 15.01.27 · 44 T");
        // Breakeven des Calls: 6200 + 12,50.
        assert_eq!(lines[1].price, 6212.5);
        assert_eq!(lines[1].text, "BE C 6200");
    }

    #[test]
    fn an_option_without_known_underlying_is_not_drawn() {
        let spy = instrument(756_733, InstrumentKind::Stock, "SPY");
        let h = option(1, "SPY", Right::Put, 540.0, TODAY, -1.0, 100.0, None);
        assert!(h.needs_underlying());
        assert!(position_lines(&spy, &[h], None, TODAY, PriceFormat::Decimal(2)).is_empty());
    }

    #[test]
    fn vix_options_also_show_on_the_vx_future_of_the_same_day() {
        let expiry = date(2026, 12, 16);
        let mut vx = instrument(500, InstrumentKind::Future, "VX");
        vx.last_trade_date = Some(expiry);
        let h = option(
            9,
            "VIX",
            Right::Put,
            17.5,
            expiry,
            -3.0,
            95.0,
            Some(13_455_763),
        );
        let lines = position_lines(
            &vx,
            std::slice::from_ref(&h),
            Some(18.2),
            TODAY,
            PriceFormat::Decimal(2),
        );
        assert_eq!(lines[0].text, "-3 P 17.5 · 16.12. · 14 T · -3.8%");
        // Anderer Monat: nicht.
        vx.last_trade_date = Some(date(2027, 1, 20));
        assert!(
            position_lines(
                &vx,
                std::slice::from_ref(&h),
                None,
                TODAY,
                PriceFormat::Decimal(2)
            )
            .is_empty()
        );
        // Und im Chart des Index über den Basiswert.
        let vix = instrument(13_455_763, InstrumentKind::Index, "VIX");
        assert_eq!(
            position_lines(&vix, &[h], None, TODAY, PriceFormat::Decimal(2)).len(),
            2
        );
    }

    #[test]
    fn stock_and_future_positions_draw_their_entry() {
        let mut es = instrument(700, InstrumentKind::Future, "ES");
        es.multiplier = Some(50.0);
        let fut = Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id: 700,
            kind: HoldingKind::Future,
            symbol: "ES".into(),
            quantity: 1.0,
            // 6012,25 Punkte × 50
            avg_cost: 300_612.5,
            multiplier: 50.0,
            option: None,
            underlying: None,
            exchange: None,
        };
        let lines = position_lines(&es, &[fut], None, TODAY, PriceFormat::Decimal(2));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].price, 6012.25);
        assert_eq!(lines[0].kind, LineKind::Entry);
        assert_eq!(lines[0].text, "+1 @ 6012.25");
    }

    #[test]
    fn accounts_are_summed_and_closed_positions_dropped() {
        let e = date(2026, 12, 19);
        let a = option(1, "SPY", Right::Put, 540.0, e, -1.0, 200.0, Some(7));
        let b = Holding {
            exchange: Some("SMART".into()),
            ..option(1, "SPY", Right::Put, 540.0, e, -3.0, 300.0, None)
        };
        let closed = option(2, "SPY", Right::Put, 530.0, e, 0.0, 0.0, Some(7));
        let other = Holding {
            kind: HoldingKind::Other,
            ..option(3, "EUR", Right::Put, 1.0, e, 5.0, 1.0, None)
        };
        let earlier = option(
            4,
            "QQQ",
            Right::Put,
            480.0,
            date(2026, 12, 5),
            -1.0,
            50.0,
            None,
        );
        let out = aggregate([a, b, closed, other, earlier]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].symbol, "QQQ");
        assert_eq!(out[1].quantity, -4.0);
        assert_eq!(out[1].avg_cost, 275.0);
        assert_eq!(out[1].underlying, Some(7));
        assert_eq!(out[1].exchange.as_deref(), Some("SMART"));
        assert_eq!(held_symbols(&out), ["QQQ", "SPY"]);
        let vix = option(5, "VIX", Right::Call, 30.0, e, -1.0, 90.0, None);
        assert_eq!(held_symbols(std::slice::from_ref(&vix)), ["VIX", "VX"]);
        // Den VX-Future meldet IB als VIX; sein Chart ist VX.
        let vx_future = Holding {
            kind: HoldingKind::Future,
            option: None,
            ..vix
        };
        assert_eq!(held_symbols(&[vx_future]), ["VX"]);
    }

    #[test]
    fn spreads_have_no_breakeven_per_leg() {
        let spy = instrument(756_733, InstrumentKind::Stock, "SPY");
        let e = date(2026, 12, 18);
        let later = date(2027, 1, 15);
        // Butterfly aus Calls: kein Breakeven am verkauften Bein.
        let fly = [
            option(
                1,
                "SPY",
                Right::Call,
                600.0,
                e,
                1.0,
                300.0,
                Some(spy.con_id),
            ),
            option(
                2,
                "SPY",
                Right::Call,
                610.0,
                e,
                -2.0,
                200.0,
                Some(spy.con_id),
            ),
            option(
                3,
                "SPY",
                Right::Call,
                620.0,
                e,
                1.0,
                120.0,
                Some(spy.con_id),
            ),
        ];
        let lines = position_lines(&spy, &fly, None, TODAY, PriceFormat::Decimal(2));
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| !l.dashed));
        // Gekaufte Option mit anderem Verfall oder anderer Art: Breakeven bleibt.
        let naked = [
            option(
                4,
                "SPY",
                Right::Put,
                540.0,
                e,
                -1.0,
                300.0,
                Some(spy.con_id),
            ),
            option(
                5,
                "SPY",
                Right::Put,
                500.0,
                later,
                1.0,
                100.0,
                Some(spy.con_id),
            ),
            option(
                6,
                "SPY",
                Right::Call,
                600.0,
                e,
                1.0,
                100.0,
                Some(spy.con_id),
            ),
        ];
        let lines = position_lines(&spy, &naked, None, TODAY, PriceFormat::Decimal(2));
        assert_eq!(lines.iter().filter(|l| l.dashed).count(), 1);
    }

    #[test]
    fn offsetting_accounts_net_their_costs_with_sign() {
        let e = date(2026, 12, 19);
        // Zwei verkaufte Puts zu 3, ein gekaufter zu 1: einer verkauft zu 5.
        let short = option(1, "SPY", Right::Put, 100.0, e, -2.0, 300.0, Some(7));
        let long = option(1, "SPY", Right::Put, 100.0, e, 1.0, 100.0, None);
        for raw in [[short.clone(), long.clone()], [long, short]] {
            let out = aggregate(raw);
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].quantity, -1.0);
            assert_eq!(out[0].avg_cost, 500.0);
            assert_eq!(out[0].unit_cost(), Some(5.0));
        }
        // Ohne bekannten Multiplikator kein Einstand je Einheit.
        let mut unknown = option(2, "ES", Right::Put, 6000.0, e, -1.0, 2500.0, None);
        unknown.multiplier = 0.0;
        assert_eq!(unknown.unit_cost(), None);
    }

    fn plain(con_id: i64, kind: HoldingKind, symbol: &str, quantity: f64) -> Holding {
        Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id,
            kind,
            symbol: symbol.into(),
            quantity,
            avg_cost: 1.0,
            multiplier: 1.0,
            option: None,
            underlying: None,
            exchange: None,
        }
    }

    fn fop(
        con_id: i64,
        right: Right,
        strike: f64,
        quantity: f64,
        underlying: Option<i64>,
    ) -> Holding {
        Holding {
            kind: HoldingKind::FutureOption,
            multiplier: 50.0,
            ..option(
                con_id,
                "ES",
                right,
                strike,
                date(2026, 12, 18),
                quantity,
                500.0,
                underlying,
            )
        }
    }

    #[test]
    fn interleaved_accounts_keep_first_details_and_add_in_order() {
        let part = |q, cost, under, class: &str| Holding {
            trading_class: Some(class.to_owned()),
            ..option(7, "AAA", Right::Put, 10., TODAY, q, cost, under)
        };
        let holdings = aggregate([
            part(f64::NAN, 1., Some(1), "X"),
            part(1., 1e16, None, "A"),
            plain(8, HoldingKind::Stock, "ZZZ", 5.),
            part(-1., 1e16, Some(9), "B"),
            plain(8, HoldingKind::Stock, "ZZZ", -5.),
            part(1., 1., Some(10), "C"),
        ]);
        assert_eq!(holdings, [part(1., 1., Some(9), "A")]);
    }

    #[test]
    fn repeated_depot_keys_keep_first_label_and_first_positive_id() {
        let holdings = [
            option(1, "abc", Right::Call, 10., TODAY, 1., 1., None),
            fop(2, Right::Put, 10., -1., Some(9)),
            plain(-1, HoldingKind::Stock, "ABC", 1.),
            plain(9, HoldingKind::Future, "ANDERS", 1.),
            plain(3, HoldingKind::Stock, "ABC", f64::INFINITY),
            plain(4, HoldingKind::Stock, "ABC", 1.),
            plain(5, HoldingKind::Stock, "ABC", 1.),
        ];
        assert_eq!(
            depot_targets(&holdings),
            [
                DepotTarget {
                    currency: None,
                    key: DepotKey::Symbol("ABC".into()),
                    label: "ABC".into(),
                    con_id: Some(4),
                },
                DepotTarget {
                    currency: None,
                    key: DepotKey::Contract(9),
                    label: "ES".into(),
                    con_id: Some(9),
                },
            ]
        );
    }

    #[test]
    #[ignore = "Laufzeit pro Depotstand mit künstlichen Positionen im Release-Build"]
    fn bench_depot_snapshot() {
        use std::{hint::black_box, time::Instant};

        fn median<T>(n: usize, mut f: impl FnMut() -> T) -> u128 {
            let runs = (1_000 / n).max(1);
            drop(black_box(f()));
            let mut times = [0; 11];
            for time in &mut times {
                let start = Instant::now();
                for _ in 0..runs {
                    drop(black_box(f()));
                }
                *time = start.elapsed().as_nanos() / runs as u128;
            }
            times.sort_unstable();
            times[5]
        }

        for n in [3, 50, 500, 2_000, 5_000, 10_000] {
            let raw: Vec<_> = (1..=n)
                .map(|i| plain(i, HoldingKind::Stock, &format!("T{i:05}"), 50.))
                .collect();
            let holdings = aggregate(raw.iter().cloned());
            assert_eq!(depot_targets(&holdings).len(), raw.len());
            let book = median(raw.len(), || aggregate(black_box(&raw).iter().cloned()));
            let rows = median(raw.len(), || depot_targets(black_box(&holdings)));
            println!("{n} Positionen, Median aggregate {book} ns, depot_targets {rows} ns");
        }
    }

    #[test]
    fn positions_in_other_currencies_open_only_by_contract() {
        let euro = |mut h: Holding| {
            h.currency = "EUR".into();
            h
        };
        let e = date(2026, 12, 18);
        let put = |id, under| option(id, "SAP", Right::Put, 200.0, e, -1.0, 300.0, under);
        let holdings = [
            euro(plain(14_204, HoldingKind::Stock, "SAP", 10.0)),
            euro(put(1, Some(14_204))),
            // Basiswert noch unbekannt: lieber keine Zeile als die falsche.
            euro(put(2, None)),
        ];
        let german = DepotTarget {
            key: DepotKey::Contract(14_204),
            label: "SAP".into(),
            con_id: Some(14_204),
            currency: Some("EUR".into()),
        };
        assert_eq!(depot_targets(&holdings), vec![german.clone()]);
        assert!(held_symbols(&holdings).is_empty());
        // Das US-Papier desselben Namens bleibt eine eigene Zeile.
        let us = plain(99, HoldingKind::Stock, "SAP", 5.0);
        let both = [holdings[0].clone(), us.clone()];
        let targets = depot_targets(&both);
        assert_eq!(targets.len(), 2);
        assert!(targets.contains(&german));
        assert_eq!(held_symbols(&both), vec!["SAP".to_owned()]);
        // Zwei Konten, eines ohne Währung: Die bekannte zählt.
        for order in [[0, 1], [1, 0]] {
            let blank = Holding {
                currency: String::new(),
                ..holdings[0].clone()
            };
            let pair = [holdings[0].clone(), blank];
            let raw = order.map(|i: usize| pair[i].clone());
            assert_eq!(depot_targets(&aggregate(raw)), vec![german.clone()]);
        }
        // Ohne conId gibt es nichts zu öffnen.
        assert!(depot_targets(&[euro(plain(0, HoldingKind::Stock, "SAP", 1.0))]).is_empty());
        // Ohne Angabe gilt wie bisher das Symbol.
        let blank = Holding {
            currency: String::new(),
            ..us
        };
        assert_eq!(
            depot_targets(&[blank])[0].key,
            DepotKey::Symbol("SAP".into())
        );
    }

    #[test]
    fn depot_targets_open_the_symbol_or_the_exact_contract() {
        let e = date(2026, 12, 19);
        let holdings = [
            // SPY: Aktie, zwei verkaufte Optionen, eine gekaufte.
            plain(756_733, HoldingKind::Stock, "spy", 100.0),
            option(10, "SPY", Right::Put, 540.0, e, -2.0, 235.0, Some(756_733)),
            option(11, "SPY", Right::Call, 600.0, e, -1.0, 120.0, Some(756_733)),
            option(12, "SPY", Right::Put, 500.0, e, 1.0, 80.0, Some(756_733)),
            // Ohne bekannten Basiswert: bei Optionen auf Aktien egal.
            option(13, "QQQ", Right::Put, 480.0, e, -1.0, 50.0, None),
            // Index.
            plain(416_904, HoldingKind::Index, "SPX", 1.0),
            // Future und Option darauf; eine zweite auf einen anderen Monat,
            // eine ohne Basiswert.
            plain(700, HoldingKind::Future, "ES", 1.0),
            fop(20, Right::Put, 5800.0, -1.0, Some(700)),
            fop(21, Right::Call, 6400.0, -1.0, Some(701)),
            fop(22, Right::Put, 5500.0, -1.0, None),
            // Den VX-Future meldet IB als VIX; sein Chart heißt VX.
            plain(500, HoldingKind::Future, "VIX", -1.0),
            // Fallen weg: andere Art, geschlossen.
            plain(900, HoldingKind::Other, "EUR", 1000.0),
            plain(901, HoldingKind::Stock, "IWM", 0.0),
        ];
        let target = |key: DepotKey, label: &str, con_id: Option<i64>| DepotTarget {
            currency: None,
            key,
            label: label.into(),
            con_id,
        };
        assert_eq!(
            depot_targets(&holdings),
            [
                target(DepotKey::Contract(700), "ES", Some(700)),
                target(DepotKey::Contract(701), "ES", Some(701)),
                target(DepotKey::Symbol("QQQ".into()), "QQQ", None),
                target(DepotKey::Symbol("SPX".into()), "SPX", Some(416_904)),
                target(DepotKey::Symbol("SPY".into()), "SPY", Some(756_733)),
                target(DepotKey::Contract(500), "VX", Some(500)),
            ]
        );
        // Nur die Option auf einen Future ohne Basiswert fehlt noch. Bei `QQQ`
        // steht die Zeile auch ohne ihn fest.
        assert!(depot_incomplete(&holdings));
        assert!(!depot_incomplete(&holdings[..7]));
        assert!(!depot_incomplete(&[fop(22, Right::Put, 5500.0, 0.0, None)]));
    }

    #[test]
    fn options_in_two_expiries_make_one_row() {
        let a = option(
            1,
            "SPY",
            Right::Put,
            540.0,
            date(2026, 12, 19),
            -1.0,
            1.0,
            None,
        );
        let b = option(
            2,
            "SPY",
            Right::Put,
            540.0,
            date(2027, 1, 15),
            -1.0,
            1.0,
            None,
        );
        let c = option(
            3,
            "SPY",
            Right::Put,
            f64::NAN,
            date(2027, 1, 15),
            -1.0,
            1.0,
            None,
        );
        let targets = depot_targets(&[a, b, c]);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].label, "SPY");
        assert!(depot_targets(&[]).is_empty());
    }

    #[test]
    fn option_lines_carry_figures_from_fresh_greeks() {
        let spy = instrument(756_733, InstrumentKind::Stock, "SPY");
        // -2 Puts 540, 19.12., Prämie 2,35; jetzt Geld 1,10, Brief 1,30.
        let h = option(
            1,
            "SPY",
            Right::Put,
            540.0,
            date(2026, 12, 19),
            -2.0,
            235.0,
            Some(756_733),
        );
        let fresh = OptionGreeks {
            con_id: 1,
            implied_vol: Some(0.15),
            delta: Some(-0.234),
            bid: Some(1.1),
            ask: Some(1.3),
            ..OptionGreeks::default()
        };
        let texts = |g: Option<OptionGreeks>, last: Option<f64>, h: &Holding| {
            let map: HashMap<i64, OptionGreeks> = g.into_iter().map(|g| (g.con_id, g)).collect();
            let format = PriceFormat::Decimal(2);
            position_lines_with(&spy, std::slice::from_ref(h), last, TODAY, format, &map)
                .into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
        };
        // Abstand 23,7 bei einer Bewegung von 563,7 · 0,15 · √(17/365) =
        // 18,25: 1,3σ. Gewinn -2 · (120 − 235) = +230.
        assert_eq!(
            texts(Some(fresh), Some(563.7), &h),
            [
                "-2 P 540 · 19.12. · 17 T · -4.2% · Δ -0.23 · 1.3σ · GuV +230",
                "BE P 540 · -4.6%",
            ]
        );
        // Ohne Kennzahlen, veraltet oder zu einer anderen Option: wie bisher.
        let before = ["-2 P 540 · 19.12. · 17 T · -4.2%", "BE P 540 · -4.6%"];
        assert_eq!(texts(None, Some(563.7), &h), before);
        let stale = OptionGreeks {
            stale: true,
            ..fresh
        };
        assert_eq!(texts(Some(stale), Some(563.7), &h), before);
        let other = OptionGreeks { con_id: 2, ..fresh };
        assert_eq!(texts(Some(other), Some(563.7), &h), before);
        assert_eq!(
            position_lines(
                &spy,
                std::slice::from_ref(&h),
                Some(563.7),
                TODAY,
                PriceFormat::Decimal(2)
            )
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>(),
            before
        );
        // Fehlt ein Wert, fällt nur er weg: ohne Kurs kein Abstand und kein σ.
        assert_eq!(
            texts(Some(fresh), None, &h)[0],
            "-2 P 540 · 19.12. · 17 T · Δ -0.23 · GuV +230"
        );
        let no_price = OptionGreeks {
            bid: None,
            ask: None,
            ..fresh
        };
        assert_eq!(
            texts(Some(no_price), Some(563.7), &h)[0],
            "-2 P 540 · 19.12. · 17 T · -4.2% · Δ -0.23 · 1.3σ"
        );
        let only_mark = OptionGreeks {
            implied_vol: None,
            delta: None,
            model_price: Some(2.35),
            bid: None,
            ..fresh
        };
        assert_eq!(
            texts(Some(only_mark), Some(563.7), &h)[0],
            "-2 P 540 · 19.12. · 17 T · -4.2% · GuV 0"
        );
        let unknown = Holding {
            multiplier: 0.0,
            ..h.clone()
        };
        let tiny_delta = OptionGreeks {
            delta: Some(-0.001),
            ..fresh
        };
        assert_eq!(
            texts(Some(tiny_delta), Some(563.7), &unknown),
            ["-2 P 540 · 19.12. · 17 T · -4.2% · Δ 0.00 · 1.3σ"]
        );
        // Im Raster bleibt nur der erste Teil.
        let mut lines = position_lines_with(
            &spy,
            std::slice::from_ref(&h),
            Some(563.7),
            TODAY,
            PriceFormat::Decimal(2),
            &HashMap::from([(1, fresh)]),
        );
        crate::price_lines::plain_lines(&mut lines);
        assert_eq!(lines[0].text, "-2 P 540");
    }

    /// Instrument mit Symbol (die anderen Tests brauchen nur die conId).
    fn named(con_id: i64, kind: InstrumentKind, symbol: &str) -> Instrument {
        Instrument {
            symbol: symbol.into(),
            ..instrument(con_id, kind, symbol)
        }
    }

    #[test]
    fn unresolved_options_may_belong_to_charts_of_their_symbol() {
        let e = date(2026, 12, 18);
        let spy = named(756_733, InstrumentKind::Stock, "SPY");
        let open = option(1, "spy", Right::Put, 540.0, e, 1.0, 100.0, None);
        // Gleiches Symbol, Groß- und Kleinschreibung egal: könnte gehören.
        assert!(may_belong_to(&open, &spy));
        // Basiswert bekannt: entschieden, nicht offen.
        let known = option(2, "SPY", Right::Put, 540.0, e, 1.0, 100.0, Some(1));
        assert!(!may_belong_to(&known, &spy));
        // Anderes Symbol: nicht.
        let qqq = option(3, "QQQ", Right::Put, 480.0, e, 1.0, 100.0, None);
        assert!(!may_belong_to(&qqq, &spy));
        // Ohne Symbol auf einer Seite nicht auszuschließen.
        let blank = option(4, "", Right::Put, 540.0, e, 1.0, 100.0, None);
        assert!(may_belong_to(&blank, &spy));
        assert!(may_belong_to(&qqq, &named(9, InstrumentKind::Stock, "")));
        // Optionen auf Futures nur im Chart eines Futures (die Aktie ES ist
        // nicht der Future ES), Optionen auf Aktien und Indizes nie dort.
        let es_stock = named(1, InstrumentKind::Stock, "ES");
        let es_future = named(700, InstrumentKind::Future, "ES");
        let es_index = named(2, InstrumentKind::Index, "ES");
        let fop = Holding {
            kind: HoldingKind::FutureOption,
            ..option(5, "ES", Right::Put, 6000.0, e, 1.0, 100.0, None)
        };
        assert!(!may_belong_to(&fop, &es_stock));
        assert!(!may_belong_to(&fop, &es_index));
        assert!(may_belong_to(&fop, &es_future));
        let opt = option(6, "ES", Right::Put, 60.0, e, 1.0, 100.0, None);
        assert!(may_belong_to(&opt, &es_stock));
        assert!(may_belong_to(&opt, &es_index));
        assert!(!may_belong_to(&opt, &es_future));
        // VIX-Optionen im VX-Future desselben Tages: mit Details gehören sie
        // dazu, ohne sind sie offen (Verfall noch nicht sicher).
        let mut vx = named(500, InstrumentKind::Future, "VIX");
        vx.trading_class = "VX".into();
        vx.last_trade_date = Some(e);
        let vix = option(7, "VIX", Right::Put, 17.5, e, -1.0, 90.0, None);
        assert!(!belongs_to(&vix, &vx) && may_belong_to(&vix, &vx));
        let resolved = Holding {
            underlying: Some(1),
            ..vix
        };
        assert!(belongs_to(&resolved, &vx) && !may_belong_to(&resolved, &vx));
        // Positionen ohne Option sind nie offen.
        assert!(!may_belong_to(
            &plain(756_733, HoldingKind::Stock, "SPY", 1.0),
            &spy
        ));
    }

    #[test]
    fn a_pending_long_leg_hides_the_breakeven_of_the_short_leg() {
        let spy = named(756_733, InstrumentKind::Stock, "SPY");
        let e = date(2026, 12, 18);
        let short = option(1, "SPY", Right::Put, 540.0, e, -1.0, 250.0, Some(756_733));
        let long = option(2, "SPY", Right::Put, 530.0, e, 1.0, 100.0, None);
        let lines =
            |held: &[Holding]| position_lines(&spy, held, None, TODAY, PriceFormat::Decimal(2));
        // Das gekaufte Bein ist noch nicht aufgelöst: Strike-Linie des
        // verkauften bleibt, sein Breakeven fehlt (es könnte ein Spread sein).
        let shown = lines(&[short.clone(), long.clone()]);
        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].price, shown[0].dashed), (540.0, false));
        // Ein offenes Bein eines anderen Symbols oder einer anderen Art
        // ändert nichts: Breakeven bleibt.
        let qqq = Holding {
            symbol: "QQQ".into(),
            ..long.clone()
        };
        assert_eq!(lines(&[short.clone(), qqq]).len(), 2);
        let call = option(3, "SPY", Right::Call, 600.0, e, 1.0, 100.0, None);
        assert_eq!(lines(&[short.clone(), call]).len(), 2);
        // Aufgelöst: beide Strike-Linien, kein Breakeven.
        let resolved = Holding {
            underlying: Some(756_733),
            ..long
        };
        let shown = lines(&[short, resolved]);
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|l| !l.dashed));
    }

    #[test]
    fn unreadable_options_are_neither_drawn_nor_listed() {
        let e = date(2026, 12, 18);
        let spy = named(756_733, InstrumentKind::Stock, "SPY");
        let format = PriceFormat::Decimal(2);
        // Ohne lesbares Recht oder Verfall: Art bleibt, Bedingungen fehlen.
        let bad = Holding {
            option: None,
            ..option(1, "SPY", Right::Put, 540.0, e, -1.0, 250.0, Some(756_733))
        };
        let es_bad = Holding {
            kind: HoldingKind::FutureOption,
            option: None,
            ..option(2, "ES", Right::Put, 6000.0, e, -1.0, 500.0, None)
        };
        assert!(bad.unreadable() && es_bad.unreadable());
        assert!(!bad.needs_underlying());
        assert!(!option(3, "SPY", Right::Put, 540.0, e, -1.0, 1.0, None).unreadable());
        assert!(!plain(756_733, HoldingKind::Stock, "SPY", 1.0).unreadable());
        // Nie gezeichnet, auch nicht als Einstand mit der conId des Charts.
        let same_id = Holding {
            con_id: 756_733,
            ..bad.clone()
        };
        assert!(!belongs_to(&bad, &spy) && !belongs_to(&same_id, &spy));
        assert!(position_lines(&spy, &[bad.clone(), same_id], None, TODAY, format).is_empty());
        // Keine Depot-Zeile und keine Markierung in der Watchlist.
        assert!(depot_targets(&[bad.clone(), es_bad.clone()]).is_empty());
        assert!(held_symbols(&[bad.clone(), es_bad.clone()]).is_empty());
        // Aber offen: mit bekanntem Basiswert in genau dessen Chart, ohne
        // nach Art und Symbol wie andere offene Optionen.
        assert!(may_belong_to(&bad, &spy));
        assert!(!may_belong_to(
            &bad,
            &named(1, InstrumentKind::Stock, "SPY")
        ));
        let unknown = Holding {
            underlying: None,
            ..bad.clone()
        };
        assert!(may_belong_to(&unknown, &spy));
        assert!(!may_belong_to(
            &unknown,
            &named(2, InstrumentKind::Stock, "QQQ")
        ));
        assert!(may_belong_to(
            &es_bad,
            &named(700, InstrumentKind::Future, "ES")
        ));
        assert!(!may_belong_to(
            &es_bad,
            &named(9, InstrumentKind::Stock, "ES")
        ));
        // Ein unlesbares gekauftes Bein könnte zu einem Spread gehören: Der
        // Breakeven des verkauften wartet; ein unlesbares verkauftes nicht.
        let short = option(4, "SPY", Right::Put, 540.0, e, -1.0, 250.0, Some(756_733));
        let long_bad = Holding {
            quantity: 1.0,
            ..bad.clone()
        };
        assert_eq!(
            position_lines(&spy, &[short.clone(), long_bad], None, TODAY, format).len(),
            1
        );
        assert_eq!(
            position_lines(&spy, &[short, bad], None, TODAY, format).len(),
            2
        );
    }

    #[test]
    fn vix_options_stay_pending_until_their_real_expiry_is_known() {
        let (tue, wed) = (date(2026, 12, 15), date(2026, 12, 16));
        let mut vx = named(500, InstrumentKind::Future, "VIX");
        vx.trading_class = "VX".into();
        vx.last_trade_date = Some(wed);
        let vix_index = 13_455_763;
        // Mit Details (Basiswert, echter Verfall Mittwoch): im VX des Mittwochs.
        let known = option(1, "VIX", Right::Put, 17.5, wed, -1.0, 90.0, Some(vix_index));
        assert!(belongs_to(&known, &vx));
        // Noch ohne Details trägt die Position den Dienstag (letzter
        // Handelstag): gehört nicht, ist aber offen.
        let open = option(2, "VIX", Right::Put, 15.0, tue, 1.0, 40.0, None);
        assert!(!belongs_to(&open, &vx) && may_belong_to(&open, &vx));
        // Auch ein zufällig passendes Datum reicht ohne Details nicht.
        let open_wed = option(3, "VIX", Right::Put, 15.0, wed, 1.0, 40.0, None);
        assert!(!belongs_to(&open_wed, &vx) && may_belong_to(&open_wed, &vx));
        // Ein anderer Future ist kein Kandidat.
        assert!(!may_belong_to(
            &open,
            &named(700, InstrumentKind::Future, "ES")
        ));
        // Unlesbar mit bekanntem Basiswert: könnte zu jedem VX gehören.
        let bad = Holding {
            option: None,
            underlying: Some(vix_index),
            ..open.clone()
        };
        assert!(may_belong_to(&bad, &vx));
        // Der Breakeven des verkauften Beins wartet auf das offene gekaufte.
        let lines = position_lines(&vx, &[known, open], None, TODAY, PriceFormat::Decimal(2));
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].dashed);
    }

    #[test]
    fn aggregate_keeps_the_trading_class() {
        let e = date(2026, 12, 18);
        let a = option(1, "SPX", Right::Call, 6000.0, e, -1.0, 100.0, None);
        let b = Holding {
            trading_class: Some("SPXW".into()),
            ..a.clone()
        };
        for raw in [[a.clone(), b.clone()], [b, a]] {
            assert_eq!(aggregate(raw)[0].trading_class.as_deref(), Some("SPXW"));
        }
    }

    #[test]
    fn delayed_figures_keep_their_mark_in_every_cut() {
        let spy = instrument(756_733, InstrumentKind::Stock, "SPY");
        let h = option(
            1,
            "SPY",
            Right::Put,
            540.0,
            date(2026, 12, 19),
            -2.0,
            235.0,
            Some(756_733),
        );
        let delayed = OptionGreeks {
            con_id: 1,
            implied_vol: Some(0.15),
            delta: Some(-0.234),
            bid: Some(1.1),
            ask: Some(1.3),
            delayed: true,
            ..OptionGreeks::default()
        };
        let lines = |g: OptionGreeks| {
            position_lines_with(
                &spy,
                std::slice::from_ref(&h),
                Some(563.7),
                TODAY,
                PriceFormat::Decimal(2),
                &HashMap::from([(1, g)]),
            )
        };
        let text = lines(delayed)[0].text.clone();
        assert_eq!(
            text,
            "-2 P 540 · 19.12. · 17 T · -4.2% · verz. Δ -0.23 · 1.3σ · GuV +230"
        );
        // In jeder Breite: Wo noch eine Kennzahl steht, steht der Hinweis.
        let len = |t: &str| t.chars().count() as i64;
        for inner in 0..=len(&text) {
            let shown = crate::chart::drop_parts(&text, inner, len);
            let figures = ["Δ", "σ", "GuV"].iter().any(|f| shown.contains(f));
            assert_eq!(figures, shown.contains("verz."), "{inner}: {shown}");
        }
        // Nur eine Kennzahl: der Hinweis vor ihr; keine: kein Hinweis.
        let only_mark = OptionGreeks {
            implied_vol: None,
            delta: None,
            ..delayed
        };
        assert_eq!(
            lines(only_mark)[0].text,
            "-2 P 540 · 19.12. · 17 T · -4.2% · verz. GuV +230"
        );
        let none = OptionGreeks {
            bid: None,
            ask: None,
            ..only_mark
        };
        assert_eq!(lines(none)[0].text, "-2 P 540 · 19.12. · 17 T · -4.2%");
        // Im Raster bleibt der erste Teil, ohne Hinweis (keine Kennzahlen).
        let mut shown = lines(delayed);
        crate::price_lines::plain_lines(&mut shown);
        assert_eq!(shown[0].text, "-2 P 540");
    }

    #[test]
    fn texts_are_short() {
        assert_eq!(quantity_text(-2.0), "-2");
        assert_eq!(quantity_text(100.0), "+100");
        assert_eq!(quantity_text(0.5), "+0.5");
        assert_eq!(strike_text(540.0), "540");
        assert_eq!(strike_text(17.5), "17.5");
        assert_eq!(strike_text(5402.25), "5402.25");
        assert_eq!(distance_text(100.0, Some(100.0)).as_deref(), Some("0.0%"));
        assert_eq!(distance_text(100.0, Some(0.0)), None);
    }
}
