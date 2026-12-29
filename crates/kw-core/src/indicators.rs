//! Die Indikatorenbibliothek und ihre Berechnungen je Chart.
//!
//! Ein Chart (eine Zelle im Raster) hat eine Auswahl von höchstens
//! [`MAX_INDICATORS`] Indikatoren. Sie bleibt beim Wechsel von Symbol oder
//! Kerzengröße und steht je Zelle in `zuletzt.txt` ([`Indicator::word`]).
//!
//! - Der [Katalog](Indicator::MENU) liefert Bezeichnungen, Parameter und
//!   Standardwerte für die Suche, die Eingabe per `/` und die Benutzerdatei.
//!   [`Place::Price`] steht im Chart, [`Place::Volume`] am unteren Rand der
//!   Kerzenfläche und [`Place::Pane`] in einem Bereich mit eigener Skala.
//! - Weitere Berechnungen stehen nach Thema in `trend`, `momentum` und
//!   `volume`. Versetzte Ichimoku-Linien werden erst beim Zeichnen verschoben.
//! - **Formeln** nach den üblichen Definitionen:
//!   SMA über die Schlusskurse; EMA mit `α = 2 / (n + 1)`, begonnen mit dem
//!   ersten Schlusskurs (Codex Indikatoren R1); Bollinger als SMA ± `k` mal
//!   Standardabweichung der Grundgesamtheit (geteilt durch `n`); RSI und
//!   ATR nach Wilder (gleitender Mittelwert mit `α = 1 / n`, begonnen mit
//!   der SMA der ersten `n` Werte); VWAP über `(H + L + C) / 3` mal Volumen
//!   ab Sitzungsbeginn ([`SessionRule`]); MACD als EMA(schnell) −
//!   EMA(langsam) der Schlusskurse, Signal als EMA dieser Linie (beide wie
//!   die EMA mit dem ersten Wert begonnen), Histogramm als MACD − Signal.
//!   Das Volumenprofil hängt am sichtbaren Bereich, nicht an der Kerze; es
//!   wird beim Zeichnen gerechnet ([`crate::volume_profile`]).
//!   TD Sequential ([`Indicator::TdSequential`]) mit Setup, Countdown und
//!   TDST-Linien steht in [`td_sequential`]. Die Jahreseröffnung
//!   ([`Indicator::YearlyOpen`]) rechnet nicht aus den Kerzen des Charts,
//!   sondern aus Tageskerzen von IB ([`yearly_open`]).
//!   Pivots ([`Indicator::Pivots`]): Ein Hoch ist ein Pivot, wenn es
//!   mindestens so hoch ist wie die `links` Hochs davor und höher als die
//!   `rechts` Hochs danach; ein Tief ebenso nach unten. Bei gleich hohen
//!   Hochs zählt so das letzte ([`pivot_at`]). Bestätigt ist ein Pivot erst
//!   mit der `rechts`-ten Kerze danach; der Wert steht an der Kerze des
//!   Pivots, die letzten `rechts` Kerzen haben keinen.
//! - **Inkrementell** ([`IndicatorSet::update`] mit [`Change`]): Bei einer
//!   laufenden Kerze ([`Change::LastBar`]) wird nur der letzte Wert neu
//!   gerechnet, bei einer neuen ([`Change::Appended`]) die beiden letzten.
//!   Jeder Wert hängt nur vom Stand der Kerze davor und einem Fenster von
//!   Kerzen ab; so ist das Ergebnis genau das einer vollen Rechnung.
//! - **Ohne Wert** ist `f64::NAN`: vor der Einschwingzeit, VWAP ohne
//!   Volumen in der Sitzung und VWAP bei Tages- und Wochenkerzen.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::bar::{Bar, BarSize, Change};
use crate::instrument::InstrumentKind;
use crate::volume_profile::ProfileCache;

mod catalog;
mod momentum;
mod td_sequential;
mod trend;
mod volume;
pub use catalog::{Category, IndicatorInfo, Parameter};

pub mod yearly_open;

use td_sequential::TdState;
pub use td_sequential::{
    COUNTDOWN_BARS as TD_COUNTDOWN_BARS, DEFERRED as TD_DEFERRED, SETUP_BARS as TD_SETUP_BARS,
    TD_BUY_COUNTDOWN, TD_BUY_SETUP, TD_LINES, TD_PERFECT, TD_RESISTANCE, TD_SELL_COUNTDOWN,
    TD_SELL_SETUP, TD_SUPPORT,
};

/// Höchstens so viele Indikatoren je Chart.
pub const MAX_INDICATORS: usize = 8;
/// Längste Periode.
pub const MAX_PERIOD: u32 = 1000;
/// Faktoren für Bollinger, Keltner und Supertrend von 0,1 bis 10 in Zehnteln.
pub const MAX_BAND_TENTHS: u32 = 100;
/// Perioden des MACD im Menü: schnell, langsam, Signal.
pub const DEFAULT_MACD: (u32, u32, u32) = (12, 26, 9);
/// Zeilen des Volumenprofils im Menü.
pub const DEFAULT_PROFILE_ROWS: u32 = 24;
/// Wenigste und meiste Zeilen des Volumenprofils.
pub const MIN_PROFILE_ROWS: u32 = 2;
pub const MAX_PROFILE_ROWS: u32 = 200;
/// Kerzen links und rechts eines Pivots im Menü.
pub const DEFAULT_PIVOTS: (u32, u32) = (10, 10);
/// Meiste Kerzen auf einer Seite eines Pivots; jede Kerze prüft beide
/// Seiten, also höchstens doppelt so viele Vergleiche.
pub const MAX_PIVOT_BARS: u32 = 200;

/// Ein Indikator mit seinen Parametern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Indicator {
    /// Volumen als Balken unten in der Kerzenfläche.
    Volume,
    /// Einfacher gleitender Durchschnitt über `n` Schlusskurse.
    Sma(u32),
    /// Exponentieller gleitender Durchschnitt.
    Ema(u32),
    /// Volumengewichteter Durchschnittspreis ab Sitzungsbeginn.
    Vwap,
    /// Bollinger-Bänder: Periode und Breite in Zehnteln der
    /// Standardabweichung (`Bollinger(20, 20)` = 20 Kerzen, 2,0).
    Bollinger(u32, u32),
    /// Relative Stärke nach Wilder, 0 bis 100.
    Rsi(u32),
    /// Average True Range nach Wilder, in Preis.
    Atr(u32),
    /// MACD: Perioden der schnellen und der langsamen EMA und der EMA des
    /// Signals (`Macd(12, 26, 9)`); die schnelle ist kürzer als die
    /// langsame.
    Macd(u32, u32, u32),
    /// Volumenprofil des sichtbaren Bereichs mit so vielen Zeilen.
    VolumeProfile(u32),
    /// Pivot-Hochs und -Tiefs mit so vielen Kerzen links und rechts
    /// (`Pivots(10, 10)`), als Preis über dem Hoch bzw. unter dem Tief.
    Pivots(u32, u32),
    /// TD Sequential: Setup 1 bis 9, Countdown bis 13 und TDST-Linien
    /// ([`td_sequential`]).
    TdSequential,
    /// Jahreseröffnung als beschriftete Linie ([`yearly_open`]); keine
    /// Werte aus den Kerzen des Charts.
    YearlyOpen,
    /// Linear gewichteter gleitender Durchschnitt.
    Wma(u32),
    /// Hull-Durchschnitt mit geglätteter Differenz zweier WMA.
    Hma(u32),
    /// Doppelter exponentieller Durchschnitt.
    Dema(u32),
    /// ATR-Periode und Abstand in Zehnteln der ATR.
    Supertrend(u32, u32),
    /// Wilder-Richtungsindikatoren und Trendstärke (ADX, +DI, −DI).
    Adx(u32),
    /// Tenkan, Kijun, Senkou B und Versatz in Kerzen.
    Ichimoku(u32, u32, u32, u32),
    /// Schritt und Obergrenze des Beschleunigungsfaktors in Hundertsteln.
    ParabolicSar(u32, u32),
    /// Hoch, Tief und Mitte eines rollierenden Fensters.
    Donchian(u32),
    /// EMA-Periode, ATR-Periode und Abstand in Zehnteln der ATR.
    Keltner(u32, u32, u32),
    /// Standardabweichung der Schlusskurse (Grundgesamtheit).
    StdDev(u32),
    /// Spanne, Glättung von %K und Periode für %D.
    Stochastic(u32, u32, u32),
    /// RSI-Periode, Spanne, Glättung von %K und Periode für %D.
    StochRsi(u32, u32, u32, u32),
    Cci(u32),
    Roc(u32),
    Momentum(u32),
    WilliamsR(u32),
    /// Gleitender volumengewichteter Schlusskurs.
    Vwma(u32),
    /// On-Balance Volume.
    Obv,
    /// Money Flow Index.
    Mfi(u32),
    /// Chaikin Money Flow.
    Cmf(u32),
    /// Accumulation/Distribution Line nach Chaikin.
    AdLine,
    /// Aktuelles Volumen relativ zum Mittel der vorigen n Kerzen.
    RelativeVolume(u32),
}

/// Wo ein Indikator steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Im Chart auf der Preisskala.
    Price,
    /// Unten in der Kerzenfläche, eigene unsichtbare Skala.
    Volume,
    /// Eigene Fläche unter dem Chart.
    Pane,
}

/// Liest eine Liste aus `zuletzt.txt` wie `sma20,vol,rsi14`; `-` ist die
/// leere Auswahl. Unlesbare Wörter fallen weg, doppelte auch; höchstens
/// [`MAX_INDICATORS`].
pub fn parse_list(text: &str) -> Vec<Indicator> {
    let mut out: Vec<Indicator> = Vec::new();
    if text.trim() == "-" {
        return out;
    }
    for w in text.split(',') {
        if let Some(i) = Indicator::from_word(w)
            && !out.contains(&i)
            && out.len() < MAX_INDICATORS
        {
            out.push(i);
        }
    }
    out
}

/// Schreibweise einer Auswahl für `zuletzt.txt` ([`parse_list`]).
pub fn list_word(list: &[Indicator]) -> String {
    if list.is_empty() {
        return "-".into();
    }
    list.iter().map(|i| i.word()).collect::<Vec<_>>().join(",")
}

/// Auswahl für einen neuen Chart und für Zellen ohne gespeicherte Auswahl:
/// das Volumen.
pub fn default_list() -> Vec<Indicator> {
    vec![Indicator::Volume]
}

/// Angezeigte oder getippte Variante. Gibt es sie schon, fällt sie weg, sonst kommt sie
/// dazu, solange Platz ist. `true`, wenn sich die Auswahl geändert hat.
pub fn toggle(list: &mut Vec<Indicator>, indicator: Indicator) -> bool {
    if let Some(i) = list.iter().position(|x| *x == indicator) {
        list.remove(i);
        return true;
    }
    if list.len() >= MAX_INDICATORS {
        return false;
    }
    list.push(indicator);
    true
}

/// Schaltet alle Varianten einer Art zusammen um. Für einzelne Varianten
/// aus der Bibliothek oder der Direkteingabe dient [`toggle`].
pub fn toggle_kind(list: &mut Vec<Indicator>, entry: Indicator) -> bool {
    if list.iter().any(|x| x.same_kind(entry)) {
        list.retain(|x| !x.same_kind(entry));
        return true;
    }
    toggle(list, entry)
}

/// Grenze der Sitzungen für VWAP.
///
/// Futures beginnen ihre Sitzung um 17:00 in Chicago (Beginn der
/// Globex-Sitzung); alles andere zählt je Kalendertag in der Börsenzeitzone
/// der jeweiligen Kursreihe. VWAP gibt es nur bei
/// Kerzen unter einem Tag.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRule {
    /// Zeitzone der Sitzungsgrenze.
    pub zone: TimeZone,
    /// Beginn der Sitzung in Sekunden nach Mitternacht dieser Zone.
    pub start: i32,
    /// `false` bei Tages- und Wochenkerzen: VWAP ohne Wert.
    pub intraday: bool,
}

/// Beginn der Futures-Sitzung in Chicago: 17:00.
pub const FUTURES_SESSION_START: i32 = 17 * 3600;

impl SessionRule {
    pub fn new(kind: InstrumentKind, exchange_zone: TimeZone, bar_size: BarSize) -> SessionRule {
        let intraday = !bar_size.is_dated();
        match kind {
            InstrumentKind::Future => SessionRule {
                zone: crate::tz::exchange_zone("US/Central").unwrap_or(exchange_zone),
                start: FUTURES_SESSION_START,
                intraday,
            },
            InstrumentKind::Stock | InstrumentKind::Index => SessionRule {
                zone: exchange_zone,
                start: 0,
                intraday,
            },
        }
    }

    /// Nummer der Sitzung, zu der eine Kerze mit Beginn `time` gehört: der
    /// Tag (seit 1970) ihres Ortsdatums in der Zone, bei einer Uhrzeit ab
    /// `start` (über 0) der Folgetag. Verglichen wird die Uhrzeit vor Ort,
    /// nicht eine abgezogene Dauer, damit die Zeitumstellung keine zweite
    /// Grenze schafft (Codex Indikatoren R1). Zwei Kerzen gehören zur
    /// selben Sitzung, wenn ihre Nummern gleich sind. `None` bei einer Zeit
    /// außerhalb des Bereichs von `jiff`.
    pub fn session_key(&self, time: i64) -> Option<i64> {
        let local = self.zone.to_datetime(Timestamp::from_second(time).ok()?);
        let clock = i32::from(local.hour()) * 3600
            + i32::from(local.minute()) * 60
            + i32::from(local.second());
        let mut date = local.date();
        if self.start > 0 && clock >= self.start {
            date = date.tomorrow().ok()?;
        }
        let epoch = jiff::civil::date(1970, 1, 1);
        Some(i64::from((date - epoch).get_days()))
    }
}

