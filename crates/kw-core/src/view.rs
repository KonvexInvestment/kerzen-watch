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
//! zuerst gebildet. Die Zeile `⌊y⌋` ist exakt über den reellen Zahlen, die
//! die `f64`-Werte darstellen: Liegt die Kommarechnung nahe an einer ganzen
//! Zahl, prüft eine Ganzzahlrechnung nach (Modul `exact`). Preise wie 0,01
//! sind schon als Eingabe nur binär genähert; gerechnet wird mit genau
//! diesem Wert, also immer gleich. Auch hier wird der Ursprung erst nach
//! dem Abrunden addiert.

use std::cmp::Ordering;
use std::ops::Range;

use crate::bar::Bar;
use crate::exact;

/// Teilpixel je physischem Pixel für die waagrechte Rechnung.
pub const SUBPIXEL: i64 = 1 << 16;

/// Standardabstand der Startansicht in logischen Pixeln je Kerze.
pub const START_SPACING_LOGICAL: f64 = 8.0;

/// Freier Abstand rechts zwischen letzter Kerze und Preisachse in logischen
/// Pixeln (Startansicht; beim Folgen neuer Kerzen bleibt dieser Abstand
/// erhalten).
pub const RIGHT_MARGIN_LOGICAL: f64 = 40.0;

/// Bereich der Skalierung, mit dem gerechnet wird; außerhalb wird begrenzt,
/// nicht endlich oder nicht positiv gilt als 1.
pub const SCALE_RANGE: (f64, f64) = (0.125, 32.0);

/// Rand über und unter den sichtbaren Kerzen, als Anteil der Preisspanne.
pub const PRICE_PADDING: f64 = 0.05;

/// Skalierung, mit der gerechnet wird, siehe [`SCALE_RANGE`].
pub fn normalize_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(SCALE_RANGE.0, SCALE_RANGE.1)
    } else {
        1.0
    }
}

/// Freier rechter Rand in Teilpixeln (`1/SUBPIXEL` px):
/// [`RIGHT_MARGIN_LOGICAL`] logische Pixel, begrenzt auf höchstens ein
/// Viertel der Fläche und so, dass die letzte Kerze nicht links der
/// Flächenmitte liegt.
pub fn right_margin(width_sub: i128, spacing: i128, scale: f64) -> i128 {
    let scale = normalize_scale(scale);
    let wanted = i128::from(spacing_from_px(RIGHT_MARGIN_LOGICAL * scale));
    let max_for_mid = (width_sub - width_sub / 2 - spacing / 2).max(0);
    let max_quarter = width_sub / 4;
    wanted.min(max_for_mid).min(max_quarter)
}

/// Mitte der letzten Kerze in der Startlage (in Teilpixeln ab dem linken
/// Rand der Fläche): eine einzelne Kerze und eine Fläche schmaler als ein
/// Platz mittig, sonst um [`right_margin`] plus einen halben Platz vor dem
/// rechten Rand.
pub fn start_last_center(width_sub: i128, spacing: i128, scale: f64, len: usize) -> i128 {
    if len <= 1 || width_sub < spacing {
        width_sub / 2
    } else {
        width_sub - right_margin(width_sub, spacing, scale) - spacing / 2
    }
}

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

    /// Nicht leer, und die letzte Spalte und Zeile liegen im Bereich von
    /// `i32` (Koordinaten der Rechtecke). Nur dann wird gezeichnet.
    pub fn is_drawable(&self) -> bool {
        let last = |origin: i32, len: u32| i64::from(origin) + i64::from(len) - 1;
        !self.is_empty()
            && last(self.x0, self.width) <= i64::from(i32::MAX)
            && last(self.y0, self.height) <= i64::from(i32::MAX)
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
    /// Logarithmische Preisskala (`false` = linear).
    pub log_scale: bool,
}

