//! Volumenstudien. Wo das Bezugsvolumen null ist, bleibt der Quotient leer.

use super::{Bar, length, window};

/// OBV beginnt beim Stand null. Die erste Kerze hat keinen Vorgänger,
/// ein unveränderter Schlusskurs trägt ebenfalls nichts bei.
pub(super) fn signed_volume(bars: &[Bar], i: usize) -> f64 {
    let b = &bars[i];
    if i == 0 || b.close == bars[i - 1].close {
        0.0
    } else if b.close > bars[i - 1].close {
        b.volume
    } else {
        -b.volume
    }
}

/// Geldfluss nach Chaikin. Kerzen ohne Spanne sind richtungslos.
pub(super) fn flow(b: &Bar) -> f64 {
    let range = b.high - b.low;
    if range > 0.0 {
        ((b.close - b.low) - (b.high - b.close)) / range * b.volume
    } else {
        0.0
    }
}

fn weighted(bars: &[Bar], i: usize, n: u32, contribution: impl Fn(&Bar) -> f64) -> f64 {
    let Some(w) = window(bars, i, n) else {
        return f64::NAN;
    };
    let (mut value, mut total) = (0.0, 0.0);
    for b in w {
        value += contribution(b);
        total += b.volume;
    }
    if total > 0.0 { value / total } else { f64::NAN }
}

pub(super) fn vwma(bars: &[Bar], i: usize, n: u32) -> f64 {
    weighted(bars, i, n, |b| b.close * b.volume)
}

pub(super) fn cmf(bars: &[Bar], i: usize, n: u32) -> f64 {
    weighted(bars, i, n, flow)
}

/// Die laufende Kerze soll ihren eigenen Vergleichswert nicht verändern.
pub(super) fn relative(bars: &[Bar], i: usize, n: u32) -> f64 {
    let Some(w) = i.checked_sub(1).and_then(|j| window(bars, j, n)) else {
        return f64::NAN;
    };
    let total: f64 = w.iter().map(|b| b.volume).sum();
    if total > 0.0 {
        bars[i].volume / (total / f64::from(n))
    } else {
        f64::NAN
    }
}

/// Betrag je Kerze nach Richtung der Änderung des typischen Preises
/// zuordnen. Auch für rückgerechnete Futures mit negativen Preisen
/// bleiben beide Summen nichtnegativ.
pub(super) fn mfi(bars: &[Bar], i: usize, n: u32) -> f64 {
    let Some(start) = length(n).and_then(|n| i.checked_sub(n)) else {
        return f64::NAN;
    };
    let typical = |b: &Bar| (b.high + b.low + b.close) / 3.0;
    let mut previous = typical(&bars[start]);
    let (mut pos, mut neg) = (0.0, 0.0);
    for b in &bars[start + 1..=i] {
        let price = typical(b);
        let money = price.abs() * b.volume;
        if price > previous {
            pos += money;
        } else if price < previous {
            neg += money;
        }
        previous = price;
    }
    if pos + neg > 0.0 {
        100.0 * (pos / (pos + neg))
    } else {
        f64::NAN
    }
}
