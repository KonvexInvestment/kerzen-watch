//! TD Sequential ([`super::Indicator::TdSequential`]), rein.
//!
//! - **Setup:** Ein Verkaufs-Setup zählt Kerzen, deren Schluss über dem
//!   Schluss von vor vier Kerzen liegt, ein Kauf-Setup solche darunter;
//!   jede andere Kerze beendet die Zählung. Die neunte in Folge schließt
//!   das Setup ab; weiter gezählt wird nicht, ein neues Setup beginnt erst
//!   nach einer Unterbrechung. Perfektioniert ist ein Verkaufs-Setup, wenn
//!   das Hoch von Kerze 8 oder 9 mindestens so hoch ist wie die Hochs von
//!   Kerze 6 und 7; ein Kauf-Setup, wenn das Tief von 8 oder 9 höchstens so
//!   tief ist wie die Tiefs von 6 und 7.
//! - **TDST:** Ein fertiges Kauf-Setup setzt eine Widerstandslinie auf das
//!   höchste wahre Hoch seiner neun Kerzen (Hoch oder, wenn höher, der
//!   Schluss davor), ein Verkaufs-Setup eine Unterstützung auf das tiefste
//!   wahre Tief. Die Linie gilt ab der neunten Kerze, bis ein Schluss sie
//!   bricht (über dem Widerstand, unter der Unterstützung; die brechende
//!   Kerze zählt noch dazu) oder ein neues Setup derselben Richtung sie
//!   ersetzt.
//! - **Countdown:** Nach einem Kauf-Setup zählt der Countdown ab dessen
//!   neunter Kerze jede Kerze, deren Schluss höchstens so hoch ist wie das
//!   Tief von vor zwei Kerzen, nicht unbedingt in Folge. Die 13 gilt nur,
//!   wenn das Tief der Kerze höchstens der Schluss der achten
//!   Countdown-Kerze ist; sonst steht [`DEFERRED`] („+“) und der Countdown
//!   wartet auf die nächste passende Kerze. Abgebrochen wird er, wenn ein
//!   Verkaufs-Setup fertig wird oder ein Schluss über der TDST-Linie seines
//!   Setups liegt; ein neues Kauf-Setup beginnt ihn neu. Der Verkaufs-
//!   Countdown ebenso mit Schluss mindestens Hoch von vor zwei Kerzen.
//!
//! Jeder Wert steht an seiner eigenen Kerze und hängt nur vom Stand nach
//! der Kerze davor ([`TdState`]) und den Kerzen bis zu ihr ab; so ist die
//! schrittweise Rechnung genau die volle.

use crate::bar::Bar;

/// Linien in [`super::Output::lines`]: Zahl des Verkaufs- bzw.
/// Kauf-Setups (1 bis 9) an der Kerze, sonst `NaN`.
pub const TD_SELL_SETUP: usize = 0;
pub const TD_BUY_SETUP: usize = 1;
/// Zahl des Verkaufs- bzw. Kauf-Countdowns (1 bis 13, [`DEFERRED`] für
/// eine aufgeschobene 13), sonst `NaN`.
pub const TD_SELL_COUNTDOWN: usize = 2;
pub const TD_BUY_COUNTDOWN: usize = 3;
/// TDST-Unterstützung (aus einem Verkaufs-Setup) und -Widerstand (aus einem
/// Kauf-Setup), solange sie gelten, sonst `NaN`.
pub const TD_SUPPORT: usize = 4;
pub const TD_RESISTANCE: usize = 5;
/// `1.0` an der neunten Kerze eines perfektionierten Setups, sonst `NaN`.
pub const TD_PERFECT: usize = 6;
/// Zahl der Linien.
pub const TD_LINES: usize = 7;

/// Wert einer aufgeschobenen 13 im Countdown („+“).
pub const DEFERRED: f64 = 0.0;