/// Werte eines Indikators je Kerze, gleich lang wie die Reihe;
/// `f64::NAN`, wo keiner ist.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub indicator: Indicator,
    /// Bänder und Kanäle haben Mitte, oberes und unteres Band. Stochastik
    /// und StochRSI führen %K und %D, ADX führt ADX, +DI und −DI. Supertrend
    /// trennt steigende und fallende Abschnitte. Bei Ichimoku stehen Tenkan,
    /// Kijun, Senkou A, Senkou B und Schlusskurs noch ohne Versatz.
    /// Beim MACD folgen auf die Linie Signal und Histogramm ([`MACD_LINE`],
    /// [`MACD_SIGNAL`], [`MACD_HISTOGRAM`]). Pivots enthalten Hochs und Tiefs
    /// ([`PIVOT_HIGH`], [`PIVOT_LOW`]). Volumen und Profil nutzen [`Bar::volume`].
    pub lines: Vec<Vec<f64>>,
    /// Zuletzt gezeichnetes Volumenprofil ([`Indicator::VolumeProfile`]);
    /// [`IndicatorSet`] leert es bei jeder Änderung der Kerzen.
    pub(crate) profile: ProfileCache,
}

impl Output {
    /// Werte eines Indikators ohne gemerktes Profil.
    pub fn new(indicator: Indicator, lines: Vec<Vec<f64>>) -> Output {
        Output {
            indicator,
            lines,
            profile: ProfileCache::default(),
        }
    }
}

/// Linien des MACD in [`Output::lines`].
pub const MACD_LINE: usize = 0;
pub const MACD_SIGNAL: usize = 1;
pub const MACD_HISTOGRAM: usize = 2;

/// Linien der Pivots in [`Output::lines`]: der Preis des Hochs bzw. Tiefs
/// an der Kerze des Pivots, sonst `NaN`.
pub const PIVOT_HIGH: usize = 0;
pub const PIVOT_LOW: usize = 1;

/// Auswahl eines Charts mit ihren Werten.
#[derive(Debug, Clone)]
pub struct IndicatorSet {
    rule: SessionRule,
    outputs: Vec<Output>,
    /// Stände je Indikator, parallel zu `outputs`.
    tracks: Vec<Track>,
    /// Länge der Reihe der letzten Rechnung.
    len: usize,
}

impl IndicatorSet {
    /// Auswahl ohne Kerzen; Werte kommen mit [`Self::update`]. Doppelte
    /// fallen weg, höchstens [`MAX_INDICATORS`] (wie [`Self::set_list`]).
    pub fn new(list: &[Indicator], rule: SessionRule) -> IndicatorSet {
        let (outputs, tracks) = distinct(list)
            .into_iter()
            .map(|indicator| compute(indicator, &rule, &[]))
            .unzip();
        IndicatorSet {
            rule,
            outputs,
            tracks,
            len: 0,
        }
    }

    /// Die Auswahl in ihrer Reihenfolge.
    pub fn list(&self) -> Vec<Indicator> {
        self.outputs.iter().map(|o| o.indicator).collect()
    }

    pub fn rule(&self) -> &SessionRule {
        &self.rule
    }

    /// Werte je Indikator, in der Reihenfolge der Auswahl.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Neue Auswahl: Indikatoren, die bleiben, behalten ihre Werte; neue
    /// werden über die ganze Reihe gerechnet. Doppelte fallen weg,
    /// höchstens [`MAX_INDICATORS`].
    ///
    /// `bars` sind die Kerzen der letzten Rechnung. Ist ihre Länge eine
    /// andere, wird alles neu gerechnet, damit alle Linien gleich lang
    /// bleiben.
    pub fn set_list(&mut self, list: &[Indicator], bars: &[Bar]) {
        let mut old: Vec<Option<(Output, Track)>> = std::mem::take(&mut self.outputs)
            .into_iter()
            .zip(std::mem::take(&mut self.tracks))
            .map(Some)
            .collect();
        let same_len = bars.len() == self.len;
        for indicator in distinct(list) {
            let kept = old
                .iter_mut()
                .find(|o| {
                    o.as_ref()
                        .is_some_and(|(out, _)| out.indicator == indicator)
                })
                .and_then(Option::take)
                .filter(|_| same_len);
            let (output, track) = kept.unwrap_or_else(|| compute(indicator, &self.rule, bars));
            output.profile.clear();
            self.outputs.push(output);
            self.tracks.push(track);
        }
        self.len = bars.len();
    }

    /// Neue Sitzungsregel (anderes Instrument oder andere Kerzengröße):
    /// VWAP neu, wenn sie sich ändert; bei gleicher Regel nichts.
    ///
    /// `bars` sind die Kerzen der letzten Rechnung. Ist ihre Länge eine
    /// andere, wird alles neu gerechnet. Kommen mit der Regel auch neue
    /// Kerzen (Wechsel von Symbol oder Kerzengröße), ist ein neues
    /// [`IndicatorSet`] mit [`Change::Full`] der kürzere Weg.
    pub fn set_rule(&mut self, rule: SessionRule, bars: &[Bar]) {
        if rule == self.rule {
            return;
        }
        self.clear_profiles();
        self.rule = rule;
        if bars.len() != self.len {
            self.compute_all(bars);
            return;
        }
        for (output, track) in self.outputs.iter_mut().zip(&mut self.tracks) {
            if output.indicator == Indicator::Vwap {
                (*output, *track) = compute(Indicator::Vwap, &self.rule, bars);
            }
        }
    }

    /// Nach einer Änderung der Kerzen: [`Change::LastBar`] rechnet den
    /// letzten Wert, [`Change::Appended`] die beiden letzten, alles andere
    /// (oder eine Länge, die nicht passt) die ganze Reihe.
    ///
    /// Bei `LastBar` und `Appended` müssen alle Kerzen vor der bisher
    /// letzten unverändert sein; die bisher letzte darf sich bei `Appended`
    /// noch geändert haben. Ein Schritt kostet dann höchstens O(Periode) je
    /// Indikator.
    pub fn update(&mut self, bars: &[Bar], change: Change) {
        // Ein gemerktes Volumenprofil gilt weiter, wenn sein Bereich vor
        // den geänderten Kerzen endet (Blick in die Historie); bei vollem
        // Ersatz gilt keines mehr (Codex Analyse R2).
        let incremental = match change {
            Change::LastBar => self.len > 0 && bars.len() == self.len,
            Change::Appended => self.len > 0 && bars.len() == self.len + 1,
            _ => false,
        };
        if incremental {
            for output in &self.outputs {
                output.profile.clear_from(self.len - 1);
            }
        } else {
            self.clear_profiles();
        }
        match change {
            Change::LastBar if self.len > 0 && bars.len() == self.len => {
                let i = self.len - 1;
                for (output, track) in self.outputs.iter_mut().zip(&mut self.tracks) {
                    track.last = step(
                        output.indicator,
                        &self.rule,
                        bars,
                        i,
                        track.before_last,
                        &mut output.lines,
                        &mut track.scratch,
                    );
                }
            }
            Change::Appended if self.len > 0 && bars.len() == self.len + 1 => {
                let i = self.len;
                for (output, track) in self.outputs.iter_mut().zip(&mut self.tracks) {
                    for line in output.lines.iter_mut().chain(&mut track.scratch) {
                        line.push(f64::NAN);
                    }
                    let previous = step(
                        output.indicator,
                        &self.rule,
                        bars,
                        i - 1,
                        track.before_last,
                        &mut output.lines,
                        &mut track.scratch,
                    );
                    let last = step(
                        output.indicator,
                        &self.rule,
                        bars,
                        i,
                        previous,
                        &mut output.lines,
                        &mut track.scratch,
                    );
                    track.before_last = previous;
                    track.last = last;
                }
                self.len = bars.len();
            }
            _ => self.compute_all(bars),
        }
    }

    fn clear_profiles(&self) {
        for output in &self.outputs {
            output.profile.clear();
        }
    }

    fn compute_all(&mut self, bars: &[Bar]) {
        for (output, track) in self.outputs.iter_mut().zip(&mut self.tracks) {
            (*output, *track) = compute(output.indicator, &self.rule, bars);
        }
        self.len = bars.len();
    }
}

/// Auswahl ohne Doppelte, höchstens [`MAX_INDICATORS`], in der Reihenfolge
/// des ersten Auftretens.
fn distinct(list: &[Indicator]) -> Vec<Indicator> {
    let mut out: Vec<Indicator> = Vec::with_capacity(MAX_INDICATORS.min(list.len()));
    for &indicator in list {
        if out.len() < MAX_INDICATORS && !out.contains(&indicator) {
            out.push(indicator);
        }
    }
    out
}

/// Zahl der Linien eines Indikators ([`Output::lines`]).
fn line_count(indicator: Indicator) -> usize {
    use Indicator::*;
    match indicator {
        Volume | VolumeProfile(_) | YearlyOpen => 0,
        Bollinger(..) | Macd(..) | Donchian(_) | Keltner(..) | Adx(_) => 3,
        Pivots(..) | Supertrend(..) | Stochastic(..) | StochRsi(..) => 2,
        Ichimoku(..) => 5,
        TdSequential => TD_LINES,
        _ => 1,
    }
}

/// Was ein Indikator nach einer Kerze für die nächste braucht, soweit es
/// nicht im Fenster der Kerzen steht.
#[derive(Debug, Clone, Copy)]
enum Carry {
    /// SMA, Bollinger, Volumen, Volumenprofil, Pivots: nichts; jeder Wert
    /// kommt aus seinem Fenster.
    Nothing,
    /// Letzter Wert von EMA, ATR, OBV oder A/D.
    Value(f64),
    /// RSI: Durchschnitte von Gewinn und Verlust nach Wilder (`NaN` vor der
    /// Einschwingzeit).
    Wilder {
        gain: f64,
        loss: f64,
    },
    /// VWAP: Sitzung der Kerze ([`SessionRule::session_key`]) und Summen
    /// von Preis mal Volumen und von Volumen seit Sitzungsbeginn.
    Session {
        key: Option<i64>,
        price_volume: f64,
        volume: f64,
    },
    /// MACD: Werte der schnellen und der langsamen EMA und des Signals
    /// (`NaN` vor der ersten Kerze).
    Macd {
        fast: f64,
        slow: f64,
        signal: f64,
    },
    /// DEMA (EMA und EMA der EMA) bzw. Keltner (EMA und ATR).
    Pair(f64, f64),
    Supertrend(trend::Supertrend),
    Sar(trend::Sar),
    Adx(trend::Directional),
    /// TD Sequential: Zählungen, Countdowns und TDST-Linien.
    Td(TdState),
}

impl Carry {
    /// Stand vor der ersten Kerze.
    fn start(indicator: Indicator) -> Carry {
        match indicator {
            Indicator::Ema(_) | Indicator::Atr(_) => Carry::Value(f64::NAN),
            Indicator::Obv | Indicator::AdLine => Carry::Value(0.0),
            Indicator::Dema(_) | Indicator::Keltner(..) => Carry::Pair(f64::NAN, f64::NAN),
            Indicator::Rsi(_) | Indicator::StochRsi(..) => Carry::Wilder {
                gain: f64::NAN,
                loss: f64::NAN,
            },
            Indicator::Vwap => Carry::Session {
                key: None,
                price_volume: 0.0,
                volume: 0.0,
            },
            Indicator::Macd(..) => Carry::Macd {
                fast: f64::NAN,
                slow: f64::NAN,
                signal: f64::NAN,
            },
            Indicator::TdSequential => Carry::Td(TdState::START),
            _ => Carry::Nothing,
        }
    }

    fn value(self) -> f64 {
        match self {
            Carry::Value(v) => v,
            _ => f64::NAN,
        }
    }
}

/// Stände eines Indikators an den beiden letzten Kerzen. Der vorletzte
/// reicht, um die letzte Kerze ([`Change::LastBar`]) oder die bisher
/// letzte und eine neue ([`Change::Appended`]) neu zu rechnen.
#[derive(Debug, Clone)]
struct Track {
    /// Zwischenergebnisse mehrstufiger Glättungen. Sie werden bei Live-
    /// Änderungen genau wie die sichtbaren Linien ab dem ersten geänderten
    /// Wert überschrieben, aber nie gezeichnet oder in die Skala einbezogen.
    scratch: Vec<Vec<f64>>,
    /// Nach der vorletzten Kerze; bei einer oder keiner Kerze der Stand vor
    /// der ersten.
    before_last: Carry,
    /// Nach der letzten Kerze.
    last: Carry,
}

/// Ein Indikator voll über alle Kerzen.
fn compute(indicator: Indicator, rule: &SessionRule, bars: &[Bar]) -> (Output, Track) {
    let count = line_count(indicator);
    // Volumen, Volumenprofil und Jahreseröffnung haben weder Linien noch
    // einen Folgezustand. Ein Durchlauf würde nur Carry::Nothing liefern.
    let len = if count == 0 { 0 } else { bars.len() };
    let mut lines = vec![vec![f64::NAN; len]; count];
    let start = Carry::start(indicator);
    let scratch_count = match indicator {
        Indicator::Hma(_) | Indicator::Stochastic(..) => 1,
        Indicator::StochRsi(..) => 2,
        _ => 0,
    };
    let mut track = Track {
        before_last: start,
        last: start,
        scratch: (0..scratch_count).map(|_| vec![f64::NAN; len]).collect(),
    };
    for i in 0..len {
        track.before_last = track.last;
        track.last = step(
            indicator,
            rule,
            bars,
            i,
            track.before_last,
            &mut lines,
            &mut track.scratch,
        );
    }
    (Output::new(indicator, lines), track)
}

