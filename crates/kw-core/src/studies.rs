//! Zeichnen von Volumen und Indikatoren ([`crate::indicators`]), rein.
//!
//! - **Volumen:** halbtransparente Balken im unteren [`VOLUME_SHARE`] der
//!   Kerzenfläche, in der Farbe ihrer Kerze, ohne eigene Achse; der höchste
//!   sichtbare Wert füllt die Höhe. Liegen mehrere Kerzen in einer
//!   Pixelspalte, steht dort die mit dem größten Volumen.
//! - **Im Chart** (SMA, EMA, VWAP, Bollinger): kantengeglättete Linien auf
//!   der Preisskala; Bollinger mit leicht getönter Fläche zwischen den
//!   Bändern. Ohne Wert (NaN) bricht die Linie ab. Bei mehr Kerzen als
//!   Pixelspalten zählt je Spalte die letzte Kerze.
//! - **Unterflächen** ([`ChartLayout::with_panes`]): je Art eine (alle RSI
//!   in einer, alle ATR in einer, [`pane_groups`]), mit eigener Werteachse
//!   rechts: RSI fest 0 bis 100 mit Linien bei 30 und 70, ATR von kleinstem
//!   bis größtem sichtbarem Wert. Steht die Maus dort, zeigt sie eine
//!   waagrechte Linie und den Wert an der Achse.
//! - **Legende:** je Indikator eine Zeile mit Name, Wert an der Spalte des
//!   Fadenkreuzes (sonst der letzten Kerze) und `×` zum Entfernen (eine
//!   Klickfläche, [`TargetTag::RemoveIndicator`]): Volumen und Indikatoren
//!   im Chart unter den Werten des Fadenkreuzes, die der Unterflächen oben
//!   links in ihrer Fläche.
//! - **Farben:** je Indikator außer dem Volumen die nächste Farbe in der
//!   Reihenfolge der Auswahl ([`Ink::Study`]).

use crate::bar::Bar;
use crate::chart::ChartLayout;
use crate::geometry::{
    Direction, Fill, Ink, Label, Overlay, Scene, Stroke, Target, TargetTag, TextStyle,
};
use crate::indicators::{Indicator, Output, Place};
use crate::price_format::PriceFormat;
use crate::text::TextMetrics;
use crate::view::{PlotRect, SUBPIXEL, Viewport};

/// Zahl der Farben für Indikatoren (Palette in `kw-render`).
pub const STUDY_COLORS: u8 = 8;
/// Anteil der Kerzenfläche für das Volumen.
pub const VOLUME_SHARE: f64 = 0.2;
/// Deckkraft der Volumenbalken.
pub const VOLUME_ALPHA: u8 = 0x58;
/// Deckkraft der Fläche zwischen den Bollinger-Bändern.
pub const BAND_ALPHA: u8 = 0x07;
/// Linienstärke der Indikatoren in logischen Pixeln.
pub const LINE_LOGICAL: f64 = 1.5;
/// Werte des RSI mit Hilfslinie.
pub const RSI_GUIDES: [f64; 2] = [70.0, 30.0];
/// Zeichen zum Entfernen eines Indikators in der Legende.
pub const REMOVE_MARK: &str = "×";

/// Werte der Indikatoren eines Charts zum Zeichnen.
#[derive(Debug, Clone, Copy)]
pub struct StudyLayer<'a> {
    /// In der Reihenfolge der Auswahl, gleich lang wie die Reihe.
    pub outputs: &'a [Output],
}

/// Je eine Unterfläche für jede Art mit eigener Fläche (RSI, ATR), in der
/// Reihenfolge, in der die Art zuerst in der Auswahl steht.
pub fn pane_groups(list: &[Indicator]) -> Vec<Indicator> {
    let mut out: Vec<Indicator> = Vec::new();
    for i in list {
        if i.place() == Place::Pane && !out.iter().any(|g| g.same_kind(*i)) {
            out.push(*i);
        }
    }
    out
}

