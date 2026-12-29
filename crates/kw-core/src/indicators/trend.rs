//! Trendlinien und Richtungsbewegung. Die Rekursion sitzt immer am Ende
//! der Reihe, so dass eine Korrektur der letzten Kerze rückstandsfrei ist.

use super::{Bar, Carry, atr, length, true_range, window};

fn weighted(values: impl Iterator<Item = f64>, n: u32) -> f64 {
    let sum: f64 = values.enumerate().map(|(i, v)| (i + 1) as f64 * v).sum();
    let n = f64::from(n);
    sum * 2.0 / (n * (n + 1.0))
}

pub(super) fn wma(bars: &[Bar], i: usize, n: u32) -> f64 {
    window(bars, i, n).map_or(f64::NAN, |w| weighted(w.iter().map(|b| b.close), n))
}

/// Beide abgeleiteten Perioden auf die nächste ganze Zahl runden.
/// Das Zwischenfenster enthält bis zur ersten vollen WMA noch NaN.
pub(super) fn hma(bars: &[Bar], i: usize, n: u32, raw: &mut [f64]) -> f64 {
    raw[i] = 2.0 * wma(bars, i, n.div_ceil(2)) - wma(bars, i, n);
    let root = f64::from(n).sqrt().round() as u32;
    window(raw, i, root).map_or(f64::NAN, |w| weighted(w.iter().copied(), root))
}

pub(super) fn extremes(bars: &[Bar], i: usize, n: u32) -> (f64, f64) {
    let Some(w) = window(bars, i, n) else {
        return (f64::NAN, f64::NAN);
    };
    w.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
            (lo.min(b.low), hi.max(b.high))
        })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Sar {
    rising: bool,
    level: f64,
    extreme: f64,
    acceleration: u32,
}

/// Start an der zweiten Kerze, Richtung nach den beiden Schlusskursen.
/// Der erste Punkt liegt am gegenüberliegenden Extrem des Kerzenpaars.
/// Bei einem Wechsel darf auch eine Außenkerze den neuen Punkt nicht schneiden.
pub(super) fn sar(
    bars: &[Bar],
    i: usize,
    step: u32,
    maximum: u32,
    previous: Carry,
    points: &mut [f64],
) -> Carry {
    if i == 0 || step == 0 || step > maximum {
        return Carry::Nothing;
    }
    let b = &bars[i];
    let prev = &bars[i - 1];
    let state = if let Carry::Sar(s) = previous {
        let before = &bars[i - 2];
        let next = s.level + (s.extreme - s.level) * (f64::from(s.acceleration) / 100.);
        let (level, extreme) = if s.rising {
            (next.min(prev.low).min(before.low), s.extreme.max(b.high))
        } else {
            (next.max(prev.high).max(before.high), s.extreme.min(b.low))
        };
        let reverse = if s.rising {
            b.low < level
        } else {
            b.high > level
        };
        if reverse {
            Sar {
                rising: !s.rising,
                level: extreme,
                extreme: if s.rising { b.low } else { b.high },
                acceleration: step,
            }
        } else {
            Sar {
                level,
                extreme,
                acceleration: if extreme != s.extreme {
                    s.acceleration.saturating_add(step).min(maximum)
                } else {
                    s.acceleration
                },
                ..s
            }
        }
    } else {
        let rising = b.close >= prev.close;
        let (low, high) = (b.low.min(prev.low), b.high.max(prev.high));
        Sar {
            rising,
            level: if rising { low } else { high },
            extreme: if rising { high } else { low },
            acceleration: step,
        }
    };
    points[i] = state.level;
    Carry::Sar(state)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Supertrend {
    range: f64,
    upper: f64,
    lower: f64,
    rising: bool,
}

/// Die erste vollständige ATR startet am oberen Band. Steigend und
/// fallend sind getrennte Linien, damit beim Wechsel keine Verbindung
/// quer durch die Kerzen und bei einer Korrektur keine alte Marke bleibt.
pub(super) fn supertrend(
    bars: &[Bar],
    i: usize,
    n: u32,
    factor: u32,
    previous: Carry,
    lines: &mut [Vec<f64>],
) -> Carry {
    let prev = match previous {
        Carry::Supertrend(state) => Some(state),
        _ => None,
    };
    let range = atr(bars, i, n, prev.map_or(f64::NAN, |s| s.range));
    lines[0][i] = f64::NAN;
    lines[1][i] = f64::NAN;
    if !range.is_finite() {
        return Carry::Nothing;
    }
    let b = &bars[i];
    let mid = (b.high + b.low) / 2.0;
    let width = f64::from(factor) / 10.0 * range;
    let (mut lower, mut upper) = (mid - width, mid + width);
    let mut rising = false;
    if let Some(p) = prev {
        let last_close = bars[i - 1].close;
        if last_close >= p.lower {
            lower = lower.max(p.lower);
        }
        if last_close <= p.upper {
            upper = upper.min(p.upper);
        }
        rising = if p.rising {
            b.close >= lower
        } else {
            b.close > upper
        };
    }
    if rising {
        lines[0][i] = lower;
    } else {
        lines[1][i] = upper;
    }
    Carry::Supertrend(Supertrend {
        range,
        upper,
        lower,
        rising,
    })
}

/// Bis zur ersten vollständigen Periode sind die Felder Summen. Danach
/// werden TR und beide DM als geglättete Summen, ADX als Mittel geführt.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Directional {
    tr: f64,
    plus: f64,
    minus: f64,
    adx: f64,
}

/// Ab Änderung n sind +DI und −DI definiert. Erst n DX-Werte später
/// (einschließlich dieses ersten Wertes) steht auch der ADX fest.
pub(super) fn directional(
    bars: &[Bar],
    i: usize,
    n: u32,
    previous: Carry,
    lines: &mut [Vec<f64>],
) -> Carry {
    let Some(period) = length(n).filter(|_| i > 0) else {
        return Carry::Nothing;
    };
    let mut state = match previous {
        Carry::Adx(s) => s,
        _ => Directional::default(),
    };
    let up = bars[i].high - bars[i - 1].high;
    let down = bars[i - 1].low - bars[i].low;
    let n = f64::from(n);
    let add = |sum: f64, value| {
        if i <= period {
            sum + value
        } else {
            sum - sum / n + value
        }
    };
    state.tr = add(state.tr, true_range(bars, i));
    state.plus = add(state.plus, if up > down { up.max(0.0) } else { 0.0 });
    state.minus = add(state.minus, if down > up { down.max(0.0) } else { 0.0 });
    if i >= period {
        let percent = |a: f64, b: f64| if b > 0.0 { 100.0 * (a / b) } else { 0.0 };
        lines[1][i] = percent(state.plus, state.tr);
        lines[2][i] = percent(state.minus, state.tr);
        let dx = percent((state.plus - state.minus).abs(), state.plus + state.minus);
        let first = 2 * period - 1;
        if i <= first {
            state.adx += dx;
            if i == first {
                state.adx /= n;
            }
        } else {
            state.adx = (state.adx * (n - 1.0) + dx) / n;
        }
        if i >= first {
            lines[0][i] = state.adx;
        }
    }
    Carry::Adx(state)
}