/// Kerzen eines Setups.
pub const SETUP_BARS: u32 = 9;
/// Kerzen eines Countdowns.
pub const COUNTDOWN_BARS: u32 = 13;
/// Abstand des Vergleichs im Setup.
const SETUP_LAG: usize = 4;
/// Abstand des Vergleichs im Countdown.
const COUNTDOWN_LAG: usize = 2;

/// Ein laufender Countdown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Countdown {
    /// Bisher gezählte Kerzen, 0 bis 12.
    count: u32,
    /// Schluss der achten Countdown-Kerze (`NaN` davor).
    close8: f64,
    /// TDST-Linie seines Setups: ein Schluss darüber (Kauf) bzw. darunter
    /// (Verkauf) bricht ihn ab.
    tdst: f64,
}

impl Countdown {
    fn start(tdst: f64) -> Countdown {
        Countdown {
            count: 0,
            close8: f64::NAN,
            tdst,
        }
    }
}

/// Stand nach einer Kerze.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TdState {
    /// Kerzen in Folge mit Schluss über bzw. unter dem von vor vier.
    sell_run: u32,
    buy_run: u32,
    sell_countdown: Option<Countdown>,
    buy_countdown: Option<Countdown>,
    /// Geltende TDST-Linien (`NaN` ohne).
    support: f64,
    resistance: f64,
}

impl TdState {
    /// Stand vor der ersten Kerze.
    pub(crate) const START: TdState = TdState {
        sell_run: 0,
        buy_run: 0,
        sell_countdown: None,
        buy_countdown: None,
        support: f64::NAN,
        resistance: f64::NAN,
    };
}

/// Wahres Hoch von Kerze `j`: ihr Hoch oder der Schluss davor, wenn höher.
fn true_high(bars: &[Bar], j: usize) -> f64 {
    match j.checked_sub(1) {
        Some(k) => bars[j].high.max(bars[k].close),
        None => bars[j].high,
    }
}

/// Wahres Tief von Kerze `j`: ihr Tief oder der Schluss davor, wenn tiefer.
fn true_low(bars: &[Bar], j: usize) -> f64 {
    match j.checked_sub(1) {
        Some(k) => bars[j].low.min(bars[k].close),
        None => bars[j].low,
    }
}

/// Ein Schritt des Countdowns an Kerze `i`, wenn sie zählt (`counts`):
/// schreibt die Zahl (oder [`DEFERRED`]) nach `out` und gibt den Countdown
/// danach zurück; `None`, wenn er mit der 13 fertig ist. `reaches(c8)`
/// prüft die Bedingung der 13 gegen den Schluss der achten Kerze.
fn count_step(
    mut countdown: Countdown,
    counts: bool,
    close: f64,
    reaches: impl Fn(f64) -> bool,
    out: &mut f64,
) -> Option<Countdown> {
    if !counts {
        return Some(countdown);
    }
    if countdown.count + 1 < COUNTDOWN_BARS {
        countdown.count += 1;
        if countdown.count == 8 {
            countdown.close8 = close;
        }
        *out = f64::from(countdown.count);
        return Some(countdown);
    }
    if reaches(countdown.close8) {
        *out = f64::from(COUNTDOWN_BARS);
        None
    } else {
        *out = DEFERRED;
        Some(countdown)
    }
}

