//! Optionen im Chart des Basiswerts (Paket „Options-Vorteil“): laufende
//! Kennzahlen an den Positionslinien, erwartete Bewegung bis zum Verfall,
//! Verfallsmarke in der Zeit und Auszahlungsprofil am rechten Rand.
//!
//! - [`OptionGreeks`] spiegelt die Kennzahlen, die die TWS je Option meldet;
//!   der Kern hängt nicht vom IB-Adapter ab. Preise gelten je Einheit des
//!   Basiswerts ohne Multiplikator, die implizite Volatilität als Anteil je
//!   Jahr (0.18 = 18 %).
//! - [`position_pnl`]: Gewinn oder Verlust einer Position zum Preis `mark`
//!   je Einheit.
//! - [`expected_move`]: erwartete Bewegung `Kurs · IV · √(Tage / 365)` in
//!   Kalendertagen, mindestens ein Tag; [`sigma_distance`] ist der Abstand
//!   eines Strikes in diesen Einheiten.
//! - [`payoff_at_expiry`]: Gewinn oder Verlust aller Beine bei einem Kurs am
//!   Verfall. Alle Beine gelten zum selben Kurs, auch bei verschiedenen
//!   Verfällen; den Zeitwert späterer Beine kennt das Profil nicht.
//! - [`option_overlay`] wählt für einen Chart Verfälle, erwartete Bewegungen
//!   und Beine. [`expected_move_lines`] macht daraus gestrichelte
//!   Preislinien, [`option_decor`] die Verfallsmarken ([`expiry_index`]) und
//!   das Profil für [`crate::chart::chart_scene`] ([`OptionDecor`]). Das
//!   Profil gibt es nur, wenn alle Beine bekannt sind und zum selben Kurs
//!   abrechnen (ein Verfall, eine Handelsklasse, keine offene Option, die
//!   dazugehören könnte).

use std::collections::HashMap;

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};

use crate::bar::{Bar, BarSize};
use crate::chart::{BarContext, ChartLayout, monday_of};
use crate::geometry::{Direction, Fill, Ink, Label, Overlay, Scene, Stroke, TextStyle};
use crate::holdings::{
    Holding, HoldingKind, OptionTerms, Right, belongs_to, expiry_text, may_belong_to,
};
use crate::hours::MarketHours;
use crate::instrument::{Instrument, InstrumentKind};
use crate::price_format::PriceFormat;
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL, LineKind, PriceLine};
use crate::text::TextMetrics;
use crate::view::{PlotRect, Viewport};

/// Breite des Auszahlungsprofils links an der Preisachse in logischen
/// Pixeln.
pub const PAYOFF_WIDTH_LOGICAL: f64 = 36.0;
/// Höhe einer Zeile des Profils in physischen Pixeln: je Zeile ein Wert.
pub const PAYOFF_ROW_PX: i64 = 2;
/// Deckkraft der Füllungen des Profils.
pub const PAYOFF_ALPHA: u8 = 90;
/// Deckkraft der Verfallslinie.
pub const EXPIRY_ALPHA: u8 = 140;
/// Höchstens so viele Verfälle bekommen eine erwartete Bewegung.
pub const MAX_EXPECTED_MOVES: usize = 2;
/// Kalendertage je Jahr für die erwartete Bewegung.
const DAYS_PER_YEAR: f64 = 365.0;

/// Kennzahlen einer Option, wie die TWS sie meldet (Spiegel des IB-Adapters).
/// Preise je Einheit des Basiswerts, ohne Multiplikator.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OptionGreeks {
    pub con_id: i64,
    /// Implizite Volatilität als Anteil je Jahr (0.18 = 18 %).
    pub implied_vol: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    /// Wertverlust je Tag.
    pub theta: Option<f64>,
    /// Preis der Option laut Modell der TWS.
    pub model_price: Option<f64>,
    /// Kurs des Basiswerts, mit dem die TWS gerechnet hat.
    pub underlying_price: Option<f64>,
    /// Geld; 0 heißt: kein Käufer.
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    /// Die TWS liefert verzögerte Kurse.
    pub delayed: bool,
    /// Die Werte können alt sein (keine Verbindung, kein laufendes Abo,
    /// Kursfarm gestört).
    pub stale: bool,
}

/// Positiv und endlich.
fn positive(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x > 0.0)
}

impl OptionGreeks {
    /// Preis je Einheit: die Mitte aus Geld und Brief, wenn beide positiv
    /// sind und der Brief nicht unter dem Geld liegt; sonst der Modellpreis
    /// (auch 0 für eine wertlose Option), sonst der letzte Kurs (positiv).
    /// Nie ein nicht endlicher Wert.
    pub fn mark(&self) -> Option<f64> {
        if let (Some(bid), Some(ask)) = (positive(self.bid), positive(self.ask))
            && ask >= bid
        {
            // Halbiert vor der Summe: kein Überlauf nahe f64::MAX.
            return Some(bid / 2.0 + ask / 2.0);
        }
        self.model_price
            .filter(|m| m.is_finite() && *m >= 0.0)
            .or_else(|| positive(self.last))
    }

    /// Implizite Volatilität, wenn bekannt, positiv und endlich.
    pub fn iv(&self) -> Option<f64> {
        positive(self.implied_vol)
    }

    /// Was davon im Bild steht: verzögert, Delta, IV und Preis
    /// ([`OptionGreeks::mark`]); `None` bei veralteten Werten, die nichts
    /// zeigen ([`crate::holdings::position_lines_with`], [`option_overlay`]).
    fn drawn(&self) -> Option<Drawn> {
        (!self.stale).then(|| Drawn {
            delayed: self.delayed,
            delta: self.delta.filter(|d| d.is_finite()),
            iv: self.iv(),
            mark: self.mark(),
        })
    }
}

/// Gezeichnete Werte einer Option ([`OptionGreeks::drawn`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drawn {
    delayed: bool,
    delta: Option<f64>,
    iv: Option<f64>,
    mark: Option<f64>,
}

/// conIds (aufsteigend), deren gezeichnete Werte sich von `old` zu `new`
/// geändert haben: verzögert, Delta, IV, Preis, veraltet. Gamma, Theta und
/// der Kurs des Basiswerts stehen nicht im Bild und zählen nicht; eine
/// fehlende Option zeigt so wenig wie eine veraltete.
pub fn drawn_changes(
    old: &HashMap<i64, OptionGreeks>,
    new: &HashMap<i64, OptionGreeks>,
) -> Vec<i64> {
    let drawn = |m: &HashMap<i64, OptionGreeks>, id: &i64| m.get(id).and_then(OptionGreeks::drawn);
    let mut out: Vec<i64> = old
        .keys()
        .chain(new.keys())
        .filter(|id| drawn(old, id) != drawn(new, id))
        .copied()
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Zeigt der Chart von `chart` eine der Optionen `changed` (conIds), also
/// eine Position in `holdings`, die dorthin gehört ([`belongs_to`])?
pub fn affects_chart(changed: &[i64], holdings: &[Holding], chart: &Instrument) -> bool {
    holdings
        .iter()
        .any(|h| changed.contains(&h.con_id) && belongs_to(h, chart))
}

/// Gewinn oder Verlust der Position `h` zum Preis `mark` je Einheit:
/// `Stückzahl · (mark · Multiplikator − Einstand)`; IB meldet den Einstand
/// bei Derivaten schon mal Multiplikator. `None` ohne bekannten
/// Multiplikator ([`Holding::knows_multiplier`]) oder bei nicht endlichem
/// Ergebnis.
pub fn position_pnl(h: &Holding, mark: f64) -> Option<f64> {
    if !h.knows_multiplier() {
        return None;
    }
    let pnl = h.quantity * (mark * h.multiplier - h.avg_cost);
    pnl.is_finite().then_some(pnl)
}

/// Erwartete Bewegung (eine Standardabweichung) bis zum Verfall:
/// `price · iv · √(max(days, 1) / 365)`, `days` in Kalendertagen. `None`
/// bei nicht positivem oder nicht endlichem Kurs oder IV.
pub fn expected_move(price: f64, iv: f64, days: f64) -> Option<f64> {
    let valid = |v: f64| v.is_finite() && v > 0.0;
    if !valid(price) || !valid(iv) {
        return None;
    }
    // `max` übergeht NaN: dann gilt ein Tag.
    let m = price * iv * (days.max(1.0) / DAYS_PER_YEAR).sqrt();
    m.is_finite().then_some(m)
}

/// Abstand des Strikes vom Kurs in erwarteten Bewegungen
/// ([`expected_move`]): `|strike − price| / expected_move(price, iv, days)`.
pub fn sigma_distance(strike: f64, price: f64, iv: f64, days: f64) -> Option<f64> {
    let m = expected_move(price, iv, days)?;
    let d = (strike - price).abs() / m;
    d.is_finite().then_some(d)
}

/// Innerer Wert einer Option je Einheit beim Kurs `s`.
fn intrinsic(o: OptionTerms, s: f64) -> f64 {
    match o.right {
        Right::Put => (o.strike - s).max(0.0),
        Right::Call => (s - o.strike).max(0.0),
    }
}

/// Gewinn oder Verlust aller Beine beim Kurs `s` am Verfall:
/// - Optionen: `Stückzahl · (innerer Wert(s) · Multiplikator − Einstand)`;
/// - Aktien, Futures, Indizes: `Stückzahl · (s − Einstand je Einheit) ·
///   Multiplikator` (Aktien mit Multiplikator 1).
///
/// Lässt sich ein Bein nicht bewerten (Multiplikator unbekannt, Werte nicht
/// endlich, Option ohne Angaben), ist das ganze Profil `None`: Ein Teil des
/// Depots als Ganzes gezeigt, etwa ein Put-Spread ohne sein gekauftes Bein,
/// führte in die Irre. Ohne Beine ebenfalls `None`.
pub fn payoff_at_expiry(legs: &[&Holding], s: f64) -> Option<f64> {
    if !s.is_finite() {
        return None;
    }
    let mut total: Option<f64> = None;
    for h in legs {
        if !h.knows_multiplier() || !h.quantity.is_finite() {
            return None;
        }
        let value = match (h.kind, h.option) {
            (HoldingKind::Option | HoldingKind::FutureOption, Some(o)) if o.strike.is_finite() => {
                h.quantity * (intrinsic(o, s) * h.multiplier - h.avg_cost)
            }
            (HoldingKind::Stock | HoldingKind::Future | HoldingKind::Index, None) => {
                h.quantity * (s - h.unit_cost()?) * h.multiplier
            }
            _ => return None,
        };
        if !value.is_finite() {
            return None;
        }
        total = Some(total.unwrap_or(0.0) + value);
    }
    total.filter(|t| t.is_finite())
}

/// Erwartete Bewegung bis zu einem Verfall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpectedMove {
    pub expiry: Date,
    /// Kalendertage von heute bis zum Verfall.
    pub days: i64,
    /// Mitte: der letzte Kurs.
    pub center: f64,
    /// Eine Standardabweichung ([`expected_move`]).
    pub half_width: f64,
    /// Die verwendete implizite Volatilität.
    pub iv: f64,
    /// Die IV stammt aus verzögerten Kursen.
    pub delayed: bool,
}

/// Was die Optionen eines Charts zeigen ([`option_overlay`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OptionOverlay {
    /// Erwartete Bewegungen der nächsten Verfälle, aufsteigend.
    pub expected: Vec<ExpectedMove>,
    /// Verschiedene Verfälle der Optionen ab heute, aufsteigend.
    pub expiries: Vec<Date>,
    /// Alle Positionen dieses Charts (für das Profil).
    pub legs: Vec<Holding>,
    /// Mindestens eine Option ohne bekannten Basiswert könnte in diesen
    /// Chart gehören ([`crate::holdings::may_belong_to`]): Dann fehlt
    /// womöglich ein Bein in `legs`, und [`option_decor`] hält das Profil
    /// zurück.
    pub pending: bool,
    /// Art des Charts, also des Basiswerts der Optionen (bei VIX-Optionen
    /// im VX-Future: Future). Sie bestimmt, wie sicher die Lieferung einer
    /// Option bewertbar ist ([`option_decor`]); `None` = unbekannt, dann
    /// kein Profil mit Optionen auf Aktien oder Indizes.
    pub chart_kind: Option<InstrumentKind>,
}

