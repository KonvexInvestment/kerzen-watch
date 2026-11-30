//! Bewegen (Plan S3.1): Verschieben und Zoomen als reine Funktion.
//!
//! Die App übersetzt die Ereignisse von winit in [`Input`] und gibt sie an
//! [`Navigator::input`]; die Antwort sagt, ob sich die Ansicht geändert hat
//! und ein neues Bild nötig ist. Vorzeichen wie bei winit: Positive Werte
//! schieben den Inhalt nach rechts bzw. nach unten.
//!
//! | Quelle | kommt an als | wirkt |
//! |---|---|---|
//! | Mausrad, beide Systeme | `Lines { y }` | Zoom um [`ZOOM_PER_LINE`] je Raste, positiv = hinein |
//! | Mausrad waagrecht (Windows) | `Lines { x }` | Verschieben um [`LINE_PX_LOGICAL`] je Zeile |
//! | Touchpad (macOS) | `Pixels { x, y }`, physische Pixel | x verschiebt um genau x px, y zoomt (Verdopplung je [`ZOOM_DOUBLING_PX_LOGICAL`]) |
//! | Pinch (macOS) | `Pinch(d)` | Zoom um `e^d` |
//! | Pinch auf dem Windows-Touchpad | Strg + `Lines { y }` mit Bruchteilen | Zoom wie das Mausrad |
//! | Ziehen mit der linken Taste | `Press`, `CursorMoved`, `Release` | Verschieben um die Mausbewegung |
//!
//! **Zoomanker** ist die Kerze unter der Maus: Sie bleibt unter der Maus,
//! und ihr Abstand zur Maus wächst mit dem Abstand je Kerze. Ohne bekannte
//! Mausposition ist der Anker die letzte Spalte der Fläche.
//!
//! **Grenzen:** Die letzte Kerze kommt höchstens bis zur Mitte der Fläche
//! nach links. Die erste kommt höchstens bis zur Mitte nach rechts; passen
//! alle Kerzen in die rechte Hälfte, höchstens so weit, dass die letzte am
//! rechten Rand steht wie in der Startansicht. Leer bleibt also höchstens
//! eine halbe Fläche, und die Startansicht liegt immer innerhalb. Der
//! Abstand je Kerze liegt zwischen „alle Kerzen passen in die Fläche“
//! (höchstens der Startabstand) und [`MAX_SPACING_LOGICAL`]; ein Zoom läuft
//! nie in die falsche Richtung.
//!
//! Nach jeder Änderung passt sich der Preisbereich den gezeichneten Kerzen
//! an. Größen- und Skalierungswechsel halten den rechten Rand fest
//! ([`Navigator::layout`]).
//!
//! Gerechnet wird wie in [`crate::view`] ganzzahlig in `1/SUBPIXEL` px; nur
//! die Eingabewerte selbst werden einmal gerundet.

use crate::bar::Bar;
use crate::view::{PlotRect, START_SPACING_LOGICAL, SUBPIXEL, Viewport, spacing_from_px};

/// Waagrechte Verschiebung je Zeile des Mausrads in logischen Pixeln.
pub const LINE_PX_LOGICAL: f64 = 40.0;

/// Zoomfaktor je Raste des Mausrads.
pub const ZOOM_PER_LINE: f64 = 1.2;

/// Senkrechte Touchpad-Strecke in logischen Pixeln, die den Abstand verdoppelt.
pub const ZOOM_DOUBLING_PX_LOGICAL: f64 = 200.0;

/// Größter Abstand je Kerze in logischen Pixeln.
pub const MAX_SPACING_LOGICAL: f64 = 64.0;

