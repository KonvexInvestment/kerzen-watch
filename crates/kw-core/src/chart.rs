//! Aufteilung des Fensters und Bild mit Achsen und Fadenkreuz (Plan S4).
//!
//! ```text
//! ┌────────────────────────────┬────────┐
//! │ Fläche (Kerzen)            │ Preis- │
//! │  O … H … L … C …           │ achse  │
//! ├────────────────────────────┼────────┤
//! │ Zeitachse                  │        │
//! └────────────────────────────┴────────┘
//! ```
//!
//! Die Preisachse ist so breit wie der längste Preis, der in dieser Reihe
//! vorkommen kann ([`price_chars`]); sie springt also beim Verschieben nicht.
//! Die Zeitachse ist eine Textzeile hoch. Beide Trennlinien sind 1 px
//! breit. Ist das Fenster kleiner als die Achsen, ist die Fläche leer, und
//! es wird nichts gezeichnet.

use crate::bar::Bar;
use crate::crosshair::{self, legend, price_text};
use crate::decimal::{MAX_DECIMALS, Tick, format_fixed};
use crate::geometry::{self, Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_axis::price_axis;
use crate::text::TextMetrics;
use crate::time_axis::TimeIndex;
use crate::view::{PRICE_PADDING, PlotRect, Viewport};

/// Innenabstand der Achsen und Kästen in logischen Pixeln.
pub const PAD_X_LOGICAL: f64 = 8.0;
pub const PAD_Y_LOGICAL: f64 = 4.0;

/// Höchstens so viele Zeichen breit wird die Preisachse.
pub const MAX_PRICE_CHARS: usize = 24;

/// Aufteilung eines Fensters von `width × height` physischen Pixeln.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartLayout {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Fläche der Kerzen, links oben im Fenster.
    pub plot: PlotRect,
    /// Höhe eines Textkastens.
    pub box_h: u32,
    pub pad_x: u32,
    pub pad_y: u32,
}

impl ChartLayout {
    /// Aufteilung für ein Fenster; die Skalierung wird wie im Navigator
    /// begrenzt.
    pub fn new(
        width: u32,
        height: u32,
        scale: f64,
        metrics: TextMetrics,
        price_chars: usize,
    ) -> ChartLayout {
        let scale = normalize_scale(scale);
        let box_h = metrics.box_height(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as u32;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as u32;
        let text_w =
            (price_chars.min(MAX_PRICE_CHARS) as f64 * metrics.advance * scale).ceil() as u32;
        let axis_w = text_w.saturating_add(2 * pad_x + 1);
        let axis_h = box_h.saturating_add(2 * pad_y + 1);
        ChartLayout {
            width,
            height,
            scale,
            plot: PlotRect {
                x0: 0,
                y0: 0,
                width: width.saturating_sub(axis_w),
                height: height.saturating_sub(axis_h),
            },
            box_h,
            pad_x,
            pad_y,
        }
    }
}

/// Zeichen des längsten Preises, der in dieser Reihe an der Achse stehen
/// kann: Beträge bis zum größten Preis plus Spanne und Rand, mit den
/// Stellen des Ticks, dazu ein Minus, wenn die Achse unter 0 reichen kann.
/// Höchstens [`MAX_PRICE_CHARS`].
pub fn price_chars(bars: &[Bar], tick: Option<Tick>) -> usize {
    let decimals = tick.map_or(MAX_DECIMALS, |t| t.decimals);
    let (lo, hi) = bars
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
            (lo.min(b.low), hi.max(b.high))
        });
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (0.0, 1.0) };
    let tick_f = tick.map_or(0.0, |t| {
        format!("{}e-{}", t.units, t.decimals)
            .parse()
            .unwrap_or(0.0)
    });
    // Weiteste Ausdehnung einer Ansicht: Spanne mit Rand oder 4 Ticks.
    let reach = (hi - lo) * (1.0 + 2.0 * PRICE_PADDING) + 4.0 * tick_f + 1.0;
    let top = (hi.abs().max(lo.abs()) + reach).min(f64::MAX);
    let mut chars = format_fixed(top.trunc(), decimals).len();
    if lo - reach < 0.0 {
        chars += 1;
    }
    chars.min(MAX_PRICE_CHARS)
}