/// Optionen im Chart von `chart`: nur Positionen, die dorthin gehören
/// ([`belongs_to`], dieselbe Regel wie für die Positionslinien).
/// - `expiries`: verschiedene Verfälle der Optionen, aufsteigend, nur ab
///   `today`.
/// - `expected`: je Verfall der nächsten [`MAX_EXPECTED_MOVES`] eine
///   erwartete Bewegung um `last` aus der IV der gehaltenen Option dieses
///   Verfalls mit bekannter, nicht veralteter IV, deren Strike `last` am
///   nächsten liegt (bei Gleichstand die erste). Fehlt für einen dieser
///   Verfälle eine IV, fällt nur er weg; ohne `last` gibt es keine.
/// - `legs`: alle Positionen dieses Charts.
/// - `pending`: eine noch nicht aufgelöste Option könnte dazugehören
///   ([`crate::holdings::may_belong_to`]).
pub fn option_overlay(
    chart: &Instrument,
    holdings: &[Holding],
    greeks: &HashMap<i64, OptionGreeks>,
    last: Option<f64>,
    today: Date,
) -> OptionOverlay {
    let legs: Vec<Holding> = holdings
        .iter()
        .filter(|h| belongs_to(h, chart))
        .cloned()
        .collect();
    let mut expiries: Vec<Date> = legs
        .iter()
        .filter_map(|h| h.option.map(|o| o.expiry))
        .filter(|e| *e >= today)
        .collect();
    expiries.sort_unstable();
    expiries.dedup();
    let mut expected = Vec::new();
    if let Some(last) = positive(last) {
        for &expiry in expiries.iter().take(MAX_EXPECTED_MOVES) {
            let mut best: Option<(f64, f64, bool)> = None;
            for h in &legs {
                let Some(o) = h
                    .option
                    .filter(|o| o.expiry == expiry && o.strike.is_finite())
                else {
                    continue;
                };
                let Some((iv, delayed)) = greeks
                    .get(&h.con_id)
                    .filter(|g| !g.stale)
                    .and_then(|g| g.iv().map(|iv| (iv, g.delayed)))
                else {
                    continue;
                };
                let d = (o.strike - last).abs();
                if best.is_none_or(|(b, _, _)| d < b) {
                    best = Some((d, iv, delayed));
                }
            }
            let Some((_, iv, delayed)) = best else {
                continue;
            };
            let days = i64::from((expiry - today).get_days());
            if let Some(half_width) = expected_move(last, iv, days as f64) {
                expected.push(ExpectedMove {
                    expiry,
                    days,
                    center: last,
                    half_width,
                    iv,
                    delayed,
                });
            }
        }
    }
    OptionOverlay {
        expected,
        expiries,
        legs,
        pending: holdings.iter().any(|h| may_belong_to(h, chart)),
        chart_kind: Some(chart.kind),
    }
}

/// Kennzahlen an der Strike-Linie einer Option (für
/// [`crate::holdings::position_lines_with`]): `Δ -0.23` (Delta je Kontrakt,
/// zwei Stellen), `1.3σ` (Abstand des Strikes von `last` bis zum Verfall in
/// `days` Kalendertagen aus der IV dieser Option, eine Stelle) und
/// `GuV +412` (ganze Einheiten mit Vorzeichen, nur mit [`OptionGreeks::mark`]
/// und bekanntem Multiplikator). Fehlt ein Wert, fällt nur er weg. Bei
/// verzögerten Kursen ([`OptionGreeks::delayed`]) beginnt der erste Teil mit
/// `verz. `: Die Fläche kürzt Linientexte von hinten um ganze Teile, und
/// der Hinweis bleibt so bei jeder Kennzahl, die übrig bleibt.
pub(crate) fn figure_parts(
    h: &Holding,
    o: OptionTerms,
    g: &OptionGreeks,
    last: Option<f64>,
    days: i64,
) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(delta) = g.delta.filter(|d| d.is_finite()) {
        parts.push(format!("Δ {}", no_negative_zero(format!("{delta:.2}"))));
    }
    if let (Some(last), Some(iv)) = (last, g.iv())
        && let Some(sigma) = sigma_distance(o.strike, last, iv, days as f64)
    {
        parts.push(format!("{sigma:.1}σ"));
    }
    if let Some(pnl) = g.mark().and_then(|m| position_pnl(h, m)) {
        let units = pnl.round();
        let text = if units == 0.0 {
            "0".to_owned()
        } else {
            format!("{units:+.0}")
        };
        parts.push(format!("GuV {text}"));
    }
    if g.delayed
        && let Some(first) = parts.first_mut()
    {
        first.insert_str(0, "verz. ");
    }
    parts
}

/// `-0.00` wird `0.00`.
fn no_negative_zero(text: String) -> String {
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// Erwartete Bewegungen als Preislinien: je [`ExpectedMove`] zwei
/// gestrichelte Linien bei `center ± half_width`, Texte `+1σ 19.12. ·
/// ±4.21` und `−1σ 19.12.` (Verfall wie an den Positionslinien, Breite im
/// Preisformat des Charts). Aus verzögerter IV steht `verz.` im ersten Teil
/// beider Linien (`+1σ 19.12. verz. · ±4.21`, `−1σ 19.12. verz.`): Beide
/// Linien liegen dann an verzögerten Werten, und der erste Teil bleibt auch
/// in einer schmalen Fläche stehen. Gestrichelt verlieren sie in
/// [`crate::price_lines::plain_lines`] ihren Text: Im Raster steht nur die
/// Linie mit dem Preis an der Achse. Deshalb fehlen mit `plain` (Raster)
/// verzögerte Bänder ganz: Ohne Text sähe ein verzögertes Band aus wie ein
/// frisches.
pub fn expected_move_lines(
    overlay: &OptionOverlay,
    format: PriceFormat,
    plain: bool,
) -> Vec<PriceLine> {
    let mut out = Vec::new();
    for m in overlay.expected.iter().filter(|m| !(plain && m.delayed)) {
        let (up, down) = (m.center + m.half_width, m.center - m.half_width);
        if !(up.is_finite() && down.is_finite() && m.half_width > 0.0) {
            continue;
        }
        // Heute ist der Verfall minus die Tage bis dahin (für das Jahr im
        // Datum).
        let today = jiff::Span::new()
            .try_days(m.days)
            .ok()
            .and_then(|span| m.expiry.checked_sub(span).ok())
            .unwrap_or(m.expiry);
        let date = expiry_text(m.expiry, today);
        let delayed = if m.delayed { " verz." } else { "" };
        out.push(PriceLine {
            price: up,
            kind: LineKind::ExpectedMove,
            text: format!("+1σ {date}{delayed} · ±{}", format.text(m.half_width)),
            dashed: true,
        });
        out.push(PriceLine {
            price: down,
            kind: LineKind::ExpectedMove,
            text: format!("−1σ {date}{delayed}"),
            dashed: true,
        });
    }
    out
}

/// Kerzen ab `from` (Ende der letzten Kerze oder Beginn einer Sitzung), die
/// vor `to` beginnen, in einer Sitzung, die nicht vor `to` endet: Die erste
/// beginnt bei `from`, weitere an jeder Rastergrenze `phase + k · step`
/// danach. Endet `to` mitten in einer Kerze, zählt sie ganz: Die Marke
/// steht in der Kerze, die `to` enthält, wie bei Kerzen, die es schon gibt
/// ([`expiry_index_closing`]). Ohne Schleife je Kerze. 0, wenn `to` nicht
/// nach `from` liegt oder `step` nicht positiv ist.
fn slots_until(from: i64, to: i64, step: i64, phase: i64) -> i64 {
    if to <= from || step <= 0 {
        return 0;
    }
    // Rastergrenzen bis einschließlich `t`, bis auf eine feste Zahl.
    let grid = |t: i64| t.saturating_sub(phase).div_euclid(step);
    // Die erste Kerze und je Rastergrenze in (from, to) eine weitere.
    1 + grid(to - 1) - grid(from)
}

/// Erster und letzter Tag in `zone`, den `hours` von Mitternacht bis
/// Mitternacht abdeckt; `None`, wenn es keinen solchen Tag gibt.
fn covered_dates(hours: &MarketHours, zone: &jiff::tz::TimeZone) -> Option<(Date, Date)> {
    let (lo, hi) = hours.covered();
    let start_of = |d: Date| {
        d.to_zoned_datetime(zone.clone())
            .ok()
            .map(|z| z.timestamp().as_second())
    };
    let date_of = |t: i64| {
        Timestamp::from_second(t)
            .ok()
            .map(|ts| zone.to_datetime(ts).date())
    };
    let mut first = date_of(lo)?;
    if start_of(first)? < lo {
        first = first.tomorrow().ok()?;
    }
    let mut last = date_of(hi.checked_sub(1)?)?;
    if start_of(last.tomorrow().ok()?)? > hi {
        last = last.yesterday().ok()?;
    }
    (first <= last).then_some((first, last))
}

/// Handelstage nach `from` bis einschließlich `to`: Tage, die `ctx.hours`
/// ganz abdeckt ([`covered_dates`]), zählen nur, wenn eine Sitzung zu
/// ihnen gehört; Tage davor und danach zählen von Montag bis Freitag
/// ([`weekdays_after`]). Eine Sitzung (aneinanderstoßende Teile als eine,
/// [`MarketHours::merged_sessions`]) gehört zu ihrem Handelstag wie im
/// Chart ([`crate::chart::session_trading_date`]): dem Tag ihres Endes,
/// eine Nachtsitzung bis Samstag früh dem Montag. Reichen Teile ohne Pause
/// über mehr als einen Tag, zählt jeder Teil für den Tag, an dem er endet.
/// Genau gezählt wird nur das abgedeckte Stück, einmal je Sitzung des
/// Plans: Ein Verfall in Jahren kostet so viel wie einer in Tagen.
fn trading_days_after(from: Date, to: Date, ctx: &BarContext<'_>) -> i64 {
    let plan = ctx
        .hours
        .and_then(|h| Some((h, covered_dates(h, ctx.zone)?, ctx.zone)));
    let Some((hours, (first, last), zone)) = plan else {
        return weekdays_after(from, to);
    };
    let Ok(before) = first.yesterday() else {
        return weekdays_after(from, to);
    };
    // (from, to] in drei Stücke: vor dem Plan, im Plan (lo, hi], danach.
    let mut count = weekdays_after(from, to.min(before)) + weekdays_after(from.max(last), to);
    let (lo, hi) = (from.max(before), to.min(last));
    if lo < hi {
        let date_of = |t: i64| {
            Timestamp::from_second(t)
                .ok()
                .map(|ts| zone.to_datetime(ts).date())
        };
        let parts = hours.sessions();
        let mut days: Vec<Date> = Vec::new();
        for (start, end) in hours.merged_sessions() {
            match crate::chart::session_trading_date(start, end, zone) {
                Some(day) => days.push(day),
                None => days.extend(
                    parts
                        .iter()
                        .filter(|&&(s, e)| start <= s && e <= end)
                        .filter_map(|&(_, e)| date_of(e - 1)),
                ),
            }
        }
        days.retain(|d| lo < *d && *d <= hi);
        days.sort_unstable();
        days.dedup();
        count += days.len() as i64;
    }
    count
}

/// Zahl der Werktage (Montag bis Freitag) nach `from` bis einschließlich
/// `to`; 0, wenn `to` nicht nach `from` liegt.
fn weekdays_after(from: Date, to: Date) -> i64 {
    let days = i64::from((to - from).get_days());
    if days <= 0 {
        return 0;
    }
    let mut count = days / 7 * 5;
    let mut day = from.weekday();
    for _ in 0..days % 7 {
        day = day.next();
        if !matches!(day, Weekday::Saturday | Weekday::Sunday) {
            count += 1;
        }
    }
    count
}

/// Gedachter Kerzenindex des Verfalls `expiry` (die Kerze mit diesem Index
/// ist die des Verfallstags bzw. die, mit der seine letzte Sitzung endet;
/// ihre Mitte liegt bei `view.index_to_x(index + 0.5)`):
/// - `1D`: letzter Index plus die Werktage (Mo–Fr) nach dem Datum der
///   letzten Kerze bis einschließlich Verfall; Feiertage zählen mit.
/// - `1W`: letzter Index plus die Wochen zwischen den Montagen.
/// - Intraday: nur, wenn `ctx.hours` den Verfallstag und die ganze Zeit vom
///   Ende der letzten Kerze bis zum Schluss abdeckt: letzter Index plus die
///   Kerzen bis zur Kerze, die das Ende der letzten Sitzung am Verfallstag
///   (in `ctx.zone`) enthält; sonst `None`.
///
/// Liegt der Verfall im Bereich der Kerzen (heute), der Index der passenden
/// Kerze (intraday die, die den Schluss enthält); ohne passende Kerze
/// `None`.
pub fn expiry_index(bars: &[Bar], ctx: &BarContext<'_>, expiry: Date) -> Option<f64> {
    expiry_index_closing(bars, ctx, expiry, ctx.hours)
}

/// Wie [`expiry_index`], aber intraday endet der Verfallstag mit der
/// letzten Sitzung aus `close_hours` (etwa den regulären Handelszeiten,
/// wenn der Chart Vor- und Nachbörse zeigt: Aktienoptionen verfallen mit
/// dem regulären Schluss). Gezählt wird weiter in den Sitzungen von
/// `ctx.hours`. Ohne `close_hours` keine Marke unter einem Tag: Die
/// Abrechnung ist dann nicht bekannt (etwa morgens abgerechnete Index- oder
/// Futures-Optionen).
///
/// Zählen: `1D` in Handelstagen laut `ctx.hours`, wo die Zeiten den Tag
/// abdecken (Feiertage zählen nicht), sonst Montag bis Freitag; unter
/// einem Tag in Kerzen des IB-Rasters je Sitzung (die erste Kerze beginnt
/// mit der Sitzung, weitere an den Rastergrenzen der Reihe, die letzte
/// endet mit der Sitzung). Aneinanderstoßende Teile wie `0400-0930,
/// 0930-1600` sind eine Sitzung ([`MarketHours::merged_sessions`]), wie
/// beim Kerzenende im Chart ([`crate::chart::bar_end_time`]).
///
/// Die Marke steht in der Kerze, die den Schluss enthält: Endet der
/// reguläre Handel mitten in einer Kerze (13:00 in 12:00–16:00), ist es
/// diese Kerze, in der Zukunft gezählt wie in den Kerzen, die es schon gibt.
///
/// Intraday nur, wenn `ctx.hours` die ganze Zeit vom Ende der letzten Kerze
/// bis zum Schluss abdeckt: Fehlt dazwischen ein Tag (Kerzen aus dem Cache
/// bis Freitag, Plan ab Dienstag), stünde die Marke um seine Kerzen zu
/// früh. Liegen die Kerzen vor dem Anfang des Plans, gibt es deshalb erst
/// eine Marke, wenn der Plan sie erreicht.
pub fn expiry_index_closing(
    bars: &[Bar],
    ctx: &BarContext<'_>,
    expiry: Date,
    close_hours: Option<&MarketHours>,
) -> Option<f64> {
    let last = bars.len().checked_sub(1)?;
    let date_of = |t: i64| {
        Timestamp::from_second(t)
            .ok()
            .map(|ts| ctx.zone.to_datetime(ts).date())
    };
    match ctx.bar_size {
        BarSize::D1 => {
            let last_date = date_of(bars[last].time)?;
            if expiry > last_date {
                return Some((last as i64 + trading_days_after(last_date, expiry, ctx)) as f64);
            }
            let i = bars.partition_point(|b| date_of(b.time).is_some_and(|d| d < expiry));
            (bars.get(i).and_then(|b| date_of(b.time)) == Some(expiry)).then_some(i as f64)
        }
        BarSize::W1 => {
            let monday = |t: i64| date_of(t).and_then(monday_of);
            let last_monday = monday(bars[last].time)?;
            let target = monday_of(expiry)?;
            if target > last_monday {
                let weeks = i64::from((target - last_monday).get_days()) / 7;
                return Some((last as i64 + weeks) as f64);
            }
            let i = bars.partition_point(|b| monday(b.time).is_some_and(|m| m < target));
            (bars.get(i).and_then(|b| monday(b.time)) == Some(target)).then_some(i as f64)
        }
        _ => {
            let hours = ctx.hours?;
            let closing = close_hours?;
            let day_start = expiry
                .to_zoned_datetime(ctx.zone.clone())
                .ok()?
                .timestamp()
                .as_second();
            let day_end = expiry
                .tomorrow()
                .ok()?
                .to_zoned_datetime(ctx.zone.clone())
                .ok()?
                .timestamp()
                .as_second();
            let covered = |h: &MarketHours| h.is_covered(day_start) && h.is_covered(day_end - 1);
            if !(covered(hours) && covered(closing)) {
                return None;
            }
            // Ende der letzten Sitzung, die am Verfallstag endet; eine
            // Sitzung bis 24:00 zählt zu dem Tag, an dem sie lief.
            let close = closing
                .merged_sessions()
                .iter()
                .map(|&(_, end)| end)
                .filter(|&end| date_of(end - 1) == Some(expiry))
                .max()?;
            let step = ctx.bar_size.seconds();
            let last_end = crate::chart::bar_end_time(bars, bars[last].time, ctx)
                .unwrap_or_else(|| bars[last].time.saturating_add(step));
            if close <= last_end {
                // Die Kerze, die den Schluss enthält (bzw. mit ihm endet).
                // Fehlt sie (kein Handel kurz vor dem Schluss, danach
                // Nachbörse), endet die letzte Kerze davor vor dem Schluss:
                // dann keine Marke.
                let i = bars.partition_point(|b| b.time < close).checked_sub(1)?;
                let end = crate::chart::bar_end_time(bars, bars[i].time, ctx)?;
                return (close <= end).then_some(i as f64);
            }
            // Gezählt wird nur, was der Plan von der letzten Kerze bis zum
            // Schluss abdeckt; `covered` ist ein Zeitraum ohne Lücke.
            if !(hours.is_covered(last_end) && hours.is_covered(close - 1)) {
                return None;
            }
            // Dasselbe Raster wie beim Kerzenende im Chart, auch mit nur
            // einer Kerze (US-Aktien: Raster von IB in UTC).
            let phase = crate::chart::bar_grid_phase(bars, bars[last].time, ctx).flatten();
            let slots: i64 = hours
                .merged_sessions()
                .iter()
                .map(|&(start, end)| {
                    let from = start.max(last_end);
                    slots_until(from, end.min(close), step, phase.unwrap_or(start))
                })
                .sum();
            Some(last as f64 + slots as f64)
        }
    }
}

/// Was [`crate::chart::chart_scene`] für die Optionen eines Charts zeichnet
/// ([`crate::chart::Decor::options`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OptionDecor {
    /// Verfälle als gedachter Kerzenindex ([`expiry_index`]) und Text, etwa
    /// `Verfall 19.12.`.
    pub expiries: Vec<(f64, String)>,
    /// Beine des Auszahlungsprofils; leer = kein Profil.
    pub legs: Vec<Holding>,
}

