//! Aufteilung des Fensters und Bild mit Achsen und Fadenkreuz (Plan S4).
//!
//! ```text
//! ┌────────────────────────────┬────────┐
//! │ Fläche (Kerzen)            │ Preis- │
//! │  O … H … L … C …           │ achse  │
//! ├────────────────────────────┴────────┤
//! │ Zeitachse                           │
//! └─────────────────────────────────────┘
//! ```
//!
//! Die Preisachse ist so breit wie der längste Preis, der in dieser Reihe
//! vorkommen kann ([`price_chars`]); sie springt also beim Verschieben nicht.
//! Die Zeitachse ist eine Textzeile hoch und reicht unter der Preisachse
//! bis zum rechten Rand. Beide Trennlinien sind 1 px breit; die senkrechte
//! endet an der Zeitachse. Ist das Fenster kleiner als die Achsen, ist die
//! Fläche leer, und es wird nichts gezeichnet.
//!
//! Die Texte des Fadenkreuzes bleiben vollständig: Passen die Werte nicht
//! in eine Zeile über der Fläche, stehen sie in zwei oder vier Zeilen;
//! passt die Zeit nicht in die Breite des Fensters, steht sie in zwei
//! Zeilen, und ihr Kasten wächst nach oben über die Fläche. Ab der
//! Mindestgröße [`min_window_logical`] passt so jeder Text in seinen
//! Ausschnitt (Codex S4 R1).

use crate::bar::Bar;
use crate::crosshair::{self, PriceStats, legend_parts, price_text};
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

/// Höchstens so viele Zeichen breit wird die Preisachse. Reihen mit
/// längeren Preisen weist die Prüfung beim Laden ab.
pub const MAX_PRICE_CHARS: usize = 24;

/// Untergrenze der Fenstergröße in logischen Pixeln.
pub const MIN_WINDOW_LOGICAL: (f64, f64) = (360.0, 240.0);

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
/// kann, mit den Stellen des Ticks. Die Ansicht reicht nach
/// [`Viewport::fit_prices`] höchstens um den Rand der ganzen Spanne und
/// zwei Ticks über die Kerzen hinaus; ein Minus zählt nur, wenn sie so
/// unter 0 reichen kann (Codex S4 R2). Nicht begrenzt; mehr als
/// [`MAX_PRICE_CHARS`] weist die Prüfung beim Laden ab.
pub fn price_chars(bars: &[Bar], tick: Option<Tick>) -> usize {
    price_chars_of(&PriceStats::of(bars, tick), tick)
}

/// Wie [`price_chars`], aus den Kennzahlen der Reihe.
pub fn price_chars_of(stats: &PriceStats, tick: Option<Tick>) -> usize {
    let decimals = tick.map_or(MAX_DECIMALS, |t| t.decimals());
    let (lo, hi) = stats.range().unwrap_or((0.0, 1.0));
    let tick_f = tick.map_or(0.0, |t| t.value());
    // Rand wie in `fit_prices`; dazu 4 statt 2 Ticks und ein relativer
    // Spielraum weit über jedem Rundungsfehler.
    let pad = (hi / 2.0 - lo / 2.0) * (2.0 * PRICE_PADDING);
    let slack = 4.0 * tick_f + hi.abs().max(lo.abs()) * 1e-12;
    let (lowest, highest) = (lo - pad - slack, hi + pad + slack);
    // Jeder Wert der Ansicht liegt zwischen beiden Enden; sein Text ist
    // höchstens so lang wie der längere der beiden, je mit Vorzeichen
    // (Codex S4 R3).
    let chars =
        |x: f64| format_fixed(x.abs().min(f64::MAX).trunc(), decimals).len() + usize::from(x < 0.0);
    chars(lowest).max(chars(highest))
}