/// Eingabe, unabhängig von winit. Positionen in physischen Pixeln im Fenster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// Mausrad: Zeilen, positiv = Inhalt nach rechts bzw. unten.
    Lines {
        x: f64,
        y: f64,
    },
    /// Touchpad: physische Pixel, positiv = Inhalt nach rechts bzw. unten.
    Pixels {
        x: f64,
        y: f64,
    },
    /// Pinch: Änderung der Vergrößerung, positiv = größer.
    Pinch(f64),
    CursorMoved {
        x: f64,
        y: f64,
    },
    CursorLeft,
    /// Linke Maustaste gedrückt.
    Press,
    /// Linke Maustaste losgelassen oder Fokus verloren.
    Release,
}

/// Ansicht samt Maus- und Ziehzustand.
#[derive(Debug, Clone)]
pub struct Navigator {
    view: Option<Viewport>,
    cursor: Option<(f64, f64)>,
    /// Letzte x-Position beim Ziehen.
    drag: Option<f64>,
    min_tick: f64,
}

fn sub() -> i128 {
    i128::from(SUBPIXEL)
}

fn sub_width(plot: PlotRect) -> i128 {
    i128::from(plot.width) * sub()
}

fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if a % b != 0 && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

/// `f64` auf eine ganze Zahl gerundet, begrenzt auf `±2¹⁰⁰`; nicht endlich ergibt 0.
fn round_to_i128(x: f64) -> i128 {
    const LIMIT: f64 = 1_267_650_600_228_229_401_496_703_205_376.0; // 2¹⁰⁰
    if x.is_finite() {
        x.round().clamp(-LIMIT, LIMIT) as i128
    } else {
        0
    }
}

/// Mitte von Kerze `index` in Teilpixeln ab dem linken Rand der Fläche.
fn center_of(v: &Viewport, index: i128) -> i128 {
    let d = index - i128::from(v.anchor);
    i128::from(v.anchor_center) + d.saturating_mul(i128::from(v.spacing))
}

/// Mitten der ersten und der letzten Kerze.
fn ends(v: &Viewport, len: usize) -> (i128, i128) {
    (center_of(v, 0), center_of(v, len as i128 - 1))
}

/// Legt die Ansicht so fest, dass Kerze `anchor` ihre Mitte bei `center`
/// hat. Gespeichert wird kanonisch: Anker ist die erste Kerze, deren Mitte
/// nicht links der Fläche liegt, ihre Mitte liegt in `[0, spacing)`.
fn place(v: &mut Viewport, anchor: i128, center: i128) {
    let s = i128::from(v.spacing);
    let d = -floor_div(center, s);
    let c = center + d * s;
    // Die Grenzen halten den Anker nahe an der Reihe; die Begrenzung auf
    // i64 ist nur ein Netz.
    v.anchor = (anchor + d).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    v.anchor_center = c as i64;
}

/// Grenzen für die Mitten `(höchstens erste, mindestens letzte)`: die
/// letzte nicht links der Mitte, die erste nicht rechts von
/// `max(Mitte, Startlage)`. Startlage heißt: die letzte Kerze mittig im
/// letzten Platz, `Breite − ⌊s/2⌋`, wie in [`Viewport::start`].
pub fn bounds(v: &Viewport, len: usize) -> (i128, i128) {
    let s = i128::from(v.spacing);
    let width = sub_width(v.plot);
    let mid = width / 2;
    let start_first = width - s / 2 - (len as i128 - 1).saturating_mul(s);
    (mid.max(start_first), mid)
}

/// Kleinste Verschiebung in die [`bounds`]. Beides geht zugleich: Rückt die
/// erste Kerze an ihre Grenze (≥ Mitte), liegt die letzte rechts von ihr,
/// also rechts der Mitte; rückt die letzte auf die Mitte, liegt die erste
/// links davon.
fn keep_inside(v: &mut Viewport, len: usize) {
    let (first, last) = ends(v, len);
    let (max_first, min_last) = bounds(v, len);
    let shift = if first > max_first {
        max_first - first
    } else if last < min_last {
        min_last - last
    } else {
        0
    };
    if shift != 0 {
        let anchor = i128::from(v.anchor);
        let center = i128::from(v.anchor_center) + shift;
        place(v, anchor, center);
    }
}

