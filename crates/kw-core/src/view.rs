//! Ansicht (Plan S2.1): sichtbare Kerzen, Preisbereich, Plotfläche in
//! physischen Pixeln, Skalierungsfaktor; Umrechnung Index↔x und Preis↔y.
//!
//! Die Zeitachse zählt Kerzen: Kerze `i` belegt auf der x-Achse den Platz
//! `[i, i + 1)`. Nacht, Wochenende und Pausen erzeugen deshalb keine Lücken.
//!
//! **Waagrecht rechnet die Ansicht in ganzen Zahlen.** Positionen und der
//! Abstand je Kerze sind Vielfache von `1/SUBPIXEL` physischen Pixeln. Die
//! Mitte von Kerze `i` liegt bei `anchor_center + (i − anchor) · spacing`
//! (gerechnet in `i128`), ihre Spalte ist `x0 + ⌊Mitte / SUBPIXEL⌋`. Damit
//! ist jede Spalte exakt und streng monoton in `i`, und für `s ≥ 1` liegen
//! zwei Nachbarn mindestens `⌊s⌋` Spalten auseinander, jede Spalte hat also
//! höchstens eine Kerze. Der Ursprung der Plotfläche wird erst nach dem
//! Abrunden addiert.
//!
//! **Senkrecht** gilt `y(p) = (hi − p) · Höhe / (hi − lo)`, der Zähler wird
//! zuerst gebildet. Für ganzzahlige oder binär exakte Preise und
//! `|hi − p| · Höhe < 2⁵³` ist `y` damit exakt, eine Zeilengrenze wird also
//! genau getroffen. Andere Preise (etwa Vielfache von 0,01) liegen schon als
//! Eingabe nur auf etwa 10⁻¹⁶ relativ genau; ihre Zeile kann an einer
//! Grenze um eine Zeile von der reellen Rechnung abweichen, aber nie
//! zwischen zwei Aufrufen schwanken. Auch hier wird der Ursprung erst nach
//! dem Abrunden addiert.

use std::ops::Range;

use crate::bar::Bar;

/// Teilpixel je physischem Pixel für die waagrechte Rechnung.
pub const SUBPIXEL: i64 = 1 << 16;

/// Standardabstand der Startansicht in logischen Pixeln je Kerze.
pub const START_SPACING_LOGICAL: f64 = 8.0;

/// Rand über und unter den sichtbaren Kerzen, als Anteil der Preisspanne.
pub const PRICE_PADDING: f64 = 0.05;

/// Plotfläche in physischen Pixeln. `x0`, `y0` ist die linke obere Ecke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlotRect {
    pub x0: i32,
    pub y0: i32,
    pub width: u32,
    pub height: u32,
}

impl PlotRect {
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Sichtbarer Ausschnitt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Index der Ankerkerze (darf außerhalb der Reihe liegen).
    pub anchor: i64,
    /// Mitte der Ankerkerze in `1/SUBPIXEL` px ab dem linken Rand der Plotfläche.
    pub anchor_center: i64,
    /// Physische Pixel je Kerze (`s` im Plan) in `1/SUBPIXEL` px, mindestens 1.
    pub spacing: i64,
    /// Preis am unteren Rand.
    pub price_lo: f64,
    /// Preis am oberen Rand, größer als `price_lo`.
    pub price_hi: f64,
    pub plot: PlotRect,
    /// Skalierungsfaktor des Fensters (1, 1,5, 2 …).
    pub scale: f64,
}

/// Größte ungerade Körperbreite `w ≤ 0,8 · s` für `s ≥ 4`, sonst 1; `spacing`
/// in `1/SUBPIXEL` px. Exakt: `w ≤ 0,8 · s` ⇔ `5 · w · SUBPIXEL ≤ 4 · spacing`.
pub fn body_width(spacing: i64) -> u32 {
    if spacing < 4 * SUBPIXEL {
        return 1;
    }
    // Größte ganze Zahl m mit 5 · m · SUBPIXEL ≤ 4 · spacing, dann ungerade abrunden.
    let max = (i128::from(spacing) * 4 / (5 * i128::from(SUBPIXEL))).min(i128::from(u32::MAX));
    let max = max as u32;
    if max % 2 == 1 { max } else { max - 1 }
}

/// Abstand in `1/SUBPIXEL` px aus physischen Pixeln je Kerze, gerundet, mindestens 1.
pub fn spacing_from_px(px: f64) -> i64 {
    let sub = (px * SUBPIXEL as f64).round();
    if sub.is_finite() && sub >= 1.0 {
        sub.min(i64::MAX as f64) as i64
    } else {
        1
    }
}

