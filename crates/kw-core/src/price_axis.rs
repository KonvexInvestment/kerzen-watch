//! Preisachse (Plan S4.2).
//!
//! - Schritte `{1, 2, 5} · 10^k`, nur ganzzahlige Vielfache von minTick.
//!   Hat der Tick andere Primfaktoren als 2 und 5 (etwa 0,03), gibt es
//!   keinen solchen Schritt; dann gelten die Vielfachen `{1, 2, 5} · 10^k`
//!   des Ticks selbst.
//! - Gewählt wird der kleinste Schritt, dessen Abstand auf dem Bildschirm
//!   mindestens [`PITCH_LINES`] Zeilenhöhen beträgt; die Zeilenhöhe ist an
//!   der Schrift gemessen. Damit folgen Abstand und Anzahl aus der Texthöhe.
//! - Bei sehr großen Preisen kann ein `f64` benachbarte Vielfache nicht
//!   mehr trennen; zwei Texte ergäben denselben Wert und dieselbe Zeile.
//!   Deshalb wird jede Wahl an den tatsächlichen Werten und Zeilen geprüft:
//!   Werte streng steigend, Kästen mindestens eine Kastenhöhe getrennt.
//!   Sonst gilt der nächstgröbere Schritt (Codex S4 R1).
//! - Nachkommastellen = max(Stellen von minTick, Stellen des Schritts).
//! - Jede Beschriftung ist ein exakter Dezimaltext; ihr Wert ist dieser
//!   Text als `f64` gelesen und liegt in `price_lo ..= price_hi`. Gezeigt
//!   wird nur, was ganz in die Fläche passt, mittig auf der Zeile des Werts.

use crate::decimal::{MAX_DECIMALS, Tick, format_fixed, scaled};
use crate::view::Viewport;

/// Mindestabstand zweier Beschriftungen in Zeilenhöhen.
pub const PITCH_LINES: u32 = 2;

/// Größter Exponent `e` in `c · 10^e` Tick-Einheiten, der noch versucht
/// wird; darüber ist jeder Schritt größer als `f64::MAX`.
const MAX_EXP: u32 = 400;

/// Ein Schritt `n · 10^exp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub n: u128,
    pub exp: i32,
}

impl Step {
    /// Wert als nächstgelegener `f64`; `∞`, wenn er zu groß ist.
    pub fn value(&self) -> f64 {
        format!("{}e{}", self.n, self.exp)
            .parse()
            .unwrap_or(f64::INFINITY)
    }

    /// Nachkommastellen des Schritts.
    pub fn decimals(&self) -> u32 {
        self.exp.min(0).unsigned_abs()
    }
}

/// Eine Beschriftung. `top` ist die obere Kante des Textkastens relativ zum
/// oberen Rand der Fläche.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceLabel {
    pub text: String,
    pub value: f64,
    pub top: i64,
}

/// Preisachse einer Ansicht.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceAxis {
    pub step: Option<Step>,
    /// Nachkommastellen der Beschriftungen und des Preises an der Maus.
    pub decimals: u32,
    /// Von unten nach oben (steigende Werte).
    pub labels: Vec<PriceLabel>,
}

/// Nachkommastellen der Achse: max(Stellen von minTick, Stellen des
/// Schritts); ohne lesbaren Tick [`MAX_DECIMALS`].
pub fn axis_decimals(tick: Option<Tick>, step: Option<Step>) -> u32 {
    match tick {
        Some(t) => t.decimals().max(step.map_or(0, |s| s.decimals())),
        None => MAX_DECIMALS,
    }
}

/// Mögliche Schritte in steigender Reihenfolge.
pub fn candidates(tick: Tick) -> impl Iterator<Item = Step> {
    let friendly = tick.is_decimal_friendly();
    let d = tick.decimals() as i32;
    (0..=MAX_EXP).flat_map(move |e| {
        [1u128, 2, 5].into_iter().filter_map(move |c| {
            let exp = e as i32 - d;
            if friendly {
                // c · 10^e Tick-Einheiten von 10^−d: Vielfaches von units.
                tick.divides(c, e).then_some(Step { n: c, exp })
            } else {
                // c · 10^e Ticks; units ≤ 2¹²⁰, also passt c · units.
                Some(Step {
                    n: c * tick.units(),
                    exp,
                })
            }
        })
    })
}