/// Erlaubter Abstand `[min, max]` in Teilpixeln.
pub fn spacing_limits(plot: PlotRect, scale: f64, len: usize) -> (i64, i64) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let start = spacing_from_px(START_SPACING_LOGICAL * scale);
    let max = spacing_from_px(MAX_SPACING_LOGICAL * scale);
    let fit = if len == 0 {
        start
    } else {
        // len · s ≤ Breite: alle Kerzen passen.
        let f = sub_width(plot) / len as i128;
        f.clamp(1, i128::from(i64::MAX)) as i64
    };
    let min = fit.min(start).max(1);
    (min, max.max(min))
}

impl Navigator {
    pub fn new(min_tick: f64) -> Navigator {
        Navigator {
            view: None,
            cursor: None,
            drag: None,
            min_tick,
        }
    }

    /// Aktuelle Ansicht, sobald [`Self::layout`] einmal lief.
    pub fn view(&self) -> Option<&Viewport> {
        self.view.as_ref()
    }

    /// Ansicht für diese Fläche und Skalierung. Beim ersten Aufruf die
    /// Startansicht; danach bleibt die Kerze am rechten Rand stehen, und der
    /// Abstand wächst mit der Skalierung. Der Preisbereich passt sich an.
    pub fn layout(&mut self, bars: &[Bar], plot: PlotRect, scale: f64) -> Viewport {
        let next = match self.view {
            None => {
                let mut v = Viewport::start(bars, plot, scale, self.min_tick);
                let (anchor, center) = (i128::from(v.anchor), i128::from(v.anchor_center));
                place(&mut v, anchor, center);
                if !bars.is_empty() {
                    // Für s ≤ Breite liegt die Startansicht schon innerhalb.
                    keep_inside(&mut v, bars.len());
                    v.fit_prices(bars, self.min_tick);
                }
                v
            }
            Some(v) if v.plot == plot && v.scale == scale => return v,
            Some(v) => {
                let mut n = relayout(&v, plot, scale);
                if !bars.is_empty() {
                    keep_inside(&mut n, bars.len());
                }
                n.fit_prices(bars, self.min_tick);
                n
            }
        };
        self.view = Some(next);
        next
    }

    /// Wendet eine Eingabe an; `true`, wenn sich die Ansicht geändert hat.
    pub fn input(&mut self, bars: &[Bar], input: Input) -> bool {
        let scale = match self.view {
            Some(v) if v.scale.is_finite() && v.scale > 0.0 => v.scale,
            _ => 1.0,
        };
        match input {
            Input::Lines { x, y } => {
                let panned = self.pan(bars, x * LINE_PX_LOGICAL * scale);
                let zoomed = self.zoom(bars, ZOOM_PER_LINE.powf(y));
                panned || zoomed
            }
            Input::Pixels { x, y } => {
                let panned = self.pan(bars, x);
                let zoomed = self.zoom(bars, (y / (ZOOM_DOUBLING_PX_LOGICAL * scale)).exp2());
                panned || zoomed
            }
            Input::Pinch(d) => self.zoom(bars, d.exp()),
            Input::CursorMoved { x, y } => {
                self.cursor = Some((x, y));
                match self.drag {
                    Some(last) => {
                        self.drag = Some(x);
                        self.pan(bars, x - last)
                    }
                    None => false,
                }
            }
            Input::CursorLeft => {
                self.cursor = None;
                false
            }
            Input::Press => {
                self.drag = self.cursor.map(|(x, _)| x);
                false
            }
            Input::Release => {
                self.drag = None;
                false
            }
        }
    }

    /// Ansicht, auf die eine Eingabe wirken kann.
    fn active(&mut self, bars: &[Bar]) -> Option<&mut Viewport> {
        self.view
            .as_mut()
            .filter(|v| !bars.is_empty() && v.plot.is_drawable())
    }