/// Farbe je Ausgabe: Volumen ohne, sonst fortlaufend.
fn colors(outputs: &[Output]) -> Vec<u8> {
    let mut next = 0u8;
    outputs
        .iter()
        .map(|o| {
            if o.indicator == Indicator::Volume {
                0
            } else {
                let c = next;
                next = (next + 1) % STUDY_COLORS;
                c
            }
        })
        .collect()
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

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

/// Indizes, die gezeichnet werden: die sichtbaren und je eine davor und
/// danach, damit Linien bis an den Rand reichen; je Pixelspalte nur die
/// letzte Kerze. Dazu die Spalte (absolut, Mitte des Pixels).
fn sample(view: &Viewport, len: usize) -> Vec<(usize, f64)> {
    let range = view.drawn_range(len);
    if range.is_empty() {
        return Vec::new();
    }
    let from = range.start.saturating_sub(1);
    let to = (range.end + 1).min(len);
    let mut out: Vec<(usize, f64)> = Vec::with_capacity(to - from);
    let mut last_col: Option<i128> = None;
    for i in from..to {
        let col = view.local_column(i);
        let x = f64::from(view.plot.x0) + col as f64 + 0.5;
        if view.spacing < SUBPIXEL && last_col == Some(col) {
            if let Some(last) = out.last_mut() {
                *last = (i, x);
            }
        } else {
            out.push((i, x));
        }
        last_col = Some(col);
    }
    out
}

/// Linie durch die Werte `values` an den Stellen `points`, abgebrochen an
/// NaN; `y_of` bildet einen Wert auf eine Zeile ab.
#[allow(clippy::too_many_arguments)]
fn polyline(
    scene: &mut Scene,
    points: &[(usize, f64)],
    values: &[f64],
    y_of: impl Fn(f64) -> f64,
    width: f32,
    ink: Ink,
    clip: PlotRect,
) {
    let mut prev: Option<(f64, f64)> = None;
    for &(i, x) in points {
        let v = values.get(i).copied().unwrap_or(f64::NAN);
        if !v.is_finite() {
            prev = None;
            continue;
        }
        let y = y_of(v);
        if !y.is_finite() {
            prev = None;
            continue;
        }
        if let Some((px, py)) = prev {
            scene.strokes.push(Stroke {
                x0: px as f32,
                y0: py as f32,
                x1: x as f32,
                y1: y as f32,
                width,
                dash: 0.0,
                gap: 0.0,
                ink,
                alpha: 255,
                clip,
            });
        }
        prev = Some((x, y));
    }
}

fn direction(bar: &Bar) -> Direction {
    if bar.close > bar.open {
        Direction::Up
    } else if bar.close < bar.open {
        Direction::Down
    } else {
        Direction::Flat
    }
}

/// Volumenbalken unten in der Kerzenfläche (unter den Kerzen).
fn draw_volume(scene: &mut Scene, bars: &[Bar], view: &Viewport) {
    let p = view.plot;
    let range = view.drawn_range(bars.len());
    if range.is_empty() {
        return;
    }
    // Je Pixelspalte die Kerze mit dem größten Volumen.
    let mut columns: Vec<(i128, usize)> = Vec::new();
    for i in range {
        let col = view.local_column(i);
        match columns.last_mut() {
            Some((c, best)) if *c == col => {
                if bars[i].volume > bars[*best].volume {
                    *best = i;
                }
            }
            _ => columns.push((col, i)),
        }
    }
    let max = columns
        .iter()
        .map(|&(_, i)| bars[i].volume)
        .fold(0.0, f64::max);
    if !(max > 0.0 && max.is_finite()) {
        return;
    }
    let height = f64::from(p.height) * VOLUME_SHARE;
    let bottom = f64::from(p.y0) + f64::from(p.height);
    let half = view.body_half() as f64;
    for (col, i) in columns {
        let v = bars[i].volume;
        if v <= 0.0 {
            continue;
        }
        let h = (v / max * height).max(1.0);
        let left = f64::from(p.x0) + col as f64 - half;
        let right = f64::from(p.x0) + col as f64 + half + 1.0;
        let top = bottom - h;
        scene.fills.push(Fill {
            points: [
                (left as f32, top as f32),
                (right as f32, top as f32),
                (right as f32, bottom as f32),
                (left as f32, bottom as f32),
            ],
            ink: Ink::Volume(direction(&bars[i])),
            alpha: VOLUME_ALPHA,
            clip: p,
        });
    }
}

/// Volumen und Linien im Chart: Volumen unter die Kerzen, Linien darüber.
pub(crate) fn draw_plot(scene: &mut Scene, bars: &[Bar], view: &Viewport, layer: &StudyLayer<'_>) {
    if layer
        .outputs
        .iter()
        .any(|o| o.indicator == Indicator::Volume)
    {
        draw_volume(scene, bars, view);
    }
    // Ohne Linien im Chart (etwa nur Volumen) keine Abtastung.
    if !layer
        .outputs
        .iter()
        .any(|o| o.indicator.place() == Place::Price)
    {
        return;
    }
    let points = sample(view, bars.len());
    if points.is_empty() {
        return;
    }
    let width = (LINE_LOGICAL * view.scale) as f32;
    let colors = colors(layer.outputs);
    let y_of = |v: f64| view.price_to_y(v);
    for (o, &c) in layer.outputs.iter().zip(&colors) {
        if o.indicator.place() != Place::Price {
            continue;
        }
        let ink = Ink::Study(c);
        if let Indicator::Bollinger(..) = o.indicator
            && o.lines.len() == 3
        {
            band(
                scene,
                &points,
                &o.lines[1],
                &o.lines[2],
                &y_of,
                ink,
                view.plot,
            );
            for (k, line) in o.lines.iter().enumerate() {
                let w = if k == 0 { width } else { width * 0.75 };
                polyline(scene, &points, line, y_of, w, ink, view.plot);
            }
            continue;
        }
        for line in &o.lines {
            polyline(scene, &points, line, y_of, width, ink, view.plot);
        }
    }
}

/// Getönte Fläche zwischen zwei Linien (Bollinger), je Abschnitt ein
/// Viereck.
fn band(
    scene: &mut Scene,
    points: &[(usize, f64)],
    upper: &[f64],
    lower: &[f64],
    y_of: &impl Fn(f64) -> f64,
    ink: Ink,
    clip: PlotRect,
) {
    let at = |i: usize| -> Option<(f64, f64)> {
        let (u, l) = (*upper.get(i)?, *lower.get(i)?);
        let (yu, yl) = (y_of(u), y_of(l));
        (yu.is_finite() && yl.is_finite()).then_some((yu, yl))
    };
    for pair in points.windows(2) {
        let ((i0, x0), (i1, x1)) = (pair[0], pair[1]);
        let (Some((u0, l0)), Some((u1, l1))) = (at(i0), at(i1)) else {
            continue;
        };
        scene.fills.push(Fill {
            points: [
                (x0 as f32, u0 as f32),
                (x1 as f32, u1 as f32),
                (x1 as f32, l1 as f32),
                (x0 as f32, l0 as f32),
            ],
            ink,
            alpha: BAND_ALPHA,
            clip,
        });
    }
}

/// Volumen kurz: `987`, `12.3K`, `4.56M`, `1.2B`.
pub fn volume_text(v: f64) -> String {
    if !v.is_finite() || v < 0.0 {
        return "–".into();
    }
    let (value, unit) = if v >= 1e9 {
        (v / 1e9, "B")
    } else if v >= 1e6 {
        (v / 1e6, "M")
    } else if v >= 1e3 {
        (v / 1e3, "K")
    } else {
        return format!("{}", v.round() as i64);
    };
    let decimals = if value >= 100.0 {
        0
    } else if value >= 10.0 {
        1
    } else {
        2
    };
    format!("{value:.decimals$}{unit}")
}

/// Wert eines Indikators an Kerze `i` als Text; `None` ohne Wert.
fn value_text(
    o: &Output,
    bars: &[Bar],
    span: (usize, usize),
    format: &PriceFormat,
    decimals: usize,
) -> Option<String> {
    let (first, i) = span;
    let at = |k: usize| {
        o.lines
            .get(k)
            .and_then(|l| l.get(i))
            .copied()
            .filter(|v| v.is_finite())
    };
    match o.indicator {
        // Das größte Volumen der Spalte, wie [`draw_volume`] es zeichnet.
        Indicator::Volume => bars
            .get(first.min(i)..=i)
            .map(|b| volume_text(b.iter().map(|b| b.volume).fold(0.0, f64::max))),
        // Gerechnete Preise liegen selten auf einem Tick: bei Anleihen dann
        // dezimal ([`PriceFormat::exact_text`], Codex Indikatoren R1).
        Indicator::Sma(_) | Indicator::Ema(_) | Indicator::Vwap => {
            at(0).map(|v| format.exact_text(v))
        }
        Indicator::Bollinger(..) => {
            let (m, u, l) = (at(0)?, at(1)?, at(2)?);
            Some(format!(
                "{}  {}  {}",
                format.exact_text(m),
                format.exact_text(u),
                format.exact_text(l)
            ))
        }
        Indicator::Rsi(_) => at(0).map(|v| format!("{v:.2}")),
        Indicator::Atr(_) => at(0).map(|v| format!("{v:.decimals$}")),
    }
}

/// Eine Zeile der Legende: Name und Wert in der Farbe des Indikators, dann
/// `×`. Gibt die Breite zurück; ohne Platz nichts.
#[allow(clippy::too_many_arguments)]
fn legend_row(
    scene: &mut Scene,
    k: usize,
    text: String,
    style: TextStyle,
    left: i64,
    top: i64,
    metrics: TextMetrics,
    layout: &ChartLayout,
    clip: PlotRect,
) -> i64 {
    let scale = layout.scale;
    let width_of = |t: &str| i64::from(metrics.box_width(t, scale));
    let gap = width_of(" ");
    let text_w = width_of(&text);
    let mark_w = width_of(REMOVE_MARK);
    let mark_left = left + text_w + gap;
    scene.labels.extend(label(text, left, top, style, clip));
    scene.labels.extend(label(
        REMOVE_MARK.to_owned(),
        mark_left,
        top,
        TextStyle::Normal,
        clip,
    ));
    // Die Klickfläche nur, soweit das × zu sehen ist (Codex Indikatoren R1).
    let pad = i64::from(layout.pad_x) / 2;
    let rect = area(
        mark_left - pad,
        top,
        mark_w + 2 * pad,
        i64::from(layout.box_h),
    );
    if let Some(rect) = intersection(rect, clip)
        && mark_left + mark_w <= i64::from(clip.x0) + i64::from(clip.width)
    {
        scene.targets.push(Target {
            rect,
            tag: TargetTag::RemoveIndicator(k),
        });
    }
    text_w + gap + mark_w
}

/// Schnitt zweier Rechtecke; `None`, wenn er leer ist.
fn intersection(a: PlotRect, b: PlotRect) -> Option<PlotRect> {
    let x0 = i64::from(a.x0).max(i64::from(b.x0));
    let y0 = i64::from(a.y0).max(i64::from(b.y0));
    let x1 = (i64::from(a.x0) + i64::from(a.width)).min(i64::from(b.x0) + i64::from(b.width));
    let y1 = (i64::from(a.y0) + i64::from(a.height)).min(i64::from(b.y0) + i64::from(b.height));
    (x1 > x0 && y1 > y0).then(|| area(x0, y0, x1 - x0, y1 - y0))
}

/// Stellen des ATR: eine mehr als der Tick, höchstens vier, damit der
/// Wert in die Achse passt (Codex Indikatoren R1).
fn atr_decimals(tick_decimals: usize) -> usize {
    (tick_decimals + 1).min(4)
}

/// Zeilen der Indikatoren im Chart (Volumen, SMA, EMA, VWAP, Bollinger) ab
/// `top` in der Kerzenfläche, in einem Kasten wie die Werte des
/// Fadenkreuzes. `span`: erste und letzte Kerze der Spalte der Werte. Gibt Breite und untere Kante
/// des Kastens zurück, `None` ohne Zeilen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn legend(
    scene: &mut Scene,
    bars: &[Bar],
    layer: &StudyLayer<'_>,
    span: Option<(usize, usize)>,
    layout: &ChartLayout,
    metrics: TextMetrics,
    format: &PriceFormat,
    tick_decimals: usize,
    top: i64,
) -> Option<(i64, i64)> {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let box_h = i64::from(layout.box_h);
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let colors = colors(layer.outputs);
    // Indikatoren einer Unterfläche, für die der Platz fehlt, stehen hier,
    // damit ihr × erreichbar bleibt.
    let list: Vec<Indicator> = layer.outputs.iter().map(|o| o.indicator).collect();
    let groups = pane_groups(&list);
    let shown = |i: Indicator| {
        i.place() != Place::Pane
            || groups
                .iter()
                .position(|g| g.same_kind(i))
                .is_none_or(|g| g >= layout.panes as usize)
    };
    let rows: Vec<(usize, String, TextStyle)> = layer
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| shown(o.indicator))
        .map(|(k, o)| {
            let value = span
                .and_then(|i| value_text(o, bars, i, format, atr_decimals(tick_decimals)))
                .unwrap_or_default();
            let text = if value.is_empty() {
                o.indicator.label()
            } else {
                format!("{}  {value}", o.indicator.label())
            };
            let style = if o.indicator == Indicator::Volume {
                TextStyle::Normal
            } else {
                TextStyle::Study(colors[k])
            };
            (k, text, style)
        })
        .collect();
    let fits = usize::try_from((ph - top - 2 * pad_y) / box_h.max(1)).unwrap_or(0);
    let rows: Vec<_> = rows.into_iter().take(fits).collect();
    if rows.is_empty() {
        return None;
    }
    let backs_at = scene.overlays.len();
    let mut right = 0;
    for (n, (k, text, style)) in rows.iter().cloned().enumerate() {
        let row_top = top + pad_y + n as i64 * box_h;
        let w = legend_row(scene, k, text, style, pad_x, row_top, metrics, layout, p);
        right = right.max(w + 2 * pad_x);
    }
    let right = right.min(pw);
    let height = rows.len() as i64 * box_h + 2 * pad_y;
    if let Some(o) = overlay(0, top, right, height, Ink::LabelBack) {
        scene.overlays.insert(backs_at, o);
    }
    Some((right, top + height))
}