/// Abstand eines Schritts in physischen Pixeln.
pub fn step_px(step: f64, view: &Viewport) -> f64 {
    let (lo, hi) = (view.price_lo, view.price_hi);
    let h = f64::from(view.plot.height);
    let span = hi - lo;
    if span.is_finite() {
        step / span * h
    } else {
        step / 2.0 / (hi / 2.0 - lo / 2.0) * h
    }
}

/// Kleinster Schritt mit mindestens `pitch` Pixeln Abstand.
pub fn choose_step(tick: Tick, view: &Viewport, pitch: f64) -> Option<Step> {
    for step in candidates(tick) {
        let v = step.value();
        if !v.is_finite() {
            return None;
        }
        if step_px(v, view) >= pitch {
            return Some(step);
        }
    }
    None
}

/// Jenseits von 2⁵³ sind die Vielfachen eines Schritts nicht mehr exakt
/// zählbar.
const EXACT_LIMIT: f64 = 9_007_199_254_740_992.0;

/// Beschriftungen für einen Schritt; `None`, wenn die Werte nicht streng
/// steigen oder zwei Kästen einander näher als `h` kommen.
fn labels_for(view: &Viewport, step: Step, decimals: u32, h: i64) -> Option<Vec<PriceLabel>> {
    let height = i64::from(view.plot.height);
    let s = step.value();
    let (lo, hi) = (view.price_lo, view.price_hi);
    let (j_lo, j_hi) = ((lo / s).ceil(), (hi / s).floor());
    if !(j_lo.abs() <= EXACT_LIMIT && j_hi.abs() <= EXACT_LIMIT) {
        return None;
    }
    let (j_lo, j_hi) = (j_lo as i64 - 1, j_hi as i64 + 1);
    // Mehr Vielfache als Zeilen kann es bei pitch ≥ 2 nicht geben; die
    // Grenze schützt nur vor Rundungsfehlern bei riesigen Spannen.
    if j_hi - j_lo > height + 3 {
        return None;
    }
    let mut labels: Vec<PriceLabel> = Vec::new();
    for j in j_lo..=j_hi {
        let Some(n) = i128::from(j).checked_mul(step.n as i128) else {
            continue;
        };
        let text = scaled(n, step.exp, decimals);
        let Ok(value) = text.parse::<f64>() else {
            continue;
        };
        // Der Text muss der Text seines f64 sein, wie ihn das Fadenkreuz in
        // dieser Zeile zeigt; sonst stünden zwei Preise für einen Wert da,
        // etwa „…000.04“ für den f64 mit der Darstellung „…000.05“ (Codex
        // S4 R3). Dann taugt der Schritt nicht.
        if format_fixed(value, decimals) != text {
            return None;
        }
        if !(lo <= value && value <= hi) {
            continue;
        }
        let row = view.local_row(value);
        let top = row - (h - 1) / 2;
        if top < 0 || top + h > height {
            continue;
        }
        if let Some(prev) = labels.last()
            && !(prev.value < value && prev.top - top >= h)
        {
            return None;
        }
        labels.push(PriceLabel { text, value, top });
    }
    Some(labels)
}