    /// Verschiebt den Inhalt um `dx` physische Pixel nach rechts.
    fn pan(&mut self, bars: &[Bar], dx: f64) -> bool {
        let min_tick = self.min_tick;
        let Some(v) = self.active(bars) else {
            return false;
        };
        let shift = round_to_i128(dx * SUBPIXEL as f64);
        if shift == 0 {
            return false;
        }
        let before = ends(v, bars.len());
        let (anchor, center) = (i128::from(v.anchor), i128::from(v.anchor_center));
        place(v, anchor, center + shift);
        keep_inside(v, bars.len());
        let changed = ends(v, bars.len()) != before;
        if changed {
            v.fit_prices(bars, min_tick);
        }
        changed
    }

    /// Zoomt um `factor` (> 1 hinein) um die Kerze unter der Maus.
    fn zoom(&mut self, bars: &[Bar], factor: f64) -> bool {
        let (min_tick, cursor) = (self.min_tick, self.cursor);
        let Some(v) = self.active(bars) else {
            return false;
        };
        if !(factor.is_finite() && factor > 0.0) || factor == 1.0 {
            return false;
        }
        let old = v.spacing;
        let (lo, hi) = spacing_limits(v.plot, v.scale, bars.len());
        let target = old as f64 * factor;
        let mut new = if target >= i64::MAX as f64 {
            i64::MAX
        } else {
            (target.round() as i64).max(1)
        };
        new = if factor > 1.0 {
            new.min(hi.max(old))
        } else {
            new.max(lo.min(old))
        };
        if new == old {
            return false;
        }
        let width = sub_width(v.plot);
        // Maus in Teilpixeln, auf die Fläche begrenzt; ohne Maus die letzte Spalte.
        let m = match cursor {
            Some((x, _)) => round_to_i128((x - f64::from(v.plot.x0)) * SUBPIXEL as f64),
            None => width - 1,
        }
        .clamp(0, width - 1);
        let (s, s2) = (i128::from(old), i128::from(new));
        let (h, h2) = (s / 2, s2 / 2);
        // Kerze k unter der Maus: m − c(k) ∈ [−h, s − h).
        let k = i128::from(v.anchor) + floor_div(m - i128::from(v.anchor_center) + h, s);
        let offset = m - center_of(v, k);
        // Abstand zur Maus wächst mit dem Abstand je Kerze und bleibt im Platz von k.
        let offset2 = floor_div(offset * s2, s).clamp(-h2, s2 - h2 - 1);
        v.spacing = new;
        place(v, k, m - offset2);
        keep_inside(v, bars.len());
        v.fit_prices(bars, min_tick);
        true
    }
}