/// Größte ungerade Körperbreite `w ≤ 0,8 · s` für `s ≥ 4`, sonst 1; `spacing`
/// in `1/SUBPIXEL` px. Exakt: `w ≤ 0,8 · s` ⇔ `5 · w · SUBPIXEL ≤ 4 · spacing`.
/// Die logische Breite kann größer als die Fläche sein; beschnitten wird erst
/// beim Zeichnen.
pub fn body_width(spacing: i64) -> u64 {
    if spacing < 4 * SUBPIXEL {
        return 1;
    }
    // Größte ganze Zahl m mit 5 · m · SUBPIXEL ≤ 4 · spacing, dann ungerade abrunden.
    // spacing < 2⁶³, also m < 2⁶¹/5: passt in u64.
    let max = (i128::from(spacing) * 4 / (5 * i128::from(SUBPIXEL))) as u64;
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

/// Exaktes `ln(a / b)` ohne Auslöschung nahe `a ≈ b`; `a, b > 0` und endlich.
pub(crate) fn ln_ratio(a: f64, b: f64) -> f64 {
    if a == b {
        return 0.0;
    }
    let r = a / b;
    if r.is_finite() && (0.5..=2.0).contains(&r) {
        let diff = a - b;
        if diff.is_finite() {
            return (diff / b).ln_1p();
        }
    }
    a.ln() - b.ln()
}

impl Viewport {
    /// `true`, wenn die logarithmische Preisskala aktiv und der Preisbereich
    /// dafür gültig ist (`0 < price_lo < price_hi`, beide endlich).
    pub fn is_log(&self) -> bool {
        self.log_scale
            && self.price_lo.is_finite()
            && self.price_hi.is_finite()
            && self.price_lo > 0.0
            && self.price_hi > self.price_lo
    }

    /// Physische Pixel je Kerze als Kommazahl.
    pub fn spacing_px(&self) -> f64 {
        self.spacing as f64 / SUBPIXEL as f64
    }

    /// Körperbreite bei diesem Abstand.
    pub fn body_width(&self) -> u64 {
        body_width(self.spacing)
    }

    /// Halbe Körperbreite in ganzen Pixeln (Körper `c − half ..= c + half`).
    pub fn body_half(&self) -> i128 {
        i128::from((self.body_width() - 1) / 2)
    }

    /// Spalte der Mitte von Kerze `index`, relativ zum linken Rand der Fläche:
    /// `⌊(anchor_center + d · spacing) / SUBPIXEL⌋` mit `d = index − anchor`.
    /// Gerechnet wird zerlegt, `anchor_center = a₁ · SUBPIXEL + a₀` und
    /// `spacing = q · SUBPIXEL + r`, damit auch `d ≈ 2⁶⁵` und
    /// `spacing ≈ 2⁶³` in `i128` nicht überlaufen:
    /// Spalte = `a₁ + d · q + ⌊(a₀ + d · r) / SUBPIXEL⌋`.
    pub fn local_column(&self, index: usize) -> i128 {
        let sub = i128::from(SUBPIXEL);
        let d = index as i128 - i128::from(self.anchor);
        let (a1, a0) = (
            floor_div(i128::from(self.anchor_center), sub),
            i128::from(self.anchor_center).rem_euclid(sub),
        );
        let (q, r) = (
            i128::from(self.spacing) / sub,
            i128::from(self.spacing) % sub,
        );
        a1 + d * q + floor_div(a0 + d * r, sub)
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
        if len == 0 || !self.plot.is_drawable() {
            return 0..0;
        }
        let half = self.body_half();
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
        if self.is_log() {
            if !(price.is_finite() && price > 0.0) {
                return f64::INFINITY;
            }
            if price == self.price_hi {
                return 0.0;
            }
            if price == self.price_lo {
                return h;
            }
            let span = ln_ratio(self.price_hi, self.price_lo);
            if !(span.is_finite() && span > 0.0) {
                return f64::INFINITY;
            }
            return ln_ratio(self.price_hi, price) * h / span;
        }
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

    /// Preis an der physischen y-Position: Anteil `t` der Höhe zuerst, dann
    /// vom näheren Rand aus; `t = 0` und `t = 1` ergeben genau die Ränder,
    /// bei überlaufender Spanne eine gewichtete Summe. Innerhalb der Fläche
    /// (`0 ≤ t ≤ 1`) ist das Ergebnis endlich und liegt in `lo..=hi`.
    pub fn y_to_price(&self, y: f64) -> f64 {
        let (lo, hi) = (self.price_lo, self.price_hi);
        let t = (y - f64::from(self.plot.y0)) / f64::from(self.plot.height);
        if self.is_log() {
            if t == 0.0 {
                return hi;
            }
            if t == 1.0 {
                return lo;
            }
            let span = ln_ratio(hi, lo);
            let p = if t <= 0.5 {
                let f = (-t * span).exp();
                let prod = hi * f;
                if prod.is_finite() && prod > 0.0 {
                    prod
                } else {
                    (hi.ln() - t * span).exp()
                }
            } else {
                let f = ((1.0 - t) * span).exp();
                let prod = lo * f;
                if prod.is_finite() && prod > 0.0 {
                    prod
                } else {
                    (lo.ln() + (1.0 - t) * span).exp()
                }
            };
            let clamped = p.clamp(f64::from_bits(1), f64::MAX);
            return if (0.0..=1.0).contains(&t) {
                clamped.clamp(lo, hi)
            } else {
                clamped
            };
        }
        let span = hi - lo;
        if t == 0.0 {
            hi
        } else if t == 1.0 {
            lo
        } else if !span.is_finite() {
            hi * (1.0 - t) + lo * t
        } else if t <= 0.5 {
            hi - t * span
        } else {
            lo + (1.0 - t) * span
        }
    }

    /// Zeile eines Preises relativ zum oberen Rand, nicht begrenzt:
    /// `⌊(hi − p) · Höhe / (hi − lo)⌋` (linear) bzw. logarithmisch bei
    /// [`Self::is_log`]. Exakt in linearer Skala, solange die Zeile
    /// betragsmäßig unter 2⁵⁰ liegt; weiter draußen stimmt die Seite.
    pub fn local_row(&self, price: f64) -> i64 {
        if self.is_log() {
            let h = i64::from(self.plot.height);
            if !(price.is_finite() && price > 0.0) {
                return h + 1;
            }
            if price == self.price_hi {
                return 0;
            }
            if price == self.price_lo {
                return h;
            }
            let y = self.local_y(price);
            if !y.is_finite() {
                return if price > self.price_hi { -1 } else { h + 1 };
            }
            let row = y.floor().clamp(-1e15, 1e15) as i64;
            if price > self.price_lo && price < self.price_hi && h > 0 {
                return row.clamp(0, h - 1);
            }
            if price > self.price_hi {
                return row.min(-1);
            }
            return row.max(h);
        }
        exact::floor_row(
            self.price_hi,
            self.price_lo,
            price,
            self.plot.height,
            self.local_y(price),
        )
    }

    /// Startansicht: die letzte Kerze steht mit [`RIGHT_MARGIN_LOGICAL`]
    /// logischen Pixeln freiem Abstand links vor der Preisachse (ihre Mitte
    /// eine halbe Kerzenbreite davor), bei [`START_SPACING_LOGICAL`] logischen
    /// Pixeln je Kerze. Eine einzelne Kerze oder eine zu schmale Fläche steht
    /// mittig. Der Preisbereich passt sich an.
    pub fn start(bars: &[Bar], plot: PlotRect, scale: f64, min_tick: f64) -> Viewport {
        let scale = normalize_scale(scale);
        let spacing = spacing_from_px(START_SPACING_LOGICAL * scale).max(SUBPIXEL);
        let width = i128::from(plot.width) * i128::from(SUBPIXEL);
        let (anchor, anchor_center) = match bars.len() {
            0 | 1 => (0, (width / 2) as i64),
            n => (
                n as i64 - 1,
                start_last_center(width, i128::from(spacing), scale, n) as i64,
            ),
        };
        let mut v = Viewport {
            anchor,
            anchor_center,
            spacing,
            price_lo: 0.0,
            price_hi: 1.0,
            plot,
            scale,
            log_scale: false,
        };
        v.fit_prices(bars, min_tick);
        v
    }

    /// Passt den Preisbereich an die gezeichneten Kerzen an: kleinstes Low
    /// bis größtes High plus Rand, Spanne mindestens `4 · min_tick` und
    /// immer echt positiv.
    ///
    /// Danach gilt für die gezeichneten Kerzen (geprüft, also endlich und
    /// positiv): `price_lo` liegt echt unter dem kleinsten Low und
    /// `price_hi` nicht unter dem größten High. Damit liegt jeder ihrer
    /// Preise in einer Zeile `0..Höhe`; ein Low genau auf `price_lo` läge
    /// eine Zeile unter der Fläche.
    pub fn fit_prices(&mut self, bars: &[Bar], min_tick: f64) {
        let visible = &bars[self.drawn_range(bars.len())];
        let data = (!visible.is_empty()).then(|| {
            visible
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
                    (lo.min(b.low), hi.max(b.high))
                })
        });
        let tick = if min_tick.is_finite() && min_tick > 0.0 {
            min_tick
        } else {
            0.0
        };
        if self.log_scale {
            let (raw_lo, raw_hi) = match data {
                Some((data_lo, data_hi)) if data_lo > 0.0 && data_hi.is_finite() => {
                    let span = ln_ratio(data_hi, data_lo);
                    let pad = span * PRICE_PADDING;
                    let lo = (data_lo.ln() - pad).exp().max(f64::from_bits(1));
                    let hi = (data_hi.ln() + pad).exp().min(f64::MAX);
                    (lo, hi)
                }
                _ => (1.0, 10.0),
            };
            let (mut lo, mut hi) = ensure_log_span(raw_lo, raw_hi, tick);
            if let Some((data_lo, data_hi)) = data
                && data_lo > 0.0
            {
                let below = data_lo.next_down();
                if below > 0.0 {
                    lo = lo.min(below);
                }
                hi = hi.max(data_hi);
            }
            (self.price_lo, self.price_hi) = (lo, hi);
            return;
        }
        let (lo, hi) = data.unwrap_or((0.0, 1.0));
        // Rand aus der halben Spanne, damit hi − lo nicht überläuft.
        let pad = (hi / 2.0 - lo / 2.0) * (2.0 * PRICE_PADDING);
        let lo = (lo - pad).max(f64::MIN);
        let hi = (hi + pad).min(f64::MAX);
        let (mut lo, mut hi) = ensure_span(lo, hi, tick);
        // Ein Rand, den die Rundung verschluckt hat, wird nach außen
        // nachgeholt; das vergrößert die Spanne nur.
        if let Some((data_lo, data_hi)) = data {
            lo = lo.min(data_lo.next_down());
            hi = hi.max(data_hi);
        }
        (self.price_lo, self.price_hi) = (lo, hi);
    }

    /// Ansicht mit dem linken Rand bei Kerzen-Index `first` (gebrochen) und
    /// `spacing_px` physischen Pixeln je Kerze. Der Abstand wird einmal auf
    /// `1/SUBPIXEL` px gerundet; der Anker ist die Kerze `⌊first⌋`, ihre
    /// Mitte liegt bei `⌊(0,5 − Bruchteil) · spacing⌋` Teilpixeln, gerechnet
    /// mit dem gerundeten Abstand. Ein halbes Teilpixel wird also immer
    /// abgerundet, und der Fehler wächst nicht mit dem Index.
    pub fn with_left_edge(
        first: f64,
        spacing_px: f64,
        price_lo: f64,
        price_hi: f64,
        plot: PlotRect,
        scale: f64,
    ) -> Viewport {
        let spacing = spacing_from_px(spacing_px);
        let first = if first.is_finite() { first } else { 0.0 };
        let anchor = first.floor();
        // Der Bruchteil einer endlichen Zahl ist exakt darstellbar.
        let frac = first - anchor;
        // ⌊(0,5 − frac) · spacing⌋ = ⌊(spacing − W) / 2⌋ mit W = 2 · frac ·
        // spacing, exakt: N = spacing − ⌊W⌋; ist W nicht ganz und N gerade,
        // liegt das Ergebnis eins unter ⌊N / 2⌋.
        let (w, whole) = exact::floor_times(2.0 * frac, spacing);
        let n = i128::from(spacing) - w;
        let center = floor_div(n, 2) - i128::from(!whole && n % 2 == 0);
        Viewport {
            anchor: anchor as i64,
            // |center| ≤ spacing: passt in i64.
            anchor_center: center as i64,
            spacing,
            price_lo,
            price_hi,
            plot,
            scale,
            log_scale: false,
        }
    }
}