/// Verfallsmarken und Profil aus `overlay` für die Kerzen `bars`: je Verfall
/// mit bekanntem Index ([`expiry_index`]) eine Marke `Verfall 19.12.` (in
/// einem anderen Jahr als `today` mit Jahr), dazu die Beine des Profils,
/// wenn es eines gibt ([`shows_profile`]).
pub fn option_decor(
    overlay: &OptionOverlay,
    bars: &[Bar],
    ctx: &BarContext<'_>,
    close_hours: Option<&MarketHours>,
    today: Date,
) -> OptionDecor {
    OptionDecor {
        expiries: overlay
            .expiries
            .iter()
            .filter_map(|&e| {
                expiry_index_closing(bars, ctx, e, close_hours)
                    .map(|i| (i, format!("Verfall {}", expiry_text(e, today))))
            })
            .collect(),
        legs: if shows_profile(overlay, today) {
            overlay.legs.clone()
        } else {
            Vec::new()
        },
    }
}

/// Zeigt der Chart ein Auszahlungsprofil aus `overlay.legs`? Nur, wenn es
/// alle Beine sicher kennt und alle zum selben Kurs abrechnen:
/// - mindestens eine Option: reine Aktien- oder Futures-Positionen ergäben
///   nur eine gerade Linie;
/// - keine noch nicht aufgelöste Option könnte dazugehören
///   ([`OptionOverlay::pending`]): Sonst zeigte etwa ein Put-Spread, dessen
///   gekauftes Bein noch fehlt, einen nackten Put;
/// - kein Bein ist unlesbar ([`Holding::unreadable`]);
/// - alle Optionen verfallen am selben Tag, und der liegt nicht vor
///   `today`: Am ersten Verfall hätten spätere Optionen noch Zeitwert, den
///   das Profil nicht kennt (ein Kalender-Spread sähe aus wie ein fester
///   Verlust); eine abgelaufene Option, die übers Wochenende noch im
///   Positionsstand steht, hat kein Profil mehr;
/// - die Lieferung jeder Option ist sicher bewertbar ([`deliverable_known`]);
/// - eine Option allein, oder alle Optionen mit derselben bekannten,
///   nicht leeren Handelsklasse ([`Holding::trading_class`]): Derselbe Tag
///   heißt nicht derselbe Abrechnungskurs (`SPX` morgens, `SPXW` abends);
///   gegenläufige Beine höben sich sonst nur scheinbar auf. Mehrere
///   Optionen ohne Klasse gelten auch bei Aktien nicht als sicher: Nach
///   Kapitalmaßnahmen angepasste Optionen verfallen am selben Tag mit
///   anderem Gegenwert, erkennbar nur an ihrer Klasse.
///
/// Aktien und Futures im Chart rechnen zum Kurs selbst ab; für sie gilt
/// keine Klasse.
fn shows_profile(overlay: &OptionOverlay, today: Date) -> bool {
    if overlay.pending || overlay.legs.iter().any(Holding::unreadable) {
        return false;
    }
    let options: Vec<(&Holding, OptionTerms)> = overlay
        .legs
        .iter()
        .filter_map(|h| h.option.map(|o| (h, o)))
        .collect();
    let Some(&(first, terms)) = options.first() else {
        return false;
    };
    if terms.expiry < today || options.iter().any(|(_, o)| o.expiry != terms.expiry) {
        return false;
    }
    if !options
        .iter()
        .all(|(h, _)| deliverable_known(h, overlay.chart_kind))
    {
        return false;
    }
    options.len() == 1
        || known_class(first)
            .is_some_and(|c| options.iter().all(|(h, _)| known_class(h) == Some(c)))
}

/// Ist die Lieferung der Option `h` im Chart der Art `chart` sicher
/// bewertbar, also innerer Wert mal Multiplikator?
/// - Optionen auf Futures (ein Future je Kontrakt) sowie Index-Optionen
///   (Barausgleich mal Multiplikator; VIX-Optionen im VX-Future): ja.
/// - Optionen auf Aktien und ETFs nur mit Multiplikator 100 und einer
///   Handelsklasse gleich dem Symbol des Basiswerts (ohne Leerzeichen und
///   Punkte, Groß- und Kleinschreibung egal): Nach Kapitalmaßnahmen wie
///   einem Reverse-Split bleibt der Multiplikator 100, geliefert werden
///   aber etwa 10 Aktien; solche angepassten Serien tragen eine andere
///   Klasse (oft mit Ziffer). Ohne Klasse ist das nicht zu erkennen.
/// - Art des Charts unbekannt: nein.
fn deliverable_known(h: &Holding, chart: Option<InstrumentKind>) -> bool {
    let root = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect()
    };
    match (h.kind, chart) {
        (HoldingKind::FutureOption, _) => true,
        (HoldingKind::Option, Some(InstrumentKind::Index | InstrumentKind::Future)) => true,
        (HoldingKind::Option, Some(InstrumentKind::Stock)) => {
            let symbol = root(&h.symbol);
            h.multiplier == 100.0
                && !symbol.is_empty()
                && known_class(h).is_some_and(|c| root(c) == symbol)
        }
        _ => false,
    }
}

/// Handelsklasse, wenn bekannt und nicht leer.
fn known_class(h: &Holding) -> Option<&str> {
    h.trading_class
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
}

/// Zeichnet Profil und Verfallsmarken in `scene` und gibt die Texte der
/// Marken zurück, wie [`crate::chart::chart_scene`] die Texte der
/// Preislinien in der Fläche führt: Kasten (links, oben, Breite, Höhe) und
/// Text. Texte beginnen nicht über `pin_top` und weichen den Kästen in
/// `taken` nach unten aus.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_options(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    metrics: TextMetrics,
    pin_top: i64,
    options: &OptionDecor,
    taken: &[(i64, i64, i64, i64)],
) -> Vec<((i64, i64, i64, i64), Label)> {
    if bars.is_empty() || !layout.plot.is_drawable() {
        return Vec::new();
    }
    draw_payoff(scene, view, layout, &options.legs);
    draw_expiries(
        scene,
        view,
        layout,
        metrics,
        pin_top,
        &options.expiries,
        taken,
    )
}

/// Auszahlungsprofil im Streifen der Breite [`PAYOFF_WIDTH_LOGICAL`] links
/// an der Preisachse: je [`PAYOFF_ROW_PX`] Pixel Höhe der Wert
/// [`payoff_at_expiry`] beim Preis dieser Zeile, Gewinn nach rechts in der
/// Farbe steigender Kerzen, Verlust nach links in der Farbe fallender; der
/// größte Betrag in der Ansicht füllt die halbe Breite. Dazu eine dünne
/// Nulllinie in der Mitte. Ohne Beine, ohne Wert oder in einer Fläche, die
/// nicht doppelt so breit wie der Streifen ist, nichts.
/// Breite in Pixeln, die das Auszahlungsprofil rechts in der Kerzenfläche
/// belegt; 0 ohne Beine oder wenn der Streifen nicht passt (wie
/// [`draw_payoff`]).
pub(crate) fn payoff_strip_width(options: &OptionDecor, layout: &ChartLayout) -> f64 {
    let width = (PAYOFF_WIDTH_LOGICAL * layout.scale).round() as i64;
    if options.legs.is_empty() || width < 2 || 2 * width > i64::from(layout.plot.width) {
        return 0.0;
    }
    width as f64
}

