//! Offene Positionen aus IB im Chart (Funktion „Optionen im Chart“).
//!
//! - [`Holding`] ist eine Position ohne Konto: Der IB-Adapter verwirft die
//!   Kontonummer beim Empfang; sie kommt nie bis hierher.
//! - [`aggregate`] fasst dieselbe conId aus mehreren Konten zusammen.
//! - [`position_lines`] wählt die Positionen eines Charts und macht daraus
//!   Linien ([`PriceLine`]):
//!   - Optionen, deren Basiswert die conId des Charts hat (aus den
//!     Kontraktdetails der Option, [`Holding::underlying`]): eine Linie am
//!     Strike, bei verkauften Optionen dazu gestrichelt der Breakeven.
//!   - VIX-Optionen zusätzlich im Chart des VX-Futures mit demselben
//!     letzten Handelstag: Ihr Preis richtet sich nach diesem Future.
//!   - Aktien, Indizes und Futures mit der conId des Charts: eine Linie am
//!     Einstand.
//! - [`depot_targets`] macht aus den Positionen die Zeilen der Gruppe
//!   „Depot“ der Watchlist; [`nearest_short`] den Abstand des nächsten
//!   verkauften Strikes, etwa `P -4.2%`, der dort statt der Tagesänderung
//!   steht, hervorgehoben ab [`ALERT_DISTANCE`].
//!
//! Texte, etwa `-2 P 540 · 19.12. · 17 T · -4.2%`: Stückzahl mit
//! Vorzeichen, Put oder Call, Strike, Verfall, Kalendertage bis dahin und
//! der Abstand des Strikes vom letzten Kurs.

use jiff::civil::Date;

use crate::decimal::format_fixed;
use crate::instrument::{Instrument, InstrumentKind};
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
}