/// Wie [`ensure_span`], hält aber `lo > 0.0` für die logarithmische Skala.
pub(crate) fn ensure_log_span(lo: f64, hi: f64, tick: f64) -> (f64, f64) {
    let min_pos = f64::from_bits(1);
    let mut lo = if lo.is_finite() && lo > 0.0 {
        lo
    } else {
        min_pos
    };
    let mut hi = if hi.is_finite() && hi > lo {
        hi
    } else {
        lo.next_up().min(f64::MAX)
    };
    let enough = |lo: f64, hi: f64| {
        lo > 0.0 && hi > lo && exact::sign_of_sum([(hi, 1), (lo, -1), (tick, -4)]) != Ordering::Less
    };
    if enough(lo, hi) {
        return (lo, hi);
    }
    if exact::sign_of_sum([(f64::MAX, 1), (min_pos, -1), (tick, -4)]) == Ordering::Less {
        return (min_pos, f64::MAX);
    }
    let (lin_lo, lin_hi) = ensure_span(lo, hi, tick);
    if lin_lo > 0.0 && lin_hi > lin_lo {
        return (lin_lo, lin_hi);
    }
    // `lin_lo <= 0`: Untergrenze positiv halten, Rest nach oben.
    lo = (lo * 0.5).max(min_pos);
    let need_hi = (lo + 4.0 * tick).min(f64::MAX);
    hi = hi.max(need_hi);
    let mut step = f64::MIN_POSITIVE * f64::EPSILON;
    while !enough(lo, hi) {
        let next_hi = (hi + step).min(f64::MAX);
        hi = if next_hi > hi {
            next_hi
        } else {
            hi.next_up().min(f64::MAX)
        };
        if hi == f64::MAX && !enough(lo, hi) {
            lo = (lo * 0.5).max(min_pos);
            if lo == min_pos {
                break;
            }
        }
        step *= 2.0;
    }
    (lo, hi)
}