/// Wertebereich einer Unterfläche: RSI fest, sonst kleinster bis größter
/// sichtbarer Wert mit etwas Rand.
fn pane_range(
    group: Indicator,
    outputs: &[&Output],
    points: &[(usize, f64)],
) -> Option<(f64, f64)> {
    if let Indicator::Rsi(_) = group {
        return Some((0.0, 100.0));
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for o in outputs {
        for line in &o.lines {
            for &(i, _) in points {
                if let Some(&v) = line.get(i)
                    && v.is_finite()
                {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
    }
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    let span = hi - lo;
    let pad = if span > 0.0 {
        span * 0.1
    } else {
        (hi.abs() * 0.01).max(1e-9)
    };
    Some((lo - pad, hi + pad))
}

/// Unterflächen: Linien, Hilfslinien, Werteachse, Zeilen mit Namen und
/// Wert, und das Fadenkreuz, wenn die Maus in einer steht. `span`: Kerzen
/// der Werte; `cursor`: Mausposition in der Zelle; `tick_decimals`:
/// Stellen des Ticks für den ATR.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_panes(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    layer: &StudyLayer<'_>,
    metrics: TextMetrics,
    format: &PriceFormat,
    tick_decimals: usize,
    span: Option<(usize, usize)>,
    cursor: Option<(f64, f64)>,
) {
    if layout.panes == 0 {
        return;
    }
    let list: Vec<Indicator> = layer.outputs.iter().map(|o| o.indicator).collect();
    let groups = pane_groups(&list);
    let colors = colors(layer.outputs);
    let points = sample(view, bars.len());
    let scale = layout.scale;
    let width_of = |t: &str| i64::from(metrics.box_width(t, scale));
    let box_h = i64::from(layout.box_h);
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let pw = i64::from(layout.plot.width);
    let w = i64::from(layout.width);
    let line_w = (LINE_LOGICAL * scale) as f32;
    let atr_decimals = atr_decimals(tick_decimals);
    for (g, group) in groups.iter().enumerate() {
        let Some(rect) = layout.pane_rect(g as u32) else {
            break;
        };
        let members: Vec<(usize, &Output)> = layer
            .outputs
            .iter()
            .enumerate()
            .filter(|(_, o)| o.indicator.same_kind(*group))
            .collect();
        let outs: Vec<&Output> = members.iter().map(|(_, o)| *o).collect();
        let (y0, height) = (f64::from(rect.y0), f64::from(rect.height));
        let axis_clip = area(
            pw + 1,
            i64::from(rect.y0),
            w - pw - 1,
            i64::from(rect.height),
        );
        let range = pane_range(*group, &outs, &points);
        let y_of = |v: f64| match range {
            Some((lo, hi)) if hi > lo => y0 + (hi - v) / (hi - lo) * height,
            _ => f64::NAN,
        };
        let text_of = |v: f64| match group {
            Indicator::Rsi(_) => format!("{v:.2}"),
            _ => format!("{v:.atr_decimals$}"),
        };
        // Werteachse: RSI 70 und 30 mit Hilfslinie, sonst oben und unten.
        let mut axis: Vec<(i64, String)> = Vec::new();
        if let Indicator::Rsi(_) = group {
            for v in RSI_GUIDES {
                let y = y_of(v);
                scene.strokes.push(Stroke {
                    x0: rect.x0 as f32,
                    y0: y as f32,
                    x1: (rect.x0 as f32) + rect.width as f32,
                    y1: y as f32,
                    width: (scale as f32).max(1.0),
                    dash: (4.0 * scale) as f32,
                    gap: (4.0 * scale) as f32,
                    ink: Ink::Crosshair,
                    alpha: 0x90,
                    clip: rect,
                });
                axis.push((y.round() as i64, format!("{}", v as i64)));
            }
        } else if let Some((lo, hi)) = range {
            let span = hi - lo;
            for v in [hi - span * 0.1, lo + span * 0.1] {
                axis.push((y_of(v).round() as i64, text_of(v)));
            }
        }
        for &(k, o) in &members {
            for line in &o.lines {
                polyline(
                    scene,
                    &points,
                    line,
                    y_of,
                    line_w,
                    Ink::Study(colors[k]),
                    rect,
                );
            }
        }
        // Fadenkreuz in dieser Fläche: Linie und Wert an der Achse.
        let mut cross_box: Option<(i64, i64)> = None;
        if let Some((cx, cy)) = cursor
            && cy.is_finite()
            && cx.is_finite()
            && cx < f64::from(layout.plot.x0) + f64::from(layout.plot.width)
            && cy >= y0
            && cy < y0 + height
            && let Some((lo, hi)) = range
        {
            let row = cy.floor() as i64;
            scene
                .overlays
                .extend(overlay(0, row, pw, 1, Ink::Crosshair));
            let v = hi - (cy.floor() + 0.5 - y0) / height * (hi - lo);
            let top = (row - (box_h - 1) / 2).clamp(
                i64::from(rect.y0),
                (i64::from(rect.y0) + i64::from(rect.height) - box_h).max(i64::from(rect.y0)),
            );
            scene
                .overlays
                .extend(overlay(pw + 1, top, w - pw - 1, box_h, Ink::LabelBack));
            scene.labels.extend(label(
                text_of(v),
                pw + 1 + pad_x,
                top,
                TextStyle::Crosshair,
                axis_clip,
            ));
            cross_box = Some((top, top + box_h));
        }
        for (y, text) in axis {
            let top = y - (box_h - 1) / 2;
            if cross_box.is_some_and(|(a, b)| top + box_h + pad_y > a && top < b + pad_y) {
                continue;
            }
            scene.labels.extend(label(
                text,
                pw + 1 + pad_x,
                top,
                TextStyle::Normal,
                axis_clip,
            ));
        }
        // Name und Wert oben links in der Fläche, auf einem Kasten wie die
        // Legende der Kerzenfläche.
        let rows_fit =
            usize::try_from((i64::from(rect.height) - pad_y) / box_h.max(1)).unwrap_or(0);
        let backs_at = scene.overlays.len();
        let mut right = 0;
        let mut rows = 0;
        for (n, (k, o)) in members.iter().enumerate().take(rows_fit) {
            let value = span
                .and_then(|i| value_text(o, bars, i, format, atr_decimals))
                .unwrap_or_default();
            let text = if value.is_empty() {
                o.indicator.label()
            } else {
                format!("{}  {value}", o.indicator.label())
            };
            let top = i64::from(rect.y0) + pad_y / 2 + n as i64 * box_h;
            if width_of(&text) + pad_x <= pw {
                let w = legend_row(
                    scene,
                    *k,
                    text,
                    TextStyle::Study(colors[*k]),
                    pad_x,
                    top,
                    metrics,
                    layout,
                    rect,
                );
                right = right.max(w + 2 * pad_x);
                rows = n + 1;
            }
        }
        if rows > 0
            && let Some(o) = overlay(
                0,
                i64::from(rect.y0),
                right.min(pw),
                pad_y + rows as i64 * box_h,
                Ink::LabelBack,
            )
        {
            scene.overlays.insert(backs_at, o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_group_by_kind_in_order() {
        let list = [
            Indicator::Atr(14),
            Indicator::Sma(20),
            Indicator::Rsi(14),
            Indicator::Atr(5),
            Indicator::Rsi(2),
        ];
        assert_eq!(pane_groups(&list), [Indicator::Atr(14), Indicator::Rsi(14)]);
        assert!(pane_groups(&[Indicator::Volume, Indicator::Vwap]).is_empty());
    }

    #[test]
    fn colors_skip_the_volume() {
        let out = |i| Output {
            indicator: i,
            lines: Vec::new(),
        };
        let outputs = [
            out(Indicator::Volume),
            out(Indicator::Sma(20)),
            out(Indicator::Rsi(14)),
        ];
        assert_eq!(colors(&outputs), [0, 0, 1]);
    }

    #[test]
    fn volume_is_short() {
        assert_eq!(volume_text(987.0), "987");
        assert_eq!(volume_text(12_345.0), "12.3K");
        assert_eq!(volume_text(4_560_000.0), "4.56M");
        assert_eq!(volume_text(123_400_000.0), "123M");
        assert_eq!(volume_text(1_200_000_000.0), "1.20B");
        assert_eq!(volume_text(0.0), "0");
    }

    #[test]
    fn legend_values_follow_the_drawing() {
        let bar = |volume| Bar {
            time: 0,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume,
        };
        let bars = [bar(1000.0), bar(10.0), bar(50.0)];
        let volume = Output {
            indicator: Indicator::Volume,
            lines: Vec::new(),
        };
        let f = PriceFormat::Decimal(2);
        // Teilen sich Kerzen eine Spalte, zählt das größte Volumen.
        assert_eq!(value_text(&volume, &bars, (0, 1), &f, 2).unwrap(), "1.00K");
        assert_eq!(value_text(&volume, &bars, (1, 1), &f, 2).unwrap(), "10");
        // Ein gerechneter Preis neben dem Raster der Zweiunddreißigstel
        // steht dezimal, einer darauf in Zweiunddreißigsteln.
        let bond = PriceFormat::ThirtySeconds { parts: 1 };
        let sma = |v: f64| Output {
            indicator: Indicator::Sma(3),
            lines: vec![vec![v; 3]],
        };
        let off = value_text(&sma(112.0 + 16.5 / 32.0), &bars, (2, 2), &bond, 2).unwrap();
        assert!(!off.contains('\''), "{off}");
        let on = value_text(&sma(112.5), &bars, (2, 2), &bond, 2).unwrap();
        assert!(on.contains('\''), "{on}");
        assert_eq!(atr_decimals(2), 3);
        assert_eq!(atr_decimals(5), 4);
    }
}