impl Holding {
    /// Option, deren Basiswert noch nicht bekannt ist.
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
    let mut sums: Vec<(Holding, f64)> = Vec::new();
    for h in raw {
        if h.kind == HoldingKind::Other || !h.quantity.is_finite() {
            continue;
        }
        let cost = h.quantity * h.avg_cost;
        match sums.iter_mut().find(|(o, _)| o.con_id == h.con_id) {
            Some((o, total)) => {
                *total += cost;
                o.quantity += h.quantity;
                if o.underlying.is_none() {
                    o.underlying = h.underlying;
                }
            }
            None => sums.push((h, cost)),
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

/// Gehört die Position in den Chart von `chart`?
pub fn belongs_to(h: &Holding, chart: &Instrument) -> bool {
    match h.option {
        Some(o) => h.underlying == Some(chart.con_id) || vix_on_vx(h, o, chart),
        None => h.kind != HoldingKind::Other && h.con_id == chart.con_id,
    }
}

/// VIX-Optionen richten sich nach dem VX-Future, der am selben Tag
/// ausläuft; ihr Basiswert bei IB ist aber der Index.
fn vix_on_vx(h: &Holding, o: OptionTerms, chart: &Instrument) -> bool {
    h.kind == HoldingKind::Option
        && h.symbol.eq_ignore_ascii_case("VIX")
        && chart.kind == InstrumentKind::Future
        && chart.trading_class == "VX"
        && chart.last_trade_date == Some(o.expiry)
}

/// Gibt es im Chart eine gekaufte Option derselben Art und desselben
/// Verfalls wie `o`?
fn has_long_leg(o: OptionTerms, holdings: &[Holding], chart: &Instrument) -> bool {
    holdings.iter().any(|g| {
        g.quantity > 0.0
            && g.option
                .is_some_and(|t| t.right == o.right && t.expiry == o.expiry)
            && belongs_to(g, chart)
    })
}

/// Symbole mit Positionen, für die Markierung in der Watchlist und als
/// Symbol eines Charts: bei Optionen das des Basiswerts, bei VIX-Optionen
/// auch `VX` (ihre Linien stehen im VX-Future mit demselben Verfall,
/// [`belongs_to`]). Den VX-Future meldet IB mit dem Symbol `VIX`; sein
/// Chart heißt `VX` (Codex Optionen R1).
pub fn held_symbols(holdings: &[Holding]) -> Vec<String> {
    let mut out: Vec<String> = holdings
        .iter()
        .filter(|h| h.kind != HoldingKind::Other)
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

/// Ab diesem Abstand vom Kurs (Anteil, 0,03 = 3 %) ist ein verkaufter
/// Strike hervorgehoben ([`ShortDistance::alert`]).
pub const ALERT_DISTANCE: f64 = 0.03;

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
    /// Strikes verkaufter Optionen dieses Ziels: Puts vor Calls, je
    /// aufsteigend, jeder einmal.
    pub shorts: Vec<(Right, f64)>,
}

/// Abstand des nächsten verkauften Strikes vom Kurs ([`nearest_short`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ShortDistance {
    pub right: Right,
    /// (Strike − Kurs) / Kurs, ungerundet.
    pub distance: f64,
    /// `P -4.2%`, `C +3.1%`; am Strike `P 0.0%`.
    pub text: String,
    /// Der Strike ist nah ([`ALERT_DISTANCE`]) oder im Geld.
    pub alert: bool,
}

/// Ziel und Beschriftung einer Position; `None` für Positionen ohne Zeile.
fn depot_key(h: &Holding) -> Option<(DepotKey, String, Option<i64>)> {
    let symbol = h.symbol.to_ascii_uppercase();
    let chart_name = |s: String| if s == "VIX" { "VX".to_owned() } else { s };
    match h.kind {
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
/// - [`HoldingKind::Other`] und geschlossene Positionen: keine Zeile.
pub fn depot_targets(holdings: &[Holding]) -> Vec<DepotTarget> {
    let mut out: Vec<DepotTarget> = Vec::new();
    for h in holdings {
        if h.quantity == 0.0 || !h.quantity.is_finite() {
            continue;
        }
        let Some((key, label, con_id)) = depot_key(h) else {
            continue;
        };
        let k = match out.iter().position(|t| t.key == key) {
            Some(k) => k,
            None => {
                out.push(DepotTarget {
                    key,
                    label,
                    con_id: None,
                    shorts: Vec::new(),
                });
                out.len() - 1
            }
        };
        if out[k].con_id.is_none() {
            out[k].con_id = con_id.filter(|c| *c > 0);
        }
        if let Some(o) = h
            .option
            .filter(|o| h.quantity < 0.0 && o.strike.is_finite() && o.strike > 0.0)
        {
            out[k].shorts.push((o.right, o.strike));
        }
    }
    // Puts vor Calls.
    let rank = |r: Right| match r {
        Right::Put => 0,
        Right::Call => 1,
    };
    for t in &mut out {
        t.shorts
            .sort_by(|a, b| rank(a.0).cmp(&rank(b.0)).then(a.1.total_cmp(&b.1)));
        t.shorts.dedup();
    }
    out.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.key.cmp(&b.key)));
    out
}

/// Der verkaufte Strike, der dem Kurs `last` am nächsten ist, mit seinem
/// Abstand; `None` ohne gültigen Kurs oder Strike.
///
/// - Der nächste ist der mit dem kleinsten Betrag des Abstands. Liegt ein
///   Strike im Geld, geht er allen außerhalb vor (der am tiefsten im Geld
///   zuerst): Sonst verdeckte ein näherer Strike außerhalb einen im Geld.
///   Gemessen wird dazu der Puffer bis zum Strike, beim Put Kurs minus
///   Strike, beim Call Strike minus Kurs, je durch den Kurs; im Geld ist er
///   negativ. Bei gleichem Puffer gilt der erste in `shorts`.
/// - Hervorgehoben ist er, wenn der Puffer höchstens [`ALERT_DISTANCE`]
///   beträgt, gemessen am gezeigten, auf 0,1 % gerundeten Wert: So steht
///   `P -3.0%` immer hervorgehoben, `P -3.1%` nie.
pub fn nearest_short(shorts: &[(Right, f64)], last: f64) -> Option<ShortDistance> {
    if !(last.is_finite() && last > 0.0) {
        return None;
    }
    let cushion = |right: Right, d: f64| match right {
        Right::Put => -d,
        Right::Call => d,
    };
    let mut best: Option<(Right, f64)> = None;
    for &(right, strike) in shorts {
        let d = (strike - last) / last;
        if !(strike.is_finite() && strike > 0.0 && d.is_finite()) {
            continue;
        }
        if best.is_none_or(|(r, b)| cushion(right, d) < cushion(r, b)) {
            best = Some((right, d));
        }
    }
    let (right, distance) = best?;
    // Zehntel Prozent, wie gezeigt.
    let tenths = (distance * 1000.0).round() as i64;
    let limit = (ALERT_DISTANCE * 1000.0).round() as i64;
    let alert = match right {
        Right::Put => -tenths <= limit,
        Right::Call => tenths <= limit,
    };
    let letter = match right {
        Right::Put => "P",
        Right::Call => "C",
    };
    let a = tenths.unsigned_abs();
    let sign = match tenths.signum() {
        -1 => "-",
        1 => "+",
        _ => "",
    };
    Some(ShortDistance {
        right,
        distance,
        text: format!("{letter} {sign}{}.{}%", a / 10, a % 10),
        alert,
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
fn expiry_text(expiry: Date, today: Date) -> String {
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
/// bis zum Verfall), `decimals` die Stellen der Preise im Chart.
pub fn position_lines(
    chart: &Instrument,
    holdings: &[Holding],
    last: Option<f64>,
    today: Date,
    decimals: u32,
) -> Vec<PriceLine> {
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
                        format_fixed(entry, decimals)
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
        let lines = position_lines(&spy, &[h], Some(563.7), TODAY, 2);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].price, 540.0);
        assert_eq!(lines[0].kind, LineKind::ShortPut);
        assert!(!lines[0].dashed);
        assert_eq!(lines[0].text, "-2 P 540 · 19.12. · 17 T · -4.2%");
        assert!((lines[1].price - 537.65).abs() < 1e-9);
        assert!(lines[1].dashed);
        assert_eq!(lines[1].kind, LineKind::ShortPut);
        assert_eq!(lines[1].text, "BE P 540 · -4.6%");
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
        let lines = position_lines(&spx, &[call, long, elsewhere], None, TODAY, 2);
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
        assert!(position_lines(&spy, &[h], None, TODAY, 2).is_empty());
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
        let lines = position_lines(&vx, std::slice::from_ref(&h), Some(18.2), TODAY, 2);
        assert_eq!(lines[0].text, "-3 P 17.5 · 16.12. · 14 T · -3.8%");
        // Anderer Monat: nicht.
        vx.last_trade_date = Some(date(2027, 1, 20));
        assert!(position_lines(&vx, std::slice::from_ref(&h), None, TODAY, 2).is_empty());
        // Und im Chart des Index über den Basiswert.
        let vix = instrument(13_455_763, InstrumentKind::Index, "VIX");
        assert_eq!(position_lines(&vix, &[h], None, TODAY, 2).len(), 2);
    }

    #[test]
    fn stock_and_future_positions_draw_their_entry() {
        let mut es = instrument(700, InstrumentKind::Future, "ES");
        es.multiplier = Some(50.0);
        let fut = Holding {
            con_id: 700,
            kind: HoldingKind::Future,
            symbol: "ES".into(),
            quantity: 1.0,
            // 6012,25 Punkte × 50
            avg_cost: 300_612.5,
            multiplier: 50.0,
            option: None,
            underlying: None,
        };
        let lines = position_lines(&es, &[fut], None, TODAY, 2);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].price, 6012.25);
        assert_eq!(lines[0].kind, LineKind::Entry);
        assert_eq!(lines[0].text, "+1 @ 6012.25");
    }

    #[test]
    fn accounts_are_summed_and_closed_positions_dropped() {
        let e = date(2026, 12, 19);
        let a = option(1, "SPY", Right::Put, 540.0, e, -1.0, 200.0, Some(7));
        let b = option(1, "SPY", Right::Put, 540.0, e, -3.0, 300.0, None);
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
        let lines = position_lines(&spy, &fly, None, TODAY, 2);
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
        let lines = position_lines(&spy, &naked, None, TODAY, 2);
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
            con_id,
            kind,
            symbol: symbol.into(),
            quantity,
            avg_cost: 1.0,
            multiplier: 1.0,
            option: None,
            underlying: None,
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
        let target = |key: DepotKey, label: &str, con_id: Option<i64>, shorts: &[(Right, f64)]| {
            DepotTarget {
                key,
                label: label.into(),
                con_id,
                shorts: shorts.to_vec(),
            }
        };
        assert_eq!(
            depot_targets(&holdings),
            [
                target(
                    DepotKey::Contract(700),
                    "ES",
                    Some(700),
                    &[(Right::Put, 5800.0)]
                ),
                target(
                    DepotKey::Contract(701),
                    "ES",
                    Some(701),
                    &[(Right::Call, 6400.0)]
                ),
                target(
                    DepotKey::Symbol("QQQ".into()),
                    "QQQ",
                    None,
                    &[(Right::Put, 480.0)]
                ),
                target(DepotKey::Symbol("SPX".into()), "SPX", Some(416_904), &[]),
                target(
                    DepotKey::Symbol("SPY".into()),
                    "SPY",
                    Some(756_733),
                    &[(Right::Put, 540.0), (Right::Call, 600.0)]
                ),
                target(DepotKey::Contract(500), "VX", Some(500), &[]),
            ]
        );
    }

    #[test]
    fn the_same_short_strike_in_two_expiries_counts_once() {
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
        assert_eq!(targets[0].shorts, [(Right::Put, 540.0)]);
        assert!(depot_targets(&[]).is_empty());
    }

    #[test]
    fn the_nearest_short_strike_and_its_distance() {
        // Wie im Chart: Put 540 bei 563,70 ist 4,2 % darunter.
        let shorts = [(Right::Put, 540.0), (Right::Call, 600.0)];
        let d = nearest_short(&shorts, 563.7).unwrap();
        assert_eq!(d.right, Right::Put);
        assert!((d.distance - (540.0 - 563.7) / 563.7).abs() < 1e-12);
        assert_eq!(d.text, "P -4.2%");
        assert!(!d.alert);
        // Der Kurs steigt: Jetzt ist der Call näher.
        let d = nearest_short(&shorts, 582.0).unwrap();
        assert_eq!(
            (d.right, d.text.as_str(), d.alert),
            (Right::Call, "C +3.1%", false)
        );
        // Ohne gültigen Kurs oder ohne Strikes nichts.
        for last in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(nearest_short(&shorts, last), None, "{last}");
        }
        assert_eq!(nearest_short(&[], 100.0), None);
        assert_eq!(nearest_short(&[(Right::Put, f64::NAN)], 100.0), None);
    }