/// Was neben den Kerzen zum Bild gehört.
#[derive(Debug, Clone, Copy)]
pub struct Decor<'a> {
    pub index: &'a TimeIndex,
    pub tick: Option<Tick>,
    pub metrics: TextMetrics,
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

fn label(text: String, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
        text,
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

/// Bild eines Fensters: Kerzen der Ansicht, Achsen und, wenn die Maus über
/// der Fläche steht, das Fadenkreuz. `view` gehört zu `layout.plot`.
pub fn chart_scene(
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    decor: Decor<'_>,
    cursor: Option<(f64, f64)>,
) -> Scene {
    let mut scene = geometry::scene(bars, view);
    let p = layout.plot;
    if !p.is_drawable() || view.plot != p {
        return scene;
    }
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (w, h) = (i64::from(layout.width), i64::from(layout.height));
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let box_h = i64::from(layout.box_h);
    let scale = layout.scale;
    let metrics = decor.metrics;
    let price_clip = PlotRect {
        x0: p.width as i32 + 1,
        y0: 0,
        width: (w - pw - 1).max(0) as u32,
        height: p.height,
    };
    let time_clip = PlotRect {
        x0: 0,
        y0: p.height as i32 + 1,
        width: layout.width,
        height: (h - ph - 1).max(0) as u32,
    };
    // Trennlinien.
    scene.overlays.extend(overlay(pw, 0, 1, h, Ink::Axis));
    scene.overlays.extend(overlay(0, ph, w, 1, Ink::Axis));

    let axis = price_axis(view, decor.tick, layout.box_h);
    let price_x = pw + 1 + pad_x;
    let time_y = ph + 1 + pad_y;
    let mut prices: Vec<(i64, Label)> = axis
        .labels
        .into_iter()
        .filter_map(|l| {
            let top = l.top;
            label(l.text, price_x, top, TextStyle::Normal, price_clip).map(|lab| (top, lab))
        })
        .collect();
    let mut times: Vec<(i64, i64, Label)> = decor
        .index
        .labels(view, metrics, scale, w)
        .into_iter()
        .filter_map(|l| {
            let style = if l.strong {
                TextStyle::Strong
            } else {
                TextStyle::Normal
            };
            let (left, right) = (l.left, l.left + i64::from(l.width));
            label(l.text, l.left, time_y, style, time_clip).map(|lab| (left, right, lab))
        })
        .collect();

    if let Some(c) = crosshair::crosshair(bars, view, cursor) {
        let cx = c.column.x - i64::from(p.x0);
        scene.overlays.extend(overlay(cx, 0, 1, ph, Ink::Crosshair));
        scene
            .overlays
            .extend(overlay(0, c.row, pw, 1, Ink::Crosshair));

        // Preis an der Maus im Kasten auf der Preisachse.
        let top = (c.row - (box_h - 1) / 2).clamp(0, (ph - box_h).max(0));
        scene
            .overlays
            .extend(overlay(pw + 1, top, w - pw - 1, box_h, Ink::LabelBack));
        let text = price_text(c.price, axis.decimals);
        scene
            .labels
            .extend(label(text, price_x, top, TextStyle::Crosshair, price_clip));
        // Achsenbeschriftungen weichen dem Kasten samt Rand.
        prices.retain(|(t, _)| *t + box_h + pad_y <= top || *t >= top + box_h + pad_y);

        // Zeit der Spalte im Kasten auf der Zeitachse.
        let text = decor
            .index
            .crosshair_text(bars, c.column.first, c.column.last);
        let box_w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
        let left =
            ((cx as f64 + 0.5 - box_w as f64 / 2.0).round() as i64).clamp(0, (w - box_w).max(0));
        scene
            .overlays
            .extend(overlay(left, ph + 1, box_w, h - ph - 1, Ink::LabelBack));
        scene.labels.extend(label(
            text,
            left + pad_x,
            time_y,
            TextStyle::Crosshair,
            time_clip,
        ));
        times.retain(|(l, r, _)| *r + pad_x <= left || *l >= left + box_w + pad_x);

        // Werte links oben in der Fläche.
        let text = legend(&c.column, decor.tick);
        let legend_w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
        scene.overlays.extend(overlay(
            0,
            0,
            legend_w.min(pw),
            (box_h + 2 * pad_y).min(ph),
            Ink::LabelBack,
        ));
        scene
            .labels
            .extend(label(text, pad_x, pad_y, TextStyle::Crosshair, p));
    }
    // Achsentext vor dem Text des Fadenkreuzes, damit dessen Kästen oben liegen.
    let mut labels: Vec<Label> = prices.into_iter().map(|(_, l)| l).collect();
    labels.extend(times.into_iter().map(|(_, _, l)| l));
    labels.append(&mut scene.labels);
    scene.labels = labels;
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Navigator;
    use jiff::tz::TimeZone;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 4000.0 + ((i * 7) % 40) as f64 * 0.25;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p + 0.5,
                }
            })
            .collect()
    }

    fn overlaps(a: &Label, b: &Label, metrics: TextMetrics, scale: f64, box_h: i32) -> bool {
        let aw = metrics.box_width(&a.text, scale) as i32;
        let bw = metrics.box_width(&b.text, scale) as i32;
        a.left < b.left + bw
            && b.left < a.left + aw
            && a.top < b.top + box_h
            && b.top < a.top + box_h
    }

    #[test]
    fn layout_reserves_the_axes() {
        let l = ChartLayout::new(1000, 600, 2.0, METRICS, 7);
        assert_eq!(l.box_h, 32);
        // 7 · 7,8 · 2 = 109,2 → 110, dazu 2 · 16 Rand und 1 px Linie.
        assert_eq!(l.plot.width, 1000 - 143);
        assert_eq!(l.plot.height, 600 - (32 + 16 + 1));
        let tiny = ChartLayout::new(50, 20, 2.0, METRICS, 7);
        assert!(tiny.plot.is_empty());
    }

    #[test]
    fn price_width_covers_every_view() {
        let tick = Tick::of(0.25);
        // 4000 … 4011: 4 Stellen vorne, mit Spanne sicher 4, dazu ,00.
        assert_eq!(price_chars(&bars(100), tick), 7);
        let tiny = [Bar {
            time: 0,
            open: 0.01,
            high: 0.01,
            low: 0.01,
            close: 0.01,
        }];
        // Kann unter 0 reichen: Minus.
        assert_eq!(price_chars(&tiny, Tick::of(0.01)), 5);
        // Ohne Kerzen 0 bis 1, mit Reserve nach unten: „-3.00“.
        assert_eq!(price_chars(&[], Tick::of(0.01)), 5);
        let huge = [Bar {
            time: 0,
            open: 1e300,
            high: 1e300,
            low: 1e300,
            close: 1e300,
        }];
        assert_eq!(price_chars(&huge, Tick::of(0.01)), MAX_PRICE_CHARS);
    }

    #[test]
    fn scene_has_axes_and_a_crosshair_without_overlap() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        for scale in [1.5, 2.0] {
            let layout = ChartLayout::new(1800, 1050, scale, METRICS, price_chars(&data, tick));
            let mut nav = Navigator::new(0.25);
            let view = nav.layout(&data, layout.plot, scale);
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
            };
            let idle = chart_scene(&data, &view, &layout, decor, None);
            assert!(idle.labels.iter().all(|l| l.style != TextStyle::Crosshair));
            assert_eq!(idle.overlays.len(), 2);
            assert!(idle.labels.len() > 4);
            let x = f64::from(layout.plot.width) / 2.0;
            let y = f64::from(layout.plot.height) / 3.0;
            let scene = chart_scene(&data, &view, &layout, decor, Some((x, y)));
            let cross: Vec<&Label> = scene
                .labels
                .iter()
                .filter(|l| l.style == TextStyle::Crosshair)
                .collect();
            assert_eq!(cross.len(), 3);
            assert!(cross[2].text.starts_with("O "));
            assert_eq!(
                scene
                    .overlays
                    .iter()
                    .filter(|o| o.ink == Ink::Crosshair)
                    .count(),
                2
            );
            let box_h = layout.box_h as i32;
            for (i, a) in scene.labels.iter().enumerate() {
                for b in &scene.labels[i + 1..] {
                    if a.clip == b.clip {
                        assert!(!overlaps(a, b, METRICS, scale, box_h), "{a:?} / {b:?}");
                    }
                }
            }
            // Maus über der Achse: kein Fadenkreuz.
            let off = chart_scene(
                &data,
                &view,
                &layout,
                decor,
                Some((f64::from(layout.plot.width) + 5.0, y)),
            );
            assert_eq!(off.overlays.len(), 2);
        }
    }
}