/// Neue Fläche oder Skalierung: Der Abstand der Ankermitte zum rechten Rand
/// und der Abstand je Kerze wachsen mit dem Verhältnis der Skalierungen.
fn relayout(v: &Viewport, plot: PlotRect, scale: f64) -> Viewport {
    let ratio = if v.scale.is_finite() && v.scale > 0.0 && scale.is_finite() && scale > 0.0 {
        scale / v.scale
    } else {
        1.0
    };
    let mut n = *v;
    n.plot = plot;
    n.scale = scale;
    let rel = i128::from(v.anchor_center) - sub_width(v.plot);
    let rel = if ratio == 1.0 {
        rel
    } else {
        n.spacing = spacing_from_px(v.spacing_px() * ratio);
        round_to_i128(rel as f64 * ratio)
    };
    place(&mut n, i128::from(v.anchor), sub_width(plot) + rel);
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SUB: i128 = SUBPIXEL as i128;

    fn plot(w: u32, h: u32) -> PlotRect {
        PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        }
    }

    /// `n` Kerzen um 100, jede zehnte mit einem Ausreißer nach oben.
    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let base = 100.0 + (i % 7) as f64;
                Bar {
                    time: i as i64 * 60,
                    open: base,
                    high: base + if i % 10 == 0 { 20.0 } else { 1.0 },
                    low: base - 1.0,
                    close: base + 0.5,
                }
            })
            .collect()
    }

    fn nav(bars: &[Bar], w: u32, scale: f64) -> (Navigator, Viewport) {
        let mut n = Navigator::new(0.01);
        let v = n.layout(bars, plot(w, 600), scale);
        (n, v)
    }

    /// Kerze unter der Teilpixelposition `m` und ihr Abstand zur Mitte.
    fn under(v: &Viewport, m: i128) -> (i128, i128) {
        let s = i128::from(v.spacing);
        let k = i128::from(v.anchor) + floor_div(m - i128::from(v.anchor_center) + s / 2, s);
        (k, m - center_of(v, k))
    }

    #[test]
    fn start_view_is_kept_and_stored_canonically() {
        let b = bars(1000);
        let (_, v) = nav(&b, 1200, 1.5);
        // Startabstand 8 · 1,5 = 12 px, letzte Kerze mittig im letzten Platz.
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(center_of(&v, 999), 1194 * SUB);
        assert!((0..i128::from(v.spacing)).contains(&i128::from(v.anchor_center)));
        let s = Viewport::start(&b, plot(1200, 600), 1.5, 0.01);
        assert_eq!(v.column_of(500), s.column_of(500));
        assert_eq!((v.price_lo, v.price_hi), (s.price_lo, s.price_hi));
    }

    /// Windows bei 150 %: Mausrad senkrecht zoomt um die Kerze unter der
    /// Maus, waagrecht verschiebt es um 40 logische = 60 physische Pixel;
    /// Pinch auf dem Touchpad kommt als Strg + Mausrad mit Bruchteilen.
    #[test]
    fn windows_sequence_at_1_5() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 1.5);
        assert!(!n.input(&b, Input::CursorMoved { x: 600.0, y: 300.0 }));
        let (k0, o0) = under(&v0, 600 * SUB);

        assert!(n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        let v1 = *n.view().unwrap();
        // 12 px · 1,2 = 14,4 px
        assert_eq!(v1.spacing, (14.4 * SUBPIXEL as f64).round() as i64);
        let (k1, o1) = under(&v1, 600 * SUB);
        assert_eq!(k1, k0);
        assert_eq!(
            o1,
            floor_div(o0 * i128::from(v1.spacing), i128::from(v0.spacing))
        );

        let first = center_of(&v1, 0);
        assert!(n.input(&b, Input::Lines { x: 1.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 60 * SUB);
        assert!(n.input(&b, Input::Lines { x: -1.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first);

        // Touchpad-Pinch: viermal ein Viertel Raste = eine Raste, bis auf Rundung.
        for _ in 0..4 {
            assert!(n.input(&b, Input::Lines { x: 0.0, y: 0.25 }));
        }
        let v2 = *n.view().unwrap();
        let expected = v1.spacing as f64 * 1.2;
        assert!(
            (v2.spacing as f64 - expected).abs() <= 4.0,
            "{}",
            v2.spacing
        );
        assert_eq!(under(&v2, 600 * SUB).0, k0);
    }

    /// macOS bei 2,0: Touchpad waagrecht verschiebt um genau die
    /// physischen Pixel, senkrecht verdoppeln 400 physische (200 logische)
    /// Pixel den Abstand; Pinch zoomt um e^d.
    #[test]
    fn macos_sequence_at_2() {
        let b = bars(2000);
        let (mut n, v0) = nav(&b, 2400, 2.0);
        n.input(
            &b,
            Input::CursorMoved {
                x: 1000.0,
                y: 500.0,
            },
        );
        let first = center_of(&v0, 0);
        assert!(n.input(&b, Input::Pixels { x: 10.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 10 * SUB);
        assert!(n.input(&b, Input::Pixels { x: -2.5, y: 0.0 }));
        assert_eq!(
            center_of(n.view().unwrap(), 0),
            first + 10 * SUB - 5 * SUB / 2
        );

        let v1 = *n.view().unwrap();
        let (k, _) = under(&v1, 1000 * SUB);
        assert!(n.input(&b, Input::Pixels { x: 0.0, y: 400.0 }));
        let v2 = *n.view().unwrap();
        assert_eq!(v2.spacing, 2 * v1.spacing);
        assert_eq!(under(&v2, 1000 * SUB).0, k);

        assert!(n.input(&b, Input::Pinch(-0.1)));
        let v3 = *n.view().unwrap();
        let expected = (v2.spacing as f64 * (-0.1f64).exp()).round() as i64;
        assert_eq!(v3.spacing, expected);
        assert_eq!(under(&v3, 1000 * SUB).0, k);
    }

    #[test]
    fn dragging_pans_by_the_mouse_movement() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        // Drücken ohne bekannte Maus zieht nicht.
        assert!(!n.input(&b, Input::Press));
        assert!(!n.input(&b, Input::CursorMoved { x: 100.0, y: 50.0 }));
        assert!(!n.input(&b, Input::Release));
        assert!(!n.input(&b, Input::Press));
        assert!(n.input(&b, Input::CursorMoved { x: 130.0, y: 80.0 }));
        assert!(n.input(&b, Input::CursorMoved { x: 125.5, y: 80.0 }));
        let first = center_of(&v0, 0);
        assert_eq!(center_of(n.view().unwrap(), 0), first + 25 * SUB + SUB / 2);
        assert!(!n.input(&b, Input::Release));
        assert!(!n.input(&b, Input::CursorMoved { x: 300.0, y: 80.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 25 * SUB + SUB / 2);
    }

    #[test]
    fn panning_stops_at_the_middle() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        let mid = 600 * SUB;
        // Inhalt weit nach rechts: die erste Kerze bleibt in der Mitte stehen.
        assert!(n.input(&b, Input::Pixels { x: 1e12, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), mid);
        assert!(!n.input(&b, Input::Pixels { x: 5.0, y: 0.0 }));
        // weit nach links: die letzte Kerze bleibt in der Mitte stehen.
        assert!(n.input(&b, Input::Pixels { x: -1e300, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 999), mid);
        assert!(!n.input(&b, Input::Lines { x: -3.0, y: 0.0 }));
        // nicht endliche Werte ändern nichts
        assert!(!n.input(
            &b,
            Input::Pixels {
                x: f64::NAN,
                y: f64::NAN
            }
        ));
        assert!(!n.input(&b, Input::Pinch(f64::INFINITY)));
    }

    #[test]
    fn zoom_stops_at_the_limits() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        for _ in 0..100 {
            n.input(&b, Input::Lines { x: 0.0, y: 3.0 });
        }
        assert_eq!(n.view().unwrap().spacing, 128 * SUBPIXEL);
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        for _ in 0..100 {
            n.input(&b, Input::Lines { x: 0.0, y: -3.0 });
        }
        // 1000 Kerzen auf 1200 px: alle passen ab 1,2 px je Kerze.
        let v = *n.view().unwrap();
        assert_eq!(i128::from(v.spacing), 1200 * SUB / 1000);
        assert!(!n.input(&b, Input::Pinch(-1.0)));
        // Dann passen alle Kerzen in die Fläche, bis auf die Lage der
        // ersten: Anker war die letzte Spalte.
        assert!(v.drawn_range(b.len()).len() >= 999);
    }

    #[test]
    fn few_bars_keep_the_start_view_and_move_only_back() {
        let b = bars(10);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        // Startansicht: rechts ausgerichtet, die erste Kerze weit rechts der Mitte.
        let (first, last) = ends(&v0, 10);
        assert!(first > 600 * SUB);
        assert_eq!(last, 1200 * SUB - 8 * SUB);
        // Weiter nach rechts geht nicht; nach links und wieder zurück.
        assert!(!n.input(&b, Input::Pixels { x: 50.0, y: 0.0 }));
        assert!(n.input(&b, Input::Pixels { x: -50.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).0, first - 50 * SUB);
        assert!(n.input(&b, Input::Pixels { x: 80.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).0, first);
        // Nach links höchstens, bis die letzte Kerze in der Mitte steht.
        assert!(n.input(&b, Input::Pixels { x: -5000.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).1, 600 * SUB);
        // Herauszoomen ist nur bis zum Startabstand möglich.
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: -1.0 }));
    }

    #[test]
    fn empty_series_or_plot_ignore_input() {
        let (mut n, _) = nav(&[], 1200, 2.0);
        assert!(!n.input(&[], Input::Lines { x: 1.0, y: 1.0 }));
        let b = bars(10);
        let mut n = Navigator::new(0.01);
        // vor dem ersten Layout
        assert!(!n.input(&b, Input::Pixels { x: 1.0, y: 1.0 }));
        n.layout(&b, plot(0, 0), 2.0);
        assert!(!n.input(&b, Input::Pixels { x: 1.0, y: 1.0 }));
    }

    #[test]
    fn resize_keeps_the_right_edge() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        let v1 = n.layout(&b, plot(800, 600), 2.0);
        assert_eq!(v1.spacing, v0.spacing);
        assert_eq!(center_of(&v1, 999), 800 * SUB - 8 * SUB);
        // gleiche Fläche: unverändert
        assert_eq!(n.layout(&b, plot(800, 600), 2.0), v1);
    }

    #[test]
    fn scale_change_scales_spacing_and_keeps_the_right_edge() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 2400, 2.0);
        n.input(&b, Input::Pixels { x: -160.0, y: 0.0 });
        // letzte Kerze 160 px + halber Platz vor dem rechten Rand
        assert_eq!(center_of(n.view().unwrap(), 999), (2400 - 8 - 160) * SUB);
        let v = n.layout(&b, plot(1800, 600), 1.5);
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(center_of(&v, 999), (1800 - 6 - 120) * SUB);
    }

    fn input_strategy() -> impl Strategy<Value = Input> {
        prop_oneof![
            (-5.0f64..5.0, -3.0f64..3.0).prop_map(|(x, y)| Input::Lines { x, y }),
            (-3000.0f64..3000.0, -800.0f64..800.0).prop_map(|(x, y)| Input::Pixels { x, y }),
            (-2.0f64..2.0).prop_map(Input::Pinch),
            (-50.0f64..2500.0, 0.0f64..600.0).prop_map(|(x, y)| Input::CursorMoved { x, y }),
            Just(Input::CursorLeft),
            Just(Input::Press),
            Just(Input::Release),
        ]
    }

    proptest! {
        /// Ohne Eingriff der Grenzen bleibt die Kerze unter der Maus dieselbe,
        /// und ihr Abstand zur Maus wächst mit dem Abstand je Kerze.
        #[test]
        fn zoom_keeps_the_bar_under_the_cursor(
            len in 1usize..5000,
            w in 50u32..3000,
            scale in prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            pan in -2000.0f64..2000.0,
            x_frac in 0.0f64..1.0,
            factor in 0.2f64..5.0,
        ) {
            let b = bars(len);
            let (mut n, _) = nav(&b, w, scale);
            n.input(&b, Input::Pixels { x: pan, y: 0.0 });
            let x = x_frac * f64::from(w);
            n.input(&b, Input::CursorMoved { x, y: 1.0 });
            let v0 = *n.view().unwrap();
            let m = ((x * SUBPIXEL as f64).round() as i128).min(i128::from(w) * SUB - 1);
            let (k, o) = under(&v0, m);
            let changed = n.input(&b, Input::Pinch(factor.ln()));
            let v1 = *n.view().unwrap();
            prop_assert_eq!(changed, v1.spacing != v0.spacing);
            let (lo, hi) = spacing_limits(v0.plot, scale, len);
            prop_assert!(v1.spacing >= lo.min(v0.spacing) && v1.spacing <= hi.max(v0.spacing));
            let (s, s2) = (i128::from(v0.spacing), i128::from(v1.spacing));
            let expected = m - floor_div(o * s2, s).clamp(-(s2 / 2), s2 - s2 / 2 - 1);
            let (first, last) = ends(&v1, len);
            let (max_first, min_last) = bounds(&v1, len);
            let free = center_of(&v1, k) == expected;
            // Entweder sitzt k wie erwartet, oder eine Grenze hat geschoben.
            prop_assert!(free || first == max_first || last == min_last);
            if free {
                prop_assert_eq!(under(&v1, m).0, k);
            }
        }

        /// Hin und zurück verschieben ergibt genau die Ausgangsansicht,
        /// solange keine Grenze eingreift.
        #[test]
        fn pan_there_and_back_is_exact(
            len in 1usize..5000,
            w in 50u32..3000,
            dx in -500.0f64..500.0,
        ) {
            let b = bars(len);
            let (mut n, v0) = nav(&b, w, 2.0);
            n.input(&b, Input::Pixels { x: dx, y: 0.0 });
            let v1 = *n.view().unwrap();
            let shift = (dx * SUBPIXEL as f64).round() as i128;
            if ends(&v1, len).0 == ends(&v0, len).0 + shift {
                n.input(&b, Input::Pixels { x: -dx, y: 0.0 });
                prop_assert_eq!(*n.view().unwrap(), v0);
            }
        }

        /// Hinein- und wieder herauszoomen trifft den Abstand bis auf ein
        /// Teilpixel, und die Kerze unter der Maus bleibt dieselbe.
        #[test]
        fn zoom_there_and_back(
            w in 200u32..3000,
            x_frac in 0.0f64..1.0,
            d in 0.01f64..0.7,
        ) {
            let len = 100_000;
            let b = bars(len);
            let (mut n, _) = nav(&b, w, 2.0);
            let x = x_frac * f64::from(w);
            n.input(&b, Input::CursorMoved { x, y: 1.0 });
            // erst heraus, damit links und rechts Kerzen liegen
            n.input(&b, Input::Pinch(-1.0));
            n.input(&b, Input::Pixels { x: f64::from(w) / 3.0, y: 0.0 });
            let v0 = *n.view().unwrap();
            let m = (x * SUBPIXEL as f64).round() as i128;
            n.input(&b, Input::Pinch(d));
            n.input(&b, Input::Pinch(-d));
            let v2 = *n.view().unwrap();
            prop_assert!((v2.spacing - v0.spacing).abs() <= 1);
            prop_assert_eq!(under(&v2, m).0, under(&v0, m).0);
        }

        /// Nach jeder Eingabefolge: Grenzen eingehalten, Abstand in den
        /// Grenzen, Preisbereich endlich und echt positiv, Anker kanonisch.
        #[test]
        fn any_input_sequence_stays_inside(
            len in 1usize..3000,
            w in 1u32..2600,
            scale in prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            inputs in proptest::collection::vec(input_strategy(), 0..40),
        ) {
            let b = bars(len);
            let (mut n, v0) = nav(&b, w, scale);
            let (lo, hi) = spacing_limits(v0.plot, scale, len);
            for input in std::iter::once(Input::Release).chain(inputs) {
                n.input(&b, input);
                let v = *n.view().unwrap();
                let (first, last) = ends(&v, len);
                let (max_first, min_last) = bounds(&v, len);
                prop_assert!(first <= max_first, "erste {first} > {max_first}");
                prop_assert!(last >= min_last, "letzte {last} < {min_last}");
                prop_assert!(v.spacing >= lo.min(v0.spacing) && v.spacing <= hi.max(v0.spacing));
                prop_assert!(v.price_lo.is_finite() && v.price_hi.is_finite() && v.price_lo < v.price_hi);
                prop_assert!((0..i128::from(v.spacing)).contains(&i128::from(v.anchor_center)));
            }
        }
    }
}