    #[test]
    fn short_strikes_close_to_the_price_or_in_the_money_alert() {
        let one = |right, strike| {
            let d = nearest_short(&[(right, strike)], 100.0).unwrap();
            (d.text, d.alert)
        };
        // Put: höchstens 3 % unter dem Kurs oder darüber.
        assert_eq!(one(Right::Put, 96.9), ("P -3.1%".to_owned(), false));
        assert_eq!(one(Right::Put, 97.0), ("P -3.0%".to_owned(), true));
        assert_eq!(one(Right::Put, 99.0), ("P -1.0%".to_owned(), true));
        assert_eq!(one(Right::Put, 100.0), ("P 0.0%".to_owned(), true));
        assert_eq!(one(Right::Put, 105.0), ("P +5.0%".to_owned(), true));
        // Call spiegelbildlich.
        assert_eq!(one(Right::Call, 103.1), ("C +3.1%".to_owned(), false));
        assert_eq!(one(Right::Call, 103.0), ("C +3.0%".to_owned(), true));
        assert_eq!(one(Right::Call, 95.0), ("C -5.0%".to_owned(), true));
        // Text und Hervorhebung passen zusammen: 3,04 % zeigt „-3.0%“ und
        // ist hervorgehoben, 3,05 % zeigt „-3.1%“ und ist es nicht.
        assert_eq!(one(Right::Put, 96.96), ("P -3.0%".to_owned(), true));
        assert_eq!(one(Right::Put, 96.94), ("P -3.1%".to_owned(), false));
        assert_eq!(ALERT_DISTANCE, 0.03);
    }

    #[test]
    fn a_short_in_the_money_wins_over_a_nearer_one_outside() {
        // Put 105 liegt 5 % im Geld, Call 104 4 % außerhalb: Dem Betrag
        // nach ist der Call näher, gefährlich ist der Put.
        let d = nearest_short(&[(Right::Call, 104.0), (Right::Put, 105.0)], 100.0).unwrap();
        assert_eq!(
            (d.right, d.text.as_str(), d.alert),
            (Right::Put, "P +5.0%", true)
        );
        // Gleich weit: der erste.
        let d = nearest_short(&[(Right::Put, 98.0), (Right::Call, 102.0)], 100.0).unwrap();
        assert_eq!(d.right, Right::Put);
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