/// Erster Index in `0..len`, für den `pred` gilt; `pred` muss monoton von
/// `false` nach `true` wechseln.
fn first_true(len: usize, pred: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0usize, len);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if pred(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if (a % b != 0) && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

/// `f64` nach `i64` mit Abrunden; außerhalb des Bereichs gesättigt.
fn floor_i64(v: f64) -> i64 {
    // `as` sättigt und macht NaN zu 0; NaN entsteht nur bei ungültiger Ansicht.
    v.floor() as i64
}

impl Viewport {
    /// Physische Pixel je Kerze als Kommazahl.
    pub fn spacing_px(&self) -> f64 {
        self.spacing as f64 / SUBPIXEL as f64
    }

    /// Körperbreite bei diesem Abstand.
    pub fn body_width(&self) -> u32 {
        body_width(self.spacing)
    }

    /// Mitte von Kerze `index` in `1/SUBPIXEL` px ab dem linken Rand.
    fn center_sub(&self, index: usize) -> i128 {
        let d = index as i128 - i128::from(self.anchor);
        i128::from(self.anchor_center) + d * i128::from(self.spacing)
    }

    /// Spalte der Mitte von Kerze `index`, relativ zum linken Rand der Fläche.
    pub fn local_column(&self, index: usize) -> i128 {
        floor_div(self.center_sub(index), i128::from(SUBPIXEL))
    }

    /// Spalte der Mitte von Kerze `index` (absolut, gesättigt).
    pub fn column_of(&self, index: usize) -> i64 {
        let c = self.local_column(index) + i128::from(self.plot.x0);
        c.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    /// Kerzen, die etwas in die Plotfläche zeichnen: Spalte der Mitte ± halbe
    /// Körperbreite schneidet `[0, Breite)`. Gesucht wird mit derselben
    /// Spaltenrechnung, mit der gezeichnet wird.
    pub fn drawn_range(&self, len: usize) -> Range<usize> {
        if len == 0 || self.plot.is_empty() {
            return 0..0;
        }
        let half = i128::from((self.body_width() - 1) / 2);
        let width = i128::from(self.plot.width);
        let lo = first_true(len, |i| self.local_column(i) + half >= 0);
        let hi = first_true(len, |i| self.local_column(i) - half >= width);
        lo..hi.max(lo)
    }

    /// Linke Kante des Platzes von Kerze `index` (gebrochen) in physischen Pixeln.
    /// Für Anzeige und Eingabe; die Geometrie nutzt [`Self::column_of`].
    pub fn index_to_x(&self, index: f64) -> f64 {
        let offset =
            self.anchor_center as f64 + (index - 0.5 - self.anchor as f64) * self.spacing as f64;
        f64::from(self.plot.x0) + offset / SUBPIXEL as f64
    }

    /// Kerzen-Index (gebrochen) an der physischen x-Position.
    pub fn x_to_index(&self, x: f64) -> f64 {
        let sub = (x - f64::from(self.plot.x0)) * SUBPIXEL as f64;
        self.anchor as f64 + 0.5 + (sub - self.anchor_center as f64) / self.spacing as f64
    }

    /// y eines Preises relativ zum oberen Rand der Fläche (gebrochen, wächst nach unten).
    pub fn local_y(&self, price: f64) -> f64 {
        let h = f64::from(self.plot.height);
        let span = self.price_hi - self.price_lo;
        let num = (self.price_hi - price) * h;
        if num.is_finite() && span.is_finite() {
            num / span
        } else {
            // Nur bei Beträgen nahe f64::MAX: halbieren gegen den Überlauf.
            (self.price_hi / 2.0 - price / 2.0) / (self.price_hi / 2.0 - self.price_lo / 2.0) * h
        }
    }

    /// Physische y-Position eines Preises (gebrochen).
    pub fn price_to_y(&self, price: f64) -> f64 {
        f64::from(self.plot.y0) + self.local_y(price)
    }

    /// Preis an der physischen y-Position.
    pub fn y_to_price(&self, y: f64) -> f64 {
        let span = self.price_hi - self.price_lo;
        self.price_hi - (y - f64::from(self.plot.y0)) * span / f64::from(self.plot.height)
    }

    /// Zeile eines Preises relativ zum oberen Rand, nicht begrenzt.
    pub fn local_row(&self, price: f64) -> i64 {
        floor_i64(self.local_y(price))
    }

    /// Startansicht: die letzte Kerze steht ganz rechts (ihre Mitte eine
    /// halbe Kerzenbreite vor dem rechten Rand), bei
    /// [`START_SPACING_LOGICAL`] logischen Pixeln je Kerze. Eine einzelne
    /// Kerze steht mittig. Der Preisbereich passt sich an.
    pub fn start(bars: &[Bar], plot: PlotRect, scale: f64, min_tick: f64) -> Viewport {
        let spacing = spacing_from_px(START_SPACING_LOGICAL * scale).max(SUBPIXEL);
        let width = i64::from(plot.width) * SUBPIXEL;
        let (anchor, anchor_center) = match bars.len() {
            0 | 1 => (0, width / 2),
            n => (n as i64 - 1, width - spacing / 2),
        };
        let mut v = Viewport {
            anchor,
            anchor_center,
            spacing,
            price_lo: 0.0,
            price_hi: 1.0,
            plot,
            scale,
        };
        v.fit_prices(bars, min_tick);
        v
    }

    /// Passt den Preisbereich an die gezeichneten Kerzen an: kleinstes Low
    /// bis größtes High plus Rand, Spanne mindestens `4 · min_tick` und
    /// immer echt positiv.
    pub fn fit_prices(&mut self, bars: &[Bar], min_tick: f64) {
        let visible = &bars[self.drawn_range(bars.len())];
        let (lo, hi) = if visible.is_empty() {
            (0.0, 1.0)
        } else {
            visible
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
                    (lo.min(b.low), hi.max(b.high))
                })
        };
        // Rand aus der halben Spanne, damit hi − lo nicht überläuft.
        let pad = (hi / 2.0 - lo / 2.0) * (2.0 * PRICE_PADDING);
        let lo = (lo - pad).max(f64::MIN);
        let hi = (hi + pad).min(f64::MAX);
        let min_span = if min_tick.is_finite() && min_tick > 0.0 {
            4.0 * min_tick
        } else {
            0.0
        };
        (self.price_lo, self.price_hi) = ensure_span(lo, hi, min_span);
    }

    /// Ansicht mit dem linken Rand bei Kerzen-Index `first` (gebrochen) und
    /// `spacing_px` physischen Pixeln je Kerze. Für Tests und Werkzeuge mit
    /// exakt darstellbaren Werten; gerundet wird auf `1/SUBPIXEL` px.
    pub fn with_left_edge(
        first: f64,
        spacing_px: f64,
        price_lo: f64,
        price_hi: f64,
        plot: PlotRect,
        scale: f64,
    ) -> Viewport {
        Viewport {
            anchor: 0,
            anchor_center: ((0.5 - first) * spacing_px * SUBPIXEL as f64).round() as i64,
            spacing: spacing_from_px(spacing_px),
            price_lo,
            price_hi,
            plot,
            scale,
        }
    }
}