fn draw_payoff(scene: &mut Scene, view: &Viewport, layout: &ChartLayout, legs: &[Holding]) {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let width = (PAYOFF_WIDTH_LOGICAL * layout.scale).round() as i64;
    if legs.is_empty() || width < 2 || 2 * width > pw {
        return;
    }
    let legs: Vec<&Holding> = legs.iter().collect();
    let y0 = f64::from(p.y0);
    let rows: Vec<(i64, i64, f64)> = (0..ph)
        .step_by(PAYOFF_ROW_PX as usize)
        .filter_map(|top| {
            let bottom = (top + PAYOFF_ROW_PX).min(ph);
            let price = view.y_to_price(y0 + (top + bottom) as f64 / 2.0);
            payoff_at_expiry(&legs, price).map(|v| (top, bottom, v))
        })
        .collect();
    let max = payoff_scale(&legs, view, &rows);
    if !(max.is_finite() && max > 0.0) {
        return;
    }
    let left = i64::from(p.x0) + pw - width;
    let half = width as f64 / 2.0;
    let center = left as f64 + half;
    let clip = PlotRect {
        x0: i32::try_from(left).unwrap_or(i32::MAX),
        y0: p.y0,
        width: u32::try_from(width).unwrap_or(0),
        height: p.height,
    };
    scene.underlays.push(Overlay {
        radius: 0,
        x: i32::try_from(center.floor() as i64).unwrap_or(i32::MAX),
        y: p.y0,
        w: 1,
        h: p.height,
        ink: Ink::Axis,
    });
    let mut fills: Vec<Fill> = Vec::new();
    for (top, bottom, v) in rows {
        if v == 0.0 {
            continue;
        }
        let end = center + v / max * half;
        let (ya, yb) = ((y0 + top as f64) as f32, (y0 + bottom as f64) as f32);
        let (xa, xb) = (center as f32, end as f32);
        let ink = Ink::Volume(if v > 0.0 {
            Direction::Up
        } else {
            Direction::Down
        });
        // Gleich lange Zeilen direkt darunter verlängern die vorige (etwa
        // der flache Gewinn über dem Strike): dasselbe Bild, weniger Flächen.
        if let Some(prev) = fills.last_mut()
            && prev.ink == ink
            && prev.points[1].0 == xb
            && prev.points[2].1 == ya
        {
            prev.points[2].1 = yb;
            prev.points[3].1 = yb;
            continue;
        }
        fills.push(Fill {
            points: [(xa, ya), (xb, ya), (xb, yb), (xa, yb)],
            ink,
            alpha: PAYOFF_ALPHA,
            clip,
        });
    }
    scene.fills.extend(fills);
}

/// Größter Betrag des Profils für die Skala: über die sichtbaren Zeilen und
/// über den Bereich von der Ansicht bis zu allen Strikes. Das Profil ist
/// zwischen den Strikes linear, also liegt der größte Betrag an den Enden
/// des Bereichs oder an einem Strike; genau dort wird gerechnet. So zeigt
/// ein Ausschnitt, der nur einen flachen Teil sieht, einen Balken im
/// Verhältnis zum ganzen Profil statt des ganzen Streifens.
fn payoff_scale(legs: &[&Holding], view: &Viewport, rows: &[(i64, i64, f64)]) -> f64 {
    let visible = rows.iter().map(|r| r.2.abs()).fold(0.0, f64::max);
    let p = view.plot;
    let (a, b) = (
        view.y_to_price(f64::from(p.y0) + f64::from(p.height)),
        view.y_to_price(f64::from(p.y0)),
    );
    let strikes: Vec<f64> = legs
        .iter()
        .filter_map(|h| h.option.map(|o| o.strike))
        .filter(|k| k.is_finite())
        .collect();
    let (mut lo, mut hi) = (a.min(b), a.max(b));
    for &k in &strikes {
        lo = lo.min(k);
        hi = hi.max(k);
    }
    if !(lo.is_finite() && hi.is_finite()) {
        return visible;
    }
    strikes
        .into_iter()
        .chain([lo, hi])
        .filter_map(|s| payoff_at_expiry(legs, s))
        .map(f64::abs)
        .fold(visible, f64::max)
}

/// Verfallsmarken: je Verfall, dessen Kerzenmitte in der Fläche liegt, eine
/// senkrechte gestrichelte Linie über die Kerzenfläche in der Farbe der
/// erwarteten Bewegung und oben ein kurzer Text rechts neben ihr (passt er
/// dort nicht, links).
fn draw_expiries(
    scene: &mut Scene,
    view: &Viewport,
    layout: &ChartLayout,
    metrics: TextMetrics,
    pin_top: i64,
    expiries: &[(f64, String)],
    taken: &[(i64, i64, i64, i64)],
) -> Vec<((i64, i64, i64, i64), Label)> {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (pad_x, box_h) = (i64::from(layout.pad_x), i64::from(layout.box_h));
    let scale = layout.scale;
    let ink = Ink::Line(LineKind::ExpectedMove);
    let mut placed: Vec<(i64, i64, i64, i64)> = taken.to_vec();
    let mut out = Vec::new();
    for (index, text) in expiries {
        let x = view.index_to_x(index + 0.5) - f64::from(p.x0);
        if !(x.is_finite() && x >= 0.0 && x < pw as f64) {
            continue;
        }
        let col = x.floor() as i64;
        let sx = (f64::from(p.x0) + col as f64 + 0.5) as f32;
        scene.strokes.push(Stroke {
            x0: sx,
            y0: p.y0 as f32,
            x1: sx,
            y1: (i64::from(p.y0) + ph) as f32,
            width: scale.max(1.0) as f32,
            dash: (DASH_LOGICAL * scale).round().max(1.0) as f32,
            gap: (GAP_LOGICAL * scale).round().max(1.0) as f32,
            ink,
            alpha: EXPIRY_ALPHA,
            clip: p,
        });
        if text.is_empty() {
            continue;
        }
        let box_w = i64::from(metrics.box_width(text, scale)) + 2 * pad_x;
        if box_w > pw {
            continue;
        }
        let gap = (2.0 * scale).round() as i64;
        let left = if col + 1 + gap + box_w <= pw {
            col + 1 + gap
        } else {
            (col - gap - box_w).max(0)
        };
        let mut top = pin_top.max(0);
        while let Some(hit) = placed
            .iter()
            .find(|r| overlaps((left, top, box_w, box_h), **r))
        {
            top = hit.1 + hit.3 + 1;
        }
        if top + box_h > ph {
            continue;
        }
        let (Ok(l), Ok(t)) = (i32::try_from(left + pad_x), i32::try_from(top)) else {
            continue;
        };
        let rect = (left, top, box_w, box_h);
        placed.push(rect);
        out.push((
            rect,
            Label {
                face: Default::default(),
                text: text.clone(),
                left: p.x0.saturating_add(l),
                top: p.y0.saturating_add(t),
                style: TextStyle::Line(LineKind::ExpectedMove),
                clip: p,
            },
        ));
    }
    out
}