/// Weitet `lo..hi`, bis `hi > lo` und `hi − lo ≥ 4 · tick` gilt, exakt
/// verglichen; die Grenzen bleiben endlich. Erst um die Mitte; stößt eine
/// Seite an `±f64::MAX`, geht der Rest auf die andere Seite. Verschluckt die
/// Rundung die Weitung, rückt der Rand mit wachsender Schrittweite nach
/// außen. Die Grenzen werden dabei nie enger als die Eingabe. Ist
/// `4 · tick` größer als jeder endliche Bereich, ist es `f64::MIN..f64::MAX`.
pub(crate) fn ensure_span(lo: f64, hi: f64, tick: f64) -> (f64, f64) {
    let enough = |lo: f64, hi: f64| {
        hi > lo && exact::sign_of_sum([(hi, 1), (lo, -1), (tick, -4)]) != Ordering::Less
    };
    if enough(lo, hi) {
        return (lo, hi);
    }
    if exact::sign_of_sum([(f64::MAX, 2), (tick, -4), (0.0, 0)]) == Ordering::Less {
        return (f64::MIN, f64::MAX);
    }
    // tick ≤ f64::MAX / 2, also ist half endlich.
    let half = 2.0 * tick;
    let mid = lo / 2.0 + hi / 2.0;
    let (new_lo, new_hi) = (mid - half, mid + half);
    let (mut lo, mut hi) = if new_hi > f64::MAX {
        // (MAX − 2·tick) − 2·tick ≥ MAX − 4 · MAX/2 = −MAX: endlich.
        (lo.min((f64::MAX - half) - half), f64::MAX)
    } else if new_lo < f64::MIN {
        (f64::MIN, hi.max((f64::MIN + half) + half))
    } else {
        (lo.min(new_lo), hi.max(new_hi))
    };
    // Terminiert: f64::MIN..f64::MAX erfüllt die Bedingung, weil 4 · tick ≤ 2 · MAX.
    let mut step = f64::MIN_POSITIVE * f64::EPSILON; // kleinstes Subnormal
    while !enough(lo, hi) {
        let (next_lo, next_hi) = ((lo - step).max(f64::MIN), (hi + step).min(f64::MAX));
        lo = if next_lo < lo {
            next_lo
        } else {
            lo.next_down().max(f64::MIN)
        };
        hi = if next_hi > hi {
            next_hi
        } else {
            hi.next_up().min(f64::MAX)
        };
        step *= 2.0;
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
            volume: 0.0,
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
            log_scale: false,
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
            log_scale: false,
        };
        assert_eq!(v.local_column(1), 0);
        assert_eq!(v.local_column(0), -1);
        assert_eq!(v.drawn_range(2), 1..2);
    }

    #[test]
    fn start_view_shows_last_bars() {
        let bars: Vec<Bar> = (0..1000).map(|i| bar(i, 10.0, 11.0)).collect();
        // Skalierung 2: 16 physische Pixel je Kerze, 80 px rechter Rand, 800 px Fläche.
        // Letzte Mitte bei 800 − 80 − 8 = 712, Kerze 955 bei 712 − 44 · 16 = 8 (Körper 3..13),
        // Kerze 954 bei −8 (Körper −13..−3).
        let v = Viewport::start(&bars, plot(800, 400), 2.0, 0.01);
        assert_eq!(v.spacing, 16 * SUBPIXEL);
        assert_eq!(v.column_of(999), 712);
        assert_eq!(v.drawn_range(bars.len()), 955..1000);
        // Skalierung 1,5: 12 px je Kerze, 60 px Rand, 600 px → Kerze 955 bei 534 − 44 · 12 = 6.
        let v = Viewport::start(&bars, plot(600, 400), 1.5, 0.01);
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(v.column_of(999), 534);
        assert_eq!(v.drawn_range(bars.len()), 955..1000);
    }

    #[test]
    fn start_view_at_150_percent_puts_the_last_centre_before_the_right_margin() {
        // 1000 Kerzen, 1079 px, s = 12, Rand 60 px: letzte Mitte 1079 − 60 − 6 = 1013.
        let bars: Vec<Bar> = (0..1000).map(|i| bar(i, 10.0, 11.0)).collect();
        let v = Viewport::start(&bars, plot(1079, 400), 1.5, 0.01);
        assert_eq!(v.column_of(999), 1013);
        assert_eq!(v.column_of(998), 1001);
        // Logischer Abstand zwischen rechtem Platzrand und Preisachse = RIGHT_MARGIN_LOGICAL.
        let right_edge_px = v.index_to_x(1000.0);
        assert!((1079.0 - right_edge_px - RIGHT_MARGIN_LOGICAL * 1.5).abs() < 1e-9);
    }

    #[test]
    fn narrow_plot_still_shows_the_clipped_last_body() {
        // Codex S2-R1 Nr. 6: zwei Kerzen, s = 8, Breite 3. Schmaler als ein
        // Kerzenplatz: die letzte Kerze steht mittig (Spalte 1), ihr Körper
        // (5 px) −1..3 wird auf 0..2 beschnitten; die vorige liegt bei −7.
        let bars = [bar(0, 10.0, 11.0), bar(1, 10.0, 11.0)];
        let v = Viewport::start(&bars, plot(3, 10), 1.0, 0.01);
        assert_eq!(v.column_of(1), 1);
        assert_eq!(v.column_of(0), -7);
        assert_eq!(v.drawn_range(2), 1..2);
        // Ab einem ganzen Platz steht sie wieder eine halbe Kerze vor dem Rand.
        let v = Viewport::start(&bars, plot(8, 10), 1.0, 0.01);
        assert_eq!(v.column_of(1), 4);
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
            volume: 0.0,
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
            volume: 0.0,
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

    fn flat(p: f64) -> Bar {
        Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
            volume: 0.0,
        }
    }

    fn prices(lo: f64, hi: f64, height: u32) -> Viewport {
        Viewport {
            anchor: 0,
            anchor_center: 0,
            spacing: 8 * SUBPIXEL,
            price_lo: lo,
            price_hi: hi,
            plot: plot(100, height),
            scale: 1.0,
            log_scale: false,
        }
    }

    #[test]
    fn scaled_exact_boundary_is_exact() {
        // Codex S2-R2 Nr. 3: alle Preise mal k = 1 + 3/2⁴⁰, alle exakt
        // darstellbar; die Kommarechnung ergibt 489,99999999999994.
        let k = 1.0 + 3.0 / (1u64 << 40) as f64;
        let v = prices(15.0 * k, 125.0 * k, 700);
        assert!(v.local_y(48.0 * k) < 490.0);
        assert_eq!(v.local_row(48.0 * k), 490);
        assert_eq!(v.local_row((48.0 * k).next_up()), 489);
        assert_eq!(v.local_row((48.0 * k).next_down()), 490);
    }

    #[test]
    fn rows_near_f64_max_are_exact() {
        let v = prices(-f64::MAX, f64::MAX, 700);
        assert_eq!(v.local_row(0.0), 350);
        assert_eq!(v.local_row(5e-324), 349);
        assert_eq!(v.local_row(f64::MAX), 0);
        assert_eq!(v.local_row(-f64::MAX), 700);
    }

    #[test]
    fn y_to_price_does_not_overflow_inside_the_plot() {
        // Codex S2-R2 Nr. 7.
        assert_eq!(prices(0.0, 1e308, 700).y_to_price(350.0), 5e307);
        assert_eq!(prices(-f64::MAX, f64::MAX, 700).y_to_price(350.0), 0.0);
        assert_eq!(prices(-f64::MAX, f64::MAX, 700).y_to_price(0.0), f64::MAX);
    }

    #[test]
    fn swallowed_padding_still_keeps_the_lowest_bar_inside() {
        // Codex S2-R2 Nr. 4: 1e16 und 1e16 + 2, minTick 0,01; der Rand von
        // 0,1 geht in der Rundung unter.
        let bars = [flat(1e16), flat(1e16 + 2.0)];
        let v = Viewport::start(&bars, plot(800, 400), 1.0, 0.01);
        assert!(v.price_lo < 1e16 && v.price_hi >= 1e16 + 2.0, "{v:?}");
        for b in &bars {
            assert!((0..400).contains(&v.local_row(b.low)), "{v:?}");
        }
    }

    #[test]
    fn min_span_at_the_top_of_the_range_moves_to_the_other_side() {
        // Codex S2-R2 Nr. 4: flach bei f64::MAX, minTick f64::MAX / 4.
        let v = Viewport::start(&[flat(f64::MAX)], plot(800, 400), 1.0, f64::MAX / 4.0);
        assert!(v.price_hi - v.price_lo >= f64::MAX, "{v:?}");
        assert!(v.price_lo.is_finite() && v.price_hi.is_finite());
        assert_eq!(v.local_row(f64::MAX), 0);
        // minTick so groß, dass 4 · minTick überläuft: ganzer Bereich, endlich.
        let v = Viewport::start(&[flat(1.0)], plot(800, 400), 1.0, f64::MAX);
        assert_eq!((v.price_lo, v.price_hi), (f64::MIN, f64::MAX));
        assert!((0..400).contains(&v.local_row(1.0)));
        // Am unteren Ende: flach beim kleinsten Subnormal.
        let v = Viewport::start(&[flat(5e-324)], plot(800, 400), 1.0, 1e-300);
        assert!(
            v.price_hi - v.price_lo >= 4e-300 && v.price_lo < 5e-324,
            "{v:?}"
        );
    }

    #[test]
    fn left_edge_does_not_drift_with_the_index() {
        // Codex S2-R2 Nr. 5: first 1 000 000, s = 1,1: Mitte 0,55 px in Spalte 0.
        let v = Viewport::with_left_edge(1_000_000.0, 1.1, 0.0, 1.0, plot(100, 10), 1.0);
        assert_eq!(v.local_column(1_000_000), 0);
        assert_eq!(v.local_column(1_000_001), 1);
        // Ein Teilpixel je Kerze: genau 65 536 Kerzen je Spalte.
        let v = Viewport::with_left_edge(0.0, 1.0 / SUBPIXEL as f64, 0.0, 1.0, plot(100, 10), 1.0);
        assert_eq!(v.local_column(65_535), 0);
        assert_eq!(v.local_column(65_536), 1);
    }

    #[test]
    fn left_edge_keeps_the_side_of_a_tiny_fraction() {
        // Codex S2-R3 Nr. 1: first = 2⁻⁵⁵, s = 8, Breite 10: Mitte von
        // Kerze 0 bei 4 − 2⁻⁵² px, also Spalte 3; Kerze 1 in Spalte 11, ihr
        // Körper 9..13 trifft die letzte Spalte.
        let v = Viewport::with_left_edge(2f64.powi(-55), 8.0, 0.0, 1.0, plot(10, 10), 1.0);
        assert_eq!(v.local_column(0), 3);
        assert_eq!(v.local_column(1), 11);
        assert_eq!(v.drawn_range(2), 0..2);
    }

    #[test]
    fn four_ticks_are_compared_exactly() {
        // Codex S2-R3 Nr. 2: Low 1, High f64::MAX, minTick 3 · 2¹⁰²¹.
        let tick = 3.0 * 2f64.powi(1021);
        let wide = [bar(0, 1.0, f64::MAX)];
        let narrow = [flat(0.01)];
        for (bars, tick) in [(&wide[..], tick), (&narrow[..], 0.01), (&narrow[..], 0.1)] {
            let v = Viewport::start(bars, plot(800, 400), 1.0, tick);
            assert!(v.price_lo.is_finite() && v.price_hi.is_finite(), "{v:?}");
            assert_ne!(
                exact::sign_of_sum([(v.price_hi, 1), (v.price_lo, -1), (tick, -4)]),
                Ordering::Less,
                "{v:?}"
            );
            for b in bars {
                assert!((0..400).contains(&v.local_row(b.low)), "{v:?}");
                assert!((0..400).contains(&v.local_row(b.high)), "{v:?}");
            }
        }
    }

    #[test]
    fn y_to_price_stays_inside_at_rounded_fractions() {
        // Codex S2-R3 Nr. 3.
        let v = Viewport {
            plot: PlotRect {
                x0: 0,
                y0: -1,
                width: 10,
                height: 1,
            },
            ..prices(-f64::MAX, -3.0 * 2f64.powi(970), 1)
        };
        assert_eq!(v.y_to_price(-(2f64.powi(-55))), -f64::MAX);
        let v = prices(1.0, 2f64.powi(54), 700);
        assert_eq!(v.y_to_price(700.0), 1.0);
        assert_eq!(v.y_to_price(0.0), 2f64.powi(54));
    }

    #[test]
    fn start_view_narrower_than_one_slot_shows_the_last_bar() {
        // Codex S2-R2 Nr. 6: zwei Kerzen, Breite 1 bei s = 8; Breite 2 bei Skalierung 2.
        let bars = [bar(0, 1.0, 2.0), bar(1, 1.0, 2.0)];
        for (width, scale) in [(1, 1.0), (2, 2.0), (7, 1.0)] {
            let v = Viewport::start(&bars, plot(width, 10), scale, 0.01);
            assert!(v.drawn_range(2).contains(&1), "Breite {width}: {v:?}");
            assert!((0..i128::from(width)).contains(&v.local_column(1)));
        }
    }

    #[test]
    fn extreme_lookups_do_not_overflow() {
        // Codex S2-R2 Nr. 8.
        let v = Viewport {
            anchor: i64::MIN,
            anchor_center: 0,
            spacing: i64::MAX,
            price_lo: 0.0,
            price_hi: 1.0,
            plot: plot(100, 10),
            scale: 1.0,
            log_scale: false,
        };
        let s = i128::from(i64::MAX / SUBPIXEL);
        let gap = v.local_column(usize::MAX) - v.local_column(usize::MAX - 1);
        assert!(gap == s || gap == s + 1, "{gap}");
        assert!(v.local_column(usize::MAX) > 0);
    }

    #[test]
    fn body_wider_than_u32_still_reaches_the_plot() {
        // Codex S2-R2 Nr. 10: s = 2³³ px, Körper 6 871 947 673 px, Mitte in
        // Spalte 3 000 000 000; die Fläche (Breite 10) liegt im Körper.
        let spacing = (1i64 << 33) * SUBPIXEL;
        assert_eq!(body_width(spacing), 6_871_947_673);
        let v = Viewport {
            anchor: 0,
            anchor_center: 3_000_000_000 * SUBPIXEL,
            spacing,
            price_lo: 0.0,
            price_hi: 1.0,
            plot: plot(10, 10),
            scale: 1.0,
            log_scale: false,
        };
        assert_eq!(v.drawn_range(1), 0..1);
    }

    #[test]
    fn plot_whose_last_pixel_leaves_i32_is_not_drawable() {
        // Codex S2-R2 Nr. 9.
        let at = |x0: i32, y0: i32, w: u32, h: u32| PlotRect {
            x0,
            y0,
            width: w,
            height: h,
        };
        assert!(!at(i32::MAX, 0, 2, 10).is_drawable());
        assert!(at(i32::MAX - 1, 0, 2, 10).is_drawable());
        assert!(!at(0, i32::MAX, 10, 2).is_drawable());
        assert!(at(i32::MIN, i32::MIN, u32::MAX, u32::MAX).is_drawable());
        assert!(!at(0, 0, 0, 10).is_drawable());
    }

    proptest! {
        #[test]
        fn rows_match_exact_integer_arithmetic(
            hi_i in -(1i64 << 50)..(1i64 << 50),
            m in 1i64..(1i64 << 40),
            height in 1u32..4096,
            j_frac in 0.0f64..=1.0,
            delta in -2i64..=2,
            shift in -60i32..=60,
        ) {
            // Grenzen auf ganzen Vielfachen: lo = hi − Höhe · m, Preis auf
            // Zeile j plus δ. Alles unter 2⁵³, mal 2^shift exakt.
            let span = i64::from(height) * m;
            prop_assume!(span < (1i64 << 52));
            let lo_i = hi_i - span;
            let j = (j_frac * f64::from(height)).floor() as i64;
            let p_i = hi_i - j * m + delta;
            let k = 2f64.powi(shift);
            let v = prices(lo_i as f64 * k, hi_i as f64 * k, height);
            let num = i128::from(hi_i - p_i) * i128::from(height);
            let want = num.div_euclid(i128::from(span));
            prop_assert_eq!(i128::from(v.local_row(p_i as f64 * k)), want);
        }

        #[test]
        fn left_edge_centre_is_exact(
            first_num in -(1i64 << 40)..(1i64 << 40),
            spacing in 1i64..(1i64 << 40),
        ) {
            // first = first_num / 2²⁰ exakt; Mitte von Kerze ⌊first⌋ ist
            // ⌊(0,5 − frac) · spacing⌋ = ⌊(2¹⁹ − r) · spacing / 2²⁰⌋.
            let first = first_num as f64 / f64::from(1u32 << 20);
            let v = Viewport::with_left_edge(first, spacing as f64 / SUBPIXEL as f64,
                0.0, 1.0, plot(10, 10), 1.0);
            prop_assert_eq!(v.spacing, spacing);
            let r = i128::from(first_num.rem_euclid(1 << 20));
            let want = ((i128::from(1i64 << 19) - r) * i128::from(spacing)).div_euclid(1 << 20);
            prop_assert_eq!(v.anchor, first_num.div_euclid(1 << 20));
            prop_assert_eq!(i128::from(v.anchor_center), want);
        }

        #[test]
        fn span_is_at_least_four_ticks_and_finite(
            p_exp in -300i32..300,
            p_man in 1.0f64..2.0,
            t_exp in -300i32..1022,
            t_man in 1.0f64..2.0,
        ) {
            let p = p_man * 2f64.powi(p_exp);
            let tick = t_man * 2f64.powi(t_exp);
            let v = Viewport::start(&[flat(p)], plot(800, 400), 1.0, tick);
            prop_assert!(v.price_lo.is_finite() && v.price_hi.is_finite() && v.price_hi > v.price_lo);
            prop_assert_ne!(
                exact::sign_of_sum([(v.price_hi, 1), (v.price_lo, -1), (tick, -4)]),
                Ordering::Less
            );
            prop_assert!((0..400).contains(&v.local_row(p)), "{:?}", v);
        }

        #[test]
        fn y_to_price_inside_the_plot_is_finite_and_between_the_bounds(
            a in -1.0f64..1.0,
            a_exp in -1074i32..1024,
            b in -1.0f64..1.0,
            b_exp in -1074i32..1024,
            y in 0.0f64..=700.0,
        ) {
            let x1 = a * 2f64.powi(a_exp.min(1023));
            let x2 = b * 2f64.powi(b_exp.min(1023));
            prop_assume!(x1.is_finite() && x2.is_finite() && x1 != x2);
            let (lo, hi) = (x1.min(x2), x1.max(x2));
            let price = prices(lo, hi, 700).y_to_price(y);
            prop_assert!(price.is_finite() && lo <= price && price <= hi, "{lo} {hi} {y}: {price}");
        }

        #[test]
        fn start_view_always_shows_the_last_bar(
            n in 1usize..50,
            width in 1u32..400,
            scale in prop::sample::select(vec![1.0, 1.25, 1.5, 1.75, 2.0, 3.0]),
        ) {
            let bars: Vec<Bar> = (0..n as i64).map(|t| bar(t, 1.0, 2.0)).collect();
            let v = Viewport::start(&bars, plot(width, 10), scale, 0.01);
            prop_assert!(v.drawn_range(n).contains(&(n - 1)), "{:?}", v);
        }

        #[test]
        fn neighbours_are_at_least_floor_s_columns_apart(
            anchor in -1_000_000i64..1_000_000,
            anchor_center in -(1i64 << 40)..(1i64 << 40),
            spacing in SUBPIXEL..(64 * SUBPIXEL),
            x0 in -50i32..50,
            i in 0usize..2_000_000,
        ) {
            let v = Viewport { anchor, anchor_center, spacing, price_lo: 0.0, price_hi: 1.0,
                plot: PlotRect { x0, y0: 0, width: 100, height: 10 }, scale: 1.0, log_scale: false };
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
                plot: plot(width, 10), scale: 1.0, log_scale: false };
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

        #[test]
        fn log_scale_round_trip_and_fit_stay_positive_and_monotonic(
            lo_exp in -2.0f64..5.0,
            ratio_exp in 0.001f64..3.5,
            frac in 0.0f64..=1.0,
            height in 10u32..2000,
        ) {
            let lo = 10f64.powf(lo_exp);
            let hi = lo * 10f64.powf(ratio_exp);
            let mut v = prices(lo, hi, height);
            v.log_scale = true;
            let y = frac * f64::from(height);
            let p = v.y_to_price(y);
            prop_assert!(p.is_finite() && p >= lo && p <= hi, "{lo}..{hi} y={y} -> {p}");
            let y2 = v.local_y(p);
            prop_assert!((y2 - y).abs() < 1e-6, "y={y} p={p} y2={y2}");
            let r_hi = v.local_row(hi);
            let r_lo = v.local_row(lo);
            prop_assert_eq!(r_hi, 0);
            prop_assert_eq!(r_lo, i64::from(height));
            // Nicht-positive Preise erzeugen kein NaN und liegen unter der Fläche.
            prop_assert!(v.local_row(0.0) >= i64::from(height));
            prop_assert!(v.local_row(-5.0) >= i64::from(height));
        }
    }

    #[test]
    fn log_scale_fit_keeps_narrow_huge_prices_exact_without_cancellation() {
        let bars = [flat(1e16), flat(1e16 + 2.0)];
        let mut v = Viewport::start(&bars, plot(800, 400), 1.0, 0.01);
        v.log_scale = true;
        v.fit_prices(&bars, 0.01);
        assert!(v.is_log());
        assert!(v.price_lo > 0.0 && v.price_lo < 1e16 && v.price_hi >= 1e16 + 2.0);
        for b in &bars {
            let r = v.local_row(b.low);
            assert!((0..400).contains(&r), "row={r} view={v:?}");
        }
        // Geometrische Mitte liegt exakt auf halber Höhe.
        let mut g = prices(10.0, 1000.0, 400);
        g.log_scale = true;
        assert!((g.local_y(100.0) - 200.0).abs() < 1e-9);
        assert!((g.y_to_price(200.0) - 100.0).abs() < 1e-9);
    }
}