/// Preisachse für die Ansicht; `box_h` ist die Höhe eines Textkastens in
/// physischen Pixeln.
pub fn price_axis(view: &Viewport, tick: Option<Tick>, box_h: u32) -> PriceAxis {
    let empty = |step| PriceAxis {
        step,
        decimals: axis_decimals(tick, step),
        labels: Vec::new(),
    };
    let (Some(tick), true) = (tick, view.plot.is_drawable()) else {
        return empty(None);
    };
    let h = i64::from(box_h.max(1));
    let pitch = (PITCH_LINES as f64) * h as f64;
    let Some(first) = choose_step(tick, view, pitch) else {
        return empty(None);
    };
    // Vom kleinsten passenden Schritt an der erste, dessen Werte und Zeilen
    // getrennt sind. Hat ein Schritt keinen Wert, dessen Kasten ganz in der
    // Fläche liegt, kann nur noch der nächste einen haben: Die Vielfachen
    // jedes späteren Schritts sind Vielfache dieses (Schritte 1, 2, 5 je
    // Dekade). Er wird noch versucht, dann bleibt die Achse leer (Codex S4 R2).
    let mut none_inside: Option<(Step, u32)> = None;
    for step in candidates(tick).skip_while(|c| *c != first) {
        if !step.value().is_finite() {
            break;
        }
        let decimals = axis_decimals(Some(tick), Some(step));
        match labels_for(view, step, decimals, h) {
            Some(labels) if !labels.is_empty() => {
                return PriceAxis {
                    step: Some(step),
                    decimals,
                    labels,
                };
            }
            _ if none_inside.is_some() => break,
            Some(_) => none_inside = Some((step, decimals)),
            None => {}
        }
    }
    match none_inside {
        Some((step, decimals)) => PriceAxis {
            step: Some(step),
            decimals,
            labels: Vec::new(),
        },
        None => empty(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decimal::parse_units;
    use crate::view::PlotRect;
    use proptest::prelude::*;

    fn view(lo: f64, hi: f64, height: u32) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 100,
            height,
        };
        Viewport::with_left_edge(0.0, 8.0, lo, hi, plot, 1.0)
    }

    fn texts(axis: &PriceAxis) -> Vec<&str> {
        axis.labels.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn cents_with_half_dollar_steps() {
        // 1000 Zeilen für 10 Dollar: 0,2 sind 20 px, 0,5 sind 50 px ≥ 32.
        let axis = price_axis(&view(600.0, 610.0, 1000), Tick::of(0.01), 16);
        assert_eq!(axis.step, Some(Step { n: 5, exp: -1 }));
        assert_eq!(axis.decimals, 2);
        // 600 und 610 liegen auf der Kante, ihr Kasten passt nicht ganz.
        assert_eq!(axis.labels.len(), 19);
        assert_eq!(axis.labels[0].text, "600.50");
        assert_eq!(axis.labels[18].text, "609.50");
        assert_eq!(axis.labels[0].top, 950 - 7);
    }

    #[test]
    fn quarter_ticks_never_step_by_point_two() {
        // 20 px je Punkt: 1 sind 20 px, 2 sind 40 px; 0,2 wäre kein Vielfaches von 0,25.
        let axis = price_axis(&view(4000.0, 4010.0, 200), Tick::of(0.25), 16);
        assert_eq!(axis.step, Some(Step { n: 2, exp: 0 }));
        assert_eq!(texts(&axis), ["4002.00", "4004.00", "4006.00", "4008.00"]);
        let first: Vec<Step> = candidates(Tick::of(0.25).unwrap()).take(4).collect();
        assert_eq!(
            first,
            [
                Step { n: 5, exp: -1 },
                Step { n: 1, exp: 0 },
                Step { n: 2, exp: 0 },
                Step { n: 5, exp: 0 },
            ]
        );
    }

    #[test]
    fn vx_and_rty_ticks() {
        let vx: Vec<Step> = candidates(Tick::of(0.05).unwrap()).take(3).collect();
        assert_eq!(
            vx,
            [
                Step { n: 5, exp: -2 },
                Step { n: 1, exp: -1 },
                Step { n: 2, exp: -1 },
            ]
        );
        let rty: Vec<Step> = candidates(Tick::of(0.1).unwrap()).take(3).collect();
        assert_eq!(
            rty,
            [
                Step { n: 1, exp: -1 },
                Step { n: 2, exp: -1 },
                Step { n: 5, exp: -1 },
            ]
        );
    }

    #[test]
    fn ticks_with_a_factor_three_use_their_own_multiples() {
        // 100 px je Einheit: 0,3 Ticks sind 30 px, 0,6 sind 60 px.
        let axis = price_axis(&view(10.0, 11.0, 100), Tick::of(0.03), 16);
        assert_eq!(axis.step, Some(Step { n: 6, exp: -1 }));
        assert_eq!(texts(&axis), ["10.20", "10.80"]);
    }

    #[test]
    fn without_a_readable_tick_the_axis_is_empty() {
        let axis = price_axis(&view(10.0, 11.0, 100), None, 16);
        assert!(axis.labels.is_empty());
        assert_eq!(axis.decimals, MAX_DECIMALS);
    }

    #[test]
    fn a_short_plot_shows_nothing_rather_than_overlap() {
        let axis = price_axis(&view(10.0, 11.0, 20), Tick::of(0.01), 16);
        assert!(axis.labels.is_empty());
    }

    /// Prüft, was jede Achse erfüllen muss: Werte im Bereich und streng
    /// steigend, exakte Vielfache des Ticks, Kästen getrennt und in der Fläche.
    fn check_axis(axis: &PriceAxis, v: &Viewport, tick: Tick, h: i64) {
        let d = axis.decimals;
        let tick_units = (tick.units() as i128) * 10i128.pow(d - tick.decimals());
        for l in &axis.labels {
            assert!(v.price_lo <= l.value && l.value <= v.price_hi, "{}", l.text);
            assert!(l.top >= 0 && l.top + h <= i64::from(v.plot.height));
            assert_eq!(
                parse_units(&l.text, d).unwrap() % tick_units,
                0,
                "{}",
                l.text
            );
            assert_eq!(l.text.parse::<f64>().unwrap(), l.value);
            // Derselbe Text wie das Fadenkreuz in dieser Zeile (Codex S4 R3).
            assert_eq!(format_fixed(l.value, d), l.text);
        }
        for p in axis.labels.windows(2) {
            assert!(p[0].value < p[1].value, "{} / {}", p[0].text, p[1].text);
            assert!(p[0].top - p[1].top >= h, "{} / {}", p[0].text, p[1].text);
        }
    }

    #[test]
    fn huge_prices_never_share_a_row() {
        // Codex S4 R1: Bei 7,5 · 10¹³ ist der Abstand zweier f64 1/64; die
        // Cent-Texte „….01“ und „….02“ ergäben denselben Wert und dieselbe Zeile.
        let lo = 75_000_000_000_000.0;
        let tick = Tick::of(0.01).unwrap();
        let v = view(lo, lo + 0.125, 1000);
        let axis = price_axis(&v, Some(tick), 32);
        check_axis(&axis, &v, tick, 32);
        // Jenseits von 2⁵³ Cent bleibt ein gröberer Schritt statt nichts.
        let v = view(1e15, 1e15 + 64.0, 1000);
        let axis = price_axis(&v, Some(tick), 16);
        assert!(!axis.labels.is_empty());
        check_axis(&axis, &v, tick, 16);
    }

    #[test]
    fn an_empty_step_tries_the_next_one() {
        // Codex S4 R2: flache Kerze bei 10¹⁵ + 0,5. Die Vielfachen von 0,2
        // liegen nur auf den Randzeilen, 0,5 trifft den Preis in der Mitte.
        let price = 1_000_000_000_000_000.5;
        let bar = crate::bar::Bar {
            time: 0,
            open: price,
            high: price,
            low: price,
            close: price,
        };
        let mut v = view(0.0, 1.0, 600);
        v.fit_prices(&[bar], 0.01);
        let tick = Tick::of(0.01).unwrap();
        let axis = price_axis(&v, Some(tick), 16);
        assert_eq!(axis.step, Some(Step { n: 5, exp: -1 }));
        assert_eq!(texts(&axis), ["1000000000000000.50"]);
        check_axis(&axis, &v, tick, 16);
    }

    #[test]
    fn a_label_is_the_text_of_its_value() {
        // Codex S4 R3: Bei 10¹⁴ liegen f64 1/64 auseinander. „…000.04“ ergäbe
        // den f64, dessen Text „…000.05“ ist; das Fadenkreuz zeigte in
        // derselben Zeile einen Cent mehr.
        let price = 100_000_000_000_000.05;
        let bar = crate::bar::Bar {
            time: 0,
            open: price,
            high: price,
            low: price,
            close: price,
        };
        let mut v = view(0.0, 1.0, 600);
        v.fit_prices(&[bar], 0.01);
        let tick = Tick::of(0.01).unwrap();
        let axis = price_axis(&v, Some(tick), 16);
        assert!(!axis.labels.is_empty());
        for l in &axis.labels {
            assert_eq!(format_fixed(l.value, axis.decimals), l.text);
        }
        check_axis(&axis, &v, tick, 16);
    }

    #[test]
    fn a_zero_crossing_label_reads_zero() {
        let tick = Tick::of(0.01).unwrap();
        let v = view(-450.0, 450.0, 100);
        let axis = price_axis(&v, Some(tick), 16);
        check_axis(&axis, &v, tick, 16);
        assert!(
            axis.labels.iter().any(|l| l.text == "0.00"),
            "{:?}",
            texts(&axis)
        );
    }

    #[test]
    fn huge_prices_stay_exact_or_stay_empty() {
        // Nur 4 Ticks Spanne bei 10¹⁵: Vielfache jenseits von 2⁵³, und kein
        // gröberer Schritt hat eine Beschriftung im Bereich.
        let axis = price_axis(&view(1e15, 1e15 + 0.04, 1000), Tick::of(0.01), 16);
        assert!(axis.labels.is_empty());
        // Riesige Spanne: Schritte bis 10³⁰⁰ bleiben exakt.
        let axis = price_axis(&view(-1e300, 1e300, 1000), Tick::of(0.01), 16);
        assert!(!axis.labels.is_empty());
        for l in &axis.labels {
            assert!(l.value >= -1e300 && l.value <= 1e300);
        }
    }

    /// Ticks wie bei IB, dazu 0,03 für den Ersatzweg.
    const TICKS: [f64; 10] = [0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 5.0, 0.005, 0.03125, 0.03];

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(600))]

        /// Werte im Bereich, Vielfache von minTick, exakter Schritt ohne
        /// Lücke, kleinster passender Schritt, keine Überlappung; dichte,
        /// flache und schmale Charts bei 1,5 und 2.
        #[test]
        fn labels_are_ticks_in_range_without_overlap(
            tick_i in 0usize..TICKS.len(),
            lo in -2000.0f64..200_000.0,
            ticks_log in 0.6f64..7.0,
            height in 1u32..6000,
            scale in prop::sample::select(vec![1.5f64, 2.0]),
        ) {
            let tick_f = TICKS[tick_i];
            let tick = Tick::of(tick_f).unwrap();
            let hi = lo + tick_f * 10f64.powf(ticks_log);
            prop_assume!(hi > lo);
            let v = view(lo, hi, height);
            let h = (16.0 * scale) as u32;
            let axis = price_axis(&v, Some(tick), h);
            let d = axis.decimals;
            prop_assert_eq!(d, tick.decimals().max(axis.step.map_or(0, |s| s.decimals())));
            let tick_units = (tick.units() as i128) * 10i128.pow(d - tick.decimals());
            let mut prev: Option<(&PriceLabel, i128)> = None;
            for l in &axis.labels {
                prop_assert!(lo <= l.value && l.value <= hi, "{} außerhalb", l.text);
                prop_assert!(l.top >= 0 && l.top + i64::from(h) <= i64::from(height));
                let frac = l.text.split_once('.').map_or(0, |(_, f)| f.len());
                prop_assert_eq!(frac as u32, d, "{}", l.text);
                let units = parse_units(&l.text, d).unwrap();
                prop_assert_eq!(units % tick_units, 0, "{} kein Vielfaches", l.text);
                prop_assert_eq!(l.text.parse::<f64>().unwrap(), l.value);
                if let Some((p, pu)) = prev {
                    let step = axis.step.unwrap();
                    let step_units = parse_units(&scaled(step.n as i128, step.exp, d), d).unwrap();
                    prop_assert_eq!(units - pu, step_units, "Lücke zwischen {} und {}", p.text, l.text);
                    // Höherer Wert weiter oben, Kästen getrennt.
                    prop_assert!(p.top - l.top >= i64::from(h), "{} und {} überlappen", p.text, l.text);
                }
                prev = Some((l, units));
            }
            if let Some(step) = axis.step {
                let pitch = f64::from(PITCH_LINES * h);
                prop_assert!(step_px(step.value(), &v) >= pitch);
                // Der kleinste Kandidat mit genug Abstand ist gewählt, oder
                // jeder kleinere mit genug Abstand taugt nicht: Werte oder
                // Zeilen nicht getrennt, oder kein Wert mit Platz (Codex S4 R3).
                let first = choose_step(tick, &v, pitch).unwrap();
                let before = candidates(tick).take_while(|c| *c != first).last();
                if let Some(b) = before {
                    prop_assert!(step_px(b.value(), &v) < pitch);
                }
                for c in candidates(tick)
                    .skip_while(|c| *c != first)
                    .take_while(|c| *c != step)
                {
                    let d = axis_decimals(Some(tick), Some(c));
                    let labels = labels_for(&v, c, d, i64::from(h));
                    prop_assert!(labels.is_none_or(|l| l.is_empty()), "{c:?} vor {step:?}");
                }
                prop_assert!(axis.labels.len() as f64 <= f64::from(height) / pitch + 1.0);
            }
        }

        /// Große Preise bis jenseits von 2⁵³ Ticks: nie zwei Texte mit
        /// gleichem Wert oder überlappenden Kästen.
        #[test]
        fn huge_prices_stay_apart(
            tick_i in 0usize..TICKS.len(),
            lo_log in 10.0f64..18.0,
            ticks_log in 0.0f64..5.0,
            height in 40u32..3000,
            scale in prop::sample::select(vec![1.5f64, 2.0]),
        ) {
            let tick = Tick::of(TICKS[tick_i]).unwrap();
            let lo = 10f64.powf(lo_log);
            let hi = lo + TICKS[tick_i] * 10f64.powf(ticks_log);
            prop_assume!(hi > lo);
            let v = view(lo, hi, height);
            let h = (16.0 * scale) as u32;
            let axis = price_axis(&v, Some(tick), h);
            check_axis(&axis, &v, tick, i64::from(h));
        }
    }
}