/// Kleinste Fenstergröße in logischen Pixeln, bei der jeder Text des
/// Fadenkreuzes ganz in seinen Ausschnitt passt: Preisachse und vier
/// Zeilen Werte nebeneinander, zwei Zeilen Zeit in der Breite, Zeitachse,
/// vier Zeilen Werte und eine weitere Zeile Zeit übereinander. Dazu
/// Spielraum für das Runden auf physische Pixel; mindestens
/// [`MIN_WINDOW_LOGICAL`].
pub fn min_window_logical(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    const SLACK: f64 = 4.0;
    let (adv, line) = (metrics.advance, metrics.line_height);
    let axis_w = price_chars.min(MAX_PRICE_CHARS) as f64 * adv + 2.0 * PAD_X_LOGICAL + 1.0;
    let legend_w = legend_part_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let time_w = time_line_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let w = (axis_w + legend_w).max(time_w) + SLACK;
    let axis_h = line + 2.0 * PAD_Y_LOGICAL + 1.0;
    let h = axis_h + 4.0 * line + 2.0 * PAD_Y_LOGICAL + line + SLACK;
    (w.max(MIN_WINDOW_LOGICAL.0), h.max(MIN_WINDOW_LOGICAL.1))
}

/// Was neben den Kerzen zum Bild gehört.
#[derive(Debug, Clone, Copy)]
pub struct Decor<'a> {
    pub index: &'a TimeIndex,
    pub tick: Option<Tick>,
    pub metrics: TextMetrics,
    /// Zustand der Live-Verbindung, wenn er nicht „live“ ist (Plan S5.3):
    /// ohne Kerzen statt [`EMPTY_HINT`](crate::geometry::EMPTY_HINT) in der
    /// Mitte, mit Kerzen in einem Kasten oben rechts in der Fläche.
    pub status: Option<&'a str>,
    /// Lücken der Reihe: Zeiten der ersten Kerze nach einem Ausfall
    /// ([`LiveSeries::gaps`](crate::LiveSeries::gaps)), aufsteigend; je eine
    /// senkrechte Linie in Achsenfarbe vor dieser Kerze.
    pub gaps: &'a [i64],
    /// Oben in der Fläche belegt (Leiste der Kerzengrößen,
    /// [`crate::toolbar`]), physisch: Werte des Fadenkreuzes und Zustand
    /// stehen darunter.
    pub top: i64,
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