/// Überschneiden sich zwei Kästen (links, oben, Breite, Höhe)?
fn overlaps(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{ChartLayout, Decor, chart_scene};
    use crate::decimal::Tick;
    use crate::hours::MarketHours;
    use crate::instrument::InstrumentKind;
    use crate::nav::Navigator;
    use crate::price_lines::plain_lines;
    use crate::time_axis::TimeIndex;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    const TODAY: Date = date(2026, 12, 2);
    const SPY: i64 = 756_733;
    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn instrument(con_id: i64) -> Instrument {
        Instrument {
            con_id,
            kind: InstrumentKind::Stock,
            symbol: "SPY".into(),
            local_symbol: "SPY".into(),
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: "SPY".into(),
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

    /// Option auf SPY mit Multiplikator 100 und Handelsklasse `SPY`;
    /// `avg_cost` je Kontrakt.
    fn option(
        con_id: i64,
        right: Right,
        strike: f64,
        expiry: Date,
        quantity: f64,
        avg_cost: f64,
    ) -> Holding {
        Holding {
            trading_class: Some("SPY".into()),
            con_id,
            kind: HoldingKind::Option,
            symbol: "SPY".into(),
            quantity,
            avg_cost,
            multiplier: 100.0,
            option: Some(OptionTerms {
                right,
                strike,
                expiry,
            }),
            underlying: Some(SPY),
            exchange: Some("SMART".into()),
        }
    }

    fn greeks(con_id: i64, iv: Option<f64>, stale: bool) -> OptionGreeks {
        OptionGreeks {
            con_id,
            implied_vol: iv,
            stale,
            ..OptionGreeks::default()
        }
    }

    #[test]
    fn the_mark_is_the_mid_then_the_model_then_the_last_price() {
        let g = |bid, ask, model, last| OptionGreeks {
            bid,
            ask,
            model_price: model,
            last,
            ..OptionGreeks::default()
        };
        assert_eq!(g(Some(1.0), Some(1.4), Some(9.0), None).mark(), Some(1.2));
        // Geld 0 heißt: kein Käufer; dann der Modellpreis.
        assert_eq!(g(Some(0.0), Some(1.4), Some(1.1), None).mark(), Some(1.1));
        // Gekreuzt (Brief unter Geld): nicht die Mitte.
        assert_eq!(g(Some(1.5), Some(1.4), None, Some(1.3)).mark(), Some(1.3));
        // Brief gleich Geld zählt.
        assert_eq!(g(Some(2.0), Some(2.0), None, None).mark(), Some(2.0));
        // Modellpreis 0 ist ein Wert (wertlose Option); negativ: der letzte
        // Kurs.
        assert_eq!(g(None, Some(1.4), Some(0.0), Some(0.9)).mark(), Some(0.0));
        assert_eq!(g(None, None, Some(-1.0), Some(0.9)).mark(), Some(0.9));
        // Nie nicht endlich.
        assert_eq!(
            g(
                Some(f64::NAN),
                Some(1.4),
                Some(f64::INFINITY),
                Some(f64::NAN)
            )
            .mark(),
            None
        );
        assert_eq!(
            g(Some(1.0), Some(f64::INFINITY), None, Some(1.1)).mark(),
            Some(1.1)
        );
        assert_eq!(OptionGreeks::default().mark(), None);
        let huge = g(Some(f64::MAX), Some(f64::MAX), None, None).mark();
        assert_eq!(huge, Some(f64::MAX));
    }

    #[test]
    fn a_short_put_gains_when_its_price_falls() {
        // Verkauft zu 2,50 (IB: 250 je Kontrakt), jetzt 1,20: +130.
        let put = option(1, Right::Put, 540.0, date(2026, 12, 18), -1.0, 250.0);
        assert!(close(position_pnl(&put, 1.2).unwrap(), 130.0));
        let two = Holding {
            quantity: -2.0,
            ..put.clone()
        };
        assert!(close(position_pnl(&two, 3.0).unwrap(), -100.0));
        // Ohne bekannten Multiplikator kein Ergebnis.
        let unknown = Holding {
            multiplier: 0.0,
            ..put.clone()
        };
        assert_eq!(position_pnl(&unknown, 1.2), None);
        assert_eq!(position_pnl(&put, f64::NAN), None);
        // Aktie: 100 Stück zu 95, jetzt 97.
        let stock = Holding {
            kind: HoldingKind::Stock,
            option: None,
            multiplier: 1.0,
            quantity: 100.0,
            avg_cost: 95.0,
            ..put
        };
        assert!(close(position_pnl(&stock, 97.0).unwrap(), 200.0));
    }

    #[test]
    fn expected_move_and_sigma_distance() {
        // √(91,25 / 365) = 0,5: 500 · 0,2 · 0,5 = 50.
        assert!(close(expected_move(500.0, 0.2, 91.25).unwrap(), 50.0));
        assert!(close(
            sigma_distance(450.0, 500.0, 0.2, 91.25).unwrap(),
            1.0
        ));
        assert!(close(
            sigma_distance(575.0, 500.0, 0.2, 91.25).unwrap(),
            1.5
        ));
        assert_eq!(sigma_distance(500.0, 500.0, 0.2, 91.25), Some(0.0));
        // Mindestens ein Tag: Verfall heute rechnet wie morgen.
        let one = 500.0 * 0.2 * (1.0f64 / 365.0).sqrt();
        for days in [0.0, -3.0, 1.0, f64::NAN] {
            assert!(
                close(expected_move(500.0, 0.2, days).unwrap(), one),
                "{days}"
            );
        }
        for (price, iv) in [
            (0.0, 0.2),
            (-1.0, 0.2),
            (f64::NAN, 0.2),
            (500.0, 0.0),
            (500.0, f64::INFINITY),
        ] {
            assert_eq!(expected_move(price, iv, 30.0), None, "{price} {iv}");
        }
        assert_eq!(expected_move(500.0, 0.2, f64::INFINITY), None);
        assert_eq!(sigma_distance(f64::NAN, 500.0, 0.2, 30.0), None);
    }

    #[test]
    fn the_iv_of_an_expiry_comes_from_the_strike_nearest_the_price() {
        let spy = instrument(SPY);
        let (a, b, c) = (date(2026, 12, 18), date(2027, 1, 15), date(2027, 2, 19));
        let holdings = [
            option(1, Right::Put, 90.0, a, -1.0, 100.0),
            option(2, Right::Put, 98.0, a, -1.0, 100.0),
            option(3, Right::Call, 105.0, a, -1.0, 100.0),
            option(4, Right::Call, 110.0, b, -1.0, 100.0),
            option(5, Right::Put, 95.0, b, -1.0, 100.0),
            option(6, Right::Put, 100.0, c, -1.0, 100.0),
            // Verfallen: kein Verfall mehr, aber Bein.
            option(7, Right::Put, 80.0, date(2026, 11, 20), -1.0, 100.0),
            // Anderer Basiswert: weder Verfall noch Bein.
            Holding {
                underlying: Some(1),
                ..option(8, Right::Put, 100.0, date(2026, 12, 11), -1.0, 100.0)
            },
        ];
        let mut map: HashMap<i64, OptionGreeks> = [
            greeks(1, Some(0.30), false),
            // Am nächsten, aber veraltet.
            greeks(2, Some(0.25), true),
            greeks(3, Some(0.22), false),
            // Ohne IV.
            greeks(5, None, false),
            greeks(6, Some(0.20), false),
            greeks(8, Some(0.50), false),
        ]
        .into_iter()
        .map(|g| (g.con_id, g))
        .collect();
        let o = option_overlay(&spy, &holdings, &map, Some(100.0), TODAY);
        assert_eq!(o.expiries, [a, b, c]);
        assert_eq!(o.legs.len(), 7);
        assert_eq!(o.expected.len(), 1);
        let m = o.expected[0];
        assert_eq!((m.expiry, m.days, m.center, m.iv), (a, 16, 100.0, 0.22));
        assert!(close(m.half_width, 100.0 * 0.22 * (16.0f64 / 365.0).sqrt()));
        // Kommt die IV des zweiten Verfalls, zählt auch er; der dritte nie.
        map.insert(4, greeks(4, Some(0.18), false));
        let o = option_overlay(&spy, &holdings, &map, Some(100.0), TODAY);
        let picked: Vec<(Date, f64)> = o.expected.iter().map(|m| (m.expiry, m.iv)).collect();
        assert_eq!(picked, [(a, 0.22), (b, 0.18)]);
        // Ohne Kurs keine erwartete Bewegung, Verfälle und Beine bleiben.
        let o = option_overlay(&spy, &holdings, &map, None, TODAY);
        assert!(o.expected.is_empty());
        assert_eq!(o.expiries.len(), 3);
        // Verfall heute zählt (ein Tag).
        let o = option_overlay(&spy, &holdings, &map, Some(100.0), a);
        assert_eq!((o.expected[0].expiry, o.expected[0].days), (a, 0));
        assert!(close(
            o.expected[0].half_width,
            expected_move(100.0, 0.22, 1.0).unwrap()
        ));
    }

    #[test]
    fn expected_moves_are_two_dashed_lines_with_short_texts() {
        let overlay = OptionOverlay {
            expected: vec![
                ExpectedMove {
                    expiry: date(2026, 12, 19),
                    days: 17,
                    center: 563.7,
                    half_width: 4.2134,
                    iv: 0.1,
                    delayed: false,
                },
                ExpectedMove {
                    expiry: date(2027, 1, 15),
                    days: 44,
                    center: 563.7,
                    half_width: 6.8,
                    iv: 0.1,
                    delayed: true,
                },
            ],
            ..OptionOverlay::default()
        };
        let mut lines = expected_move_lines(&overlay, PriceFormat::Decimal(2), false);
        let got: Vec<(f64, &str, bool, LineKind)> = lines
            .iter()
            .map(|l| (l.price, l.text.as_str(), l.dashed, l.kind))
            .collect();
        let k = LineKind::ExpectedMove;
        assert_eq!(
            got,
            [
                (563.7 + 4.2134, "+1σ 19.12. · ±4.21", true, k),
                (563.7 - 4.2134, "−1σ 19.12.", true, k),
                (563.7 + 6.8, "+1σ 15.01.27 verz. · ±6.80", true, k),
                (563.7 - 6.8, "−1σ 15.01.27 verz.", true, k),
            ]
        );
        // Verzögert: Der Hinweis steht im ersten Teil beider Linien und
        // bleibt, auch wenn eine schmale Fläche den Rest abschneidet.
        let len = |t: &str| t.chars().count() as i64;
        assert_eq!(
            crate::chart::drop_parts(&lines[2].text, 3, len),
            "+1σ 15.01.27 verz."
        );
        // Im Raster nur die Linien.
        plain_lines(&mut lines);
        assert!(lines.iter().all(|l| l.text.is_empty()));
        // Anleihe-Futures: Breite in Zweiunddreißigsteln.
        let bond = OptionOverlay {
            expected: vec![ExpectedMove {
                center: 111.5,
                half_width: 1.25,
                ..overlay.expected[0]
            }],
            ..OptionOverlay::default()
        };
        let lines = expected_move_lines(&bond, PriceFormat::ThirtySeconds { parts: 2 }, false);
        assert_eq!(lines[0].text, "+1σ 19.12. · ±1'08");
        assert!(
            expected_move_lines(&OptionOverlay::default(), PriceFormat::Decimal(2), false)
                .is_empty()
        );
    }

    #[test]
    fn a_short_put_pays_its_premium_above_the_strike() {
        // Verkauft zu 2,50: Breakeven 97,50, darunter 100 je Punkt Verlust.
        let put = option(1, Right::Put, 100.0, date(2026, 12, 18), -1.0, 250.0);
        let legs = [&put];
        let at = |s: f64| payoff_at_expiry(&legs, s).unwrap();
        assert!(close(at(110.0), 250.0));
        assert!(close(at(100.0), 250.0));
        assert!(close(at(97.5), 0.0));
        assert!(close(at(90.0), -750.0));
        assert_eq!(payoff_at_expiry(&legs, f64::NAN), None);
        assert_eq!(payoff_at_expiry(&[], 100.0), None);
    }

    #[test]
    fn a_put_spread_kinks_at_both_strikes() {
        // Verkauft 100 zu 2,50, gekauft 95 zu 1,00: 150 Gewinn, höchstens
        // 350 Verlust, Breakeven 98,50.
        let e = date(2026, 12, 18);
        let short = option(1, Right::Put, 100.0, e, -1.0, 250.0);
        let long = option(2, Right::Put, 95.0, e, 1.0, 100.0);
        let legs = [&short, &long];
        let at = |s: f64| payoff_at_expiry(&legs, s).unwrap();
        assert!(close(at(105.0), 150.0));
        assert!(close(at(100.0), 150.0));
        assert!(close(at(99.0), 50.0));
        assert!(close(at(98.5), 0.0));
        assert!(close(at(95.0), -350.0));
        assert!(close(at(90.0), -350.0));
        assert!(close(at(0.0), -350.0));
        // Gedeckter Call: 100 Aktien zu 95, Call 100 verkauft zu 2,00.
        let stock = Holding {
            con_id: SPY,
            kind: HoldingKind::Stock,
            quantity: 100.0,
            avg_cost: 95.0,
            multiplier: 1.0,
            option: None,
            underlying: None,
            ..short.clone()
        };
        let call = option(3, Right::Call, 100.0, e, -1.0, 200.0);
        let covered = [&stock, &call];
        let at = |s: f64| payoff_at_expiry(&covered, s).unwrap();
        assert!(close(at(110.0), 700.0));
        assert!(close(at(95.0), 200.0));
        // Ein Bein ohne Multiplikator oder einer anderen Art: kein Profil,
        // statt einen Teil als Ganzes zu zeigen.
        let unknown = Holding {
            multiplier: 0.0,
            ..long.clone()
        };
        let other = Holding {
            kind: HoldingKind::Other,
            option: None,
            ..stock.clone()
        };
        assert_eq!(payoff_at_expiry(&[&short, &unknown], 90.0), None);
        assert_eq!(payoff_at_expiry(&[&short, &other], 90.0), None);
        assert_eq!(payoff_at_expiry(&[], 90.0), None);
    }

    fn ny() -> TimeZone {
        TimeZone::get("America/New_York").unwrap()
    }

    fn ctx<'a>(
        bar_size: BarSize,
        zone: &'a TimeZone,
        hours: Option<&'a MarketHours>,
    ) -> BarContext<'a> {
        BarContext {
            bar_size,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours,
        }
    }

    fn bar(time: i64) -> Bar {
        Bar {
            time,
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 0.0,
        }
    }

    /// Kerze um `hh:mm` am Tag `d` in New York.
    fn at(d: Date, hh: i8, mm: i8) -> i64 {
        d.at(hh, mm, 0, 0)
            .to_zoned_datetime(ny())
            .unwrap()
            .timestamp()
            .as_second()
    }

    #[test]
    fn daily_expiries_count_weekdays_after_the_last_bar() {
        let zone = ny();
        // Mo 30.11. bis Fr 4.12.2026, Mitternacht Börsenzeit: Index 0 bis 4.
        let bars: Vec<Bar> = [30, 1, 2, 3, 4]
            .iter()
            .zip([11, 12, 12, 12, 12])
            .map(|(&d, m)| bar(at(date(2026, m, d), 0, 0)))
            .collect();
        let c = ctx(BarSize::D1, &zone, None);
        let idx = |d: Date| expiry_index(&bars, &c, d);
        // Über das Wochenende: Mo, Di, Mi.
        assert_eq!(idx(date(2026, 12, 9)), Some(7.0));
        assert_eq!(idx(date(2026, 12, 7)), Some(5.0));
        // Zwei Wochen und zwei Tage weiter: 12 Werktage.
        assert_eq!(idx(date(2026, 12, 18)), Some(14.0));
        // Samstag zählt nicht.
        assert_eq!(idx(date(2026, 12, 5)), Some(4.0));
        // Im Bereich der Kerzen: die Kerze dieses Tages.
        assert_eq!(idx(date(2026, 12, 4)), Some(4.0));
        assert_eq!(idx(date(2026, 12, 1)), Some(1.0));
        assert_eq!(idx(date(2026, 11, 29)), None);
        assert_eq!(expiry_index(&[], &c, date(2026, 12, 9)), None);
    }

    #[test]
    fn weekly_expiries_count_mondays() {
        let zone = ny();
        // Wochen ab Mo 2.11. bis Mo 30.11.2026: Index 0 bis 4.
        let bars: Vec<Bar> = [(11, 2), (11, 9), (11, 16), (11, 23), (11, 30)]
            .iter()
            .map(|&(m, d)| bar(at(date(2026, m, d), 0, 0)))
            .collect();
        let c = ctx(BarSize::W1, &zone, None);
        let idx = |d: Date| expiry_index(&bars, &c, d);
        // Fr 18.12.: Montag 14.12., zwei Wochen nach dem 30.11.
        assert_eq!(idx(date(2026, 12, 18)), Some(6.0));
        assert_eq!(idx(date(2026, 12, 7)), Some(5.0));
        // Diese Woche und frühere Wochen: ihre Kerze.
        assert_eq!(idx(date(2026, 12, 4)), Some(4.0));
        assert_eq!(idx(date(2026, 11, 18)), Some(2.0));
        assert_eq!(idx(date(2026, 10, 30)), None);
    }

    #[test]
    fn intraday_expiries_count_session_time() {
        let zone = ny();
        let entries = [
            "20261201:0930-20261201:1600",
            "20261202:0930-20261202:1600",
            "20261203:0930-20261203:1600",
            "20261204:0930-20261204:1600",
            "20261205:CLOSED",
            "20261206:CLOSED",
            "20261207:0930-20261207:1600",
        ];
        let hours = MarketHours::parse(&entries, &zone).unwrap();
        let c = ctx(BarSize::M30, &zone, Some(&hours));
        // 30-Minuten-Kerzen am Mi 2.12. von 09:30 bis 14:00: Index 0 bis 9.
        let day = date(2026, 12, 2);
        let bars: Vec<Bar> = (0..10).map(|k| bar(at(day, 9, 30) + 1800 * k)).collect();
        let idx = |d: Date| expiry_index(&bars, &c, d);
        // Heute: 14:30 bis 16:00, drei Kerzen.
        assert_eq!(idx(day), Some(12.0));
        // Freitag: 1,5 h + 2 · 6,5 h = 29 Kerzen.
        assert_eq!(idx(date(2026, 12, 4)), Some(38.0));
        // Über das Wochenende bis Montag: 13 Kerzen mehr.
        assert_eq!(idx(date(2026, 12, 7)), Some(51.0));
        // Geschlossener Tag, Tag außerhalb der Handelszeiten, ohne Zeiten.
        assert_eq!(idx(date(2026, 12, 5)), None);
        assert_eq!(idx(date(2026, 12, 8)), None);
        let bare = ctx(BarSize::M30, &zone, None);
        assert_eq!(expiry_index(&bars, &bare, day), None);
        // Stunden-Kerzen im Raster der Reihe (hier zur halben Stunde): Die
        // letzte endet 14:30, dann 14:30–15:30 und 15:30–16:00, zwei Kerzen.
        let hourly = ctx(BarSize::H1, &zone, Some(&hours));
        let h_bars: Vec<Bar> = (0..5).map(|k| bar(at(day, 9, 30) + 3600 * k)).collect();
        assert_eq!(expiry_index(&h_bars, &hourly, day), Some(4.0 + 2.0));
        // Raster zur vollen Stunde wie bei IB (09:30–10:00, 10:00–11:00 …):
        // Eine Sitzung sind sieben Kerzen, nicht 6,5.
        let mut on_hour = vec![bar(at(day, 9, 30))];
        on_hour.extend((10..12).map(|h| bar(at(day, h, 0))));
        // Letzte Kerze 11:00–12:00; bis 16:00 vier Kerzen, am Folgetag sieben.
        assert_eq!(expiry_index(&on_hour, &hourly, day), Some(2.0 + 4.0));
        assert_eq!(
            expiry_index(&on_hour, &hourly, date(2026, 12, 3)),
            Some(2.0 + 4.0 + 7.0)
        );
        // Sitzung vorbei: die Kerze, mit der sie endet; danach Kerzen des
        // nächsten Tages.
        let mut full: Vec<Bar> = (0..13).map(|k| bar(at(day, 9, 30) + 1800 * k)).collect();
        assert_eq!(expiry_index(&full, &c, day), Some(12.0));
        full.push(bar(at(date(2026, 12, 3), 9, 30)));
        assert_eq!(expiry_index(&full, &c, day), Some(12.0));
    }

    #[test]
    fn with_extended_hours_the_expiry_closes_with_the_regular_session() {
        let zone = ny();
        let eth = MarketHours::parse(
            &["20261202:0400-20261202:2000", "20261203:0400-20261203:2000"],
            &zone,
        )
        .unwrap();
        let rth = MarketHours::parse(
            &["20261202:0930-20261202:1600", "20261203:0930-20261203:1600"],
            &zone,
        )
        .unwrap();
        let c = ctx(BarSize::H1, &zone, Some(&eth));
        let day = date(2026, 12, 2);
        // Stunden-Kerzen ab 04:00, letzte 09:00 bis 10:00 (Index 5).
        let bars: Vec<Bar> = (0..6).map(|k| bar(at(day, 4, 0) + 3600 * k)).collect();
        // Nur mit den ETH-Zeiten: Schluss 20:00, also 10 Stunden weiter.
        assert_eq!(expiry_index(&bars, &c, day), Some(15.0));
        // Mit den regulären Zeiten: Schluss 16:00, gezählt in ETH-Stunden.
        assert_eq!(expiry_index_closing(&bars, &c, day, Some(&rth)), Some(11.0));
        // Folgetag: 4 h Rest bis 20:00, dann 04:00 bis 16:00.
        assert_eq!(
            expiry_index_closing(&bars, &c, date(2026, 12, 3), Some(&rth)),
            Some(5.0 + 10.0 + 12.0)
        );
    }

    #[test]
    fn daily_expiries_skip_closed_days_from_the_schedule() {
        let zone = ny();
        let hours = MarketHours::parse(
            &[
                "20261204:0930-20261204:1600",
                "20261207:CLOSED",
                "20261208:0930-20261208:1600",
                "20261209:0930-20261209:1600",
                "20261210:0930-20261210:1600",
                "20261211:0930-20261211:1600",
            ],
            &zone,
        )
        .unwrap();
        // Letzte Tageskerze Fr 4.12.; Mo 7.12. geschlossen.
        let bars = vec![bar(at(date(2026, 12, 4), 0, 0))];
        let with = ctx(BarSize::D1, &zone, Some(&hours));
        let without = ctx(BarSize::D1, &zone, None);
        let fri = date(2026, 12, 11);
        assert_eq!(expiry_index(&bars, &without, fri), Some(5.0));
        assert_eq!(expiry_index(&bars, &with, fri), Some(4.0));
        // Hinter dem Ende des Kalenders zählen wieder Werktage.
        assert_eq!(expiry_index(&bars, &with, date(2026, 12, 14)), Some(5.0));
    }

    #[test]
    fn intraday_markers_need_a_known_settlement() {
        let zone = ny();
        let hours = MarketHours::parse(&["20261202:0930-20261202:1600"], &zone).unwrap();
        let c = ctx(BarSize::M30, &zone, Some(&hours));
        let day = date(2026, 12, 2);
        let bars: Vec<Bar> = (0..4).map(|k| bar(at(day, 9, 30) + 1800 * k)).collect();
        assert_eq!(expiry_index_closing(&bars, &c, day, None), None);
        // Letzte Kerze 11:00–11:30, bis 16:00 neun Kerzen.
        assert_eq!(
            expiry_index_closing(&bars, &c, day, Some(&hours)),
            Some(3.0 + 9.0)
        );
    }

    #[test]
    fn slots_count_every_candle_that_starts_before_the_end() {
        let h = 3600;
        // Raster zur vollen Stunde, ab 14:00 bis 16:00: zwei Kerzen.
        assert_eq!(slots_until(14 * h, 16 * h, h, 0), 2);
        // Ende 15:30 mitten in der Kerze 15:00–16:00: Sie zählt ganz, die
        // Marke steht in ihr.
        assert_eq!(slots_until(14 * h, 15 * h + h / 2, h, 0), 2);
        assert_eq!(slots_until(14 * h, 14 * h + 1, h, 0), 1);
        // Ab 09:30 bis 11:00: 09:30–10:00 und 10:00–11:00.
        assert_eq!(slots_until(9 * h + h / 2, 11 * h, h, 0), 2);
        // Raster zur halben Stunde (Phase 1800).
        assert_eq!(slots_until(9 * h + h / 2, 16 * h, h, h / 2), 7);
        assert_eq!(slots_until(5, 5, 1, 0), 0);
        assert_eq!(slots_until(5, 9, 0, 0), 0);
        // Viele Jahre in Minuten: ohne Schleife je Kerze.
        let years = 30 * 365 * 24 * h;
        assert_eq!(slots_until(0, years, 60, 0), years / 60);
    }

    #[test]
    fn adjacent_session_parts_count_as_one_session() {
        let zone = ny();
        // Vorbörse und regulärer Handel als zwei Teile ohne Pause.
        let hours = MarketHours::parse(&["20261202:0400-0930,0930-1600"], &zone).unwrap();
        let c = ctx(BarSize::H1, &zone, Some(&hours));
        let day = date(2026, 12, 2);
        // Stunden-Kerzen zur vollen Stunde ab 04:00, letzte 08:00–09:00.
        let bars: Vec<Bar> = (0..5).map(|k| bar(at(day, 4, 0) + 3600 * k)).collect();
        // Bis 16:00 sieben Kerzen (09:00–10:00 … 15:00–16:00), nicht acht:
        // 09:00–10:00 ist eine Kerze, auch über die Grenze 09:30.
        assert_eq!(
            expiry_index_closing(&bars, &c, day, Some(&hours)),
            Some(4.0 + 7.0)
        );
    }

    #[test]
    fn the_marker_sits_in_the_candle_that_holds_the_close() {
        let zone = ny();
        // Verkürzter Tag: Vor- und Nachbörse 04:00–17:00, regulär bis 13:00.
        let eth = MarketHours::parse(&["20261127:0400-20261127:1700"], &zone).unwrap();
        let rth = MarketHours::parse(&["20261127:0930-20261127:1300"], &zone).unwrap();
        let c = ctx(BarSize::H4, &zone, Some(&eth));
        let day = date(2026, 11, 27);
        // 4-h-Kerzen 04:00 und 08:00; die letzte endet 12:00.
        let mut bars: Vec<Bar> = (0..2).map(|k| bar(at(day, 4, 0) + 4 * 3600 * k)).collect();
        // Der Schluss 13:00 liegt in der Kerze 12:00–16:00 mit Index 2.
        assert_eq!(expiry_index_closing(&bars, &c, day, Some(&rth)), Some(2.0));
        // Kommt diese Kerze an, bleibt die Marke in ihr.
        bars.push(bar(at(day, 12, 0)));
        assert_eq!(expiry_index_closing(&bars, &c, day, Some(&rth)), Some(2.0));
        // Und die nächste Kerze ändert daran nichts.
        bars.push(bar(at(day, 16, 0)));
        assert_eq!(expiry_index_closing(&bars, &c, day, Some(&rth)), Some(2.0));
    }

    #[test]
    fn intraday_markers_need_the_plan_from_the_last_bar_to_the_expiry() {
        let zone = ny();
        let session = |d: u8| format!("202612{d:02}:0930-202612{d:02}:1600");
        // Kerzen aus dem Cache bis Fr 4.12. 16:00, 30 Minuten.
        let fri = date(2026, 12, 4);
        let bars: Vec<Bar> = (0..13).map(|k| bar(at(fri, 9, 30) + 1800 * k)).collect();
        let wed = date(2026, 12, 9);
        // Der neue Plan beginnt Di 8.12.: Der Montag fehlt, keine Marke.
        let late = MarketHours::parse(&[session(8), session(9), session(10)], &zone).unwrap();
        let c = ctx(BarSize::M30, &zone, Some(&late));
        assert_eq!(expiry_index_closing(&bars, &c, wed, Some(&late)), None);
        // Deckt der Plan alles ab Freitag ab: Mo, Di, Mi je 13 Kerzen.
        let mut entries = vec![session(4), "20261205:CLOSED".into()];
        entries.push("20261206:CLOSED".into());
        entries.extend([7, 8, 9].map(session));
        let full = MarketHours::parse(&entries, &zone).unwrap();
        let c = ctx(BarSize::M30, &zone, Some(&full));
        assert_eq!(
            expiry_index_closing(&bars, &c, wed, Some(&full)),
            Some(12.0 + 39.0)
        );
        // Endet der Plan vor dem Verfall, ebenfalls keine Marke.
        assert_eq!(
            expiry_index_closing(&bars, &c, date(2026, 12, 10), Some(&full)),
            None
        );
    }

    #[test]
    fn the_plan_covers_whole_days() {
        let zone = ny();
        let hours = MarketHours::parse(
            &["20261204:0930-20261204:1600", "20261207:0930-20261207:1600"],
            &zone,
        )
        .unwrap();
        assert_eq!(
            covered_dates(&hours, &zone),
            Some((date(2026, 12, 4), date(2026, 12, 7)))
        );
        // Futures: Die letzte Sitzung reicht bis in den nächsten Tag, der
        // damit nicht ganz abgedeckt ist.
        let chicago = TimeZone::get("America/Chicago").unwrap();
        let fut = MarketHours::parse(
            &["20261207:1700-20261208:1600", "20261208:1700-20261209:1600"],
            &chicago,
        )
        .unwrap();
        assert_eq!(
            covered_dates(&fut, &chicago),
            Some((date(2026, 12, 7), date(2026, 12, 8)))
        );
    }

    #[test]
    fn far_expiries_count_the_plan_exactly_and_weekdays_beyond() {
        let zone = ny();
        let hours = MarketHours::parse(
            &[
                "20261204:0930-20261204:1600",
                "20261207:CLOSED",
                "20261208:0930-20261208:1600",
                "20261209:0930-20261209:1600",
                "20261210:0930-20261210:1600",
                "20261211:0930-20261211:1600",
            ],
            &zone,
        )
        .unwrap();
        // Letzte Tageskerze Mi 2.12., vor dem Plan.
        let bars = vec![bar(at(date(2026, 12, 2), 0, 0))];
        let with = ctx(BarSize::D1, &zone, Some(&hours));
        let without = ctx(BarSize::D1, &zone, None);
        for expiry in [
            date(2026, 12, 3),
            date(2026, 12, 4),
            date(2026, 12, 7),
            date(2026, 12, 11),
            date(2026, 12, 14),
            date(2028, 12, 15),
            date(2056, 12, 15),
        ] {
            let weekdays = expiry_index(&bars, &without, expiry).unwrap();
            // Nur der geschlossene Montag im Plan fehlt.
            let closed = if expiry >= date(2026, 12, 7) {
                1.0
            } else {
                0.0
            };
            assert_eq!(
                expiry_index(&bars, &with, expiry),
                Some(weekdays - closed),
                "{expiry}"
            );
        }
        // Letzte Kerze mitten im Plan.
        let inside = vec![bar(at(date(2026, 12, 8), 0, 0))];
        assert_eq!(
            expiry_index(&inside, &with, date(2026, 12, 15)),
            Some(3.0 + 2.0)
        );
    }

    #[test]
    fn an_unresolved_leg_of_this_chart_holds_back_the_profile() {
        let zone = ny();
        let spy = instrument(SPY);
        let bars = vec![bar(at(TODAY, 0, 0))];
        let c = ctx(BarSize::D1, &zone, None);
        let e = date(2026, 12, 18);
        let decor = |held: &[Holding]| {
            let o = option_overlay(&spy, held, &HashMap::new(), Some(100.0), TODAY);
            (o.pending, option_decor(&o, &bars, &c, None, TODAY))
        };
        // Put-Spread: Das verkaufte Bein ist aufgelöst, das gekaufte noch
        // nicht. Kein Profil eines nackten Puts; die Verfallsmarke bleibt.
        let short = option(1, Right::Put, 100.0, e, -1.0, 250.0);
        let long = Holding {
            underlying: None,
            ..option(2, Right::Put, 95.0, e, 1.0, 100.0)
        };
        let (pending, d) = decor(&[short.clone(), long.clone()]);
        assert!(pending);
        assert!(d.legs.is_empty());
        assert_eq!(d.expiries.len(), 1);
        // Ein offenes Bein eines anderen Basiswerts hält nichts zurück.
        let qqq = Holding {
            symbol: "QQQ".into(),
            ..long.clone()
        };
        let (pending, d) = decor(&[short.clone(), qqq]);
        assert!(!pending);
        assert_eq!(d.legs, std::slice::from_ref(&short));
        // Aufgelöst: beide Beine.
        let resolved = Holding {
            underlying: Some(SPY),
            ..long
        };
        let (pending, d) = decor(&[short, resolved]);
        assert!(!pending);
        assert_eq!(d.legs.len(), 2);
    }

    #[test]
    fn stock_options_need_the_standard_deliverable() {
        let zone = ny();
        let bars = vec![bar(at(TODAY, 0, 0))];
        let c = ctx(BarSize::D1, &zone, None);
        let e = date(2026, 12, 18);
        let profile = |kind: Option<InstrumentKind>, legs: Vec<Holding>| {
            let overlay = OptionOverlay {
                expiries: vec![e],
                legs,
                chart_kind: kind,
                ..OptionOverlay::default()
            };
            option_decor(&overlay, &bars, &c, None, TODAY).legs.len()
        };
        let stock = Some(InstrumentKind::Stock);
        // SPY, Klasse SPY, Multiplikator 100: 100 Aktien je Kontrakt.
        let put = option(1, Right::Put, 100.0, e, -1.0, 250.0);
        assert_eq!(profile(stock, vec![put.clone()]), 1);
        // Angepasste Serie nach Kapitalmaßnahme (Klasse mit Ziffer), anderer
        // Multiplikator oder unbekannte Klasse: Lieferung nicht sicher.
        for odd in [
            Holding {
                trading_class: Some("SPY1".into()),
                ..put.clone()
            },
            Holding {
                multiplier: 10.0,
                ..put.clone()
            },
            Holding {
                trading_class: None,
                ..put.clone()
            },
        ] {
            assert_eq!(profile(stock, vec![odd.clone()]), 0, "{odd:?}");
        }
        // Klasse wie das Symbol ohne Leerzeichen, Groß- und Kleinschreibung
        // egal.
        let brk = Holding {
            symbol: "BRK B".into(),
            trading_class: Some("brkb".into()),
            ..put.clone()
        };
        assert_eq!(profile(stock, vec![brk]), 1);
        // Index- und Futures-Optionen wie bisher.
        let spxw = Holding {
            symbol: "SPX".into(),
            trading_class: Some("SPXW".into()),
            ..put.clone()
        };
        assert_eq!(profile(Some(InstrumentKind::Index), vec![spxw.clone()]), 1);
        let fop = Holding {
            kind: HoldingKind::FutureOption,
            symbol: "ES".into(),
            trading_class: Some("E1A".into()),
            multiplier: 50.0,
            ..put.clone()
        };
        assert_eq!(profile(Some(InstrumentKind::Future), vec![fop]), 1);
        // Art des Charts unbekannt: Optionen auf Aktien oder Indizes ohne
        // Profil.
        assert_eq!(profile(None, vec![put.clone()]), 0);
        assert_eq!(profile(None, vec![spxw]), 0);
        // `option_overlay` nimmt die Art aus dem Chart.
        let o = option_overlay(&instrument(SPY), &[put], &HashMap::new(), None, TODAY);
        assert_eq!(o.chart_kind, Some(InstrumentKind::Stock));
        assert_eq!(option_decor(&o, &bars, &c, None, TODAY).legs.len(), 1);
    }

    #[test]
    fn unreadable_legs_hold_back_the_profile() {
        let zone = ny();
        let bars = vec![bar(at(TODAY, 0, 0))];
        let c = ctx(BarSize::D1, &zone, None);
        let e = date(2026, 12, 18);
        let short = option(1, Right::Put, 100.0, e, -1.0, 250.0);
        // Ein Bein ohne lesbares Recht oder Verfall, Basiswert bekannt.
        let bad = Holding {
            option: None,
            ..option(2, Right::Put, 95.0, e, 1.0, 100.0)
        };
        let o = option_overlay(
            &instrument(SPY),
            &[short.clone(), bad.clone()],
            &HashMap::new(),
            Some(100.0),
            TODAY,
        );
        // Kein Bein, kein Verfall, aber offen: kein Profil.
        assert_eq!(o.legs, std::slice::from_ref(&short));
        assert_eq!(o.expiries, [e]);
        assert!(o.pending);
        assert!(option_decor(&o, &bars, &c, None, TODAY).legs.is_empty());
        // Und als Bein nie bewertbar.
        assert_eq!(payoff_at_expiry(&[&short, &bad], 90.0), None);
    }

    #[test]
    fn expired_options_have_no_profile() {
        let zone = ny();
        let bars = vec![bar(at(TODAY, 0, 0))];
        let c = ctx(BarSize::D1, &zone, None);
        let fri = date(2026, 12, 4);
        let o = option_overlay(
            &instrument(SPY),
            &[option(1, Right::Put, 100.0, fri, -1.0, 250.0)],
            &HashMap::new(),
            None,
            fri,
        );
        // Am Verfallstag noch; am Wochenende danach steht die Position
        // vielleicht noch im Stand, aber ohne Profil.
        assert_eq!(option_decor(&o, &bars, &c, None, fri).legs.len(), 1);
        let sat = date(2026, 12, 5);
        assert!(option_decor(&o, &bars, &c, None, sat).legs.is_empty());
    }

    #[test]
    fn a_friday_night_session_counts_for_monday() {
        let tokyo = TimeZone::get("Asia/Tokyo").unwrap();
        // Freitag Tag- und Nachtsitzung bis Samstag früh, dann Montag.
        let hours = MarketHours::parse(
            &[
                "20261204:0845-1545",
                "20261204:1700-20261205:0600",
                "20261207:0845-1545",
            ],
            &tokyo,
        )
        .unwrap();
        let c = BarContext {
            bar_size: BarSize::D1,
            kind: InstrumentKind::Future,
            currency: "JPY",
            zone: &tokyo,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: Some(&hours),
        };
        let midnight = |d: Date| {
            d.to_zoned_datetime(tokyo.clone())
                .unwrap()
                .timestamp()
                .as_second()
        };
        let bars = vec![bar(midnight(date(2026, 12, 4)))];
        // Die Nachtsitzung gehört zur Montagskerze: eine Kerze, nicht zwei.
        assert_eq!(expiry_index(&bars, &c, date(2026, 12, 7)), Some(1.0));
    }

    #[test]
    fn day_long_sessions_each_count_their_day() {
        let zone = ny();
        // Rund um die Uhr: Die Teile stoßen aneinander und ergeben eine
        // Sitzung über Tage; jeder Tag mit einem Teil zählt trotzdem.
        let hours = MarketHours::parse(
            &[
                "20261207:0000-20261208:0000",
                "20261208:0000-20261209:0000",
                "20261209:0000-20261210:0000",
            ],
            &zone,
        )
        .unwrap();
        let c = ctx(BarSize::D1, &zone, Some(&hours));
        let bars = vec![bar(at(date(2026, 12, 7), 0, 0))];
        assert_eq!(expiry_index(&bars, &c, date(2026, 12, 9)), Some(2.0));
    }

    #[test]
    fn a_missing_closing_candle_has_no_marker() {
        let zone = ny();
        let eth = MarketHours::parse(&["20261202:0400-20261202:2000"], &zone).unwrap();
        let rth = MarketHours::parse(&["20261202:0930-20261202:1600"], &zone).unwrap();
        let c = ctx(BarSize::M5, &zone, Some(&eth));
        let day = date(2026, 12, 2);
        let five = |hh, mm| bar(at(day, hh, mm));
        // 15:50 endet 15:55; 15:55 fehlt (kein Handel), danach Nachbörse.
        let gap = vec![five(15, 45), five(15, 50), five(16, 10)];
        assert_eq!(expiry_index_closing(&gap, &c, day, Some(&rth)), None);
        let also_16 = vec![five(15, 45), five(15, 50), five(16, 0), five(16, 10)];
        assert_eq!(expiry_index_closing(&also_16, &c, day, Some(&rth)), None);
        // Mit der Kerze 15:55–16:00: die Marke in ihr.
        let whole = vec![five(15, 50), five(15, 55), five(16, 10)];
        assert_eq!(expiry_index_closing(&whole, &c, day, Some(&rth)), Some(1.0));
    }

    #[test]
    fn a_single_opening_candle_uses_the_known_grid() {
        let zone = ny();
        // Winter: 4-h-Kerzen der US-Aktie 09:30–11:00, 11:00–15:00,
        // 15:00–16:00 (Raster in UTC).
        let hours = MarketHours::parse(
            &["20261130:0930-20261130:1600", "20261201:0930-20261201:1600"],
            &zone,
        )
        .unwrap();
        let c = ctx(BarSize::H4, &zone, Some(&hours));
        let bars = vec![bar(at(date(2026, 11, 30), 9, 30))];
        // Heute noch zwei Kerzen, am Folgetag drei.
        assert_eq!(
            expiry_index(&bars, &c, date(2026, 12, 1)),
            Some(0.0 + 2.0 + 3.0)
        );
    }

    #[test]
    fn delayed_bands_are_left_out_in_the_grid() {
        let m = |expiry, delayed| ExpectedMove {
            expiry,
            days: 16,
            center: 100.0,
            half_width: 4.0,
            iv: 0.2,
            delayed,
        };
        let overlay = OptionOverlay {
            expected: vec![m(date(2026, 12, 18), false), m(date(2027, 1, 15), true)],
            ..OptionOverlay::default()
        };
        let format = PriceFormat::Decimal(2);
        // Im Raster verlieren gestrichelte Linien ihren Text; ein
        // verzögertes Band sähe aus wie ein frisches und fehlt deshalb.
        let plain = expected_move_lines(&overlay, format, true);
        assert_eq!(plain.len(), 2);
        assert!(plain.iter().all(|l| !l.text.contains("verz.")));
        assert_eq!(expected_move_lines(&overlay, format, false).len(), 4);
    }

    #[test]
    fn only_drawn_figures_count_as_changes() {
        let base = OptionGreeks {
            con_id: 1,
            implied_vol: Some(0.2),
            delta: Some(-0.3),
            bid: Some(1.0),
            ask: Some(1.2),
            ..OptionGreeks::default()
        };
        let map = |gs: &[OptionGreeks]| -> HashMap<i64, OptionGreeks> {
            gs.iter().map(|g| (g.con_id, *g)).collect()
        };
        let old = map(&[base]);
        // Gamma, Theta, Kurs des Basiswerts, Modell und letzter Kurs neben
        // einer Mitte: nicht gezeichnet.
        let quiet = OptionGreeks {
            gamma: Some(0.01),
            theta: Some(-0.5),
            underlying_price: Some(500.0),
            model_price: Some(1.1),
            last: Some(1.05),
            ..base
        };
        assert!(drawn_changes(&old, &map(&[quiet])).is_empty());
        // Mitte, IV, Delta, verzögert, veraltet: gezeichnet.
        for g in [
            OptionGreeks {
                ask: Some(1.4),
                ..base
            },
            OptionGreeks {
                implied_vol: Some(0.21),
                ..base
            },
            OptionGreeks {
                delta: Some(-0.31),
                ..base
            },
            OptionGreeks {
                delayed: true,
                ..base
            },
            OptionGreeks {
                stale: true,
                ..base
            },
        ] {
            assert_eq!(drawn_changes(&old, &map(&[g])), [1], "{g:?}");
        }
        // Neu dazu und weggefallen.
        let other = OptionGreeks { con_id: 2, ..base };
        assert_eq!(drawn_changes(&old, &map(&[base, other])), [2]);
        assert_eq!(drawn_changes(&map(&[other, base]), &old), [2]);
        // Veraltet zeigt nichts, wie eine fehlende Option.
        let stale = OptionGreeks {
            stale: true,
            ..base
        };
        let stale_moved = OptionGreeks {
            implied_vol: Some(0.5),
            ..stale
        };
        assert!(drawn_changes(&map(&[stale]), &map(&[stale_moved])).is_empty());
        assert!(drawn_changes(&map(&[stale]), &HashMap::new()).is_empty());
    }

    #[test]
    fn figure_changes_affect_only_charts_of_their_options() {
        let spy = instrument(SPY);
        let put = option(1, Right::Put, 100.0, date(2026, 12, 18), -1.0, 250.0);
        let elsewhere = Holding {
            con_id: 2,
            underlying: Some(99),
            ..put.clone()
        };
        let held = [put, elsewhere];
        assert!(affects_chart(&[1], &held, &spy));
        assert!(affects_chart(&[2, 1], &held, &spy));
        assert!(!affects_chart(&[2], &held, &spy));
        assert!(!affects_chart(&[3], &held, &spy));
        assert!(!affects_chart(&[], &held, &spy));
    }

    #[test]
    fn the_profile_needs_one_known_settlement() {
        let zone = ny();
        let bars = vec![bar(at(TODAY, 0, 0))];
        let c = ctx(BarSize::D1, &zone, None);
        let e = date(2026, 12, 18);
        let leg = |con_id, quantity, class: Option<&str>| Holding {
            symbol: "SPX".into(),
            trading_class: class.map(str::to_owned),
            ..option(con_id, Right::Call, 6000.0, e, quantity, 2000.0)
        };
        let profile = |legs: Vec<Holding>| {
            let overlay = OptionOverlay {
                expiries: vec![e],
                legs,
                chart_kind: Some(InstrumentKind::Index),
                ..OptionOverlay::default()
            };
            option_decor(&overlay, &bars, &c, None, TODAY).legs.len()
        };
        // Gleicher Strike und Tag, morgens (SPX) und abends (SPXW)
        // abgerechnet: Gegenläufig höben sie sich nur scheinbar auf.
        let (am, pm) = (leg(1, -1.0, Some("SPX")), leg(2, 1.0, Some("SPXW")));
        assert_eq!(profile(vec![am, pm.clone()]), 0);
        // Dieselbe Klasse: ein Profil.
        assert_eq!(profile(vec![pm.clone(), leg(3, -1.0, Some("SPXW"))]), 2);
        // Ein einzelnes Bein braucht keine Klasse, auch neben einer Aktie.
        let lone = leg(4, -1.0, None);
        assert_eq!(profile(vec![lone.clone()]), 1);
        let stock = Holding {
            con_id: SPY,
            kind: HoldingKind::Stock,
            option: None,
            multiplier: 1.0,
            underlying: None,
            ..lone.clone()
        };
        assert_eq!(profile(vec![stock, lone.clone()]), 2);
        // Mehrere Beine, eines ohne oder mit leerer Klasse: kein Profil.
        assert_eq!(profile(vec![pm.clone(), lone.clone()]), 0);
        assert_eq!(profile(vec![lone, leg(5, 1.0, None)]), 0);
        assert_eq!(
            profile(vec![leg(6, 1.0, Some("")), leg(7, -1.0, Some(""))]),
            0
        );
    }

    #[test]
    fn mixed_expiries_have_no_profile() {
        let zone = ny();
        let bars = vec![bar(at(date(2026, 12, 2), 0, 0))];
        let near = option(1, Right::Call, 100.0, date(2026, 12, 18), -1.0, 300.0);
        let far = option(2, Right::Call, 100.0, date(2027, 1, 15), 1.0, 500.0);
        let overlay = OptionOverlay {
            expiries: vec![date(2026, 12, 18), date(2027, 1, 15)],
            legs: vec![near.clone(), far],
            chart_kind: Some(InstrumentKind::Stock),
            ..OptionOverlay::default()
        };
        let d = option_decor(&overlay, &bars, &ctx(BarSize::D1, &zone, None), None, TODAY);
        assert!(d.legs.is_empty());
        assert_eq!(d.expiries.len(), 2);
        let same = OptionOverlay {
            legs: vec![near.clone(), near],
            ..overlay
        };
        let d = option_decor(&same, &bars, &ctx(BarSize::D1, &zone, None), None, TODAY);
        assert_eq!(d.legs.len(), 2);
    }

    #[test]
    fn the_decor_marks_known_expiries() {
        let zone = ny();
        let bars: Vec<Bar> = [30, 1, 2]
            .iter()
            .zip([11, 12, 12])
            .map(|(&d, m)| bar(at(date(2026, m, d), 0, 0)))
            .collect();
        let put = option(1, Right::Put, 100.0, date(2026, 12, 9), -1.0, 250.0);
        let overlay = OptionOverlay {
            expiries: vec![date(2026, 11, 29), date(2026, 12, 9), date(2027, 1, 15)],
            legs: vec![put.clone()],
            chart_kind: Some(InstrumentKind::Stock),
            ..OptionOverlay::default()
        };
        let d = option_decor(&overlay, &bars, &ctx(BarSize::D1, &zone, None), None, TODAY);
        // Vor den Kerzen ohne passende Kerze: keine Marke. Bis 15.01.27
        // sind es 6 Wochen und 2 Werktage nach dem 2.12.
        assert_eq!(
            d.expiries,
            [
                (7.0, "Verfall 09.12.".to_owned()),
                (34.0, "Verfall 15.01.27".to_owned())
            ]
        );
        assert_eq!(d.legs, std::slice::from_ref(&put));

        // Nur Aktien: Verfallsmarken ja, aber kein Profil.
        let stock = Holding {
            kind: HoldingKind::Stock,
            option: None,
            multiplier: 1.0,
            ..put
        };
        let only_stock = OptionOverlay {
            legs: vec![stock],
            ..overlay.clone()
        };
        let d = option_decor(
            &only_stock,
            &bars,
            &ctx(BarSize::D1, &zone, None),
            None,
            TODAY,
        );
        assert!(d.legs.is_empty());
        assert_eq!(d.expiries.len(), 2);
    }

    /// Kerzen 4000 bis 4011 wie in den Tests des Charts.
    fn chart_bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 4000.0 + ((i * 7) % 40) as f64 * 0.25;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p + 0.5,
                    volume: 0.0,
                }
            })
            .collect()
    }

    #[test]
    fn the_scene_draws_the_profile_in_its_strip_and_expiries_only_in_the_plot() {
        let data = chart_bars(200);
        let last = (data.len() - 1) as f64;
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        // Verkaufter Put 4005 zu 3,00: oberhalb +300, Breakeven 4002.
        let put = Holding {
            symbol: "ES".into(),
            ..option(9, Right::Put, 4005.0, date(2026, 12, 18), -1.0, 300.0)
        };
        let opts = OptionDecor {
            expiries: vec![
                (last + 2.0, "Verfall 18.12.".to_owned()),
                (last + 1000.0, "Verfall 15.01.27".to_owned()),
                (-500.0, "Verfall 20.11.".to_owned()),
            ],
            legs: vec![put],
        };
        let plain = Decor::minimal(&index, Tick::of(0.25), METRICS);
        let decor = Decor {
            options: Some(&opts),
            ..plain
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let (pw, ph) = (layout.plot.width as f32, layout.plot.height as f32);
        let width = PAYOFF_WIDTH_LOGICAL as f32;
        let center = pw - width / 2.0;
        // Profil: nur im Streifen links an der Achse, Gewinn rechts der
        // Mitte steigend gefärbt, Verlust links fallend; kein Betrag reicht
        // über die halbe Breite (die Skala reicht über die Ansicht hinaus).
        let fills: Vec<&Fill> = scene
            .fills
            .iter()
            .filter(|f| f.alpha == PAYOFF_ALPHA)
            .collect();
        assert!(fills.len() > 100, "{}", fills.len());
        let (mut gain, mut loss) = (0, 0);
        let mut widest: f32 = 0.0;
        for f in &fills {
            assert_eq!(f.clip.x0 as f32, pw - width);
            assert_eq!(f.clip.width as f32, width);
            for &(x, y) in &f.points {
                assert!((pw - width..=pw).contains(&x), "{x}");
                assert!((0.0..=ph).contains(&y), "{y}");
            }
            let end = f.points[1].0;
            widest = widest.max((end - center).abs());
            match f.ink {
                Ink::Volume(Direction::Up) => {
                    gain += 1;
                    assert!(end > center);
                }
                Ink::Volume(Direction::Down) => {
                    loss += 1;
                    assert!(end < center);
                }
                ink => panic!("{ink:?}"),
            }
            // Ganze Zeilen zu zwei Pixeln, die letzte am unteren Rand auch
            // kürzer; gleich lange Zeilen in einer Fläche.
            let (top, bottom) = (f.points[0].1, f.points[2].1);
            assert!(top % 2.0 == 0.0 && bottom > top, "{top} {bottom}");
            assert!(bottom % 2.0 == 0.0 || bottom == ph, "{bottom}");
        }
        assert!(gain > 0 && loss > 0);
        assert!(widest > 0.0 && widest <= width / 2.0 + 1e-3, "{widest}");
        // Gewinn oben (höhere Preise), Verlust unten. Über dem Strike ist
        // der Gewinn flach: eine Fläche vom oberen Rand bis zum Strike.
        let top_fill = fills
            .iter()
            .min_by(|a, b| a.points[0].1.total_cmp(&b.points[0].1))
            .unwrap();
        assert_eq!(top_fill.ink, Ink::Volume(Direction::Up));
        assert_eq!(top_fill.points[0].1, 0.0);
        let strike_y = view.price_to_y(4005.0) as f32;
        assert!(
            (top_fill.points[2].1 - strike_y).abs() <= 2.0,
            "{} {strike_y}",
            top_fill.points[2].1
        );
        // Unten in der Ansicht (um 3998,6) ist der Verlust größer als der
        // Gewinn von 300: sein Balken ist länger.
        let bottom_fill = fills
            .iter()
            .max_by(|a, b| a.points[2].1.total_cmp(&b.points[2].1))
            .unwrap();
        assert_eq!(bottom_fill.ink, Ink::Volume(Direction::Down));
        assert!(center - bottom_fill.points[1].0 > top_fill.points[1].0 - center);
        // Nulllinie in der Mitte.
        assert!(
            scene
                .underlays
                .iter()
                .any(|o| o.x as f32 == center.floor() && o.w == 1 && o.h == layout.plot.height)
        );
        // Verfall: nur die Marke in der Fläche, als gestrichelte Linie über
        // die Höhe der Kerzenfläche und mit Text oben.
        let ink = Ink::Line(LineKind::ExpectedMove);
        let strokes: Vec<&Stroke> = scene.strokes.iter().filter(|s| s.ink == ink).collect();
        assert_eq!(strokes.len(), 1);
        let s = strokes[0];
        let x = view.index_to_x(last + 2.5) as f32;
        assert!((s.x0 - x).abs() <= 1.0 && s.x0 == s.x1, "{} {x}", s.x0);
        assert!((0.0..pw).contains(&s.x0));
        assert_eq!((s.y0, s.y1), (0.0, ph));
        assert!(s.dash > 0.0 && s.alpha == EXPIRY_ALPHA);
        let marks: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.text.starts_with("Verfall"))
            .collect();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].text, "Verfall 18.12.");
        assert_eq!(marks[0].style, TextStyle::Line(LineKind::ExpectedMove));
        assert_eq!(marks[0].top, 0);
        assert!((marks[0].left as f32) < pw);
        // Ohne Optionen nichts davon.
        let bare = chart_scene(&data, &view, &layout, plain, None);
        assert!(bare.fills.is_empty());
        assert!(bare.strokes.iter().all(|s| s.ink != ink));
        assert!(bare.labels.iter().all(|l| !l.text.starts_with("Verfall")));
    }

    #[test]
    fn a_flat_part_in_view_is_scaled_against_the_kinks_outside() {
        let data = chart_bars(200);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        // Put unter der Ansicht, Call-Spread darüber: sichtbar ist nur der
        // flache Gewinn von 300 − 200 = 100; bis zum oberen Strike wächst
        // er auf 2100. Der sichtbare Balken bleibt also schmal.
        let low = view.y_to_price(f64::from(layout.plot.height));
        let high = view.y_to_price(0.0);
        let expiry = date(2026, 12, 18);
        let leg = |con_id, right, strike: f64, quantity, cost| Holding {
            symbol: "ES".into(),
            ..option(con_id, right, strike.round(), expiry, quantity, cost)
        };
        let opts = OptionDecor {
            expiries: Vec::new(),
            legs: vec![
                leg(9, Right::Put, low - 40.0, -1.0, 300.0),
                leg(10, Right::Call, high + 10.0, 1.0, 300.0),
                leg(11, Right::Call, high + 30.0, -1.0, 100.0),
            ],
        };
        let decor = Decor {
            options: Some(&opts),
            ..Decor::minimal(&index, Tick::of(0.25), METRICS)
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let width = PAYOFF_WIDTH_LOGICAL as f32;
        let center = layout.plot.width as f32 - width / 2.0;
        let fills: Vec<&Fill> = scene
            .fills
            .iter()
            .filter(|f| f.alpha == PAYOFF_ALPHA)
            .collect();
        assert!(!fills.is_empty());
        for f in fills {
            assert_eq!(f.ink, Ink::Volume(Direction::Up));
            let len = f.points[1].0 - center;
            assert!(len > 0.0 && len < width / 8.0, "{len}");
        }
    }

    #[test]
    fn the_profile_needs_legs_and_room() {
        let data = chart_bars(50);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let put = option(9, Right::Put, 4005.0, date(2026, 12, 18), -1.0, 300.0);
        let with_legs = OptionDecor {
            legs: vec![put.clone()],
            ..OptionDecor::default()
        };
        let no_multiplier = OptionDecor {
            legs: vec![Holding {
                multiplier: 0.0,
                ..put
            }],
            ..OptionDecor::default()
        };
        let count = |w: u32, opts: &OptionDecor| {
            let layout = ChartLayout::new(w, 400, 1.0, METRICS, 7);
            let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
            let decor = Decor {
                options: Some(opts),
                ..Decor::minimal(&index, Tick::of(0.25), METRICS)
            };
            chart_scene(&data, &view, &layout, decor, None).fills.len()
        };
        assert!(count(600, &with_legs) > 0);
        assert_eq!(count(600, &OptionDecor::default()), 0);
        assert_eq!(count(600, &no_multiplier), 0);
        // Fläche nicht doppelt so breit wie der Streifen: kein Profil.
        let narrow = ChartLayout::new(140, 400, 1.0, METRICS, 7);
        assert!(narrow.plot.width < 72, "{}", narrow.plot.width);
        assert_eq!(count(140, &with_legs), 0);
    }

    #[test]
    fn expiry_texts_move_below_other_texts_at_the_top() {
        let data = chart_bars(200);
        let last = (data.len() - 1) as f64;
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        // Eine Linie über der Ansicht: ihr Text steht oben rechts.
        let lines = [PriceLine {
            price: 9000.0,
            kind: LineKind::Manual,
            text: "weit oben".into(),
            dashed: false,
        }];
        let opts = OptionDecor {
            expiries: vec![(last + 2.0, "Verfall 18.12.".to_owned())],
            legs: Vec::new(),
        };
        let decor = Decor {
            options: Some(&opts),
            lines: &lines,
            ..Decor::minimal(&index, Tick::of(0.25), METRICS)
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let find = |prefix: &str| {
            scene
                .labels
                .iter()
                .find(|l| l.text.starts_with(prefix))
                .unwrap()
                .clone()
        };
        let (line, mark) = (find("▲"), find("Verfall"));
        let box_h = layout.box_h as i32;
        assert_eq!(line.top, 0);
        assert!(mark.top >= line.top + box_h, "{} {}", mark.top, line.top);
    }
}