/// Rechnet die Werte von Kerze `i` aus dem Stand nach Kerze `i − 1`
/// (`previous`) und einem Fenster der Kerzen bis `i`, schreibt sie in jede
/// Linie an `i` und gibt den Stand nach Kerze `i` zurück. Die Pivots
/// schreiben stattdessen an `i − rechts`: Kerze `i` bestätigt den Pivot
/// dort, und kein anderer Wert hängt an ihr.
///
/// Die einzige Rechnung für den vollen und den inkrementellen Weg; deshalb
/// sind beide bitgleich. Fenstersummen werden jedes Mal frisch gebildet,
/// nie laufend nachgeführt.
fn step(
    indicator: Indicator,
    rule: &SessionRule,
    bars: &[Bar],
    i: usize,
    previous: Carry,
    lines: &mut [Vec<f64>],
    scratch: &mut [Vec<f64>],
) -> Carry {
    match indicator {
        Indicator::Volume | Indicator::VolumeProfile(_) | Indicator::YearlyOpen => Carry::Nothing,
        Indicator::Sma(n) => {
            lines[0][i] = sma(bars, i, n);
            Carry::Nothing
        }
        Indicator::Wma(n) => {
            lines[0][i] = trend::wma(bars, i, n);
            Carry::Nothing
        }
        Indicator::Hma(n) => {
            lines[0][i] = trend::hma(bars, i, n, &mut scratch[0]);
            Carry::Nothing
        }
        Indicator::Dema(n) => {
            let Carry::Pair(first, second) = previous else {
                unreachable!()
            };
            let first = ema(bars, i, n, first);
            let second = smooth(first, n, second);
            lines[0][i] = 2.0 * first - second;
            Carry::Pair(first, second)
        }
        Indicator::Supertrend(n, factor) => trend::supertrend(bars, i, n, factor, previous, lines),
        Indicator::Adx(n) => trend::directional(bars, i, n, previous, lines),
        Indicator::ParabolicSar(step, max) => {
            trend::sar(bars, i, step, max, previous, &mut lines[0])
        }
        Indicator::Ichimoku(t, k, b, _) => {
            // Der Versatz gehört zur Anzeige. Die Werte hängen nur von
            // Kerzen bis i ab und ändern nie die Vergangenheit der Rechnung.
            let midpoint = |n| {
                let (low, high) = trend::extremes(bars, i, n);
                (low + high) / 2.0
            };
            let tenkan = midpoint(t);
            let kijun = midpoint(k);
            lines[0][i] = tenkan;
            lines[1][i] = kijun;
            lines[2][i] = (tenkan + kijun) / 2.0;
            lines[3][i] = midpoint(b);
            lines[4][i] = bars[i].close;
            Carry::Nothing
        }
        Indicator::Donchian(n) => {
            let (low, high) = trend::extremes(bars, i, n);
            lines[0][i] = (high + low) / 2.0;
            lines[1][i] = high;
            lines[2][i] = low;
            Carry::Nothing
        }
        Indicator::Keltner(m, n, factor) => {
            let Carry::Pair(mid, range) = previous else {
                unreachable!()
            };
            let mid = ema(bars, i, m, mid);
            let range = atr(bars, i, n, range);
            let width = f64::from(factor) / 10.0 * range;
            lines[0][i] = mid;
            lines[1][i] = mid + width;
            lines[2][i] = mid - width;
            Carry::Pair(mid, range)
        }
        Indicator::StdDev(n) => {
            lines[0][i] = bands(bars, i, n, 10).1;
            Carry::Nothing
        }
        Indicator::Stochastic(n, k, d) => {
            let raw = &mut scratch[0];
            raw[i] = momentum::stochastic(bars, i, n);
            momentum::smooth_pair(raw, i, k, d, lines);
            Carry::Nothing
        }
        Indicator::StochRsi(r, n, k, d) => {
            let Carry::Wilder { gain, loss } = previous else {
                unreachable!()
            };
            let (gain, loss) = rsi_averages(bars, i, r, gain, loss);
            let [rsi, raw] = scratch else { unreachable!() };
            rsi[i] = rsi_of(gain, loss);
            raw[i] = momentum::stoch_rsi(rsi, i, n);
            momentum::smooth_pair(raw, i, k, d, lines);
            Carry::Wilder { gain, loss }
        }
        Indicator::Cci(n) => {
            lines[0][i] = momentum::cci(bars, i, n);
            Carry::Nothing
        }
        Indicator::Roc(n) | Indicator::Momentum(n) => {
            lines[0][i] = momentum::change(bars, i, n, matches!(indicator, Indicator::Roc(_)));
            Carry::Nothing
        }
        Indicator::WilliamsR(n) => {
            lines[0][i] = momentum::stochastic(bars, i, n) - 100.0;
            Carry::Nothing
        }
        Indicator::Vwma(n) => {
            lines[0][i] = volume::vwma(bars, i, n);
            Carry::Nothing
        }
        Indicator::Obv | Indicator::AdLine => {
            let delta = if indicator == Indicator::Obv {
                volume::signed_volume(bars, i)
            } else {
                volume::flow(&bars[i])
            };
            let sum = previous.value() + delta;
            lines[0][i] = sum;
            Carry::Value(sum)
        }
        Indicator::Mfi(n) => {
            lines[0][i] = volume::mfi(bars, i, n);
            Carry::Nothing
        }
        Indicator::Cmf(n) => {
            lines[0][i] = volume::cmf(bars, i, n);
            Carry::Nothing
        }
        Indicator::RelativeVolume(n) => {
            lines[0][i] = volume::relative(bars, i, n);
            Carry::Nothing
        }
        Indicator::Bollinger(n, k) => {
            let (mid, width) = bands(bars, i, n, k);
            lines[0][i] = mid;
            lines[1][i] = mid + width;
            lines[2][i] = mid - width;
            Carry::Nothing
        }
        Indicator::Ema(n) => {
            let v = ema(bars, i, n, previous.value());
            lines[0][i] = v;
            Carry::Value(v)
        }
        Indicator::Atr(n) => {
            let v = atr(bars, i, n, previous.value());
            lines[0][i] = v;
            Carry::Value(v)
        }
        Indicator::Rsi(n) => {
            let (gain, loss) = match previous {
                Carry::Wilder { gain, loss } => (gain, loss),
                _ => (f64::NAN, f64::NAN),
            };
            let (gain, loss) = rsi_averages(bars, i, n, gain, loss);
            lines[0][i] = rsi_of(gain, loss);
            Carry::Wilder { gain, loss }
        }
        Indicator::Vwap => {
            let (carry, v) = vwap(rule, bars, i, previous);
            lines[0][i] = v;
            carry
        }
        Indicator::Macd(fast_n, slow_n, signal_n) => {
            let (fast, slow, signal) = match previous {
                Carry::Macd { fast, slow, signal } => (fast, slow, signal),
                _ => (f64::NAN, f64::NAN, f64::NAN),
            };
            let fast = ema(bars, i, fast_n, fast);
            let slow = ema(bars, i, slow_n, slow);
            let line = fast - slow;
            let signal = smooth(line, signal_n, if i == 0 { f64::NAN } else { signal });
            lines[MACD_LINE][i] = line;
            lines[MACD_SIGNAL][i] = signal;
            lines[MACD_HISTOGRAM][i] = line - signal;
            Carry::Macd { fast, slow, signal }
        }
        Indicator::Pivots(left, right) => {
            pivots_at(bars, i, left, right, lines);
            Carry::Nothing
        }
        Indicator::TdSequential => {
            let previous = match previous {
                Carry::Td(state) => state,
                _ => TdState::START,
            };
            Carry::Td(td_sequential::step(bars, i, previous, lines))
        }
    }
}

/// Periode als Index-Länge; `None` bei 0 (kommt aus keiner Eingabe).
fn length(n: u32) -> Option<usize> {
    usize::try_from(n).ok().filter(|&n| n > 0)
}

/// Die letzten `n` Kerzen bis `i`, wenn es so viele gibt.
fn window<T>(bars: &[T], i: usize, n: u32) -> Option<&[T]> {
    let n = length(n)?;
    (i + 1 >= n).then(|| &bars[i + 1 - n..=i])
}

/// Summe der Schlusskurse, von vorn nach hinten.
fn close_sum(window: &[Bar]) -> f64 {
    let mut sum = 0.0;
    for bar in window {
        sum += bar.close;
    }
    sum
}

/// SMA(n) an `i`: Mittel der letzten `n` Schlusskurse.
fn sma(bars: &[Bar], i: usize, n: u32) -> f64 {
    match window(bars, i, n) {
        Some(w) => close_sum(w) / f64::from(n),
        None => f64::NAN,
    }
}

/// Bollinger an `i`: Mitte (bitgleich [`sma`]) und Breite `k / 10` mal
/// Standardabweichung der Grundgesamtheit der letzten `n` Schlusskurse.
fn bands(bars: &[Bar], i: usize, n: u32, k_tenths: u32) -> (f64, f64) {
    let Some(w) = window(bars, i, n) else {
        return (f64::NAN, f64::NAN);
    };
    let count = f64::from(n);
    let mid = close_sum(w) / count;
    let mut squares = 0.0;
    for bar in w {
        let d = bar.close - mid;
        squares += d * d;
    }
    let deviation = (squares / count).sqrt();
    (mid, f64::from(k_tenths) / 10.0 * deviation)
}

/// EMA(n) an `i` aus dem Wert an `i − 1`: an der ersten Kerze ihr
/// Schlusskurs, danach `α·c + (1 − α)·vorher` mit `α = 2 / (n + 1)`.
fn ema(bars: &[Bar], i: usize, n: u32, previous: f64) -> f64 {
    smooth(bars[i].close, n, if i == 0 { f64::NAN } else { previous })
}

/// Ein Schritt der EMA(n) über einen Wert `x`: ohne endlichen Wert davor
/// `x` selbst, sonst `α·x + (1 − α)·vorher` mit `α = 2 / (n + 1)`;
/// Periode 0 ergibt `NaN`. Ist `x` gleich dem Wert davor, bleibt dieser
/// genau: Die Formel ergäbe ihn nur bis auf Rundung, und bei flachen
/// Kursen bliebe ein MACD von etwa 1e-14 statt 0 (Codex Analyse R1).
fn smooth(x: f64, n: u32, previous: f64) -> f64 {
    if length(n).is_none() {
        return f64::NAN;
    }
    if !previous.is_finite() {
        return x;
    }
    if x == previous {
        return previous;
    }
    let alpha = 2.0 / (f64::from(n) + 1.0);
    alpha * x + (1.0 - alpha) * previous
}

/// Gewinn und Verlust der Änderung von Kerze `j − 1` zu `j` (`j ≥ 1`).
fn gain_loss(bars: &[Bar], j: usize) -> (f64, f64) {
    let d = bars[j].close - bars[j - 1].close;
    if d > 0.0 {
        (d, 0.0)
    } else if d < 0.0 {
        (0.0, -d)
    } else {
        (0.0, 0.0)
    }
}

/// Wilders Durchschnitte von Gewinn und Verlust an `i` aus denen an
/// `i − 1`: bei `i = n` das Mittel über die Änderungen `1..=n`, danach
/// `(vorher·(n − 1) + x) / n`. Davor `NaN`.
fn rsi_averages(bars: &[Bar], i: usize, n: u32, gain: f64, loss: f64) -> (f64, f64) {
    let Some(len) = length(n) else {
        return (f64::NAN, f64::NAN);
    };
    if i < len {
        return (f64::NAN, f64::NAN);
    }
    let count = f64::from(n);
    if i == len {
        let (mut gains, mut losses) = (0.0, 0.0);
        for j in 1..=i {
            let (g, l) = gain_loss(bars, j);
            gains += g;
            losses += l;
        }
        return (gains / count, losses / count);
    }
    let (g, l) = gain_loss(bars, i);
    let keep = count - 1.0;
    ((gain * keep + g) / count, (loss * keep + l) / count)
}

/// RSI aus Wilders Durchschnitten: 100 ohne Verlust (auch flach), 0 ohne
/// Gewinn, sonst `100 − 100 / (1 + Gewinn / Verlust)`.
fn rsi_of(gain: f64, loss: f64) -> f64 {
    if gain.is_nan() || loss.is_nan() {
        f64::NAN
    } else if loss == 0.0 {
        100.0
    } else if gain == 0.0 {
        0.0
    } else {
        100.0 - 100.0 / (1.0 + gain / loss)
    }
}

/// True Range von Kerze `j`: bei der ersten Hoch − Tief, sonst das größte
/// aus Hoch − Tief, |Hoch − Schluss davor| und |Tief − Schluss davor|.
fn true_range(bars: &[Bar], j: usize) -> f64 {
    let bar = &bars[j];
    let range = bar.high - bar.low;
    if j == 0 {
        return range;
    }
    let close = bars[j - 1].close;
    range
        .max((bar.high - close).abs())
        .max((bar.low - close).abs())
}

/// ATR(n) an `i` aus dem Wert an `i − 1`: bei `i = n − 1` das Mittel der
/// True Ranges `0..=n − 1`, danach `(vorher·(n − 1) + TR) / n`.
fn atr(bars: &[Bar], i: usize, n: u32, previous: f64) -> f64 {
    let Some(len) = length(n) else {
        return f64::NAN;
    };
    if i + 1 < len {
        return f64::NAN;
    }
    let count = f64::from(n);
    if i + 1 == len {
        let mut sum = 0.0;
        for j in 0..=i {
            sum += true_range(bars, j);
        }
        return sum / count;
    }
    (previous * (count - 1.0) + true_range(bars, i)) / count
}

/// VWAP an `i` aus den Summen an `i − 1`: Kerze `i` beginnt eine Sitzung,
/// wenn sie die erste ist, ihre Zeit keine Sitzung hat oder eine andere als
/// die Kerze davor. Ohne Volumen seit Sitzungsbeginn und bei Tages- und
/// Wochenkerzen `NaN`.
fn vwap(rule: &SessionRule, bars: &[Bar], i: usize, previous: Carry) -> (Carry, f64) {
    if !rule.intraday {
        return (Carry::start(Indicator::Vwap), f64::NAN);
    }
    let (previous_key, sum_pv, sum_v) = match previous {
        Carry::Session {
            key,
            price_volume,
            volume,
        } => (key, price_volume, volume),
        _ => (None, 0.0, 0.0),
    };
    let bar = &bars[i];
    let key = rule.session_key(bar.time);
    let fresh = i == 0 || key.is_none() || key != previous_key;
    let price_volume = (bar.high + bar.low + bar.close) / 3.0 * bar.volume;
    let (price_volume, volume) = if fresh {
        (price_volume, bar.volume)
    } else {
        (sum_pv + price_volume, sum_v + bar.volume)
    };
    let value = if volume > 0.0 {
        price_volume / volume
    } else {
        f64::NAN
    };
    (
        Carry::Session {
            key,
            price_volume,
            volume,
        },
        value,
    )
}

/// Pivots an Kerze `c = i − right`, bestätigt mit Kerze `i`: Hoch und Tief
/// von `c`, wenn sie Pivots sind ([`pivot_at`]), sonst `NaN`. Vor der
/// `left`-ten Kerze und bei Seite 0 nichts.
fn pivots_at(bars: &[Bar], i: usize, left: u32, right: u32, lines: &mut [Vec<f64>]) {
    let (Some(left), Some(right)) = (length(left), length(right)) else {
        return;
    };
    let Some(c) = i.checked_sub(right) else {
        return;
    };
    if c < left {
        return;
    }
    let window = &bars[c - left..=i];
    lines[PIVOT_HIGH][c] = if pivot_at(window, left, |b| b.high) {
        bars[c].high
    } else {
        f64::NAN
    };
    lines[PIVOT_LOW][c] = if pivot_at(window, left, |b| -b.low) {
        bars[c].low
    } else {
        f64::NAN
    };
}

