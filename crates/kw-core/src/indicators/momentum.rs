//! Oszillatoren aus Kursen. Eine fehlende Basis (z. B. eine
//! Handelsspanne von null) ist kein Signal am unteren Anschlag.

use super::{Bar, length, trend::extremes, window};

fn position(value: f64, low: f64, high: f64) -> f64 {
    if high > low {
        100.0 * ((value - low) / (high - low))
    } else {
        f64::NAN
    }
}

pub(super) fn stochastic(bars: &[Bar], i: usize, n: u32) -> f64 {
    let (low, high) = extremes(bars, i, n);
    position(bars[i].close, low, high)
}

pub(super) fn stoch_rsi(rsi: &[f64], i: usize, n: u32) -> f64 {
    let Some(w) = window(rsi, i, n) else {
        return f64::NAN;
    };
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in w {
        if !v.is_finite() {
            return f64::NAN;
        }
        low = low.min(v);
        high = high.max(v);
    }
    position(rsi[i], low, high)
}

/// Ein unvollständiges Fenster (auch mit Lücken) bleibt leer. Die
/// Zwischenreihen vermeiden verschachtelte Durchläufe der drei Fenster.
pub(super) fn smooth_pair(raw: &[f64], i: usize, k: u32, d: u32, lines: &mut [Vec<f64>]) {
    let mean = |values: &[f64], n| {
        window(values, i, n).map_or(f64::NAN, |w| w.iter().sum::<f64>() / f64::from(n))
    };
    lines[0][i] = mean(raw, k);
    lines[1][i] = mean(&lines[0], d);
}

pub(super) fn cci(bars: &[Bar], i: usize, n: u32) -> f64 {
    let Some(w) = window(bars, i, n) else {
        return f64::NAN;
    };
    // Relative zum aktuellen typischen Preis rechnen. So ist bei
    // konstantem Preis auch für 0,1 die mittlere Abweichung exakt null.
    let price = |b: &Bar| (b.high + b.low + b.close) / 3.0;
    let base = price(&bars[i]);
    let offsets = w.iter().map(|b| price(b) - base);
    let count = f64::from(n);
    let mean = offsets.clone().sum::<f64>() / count;
    let deviation = offsets.map(|v| (v - mean).abs()).sum::<f64>() / count;
    if deviation == 0.0 {
        0.0
    } else {
        -mean / (0.015 * deviation)
    }
}

pub(super) fn change(bars: &[Bar], i: usize, n: u32, percent: bool) -> f64 {
    let Some(start) = length(n).and_then(|n| i.checked_sub(n)) else {
        return f64::NAN;
    };
    let base = bars[start].close;
    let delta = bars[i].close - base;
    if !percent {
        delta
    } else if base == 0.0 {
        f64::NAN
    } else {
        100.0 * (delta / base)
    }
}