/// Rechnet Kerze `i` aus dem Stand nach Kerze `i − 1`, schreibt ihre Werte
/// an `i` in die Linien ([`TD_LINES`]) und gibt den Stand nach ihr zurück.
pub(crate) fn step(bars: &[Bar], i: usize, previous: TdState, lines: &mut [Vec<f64>]) -> TdState {
    let previous = if i == 0 { TdState::START } else { previous };
    // Eine laufende Kerze wird mehrmals gerechnet: Werte eines früheren
    // Stands dürfen nicht stehen bleiben.
    for line in lines.iter_mut() {
        line[i] = f64::NAN;
    }
    let bar = &bars[i];
    let close = bar.close;
    // Setup.
    let (sell_run, buy_run) = match i.checked_sub(SETUP_LAG) {
        Some(k) => {
            let before = bars[k].close;
            (
                if close > before {
                    previous.sell_run + 1
                } else {
                    0
                },
                if close < before {
                    previous.buy_run + 1
                } else {
                    0
                },
            )
        }
        None => (0, 0),
    };
    if (1..=SETUP_BARS).contains(&sell_run) {
        lines[TD_SELL_SETUP][i] = f64::from(sell_run);
    }
    if (1..=SETUP_BARS).contains(&buy_run) {
        lines[TD_BUY_SETUP][i] = f64::from(buy_run);
    }
    let sell_done = sell_run == SETUP_BARS;
    let buy_done = buy_run == SETUP_BARS;
    // Kerzen 6 bis 9 des fertigen Setups: `i − 3` bis `i`.
    let setup = |from_end: usize| &bars[i - from_end];
    if sell_done && setup(1).high.max(setup(0).high) >= setup(3).high.max(setup(2).high) {
        lines[TD_PERFECT][i] = 1.0;
    }
    if buy_done && setup(1).low.min(setup(0).low) <= setup(3).low.min(setup(2).low) {
        lines[TD_PERFECT][i] = 1.0;
    }
    // TDST: die geltende Linie steht noch an der Kerze, die sie bricht; ein
    // neues Setup ersetzt sie ab seiner neunten Kerze.
    let first = (i + 1).saturating_sub(SETUP_BARS as usize);
    let mut support = previous.support;
    lines[TD_SUPPORT][i] = support;
    if close < support {
        support = f64::NAN;
    }
    if sell_done {
        support = (first..=i)
            .map(|j| true_low(bars, j))
            .fold(f64::INFINITY, f64::min);
        lines[TD_SUPPORT][i] = support;
    }
    let mut resistance = previous.resistance;
    lines[TD_RESISTANCE][i] = resistance;
    if close > resistance {
        resistance = f64::NAN;
    }
    if buy_done {
        resistance = (first..=i)
            .map(|j| true_high(bars, j))
            .fold(f64::NEG_INFINITY, f64::max);
        lines[TD_RESISTANCE][i] = resistance;
    }
    // Countdown: abbrechen, neu beginnen, zählen.
    let mut buy_countdown = previous
        .buy_countdown
        .filter(|c| !sell_done && (close <= c.tdst || c.tdst.is_nan()));
    let mut sell_countdown = previous
        .sell_countdown
        .filter(|c| !buy_done && (close >= c.tdst || c.tdst.is_nan()));
    if buy_done {
        buy_countdown = Some(Countdown::start(resistance));
    }
    if sell_done {
        sell_countdown = Some(Countdown::start(support));
    }
    if let Some(k) = i.checked_sub(COUNTDOWN_LAG) {
        let low = bar.low;
        let high = bar.high;
        buy_countdown = buy_countdown.and_then(|c| {
            count_step(
                c,
                close <= bars[k].low,
                close,
                |c8| low <= c8,
                &mut lines[TD_BUY_COUNTDOWN][i],
            )
        });
        sell_countdown = sell_countdown.and_then(|c| {
            count_step(
                c,
                close >= bars[k].high,
                close,
                |c8| high >= c8,
                &mut lines[TD_SELL_COUNTDOWN][i],
            )
        });
    }
    TdState {
        sell_run,
        buy_run,
        sell_countdown,
        buy_countdown,
        support,
        resistance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAN: f64 = f64::NAN;

    /// Kerzen aus Schlusskursen, Hoch und Tief je 0,5 darüber und darunter.
    fn from_closes(closes: &[f64]) -> Vec<Bar> {
        closes
            .iter()
            .enumerate()
            .map(|(i, &c)| Bar {
                time: 1_800_000_000 + 60 * i as i64,
                open: c,
                high: c + 0.5,
                low: c - 0.5,
                close: c,
                volume: 100.0,
            })
            .collect()
    }

    fn run(bars: &[Bar]) -> Vec<Vec<f64>> {
        let mut lines = vec![vec![NAN; bars.len()]; TD_LINES];
        let mut state = TdState::START;
        for i in 0..bars.len() {
            state = step(bars, i, state, &mut lines);
        }
        lines
    }

    /// Indizes und Werte einer Linie, an denen sie einen Wert hat.
    fn marks(line: &[f64]) -> Vec<(usize, f64)> {
        line.iter()
            .enumerate()
            .filter(|(_, v)| !v.is_nan())
            .map(|(i, &v)| (i, v))
            .collect()
    }

    /// Vier Kerzen bei 40, dann je eine 1 tiefer: Kauf-Setup 1 bis 9 an
    /// Kerze 4 bis 12, danach jede Kerze ein Countdown-Schritt.
    fn falling(len: usize) -> Vec<f64> {
        (0..len)
            .map(|i| if i < 4 { 40.0 } else { 40.0 - (i as f64 - 3.0) })
            .collect()
    }

    #[test]
    fn a_falling_market_counts_setup_nine_and_countdown_thirteen() {
        let lines = run(&from_closes(&falling(26)));
        let setup: Vec<(usize, f64)> = (4..=12).map(|i| (i, (i - 3) as f64)).collect();
        assert_eq!(marks(&lines[TD_BUY_SETUP]), setup);
        assert!(marks(&lines[TD_SELL_SETUP]).is_empty());
        // Perfektioniert: Tief von 9 unter den Tiefs von 6 und 7.
        assert_eq!(marks(&lines[TD_PERFECT]), [(12, 1.0)]);
        // Widerstand ab Kerze 12: das wahre Hoch von Kerze 4 ist der Schluss
        // davor, 40.
        assert!(lines[TD_RESISTANCE][..12].iter().all(|v| v.is_nan()));
        assert!(lines[TD_RESISTANCE][12..].iter().all(|&v| v == 40.0));
        // Countdown 1 an Kerze 12 (der neunten des Setups), 13 an Kerze 24:
        // ihr Tief 18,5 liegt unter dem Schluss der achten (Kerze 19, 24).
        let countdown: Vec<(usize, f64)> = (12..=24).map(|i| (i, (i - 11) as f64)).collect();
        assert_eq!(marks(&lines[TD_BUY_COUNTDOWN]), countdown);
        assert!(marks(&lines[TD_SELL_COUNTDOWN]).is_empty());
    }

    #[test]
    fn thirteen_waits_for_a_low_under_the_eighth_close() {
        // Bis Countdown 12 an Kerze 23 wie oben (Schluss der achten: 24),
        // dann ein Anstieg: Kerze 26 zählt, ihr Tief 28,5 liegt aber über
        // 24, also „+“. Kerze 27 zählt mit Tief 19,5: die 13.
        let mut closes = falling(24);
        closes.extend([30.0, 31.0, 29.0, 20.0]);
        let lines = run(&from_closes(&closes));
        let countdown = marks(&lines[TD_BUY_COUNTDOWN]);
        assert_eq!(
            countdown[countdown.len() - 3..],
            [(23, 12.0), (26, DEFERRED), (27, 13.0)]
        );
    }

    #[test]
    fn a_close_over_the_tdst_line_ends_countdown_and_line() {
        // Countdown läuft (1 an Kerze 12), dann schließt Kerze 16 über 40.
        let mut closes = falling(16);
        closes.extend([41.0, 30.0, 29.0, 28.0]);
        let lines = run(&from_closes(&closes));
        let countdown = marks(&lines[TD_BUY_COUNTDOWN]);
        assert_eq!(countdown.last(), Some(&(15, 4.0)));
        // Die Linie steht noch an der brechenden Kerze, danach nicht mehr.
        assert_eq!(lines[TD_RESISTANCE][16], 40.0);
        assert!(lines[TD_RESISTANCE][17..].iter().all(|v| v.is_nan()));
    }

    #[test]
    fn an_opposite_setup_ends_the_countdown_and_a_new_one_restarts_it() {
        // Nach dem Kauf-Setup steigt der Kurs neun Kerzen lang über den
        // Schluss von vor vier, bleibt aber unter der Linie bei 40: das
        // Verkaufs-Setup bricht den Kauf-Countdown ab.
        let mut closes = falling(14);
        closes.extend((1..=14).map(|k| 26.0 + k as f64));
        // Danach fiele der Kurs wieder: ohne Abbruch zählte der Countdown.
        closes.extend([30.0, 29.0, 28.0]);
        let lines = run(&from_closes(&closes));
        let sell = marks(&lines[TD_SELL_SETUP]);
        let nine = sell.iter().find(|&&(_, v)| v == 9.0).expect("Verkaufs-9").0;
        assert!(lines[TD_BUY_COUNTDOWN][nine..].iter().all(|v| v.is_nan()));
        // Die Unterstützung des Verkaufs-Setups gilt ab seiner neunten Kerze.
        assert!(lines[TD_SUPPORT][nine].is_finite());
        // Ein zweites Kauf-Setup während des Countdowns beginnt ihn neu:
        // ohne Neubeginn stünde dort die 11.
        let mut closes = falling(14);
        closes.extend([35.0, 35.0, 35.0, 35.0]);
        closes.extend((1..=9).map(|k| 35.0 - k as f64));
        let lines = run(&from_closes(&closes));
        let nines: Vec<usize> = marks(&lines[TD_BUY_SETUP])
            .into_iter()
            .filter(|&(_, v)| v == 9.0)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(nines.len(), 2);
        assert_eq!(lines[TD_BUY_COUNTDOWN][nines[1]], 1.0);
    }

    #[test]
    fn a_mirrored_market_swaps_buy_and_sell() {
        // Preise an 100 gespiegelt: Kauf wird Verkauf, Unterstützung wird
        // Widerstand.
        let mut closes = falling(24);
        closes.extend([30.0, 31.0, 29.0, 20.0, 25.0, 33.0, 41.0, 39.0]);
        let bars = from_closes(&closes);
        let mirrored: Vec<Bar> = bars
            .iter()
            .map(|b| Bar {
                open: 100.0 - b.open,
                high: 100.0 - b.low,
                low: 100.0 - b.high,
                close: 100.0 - b.close,
                ..*b
            })
            .collect();
        let a = run(&bars);
        let b = run(&mirrored);
        let same = |x: &[f64], y: &[f64]| {
            x.iter()
                .zip(y)
                .all(|(p, q)| (p.is_nan() && q.is_nan()) || p == q)
        };
        let flipped = |x: &[f64]| x.iter().map(|v| 100.0 - v).collect::<Vec<f64>>();
        assert!(same(&a[TD_BUY_SETUP], &b[TD_SELL_SETUP]));
        assert!(same(&a[TD_SELL_SETUP], &b[TD_BUY_SETUP]));
        assert!(same(&a[TD_BUY_COUNTDOWN], &b[TD_SELL_COUNTDOWN]));
        assert!(same(&a[TD_SELL_COUNTDOWN], &b[TD_BUY_COUNTDOWN]));
        assert!(same(&flipped(&a[TD_RESISTANCE]), &b[TD_SUPPORT]));
        assert!(same(&flipped(&a[TD_SUPPORT]), &b[TD_RESISTANCE]));
        assert!(same(&a[TD_PERFECT], &b[TD_PERFECT]));
        assert!(!marks(&a[TD_BUY_COUNTDOWN]).is_empty());
    }

    #[test]
    fn an_unperfected_nine_has_no_mark() {
        // Kauf-Setup, dessen Kerzen 8 und 9 über dem Tief von 7 bleiben:
        // Kerze 10 (die siebte) fällt tief, 11 und 12 schließen nur knapp
        // unter dem Schluss von vor vier.
        let mut closes = falling(10);
        closes.extend([20.0, 33.5, 32.5]);
        let lines = run(&from_closes(&closes));
        assert_eq!(lines[TD_BUY_SETUP][12], 9.0);
        assert!(lines[TD_PERFECT][12].is_nan());
    }
}