/// Weitet `lo..hi` um die Mitte auf mindestens `min_span` und auf eine echt
/// positive, darstellbare Spanne.
fn ensure_span(lo: f64, hi: f64, min_span: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (lo, hi);
    if (hi - lo).is_nan() || hi - lo < min_span {
        let mid = lo / 2.0 + hi / 2.0;
        lo = (mid - min_span / 2.0).max(f64::MIN);
        hi = (mid + min_span / 2.0).min(f64::MAX);
    }
    // Bei großen Preisen verschluckt die Rundung eine kleine Spanne: nach
    // außen weiterrücken, bis sie stimmt. Jeder Schritt verdoppelt
    // mindestens den Abstand, nach wenigen Schritten ist Schluss.
    for _ in 0..64 {
        if hi > lo && hi - lo >= min_span {
            break;
        }
        lo = lo.next_down().max(f64::MIN);
        hi = hi.next_up().min(f64::MAX);
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn plot(w: u32, h: u32) -> PlotRect {
        PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        }
    }

    fn bar(time: i64, low: f64, high: f64) -> Bar {
        Bar {
            time,
            open: low,
            high,
            low,
            close: high,
        }
    }

    fn view(first: f64, s: f64, w: u32) -> Viewport {
        Viewport::with_left_edge(first, s, 0.0, 1.0, plot(w, 10), 1.0)
    }

    #[test]
    fn index_and_price_round_trip() {
        let v = Viewport::with_left_edge(
            10.0,
            4.0,
            100.0,
            200.0,
            PlotRect {
                x0: 5,
                y0: 7,
                width: 400,
                height: 100,
            },
            2.0,
        );
        assert_eq!(v.index_to_x(10.0), 5.0);
        assert_eq!(v.index_to_x(12.5), 15.0);
        assert_eq!(v.x_to_index(15.0), 12.5);
        assert_eq!(v.price_to_y(200.0), 7.0);
        assert_eq!(v.price_to_y(100.0), 107.0);
        assert_eq!(v.price_to_y(150.0), 57.0);
        assert_eq!(v.y_to_price(57.0), 150.0);
        // Mitte von Kerze 10 bei x = 5 + 2 = 7
        assert_eq!(v.column_of(10), 7);
    }

    #[test]
    fn body_width_is_exact_at_the_thresholds() {
        // w = 5 erst ab 0,8 · s ≥ 5, also s ≥ 6,25 = 409 600 Teilpixel.
        assert_eq!(body_width(409_599), 3);
        assert_eq!(body_width(409_600), 5);
        assert_eq!(body_width(409_601), 5);
        // s ≥ 4 genau ab 262 144 Teilpixel.
        assert_eq!(body_width(262_143), 1);
        assert_eq!(body_width(262_144), 3);
        // riesiger Abstand: keine Panik, ungerade
        assert_eq!(body_width(i64::MAX) % 2, 1);
    }

    #[test]
    fn row_of_an_exact_boundary_is_exact() {
        // Codex S2-R1 Nr. 2: lo 15, hi 125, Höhe 700, Preis 48:
        // (125 − 48) · 700 / 110 = 53 900 / 110 = 490 genau.
        let v = Viewport {
            anchor: 0,
            anchor_center: 0,
            spacing: 8 * SUBPIXEL,
            price_lo: 15.0,
            price_hi: 125.0,
            plot: plot(100, 700),
            scale: 1.0,
        };
        assert_eq!(v.local_row(48.0), 490);
        assert_eq!(v.local_row(125.0), 0);
        assert_eq!(v.local_row(15.0), 700);
    }

    #[test]
    fn drawn_range_by_body_overlap() {
        // s = 10 (Körper 7, halbe Breite 3), first = 2,3: Mitte von Kerze i bei (i + 0,5 − 2,3) · 10.
        // Kerze 1: Mitte −8, Körper −11..−5 → nicht in der Fläche.
        // Kerze 2: Mitte 2 → drin. Kerze 11: Mitte 92, Körper 89..95 → drin.
        // Kerze 12: Mitte 102, Körper 99..105 → Spalte 99 ist drin.
        // Kerze 13: Mitte 112, Körper 109.. → nicht drin.
        let v = view(2.3, 10.0, 100);
        assert_eq!(v.drawn_range(100), 2..13);
        assert_eq!(v.drawn_range(5), 2..5);
        assert_eq!(v.drawn_range(0), 0..0);
    }

    #[test]
    fn one_pixel_plot_keeps_its_only_centre() {
        // Codex S2-R1 Nr. 4: zwei Kerzen, s = 1, Breite 1, Kerze 1 mit Mitte in Spalte 0.
        let v = Viewport {
            anchor: 1,
            anchor_center: SUBPIXEL - 1,
            spacing: SUBPIXEL,
            price_lo: 0.0,
            price_hi: 1.0,
            plot: plot(1, 10),
            scale: 1.0,
        };
        assert_eq!(v.local_column(1), 0);
        assert_eq!(v.local_column(0), -1);
        assert_eq!(v.drawn_range(2), 1..2);
    }

    #[test]
    fn start_view_shows_last_bars() {
        let bars: Vec<Bar> = (0..1000).map(|i| bar(i, 10.0, 11.0)).collect();
        // Skalierung 2: 16 physische Pixel je Kerze, 800 px. Letzte Mitte bei 800 − 8 = 792,
        // Kerze 950 bei 792 − 49 · 16 = 8 (Körper 3..13), Kerze 949 bei −8 (Körper −13..−3).
        let v = Viewport::start(&bars, plot(800, 400), 2.0, 0.01);
        assert_eq!(v.spacing, 16 * SUBPIXEL);
        assert_eq!(v.column_of(999), 792);
        assert_eq!(v.drawn_range(bars.len()), 950..1000);
        // Skalierung 1,5: 12 px je Kerze, 600 px → Kerze 950 bei 594 − 49 · 12 = 6.
        let v = Viewport::start(&bars, plot(600, 400), 1.5, 0.01);
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(v.drawn_range(bars.len()), 950..1000);
    }

    #[test]
    fn start_view_at_150_percent_puts_the_last_centre_half_a_bar_from_the_edge() {
        // Codex S2-R1 Nr. 3: 1000 Kerzen, 1079 px, s = 12: letzte Mitte 1079 − 6 = 1073.
        let bars: Vec<Bar> = (0..1000).map(|i| bar(i, 10.0, 11.0)).collect();
        let v = Viewport::start(&bars, plot(1079, 400), 1.5, 0.01);
        assert_eq!(v.column_of(999), 1073);
        assert_eq!(v.column_of(998), 1061);
    }

    #[test]
    fn narrow_plot_still_shows_the_clipped_last_body() {
        // Codex S2-R1 Nr. 6: zwei Kerzen, s = 8, Breite 3: letzte Mitte bei 3 − 4 = −1,
        // Körper (5 px) −3..1 schneidet die Spalten 0 und 1.
        let bars = [bar(0, 10.0, 11.0), bar(1, 10.0, 11.0)];
        let v = Viewport::start(&bars, plot(3, 10), 1.0, 0.01);
        assert_eq!(v.column_of(1), -1);
        assert_eq!(v.drawn_range(2), 1..2);
    }

    #[test]
    fn single_bar_is_centred() {
        let v = Viewport::start(&[bar(0, 10.0, 11.0)], plot(800, 400), 1.0, 0.01);
        assert_eq!(v.index_to_x(0.5), 400.0);
        assert_eq!(v.column_of(0), 400);
        assert_eq!(v.drawn_range(1), 0..1);
    }

    #[test]
    fn price_fit_with_padding_and_min_span() {
        let bars = [bar(0, 100.0, 110.0), bar(1, 95.0, 105.0)];
        let v = Viewport::start(&bars, plot(800, 400), 1.0, 0.01);
        assert!((v.price_lo - 94.25).abs() < 1e-9, "{}", v.price_lo);
        assert!((v.price_hi - 110.75).abs() < 1e-9, "{}", v.price_hi);
        let flat = [Bar {
            time: 0,
            open: 20.0,
            high: 20.0,
            low: 20.0,
            close: 20.0,
        }];
        let v = Viewport::start(&flat, plot(800, 400), 1.0, 0.05);
        assert!(
            (v.price_lo - 19.9).abs() < 1e-9 && (v.price_hi - 20.1).abs() < 1e-9,
            "{v:?}"
        );
    }

    #[test]
    fn flat_price_far_from_zero_keeps_a_positive_span() {
        // Codex S2-R1 Nr. 10: 1e16 mit minTick 0,01, und minTick 0.
        let flat = |p: f64| Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
        };
        for (p, tick) in [(1e16, 0.01), (100.0, 0.0), (1e300, 0.01), (5.0, f64::NAN)] {
            let v = Viewport::start(&[flat(p)], plot(800, 400), 1.0, tick);
            assert!(v.price_hi > v.price_lo, "{p} {tick}: {v:?}");
            let y = v.local_y(p);
            assert!(
                y.is_finite() && (0.0..=400.0).contains(&y),
                "{p} {tick}: y {y}"
            );
        }
    }

    #[test]
    fn empty_series_has_a_valid_range() {
        let v = Viewport::start(&[], plot(800, 400), 1.0, 0.01);
        assert!(v.price_hi > v.price_lo);
        assert_eq!(v.drawn_range(0), 0..0);
    }

    proptest! {
        #[test]
        fn neighbours_are_at_least_floor_s_columns_apart(
            anchor in -1_000_000i64..1_000_000,
            anchor_center in -(1i64 << 40)..(1i64 << 40),
            spacing in SUBPIXEL..(64 * SUBPIXEL),
            x0 in -50i32..50,
            i in 0usize..2_000_000,
        ) {
            let v = Viewport { anchor, anchor_center, spacing, price_lo: 0.0, price_hi: 1.0,
                plot: PlotRect { x0, y0: 0, width: 100, height: 10 }, scale: 1.0 };
            let gap = v.column_of(i + 1) - v.column_of(i);
            let s = spacing / SUBPIXEL;
            prop_assert!(gap >= s && gap <= s + 1, "gap {gap} bei s {s}");
        }

        #[test]
        fn drawn_range_equals_brute_force(
            anchor in -50i64..50,
            anchor_center in -(200 * SUBPIXEL)..(200 * SUBPIXEL),
            spacing in 1i64..(20 * SUBPIXEL),
            width in 1u32..120,
            len in 0usize..80,
        ) {
            let v = Viewport { anchor, anchor_center, spacing, price_lo: 0.0, price_hi: 1.0,
                plot: plot(width, 10), scale: 1.0 };
            let half = i128::from((v.body_width() - 1) / 2);
            let want: Vec<usize> = (0..len)
                .filter(|&i| {
                    let c = v.local_column(i);
                    c + half >= 0 && c - half < i128::from(width)
                })
                .collect();
            let got: Vec<usize> = v.drawn_range(len).collect();
            prop_assert_eq!(got, want);
        }
    }
}