/// Ausschnitt aus Werten, die schon in `i32` bzw. `u32` liegen.
fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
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
    if let (Some(hint), Some(status)) = (scene.hint.as_mut(), decor.status) {
        hint.text = status.to_owned();
    }
    let p = layout.plot;
    // Fenster über i32::MAX Pixel gibt es nicht; so passt jede Rechnung
    // unten in i64 und jedes Ergebnis wieder in i32 (Codex S4 R1).
    let fits_i32 = i32::try_from(layout.width).is_ok() && i32::try_from(layout.height).is_ok();
    if !p.is_drawable() || view.plot != p || !fits_i32 {
        return scene;
    }
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (w, h) = (i64::from(layout.width), i64::from(layout.height));
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let box_h = i64::from(layout.box_h);
    let scale = layout.scale;
    let metrics = decor.metrics;
    let width_of = |text: &str| i64::from(metrics.box_width(text, scale));
    let price_clip = area(pw + 1, 0, w - pw - 1, ph);
    let time_clip = area(0, ph + 1, w, h - ph - 1);
    // Trennlinien; die senkrechte endet an der Zeitachse.
    scene.overlays.extend(overlay(pw, 0, 1, ph, Ink::Axis));
    scene.overlays.extend(overlay(0, ph, w, 1, Ink::Axis));
    // Lücken: Linie mittig zwischen der Kerze davor und der danach, unter
    // den Kerzen; bei einem Pixel je Kerze fiele sie sonst auf eine Kerze.
    for &gap in decor.gaps {
        let i = bars.partition_point(|b| b.time < gap);
        if i == 0 || i >= bars.len() || bars[i].time != gap {
            continue;
        }
        let x = (view.local_column(i - 1) + view.local_column(i)).div_euclid(2);
        if (0..i128::from(pw)).contains(&x) {
            scene
                .underlays
                .extend(overlay(x as i64, 0, 1, ph, Ink::Axis));
        }
    }
    let mut legend_right = 0;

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

        // Zeit der Spalte im Kasten auf der Zeitachse; passt sie nicht in
        // die Breite des Fensters, in zwei Zeilen nach oben über die Fläche.
        let (first, last) = (c.column.first, c.column.last);
        let one = decor.index.crosshair_text(bars, first, last);
        let lines: Vec<String> = if width_of(&one) + 2 * pad_x <= w {
            vec![one]
        } else {
            decor.index.crosshair_lines(bars, first, last)
        };
        let box_w = lines.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad_x;
        let box_top = (h - lines.len() as i64 * box_h - 2 * pad_y).max(0);
        let left =
            ((cx as f64 + 0.5 - box_w as f64 / 2.0).round() as i64).clamp(0, (w - box_w).max(0));
        scene
            .overlays
            .extend(overlay(left, box_top, box_w, h - box_top, Ink::LabelBack));
        let clip = area(0, box_top, w, h - box_top);
        for (k, text) in lines.into_iter().enumerate() {
            let top = box_top + pad_y + k as i64 * box_h;
            scene
                .labels
                .extend(label(text, left + pad_x, top, TextStyle::Crosshair, clip));
        }
        times.retain(|(l, r, _)| *r + pad_x <= left || *l >= left + box_w + pad_x);
        // Reicht ein zweizeiliger Kasten in die Preisachse, endet die Achse
        // für Beschriftung und Preiskasten über ihm (Codex S4 R2).
        let gutter_end = if left + box_w > pw + 1 {
            box_top.min(ph)
        } else {
            ph
        };
        if gutter_end < ph {
            prices.retain(|(t, _)| *t + box_h + pad_y <= gutter_end);
        }

        // Preis an der Maus im Kasten auf der Preisachse, nie unter die
        // Fläche oder in den Zeitkasten hinein.
        let top = (c.row - (box_h - 1) / 2).clamp(0, (gutter_end - box_h).max(0));
        scene.overlays.extend(overlay(
            pw + 1,
            top,
            w - pw - 1,
            box_h.min(gutter_end - top),
            Ink::LabelBack,
        ));
        let text = price_text(c.price, axis.decimals);
        scene
            .labels
            .extend(label(text, price_x, top, TextStyle::Crosshair, price_clip));
        // Achsenbeschriftungen weichen dem Kasten samt Rand.
        prices.retain(|(t, _)| *t + box_h + pad_y <= top || *t >= top + box_h + pad_y);

        // Werte links oben in der Fläche: so wenige Zeilen wie möglich,
        // eine, zwei oder vier.
        let parts = legend_parts(&c.column, decor.tick);
        let avail = pw - 2 * pad_x;
        let lines = [
            vec![parts.join("  ")],
            vec![
                format!("{}  {}", parts[0], parts[1]),
                format!("{}  {}", parts[2], parts[3]),
            ],
        ]
        .into_iter()
        .find(|ls| ls.iter().all(|t| width_of(t) <= avail))
        .unwrap_or_else(|| parts.to_vec());
        let legend_w = lines.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad_x;
        let legend_h = lines.len() as i64 * box_h + 2 * pad_y;
        legend_right = legend_w.min(pw);
        scene.overlays.extend(overlay(
            0,
            decor.top,
            legend_w.min(pw),
            legend_h.min(ph - decor.top),
            Ink::LabelBack,
        ));
        for (k, text) in lines.into_iter().enumerate() {
            let top = decor.top + pad_y + k as i64 * box_h;
            scene
                .labels
                .extend(label(text, pad_x, top, TextStyle::Crosshair, p));
        }
    }
    // Zustand oben rechts in der Fläche; ausgelassen, wenn er nicht in die
    // Fläche passt oder die Werte des Fadenkreuzes verdecken würde. Er
    // steht dann nur im Fenstertitel.
    if let Some(status) = decor.status.filter(|_| !bars.is_empty()) {
        let box_w = width_of(status) + 2 * pad_x;
        let left = pw - box_w;
        let height = box_h + 2 * pad_y;
        if left >= legend_right && decor.top + height <= ph {
            scene
                .overlays
                .extend(overlay(left, decor.top, box_w, height, Ink::LabelBack));
            scene.labels.extend(label(
                status.to_owned(),
                left + pad_x,
                decor.top + pad_y,
                TextStyle::Crosshair,
                p,
            ));
        }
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
    use crate::nav::{Input, Navigator};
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
        // Ohne Kerzen 0 bis 1, mit Rand nach unten: „-0.09“.
        assert_eq!(price_chars(&[], Tick::of(0.01)), 5);
        // Codex S4 R2: 1 000 000 bis 2 000 000 mit Tick 1e-16 bleibt über 0
        // und braucht 24 Zeichen („2050000.0000000000000000“), kein Minus.
        let wide = [1_000_000.0, 2_000_000.0].map(|p| Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
        });
        assert_eq!(price_chars(&wide, Tick::of(1e-16)), 24);
        // Codex S4 R3: 1 bis 2 000 000 reicht unter 0 („-99999.…“, 23
        // Zeichen), das obere Ende braucht 24; nicht 25.
        for part in [&wide[..], &wide[..1], &wide[1..]] {
            let (lo, hi) = view_range(part, 1e-16);
            assert!(lo > 0.0);
            assert!(format_fixed(hi.trunc(), 16).len() <= 24);
        }
        let wider = [1.0, 2_000_000.0].map(|p| Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
        });
        assert_eq!(price_chars(&wider, Tick::of(1e-16)), 24);
        let huge = [Bar {
            time: 0,
            open: 1e300,
            high: 1e300,
            low: 1e300,
            close: 1e300,
        }];
        assert!(price_chars(&huge, Tick::of(0.01)) > MAX_PRICE_CHARS);
    }

    /// Preisbereich der Ansicht über genau diese Kerzen.
    fn view_range(visible: &[Bar], tick: f64) -> (f64, f64) {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 100,
            height: 100,
        };
        let mut v = Viewport::with_left_edge(0.0, 8.0, 0.0, 1.0, plot, 1.0);
        v.fit_prices(visible, tick);
        (v.price_lo, v.price_hi)
    }

    proptest::proptest! {
        /// Jede Ansicht über einen Teil der Reihe hat Endpunkte, deren Text
        /// (mit Minus) in `price_chars` passt (Codex S4 R2).
        #[test]
        fn price_chars_covers_every_view(
            lo in -1e7f64..1e9,
            span_log in -3.0f64..8.0,
            tick_i in 0usize..6,
            n in 1usize..40,
            from in 0usize..40,
            len in 1usize..40,
        ) {
            let tick_f = [0.01, 0.25, 1e-8, 1e-16, 5.0, 0.03125][tick_i];
            let span = 10f64.powf(span_log);
            let data: Vec<Bar> = (0..n)
                .map(|i| {
                    let p = lo + span * ((i * 7919) % n) as f64 / n as f64;
                    Bar { time: i as i64, open: p, high: p, low: p, close: p }
                })
                .collect();
            let tick = Tick::of(tick_f).unwrap();
            let chars = price_chars(&data, Some(tick));
            let from = from.min(n - 1);
            let part = &data[from..(from + len).min(n)];
            let (vlo, vhi) = view_range(part, tick_f);
            for x in [vlo, vhi] {
                let text = format_fixed(x.trunc(), tick.decimals());
                let need = text.trim_start_matches('-').len() + usize::from(x < 0.0);
                proptest::prop_assert!(need <= chars, "{x}: {need} > {chars}");
            }
        }
    }

    /// Kerzen um 98 765 mit vier Stellen, Tick 0,0001.
    fn long_prices(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 98_765.0 + ((i * 7) % 40) as f64 * 0.0125;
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

    /// Codex S4 R1: Ab der Mindestgröße steht jeder Text ganz in seinem
    /// Ausschnitt, auch Werte und Zeitraum des Fadenkreuzes über Mitternacht
    /// bei zusammengefassten Spalten; der Kasten des Preises bleibt in der
    /// Höhe der Fläche.
    #[test]
    fn every_text_fits_its_clip_from_the_minimum_size() {
        let tz = TimeZone::get("America/Chicago").unwrap();
        let mut two_lines = 0;
        for (data, tick_f) in [(bars(3000), 0.25), (long_prices(3000), 0.0001)] {
            let tick = Tick::of(tick_f);
            let index = TimeIndex::new(&data, tz.clone(), 300);
            let pc = price_chars(&data, tick);
            let (wl, hl) = min_window_logical(
                pc,
                crosshair::legend_part_chars(&data, tick),
                index.crosshair_line_chars(),
                METRICS,
            );
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
                status: None,
                gaps: &[],
                top: 0,
            };
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let (wmin, hmin) = ((wl * scale).ceil() as u32, (hl * scale).ceil() as u32);
                for (w, h) in [(wmin, hmin), (wmin + 37, hmin + 11), (1800, 1050)] {
                    let layout = ChartLayout::new(w, h, scale, METRICS, pc);
                    let (pw, ph) = (f64::from(layout.plot.width), f64::from(layout.plot.height));
                    let mut nav = Navigator::new(tick_f);
                    let mut views = vec![nav.layout(&data, layout.plot, scale)];
                    for _ in 0..6 {
                        nav.input(&data, Input::Pinch(-1.0));
                    }
                    views.push(nav.layout(&data, layout.plot, scale));
                    assert!(views[1].spacing_px() < 1.0);
                    let box_h = i64::from(layout.box_h);
                    for view in &views {
                        for k in 0..24 {
                            for y in [0.5, ph / 2.0, ph - 0.5] {
                                let x = (f64::from(k) + 0.5) * pw / 24.0;
                                let scene = chart_scene(&data, view, &layout, decor, Some((x, y)));
                                let cross = scene
                                    .labels
                                    .iter()
                                    .filter(|l| l.style == TextStyle::Crosshair)
                                    .count();
                                assert!(cross >= 3, "{w}×{h} @{scale}: {cross}");
                                for l in &scene.labels {
                                    let width = i64::from(METRICS.box_width(&l.text, scale));
                                    let c = l.clip;
                                    let (left, top) = (i64::from(l.left), i64::from(l.top));
                                    assert!(
                                        left >= i64::from(c.x0)
                                            && left + width <= i64::from(c.x0) + i64::from(c.width)
                                            && top >= i64::from(c.y0)
                                            && top + box_h <= i64::from(c.y0) + i64::from(c.height),
                                        "{w}×{h} @{scale}: {l:?}"
                                    );
                                }
                                for o in &scene.overlays {
                                    if o.x == layout.plot.width as i32 + 1 {
                                        assert!(o.y + o.h as i32 <= layout.plot.height as i32);
                                    }
                                }
                                // Kein Text überdeckt einen anderen, auch über
                                // verschiedene Ausschnitte (Codex S4 R2).
                                let rects: Vec<(i64, i64, i64, i64, &str)> = scene
                                    .labels
                                    .iter()
                                    .map(|l| {
                                        let (x, y) = (i64::from(l.left), i64::from(l.top));
                                        let wd = i64::from(METRICS.box_width(&l.text, scale));
                                        (x, y, x + wd, y + box_h, l.text.as_str())
                                    })
                                    .collect();
                                for (i, a) in rects.iter().enumerate() {
                                    for b in &rects[i + 1..] {
                                        let apart =
                                            a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1;
                                        assert!(
                                            apart,
                                            "{w}×{h} @{scale}, Maus {x},{y}: {a:?} {b:?}"
                                        );
                                    }
                                }
                                // Zeit in zwei Zeilen: Preis, Zeit 2, Werte ≥ 1.
                                if cross >= 4 && y == ph - 0.5 && k == 23 {
                                    let time_lines = scene
                                        .labels
                                        .iter()
                                        .filter(|l| {
                                            l.style == TextStyle::Crosshair
                                                && f64::from(l.clip.y0) > ph / 2.0
                                                && l.clip.x0 == 0
                                        })
                                        .count();
                                    two_lines += usize::from(time_lines == 2);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Der zweizeilige Zeitkasten unten rechts kam vor.
        assert!(two_lines > 0);
    }

    #[test]
    fn the_minimum_window_has_a_floor() {
        assert_eq!(min_window_logical(7, 9, 23, METRICS), MIN_WINDOW_LOGICAL);
        let (w, _) = min_window_logical(24, 30, 23, METRICS);
        assert!(w > MIN_WINDOW_LOGICAL.0);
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
                status: None,
                gaps: &[],
                top: 0,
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

    fn chicago() -> TimeZone {
        TimeZone::get("America/Chicago").unwrap()
    }

    #[test]
    fn a_status_replaces_the_empty_hint() {
        let index = TimeIndex::new(&[], chicago(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&[], layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: Some("lädt"),
            gaps: &[],
            top: 0,
        };
        let scene = chart_scene(&[], &view, &layout, decor, None);
        assert_eq!(scene.hint.map(|h| h.text).as_deref(), Some("lädt"));
        // Ohne Kerzen kein Kasten oben rechts.
        assert!(scene.labels.iter().all(|l| l.text != "lädt"));
        let plain = Decor {
            status: None,
            ..decor
        };
        let scene = chart_scene(&[], &view, &layout, plain, None);
        assert_eq!(
            scene.hint.map(|h| h.text).as_deref(),
            Some(geometry::EMPTY_HINT)
        );
    }

    #[test]
    fn legend_and_status_move_below_the_toolbar() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "lädt";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            top: 40,
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width, f64::from(layout.plot.height));
        let cursor = Some((f64::from(pw) / 2.0, ph / 2.0));
        let scene = chart_scene(&data, &view, &layout, decor, cursor);
        let s = scene.labels.iter().find(|l| l.text == status).unwrap();
        assert_eq!(s.top, 40 + layout.pad_y as i32);
        // Nichts in der Fläche liegt mehr unter der Leiste, außer Linien.
        assert!(
            scene
                .labels
                .iter()
                .filter(|l| l.left < pw as i32)
                .all(|l| l.top >= 40)
        );
        assert!(
            scene
                .overlays
                .iter()
                .filter(|o| o.ink == Ink::LabelBack)
                .all(|o| o.y >= 40)
        );
    }

    #[test]
    fn a_status_box_sits_top_right_and_yields_to_the_legend() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "getrennt, neuer Versuch in 15 s";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            top: 0,
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as f64);
        for cursor in [None, Some((f64::from(pw) / 2.0, ph / 2.0))] {
            let scene = chart_scene(&data, &view, &layout, decor, cursor);
            assert!(scene.hint.is_none());
            let l = scene.labels.iter().find(|l| l.text == status).unwrap();
            let width = METRICS.box_width(status, 2.0) as i32;
            assert_eq!(l.left + width + layout.pad_x as i32, pw);
            assert_eq!(l.top, layout.pad_y as i32);
            assert_eq!(l.style, TextStyle::Crosshair);
            assert!(
                scene
                    .overlays
                    .iter()
                    .any(|o| o.ink == Ink::LabelBack && o.x + o.w as i32 == pw && o.y == 0)
            );
        }
        // Fläche, in die der Kasten allein passt, aber nicht neben die
        // Werte des Fadenkreuzes: mit Fadenkreuz entfällt er.
        let box_w = METRICS.box_width(status, 1.0)
            + 2 * ChartLayout::new(1800, 1050, 1.0, METRICS, pc).pad_x;
        let axis = 1800 - ChartLayout::new(1800, 1050, 1.0, METRICS, pc).plot.width;
        let layout = ChartLayout::new(box_w + 100 + axis, 1050, 1.0, METRICS, pc);
        assert_eq!(layout.plot.width, box_w + 100);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let idle = chart_scene(&data, &view, &layout, decor, None);
        assert!(idle.labels.iter().any(|l| l.text == status));
        let x = f64::from(layout.plot.width) / 2.0;
        let crossed = chart_scene(&data, &view, &layout, decor, Some((x, 5.0)));
        assert!(crossed.labels.iter().any(|l| l.text.starts_with("O ")));
        assert!(crossed.labels.iter().all(|l| l.text != status));
    }

    #[test]
    fn a_gap_gets_a_line_between_its_bars() {
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let gaps = [12_345, data[0].time, data[20].time, data[20].time + 1];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &gaps,
            top: 0,
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let pw = layout.plot.width as i32;
        let lines: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.w == 1 && o.x < pw)
            .collect();
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Axis && o.w == 1 && o.x > 0 && o.x < pw),
            "Lücken liegen unter den Kerzen"
        );
        // Nur die Lücke vor Kerze 20; vor der ersten Kerze und an Zeiten
        // ohne Kerze keine Linie.
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!((lines[0].y, lines[0].h), (0, layout.plot.height));
        let x = i128::from(lines[0].x);
        assert!(view.local_column(19) < x && x < view.local_column(20));
    }
}