/// `true`, wenn `value` an `window[center]` mindestens so groß ist wie an
/// jeder Kerze davor und größer als an jeder danach. Von gleich hohen
/// Hochs gilt so nur das letzte; ein Tief prüft `−low`. Ein Wert, der
/// nicht endlich ist, ist nie ein Pivot.
fn pivot_at(window: &[Bar], center: usize, value: impl Fn(&Bar) -> f64) -> bool {
    let v = value(&window[center]);
    v.is_finite()
        && window[..center].iter().all(|b| value(b) <= v)
        && window[center + 1..].iter().all(|b| value(b) < v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_and_words_round_trip() {
        let cases = [
            ("sma 50", Indicator::Sma(50), "sma50", "SMA 50"),
            ("SMA50", Indicator::Sma(50), "sma50", "SMA 50"),
            ("ma", Indicator::Sma(20), "sma20", "SMA 20"),
            ("ema 9", Indicator::Ema(9), "ema9", "EMA 9"),
            ("ema", Indicator::Ema(20), "ema20", "EMA 20"),
            ("vwap", Indicator::Vwap, "vwap", "VWAP"),
            ("Vol", Indicator::Volume, "vol", "Vol"),
            ("volumen", Indicator::Volume, "vol", "Vol"),
            ("bb", Indicator::Bollinger(20, 20), "bb20-2", "BB 20 2"),
            (
                "bb 20 2.5",
                Indicator::Bollinger(20, 25),
                "bb20-2.5",
                "BB 20 2.5",
            ),
            (
                "bb20 2,5",
                Indicator::Bollinger(20, 25),
                "bb20-2.5",
                "BB 20 2.5",
            ),
            (
                "bollinger 10",
                Indicator::Bollinger(10, 20),
                "bb10-2",
                "BB 10 2",
            ),
            ("rsi", Indicator::Rsi(14), "rsi14", "RSI 14"),
            ("rsi 9", Indicator::Rsi(9), "rsi9", "RSI 9"),
            ("atr 14", Indicator::Atr(14), "atr14", "ATR 14"),
            (
                "macd 12 26 9",
                Indicator::Macd(12, 26, 9),
                "macd12-26-9",
                "MACD 12 26 9",
            ),
            (
                "MACD",
                Indicator::Macd(12, 26, 9),
                "macd12-26-9",
                "MACD 12 26 9",
            ),
            (
                "macd5 35",
                Indicator::Macd(5, 35, 9),
                "macd5-35-9",
                "MACD 5 35 9",
            ),
            (
                "macd 1 2 1",
                Indicator::Macd(1, 2, 1),
                "macd1-2-1",
                "MACD 1 2 1",
            ),
            ("vp 24", Indicator::VolumeProfile(24), "vp24", "VP 24"),
            ("VP", Indicator::VolumeProfile(24), "vp24", "VP 24"),
            ("vp50", Indicator::VolumeProfile(50), "vp50", "VP 50"),
            ("profil 2", Indicator::VolumeProfile(2), "vp2", "VP 2"),
            (
                "volumenprofil 200",
                Indicator::VolumeProfile(200),
                "vp200",
                "VP 200",
            ),
            (
                "pivots",
                Indicator::Pivots(10, 10),
                "piv10-10",
                "Pivots 10 10",
            ),
            ("piv 5", Indicator::Pivots(5, 5), "piv5-5", "Pivots 5 5"),
            (
                "Pivot 10 3",
                Indicator::Pivots(10, 3),
                "piv10-3",
                "Pivots 10 3",
            ),
            ("piv4 2", Indicator::Pivots(4, 2), "piv4-2", "Pivots 4 2"),
            (
                "pivots 200 1",
                Indicator::Pivots(200, 1),
                "piv200-1",
                "Pivots 200 1",
            ),
            ("td", Indicator::TdSequential, "td", "TD Seq"),
            ("TDSEQ", Indicator::TdSequential, "td", "TD Seq"),
            ("tdsequential", Indicator::TdSequential, "td", "TD Seq"),
            ("yo", Indicator::YearlyOpen, "yo", "YO"),
            ("Jahr", Indicator::YearlyOpen, "yo", "YO"),
        ];
        for (typed, indicator, word, label) in cases {
            assert_eq!(Indicator::parse(typed), Some(indicator), "{typed}");
            assert_eq!(indicator.word(), word);
            assert_eq!(indicator.label(), label);
            assert_eq!(Indicator::from_word(word), Some(indicator), "{word}");
        }
    }

    #[test]
    fn bad_input_is_nothing() {
        for typed in [
            "",
            "sma 0",
            "sma -5",
            "sma 1001",
            "sma 20 30",
            "vwap 5",
            "vol 3",
            "bb 1",
            "bb 20 0",
            "bb 20 10.5",
            "bb 20 2.55",
            "bb 20 2 3",
            "rsi x",
            "foo",
            "spy",
            "sma 2.5",
            // MACD: die schnelle EMA kürzer als die langsame, eine Zahl ist
            // mehrdeutig, höchstens drei.
            "macd 26 12 9",
            "macd 12 12 9",
            "macd 12",
            "macd 12 26 9 3",
            "macd 0 26 9",
            "macd 12 26 0",
            "macd 12 1001 9",
            "macd 12 26 x",
            // Volumenprofil: 2 bis 200 Zeilen, eine Zahl.
            "vp 0",
            "vp 1",
            "vp 201",
            "vp 24 2",
            "vp -3",
            // Pivots: je Seite 1 bis 200, höchstens zwei Zahlen.
            "piv 0",
            "pivots 5 0",
            "pivots 201",
            "piv 3 201",
            "piv 1 2 3",
            "pivots x",
            // TD Sequential hat keine Zahlen.
            "td 9",
            "td 9 13",
            // Die Jahreseröffnung hat keine Zahlen.
            "yo 2026",
        ] {
            assert_eq!(Indicator::parse(typed), None, "{typed}");
        }
        for word in [
            "",
            "bb20",
            "bb-2",
            "rsi0",
            "xyz9",
            "vol5",
            "macd12-26",
            "macd26-12-9",
            "macd12-26-9-1",
            "macd",
            "macd12--9",
            "vp1",
            "vp201",
            "piv10",
            "piv10-",
            "piv0-3",
            "piv3-201",
            "piv1-2-3",
            "td9",
            "yo1",
        ] {
            assert_eq!(Indicator::from_word(word), None, "{word}");
        }
    }

    #[test]
    fn new_kinds_have_their_places_and_menu_entries() {
        assert_eq!(Indicator::Macd(12, 26, 9).place(), Place::Pane);
        assert_eq!(Indicator::VolumeProfile(24).place(), Place::Price);
        assert!(Indicator::MENU.contains(&Indicator::Macd(12, 26, 9)));
        assert!(Indicator::MENU.contains(&Indicator::VolumeProfile(24)));
        // Die bisherigen Einträge behalten ihre Reihenfolge.
        assert_eq!(
            Indicator::MENU[7..12],
            [
                Indicator::Macd(12, 26, 9),
                Indicator::VolumeProfile(24),
                Indicator::Pivots(10, 10),
                Indicator::TdSequential,
                Indicator::YearlyOpen
            ]
        );
        assert_eq!(Indicator::TdSequential.place(), Place::Price);
        assert_eq!(Indicator::YearlyOpen.place(), Place::Price);
        assert_eq!(Indicator::Pivots(10, 10).place(), Place::Price);
        assert!(Indicator::Pivots(3, 2).same_kind(Indicator::Pivots(10, 10)));
        assert!(Indicator::Macd(5, 35, 5).same_kind(Indicator::Macd(12, 26, 9)));
        assert!(!Indicator::VolumeProfile(24).same_kind(Indicator::Volume));
        // In einer Liste aus `zuletzt.txt`.
        let list = parse_list("vol,macd12-26-9,vp24,macd5-35-5");
        assert_eq!(
            list,
            [
                Indicator::Volume,
                Indicator::Macd(12, 26, 9),
                Indicator::VolumeProfile(24),
                Indicator::Macd(5, 35, 5)
            ]
        );
        assert_eq!(list_word(&list), "vol,macd12-26-9,vp24,macd5-35-5");
    }

    #[test]
    fn lists_are_read_and_written_without_doubles() {
        let list = parse_list("sma20,vol,foo,sma20,rsi14,bb20-2.5");
        assert_eq!(
            list,
            [
                Indicator::Sma(20),
                Indicator::Volume,
                Indicator::Rsi(14),
                Indicator::Bollinger(20, 25)
            ]
        );
        assert_eq!(list_word(&list), "sma20,vol,rsi14,bb20-2.5");
        assert_eq!(parse_list("-"), []);
        assert_eq!(list_word(&[]), "-");
        let many = (1..=20).map(|n| format!("sma{n}")).collect::<Vec<_>>();
        assert_eq!(parse_list(&many.join(",")).len(), MAX_INDICATORS);
    }

    #[test]
    fn individual_and_group_toggles_preserve_other_kinds() {
        let mut list = default_list();
        assert!(toggle(&mut list, Indicator::Sma(50)));
        assert!(toggle(&mut list, Indicator::Sma(200)));
        assert_eq!(
            list,
            [Indicator::Volume, Indicator::Sma(50), Indicator::Sma(200)]
        );
        assert!(toggle(&mut list, Indicator::Sma(50)));
        assert_eq!(list, [Indicator::Volume, Indicator::Sma(200)]);
        // Der Gruppenbefehl wirkt auf alle SMA-Varianten.
        assert!(toggle_kind(&mut list, Indicator::Sma(20)));
        assert_eq!(list, [Indicator::Volume]);
        assert!(toggle_kind(&mut list, Indicator::Sma(20)));
        assert_eq!(list, [Indicator::Volume, Indicator::Sma(20)]);
        let mut full: Vec<Indicator> = (1..=8).map(Indicator::Ema).collect();
        assert!(!toggle(&mut full, Indicator::Rsi(14)), "voll");
    }

    #[test]
    fn futures_sessions_start_at_five_in_chicago() {
        let chicago = crate::tz::exchange_zone("US/Central").unwrap();
        let rule = SessionRule::new(InstrumentKind::Future, chicago.clone(), BarSize::M5);
        let at = |y, m, d, h, min| {
            chicago
                .to_timestamp(jiff::civil::date(y, m, d).at(h, min, 0, 0))
                .unwrap()
                .as_second()
        };
        // Montag 16:55 gehört zur Sitzung, die Sonntag 17:00 begann; Montag
        // 17:00 beginnt die nächste.
        let sunday = rule.session_key(at(2026, 12, 6, 17, 0));
        assert_eq!(rule.session_key(at(2026, 12, 7, 16, 55)), sunday);
        assert_ne!(rule.session_key(at(2026, 12, 7, 17, 0)), sunday);
        assert_eq!(
            rule.session_key(at(2026, 12, 7, 17, 0)),
            rule.session_key(at(2026, 12, 8, 8, 30))
        );
        // Zeitumstellung am Sonntag, 8. März und 1. November 2026: Die
        // Sitzung ab 17:00 bleibt eine (Codex Indikatoren R1).
        for (m, d) in [(3, 8), (11, 1)] {
            let open = rule.session_key(at(2026, m, d, 17, 0));
            assert_eq!(rule.session_key(at(2026, m, d, 18, 0)), open);
            assert_eq!(rule.session_key(at(2026, m, d, 23, 55)), open);
            assert_ne!(rule.session_key(at(2026, m, d, 16, 55)), open);
        }
        // Aktien: Kalendertag in New York.
        let ny = crate::tz::exchange_zone("US/Eastern").unwrap();
        let stock = SessionRule::new(InstrumentKind::Stock, ny.clone(), BarSize::M1);
        let t = |d, h| {
            ny.to_timestamp(jiff::civil::date(2026, 12, d).at(h, 0, 0, 0))
                .unwrap()
                .as_second()
        };
        assert_eq!(stock.session_key(t(7, 9)), stock.session_key(t(7, 15)));
        assert_ne!(stock.session_key(t(7, 15)), stock.session_key(t(8, 9)));
        assert!(!SessionRule::new(InstrumentKind::Stock, ny, BarSize::D1).intraday);
    }

    // ---- Rechnung ----------------------------------------------------------

    const NAN: f64 = f64::NAN;

    fn ny() -> TimeZone {
        crate::tz::exchange_zone("US/Eastern").unwrap()
    }

    fn chicago() -> TimeZone {
        crate::tz::exchange_zone("US/Central").unwrap()
    }

    /// Sekunden einer Ortszeit in `zone`.
    fn at(zone: &TimeZone, d: i8, h: i8, min: i8) -> i64 {
        zone.to_timestamp(jiff::civil::date(2026, 12, d).at(h, min, 0, 0))
            .unwrap()
            .as_second()
    }

    /// Aktie, 5-Minuten-Kerzen; für alles außer VWAP ohne Bedeutung.
    fn stock_rule() -> SessionRule {
        SessionRule::new(InstrumentKind::Stock, ny(), BarSize::M5)
    }

    fn future_rule() -> SessionRule {
        SessionRule::new(InstrumentKind::Future, chicago(), BarSize::M5)
    }

    /// Erfundene, gültige Kerze; Eröffnung gleich Schluss.
    fn candle(time: i64, high: f64, low: f64, close: f64, volume: f64) -> Bar {
        let bar = Bar {
            time,
            open: close,
            high,
            low,
            close,
            volume,
        };
        bar.validate().unwrap();
        bar
    }

    /// Kerzen im 5-Minuten-Takt aus Schlusskursen (Hoch = Tief = Schluss).
    fn closes(values: &[f64]) -> Vec<Bar> {
        let t0 = at(&ny(), 7, 10, 0);
        values
            .iter()
            .enumerate()
            .map(|(i, &c)| candle(t0 + 300 * i as i64, c, c, c, 100.0))
            .collect()
    }

    fn full(list: &[Indicator], rule: SessionRule, bars: &[Bar]) -> IndicatorSet {
        let mut set = IndicatorSet::new(list, rule);
        set.update(bars, Change::Full);
        set
    }

    /// Linien eines einzelnen Indikators, voll gerechnet.
    fn lines_of(indicator: Indicator, rule: SessionRule, bars: &[Bar]) -> Vec<Vec<f64>> {
        full(&[indicator], rule, bars).outputs()[0].lines.clone()
    }

    fn line(indicator: Indicator, bars: &[Bar]) -> Vec<f64> {
        let mut lines = lines_of(indicator, stock_rule(), bars);
        assert_eq!(lines.len(), 1, "{indicator}");
        lines.remove(0)
    }

    /// Gleich bis auf Rundung, NaN genau an denselben Stellen.
    #[track_caller]
    fn assert_close(actual: &[f64], expected: &[f64]) {
        assert_eq!(actual.len(), expected.len(), "{actual:?}");
        for (i, (&a, &e)) in actual.iter().zip(expected).enumerate() {
            if e.is_nan() {
                assert!(a.is_nan(), "Index {i}: {a} statt NaN in {actual:?}");
            } else {
                assert!(
                    (a - e).abs() <= 1e-9 * e.abs().max(1.0),
                    "Index {i}: {a} statt {e} in {actual:?}"
                );
            }
        }
    }

    fn same_value(a: f64, b: f64) -> bool {
        (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
    }

    #[test]
    fn every_library_entry_round_trips_and_has_a_live_test() {
        let mut names = std::collections::HashSet::new();
        for (i, study) in Indicator::MENU.iter().copied().enumerate() {
            assert!(!Indicator::MENU[..i].iter().any(|e| e.same_kind(study)));
            assert!(
                ALL_KINDS.iter().flatten().any(|e| e.same_kind(study)),
                "{study}"
            );
            let info = study.info();
            for name in std::iter::once(info.code).chain(info.aliases.iter().copied()) {
                assert!(names.insert(name), "{name}");
                assert_eq!(Indicator::parse(name), Some(study));
            }
            assert_eq!(Indicator::parse(&study.command()[1..]), Some(study));
            assert_eq!(Indicator::from_word(&study.word()), Some(study));
            let mut args = study.arguments();
            for (j, field) in study.parameters().iter().enumerate() {
                for bad in ["0", "-1", "3,14", "1.2.3", "1001", "NaN", "5a", ""] {
                    args[j] = bad.to_owned();
                    assert!(study.configured(&args).is_none(), "{study} {args:?}");
                }
                for n in [field.min, field.max] {
                    args[j] = field.format(n);
                    if let Some(other) = study.configured(&args) {
                        assert_eq!(other.standard(), study);
                        assert_eq!(Indicator::from_word(&other.word()), Some(other));
                        assert_eq!(Indicator::parse(&other.command()[1..]), Some(other));
                    } else {
                        assert!(
                            matches!(study, Indicator::Macd(..) | Indicator::ParabolicSar(..)),
                            "{study} {args:?}"
                        );
                    }
                }
                args[j] = field.format(field.value);
            }
        }
        for chunk in Indicator::MENU.chunks(MAX_INDICATORS) {
            assert_eq!(parse_list(&list_word(chunk)), chunk);
        }
        assert_eq!(
            Indicator::parse("kc 21 9 2,5"),
            Some(Indicator::Keltner(21, 9, 25))
        );
        assert_eq!(
            Indicator::parse("stoch14 1"),
            Some(Indicator::Stochastic(14, 1, 3))
        );
        assert_eq!(
            Indicator::parse("supertrend 7 1.5"),
            Some(Indicator::Supertrend(7, 15))
        );
        for invalid in [
            "hma 1",
            "dema -1",
            "stochrsi 14 2 0",
            "st 10 0",
            "kc 20 1 11",
            "obv 1",
            "adl 1",
        ] {
            assert!(Indicator::parse(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn ichimoku_keeps_each_midpoint_at_its_calculation_bar() {
        let bars = closes(&[10., 14., 11., 16., 21.]);
        let lines = lines_of(Indicator::Ichimoku(2, 3, 4, 2), stock_rule(), &bars);
        assert_close(&lines[0], &[NAN, 12., 12.5, 13.5, 18.5]);
        assert_close(&lines[1], &[NAN, NAN, 12., 13.5, 16.]);
        assert_close(&lines[2], &[NAN, NAN, 12.25, 13.5, 17.25]);
        assert_close(&lines[3], &[NAN, NAN, NAN, 13., 16.]);
        assert_close(&lines[4], &[10., 14., 11., 16., 21.]);
    }

    #[test]
    fn parabolic_sar_limits_acceleration_reverses_and_resets_the_step() {
        use Indicator::ParabolicSar;
        // Zunächst begrenzen die vorigen Tiefs den SAR auf 10. Das
        // nächste Extrem hebt die Beschleunigung bis zur Grenze 0,15.
        let bars = closes(&[10., 11., 12., 13., 9., 8., 7., 14.]);
        assert_close(
            &line(ParabolicSar(10, 15), &bars),
            &[NAN, 10., 10., 10.3, 13., 13., 12.25, 7.],
        );
        assert_eq!(
            Indicator::parse("psar 0,02 0.20"),
            Some(ParabolicSar(2, 20))
        );
        assert_eq!(Indicator::parse("sar 0.3 0.2"), None);
        assert_eq!(Indicator::parse("sar 0.022 0.2"), None);
        let falling = closes(&[21., 20., 19., 18., 17.]);
        assert_close(
            &line(ParabolicSar(2, 20), &falling),
            &[NAN, 21., 21., 20.92, 20.7448],
        );
    }

    #[test]
    fn weighted_and_double_averages_and_channels_use_complete_windows() {
        use Indicator::*;
        let bars = closes(&[1., 2., 3., 4., 5.]);
        assert_close(
            &line(Wma(3), &bars),
            &[NAN, NAN, 14. / 6., 20. / 6., 26. / 6.],
        );
        assert_close(&line(Hma(4), &bars), &[NAN, NAN, NAN, NAN, 5.]);
        assert_close(&line(Dema(3), &bars), &[1., 1.75, 2.75, 3.8125, 4.875]);
        assert_close(&line(StdDev(2), &bars), &[NAN, 0.5, 0.5, 0.5, 0.5]);
        let dc = lines_of(Donchian(2), stock_rule(), &bars);
        assert_close(&dc[0], &[NAN, 1.5, 2.5, 3.5, 4.5]);
        assert_close(&dc[1], &[NAN, 2., 3., 4., 5.]);
        assert_close(&dc[2], &[NAN, 1., 2., 3., 4.]);
        let kc = lines_of(Keltner(3, 2, 20), stock_rule(), &bars[..3]);
        assert_close(&kc[0], &[1., 1.5, 2.25]);
        assert_close(&kc[1], &[NAN, 2.5, 3.75]);
        assert_close(&kc[2], &[NAN, 0.5, 0.75]);
    }

    #[test]
    fn supertrend_changes_sides_and_directional_index_uses_wilder_smoothing() {
        let bars = closes(&[10., 11., 13., 9., 10., 7.]);
        let st = lines_of(Indicator::Supertrend(1, 10), stock_rule(), &bars);
        assert_close(&st[0], &[NAN, 10., 11., NAN, NAN, NAN]);
        assert_close(&st[1], &[10., NAN, NAN, 13., 11., 10.]);
        let bars = closes(&[10., 12., 14., 12., 10., 11.]);
        let adx = lines_of(Indicator::Adx(2), stock_rule(), &bars);
        assert_close(&adx[0], &[NAN, NAN, NAN, 50., 50., 25.]);
        assert_close(&adx[1], &[NAN, NAN, 100., 50., 25., 50.]);
        assert_close(&adx[2], &[NAN, NAN, 0., 50., 75., 50.]);
        // Gleich weit in beide Richtungen zählt für keine davon.
        let both = highs_lows(&[4., 5., 6.], &[3., 2., 1.]);
        for l in lines_of(Indicator::Adx(1), stock_rule(), &both) {
            assert_close(&l, &[NAN, 0., 0.]);
        }
    }

    #[test]
    fn stochastic_curves_have_separate_warmup_and_use_the_correct_input() {
        use Indicator::*;
        let bars: Vec<_> = [2., 6., 8., 2., 4., 0.]
            .into_iter()
            .enumerate()
            .map(|(i, v)| candle(i as i64, 11., 1., v + 1., 1.))
            .collect();
        let st = lines_of(Stochastic(2, 2, 2), stock_rule(), &bars);
        assert_close(&st[0], &[NAN, NAN, 70., 50., 30., 20.]);
        assert_close(&st[1], &[NAN, NAN, NAN, 60., 40., 25.]);
        assert_close(
            &line(WilliamsR(2), &bars),
            &[NAN, -40., -20., -80., -60., -100.],
        );
        let bars = closes(&[1., 2., 1., 2., 1., 2.]);
        let sr = lines_of(StochRsi(2, 2, 1, 2), stock_rule(), &bars);
        assert_close(&sr[0], &[NAN, NAN, NAN, 100., 0., 100.]);
        assert_close(&sr[1], &[NAN, NAN, NAN, NAN, 50., 50.]);
        // Formeln können auch null ergeben. Die Validierung echter IB-
        // Kerzen bleibt positiv.
        let mut bars = closes(&[1., 2., 3., 2., 1.]);
        for b in &mut bars {
            b.open -= 1.;
            b.high -= 1.;
            b.low -= 1.;
            b.close -= 1.;
        }
        assert_close(&line(Cci(3), &bars), &[NAN, NAN, 100., -50., -100.]);
        assert_close(&line(Roc(2), &bars), &[NAN, NAN, NAN, 0., -100.]);
        assert_close(&line(Momentum(2), &bars), &[NAN, NAN, 2., 0., -2.]);
        let flat = closes(&[0.1; 30]);
        assert_eq!(line(Cci(20), &flat)[29], 0.);
        assert!(line(WilliamsR(5), &flat).iter().all(|v| v.is_nan()));
    }

    #[test]
    fn volume_studies_distinguish_unchanged_prices_gaps_and_missing_volume() {
        use Indicator::*;
        let mut bars = closes(&[10., 12., 11., 11., 13.]);
        for (i, bar) in bars.iter_mut().enumerate() {
            bar.volume = (i + 1) as f64;
        }
        assert_close(&line(Obv, &bars), &[0., 2., -1., -1., 4.]);
        assert_close(
            &line(Vwma(2), &bars),
            &[NAN, 34. / 3., 57. / 5., 11., 109. / 9.],
        );
        assert_close(&line(Mfi(2), &bars), &[NAN, NAN, 2400. / 57., 0., 100.]);
        assert_close(
            &line(RelativeVolume(2), &bars),
            &[NAN, NAN, 2., 4. / 2.5, 5. / 3.5],
        );
        assert_close(&line(AdLine, &bars), &[0.; 5]);
        for b in &mut bars {
            b.volume = 0.;
        }
        for study in [Vwma(2), Cmf(2), RelativeVolume(2), Mfi(2)] {
            assert_close(&line(study, &bars), &[NAN; 5]);
        }
        let bars = [
            candle(1, 10., 6., 10., 8.),
            candle(2, 10., 6., 7., 4.),
            candle(3, 10., 6., 8., 6.),
        ];
        assert_close(&line(AdLine, &bars), &[8., 6., 6.]);
        assert_close(&line(Cmf(2), &bars), &[NAN, 0.5, -0.2]);
    }

    /// Erster Unterschied zweier Ausgaben, bitgenau (NaN gleich NaN).
    fn difference(a: &[Output], b: &[Output]) -> Option<String> {
        if a.len() != b.len() {
            return Some(format!("{} statt {} Ausgaben", a.len(), b.len()));
        }
        for (x, y) in a.iter().zip(b) {
            if x.indicator != y.indicator || x.lines.len() != y.lines.len() {
                return Some(format!("{x:?} statt {y:?}"));
            }
            for (k, (lx, ly)) in x.lines.iter().zip(&y.lines).enumerate() {
                if lx.len() != ly.len() {
                    return Some(format!("{} Linie {k}: Länge {}", x.indicator, lx.len()));
                }
                for (i, (&vx, &vy)) in lx.iter().zip(ly).enumerate() {
                    if !same_value(vx, vy) {
                        return Some(format!(
                            "{} Linie {k} Index {i}: {vx} statt {vy}",
                            x.indicator
                        ));
                    }
                }
            }
        }
        None
    }

    #[test]
    fn sma_averages_the_last_closes() {
        // SMA 3 über 10, 12, 11, 15, 14:
        // i=2: (10 + 12 + 11) / 3 = 11; i=3: (12 + 11 + 15) / 3 = 38/3;
        // i=4: (11 + 15 + 14) / 3 = 40/3. Davor fehlen Kerzen: NaN.
        let bars = closes(&[10.0, 12.0, 11.0, 15.0, 14.0]);
        assert_close(
            &line(Indicator::Sma(3), &bars),
            &[NAN, NAN, 11.0, 38.0 / 3.0, 40.0 / 3.0],
        );
        // SMA 1 ist der Schluss selbst.
        assert_close(
            &line(Indicator::Sma(1), &bars),
            &[10.0, 12.0, 11.0, 15.0, 14.0],
        );
        // Weniger Kerzen als die Periode: nur NaN.
        assert_close(&line(Indicator::Sma(6), &bars), &[NAN; 5]);
    }

    #[test]
    fn ema_starts_with_the_first_close_and_then_smooths() {
        // EMA 3: α = 2 / (3 + 1) = 0,5. i=0: 10; i=1: 0,5·12 + 0,5·10 = 11;
        // i=2: 0,5·11 + 0,5·11 = 11; i=3: 0,5·15 + 0,5·11 = 13;
        // i=4: 0,5·14 + 0,5·13 = 13,5.
        let bars = closes(&[10.0, 12.0, 11.0, 15.0, 14.0]);
        assert_close(
            &line(Indicator::Ema(3), &bars),
            &[10.0, 11.0, 11.0, 13.0, 13.5],
        );
        // EMA 4: α = 0,4. 10; 0,4·12 + 0,6·10 = 10,8;
        // 0,4·11 + 0,6·10,8 = 10,88; 0,4·15 + 0,6·10,88 = 12,528;
        // 0,4·14 + 0,6·12,528 = 13,1168.
        assert_close(
            &line(Indicator::Ema(4), &bars),
            &[10.0, 10.8, 10.88, 12.528, 13.1168],
        );
        // Beispiel aus der Prüfung: 10, 10, 16 ergibt bei EMA 3 10, 10, 13.
        assert_close(
            &line(Indicator::Ema(3), &closes(&[10.0, 10.0, 16.0])),
            &[10.0, 10.0, 13.0],
        );
        // EMA 1: α = 1, also der Schluss.
        assert_close(
            &line(Indicator::Ema(1), &bars),
            &[10.0, 12.0, 11.0, 15.0, 14.0],
        );
    }

    #[test]
    fn bollinger_bands_use_the_population_deviation() {
        // BB 8 2,5 über 2, 4, 4, 4, 5, 5, 7, 9: Mitte 40/8 = 5; Abweichungen
        // −3, −1, −1, −1, 0, 0, 2, 4, Quadrate 9 + 1 + 1 + 1 + 0 + 0 + 4 + 16
        // = 32, durch 8 = 4, Wurzel 2 (durch n − 1 wäre es 2,14). Breite
        // 2,5·2 = 5: oben 10, unten 0.
        let bars = closes(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        let lines = lines_of(Indicator::Bollinger(8, 25), stock_rule(), &bars);
        assert_eq!(lines.len(), 3);
        let before = [NAN; 7];
        assert_close(&lines[0], &[&before[..], &[5.0]].concat());
        assert_close(&lines[1], &[&before[..], &[10.0]].concat());
        assert_close(&lines[2], &[&before[..], &[0.0]].concat());

        // BB 2 2 über 10, 12, 13, 13: i=1 Mitte 11, σ = 1, Breite 2 → 13
        // und 9; i=2 Mitte 12,5, σ = 0,5, Breite 1 → 13,5 und 11,5; i=3
        // flach, σ = 0 → 13 und 13.
        let bars = closes(&[10.0, 12.0, 13.0, 13.0]);
        let lines = lines_of(Indicator::Bollinger(2, 20), stock_rule(), &bars);
        assert_close(&lines[0], &[NAN, 11.0, 12.5, 13.0]);
        assert_close(&lines[1], &[NAN, 13.0, 13.5, 13.0]);
        assert_close(&lines[2], &[NAN, 9.0, 11.5, 13.0]);
        // Die Mitte ist bitgleich die SMA.
        let sma = line(Indicator::Sma(2), &bars);
        assert!(lines[0].iter().zip(&sma).all(|(&a, &b)| same_value(a, b)));
    }

    #[test]
    fn rsi_follows_wilder() {
        // RSI 2 über 10, 11, 10,5, 12, 11: Änderungen +1, −0,5, +1,5, −1;
        // Gewinne 1, 0, 1,5, 0; Verluste 0, 0,5, 0, 1.
        // i=2: Gewinn (1 + 0)/2 = 0,5, Verlust (0 + 0,5)/2 = 0,25, RS 2,
        //      RSI 100 − 100/3 = 200/3.
        // i=3: Gewinn (0,5·1 + 1,5)/2 = 1, Verlust (0,25·1 + 0)/2 = 0,125,
        //      RS 8, RSI 100 − 100/9 = 800/9.
        // i=4: Gewinn (1 + 0)/2 = 0,5, Verlust (0,125 + 1)/2 = 0,5625,
        //      RS 8/9, RSI 100 − 100/(17/9) = 800/17.
        let bars = closes(&[10.0, 11.0, 10.5, 12.0, 11.0]);
        assert_close(
            &line(Indicator::Rsi(2), &bars),
            &[NAN, NAN, 200.0 / 3.0, 800.0 / 9.0, 800.0 / 17.0],
        );
        // RSI 1: nur die letzte Änderung zählt; steigt → 100, fällt → 0.
        assert_close(
            &line(Indicator::Rsi(1), &bars),
            &[NAN, 100.0, 0.0, 100.0, 0.0],
        );
    }

    #[test]
    fn rsi_special_cases() {
        // Nur Gewinne: Verlust-Durchschnitt 0 → 100.
        let up = closes(&[1.0, 2.0, 3.0, 4.0]);
        assert_close(&line(Indicator::Rsi(2), &up), &[NAN, NAN, 100.0, 100.0]);
        // Nur Verluste: Gewinn-Durchschnitt 0 → 0.
        let down = closes(&[4.0, 3.0, 2.0, 1.0]);
        assert_close(&line(Indicator::Rsi(2), &down), &[NAN, NAN, 0.0, 0.0]);
        // Flach: beide 0 → 100 (Verlust zuerst geprüft).
        let flat = closes(&[5.0, 5.0, 5.0, 5.0]);
        assert_close(&line(Indicator::Rsi(2), &flat), &[NAN, NAN, 100.0, 100.0]);
        // Erst Gewinne, dann ein Verlust: i=2 Gewinn 1, Verlust 0 → 100;
        // i=3 Gewinn (1·1 + 0)/2 = 0,5, Verlust (0·1 + 1)/2 = 0,5 → 50.
        let turn = closes(&[1.0, 2.0, 3.0, 2.0]);
        assert_close(&line(Indicator::Rsi(2), &turn), &[NAN, NAN, 100.0, 50.0]);
    }

    #[test]
    fn macd_follows_the_hand_calculation() {
        // MACD 1 3 2 über 10, 12, 11, 15, 14:
        // EMA 1 ist der Schluss; EMA 3 (α = 0,5) 10, 11, 11, 13, 13,5.
        // MACD = Schluss − EMA 3: 0, 1, 0, 2, 0,5.
        // Signal = EMA 2 (α = 2/3) der MACD-Linie, begonnen mit ihrem
        // ersten Wert: 0; 2/3·1 = 2/3; 2/3·0 + 1/3·2/3 = 2/9;
        // 2/3·2 + 1/3·2/9 = 38/27; 2/3·0,5 + 1/3·38/27 = 65/81.
        // Histogramm = MACD − Signal: 0, 1/3, −2/9, 16/27, −49/162.
        let bars = closes(&[10.0, 12.0, 11.0, 15.0, 14.0]);
        let lines = lines_of(Indicator::Macd(1, 3, 2), stock_rule(), &bars);
        assert_eq!(lines.len(), 3);
        assert_close(&lines[MACD_LINE], &[0.0, 1.0, 0.0, 2.0, 0.5]);
        assert_close(
            &lines[MACD_SIGNAL],
            &[0.0, 2.0 / 3.0, 2.0 / 9.0, 38.0 / 27.0, 65.0 / 81.0],
        );
        assert_close(
            &lines[MACD_HISTOGRAM],
            &[0.0, 1.0 / 3.0, -2.0 / 9.0, 16.0 / 27.0, -49.0 / 162.0],
        );
        // MACD 2 3 1: EMA 2 (α = 2/3) 10, 34/3, 100/9, 370/27, 1126/81;
        // MACD 0, 1/3, 1/9, 19/27, 65/162. Signal 1 ist die Linie selbst,
        // das Histogramm 0.
        let lines = lines_of(Indicator::Macd(2, 3, 1), stock_rule(), &bars);
        assert_close(
            &lines[MACD_LINE],
            &[0.0, 1.0 / 3.0, 1.0 / 9.0, 19.0 / 27.0, 65.0 / 162.0],
        );
        assert_close(&lines[MACD_SIGNAL], &lines[MACD_LINE]);
        assert_close(&lines[MACD_HISTOGRAM], &[0.0; 5]);
    }

    #[test]
    fn flat_closes_give_an_exact_zero_macd() {
        // Konstante Dezimalkurse 100,20: Die EMA bleibt genau 100,20, MACD,
        // Signal und Histogramm genau 0 (Codex Analyse R1).
        let bars = closes(&[100.2; 60]);
        for n in [3, 12, 26] {
            assert!(
                line(Indicator::Ema(n), &bars).iter().all(|&v| v == 100.2),
                "EMA {n}"
            );
        }
        let lines = lines_of(Indicator::Macd(12, 26, 9), stock_rule(), &bars);
        for line in &lines {
            assert!(line.iter().all(|&v| v == 0.0), "{line:?}");
        }
        // Nach einer Bewegung wieder flach: weiter endliche Werte.
        let mut moved = vec![100.2; 30];
        moved.extend([100.5; 30]);
        let lines = lines_of(Indicator::Macd(12, 26, 9), stock_rule(), &closes(&moved));
        assert!(lines.iter().flatten().all(|v| v.is_finite()));
        assert!(lines[MACD_LINE][..30].iter().all(|&v| v == 0.0));
        assert!(lines[MACD_LINE][30] > 0.0);
    }

    #[test]
    fn changes_of_the_bars_clear_the_profiles_they_reach() {
        use crate::volume_profile::{ProfileKey, volume_profile};
        let bars = mixed_bars(41);
        let mut set = full(
            &[Indicator::VolumeProfile(24), Indicator::Sma(3)],
            stock_rule(),
            &bars[..40],
        );
        let fill_range = |set: &IndicatorSet, range: std::ops::Range<usize>| {
            for o in set.outputs() {
                o.profile
                    .get_or_compute(ProfileKey::of(&bars, range.clone(), 24), || {
                        volume_profile(&bars[range.clone()], 24)
                    });
            }
        };
        let fill = |set: &IndicatorSet| fill_range(set, 0..40);
        let filled = |set: &IndicatorSet| set.outputs().iter().all(|o| o.profile.is_filled());
        let cleared = |set: &IndicatorSet| !set.outputs().iter().any(|o| o.profile.is_filled());
        // Bereich bis zur laufenden Kerze: jede Änderung trifft ihn.
        fill(&set);
        assert!(filled(&set));
        set.update(&bars[..40], Change::LastBar);
        assert!(cleared(&set));
        fill(&set);
        set.update(&bars, Change::Appended);
        assert!(cleared(&set));
        // Blick in die Historie (Kerzen 10 bis 29): Die laufende und eine
        // neue Kerze ändern sein Profil nicht, es bleibt gemerkt (Codex
        // Analyse R2). Ebenso ein Bereich, der direkt vor der laufenden
        // Kerze endet; einer mit ihr nicht, denn sie darf sich auch bei
        // `Appended` noch geändert haben.
        let mut set = full(
            &[Indicator::VolumeProfile(24), Indicator::Sma(3)],
            stock_rule(),
            &bars[..40],
        );
        fill_range(&set, 10..30);
        set.update(&bars[..40], Change::LastBar);
        assert!(filled(&set));
        set.update(&bars, Change::Appended);
        assert!(filled(&set));
        set.update(&bars, Change::Full);
        assert!(cleared(&set));
        fill_range(&set, 0..40);
        set.update(&bars, Change::LastBar);
        let mut more = bars.clone();
        more.push(Bar {
            time: bars[40].time + 300,
            ..bars[40]
        });
        set.update(&more, Change::Appended);
        assert!(filled(&set));
        // Ein Bereich mit der laufenden Kerze 41 geht bei ihrer Änderung.
        for o in set.outputs() {
            o.profile
                .get_or_compute(ProfileKey::of(&more, 0..42, 24), || {
                    volume_profile(&more, 24)
                });
        }
        set.update(&more, Change::LastBar);
        assert!(cleared(&set));
        // Passt die Länge nicht, wird alles neu gerechnet und vergessen.
        fill_range(&set, 10..30);
        set.update(&bars, Change::LastBar);
        assert!(cleared(&set));
        // Andere Auswahl oder Sitzungsregel: alles vergessen.
        fill(&set);
        set.set_list(
            &[Indicator::Sma(3), Indicator::VolumeProfile(24)],
            &mixed_bars(41),
        );
        assert!(cleared(&set));
        fill(&set);
        set.set_rule(future_rule(), &mixed_bars(41));
        assert!(cleared(&set));
    }

    #[test]
    fn macd_is_the_difference_of_the_emas() {
        // Bitgleich EMA(schnell) − EMA(langsam), wie die Linien der EMA im
        // Chart; Histogramm bitgleich Linie − Signal.
        let bars = mixed_bars(120);
        let set = full(
            &[
                Indicator::Macd(12, 26, 9),
                Indicator::Ema(12),
                Indicator::Ema(26),
            ],
            stock_rule(),
            &bars,
        );
        let [macd, fast, slow] = set.outputs() else {
            panic!("drei Ausgaben");
        };
        for i in 0..bars.len() {
            let line = macd.lines[MACD_LINE][i];
            assert!(same_value(line, fast.lines[0][i] - slow.lines[0][i]), "{i}");
            assert!(same_value(
                macd.lines[MACD_HISTOGRAM][i],
                line - macd.lines[MACD_SIGNAL][i]
            ));
        }
        // Die Signallinie ist die EMA 9 der MACD-Linie.
        let mut signal = f64::NAN;
        for (i, &line) in macd.lines[MACD_LINE].iter().enumerate() {
            signal = if i == 0 {
                line
            } else {
                0.2 * line + 0.8 * signal
            };
            let got = macd.lines[MACD_SIGNAL][i];
            assert!((got - signal).abs() <= 1e-12, "{i}: {got} statt {signal}");
        }
    }

    #[test]
    fn atr_follows_wilder_with_gaps() {
        let t0 = at(&ny(), 7, 10, 0);
        // (Hoch, Tief, Schluss) und True Range:
        // i0 12 / 10 / 11:        TR = 12 − 10 = 2
        // i1 10,5 / 9 / 10:       max(1,5, |10,5 − 11| = 0,5, |9 − 11| = 2) = 2
        // i2 11 / 10 / 10,5:      max(1, |11 − 10| = 1, |10 − 10| = 0) = 1
        // i3 14 / 13 / 13,5:      max(1, |14 − 10,5| = 3,5, 2,5) = 3,5
        // i4 13,75 / 13,25 / 13,5: max(0,5, 0,25, 0,25) = 0,5
        let bars: Vec<Bar> = [
            (12.0, 10.0, 11.0),
            (10.5, 9.0, 10.0),
            (11.0, 10.0, 10.5),
            (14.0, 13.0, 13.5),
            (13.75, 13.25, 13.5),
        ]
        .iter()
        .enumerate()
        .map(|(i, &(h, l, c))| candle(t0 + 300 * i as i64, h, l, c, 100.0))
        .collect();
        // ATR 1 ist die True Range.
        assert_close(&line(Indicator::Atr(1), &bars), &[2.0, 2.0, 1.0, 3.5, 0.5]);
        // ATR 3: i=2 (2 + 2 + 1)/3 = 5/3; i=3 (5/3·2 + 3,5)/3 = 41/18;
        // i=4 (41/18·2 + 0,5)/3 = 91/54.
        assert_close(
            &line(Indicator::Atr(3), &bars),
            &[NAN, NAN, 5.0 / 3.0, 41.0 / 18.0, 91.0 / 54.0],
        );
    }

    /// Vier Kerzen, typischer Preis (H + L + C)/3 = 10, 12, 20, 22, Volumen
    /// 100, 300, 50, 150.
    fn vwap_bars(times: [i64; 4]) -> Vec<Bar> {
        let shapes = [
            (11.0, 9.0, 10.0, 100.0),
            (13.0, 11.0, 12.0, 300.0),
            (21.0, 19.0, 20.0, 50.0),
            (23.0, 21.0, 22.0, 150.0),
        ];
        times
            .iter()
            .zip(shapes)
            .map(|(&t, (h, l, c, v))| candle(t, h, l, c, v))
            .collect()
    }

    #[test]
    fn vwap_restarts_at_five_in_chicago_for_futures() {
        // Montag 15:50 und 15:55 gehören zur Sitzung ab Sonntag 17:00, 17:00
        // und 17:05 zur nächsten.
        // i0: 10·100/100 = 10; i1: (1000 + 3600)/400 = 11,5;
        // i2: neu, 20; i3: (1000 + 3300)/200 = 21,5.
        let c = chicago();
        let bars = vwap_bars([
            at(&c, 7, 15, 50),
            at(&c, 7, 15, 55),
            at(&c, 7, 17, 0),
            at(&c, 7, 17, 5),
        ]);
        let vwap = lines_of(Indicator::Vwap, future_rule(), &bars);
        assert_eq!(vwap.len(), 1);
        assert_close(&vwap[0], &[10.0, 11.5, 20.0, 21.5]);
        // Dieselben Zeiten bei einer Aktie (New York 16:50 bis 18:05,
        // derselbe Kalendertag): kein Neubeginn.
        // i2: (4600 + 1000)/450 = 5600/450; i3: (5600 + 3300)/600 = 8900/600.
        assert_close(
            &lines_of(Indicator::Vwap, stock_rule(), &bars)[0],
            &[10.0, 11.5, 5600.0 / 450.0, 8900.0 / 600.0],
        );
    }

    #[test]
    fn vwap_restarts_each_calendar_day_for_stocks() {
        let n = ny();
        let bars = vwap_bars([
            at(&n, 7, 15, 50),
            at(&n, 7, 15, 55),
            at(&n, 8, 9, 30),
            at(&n, 8, 9, 35),
        ]);
        assert_close(
            &lines_of(Indicator::Vwap, stock_rule(), &bars)[0],
            &[10.0, 11.5, 20.0, 21.5],
        );
    }

    #[test]
    fn vwap_has_no_value_without_volume_or_with_daily_bars() {
        // Volumen 0, 0, 100, 0, 300 bei typischen Preisen 10, 11, 12, 13,
        // 14: erst NaN; i2 = 12; i3 ohne Volumen bleibt 12;
        // i4 = (1200 + 4200)/400 = 13,5.
        let n = ny();
        let bars: Vec<Bar> = [
            (10.0, 0.0),
            (11.0, 0.0),
            (12.0, 100.0),
            (13.0, 0.0),
            (14.0, 300.0),
        ]
        .iter()
        .enumerate()
        .map(|(i, &(p, v))| candle(at(&n, 7, 10, 0) + 300 * i as i64, p, p, p, v))
        .collect();
        assert_close(
            &lines_of(Indicator::Vwap, stock_rule(), &bars)[0],
            &[NAN, NAN, 12.0, 12.0, 13.5],
        );
        // Ganz ohne Volumen (Index): nur NaN.
        let index: Vec<Bar> = bars.iter().map(|b| Bar { volume: 0.0, ..*b }).collect();
        assert_close(
            &lines_of(Indicator::Vwap, stock_rule(), &index)[0],
            &[NAN; 5],
        );
        // Tages- und Wochenkerzen: nur NaN, auch mit Volumen.
        for size in [BarSize::D1, BarSize::W1] {
            let rule = SessionRule::new(InstrumentKind::Stock, ny(), size);
            assert_close(&lines_of(Indicator::Vwap, rule, &bars)[0], &[NAN; 5]);
        }
    }

    #[test]
    fn vwap_starts_anew_where_a_time_has_no_session() {
        // Zeiten jenseits des Jahres 9999 haben keine Sitzung
        // (`session_key` ist `None`): jede Kerze beginnt eine neue.
        let far = 400_000_000_000;
        assert_eq!(stock_rule().session_key(far), None);
        let bars = vwap_bars([far, far + 300, far + 600, far + 900]);
        assert_close(
            &lines_of(Indicator::Vwap, stock_rule(), &bars)[0],
            &[10.0, 12.0, 20.0, 22.0],
        );
    }

    #[test]
    #[ignore = "Laufzeit pro vollständiger Indikatorberechnung im Release-Build"]
    fn bench_full_indicators() {
        use std::{hint::black_box, time::Instant};

        for (n, charts, indicator) in [
            (1_500, 1, Indicator::Volume),
            (20_000, 1, Indicator::Volume),
            (100_000, 1, Indicator::Volume),
            (100_000, 1, Indicator::VolumeProfile(24)),
            (100_000, 1, Indicator::YearlyOpen),
            (100_000, 1, Indicator::Sma(20)),
            (100_000, 1, Indicator::Adx(14)),
            (100_000, 1, Indicator::StochRsi(14, 14, 3, 3)),
            (100_000, 1, Indicator::Ichimoku(9, 26, 52, 26)),
            (100_000, 1, Indicator::Supertrend(10, 30)),
            (100_000, 1, Indicator::Mfi(14)),
            (100_000, 16, Indicator::Volume),
        ] {
            let bars = mixed_bars(n * charts);
            let mut sets = vec![IndicatorSet::new(&[indicator], stock_rule()); charts];
            let mut run = || {
                for (set, series) in sets.iter_mut().zip(bars.chunks_exact(n)) {
                    set.update(black_box(series), Change::Full);
                    black_box(&*set);
                }
            };
            run();
            let start = Instant::now();
            run();
            let batch = (1_000_000 / start.elapsed().as_nanos().max(1)).clamp(1, 10_000);
            let mut samples = [0; 11];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..batch {
                    run();
                }
                *sample = start.elapsed().as_nanos() / batch;
            }
            samples.sort_unstable();
            println!(
                "{indicator:?}, {charts} × {n} Kerzen, Median {} ns, p90 {} ns",
                samples[5], samples[9]
            );
        }
    }

    #[test]
    fn indicators_without_lines_keep_no_state_between_bars() {
        let bars = mixed_bars(50);
        let list = [
            Indicator::Volume,
            Indicator::VolumeProfile(24),
            Indicator::YearlyOpen,
            Indicator::Sma(3),
        ];
        let mut set = IndicatorSet::new(&list, stock_rule());
        for (len, change) in [
            (0, Change::Full),
            (1, Change::Appended),
            (49, Change::Full),
            (49, Change::LastBar),
            (50, Change::Appended),
            (20, Change::LastBar),
        ] {
            set.update(&bars[..len], change);
            assert_eq!(set.len, len);
            assert_eq!(set.list(), list);
            for (output, track) in set.outputs()[..3].iter().zip(&set.tracks) {
                assert!(output.lines.is_empty());
                assert!(matches!(track.before_last, Carry::Nothing));
                assert!(matches!(track.last, Carry::Nothing));
            }
            assert_eq!(set.outputs()[3].lines[0].len(), len);
        }
    }

    #[test]
    fn line_counts_and_lengths() {
        let bars = closes(&[10.0, 11.0, 12.0]);
        let list = [
            Indicator::Volume,
            Indicator::Sma(2),
            Indicator::Ema(2),
            Indicator::Vwap,
            Indicator::Bollinger(2, 20),
            Indicator::Rsi(2),
            Indicator::Atr(2),
        ];
        let counts = [0, 1, 1, 1, 3, 1, 1];
        // Ohne Kerzen: Linien da, aber leer.
        let empty = IndicatorSet::new(&list, stock_rule());
        let set = full(&list, stock_rule(), &bars);
        for (sets, len) in [(&empty, 0), (&set, 3)] {
            assert_eq!(sets.list(), list);
            for (out, &count) in sets.outputs().iter().zip(&counts) {
                assert_eq!(out.lines.len(), count, "{}", out.indicator);
                assert!(out.lines.iter().all(|l| l.len() == len));
            }
        }
        // Volle Rechnung über eine leere Reihe leert alles wieder.
        let mut set = set;
        set.update(&[], Change::LastBar);
        assert!(
            set.outputs()
                .iter()
                .all(|o| o.lines.iter().all(Vec::is_empty))
        );
        // MACD hat drei Linien, das Volumenprofil keine (es hängt am
        // sichtbaren Bereich).
        let set = full(
            &[Indicator::Macd(2, 3, 2), Indicator::VolumeProfile(24)],
            stock_rule(),
            &bars,
        );
        assert_eq!(set.outputs()[0].lines.len(), 3);
        assert!(set.outputs()[0].lines.iter().all(|l| l.len() == 3));
        assert!(set.outputs()[1].lines.is_empty());
        // Pivots: Hochs und Tiefs.
        let lines = lines_of(Indicator::Pivots(1, 1), stock_rule(), &bars);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.len() == 3));
    }

    /// Kerzen aus Hochs und Tiefs im 5-Minuten-Takt, Schluss am Tief.
    fn highs_lows(highs: &[f64], lows: &[f64]) -> Vec<Bar> {
        let t0 = at(&ny(), 7, 10, 0);
        highs
            .iter()
            .zip(lows)
            .enumerate()
            .map(|(i, (&h, &l))| candle(t0 + 300 * i as i64, h, l, l, 100.0))
            .collect()
    }

    #[test]
    fn pivots_need_both_sides_and_the_last_of_equal_values_counts() {
        let highs = [1.0, 2.0, 5.0, 3.0, 2.0, 4.0, 4.0, 1.0, 3.0];
        let lows = highs.map(|h| h - 0.5);
        let bars = highs_lows(&highs, &lows);
        let lines = lines_of(Indicator::Pivots(2, 2), stock_rule(), &bars);
        // 5 an Kerze 2; von den beiden 4 an Kerze 5 und 6 zählt die
        // spätere. Die ersten zwei und die letzten zwei haben keinen Wert.
        assert_close(
            &lines[PIVOT_HIGH],
            &[NAN, NAN, 5.0, NAN, NAN, NAN, 4.0, NAN, NAN],
        );
        assert_close(
            &lines[PIVOT_LOW],
            &[NAN, NAN, NAN, NAN, 1.5, NAN, NAN, NAN, NAN],
        );
        // Mit sieben Kerzen ist der Pivot an Kerze 6 noch nicht bestätigt.
        let lines = lines_of(Indicator::Pivots(2, 2), stock_rule(), &bars[..7]);
        assert_close(&lines[PIVOT_HIGH], &[NAN, NAN, 5.0, NAN, NAN, NAN, NAN]);
        assert_close(&lines[PIVOT_LOW], &[NAN, NAN, NAN, NAN, 1.5, NAN, NAN]);
        // Gleiche Tiefs: das spätere zählt; links und rechts verschieden.
        let bars = highs_lows(&[4.0, 2.0, 2.0, 4.0], &[3.0, 1.0, 1.0, 3.0]);
        let lines = lines_of(Indicator::Pivots(1, 1), stock_rule(), &bars);
        assert_close(&lines[PIVOT_LOW], &[NAN, NAN, 1.0, NAN]);
        assert_close(&lines[PIVOT_HIGH], &[NAN; 4]);
        let lines = lines_of(Indicator::Pivots(2, 1), stock_rule(), &bars);
        assert_close(&lines[PIVOT_LOW], &[NAN, NAN, 1.0, NAN]);
        let lines = lines_of(Indicator::Pivots(1, 2), stock_rule(), &bars);
        assert_close(&lines[PIVOT_LOW], &[NAN; 4]);
    }

    #[test]
    fn zero_periods_have_no_values() {
        // Periode 0 kommt aus keiner Eingabe, darf aber nicht abstürzen.
        let bars = closes(&[10.0, 11.0, 12.0]);
        for indicator in [
            Indicator::Sma(0),
            Indicator::Ema(0),
            Indicator::Bollinger(0, 20),
            Indicator::Rsi(0),
            Indicator::Atr(0),
            Indicator::Macd(0, 0, 0),
            Indicator::Macd(0, 3, 2),
            Indicator::Pivots(0, 1),
            Indicator::Pivots(1, 0),
        ] {
            for l in lines_of(indicator, stock_rule(), &bars) {
                assert_close(&l, &[NAN; 3]);
            }
        }
        // Signal mit Periode 0: die Linie bleibt, Signal und Histogramm
        // fehlen.
        let lines = lines_of(Indicator::Macd(1, 3, 0), stock_rule(), &bars);
        assert_close(&lines[MACD_LINE], &[0.0, 0.5, 0.75]);
        assert_close(&lines[MACD_SIGNAL], &[NAN; 3]);
        assert_close(&lines[MACD_HISTOGRAM], &[NAN; 3]);
    }

    /// Alle Arten, auch Perioden 1 und 2, verteilt auf Auswahlen zu je
    /// höchstens [`MAX_INDICATORS`].
    const ALL_KINDS: [[Indicator; MAX_INDICATORS]; 8] = [
        [
            Indicator::Volume,
            Indicator::Sma(1),
            Indicator::Sma(2),
            Indicator::Sma(5),
            Indicator::Ema(1),
            Indicator::Ema(2),
            Indicator::Ema(4),
            Indicator::Vwap,
        ],
        [
            Indicator::Bollinger(1, 25),
            Indicator::Bollinger(2, 20),
            Indicator::Bollinger(5, 15),
            Indicator::Rsi(1),
            Indicator::Rsi(2),
            Indicator::Rsi(4),
            Indicator::Atr(1),
            Indicator::Atr(2),
        ],
        [
            Indicator::Atr(5),
            Indicator::Rsi(14),
            Indicator::Ema(20),
            Indicator::Sma(20),
            Indicator::Bollinger(20, 20),
            Indicator::Vwap,
            Indicator::Volume,
            Indicator::Rsi(3),
        ],
        [
            Indicator::Macd(12, 26, 9),
            Indicator::Macd(1, 2, 1),
            Indicator::Macd(2, 5, 3),
            Indicator::Macd(3, 4, 20),
            Indicator::VolumeProfile(24),
            Indicator::VolumeProfile(2),
            Indicator::Ichimoku(3, 5, 8, 5),
            Indicator::ParabolicSar(2, 20),
        ],
        [
            Indicator::Pivots(1, 1),
            Indicator::Pivots(2, 3),
            Indicator::Pivots(3, 1),
            Indicator::Pivots(1, 5),
            Indicator::Pivots(10, 10),
            Indicator::TdSequential,
            Indicator::YearlyOpen,
            Indicator::Vwap,
        ],
        [
            Indicator::Wma(3),
            Indicator::Hma(5),
            Indicator::Dema(3),
            Indicator::Adx(3),
            Indicator::Supertrend(3, 10),
            Indicator::Donchian(2),
            Indicator::Keltner(3, 2, 15),
            Indicator::StdDev(4),
        ],
        [
            Indicator::Stochastic(3, 2, 2),
            Indicator::StochRsi(3, 4, 2, 2),
            Indicator::Cci(4),
            Indicator::Momentum(3),
            Indicator::Roc(5),
            Indicator::WilliamsR(4),
            Indicator::Adx(1),
            Indicator::Supertrend(1, 5),
        ],
        [
            Indicator::Vwma(3),
            Indicator::Obv,
            Indicator::Mfi(3),
            Indicator::Cmf(4),
            Indicator::AdLine,
            Indicator::RelativeVolume(2),
            Indicator::StochRsi(1, 2, 1, 1),
            Indicator::Hma(20),
        ],
    ];

    /// Lange Wellen mit Rauschen: genug Kerzen in Folge für Setups und
    /// Countdowns in beide Richtungen.
    fn trending_bars(count: usize) -> Vec<Bar> {
        let t0 = at(&chicago(), 7, 12, 0);
        (0..count)
            .map(|i| {
                let t = i as f64;
                let mid = 100.0 + 8.0 * (t / 11.0).sin() + 3.0 * (t / 3.7).cos();
                let close = (mid * 4.0).round() / 4.0;
                let span = 0.25 * (1 + i % 4) as f64;
                candle(
                    t0 + 300 * i as i64,
                    close + span,
                    close - span,
                    close,
                    100.0,
                )
            })
            .collect()
    }

    #[test]
    fn td_sequential_step_by_step_matches_a_full_run() {
        let bars = trending_bars(240);
        let list = [Indicator::TdSequential];
        let lines = lines_of(Indicator::TdSequential, stock_rule(), &bars);
        // Die Reihe enthält beide Setups und beide Countdowns bis 13.
        let has = |k: usize, v: f64| lines[k].contains(&v);
        assert!(has(TD_SELL_SETUP, 9.0) && has(TD_BUY_SETUP, 9.0));
        assert!(has(TD_SELL_COUNTDOWN, 13.0) && has(TD_BUY_COUNTDOWN, 13.0));
        assert!(lines[TD_SUPPORT].iter().any(|v| v.is_finite()));
        assert!(lines[TD_RESISTANCE].iter().any(|v| v.is_finite()));
        // Jede Kerze erst vorläufig angehängt, dann als laufende Kerze
        // geändert: nach jedem Schritt wie die volle Rechnung.
        let mut set = full(&list, stock_rule(), &bars[..1]);
        for n in 2..=bars.len() {
            let mut shown = bars[..n].to_vec();
            let last = shown[n - 1];
            shown[n - 1] = Bar {
                high: last.high + 2.0,
                close: last.high + 1.0,
                ..last
            };
            set.update(&shown, Change::Appended);
            let fresh = full(&list, stock_rule(), &shown);
            assert_eq!(difference(set.outputs(), fresh.outputs()), None, "{n}");
            set.update(&bars[..n], Change::LastBar);
            let fresh = full(&list, stock_rule(), &bars[..n]);
            assert_eq!(difference(set.outputs(), fresh.outputs()), None, "{n}");
        }
    }

    /// Kerzen mit wechselnden Preisen und Sitzungen (Abstände bis 10 h).
    fn mixed_bars(count: usize) -> Vec<Bar> {
        let t0 = at(&chicago(), 7, 12, 0);
        let mut t = t0;
        (0..count)
            .map(|i| {
                t += 300 * (1 + (i as i64 * 7) % 120);
                let low = 100.0 + ((i * 13) % 17) as f64 * 0.25;
                let high = low + ((i * 5) % 7) as f64 * 0.25;
                let close = low + (high - low) * (((i * 3) % 4) as f64 / 3.0);
                candle(t, high, low, close, ((i * 37) % 5) as f64 * 100.0)
            })
            .collect()
    }

    #[test]
    fn last_bar_and_appended_match_a_full_run() {
        for rule in [stock_rule(), future_rule()] {
            for list in ALL_KINDS {
                let mut bars = mixed_bars(30);
                let mut set = full(&list, rule.clone(), &bars);
                // Laufende Kerze ändert sich.
                let last = bars.len() - 1;
                bars[last] = Bar {
                    close: bars[last].high,
                    volume: bars[last].volume + 50.0,
                    ..bars[last]
                };
                set.update(&bars, Change::LastBar);
                let fresh = full(&list, rule.clone(), &bars);
                assert_eq!(difference(set.outputs(), fresh.outputs()), None);
                // Neue Kerze, und die vorige bekommt noch ihren Schluss.
                bars[last] = Bar {
                    close: bars[last].low,
                    ..bars[last]
                };
                let next = mixed_bars(31)[30];
                bars.push(next);
                set.update(&bars, Change::Appended);
                let fresh = full(&list, rule.clone(), &bars);
                assert_eq!(difference(set.outputs(), fresh.outputs()), None);
            }
        }
    }

    #[test]
    fn changes_that_do_not_fit_are_computed_in_full() {
        let list = ALL_KINDS[1];
        let bars = mixed_bars(20);
        let mut set = full(&list, stock_rule(), &bars[..10]);
        // „Letzte Kerze“, aber zehn Kerzen mehr; „angehängt“, aber eine
        // weniger: beides voll.
        set.update(&bars, Change::LastBar);
        assert_eq!(
            difference(set.outputs(), full(&list, stock_rule(), &bars).outputs()),
            None
        );
        set.update(&bars[..19], Change::Appended);
        assert_eq!(
            difference(
                set.outputs(),
                full(&list, stock_rule(), &bars[..19]).outputs()
            ),
            None
        );
        // Angehängt an eine leere Reihe.
        let mut set = IndicatorSet::new(&list, stock_rule());
        set.update(&bars[..1], Change::Appended);
        assert_eq!(
            difference(
                set.outputs(),
                full(&list, stock_rule(), &bars[..1]).outputs()
            ),
            None
        );
    }

    #[test]
    fn set_list_keeps_values_of_indicators_that_stay() {
        let bars = closes(&[10.0, 12.0, 11.0, 15.0, 14.0]);
        let mut set = full(&[Indicator::Sma(3), Indicator::Rsi(2)], stock_rule(), &bars);
        let sma = set.outputs()[0].clone();
        let rsi = set.outputs()[1].clone();
        // Andere Kerzen gleicher Länge zeigen, was neu gerechnet wird: nur
        // die neue EMA. Doppelte fallen weg, die Reihenfolge ist die neue.
        let other = closes(&[20.0, 22.0, 21.0, 25.0, 24.0]);
        set.set_list(
            &[
                Indicator::Rsi(2),
                Indicator::Ema(3),
                Indicator::Sma(3),
                Indicator::Rsi(2),
            ],
            &other,
        );
        assert_eq!(
            set.list(),
            [Indicator::Rsi(2), Indicator::Ema(3), Indicator::Sma(3)]
        );
        assert_eq!(difference(&set.outputs()[..1], &[rsi]), None);
        assert_eq!(difference(&set.outputs()[2..], &[sma]), None);
        assert_close(&set.outputs()[1].lines[0], &[20.0, 21.0, 21.0, 23.0, 23.5]);

        // Weggefallene sind weg; Zustände bleiben, sodass es inkrementell
        // weitergeht wie bei einer vollen Rechnung.
        let mut set = full(&ALL_KINDS[1], future_rule(), &mixed_bars(20));
        let list = [Indicator::Rsi(4), Indicator::Ema(5), Indicator::Atr(2)];
        set.set_list(&list, &mixed_bars(20));
        assert_eq!(set.list(), list);
        let bars = mixed_bars(21);
        set.update(&bars, Change::Appended);
        assert_eq!(
            difference(set.outputs(), full(&list, future_rule(), &bars).outputs()),
            None
        );

        // Höchstens MAX_INDICATORS.
        let many: Vec<Indicator> = (1..=12).map(Indicator::Sma).collect();
        set.set_list(&many, &bars);
        assert_eq!(set.list(), many[..MAX_INDICATORS]);
    }

    #[test]
    fn set_list_with_other_length_computes_everything() {
        // Kerzen anderer Länge als bei der letzten Rechnung: alle neu, damit
        // alle Linien gleich lang bleiben.
        let mut set = IndicatorSet::new(&[Indicator::Sma(2)], stock_rule());
        let bars = closes(&[10.0, 12.0, 11.0]);
        set.set_list(&[Indicator::Sma(2), Indicator::Ema(2)], &bars);
        assert_eq!(
            difference(
                set.outputs(),
                full(&[Indicator::Sma(2), Indicator::Ema(2)], stock_rule(), &bars).outputs()
            ),
            None
        );
    }

    #[test]
    fn set_rule_recomputes_vwap_only_when_the_rule_changes() {
        let c = chicago();
        let bars = vwap_bars([
            at(&c, 7, 15, 50),
            at(&c, 7, 15, 55),
            at(&c, 7, 17, 0),
            at(&c, 7, 17, 5),
        ]);
        let list = [Indicator::Sma(2), Indicator::Vwap];
        let mut set = full(&list, stock_rule(), &bars);
        let before = set.outputs().to_vec();
        // Andere Kerzen gleicher Länge zeigen, was neu gerechnet wird.
        let other: Vec<Bar> = bars
            .iter()
            .map(|b| candle(b.time, b.high * 2.0, b.low * 2.0, b.close * 2.0, b.volume))
            .collect();
        // Gleiche Regel: nichts.
        set.set_rule(stock_rule(), &other);
        assert_eq!(difference(set.outputs(), &before), None);
        // Andere Regel: nur VWAP neu, mit Neubeginn um 17:00 Chicago
        // (20, 23, 40, 43 statt 10, 11,5, 20, 21,5).
        set.set_rule(future_rule(), &other);
        assert_eq!(set.rule(), &future_rule());
        assert_eq!(difference(&set.outputs()[..1], &before[..1]), None);
        assert_close(&set.outputs()[1].lines[0], &[20.0, 23.0, 40.0, 43.0]);
        // Tageskerzen: VWAP ohne Wert.
        let daily = SessionRule::new(InstrumentKind::Future, c, BarSize::D1);
        set.set_rule(daily, &bars);
        assert_close(&set.outputs()[1].lines[0], &[NAN; 4]);
    }

    /// Preise in Vierteln: Tief, Spanne, Lage von Eröffnung und Schluss in
    /// der Spanne, Volumen (oft 0). Wenige Stufen, damit gleiche Schlüsse
    /// (flacher RSI) oft vorkommen.
    fn arb_prices() -> impl proptest::strategy::Strategy<Value = (u32, u32, u32, u32, u32)> {
        use proptest::prelude::*;
        (
            4u32..40,
            0u32..6,
            0u32..6,
            0u32..6,
            prop_oneof![Just(0u32), 1u32..1000],
        )
    }

    fn make_bar(time: i64, (low, span, open, close, volume): (u32, u32, u32, u32, u32)) -> Bar {
        let q = |ticks: u32| f64::from(ticks) * 0.25;
        let bar = Bar {
            time,
            open: q(low + open.min(span)),
            high: q(low + span),
            low: q(low),
            close: q(low + close.min(span)),
            volume: f64::from(volume),
        };
        debug_assert!(bar.validate().is_ok());
        bar
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(400))]

        /// Beliebige Folgen aus „letzte Kerze ändern“ und „Kerze anhängen“
        /// (dabei auch die vorige ändern): nach jedem Schritt bitgenau wie
        /// eine volle Rechnung über dieselben Kerzen.
        #[test]
        fn incremental_equals_full(
            rule_pick in 0usize..3,
            start in proptest::collection::vec((arb_prices(), 1i64..160), 0..25),
            steps in proptest::collection::vec(
                (
                    proptest::bool::ANY,
                    proptest::option::of(arb_prices()),
                    arb_prices(),
                    1i64..160,
                ),
                1..40,
            ),
        ) {
            let rule = match rule_pick {
                0 => future_rule(),
                1 => stock_rule(),
                _ => SessionRule::new(InstrumentKind::Stock, ny(), BarSize::D1),
            };
            let mut time = at(&chicago(), 7, 12, 0);
            let mut bars: Vec<Bar> = Vec::new();
            for (prices, gap) in start {
                time += 300 * gap;
                bars.push(make_bar(time, prices));
            }
            let mut sets: Vec<IndicatorSet> = ALL_KINDS
                .iter()
                .map(|list| full(list, rule.clone(), &bars))
                .collect();
            for (append, previous, prices, gap) in steps {
                let change = if append || bars.is_empty() {
                    if let Some(p) = previous && let Some(last) = bars.last_mut() {
                        *last = make_bar(last.time, p);
                    }
                    time += 300 * gap;
                    bars.push(make_bar(time, prices));
                    Change::Appended
                } else {
                    let last = bars.last_mut().unwrap();
                    *last = make_bar(last.time, prices);
                    Change::LastBar
                };
                for (set, list) in sets.iter_mut().zip(ALL_KINDS) {
                    set.update(&bars, change);
                    let fresh = full(&list, rule.clone(), &bars);
                    let diff = difference(set.outputs(), fresh.outputs());
                    proptest::prop_assert!(diff.is_none(), "{:?} nach {:?}", diff, change);
                }
            }
        }
    }
}
