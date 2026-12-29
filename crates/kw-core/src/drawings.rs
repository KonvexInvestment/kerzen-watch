//! Zeichentools im Chart: Trendlinien, Strahlen, horizontale und vertikale
//! Linien, Rechtecke/Zonen, Parallelkanäle, Fibonacci-Retracements und
//! Messwerkzeug.
//!
//! Alle Ankerpunkte speichern Zeit (`i64`, Unix-Sekunden) und Preis (`f64`),
//! sodass Zeichnungen beim Nachladen älterer Kerzen, beim Zoomen/Verschieben
//! und beim Wechsel der Kerzengröße an derselben Stelle bleiben.
//!
//! Reiner Kern ohne GPU und ohne Fenstersystem: Umrechnung Zeit↔Pixel,
//! OHLC-Magnet, Liang-Barsky- und Sutherland-Hodgman-Clipping,
//! Trefferprüfung, Ziehen einzelner Anker oder ganzer Zeichnungen,
//! Szenen-Erzeugung sowie die schwebende Kontextleiste für markierte
//! Zeichnungen ([`DrawingBarLayout`]).

use serde::{Deserialize, Serialize};

use crate::bar::Bar;
use crate::chart::{ChartLayout, PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{DrawingColor, Fill, Ink, Label, Scene, Stroke, TextStyle};
use crate::nav::normalize_scale;
use crate::price_format::PriceFormat;
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL, snap};
use crate::text::TextMetrics;
use crate::time_axis::TimeIndex;
use crate::toolrail::{RailHit, draw_rail_icon};
use crate::ui;
use crate::view::{PlotRect, Viewport};

/// Fangradius für Linien und Kanten in logischen Pixeln.
pub const HIT_DRAWING_LOGICAL: f64 = 6.0;
/// Fangradius für Ankerpunkte in logischen Pixeln.
pub const HANDLE_HIT_LOGICAL: f64 = 8.0;
/// Fangradius für den OHLC-Magneten in logischen Pixeln.
pub const MAGNET_RADIUS_LOGICAL: f64 = 28.0;
/// Durchmesser eines gezeichneten Griffs in logischen Pixeln.
const HANDLE_LOGICAL: f64 = 9.0;
/// Stärke seines farbigen Rings in logischen Pixeln.
const HANDLE_RING_LOGICAL: f64 = 1.5;

/// Standard-Fibonacci-Stufen.
pub const FIB_LEVELS: [f64; 7] = [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0];

/// Aktives Werkzeug der Werkzeugleiste links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DrawTool {
    /// Fadenkreuz: Verschieben, Zoomen, Auswählen und Bearbeiten.
    #[default]
    Crosshair,
    /// Trendlinie zwischen zwei Ankerpunkten.
    Trendline,
    /// Strahl ab Punkt 1 durch Punkt 2, unbegrenzt verlängert.
    Ray,
    /// Waagrechte Preislinie über die gesamte Breite.
    HorizontalLine,
    /// Senkrechte Zeitlinie über die gesamte Höhe.
    VerticalLine,
    /// Rechteck / Preiszone zwischen zwei Eckpunkten.
    Rectangle,
    /// Parallelkanal aus Basislinie und verschobener Parallele.
    Channel,
    /// Fibonacci-Retracement zwischen zwei Ankerpunkten.
    FibRetracement,
    /// Flüchtiges Messwerkzeug für Preis-, Prozent-, Kerzen- und Zeitspanne.
    Measure,
}

impl DrawTool {
    pub const ALL: [DrawTool; 9] = [
        DrawTool::Crosshair,
        DrawTool::Trendline,
        DrawTool::Ray,
        DrawTool::HorizontalLine,
        DrawTool::VerticalLine,
        DrawTool::Rectangle,
        DrawTool::Channel,
        DrawTool::FibRetracement,
        DrawTool::Measure,
    ];

    /// Deutscher Name mit Tastenkürzel für den Tooltip.
    pub fn tooltip(self) -> &'static str {
        match self {
            DrawTool::Crosshair => "Auswählen und verschieben (Esc)",
            DrawTool::Trendline => "Trendlinie (Alt+T)",
            DrawTool::Ray => "Strahl (Alt+R)",
            DrawTool::HorizontalLine => "Horizontale Linie (Alt+H)",
            DrawTool::VerticalLine => "Vertikale Linie (Alt+V)",
            DrawTool::Rectangle => "Rechteck (Alt+B)",
            DrawTool::Channel => "Parallelkanal (Alt+C)",
            DrawTool::FibRetracement => "Fibonacci-Retracement (Alt+F)",
            DrawTool::Measure => "Preis und Zeit messen (Alt+M)",
        }
    }

    /// Kurze Statuszeile während das Werkzeug aktiv ist.
    pub fn hint(self) -> Option<&'static str> {
        match self {
            DrawTool::Crosshair => None,
            DrawTool::Trendline => Some("Trendlinie: 2 Punkte (Esc)"),
            DrawTool::Ray => Some("Strahl: Start & Richtung (Esc)"),
            DrawTool::HorizontalLine => Some("H-Linie: Preis anklicken (Esc)"),
            DrawTool::VerticalLine => Some("V-Linie: Zeit anklicken (Esc)"),
            DrawTool::Rectangle => Some("Rechteck: 2 Ecken (Esc)"),
            DrawTool::Channel => Some("Kanal: Basis, dann Breite (Esc)"),
            DrawTool::FibRetracement => Some("Fibonacci: 2 Punkte (Esc)"),
            DrawTool::Measure => Some("Messen: 2 Punkte (Esc)"),
        }
    }
}

/// Prüft, ob ein Zeitstempel im gültigen `jiff`-Bereich (−9999…9999) liegt,
/// genau wie [`crate::bar::Series::new`].
fn valid_time(time: i64) -> bool {
    jiff::Timestamp::from_second(time).is_ok()
}

/// Ankerpunkt einer Zeichnung in Zeit (Unix-Sekunden) und Preis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub time: i64,
    pub price: f64,
}

impl Anchor {
    pub fn is_valid(self) -> bool {
        valid_time(self.time) && self.price.is_finite()
    }
}

/// Linienart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
}

impl LineStyle {
    pub fn toggle(self) -> LineStyle {
        match self {
            LineStyle::Solid => LineStyle::Dashed,
            LineStyle::Dashed => LineStyle::Solid,
        }
    }
}

/// Linienstärke in zwei klaren Stufen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeWidth {
    #[default]
    Thin,
    Medium,
}

impl StrokeWidth {
    pub fn toggle(self) -> StrokeWidth {
        match self {
            StrokeWidth::Thin => StrokeWidth::Medium,
            StrokeWidth::Medium => StrokeWidth::Thin,
        }
    }

    pub fn px(self, scale: f64) -> f32 {
        let s = normalize_scale(scale);
        let logical = match self {
            StrokeWidth::Thin => 1.25,
            StrokeWidth::Medium => 2.25,
        };
        (logical * s).max(1.0) as f32
    }
}

/// Geometrische Form einer Zeichnung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DrawingShape {
    HorizontalLine {
        price: f64,
    },
    VerticalLine {
        time: i64,
    },
    Trendline {
        a: Anchor,
        b: Anchor,
    },
    Ray {
        a: Anchor,
        b: Anchor,
    },
    Rectangle {
        a: Anchor,
        b: Anchor,
    },
    Channel {
        a: Anchor,
        b: Anchor,
        price_offset: f64,
    },
    FibRetracement {
        a: Anchor,
        b: Anchor,
    },
}

impl DrawingShape {
    pub fn is_valid(&self) -> bool {
        match *self {
            DrawingShape::HorizontalLine { price } => price.is_finite(),
            DrawingShape::VerticalLine { time } => valid_time(time),
            DrawingShape::Trendline { a, b }
            | DrawingShape::Ray { a, b }
            | DrawingShape::Rectangle { a, b }
            | DrawingShape::FibRetracement { a, b } => a.is_valid() && b.is_valid(),
            DrawingShape::Channel { a, b, price_offset } => {
                a.is_valid() && b.is_valid() && price_offset.is_finite()
            }
        }
    }
}

/// Eine gespeicherte Zeichnung im Chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub id: u64,
    #[serde(flatten)]
    pub shape: DrawingShape,
    #[serde(default)]
    pub color: DrawingColor,
    #[serde(default)]
    pub style: LineStyle,
    #[serde(default)]
    pub width: StrokeWidth,
}

impl Drawing {
    pub fn is_valid(&self) -> bool {
        self.shape.is_valid()
    }
}

/// Welcher Griff oder Körper einer Zeichnung getroffen wurde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandleKind {
    AnchorA,
    AnchorB,
    /// Griff in der Mitte der parallelen Kanalkante.
    ChannelOffset,
    /// Eine der vier Ecken eines Rechtecks (`x_is_b`, `y_is_b`).
    RectCorner {
        x_is_b: bool,
        y_is_b: bool,
    },
    /// Körper der Zeichnung (verschiebt das Ganze).
    Body,
}

/// Treffer einer Maus auf einer Zeichnung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DrawingHit {
    pub id: u64,
    pub handle: HandleKind,
}

/// Flüchtige Messung zwischen zwei Punkten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasureOverlay {
    pub a: Anchor,
    pub b: Anchor,
}

/// Alles, was eine Zelle zusätzlich zu Kerzen und Positionslinien an
/// Zeichnungen darstellt.
#[derive(Debug, Clone, Copy)]
pub struct DrawingLayer<'a> {
    pub bar_seconds: i64,
    pub drawings: &'a [Drawing],
    /// Zeichnung in Arbeit (Gummiband-Vorschau beim Setzen).
    pub draft: Option<&'a Drawing>,
    /// Markierte Zeichnung (zeigt Ankerpunkte).
    pub selected: Option<u64>,
    /// Zeichnung unter der Maus (zeigt Ankerpunkte).
    pub hovered: Option<u64>,
    /// Aktive Messung (flüchtig).
    pub measure: Option<MeasureOverlay>,
    /// Vorschau-Punkt des Magneten (zeigt kleinen Ring auf dem OHLC-Wert).
    pub magnet_snap: Option<Anchor>,
    /// Zeichnungen vorübergehend ausgeblendet.
    pub hidden: bool,
}

/// Zusätzliche Beschriftungen der Zeichnungen für [`crate::chart::chart_scene`],
/// damit Achsen- und Flächenkästen dem Fadenkreuz sauber weichen.
pub struct DrawingLabels {
    /// Preiskästen an der rechten Preisachse (obere Kante, Farbe, Label).
    pub price_axis: Vec<(i64, Ink, Label)>,
    /// Zeitkästen an der unteren Zeitachse (links, Breite, Farbe, Label).
    pub time_axis: Vec<(i64, i64, Ink, Label)>,
    /// Beschriftungen in der Fläche (Kasten und Label), z. B. Fib-Stufen.
    pub plot: Vec<((i64, i64, i64, i64), Label)>,
}

/// Rechnet einen Zeitstempel (`i64`, Unix-Sekunden) in den gebrochenen
/// Kerzenindex um (Mitte von Kerze `i` ist `i + 0,5`).
///
/// Zwischen zwei Kerzen wird linear interpoliert (wichtig beim Wechsel der
/// Kerzengröße); links vor Kerze 0 und rechts nach der letzten Kerze wird in
/// Schritten von `bar_seconds` fortgeschrieben.
pub fn time_to_index(bars: &[Bar], bar_seconds: i64, time: i64) -> Option<f64> {
    if bars.is_empty() {
        return None;
    }
    let step = bar_seconds.max(1) as f64;
    let first = bars[0].time;
    if time <= first {
        let diff = (i128::from(first) - i128::from(time)) as f64;
        return Some(0.5 - diff / step);
    }
    let last_idx = bars.len() - 1;
    let last = bars[last_idx].time;
    if time >= last {
        let diff = (i128::from(time) - i128::from(last)) as f64;
        return Some(last_idx as f64 + 0.5 + diff / step);
    }
    let i = bars.partition_point(|b| b.time < time);
    if i < bars.len() && bars[i].time == time {
        return Some(i as f64 + 0.5);
    }
    // `first < time < last` garantiert `0 < i < bars.len()` und `bars[i-1].time < time < bars[i].time`.
    let t0 = bars[i - 1].time;
    let t1 = bars[i].time;
    let span = (i128::from(t1) - i128::from(t0)).max(1) as f64;
    let frac = (i128::from(time) - i128::from(t0)) as f64 / span;
    Some((i - 1) as f64 + 0.5 + frac)
}

/// Physische x-Position eines Zeitstempels (relativ zu `view.plot`, also im
/// Koordinatensystem der Zelle).
pub fn time_to_x(bars: &[Bar], bar_seconds: i64, view: &Viewport, time: i64) -> Option<f64> {
    let idx = time_to_index(bars, bar_seconds, time)?;
    Some(view.index_to_x(idx))
}

/// Zeitstempel an der physischen x-Position: innerhalb der Reihe auf die
/// nächste Kerze gerastet, außerhalb im Raster von `bar_seconds`.
pub fn x_to_time(bars: &[Bar], bar_seconds: i64, view: &Viewport, x: f64) -> Option<i64> {
    if bars.is_empty() || !x.is_finite() {
        return None;
    }
    let step = bar_seconds.max(1) as f64;
    let bar_f = view.x_to_index(x) - 0.5;
    if !bar_f.is_finite() {
        return None;
    }
    if bar_f <= 0.0 {
        let slots = bar_f.round().clamp(-1e9, 0.0);
        return Some(bars[0].time.saturating_add((slots * step).round() as i64));
    }
    let last_idx = bars.len() - 1;
    if bar_f >= last_idx as f64 {
        let extra = (bar_f - last_idx as f64).round().clamp(0.0, 1e9);
        return Some(
            bars[last_idx]
                .time
                .saturating_add((extra * step).round() as i64),
        );
    }
    let i = (bar_f.round() as usize).min(last_idx);
    Some(bars[i].time)
}

/// Verschiebt einen Zeitstempel um `delta_bars` Kerzenplätze und bewahrt
/// gebrochene Teil-Offsets zwischen zwei Kerzen (wichtig, wenn z. B. eine
/// 5m-Zeichnung auf einem 1h-Chart verschoben wird).
pub fn shift_time(bars: &[Bar], bar_seconds: i64, time: i64, delta_bars: i64) -> i64 {
    if bars.is_empty() || delta_bars == 0 {
        return time;
    }
    let step = bar_seconds.max(1);
    let Some(idx) = time_to_index(bars, step, time) else {
        return time.saturating_add(delta_bars.saturating_mul(step));
    };
    let target = idx - 0.5 + delta_bars as f64;
    if target <= 0.0 {
        let secs = (target.clamp(-1e9, 0.0) * step as f64).round() as i64;
        return bars[0].time.saturating_add(secs);
    }
    let last_idx = bars.len() - 1;
    if target >= last_idx as f64 {
        let secs = ((target - last_idx as f64).clamp(0.0, 1e9) * step as f64).round() as i64;
        return bars[last_idx].time.saturating_add(secs);
    }
    let lo = (target.floor() as usize).min(last_idx);
    let frac = target - lo as f64;
    if frac <= 1e-9 || lo == last_idx {
        return bars[lo].time;
    }
    if frac >= 1.0 - 1e-9 {
        return bars[lo + 1].time;
    }
    let t0 = bars[lo].time;
    let t1 = bars[lo + 1].time;
    let offset = ((i128::from(t1) - i128::from(t0)) as f64 * frac).round() as i64;
    t0.saturating_add(offset)
}

/// Ankerpunkt unter der Maus `(x, y)` (physisch, lokal in der Zelle).
/// Mit `magnet = true` rastet der Preis im Fangradius auf den nächsten
/// angezeigten OHLC-Wert der Spalte an `x` ein (inkl. aggregierter Spalten
/// bei stark herausgezoomtem Chart); der Rückgabewert meldet außerdem, ob
/// der Magnet gegriffen hat.
pub fn anchor_at(
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
    (x, y): (f64, f64),
    min_tick: f64,
    magnet: bool,
) -> Option<(Anchor, bool)> {
    let time = x_to_time(bars, bar_seconds, view, x)?;
    let raw_price = snap(view.y_to_price(y), min_tick);
    if !raw_price.is_finite() {
        return None;
    }
    if magnet && let Some((first, last)) = crate::crosshair::hit_range(bars, view, x) {
        let slice = &bars[first..=last];
        let mut high_bar = &slice[0];
        let mut low_bar = &slice[0];
        for b in &slice[1..] {
            if b.high > high_bar.high {
                high_bar = b;
            }
            if b.low < low_bar.low {
                low_bar = b;
            }
        }
        let candidates = [
            (slice[0].time, slice[0].open),
            (high_bar.time, high_bar.high),
            (low_bar.time, low_bar.low),
            (slice[slice.len() - 1].time, slice[slice.len() - 1].close),
        ];
        let radius = MAGNET_RADIUS_LOGICAL * normalize_scale(view.scale);
        let best = candidates
            .into_iter()
            .map(|(t, p)| (t, p, (view.price_to_y(p) - y).abs()))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((t, p, d)) = best
            && d <= radius
        {
            return Some((Anchor { time: t, price: p }, true));
        }
    }
    Some((
        Anchor {
            time,
            price: raw_price,
        },
        false,
    ))
}

/// Richtet `b` bei gedrückter Umschalttaste auf 0° / 45° / 90° ab `a` im
/// Bildschirmraum aus. Mit `allow_vertical = false` (z. B. Parallelkanal,
/// dessen Breite als Preisversatz gespeichert wird) bleiben nur 0° und ±45°.
#[allow(clippy::too_many_arguments)]
pub fn constrain_anchor(
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
    a: Anchor,
    b: Anchor,
    min_tick: f64,
    shift: bool,
    allow_vertical: bool,
) -> Anchor {
    if !shift {
        return b;
    }
    let Some(ax) = time_to_x(bars, bar_seconds, view, a.time) else {
        return b;
    };
    let Some(bx) = time_to_x(bars, bar_seconds, view, b.time) else {
        return b;
    };
    let ay = view.price_to_y(a.price);
    let by = view.price_to_y(b.price);
    let dx = bx - ax;
    let dy = by - ay;
    if dx.hypot(dy) <= 1.0 {
        return b;
    }
    let step = std::f64::consts::FRAC_PI_4;
    let mut octant = ((dy.atan2(dx) / step).round() as i32).rem_euclid(8);
    if !allow_vertical && (octant == 2 || octant == 6) {
        octant = match (octant, dx >= 0.0) {
            (2, true) => 1,
            (2, false) => 3,
            (6, true) => 7,
            _ => 5,
        };
    }
    match octant {
        0 | 4 => Anchor {
            time: b.time,
            price: a.price,
        },
        2 | 6 => Anchor {
            time: a.time,
            price: b.price,
        },
        _ => {
            let angle = f64::from(octant) * step;
            let (ux, uy) = (angle.cos(), angle.sin());
            let proj = dx * ux + dy * uy;
            let tx = ax + proj * ux;
            let time = x_to_time(bars, bar_seconds, view, tx).unwrap_or(b.time);
            // Y-Koordinate aus dem tatsächlich gerasteten X bestimmen, damit die
            // Diagonale auch bei hohem Zoom exakt 45° bleibt.
            let snapped_x = time_to_x(bars, bar_seconds, view, time).unwrap_or(tx);
            let slope = if (ux >= 0.0) == (uy >= 0.0) {
                1.0
            } else {
                -1.0
            };
            let ty = ay + (snapped_x - ax) * slope;
            let raw_p = view.y_to_price(ty);
            let price = if raw_p.is_finite() {
                snap(raw_p, min_tick)
            } else {
                b.price
            };
            Anchor { time, price }
        }
    }
}

/// Liang-Barsky-Clipping einer Strecke `[t_lo, t_hi]` auf das Rechteck
/// `[xmin, xmax] × [ymin, ymax]`.
fn clip_parametric(
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    mut t_min: f64,
    mut t_max: f64,
    rect: (f64, f64, f64, f64),
) -> Option<(f64, f64, f64, f64)> {
    let (xmin, ymin, xmax, ymax) = rect;
    if !(x0.is_finite() && y0.is_finite() && dx.is_finite() && dy.is_finite()) {
        return None;
    }
    for (p, q) in [
        (-dx, x0 - xmin),
        (dx, xmax - x0),
        (-dy, y0 - ymin),
        (dy, ymax - y0),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t_max {
                    return None;
                }
                if r > t_min {
                    t_min = r;
                }
            } else {
                if r < t_min {
                    return None;
                }
                if r < t_max {
                    t_max = r;
                }
            }
        }
    }
    if !t_min.is_finite() || !t_max.is_finite() || t_min > t_max {
        return None;
    }
    Some((
        x0 + t_min * dx,
        y0 + t_min * dy,
        x0 + t_max * dx,
        y0 + t_max * dy,
    ))
}

/// Schneidet die Strecke `(x0, y0) -> (x1, y1)` auf `rect` zu.
pub fn clip_segment(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    rect: PlotRect,
) -> Option<(f64, f64, f64, f64)> {
    if !rect.is_drawable() {
        return None;
    }
    let bounds = (
        f64::from(rect.x0),
        f64::from(rect.y0),
        f64::from(rect.x0) + f64::from(rect.width),
        f64::from(rect.y0) + f64::from(rect.height),
    );
    clip_parametric(x0, y0, x1 - x0, y1 - y0, 0.0, 1.0, bounds)
}

/// Schneidet den Strahl ab `(x0, y0)` durch `(x1, y1)` auf `rect` zu.
pub fn clip_ray(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    rect: PlotRect,
) -> Option<(f64, f64, f64, f64)> {
    if !rect.is_drawable() {
        return None;
    }
    let (dx, dy) = (x1 - x0, y1 - y0);
    if dx.hypot(dy) < 1e-6 {
        return None;
    }
    let bounds = (
        f64::from(rect.x0),
        f64::from(rect.y0),
        f64::from(rect.x0) + f64::from(rect.width),
        f64::from(rect.y0) + f64::from(rect.height),
    );
    clip_parametric(x0, y0, dx, dy, 0.0, f64::INFINITY, bounds)
}

/// Sutherland-Hodgman-Clipping eines konvexen Polygons gegen `rect`.
pub fn clip_polygon(mut poly: Vec<(f64, f64)>, rect: PlotRect) -> Vec<(f64, f64)> {
    if !rect.is_drawable() || poly.len() < 3 {
        return Vec::new();
    }
    let x0 = f64::from(rect.x0);
    let y0 = f64::from(rect.y0);
    let x1 = x0 + f64::from(rect.width);
    let y1 = y0 + f64::from(rect.height);

    type EdgeEval = fn((f64, f64), f64) -> f64;
    let edges: [EdgeEval; 4] = [
        |p, b| p.0 - b, // links: x >= x0
        |p, b| b - p.0, // rechts: x <= x1
        |p, b| p.1 - b, // oben: y >= y0
        |p, b| b - p.1, // unten: y <= y1
    ];
    let limits = [x0, x1, y0, y1];
    for (eval, lim) in edges.into_iter().zip(limits) {
        if poly.is_empty() {
            break;
        }
        let mut next = Vec::with_capacity(poly.len() + 1);
        let mut prev = *poly.last().unwrap();
        let mut prev_d = eval(prev, lim);
        for cur in poly {
            let cur_d = eval(cur, lim);
            let intersect = |a: (f64, f64), ad: f64, b: (f64, f64), bd: f64| {
                let denom = ad - bd;
                let t = if denom.abs() > 1e-12 {
                    (ad / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
            };
            match (prev_d >= 0.0, cur_d >= 0.0) {
                (true, true) => next.push(cur),
                (true, false) => next.push(intersect(prev, prev_d, cur, cur_d)),
                (false, true) => {
                    next.push(intersect(prev, prev_d, cur, cur_d));
                    next.push(cur);
                }
                (false, false) => {}
            }
            prev = cur;
            prev_d = cur_d;
        }
        poly = next;
    }
    poly
}

/// Abstand eines Punkts `(px, py)` zur Strecke `(ax, ay) -> (bx, by)`.
fn dist_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

/// Abstand eines Punkts `(px, py)` zum Strahl ab `(ax, ay)` durch `(bx, by)`.
fn dist_to_ray(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).max(0.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

/// Gemeinsame Bildschirmposition des Breitengriffs eines Parallelkanals
/// (Mitte der zweiten Kante im Bildschirmraum, konsistent für Zeichnen und
/// Trefferprüfung auch bei logarithmischer Skala).
fn channel_handle_pos(
    a: Anchor,
    b: Anchor,
    price_offset: f64,
    ax: f64,
    bx: f64,
    view: &Viewport,
) -> (f64, f64) {
    let ay2 = view.price_to_y(a.price + price_offset);
    let by2 = view.price_to_y(b.price + price_offset);
    ((ax + bx) * 0.5, (ay2 + by2) * 0.5)
}

/// Alle Ankerpunkte (physische Koordinaten + Griffart) einer Zeichnung.
fn handles_of(
    shape: &DrawingShape,
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
) -> Vec<(HandleKind, f64, f64)> {
    let pt = |a: Anchor| -> Option<(f64, f64)> {
        let x = time_to_x(bars, bar_seconds, view, a.time)?;
        let y = view.price_to_y(a.price);
        (x.is_finite() && y.is_finite()).then_some((x, y))
    };
    match *shape {
        DrawingShape::HorizontalLine { .. } | DrawingShape::VerticalLine { .. } => Vec::new(),
        DrawingShape::Trendline { a, b }
        | DrawingShape::Ray { a, b }
        | DrawingShape::FibRetracement { a, b } => {
            let mut out = Vec::with_capacity(2);
            if let Some((x, y)) = pt(a) {
                out.push((HandleKind::AnchorA, x, y));
            }
            if let Some((x, y)) = pt(b) {
                out.push((HandleKind::AnchorB, x, y));
            }
            out
        }
        DrawingShape::Rectangle { a, b } => {
            let (Some((ax, ay)), Some((bx, by))) = (pt(a), pt(b)) else {
                return Vec::new();
            };
            vec![
                (
                    HandleKind::RectCorner {
                        x_is_b: false,
                        y_is_b: false,
                    },
                    ax,
                    ay,
                ),
                (
                    HandleKind::RectCorner {
                        x_is_b: true,
                        y_is_b: false,
                    },
                    bx,
                    ay,
                ),
                (
                    HandleKind::RectCorner {
                        x_is_b: true,
                        y_is_b: true,
                    },
                    bx,
                    by,
                ),
                (
                    HandleKind::RectCorner {
                        x_is_b: false,
                        y_is_b: true,
                    },
                    ax,
                    by,
                ),
            ]
        }
        DrawingShape::Channel { a, b, price_offset } => {
            let (Some((ax, ay)), Some((bx, by))) = (pt(a), pt(b)) else {
                return Vec::new();
            };
            let (mid_x, mid_y) = channel_handle_pos(a, b, price_offset, ax, bx, view);
            vec![
                (HandleKind::AnchorA, ax, ay),
                (HandleKind::AnchorB, bx, by),
                (HandleKind::ChannelOffset, mid_x, mid_y),
            ]
        }
    }
}

/// Prüft, ob `(x, y)` (physisch, lokal in der Zelle) eine Zeichnung oder einen
/// ihrer Ankerpunkte trifft. Markierte Ankerpunkte haben Vorrang; bei
/// Überlappung gewinnt die zuletzt gezeichnete Zeichnung.
pub fn hit_test(
    drawings: &[Drawing],
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
    (x, y): (f64, f64),
    selected: Option<u64>,
) -> Option<DrawingHit> {
    let p = view.plot;
    if !p.is_drawable() || !(x.is_finite() && y.is_finite()) {
        return None;
    }
    let (px0, py0) = (f64::from(p.x0), f64::from(p.y0));
    let (px1, py1) = (px0 + f64::from(p.width), py0 + f64::from(p.height));
    if !(px0..px1).contains(&x) || !(py0..py1).contains(&y) {
        return None;
    }
    let scale = normalize_scale(view.scale);
    let handle_tol = HANDLE_HIT_LOGICAL * scale;
    let body_tol = HIT_DRAWING_LOGICAL * scale;

    // 1. Ankerpunkte der aktuell markierten Zeichnung immer zuerst.
    if let Some(sel_id) = selected
        && let Some(d) = drawings.iter().find(|d| d.id == sel_id)
        && let Some((kind, _)) = handles_of(&d.shape, bars, bar_seconds, view)
            .into_iter()
            .map(|(k, hx, hy)| (k, (hx - x).hypot(hy - y)))
            .filter(|&(_, dist)| dist <= handle_tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
    {
        return Some(DrawingHit {
            id: d.id,
            handle: kind,
        });
    }

    // 2. Zeichnungen von oben (zuletzt angelegt) nach unten.
    for d in drawings.iter().rev() {
        // Griffe direkt an Endpunkten vor dem Körper.
        if let Some((kind, _)) = handles_of(&d.shape, bars, bar_seconds, view)
            .into_iter()
            .map(|(k, hx, hy)| (k, (hx - x).hypot(hy - y)))
            .filter(|&(_, dist)| dist <= handle_tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            return Some(DrawingHit {
                id: d.id,
                handle: kind,
            });
        }
        let hit_body = match d.shape {
            DrawingShape::HorizontalLine { price } => {
                let row = py0 + view.local_row(price) as f64 + 0.5;
                (row - y).abs() <= body_tol
            }
            DrawingShape::VerticalLine { time } => time_to_x(bars, bar_seconds, view, time)
                .is_some_and(|vx| (vx - x).abs() <= body_tol),
            DrawingShape::Trendline { a, b } => {
                match (
                    time_to_x(bars, bar_seconds, view, a.time),
                    time_to_x(bars, bar_seconds, view, b.time),
                ) {
                    (Some(ax), Some(bx)) => {
                        let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                        dist_to_segment(x, y, ax, ay, bx, by) <= body_tol
                    }
                    _ => false,
                }
            }
            DrawingShape::Ray { a, b } => {
                match (
                    time_to_x(bars, bar_seconds, view, a.time),
                    time_to_x(bars, bar_seconds, view, b.time),
                ) {
                    (Some(ax), Some(bx)) => {
                        let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                        dist_to_ray(x, y, ax, ay, bx, by) <= body_tol
                    }
                    _ => false,
                }
            }
            DrawingShape::Rectangle { a, b } => {
                match (
                    time_to_x(bars, bar_seconds, view, a.time),
                    time_to_x(bars, bar_seconds, view, b.time),
                ) {
                    (Some(ax), Some(bx)) => {
                        let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                        let (x_lo, x_hi) = (ax.min(bx), ax.max(bx));
                        let (y_lo, y_hi) = (ay.min(by), ay.max(by));
                        let edges = [
                            dist_to_segment(x, y, x_lo, y_lo, x_hi, y_lo),
                            dist_to_segment(x, y, x_lo, y_hi, x_hi, y_hi),
                            dist_to_segment(x, y, x_lo, y_lo, x_lo, y_hi),
                            dist_to_segment(x, y, x_hi, y_lo, x_hi, y_hi),
                        ];
                        edges.into_iter().any(|dist| dist <= body_tol)
                    }
                    _ => false,
                }
            }
            DrawingShape::Channel { a, b, price_offset } => {
                match (
                    time_to_x(bars, bar_seconds, view, a.time),
                    time_to_x(bars, bar_seconds, view, b.time),
                ) {
                    (Some(ax), Some(bx)) => {
                        let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                        let (ay2, by2) = (
                            view.price_to_y(a.price + price_offset),
                            view.price_to_y(b.price + price_offset),
                        );
                        let (am, bm) = ((ay + ay2) * 0.5, (by + by2) * 0.5);
                        dist_to_segment(x, y, ax, ay, bx, by) <= body_tol
                            || dist_to_segment(x, y, ax, ay2, bx, by2) <= body_tol
                            || dist_to_segment(x, y, ax, am, bx, bm) <= body_tol
                    }
                    _ => false,
                }
            }
            DrawingShape::FibRetracement { a, b } => {
                match (
                    time_to_x(bars, bar_seconds, view, a.time),
                    time_to_x(bars, bar_seconds, view, b.time),
                ) {
                    (Some(ax), Some(bx)) => {
                        let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                        let (x_lo, x_hi) = (ax.min(bx), ax.max(bx));
                        dist_to_segment(x, y, ax, ay, bx, by) <= body_tol
                            || FIB_LEVELS.iter().any(|&lvl| {
                                let p_lvl = b.price + (a.price - b.price) * lvl;
                                let ly = view.price_to_y(p_lvl);
                                dist_to_segment(x, y, x_lo, ly, x_hi, ly) <= body_tol
                            })
                    }
                    _ => false,
                }
            }
        };
        if hit_body {
            return Some(DrawingHit {
                id: d.id,
                handle: HandleKind::Body,
            });
        }
    }
    None
}

/// Berechnet den Preis-Versatz eines Parallelkanals an der Mausposition `(x, y)`.
pub fn channel_offset_at(
    a: Anchor,
    b: Anchor,
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
    (x, y): (f64, f64),
    min_tick: f64,
) -> f64 {
    let cur_price = snap(view.y_to_price(y), min_tick);
    if view.is_log() && a.price > 0.0 && b.price > 0.0 {
        let min_pos = if min_tick.is_finite() && min_tick > 0.0 {
            min_tick
        } else {
            1e-9
        };
        let min_d = -(a.price.min(b.price)) + min_pos;
        let clamp_positive = |d: f64| -> f64 {
            let clamped = d.max(min_d);
            let snapped = snap(clamped, min_tick);
            if a.price + snapped > 0.0 && b.price + snapped > 0.0 {
                snapped
            } else {
                clamped
            }
        };
        let (Some(ax), Some(bx)) = (
            time_to_x(bars, bar_seconds, view, a.time),
            time_to_x(bars, bar_seconds, view, b.time),
        ) else {
            return clamp_positive(cur_price - a.price);
        };
        let dx = bx - ax;
        let t = if dx.abs() > 1e-6 { (x - ax) / dx } else { 0.5 };
        // Innerhalb `[0, 1]` direkt `(1 - t) * y(a + d) + t * y(b + d) == y`
        // lösen; außerhalb `[0, 1]` die verlängerte Basislinie im Log-Bildraum
        // um `y - base_y` verschieben und die streng monotone Mittelpunkts-
        // gleichung lösen, damit beide Kanten und der Griff positiv bleiben.
        let (t_solve, target_y) = if (0.0..=1.0).contains(&t) {
            (t, y)
        } else {
            let ay = view.price_to_y(a.price);
            let by = view.price_to_y(b.price);
            let base_y = ay + t * (by - ay);
            (0.5, 0.5 * (ay + by) + (y - base_y))
        };
        let eval = |d: f64| {
            (1.0 - t_solve) * view.price_to_y(a.price + d) + t_solve * view.price_to_y(b.price + d)
        };
        if eval(min_d) <= target_y {
            return clamp_positive(min_d);
        }
        let mut lo = min_d;
        let mut hi = (cur_price - a.price.min(b.price)).max(lo + min_pos);
        for _ in 0..40 {
            if eval(hi) <= target_y || !hi.is_finite() {
                break;
            }
            hi = if hi > 0.0 { hi * 2.0 } else { 1.0 };
        }
        if eval(hi) <= target_y && hi.is_finite() {
            for _ in 0..48 {
                let mid = 0.5 * (lo + hi);
                if eval(mid) > target_y {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return clamp_positive(0.5 * (lo + hi));
        }
        return clamp_positive(cur_price - a.price);
    }
    let Some(ax) = time_to_x(bars, bar_seconds, view, a.time) else {
        return cur_price - a.price;
    };
    let Some(bx) = time_to_x(bars, bar_seconds, view, b.time) else {
        return cur_price - a.price;
    };
    let dx = bx - ax;
    let t = if dx.abs() > 1e-6 { (x - ax) / dx } else { 0.5 };
    let base_price = a.price + t * (b.price - a.price);
    snap(cur_price - base_price, min_tick)
}

/// Zustand beim Ziehen einer Zeichnung oder eines ihrer Ankerpunkte.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingDrag {
    pub key: String,
    pub id: u64,
    pub handle: HandleKind,
    /// Ursprüngliche Form beim Drücken (kein Rundungsdrift beim Ziehen).
    pub origin: DrawingShape,
    /// Mausort beim Drücken in Zellen-Koordinaten.
    pub start_px: (f64, f64),
}

/// Berechnet die neue Form aus dem Ausgangszustand `drag.origin` und der
/// aktuellen Mausposition `cur_px`.
#[allow(clippy::too_many_arguments)]
pub fn apply_drag(
    drag: &DrawingDrag,
    bars: &[Bar],
    bar_seconds: i64,
    view: &Viewport,
    cur_px: (f64, f64),
    min_tick: f64,
    magnet: bool,
    shift: bool,
) -> DrawingShape {
    let (cur_x, cur_y) = cur_px;
    let (start_x, start_y) = drag.start_px;
    let delta_bars = (view.x_to_index(cur_x) - view.x_to_index(start_x)).round() as i64;
    let delta_y = cur_y - start_y;
    let delta_price = view.y_to_price(cur_y) - view.y_to_price(start_y);
    let min_pos = if min_tick.is_finite() && min_tick > 0.0 {
        min_tick
    } else {
        f64::MIN_POSITIVE
    };
    let move_price = |price: f64| -> f64 {
        if view.is_log() && price > 0.0 {
            // Verschiebung im Bildschirmraum bewahrt Höhe, Neigung und
            // Positivität aller Ankerpunkte auf der Log-Skala.
            let moved = view.y_to_price(view.price_to_y(price) + delta_y);
            if moved.is_finite() && moved > 0.0 {
                snap(moved, min_tick).max(min_pos)
            } else {
                price
            }
        } else {
            snap(price + delta_price, min_tick)
        }
    };
    let move_anchor = |a: Anchor| Anchor {
        time: shift_time(bars, bar_seconds, a.time, delta_bars),
        price: move_price(a.price),
    };
    let cur_anchor =
        || anchor_at(bars, bar_seconds, view, cur_px, min_tick, magnet).map(|(a, _)| a);

    match (&drag.origin, drag.handle) {
        (DrawingShape::HorizontalLine { .. }, _) => {
            let p = cur_anchor()
                .map(|a| a.price)
                .unwrap_or_else(|| snap(view.y_to_price(cur_y), min_tick));
            DrawingShape::HorizontalLine { price: p }
        }
        (DrawingShape::VerticalLine { time }, _) => {
            let t = x_to_time(bars, bar_seconds, view, cur_x).unwrap_or(*time);
            DrawingShape::VerticalLine { time: t }
        }
        (DrawingShape::Trendline { a, b }, HandleKind::AnchorA) => {
            let new_a = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *b, p, min_tick, shift, true))
                .unwrap_or(*a);
            DrawingShape::Trendline { a: new_a, b: *b }
        }
        (DrawingShape::Trendline { a, b }, HandleKind::AnchorB) => {
            let new_b = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *a, p, min_tick, shift, true))
                .unwrap_or(*b);
            DrawingShape::Trendline { a: *a, b: new_b }
        }
        (DrawingShape::Trendline { a, b }, _) => DrawingShape::Trendline {
            a: move_anchor(*a),
            b: move_anchor(*b),
        },
        (DrawingShape::Ray { a, b }, HandleKind::AnchorA) => {
            let new_a = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *b, p, min_tick, shift, true))
                .unwrap_or(*a);
            DrawingShape::Ray { a: new_a, b: *b }
        }
        (DrawingShape::Ray { a, b }, HandleKind::AnchorB) => {
            let new_b = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *a, p, min_tick, shift, true))
                .unwrap_or(*b);
            DrawingShape::Ray { a: *a, b: new_b }
        }
        (DrawingShape::Ray { a, b }, _) => DrawingShape::Ray {
            a: move_anchor(*a),
            b: move_anchor(*b),
        },
        (DrawingShape::Rectangle { a, b }, HandleKind::RectCorner { x_is_b, y_is_b }) => {
            let Some(p) = cur_anchor() else {
                return drag.origin.clone();
            };
            let (mut na, mut nb) = (*a, *b);
            if x_is_b {
                nb.time = p.time;
            } else {
                na.time = p.time;
            }
            if y_is_b {
                nb.price = p.price;
            } else {
                na.price = p.price;
            }
            DrawingShape::Rectangle { a: na, b: nb }
        }
        (DrawingShape::Rectangle { a, b }, _) => DrawingShape::Rectangle {
            a: move_anchor(*a),
            b: move_anchor(*b),
        },
        (DrawingShape::Channel { a, b, price_offset }, HandleKind::AnchorA) => {
            let mut new_a = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *b, p, min_tick, shift, false))
                .unwrap_or(*a);
            if new_a.time == b.time {
                new_a.time = a.time;
            }
            DrawingShape::Channel {
                a: new_a,
                b: *b,
                price_offset: *price_offset,
            }
        }
        (DrawingShape::Channel { a, b, price_offset }, HandleKind::AnchorB) => {
            let mut new_b = cur_anchor()
                .map(|p| constrain_anchor(bars, bar_seconds, view, *a, p, min_tick, shift, false))
                .unwrap_or(*b);
            if new_b.time == a.time {
                new_b.time = b.time;
            }
            DrawingShape::Channel {
                a: *a,
                b: new_b,
                price_offset: *price_offset,
            }
        }
        (DrawingShape::Channel { a, b, .. }, HandleKind::ChannelOffset) => {
            let offset = channel_offset_at(*a, *b, bars, bar_seconds, view, cur_px, min_tick);
            DrawingShape::Channel {
                a: *a,
                b: *b,
                price_offset: offset,
            }
        }
        (DrawingShape::Channel { a, b, price_offset }, _) => {
            let new_a = move_anchor(*a);
            let new_b = move_anchor(*b);
            let new_offset = if view.is_log() && a.price > 0.0 && a.price + *price_offset > 0.0 {
                let min_pos = if min_tick.is_finite() && min_tick > 0.0 {
                    min_tick
                } else {
                    1e-9
                };
                let min_d = -(new_a.price.min(new_b.price)) + min_pos;
                let raw = (move_price(a.price + *price_offset) - new_a.price).max(min_d);
                let snapped = snap(raw, min_tick);
                if new_a.price + snapped > 0.0 && new_b.price + snapped > 0.0 {
                    snapped
                } else {
                    raw
                }
            } else {
                *price_offset
            };
            DrawingShape::Channel {
                a: new_a,
                b: new_b,
                price_offset: new_offset,
            }
        }
        (DrawingShape::FibRetracement { a, b }, HandleKind::AnchorA) => {
            let new_a = cur_anchor().unwrap_or(*a);
            DrawingShape::FibRetracement { a: new_a, b: *b }
        }
        (DrawingShape::FibRetracement { a, b }, HandleKind::AnchorB) => {
            let new_b = cur_anchor().unwrap_or(*b);
            DrawingShape::FibRetracement { a: *a, b: new_b }
        }
        (DrawingShape::FibRetracement { a, b }, _) => DrawingShape::FibRetracement {
            a: move_anchor(*a),
            b: move_anchor(*b),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn push_stroke(
    scene: &mut Scene,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    width: f32,
    dashed: bool,
    scale: f64,
    ink: Ink,
    alpha: u8,
    clip: PlotRect,
) {
    let (dash, gap) = if dashed {
        (
            (DASH_LOGICAL * scale).max(2.0) as f32,
            (GAP_LOGICAL * scale).max(2.0) as f32,
        )
    } else {
        (0.0, 0.0)
    };
    scene.strokes.push(Stroke {
        x0: x0 as f32,
        y0: y0 as f32,
        x1: x1 as f32,
        y1: y1 as f32,
        width,
        dash,
        gap,
        ink,
        alpha,
        clip,
    });
}

/// Halbtransparente Fläche. Gemischt wird in linearer Helligkeit: Auf Schwarz
/// wirken 14 von 255 schon wie knapp ein Viertel, deshalb die kleinen Werte.
fn push_polygon_fill(scene: &mut Scene, poly: &[(f64, f64)], ink: Ink, alpha: u8, clip: PlotRect) {
    if poly.len() < 3 {
        return;
    }
    let p0 = (poly[0].0 as f32, poly[0].1 as f32);
    let mut i = 1;
    while i + 1 < poly.len() {
        let p1 = (poly[i].0 as f32, poly[i].1 as f32);
        let p2 = (poly[i + 1].0 as f32, poly[i + 1].1 as f32);
        let p3 = if i + 2 < poly.len() {
            let q = (poly[i + 2].0 as f32, poly[i + 2].1 as f32);
            i += 2;
            q
        } else {
            i += 1;
            p2
        };
        scene.fills.push(Fill {
            points: [p0, p1, p2, p3],
            ink,
            alpha,
            clip,
        });
    }
}

/// Runder Griff: farbiger Ring mit dem Grund des Charts in der Mitte.
fn push_handle(scene: &mut Scene, x: f64, y: f64, scale: f64, color: DrawingColor, clip: PlotRect) {
    let ring = (HANDLE_RING_LOGICAL * scale).max(1.0);
    let outer = (HANDLE_LOGICAL * scale).max(4.0 + 2.0 * ring);
    for (diameter, ink) in [
        (outer, Ink::Drawing(color)),
        (outer - 2.0 * ring, Ink::Background),
    ] {
        push_stroke(
            scene,
            x,
            y,
            x,
            y,
            diameter as f32,
            false,
            scale,
            ink,
            255,
            clip,
        );
    }
}

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

fn make_label(
    text: String,
    left: i64,
    top: i64,
    style: TextStyle,
    clip: PlotRect,
) -> Option<Label> {
    Some(Label {
        face: Default::default(),
        text,
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

/// Formatiert eine Zeitspanne kompakt auf Deutsch, etwa `2 h 15 min` oder
/// `3 Tage 4 h`.
pub fn format_duration(seconds: i64) -> String {
    let s = seconds.unsigned_abs();
    let days = s / 86_400;
    let hours = (s % 86_400) / 3_600;
    let mins = (s % 3_600) / 60;
    let day_word = if days == 1 { "Tag" } else { "Tage" };
    match (days, hours, mins) {
        (0, 0, 0) => format!("{s} s"),
        (0, 0, _) => format!("{mins} min"),
        (0, _, 0) => format!("{hours} h"),
        (0, _, _) => format!("{hours} h {mins} min"),
        (_, 0, _) => format!("{days} {day_word}"),
        _ => format!("{days} {day_word} {hours} h"),
    }
}

/// Knappe Schreibweise von [`format_duration`], etwa `2h 15m` oder `3T 4h`.
fn short_duration(long: &str) -> String {
    [
        (" Tage", "T"),
        (" Tag", "T"),
        (" min", "m"),
        (" h", "h"),
        (" s", "s"),
    ]
    .iter()
    .fold(long.to_owned(), |t, (from, to)| t.replace(from, to))
}

/// Zeichnet alle Zeichnungen, Entwürfe, Magnet-Markierung und aktive Messung
/// in `scene` (Koordinaten der Zelle) und liefert Achsen- sowie Flächenlabels
/// zurück, die [`crate::chart::chart_scene`] gegen das Fadenkreuz abstimmt.
#[allow(clippy::too_many_arguments)]
pub fn draw_layer(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    time_index: &TimeIndex,
    metrics: TextMetrics,
    format: PriceFormat,
    layer: &DrawingLayer<'_>,
) -> DrawingLabels {
    let mut out = DrawingLabels {
        price_axis: Vec::new(),
        time_axis: Vec::new(),
        plot: Vec::new(),
    };
    let p = layout.plot;
    if !p.is_drawable() {
        return out;
    }
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (w, h) = (i64::from(layout.width), i64::from(layout.height));
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let box_h = i64::from(layout.box_h);
    let scale = layout.scale;
    let price_clip = area(pw + 1, 0, w - pw - 1, ph);
    let tt = layout.time_top();
    let time_clip = area(0, tt + 1, w, h - tt - 1);

    let visible = if layer.hidden { &[] } else { layer.drawings };
    let iter = visible.iter().chain(layer.draft);
    let mut offscreen_top_y = pad_y;
    let mut offscreen_bot_y = ph - box_h - pad_y;

    for d in iter {
        if !d.is_valid() {
            continue;
        }
        let is_selected = layer.selected == Some(d.id);
        let is_hovered = layer.hovered == Some(d.id);
        let is_draft = layer.draft.is_some_and(|dr| dr.id == d.id);
        let dashed = d.style == LineStyle::Dashed;
        let stroke_w = d.width.px(scale) + if is_selected || is_hovered { 0.5 } else { 0.0 };
        let alpha = if is_draft { 215 } else { 255 };
        let ink = Ink::Drawing(d.color);

        match d.shape {
            DrawingShape::HorizontalLine { price } => {
                let row = view.local_row(price);
                if (0..ph).contains(&row) {
                    let y = row as f64 + 0.5;
                    push_stroke(
                        scene, 0.0, y, pw as f64, y, stroke_w, dashed, scale, ink, alpha, p,
                    );
                    let top = (row - (box_h - 1) / 2).clamp(0, (ph - box_h).max(0));
                    let text = format.exact_text(price);
                    if let Some(lab) =
                        make_label(text, pw + 1 + pad_x, top, TextStyle::OnLine, price_clip)
                    {
                        out.price_axis.push((top, ink, lab));
                    }
                    if is_selected || is_hovered {
                        push_handle(scene, pw as f64 * 0.5, y, scale, d.color, p);
                    }
                } else if !is_draft && ph >= box_h && pw > 2 * pad_x {
                    // Außerhalb der Ansicht: Randhinweis ▲/▼ wie bei eigenen Linien.
                    let (mark, top_opt) = if row < 0 {
                        let y = offscreen_top_y;
                        if y + box_h <= ph {
                            offscreen_top_y += box_h + 1;
                            ("▲", Some(y))
                        } else {
                            ("▲", None)
                        }
                    } else {
                        let y = offscreen_bot_y;
                        if y >= 0 {
                            offscreen_bot_y -= box_h + 1;
                            ("▼", Some(y))
                        } else {
                            ("▼", None)
                        }
                    };
                    if let Some(top) = top_opt {
                        let text = format!("{mark} {}", format.exact_text(price));
                        let box_w =
                            (i64::from(metrics.box_width(&text, scale)) + 2 * pad_x).min(pw);
                        let left = (pw - box_w - pad_x).max(0);
                        if let Some(lab) =
                            make_label(text, left + pad_x, top, TextStyle::Drawing(d.color), p)
                        {
                            out.plot.push(((left, top, box_w, box_h), lab));
                        }
                    }
                }
            }
            DrawingShape::VerticalLine { time } => {
                if let Some(vx) = time_to_x(bars, layer.bar_seconds, view, time)
                    && vx >= 0.0
                    && vx < pw as f64
                {
                    let x = vx.floor() + 0.5;
                    push_stroke(
                        scene, x, 0.0, x, ph as f64, stroke_w, dashed, scale, ink, alpha, p,
                    );
                    let text = time_index.short_time(time);
                    let text_w = i64::from(metrics.box_width(&text, scale));
                    let box_w = text_w + 2 * pad_x;
                    let left =
                        ((x - box_w as f64 * 0.5).round() as i64).clamp(0, (w - box_w).max(0));
                    if let Some(lab) = make_label(
                        text,
                        left + pad_x,
                        tt + 1 + pad_y,
                        TextStyle::OnLine,
                        time_clip,
                    ) {
                        out.time_axis.push((left, box_w, ink, lab));
                    }
                    if is_selected || is_hovered {
                        push_handle(scene, x, ph as f64 * 0.5, scale, d.color, p);
                    }
                }
            }
            DrawingShape::Trendline { a, b } => {
                if let (Some(ax), Some(bx)) = (
                    time_to_x(bars, layer.bar_seconds, view, a.time),
                    time_to_x(bars, layer.bar_seconds, view, b.time),
                ) {
                    let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                    if let Some((x0, y0, x1, y1)) = clip_segment(ax, ay, bx, by, p) {
                        push_stroke(
                            scene, x0, y0, x1, y1, stroke_w, dashed, scale, ink, alpha, p,
                        );
                    }
                    if is_selected || is_hovered || is_draft {
                        push_handle(scene, ax, ay, scale, d.color, p);
                        push_handle(scene, bx, by, scale, d.color, p);
                    }
                }
            }
            DrawingShape::Ray { a, b } => {
                if let (Some(ax), Some(bx)) = (
                    time_to_x(bars, layer.bar_seconds, view, a.time),
                    time_to_x(bars, layer.bar_seconds, view, b.time),
                ) {
                    let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                    if let Some((x0, y0, x1, y1)) = clip_ray(ax, ay, bx, by, p) {
                        push_stroke(
                            scene, x0, y0, x1, y1, stroke_w, dashed, scale, ink, alpha, p,
                        );
                    }
                    if is_selected || is_hovered || is_draft {
                        push_handle(scene, ax, ay, scale, d.color, p);
                        push_handle(scene, bx, by, scale, d.color, p);
                    }
                }
            }
            DrawingShape::Rectangle { a, b } => {
                if let (Some(ax), Some(bx)) = (
                    time_to_x(bars, layer.bar_seconds, view, a.time),
                    time_to_x(bars, layer.bar_seconds, view, b.time),
                ) {
                    let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                    let (x_lo, x_hi) = (ax.min(bx), ax.max(bx));
                    let (y_lo, y_hi) = (ay.min(by), ay.max(by));
                    let clipped = clip_polygon(
                        vec![(x_lo, y_lo), (x_hi, y_lo), (x_hi, y_hi), (x_lo, y_hi)],
                        p,
                    );
                    push_polygon_fill(scene, &clipped, ink, if is_draft { 10 } else { 14 }, p);
                    for (sx0, sy0, sx1, sy1) in [
                        (x_lo, y_lo, x_hi, y_lo),
                        (x_hi, y_lo, x_hi, y_hi),
                        (x_hi, y_hi, x_lo, y_hi),
                        (x_lo, y_hi, x_lo, y_lo),
                    ] {
                        if let Some((cx0, cy0, cx1, cy1)) = clip_segment(sx0, sy0, sx1, sy1, p) {
                            push_stroke(
                                scene, cx0, cy0, cx1, cy1, stroke_w, dashed, scale, ink, alpha, p,
                            );
                        }
                    }
                    if is_selected || is_hovered || is_draft {
                        for (hx, hy) in [(ax, ay), (bx, ay), (bx, by), (ax, by)] {
                            push_handle(scene, hx, hy, scale, d.color, p);
                        }
                    }
                }
            }
            DrawingShape::Channel { a, b, price_offset } => {
                if let (Some(ax), Some(bx)) = (
                    time_to_x(bars, layer.bar_seconds, view, a.time),
                    time_to_x(bars, layer.bar_seconds, view, b.time),
                ) {
                    let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                    let (ay2, by2) = (
                        view.price_to_y(a.price + price_offset),
                        view.price_to_y(b.price + price_offset),
                    );
                    let clipped = clip_polygon(vec![(ax, ay), (bx, by), (bx, by2), (ax, ay2)], p);
                    push_polygon_fill(scene, &clipped, ink, if is_draft { 9 } else { 12 }, p);
                    if let Some((x0, y0, x1, y1)) = clip_segment(ax, ay, bx, by, p) {
                        push_stroke(
                            scene, x0, y0, x1, y1, stroke_w, dashed, scale, ink, alpha, p,
                        );
                    }
                    if let Some((x0, y0, x1, y1)) = clip_segment(ax, ay2, bx, by2, p) {
                        push_stroke(
                            scene, x0, y0, x1, y1, stroke_w, dashed, scale, ink, alpha, p,
                        );
                    }
                    let (am, bm) = ((ay + ay2) * 0.5, (by + by2) * 0.5);
                    if let Some((x0, y0, x1, y1)) = clip_segment(ax, am, bx, bm, p) {
                        push_stroke(
                            scene,
                            x0,
                            y0,
                            x1,
                            y1,
                            (stroke_w * 0.85).max(1.0),
                            true,
                            scale,
                            ink,
                            165,
                            p,
                        );
                    }
                    if is_selected || is_hovered || is_draft {
                        push_handle(scene, ax, ay, scale, d.color, p);
                        push_handle(scene, bx, by, scale, d.color, p);
                        let (hx, hy) = channel_handle_pos(a, b, price_offset, ax, bx, view);
                        push_handle(scene, hx, hy, scale, d.color, p);
                    }
                }
            }
            DrawingShape::FibRetracement { a, b } => {
                if let (Some(ax), Some(bx)) = (
                    time_to_x(bars, layer.bar_seconds, view, a.time),
                    time_to_x(bars, layer.bar_seconds, view, b.time),
                ) {
                    let (ay, by) = (view.price_to_y(a.price), view.price_to_y(b.price));
                    let (x_lo, x_hi) = (ax.min(bx), ax.max(bx));
                    // Dezente gestrichelte Ankerdiagonale.
                    if let Some((x0, y0, x1, y1)) = clip_segment(ax, ay, bx, by, p) {
                        push_stroke(
                            scene,
                            x0,
                            y0,
                            x1,
                            y1,
                            (1.0 * scale).max(1.0) as f32,
                            true,
                            scale,
                            ink,
                            130,
                            p,
                        );
                    }
                    let mut prev_y: Option<f64> = None;
                    for (idx, &lvl) in FIB_LEVELS.iter().enumerate() {
                        let p_lvl = b.price + (a.price - b.price) * lvl;
                        let ly = view.price_to_y(p_lvl);
                        if let Some(py) = prev_y {
                            let band_alpha = if idx % 2 == 1 { 6 } else { 3 };
                            let clipped = clip_polygon(
                                vec![(x_lo, py), (x_hi, py), (x_hi, ly), (x_lo, ly)],
                                p,
                            );
                            push_polygon_fill(scene, &clipped, ink, band_alpha, p);
                        }
                        prev_y = Some(ly);
                        let level_w = if (lvl - 0.5).abs() < 1e-6 || (lvl - 0.618).abs() < 1e-6 {
                            stroke_w
                        } else {
                            (stroke_w * 0.85).max(1.0)
                        };
                        if let Some((x0, y0, x1, y1)) = clip_segment(x_lo, ly, x_hi, ly, p) {
                            push_stroke(
                                scene, x0, y0, x1, y1, level_w, dashed, scale, ink, alpha, p,
                            );
                        }
                    }
                    // Beschriftungen nur, wenn der Bereich horizontal im sichtbaren
                    // Chart liegt, nach Wichtigkeit (0, 1, 0.5, 0.618 …), damit eng
                    // liegende Stufen niemals übereinander stehen.
                    if x_hi >= 0.0 && x_lo <= pw as f64 {
                        const LABEL_PRIORITY: [f64; 7] =
                            [0.0, 1.0, 0.5, 0.618, 0.382, 0.236, 0.786];
                        let mut placed_tops: Vec<i64> = Vec::with_capacity(LABEL_PRIORITY.len());
                        let min_gap = box_h + (2.0 * scale).round().max(1.0) as i64;
                        let left = x_lo.max(0.0).round() as i64;
                        for &lvl in &LABEL_PRIORITY {
                            let p_lvl = b.price + (a.price - b.price) * lvl;
                            let ly = view.price_to_y(p_lvl);
                            let ly_i = ly.round() as i64;
                            if ly_i < 0 || ly_i > ph || left >= pw {
                                continue;
                            }
                            let top = if ly_i - box_h >= 0 {
                                ly_i - box_h
                            } else {
                                ly_i + (2.0 * scale).round().max(1.0) as i64
                            };
                            if top < 0
                                || top + box_h > ph
                                || placed_tops.iter().any(|&pt| (pt - top).abs() < min_gap)
                            {
                                continue;
                            }
                            let text = format!("{lvl:.3} ({})", format.exact_text(p_lvl));
                            let box_w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
                            if left + box_w <= pw
                                && let Some(lab) = make_label(
                                    text,
                                    left + pad_x,
                                    top,
                                    TextStyle::Drawing(d.color),
                                    p,
                                )
                            {
                                placed_tops.push(top);
                                out.plot.push(((left, top, box_w, box_h), lab));
                            }
                        }
                    }
                    if is_selected || is_hovered || is_draft {
                        push_handle(scene, ax, ay, scale, d.color, p);
                        push_handle(scene, bx, by, scale, d.color, p);
                    }
                }
            }
        }
    }

    // Magnet-Fangpunkt als kleiner Akzent-Ring.
    if let Some(snap_a) = layer.magnet_snap
        && let Some(sx) = time_to_x(bars, layer.bar_seconds, view, snap_a.time)
    {
        let sy = view.price_to_y(snap_a.price);
        if (0.0..pw as f64).contains(&sx) && (0.0..ph as f64).contains(&sy) {
            push_handle(scene, sx, sy, scale, DrawingColor::Amber, p);
        }
    }

    // Flüchtiges Messwerkzeug.
    if let Some(m) = layer.measure
        && let (Some(ax), Some(bx)) = (
            time_to_x(bars, layer.bar_seconds, view, m.a.time),
            time_to_x(bars, layer.bar_seconds, view, m.b.time),
        )
    {
        let (ay, by) = (view.price_to_y(m.a.price), view.price_to_y(m.b.price));
        let color = if m.b.price >= m.a.price {
            DrawingColor::Teal
        } else {
            DrawingColor::Red
        };
        let ink = Ink::Drawing(color);
        let (x_lo, x_hi) = (ax.min(bx), ax.max(bx));
        let (y_lo, y_hi) = (ay.min(by), ay.max(by));
        let clipped = clip_polygon(
            vec![(x_lo, y_lo), (x_hi, y_lo), (x_hi, y_hi), (x_lo, y_hi)],
            p,
        );
        push_polygon_fill(scene, &clipped, ink, 6, p);
        // Feiner Rahmen, darin ein Pfeil vom Start- zum Zielpreis.
        let thin = scale.max(1.0) as f32;
        let mut line = |(x0, y0): (f64, f64), (x1, y1): (f64, f64), width: f32, alpha: u8| {
            if let Some((cx0, cy0, cx1, cy1)) = clip_segment(x0, y0, x1, y1, p) {
                push_stroke(
                    scene, cx0, cy0, cx1, cy1, width, false, scale, ink, alpha, p,
                );
            }
        };
        let corners = [(x_lo, y_lo), (x_hi, y_lo), (x_hi, y_hi), (x_lo, y_hi)];
        for i in 0..4 {
            line(corners[i], corners[(i + 1) % 4], thin, 110);
        }
        let mid_x = ((ax + bx) * 0.5).floor() + 0.5;
        let head = 4.5 * scale;
        if y_hi - y_lo > 3.0 * head {
            let w_line = (1.25 * scale).max(1.0) as f32;
            let back = if by > ay { -head } else { head };
            line((mid_x, ay), (mid_x, by), w_line, 255);
            for side in [-head, head] {
                line((mid_x, by), (mid_x + side, by + back), w_line, 255);
            }
        }
        // Info-Kasten mit Preisdifferenz, Prozent, Kerzenzahl und Zeitspanne.
        let diff = m.b.price - m.a.price;
        let sign = if diff >= 0.0 { "+" } else { "-" };
        let pct = if m.a.price.abs() > 1e-12 {
            let pct_val = diff / m.a.price * 100.0;
            format!("  {:+.2}%", pct_val)
        } else {
            String::new()
        };
        let line1 = format!("{sign}{}{pct}", format.exact_text(diff.abs()));
        let idx_a = time_to_index(bars, layer.bar_seconds, m.a.time).unwrap_or(0.0);
        let idx_b = time_to_index(bars, layer.bar_seconds, m.b.time).unwrap_or(0.0);
        let bar_count = (idx_b - idx_a).abs().round() as i64;
        let dur = format_duration(m.b.time - m.a.time);
        let bars_word = if bar_count == 1 { "Kerze" } else { "Kerzen" };
        // In einer schmalen Zelle wird die Dauer knapper oder entfällt, damit
        // Preis und Prozent stehen bleiben.
        let width = |t: &str| i64::from(metrics.box_width(t, scale));
        let count = format!("{bar_count} {bars_word}");
        let line2 = [
            format!("{count} · {dur}"),
            format!("{count} · {}", short_duration(&dur)),
            count,
        ]
        .into_iter()
        .find(|t| width(t) + 2 * pad_x <= pw)
        .unwrap_or_default();
        let w1 = width(&line1);
        let w2 = width(&line2);
        let box_w = w1.max(w2) + 2 * pad_x;
        let box_total_h = 2 * box_h + 2 * pad_y;
        if box_w <= pw && box_total_h <= ph {
            let cx = ((x_lo + x_hi) * 0.5).round() as i64;
            let margin_x = if box_w + 2 * pad_x <= pw { pad_x } else { 0 };
            let left = (cx - box_w / 2).clamp(margin_x, pw - box_w - margin_x);
            let gap = pad_y.max(4);
            let top = if m.b.price >= m.a.price && y_lo as i64 - box_total_h - gap >= 0 {
                y_lo as i64 - box_total_h - gap
            } else if (y_hi as i64 + gap + box_total_h) <= ph {
                y_hi as i64 + gap
            } else {
                ((y_lo + y_hi) * 0.5).round() as i64 - box_total_h / 2
            }
            .clamp(0, ph - box_total_h);
            // Die Messung gilt nur kurz: Beschriftungen darunter weichen.
            out.plot.retain(|((x, y, w, h), _)| {
                x + w <= left || *x >= left + box_w || y + h <= top || *y >= top + box_total_h
            });
            if let Some(lab1) = make_label(
                line1,
                left + pad_x,
                top + pad_y,
                TextStyle::Drawing(color),
                p,
            ) {
                out.plot.push(((left, top, box_w, box_h + pad_y), lab1));
            }
            if let Some(lab2) = make_label(
                line2,
                left + pad_x,
                top + pad_y + box_h,
                TextStyle::Strong,
                p,
            ) {
                out.plot
                    .push(((left, top + pad_y + box_h, box_w, box_h + pad_y), lab2));
            }
        }
    }

    out
}

/// Treffer in der schwebenden Kontextleiste einer markierten Zeichnung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawingBarHit {
    Color(DrawingColor),
    ToggleStyle,
    ToggleWidth,
    Delete,
}

/// Schwebende Kontextleiste für die aktuell markierte Zeichnung (oben mittig
/// über der aktiven Chart-Fläche).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingBarLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    scale: f64,
    /// `(left, top, w, h, hit)` in Fensterkoordinaten (physisch).
    items: Vec<(i64, i64, i64, i64, DrawingBarHit)>,
    /// x der Haarlinien zwischen Farben, Linie und Löschen.
    dividers: [i64; 2],
}

impl DrawingBarLayout {
    /// Baut die Kontextleiste zentriert im oberen Bereich der Zelle `cell`.
    /// `None`, wenn die Fläche zu schmal ist.
    pub fn new(cell: PlotRect, scale: f64, _metrics: TextMetrics) -> Option<DrawingBarLayout> {
        if !cell.is_drawable() {
            return None;
        }
        let scale = normalize_scale(scale);
        let px = |logical: f64, least: i64| ((logical * scale).round() as i64).max(least);
        let pad_x = px(PAD_X_LOGICAL, 0);
        let pad_y = px(PAD_Y_LOGICAL, 0);
        let swatch = px(18.0, 12);
        let gap = px(4.0, 2);
        let btn = px(26.0, 18);
        let btn_h = px(24.0, 18);
        let sep = px(13.0, 7);

        let colors = DrawingColor::ALL.len() as i64;
        let colors_w = colors * swatch + (colors - 1) * gap;
        let total_w = 2 * pad_x + colors_w + 2 * sep + 3 * btn + gap;
        let total_h = btn_h + 2 * pad_y;
        let margin = px(8.0, 0);
        if total_w + 2 * margin > i64::from(cell.width)
            || total_h + 2 * margin > i64::from(cell.height)
        {
            return None;
        }
        let x0 = i64::from(cell.x0) + (i64::from(cell.width) - total_w) / 2;
        let y0 = i64::from(cell.y0) + margin;
        let btn_y = y0 + pad_y;

        let mut items = Vec::with_capacity(DrawingColor::ALL.len() + 3);
        let mut cx = x0 + pad_x;
        let sw_y = y0 + (total_h - swatch) / 2;
        for c in DrawingColor::ALL {
            items.push((cx, sw_y, swatch, swatch, DrawingBarHit::Color(c)));
            cx += swatch + gap;
        }
        cx = cx - gap + sep;
        let first_line = cx - sep / 2;
        items.push((cx, btn_y, btn, btn_h, DrawingBarHit::ToggleStyle));
        cx += btn + gap;
        items.push((cx, btn_y, btn, btn_h, DrawingBarHit::ToggleWidth));
        cx += btn + sep;
        let second_line = cx - sep / 2;
        items.push((cx, btn_y, btn, btn_h, DrawingBarHit::Delete));

        Some(DrawingBarLayout {
            x0,
            y0,
            width: total_w,
            height: total_h,
            scale,
            items,
            dividers: [first_line, second_line],
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<DrawingBarHit> {
        self.items
            .iter()
            .find(|&&(ix, iy, iw, ih, _)| {
                (ix as f64..(ix + iw) as f64).contains(&x)
                    && (iy as f64..(iy + ih) as f64).contains(&y)
            })
            .map(|&(.., hit)| hit)
    }

    /// Rechteck `(x, y, w, h)` und Tooltip-Text für den getroffenen Eintrag.
    pub fn tooltip_at(
        &self,
        x: f64,
        y: f64,
        drawing: &Drawing,
    ) -> Option<((i64, i64, i64, i64), String)> {
        let &(ix, iy, iw, ih, hit) = self.items.iter().find(|&&(ix, iy, iw, ih, _)| {
            (ix as f64..(ix + iw) as f64).contains(&x) && (iy as f64..(iy + ih) as f64).contains(&y)
        })?;
        let text = match hit {
            DrawingBarHit::Color(c) => format!("Farbe: {}", c.label()),
            DrawingBarHit::ToggleStyle => match drawing.style {
                LineStyle::Solid => "Gestrichelt zeichnen".into(),
                LineStyle::Dashed => "Durchgezogen zeichnen".into(),
            },
            DrawingBarHit::ToggleWidth => match drawing.width {
                StrokeWidth::Thin => "Dicker zeichnen".into(),
                StrokeWidth::Medium => "Dünner zeichnen".into(),
            },
            DrawingBarHit::Delete => "Zeichnung löschen (Entf)".into(),
        };
        Some(((ix, iy, iw, ih), text))
    }
}

/// Zeichnet die schwebende Kontextleiste für `drawing` über alles andere.
pub fn drawing_bar_scene(
    l: &DrawingBarLayout,
    drawing: &Drawing,
    hover: Option<DrawingBarHit>,
    scene: &mut Scene,
) {
    /// Helles Grau für gewählte Angaben.
    const STRONG: Ink = Ink::Drawing(DrawingColor::Gray);
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let clip = area(l.x0, l.y0, l.width, l.height);
    let px = |logical: f64| (logical * l.scale).round() as i64;
    let hair = l.scale.round().max(1.0) as i64;
    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);
    for x in l.dividers {
        let line = (x, l.y0 + px(9.0), hair, l.height - 2 * px(9.0));
        ui::surface(scene, line, l.scale, 0.0, Ink::Axis);
    }

    for &(ix, iy, iw, ih, hit) in &l.items {
        let is_hover = hover == Some(hit);
        let rect = (ix, iy, iw, ih);
        let (left, mid) = (ix as f64 + 5.0 * l.scale, iy as f64 + ih as f64 * 0.5);
        let right = (ix + iw) as f64 - 5.0 * l.scale;
        if is_hover && !matches!(hit, DrawingBarHit::Color(_)) {
            ui::surface(scene, rect, l.scale, ui::ROW_RADIUS, Ink::HoverBack);
        }
        match hit {
            DrawingBarHit::Color(c) => {
                let chosen = drawing.color == c;
                let mut disc = |diameter: f64, ink: Ink| {
                    let (x, y) = (ix as f32 + iw as f32 * 0.5, mid as f32);
                    scene.ui_strokes.push(Stroke {
                        x0: x,
                        y0: y,
                        x1: x,
                        y1: y,
                        width: diameter as f32,
                        dash: 0.0,
                        gap: 0.0,
                        ink,
                        alpha: 255,
                        clip,
                    });
                };
                if chosen || is_hover {
                    let ring = 1.5 * l.scale;
                    disc(iw as f64, if chosen { STRONG } else { Ink::Edge });
                    disc(iw as f64 - 2.0 * ring, Ink::PopupBack);
                }
                disc(12.0 * l.scale, Ink::Drawing(c));
            }
            // Zeigt die Linie, wie sie jetzt gezeichnet ist.
            DrawingBarHit::ToggleStyle => {
                let (dash, gap) = match drawing.style {
                    LineStyle::Solid => (0.0, 0.0),
                    LineStyle::Dashed => (4.0 * l.scale, 2.0 * l.scale),
                };
                scene.ui_strokes.push(Stroke {
                    x0: left as f32,
                    y0: mid as f32,
                    x1: right as f32,
                    y1: mid as f32,
                    width: (1.5 * l.scale).max(1.0) as f32,
                    dash: dash as f32,
                    gap: gap as f32,
                    ink: STRONG,
                    alpha: 255,
                    clip,
                });
            }
            // Dünne und dicke Linie untereinander, die gewählte hell.
            DrawingBarHit::ToggleWidth => {
                let (x, w) = (left.round() as i64, (right - left).round() as i64);
                for (width, y, h) in [
                    (StrokeWidth::Thin, -5.0, 1.0),
                    (StrokeWidth::Medium, 1.0, 3.0),
                ] {
                    let ink = if drawing.width == width {
                        STRONG
                    } else {
                        Ink::Edge
                    };
                    let line = (x, mid.round() as i64 + px(y), w, px(h).max(1));
                    ui::surface(scene, line, l.scale, 1.5, ink);
                }
            }
            DrawingBarHit::Delete => {
                let ink = if is_hover {
                    Ink::Drawing(DrawingColor::Red)
                } else {
                    Ink::Icon
                };
                draw_rail_icon(scene, rect, RailHit::Delete, false, ink, l.scale, clip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn sample_bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| Bar {
                time: 1_796_000_000 + 300 * i as i64,
                open: 100.0 + i as f64 * 0.5,
                high: 102.0 + i as f64 * 0.5,
                low: 98.0 + i as f64 * 0.5,
                close: 101.0 + i as f64 * 0.5,
                volume: 0.0,
            })
            .collect()
    }

    fn sample_view(bars: &[Bar]) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 400,
        };
        Viewport::start(bars, plot, 1.0, 0.01)
    }

    #[test]
    fn time_index_round_trips_inside_between_and_outside_bars() {
        let bars = sample_bars(50);
        // Exakte Kerze.
        assert_eq!(time_to_index(&bars, 300, bars[10].time), Some(10.5));
        // Zwischen Kerze 10 und 11 (halber Schritt): 11.0.
        assert_eq!(time_to_index(&bars, 300, bars[10].time + 150), Some(11.0));
        // Rechts nach der letzten Kerze (+2 Schritte).
        assert_eq!(time_to_index(&bars, 300, bars[49].time + 600), Some(51.5));
        // Links vor Kerze 0 (-3 Schritte).
        assert_eq!(time_to_index(&bars, 300, bars[0].time - 900), Some(-2.5));
        assert_eq!(time_to_index(&[], 300, 0), None);

        let view = sample_view(&bars);
        for i in [10, 25, 49] {
            let x = time_to_x(&bars, 300, &view, bars[i].time).unwrap();
            assert_eq!(x_to_time(&bars, 300, &view, x), Some(bars[i].time));
        }
    }

    #[test]
    fn magnet_snaps_to_nearest_ohlc_within_radius() {
        let bars = sample_bars(50);
        let view = sample_view(&bars);
        let i = 45;
        let x = time_to_x(&bars, 300, &view, bars[i].time).unwrap();
        let y_high = view.price_to_y(bars[i].high);
        let (a, snapped) = anchor_at(&bars, 300, &view, (x, y_high + 3.0), 0.01, true).unwrap();
        assert!(snapped);
        assert_eq!(a.time, bars[i].time);
        assert_eq!(a.price, bars[i].high);

        // Ohne Magnet kein Einrasten auf das High.
        let (a_free, snapped_free) =
            anchor_at(&bars, 300, &view, (x, y_high + 10.0), 0.01, false).unwrap();
        assert!(!snapped_free);
        assert_ne!(a_free.price, bars[i].high);
    }

    #[test]
    fn clip_segment_ray_and_polygon_stay_strictly_inside_plot() {
        let rect = PlotRect {
            x0: 10,
            y0: 20,
            width: 100,
            height: 80,
        };
        let seg = clip_segment(-40.0, 60.0, 160.0, 60.0, rect).unwrap();
        assert_eq!(seg, (10.0, 60.0, 110.0, 60.0));
        assert!(clip_segment(0.0, 0.0, 5.0, 5.0, rect).is_none());

        // Strahl startet links draußen und durchquert das Rechteck.
        let ray = clip_ray(-20.0, 50.0, 0.0, 50.0, rect).unwrap();
        assert_eq!(ray, (10.0, 50.0, 110.0, 50.0));
        // Strahl in die falsche Richtung verfehlt.
        assert!(clip_ray(-20.0, 50.0, -30.0, 50.0, rect).is_none());

        // Polygon über alle Ränder hinaus wird sauber zugeschnitten.
        let poly = clip_polygon(
            vec![(0.0, 0.0), (200.0, 0.0), (200.0, 200.0), (0.0, 200.0)],
            rect,
        );
        assert_eq!(poly.len(), 4);
        for (px, py) in poly {
            assert!((10.0..=110.0).contains(&px) && (20.0..=100.0).contains(&py));
        }
    }

    #[test]
    fn hit_test_prefers_selected_handles_and_detects_all_shapes() {
        let bars = sample_bars(60);
        let view = sample_view(&bars);
        let a = Anchor {
            time: bars[30].time,
            price: bars[30].low,
        };
        let b = Anchor {
            time: bars[50].time,
            price: bars[50].high,
        };
        let trend = Drawing {
            id: 1,
            shape: DrawingShape::Trendline { a, b },
            color: DrawingColor::Blue,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        };
        let hline = Drawing {
            id: 2,
            shape: DrawingShape::HorizontalLine { price: a.price },
            color: DrawingColor::Amber,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        };
        let ax = time_to_x(&bars, 300, &view, a.time).unwrap();
        let ay = view.price_to_y(a.price);
        let bx = time_to_x(&bars, 300, &view, b.time).unwrap();
        let by = view.price_to_y(b.price);

        // Ohne Auswahl trifft die obere Linie (id 2), aber am Griff B trifft Trendline (id 1).
        assert_eq!(
            hit_test(
                &[trend.clone(), hline.clone()],
                &bars,
                300,
                &view,
                (bx, by),
                None
            ),
            Some(DrawingHit {
                id: 1,
                handle: HandleKind::AnchorB,
            })
        );
        // Ist Trendline markiert, gewinnt ihr Griff A sogar über der jüngeren H-Linie.
        assert_eq!(
            hit_test(
                &[trend.clone(), hline.clone()],
                &bars,
                300,
                &view,
                (ax, ay),
                Some(1)
            ),
            Some(DrawingHit {
                id: 1,
                handle: HandleKind::AnchorA,
            })
        );
        // Mitte der Trendlinie trifft Body.
        assert_eq!(
            hit_test(
                &[trend],
                &bars,
                300,
                &view,
                ((ax + bx) * 0.5, (ay + by) * 0.5),
                None
            ),
            Some(DrawingHit {
                id: 1,
                handle: HandleKind::Body,
            })
        );
    }

    #[test]
    fn dragging_a_body_moves_both_anchors_without_drift() {
        let bars = sample_bars(60);
        let view = sample_view(&bars);
        let a = Anchor {
            time: bars[30].time,
            price: 115.0,
        };
        let b = Anchor {
            time: bars[40].time,
            price: 120.0,
        };
        let origin = DrawingShape::Trendline { a, b };
        let ax = time_to_x(&bars, 300, &view, a.time).unwrap();
        let ay = view.price_to_y(a.price);
        let drag = DrawingDrag {
            key: "SPY".into(),
            id: 1,
            handle: HandleKind::Body,
            origin: origin.clone(),
            start_px: (ax, ay),
        };
        let target_x = time_to_x(&bars, 300, &view, bars[35].time).unwrap();
        let target_y = view.price_to_y(117.0);
        let moved = apply_drag(
            &drag,
            &bars,
            300,
            &view,
            (target_x, target_y),
            0.01,
            false,
            false,
        );
        assert_eq!(
            moved,
            DrawingShape::Trendline {
                a: Anchor {
                    time: bars[35].time,
                    price: 117.0,
                },
                b: Anchor {
                    time: bars[45].time,
                    price: 122.0,
                },
            }
        );
        // Zurück zum Ausgangspunkt: exakt die ursprüngliche Form.
        let back = apply_drag(&drag, &bars, 300, &view, (ax, ay), 0.01, false, false);
        assert_eq!(back, origin);
    }

    #[test]
    fn draw_layer_and_drawing_bar_render_cleanly() {
        let bars = sample_bars(60);
        let layout = ChartLayout::new(900, 500, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let tz = TimeZone::get("America/New_York").unwrap();
        let index = TimeIndex::new(&bars, tz, 300);
        let a = Anchor {
            time: bars[30].time,
            price: bars[30].low,
        };
        let b = Anchor {
            time: bars[50].time,
            price: bars[50].high,
        };
        let drawings = [
            Drawing {
                id: 1,
                shape: DrawingShape::HorizontalLine { price: b.price },
                color: DrawingColor::Blue,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
            },
            Drawing {
                id: 2,
                shape: DrawingShape::VerticalLine { time: a.time },
                color: DrawingColor::Amber,
                style: LineStyle::Dashed,
                width: StrokeWidth::Thin,
            },
            Drawing {
                id: 3,
                shape: DrawingShape::Channel {
                    a,
                    b,
                    price_offset: 3.0,
                },
                color: DrawingColor::Teal,
                style: LineStyle::Solid,
                width: StrokeWidth::Medium,
            },
            Drawing {
                id: 4,
                shape: DrawingShape::FibRetracement { a, b },
                color: DrawingColor::Violet,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
            },
        ];
        let mut scene = Scene::default();
        let layer = DrawingLayer {
            bar_seconds: 300,
            drawings: &drawings,
            draft: None,
            selected: Some(3),
            hovered: None,
            measure: Some(MeasureOverlay { a, b }),
            magnet_snap: Some(a),
            hidden: false,
        };
        let labels = draw_layer(
            &mut scene,
            &bars,
            &view,
            &layout,
            &index,
            METRICS,
            PriceFormat::Decimal(2),
            &layer,
        );
        assert!(!scene.strokes.is_empty());
        assert!(!scene.fills.is_empty());
        assert_eq!(labels.price_axis.len(), 1);
        assert_eq!(labels.time_axis.len(), 1);
        assert!(!labels.plot.is_empty());

        let bar_l = DrawingBarLayout::new(layout.plot, 1.0, METRICS).unwrap();
        assert_eq!(
            bar_l.hit(bar_l.x0 as f64 + 12.0, bar_l.y0 as f64 + 12.0),
            Some(DrawingBarHit::Color(DrawingColor::Blue))
        );
        drawing_bar_scene(
            &bar_l,
            &drawings[2],
            Some(DrawingBarHit::Delete),
            &mut scene,
        );
        assert!(scene.passes().iter().any(|p| !p.ui_strokes.is_empty()));
    }

    #[test]
    fn drawing_json_round_trips() {
        let d = Drawing {
            id: 42,
            shape: DrawingShape::Channel {
                a: Anchor {
                    time: 1_796_000_000,
                    price: 540.25,
                },
                b: Anchor {
                    time: 1_796_003_600,
                    price: 548.5,
                },
                price_offset: -4.0,
            },
            color: DrawingColor::Teal,
            style: LineStyle::Dashed,
            width: StrokeWidth::Medium,
        };
        let json = serde_json::to_string(&d).unwrap();
        let back: Drawing = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn duration_formats_cleanly() {
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(900), "15 min");
        assert_eq!(format_duration(8100), "2 h 15 min");
        assert_eq!(format_duration(90_000), "1 Tag 1 h");
        assert_eq!(format_duration(-172_800), "2 Tage");
    }

    #[test]
    fn compressed_fib_labels_never_overlap() {
        let bars = sample_bars(60);
        let layout = ChartLayout::new(800, 500, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let index = TimeIndex::new(&bars, TimeZone::UTC, 300);
        // Sehr kleine Preisspanne: alle 7 Stufen liegen eng beieinander.
        let d = Drawing {
            id: 1,
            shape: DrawingShape::FibRetracement {
                a: Anchor {
                    time: bars[20].time,
                    price: bars[20].close,
                },
                b: Anchor {
                    time: bars[45].time,
                    price: bars[20].close + 0.05,
                },
            },
            color: DrawingColor::Amber,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        };
        let mut scene = Scene::default();
        let layer = DrawingLayer {
            bar_seconds: 300,
            drawings: &[d],
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let labels = draw_layer(
            &mut scene,
            &bars,
            &view,
            &layout,
            &index,
            METRICS,
            PriceFormat::Decimal(2),
            &layer,
        );
        for (i, ((_, top_a, _, h_a), _)) in labels.plot.iter().enumerate() {
            for ((_, top_b, _, h_b), _) in labels.plot.iter().skip(i + 1) {
                assert!(
                    top_a + h_a <= *top_b || top_b + h_b <= *top_a,
                    "Fib-Labels überlappen sich: ({top_a}, +{h_a}) vs ({top_b}, +{h_b})"
                );
            }
        }
    }

    #[test]
    fn narrow_cell_measurement_never_panics() {
        let bars: Vec<Bar> = (0..220)
            .map(|i| {
                let p = 5000.0 + (i as f64) * 1.5;
                Bar {
                    time: 1_796_000_000 + 3600 * i as i64,
                    open: p,
                    high: p + 4.0,
                    low: p - 4.0,
                    close: p + 2.0,
                    volume: 0.0,
                }
            })
            .collect();
        let layout = ChartLayout::new(240, 160, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.25);
        let index = TimeIndex::new(&bars, TimeZone::UTC, 3600);
        let mut scene = Scene::default();
        let layer = DrawingLayer {
            bar_seconds: 3600,
            drawings: &[],
            draft: None,
            selected: None,
            hovered: None,
            measure: Some(MeasureOverlay {
                a: Anchor {
                    time: bars[0].time,
                    price: bars[0].low,
                },
                b: Anchor {
                    time: bars[210].time,
                    price: bars[210].high,
                },
            }),
            magnet_snap: None,
            hidden: false,
        };
        let _ = draw_layer(
            &mut scene,
            &bars,
            &view,
            &layout,
            &index,
            METRICS,
            PriceFormat::Decimal(2),
            &layer,
        );
        assert!(!scene.strokes.is_empty());
    }

    /// In einer schmalen Rasterzelle bleibt das Ergebnis stehen, nur die
    /// Dauer wird knapper (Codex Gestaltung R2).
    #[test]
    fn a_narrow_cell_still_shows_the_measured_change() {
        let bars = sample_bars(60);
        let index = TimeIndex::new(&bars, TimeZone::UTC, 300);
        let shown = |width: u32| -> Vec<String> {
            let layout = ChartLayout::new(width, 320, 1.0, METRICS, 7);
            let view = Viewport::start(&bars, layout.plot, 1.0, 0.25);
            let (a, b) = (&bars[30], &bars[50]);
            let layer = DrawingLayer {
                bar_seconds: 300,
                drawings: &[],
                draft: None,
                selected: None,
                hovered: None,
                measure: Some(MeasureOverlay {
                    a: Anchor {
                        time: a.time,
                        price: a.close,
                    },
                    b: Anchor {
                        time: b.time,
                        price: b.close,
                    },
                }),
                magnet_snap: None,
                hidden: false,
            };
            let format = PriceFormat::Decimal(2);
            let mut scene = Scene::default();
            let labels = draw_layer(
                &mut scene, &bars, &view, &layout, &index, METRICS, format, &layer,
            );
            labels.plot.into_iter().map(|(_, l)| l.text).collect()
        };
        let wide = shown(800);
        assert_eq!(wide[1], "20 Kerzen · 1 h 40 min");
        for (width, second) in [(240, "20 Kerzen · 1h 40m"), (200, "20 Kerzen")] {
            assert_eq!(shown(width), [wide[0].as_str(), second], "{width}");
        }
    }

    #[test]
    fn offscreen_fib_emits_no_labels() {
        let bars = sample_bars(200);
        let layout = ChartLayout::new(800, 500, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let index = TimeIndex::new(&bars, TimeZone::UTC, 300);
        // Beide Anker weit links außerhalb des sichtbaren Bereichs.
        let d = Drawing {
            id: 1,
            shape: DrawingShape::FibRetracement {
                a: Anchor {
                    time: bars[0].time,
                    price: bars[0].high,
                },
                b: Anchor {
                    time: bars[5].time,
                    price: bars[5].low,
                },
            },
            color: DrawingColor::Amber,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
        };
        let mut scene = Scene::default();
        let layer = DrawingLayer {
            bar_seconds: 300,
            drawings: &[d],
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let labels = draw_layer(
            &mut scene,
            &bars,
            &view,
            &layout,
            &index,
            METRICS,
            PriceFormat::Decimal(2),
            &layer,
        );
        assert!(labels.plot.is_empty());
    }

    #[test]
    fn shift_snaps_horizontal_vertical_and_45_degrees() {
        let bars = sample_bars(120);
        let layout = ChartLayout::new(900, 600, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let a = Anchor {
            time: bars[90].time,
            price: bars[90].close,
        };
        let ax = time_to_x(&bars, 300, &view, a.time).unwrap();
        let ay = view.price_to_y(a.price);

        // ~45° nach rechts oben (dx ≈ +80, dy ≈ -80).
        let b_diag = Anchor {
            time: x_to_time(&bars, 300, &view, ax + 80.0).unwrap(),
            price: view.y_to_price(ay - 72.0),
        };
        let snapped = constrain_anchor(&bars, 300, &view, a, b_diag, 0.01, true, true);
        let sx = time_to_x(&bars, 300, &view, snapped.time).unwrap();
        let sy = view.price_to_y(snapped.price);
        let ratio = ((sy - ay).abs()) / ((sx - ax).abs().max(1.0));
        assert!(
            (ratio - 1.0).abs() < 0.25,
            "45°-Fang erwartet ~1:1, war {ratio:.2}"
        );

        // Senkrecht bei allow_vertical=true vs diagonal bei allow_vertical=false (Kanal).
        let b_vert = Anchor {
            time: x_to_time(&bars, 300, &view, ax + 5.0).unwrap(),
            price: view.y_to_price(ay - 90.0),
        };
        let v_ok = constrain_anchor(&bars, 300, &view, a, b_vert, 0.01, true, true);
        assert_eq!(v_ok.time, a.time);
        let v_no = constrain_anchor(&bars, 300, &view, a, b_vert, 0.01, true, false);
        assert_ne!(v_no.time, a.time);
    }

    #[test]
    fn shift_time_preserves_sub_bar_offsets_on_coarser_timeframe() {
        let hourly: Vec<Bar> = (0..10)
            .map(|i| Bar {
                time: 1_796_000_000 + 3600 * i as i64,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            })
            .collect();
        let t_a = hourly[2].time + 300; // +5m
        let t_b = hourly[2].time + 1200; // +20m
        let shifted_a = shift_time(&hourly, 3600, t_a, 1);
        let shifted_b = shift_time(&hourly, 3600, t_b, 1);
        assert_eq!(shifted_a, hourly[3].time + 300);
        assert_eq!(shifted_b, hourly[3].time + 1200);
        assert_ne!(shifted_a, shifted_b);
    }

    #[test]
    fn magnet_snaps_to_aggregated_column_high_when_zoomed_out() {
        // 4 Kerzen pro Pixel: Kerze 43 hat ein klares Hoch in derselben Spalte wie 40..43.
        let mut bars: Vec<Bar> = (0..400)
            .map(|i| Bar {
                time: 1_796_000_000 + 300 * i as i64,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 0.0,
            })
            .collect();
        bars[43].high = 120.0;
        let layout = ChartLayout::new(300, 300, 1.0, METRICS, 6);
        let mut nav = crate::Navigator::new(0.01);
        nav.layout(&bars, layout.plot, 1.0);
        for _ in 0..25 {
            nav.input(&bars, crate::Input::Pinch(-1.0));
        }
        let view = nav.layout(&bars, layout.plot, 1.0);
        assert!(view.spacing < crate::view::SUBPIXEL);
        let x43 = view.column_of(43) as f64 + 0.5;
        let y_high = view.price_to_y(120.0);
        let (a, snapped) = anchor_at(&bars, 300, &view, (x43, y_high + 2.0), 0.01, true).unwrap();
        assert!(snapped);
        assert_eq!(a.price, 120.0);
        assert_eq!(a.time, bars[43].time);
    }

    #[test]
    fn offscreen_horizontal_line_and_extreme_timestamps_are_safe() {
        let bars = sample_bars(60);
        let layout = ChartLayout::new(800, 500, 1.0, METRICS, 7);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let index = TimeIndex::new(&bars, TimeZone::UTC, 300);
        let drawings = [
            Drawing {
                id: 1,
                shape: DrawingShape::HorizontalLine { price: 9999.0 },
                color: DrawingColor::Blue,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
            },
            Drawing {
                id: 2,
                shape: DrawingShape::VerticalLine { time: i64::MIN },
                color: DrawingColor::Red,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
            },
        ];
        assert!(!drawings[1].is_valid());
        assert!(time_to_index(&bars, 300, i64::MIN).is_some());
        let mut scene = Scene::default();
        let layer = DrawingLayer {
            bar_seconds: 300,
            drawings: &drawings,
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let labels = draw_layer(
            &mut scene,
            &bars,
            &view,
            &layout,
            &index,
            METRICS,
            PriceFormat::Decimal(2),
            &layer,
        );
        assert!(labels.plot.iter().any(|(_, l)| l.text.starts_with('▲')));
    }

    #[test]
    fn log_scale_body_drag_preserves_screen_height_and_channel_handle_hits() {
        let bars: Vec<Bar> = (0..40)
            .map(|i| Bar {
                time: 1_700_000_000 + i * 300,
                open: 20.0 + i as f64 * 2.0,
                high: 25.0 + i as f64 * 2.0,
                low: 18.0 + i as f64 * 2.0,
                close: 22.0 + i as f64 * 2.0,
                volume: 0.0,
            })
            .collect();
        let mut view = Viewport::start(
            &bars,
            PlotRect {
                x0: 0,
                y0: 0,
                width: 600,
                height: 400,
            },
            1.0,
            0.01,
        );
        view.log_scale = true;
        view.price_lo = 10.0;
        view.price_hi = 200.0;

        // 1. Rechteck-Körper in Log-Skala nach unten ziehen: bleibt positiv und behält Bildschirmhöhe.
        let rect_origin = DrawingShape::Rectangle {
            a: Anchor {
                time: bars[10].time,
                price: 50.0,
            },
            b: Anchor {
                time: bars[20].time,
                price: 100.0,
            },
        };
        let height_before = (view.price_to_y(50.0) - view.price_to_y(100.0)).abs();
        let drag = DrawingDrag {
            key: "TEST".into(),
            id: 1,
            handle: HandleKind::Body,
            origin: rect_origin,
            start_px: (200.0, 100.0),
        };
        let moved = apply_drag(&drag, &bars, 300, &view, (200.0, 260.0), 0.01, false, false);
        let DrawingShape::Rectangle { a, b } = moved else {
            panic!("Rechteck erwartet");
        };
        assert!(a.price > 0.0 && b.price > 0.0);
        let height_after = (view.price_to_y(a.price) - view.price_to_y(b.price)).abs();
        assert!(
            (height_after - height_before).abs() < 1.0,
            "Log-Höhe verzerrt: {height_before} -> {height_after}"
        );

        // 2. Schräger Parallelkanal in Log-Skala: gerenderter Griff trifft exakt `ChannelOffset`.
        let ch = Drawing {
            id: 2,
            color: DrawingColor::Blue,
            style: LineStyle::Solid,
            width: StrokeWidth::Thin,
            shape: DrawingShape::Channel {
                a: Anchor {
                    time: bars[10].time,
                    price: 20.0,
                },
                b: Anchor {
                    time: bars[25].time,
                    price: 120.0,
                },
                price_offset: 15.0,
            },
        };
        let ax = time_to_x(&bars, 300, &view, bars[10].time).unwrap();
        let bx = time_to_x(&bars, 300, &view, bars[25].time).unwrap();
        let ay2 = view.price_to_y(35.0);
        let by2 = view.price_to_y(135.0);
        let (hx, hy) = ((ax + bx) * 0.5, (ay2 + by2) * 0.5);
        let hit = hit_test(
            std::slice::from_ref(&ch),
            &bars,
            300,
            &view,
            (hx, hy),
            Some(2),
        )
        .unwrap();
        assert_eq!(hit.handle, HandleKind::ChannelOffset);
        // Ziehen des Griffs auf `hy - 20` setzt den gerenderten Griff genau dorthin.
        let new_off = channel_offset_at(
            Anchor {
                time: bars[10].time,
                price: 20.0,
            },
            Anchor {
                time: bars[25].time,
                price: 120.0,
            },
            &bars,
            300,
            &view,
            (hx, hy - 20.0),
            0.01,
        );
        let new_mid_y = (view.price_to_y(20.0 + new_off) + view.price_to_y(120.0 + new_off)) * 0.5;
        assert!(
            (new_mid_y - (hy - 20.0)).abs() < 1.0,
            "Kanalgriff verfehlt Ziel-Y: {new_mid_y} vs {}",
            hy - 20.0
        );

        // Klick horizontal jenseits der Basisstrecke (t = 2, a = 100, b = 200, Preis 150)
        // muss in Log-Skala weiterhin strikt positive Kanten und einen treffbaren Griff liefern.
        let a2 = Anchor {
            time: bars[5].time,
            price: 100.0,
        };
        let b2 = Anchor {
            time: bars[15].time,
            price: 200.0,
        };
        let ax2 = time_to_x(&bars, 300, &view, a2.time).unwrap();
        let bx2 = time_to_x(&bars, 300, &view, b2.time).unwrap();
        let x_beyond = ax2 + 2.0 * (bx2 - ax2);
        let y_150 = view.price_to_y(150.0);
        let off_beyond = channel_offset_at(a2, b2, &bars, 300, &view, (x_beyond, y_150), 0.01);
        assert!(
            a2.price + off_beyond > 0.0 && b2.price + off_beyond > 0.0,
            "Log-Kanal jenseits der Basisstrecke darf nicht negativ werden: off={off_beyond}"
        );
        let shape_beyond = DrawingShape::Channel {
            a: a2,
            b: b2,
            price_offset: off_beyond,
        };
        let handles = handles_of(&shape_beyond, &bars, 300, &view);
        assert!(
            handles.iter().any(|&(k, x, y)| {
                k == HandleKind::ChannelOffset && x.is_finite() && y.is_finite()
            }),
            "Breitengriff muss im Log-Modus darstellbar bleiben: {handles:?}"
        );

        // Log-Körperzug eines Kanals (Tick 1, a=100, b=10, offset=-9) um Faktor 0.4
        // nach unten darf den zweiten Endpunkt `new_b + new_offset` nicht auf 0 drücken.
        let drag_ch = DrawingShape::Channel {
            a: Anchor {
                time: bars[5].time,
                price: 100.0,
            },
            b: Anchor {
                time: bars[15].time,
                price: 10.0,
            },
            price_offset: -9.0,
        };
        let y_start = view.price_to_y(100.0);
        let y_end = view.price_to_y(40.0);
        let drag = DrawingDrag {
            key: "TEST".into(),
            id: 4,
            handle: HandleKind::Body,
            origin: drag_ch,
            start_px: (ax2, y_start),
        };
        let moved = apply_drag(&drag, &bars, 300, &view, (ax2, y_end), 1.0, false, false);
        let DrawingShape::Channel {
            a: ma,
            b: mb,
            price_offset: moff,
        } = moved
        else {
            panic!("Kanal erwartet");
        };
        assert!(
            ma.price + moff > 0.0 && mb.price + moff > 0.0,
            "beide Kanal-Endpunkte müssen nach Log-Zug positiv bleiben: a={}, b={}, off={}",
            ma.price,
            mb.price,
            moff
        );
        let moved_handles = handles_of(&moved, &bars, 300, &view);
        assert!(
            moved_handles
                .iter()
                .any(|&(k, x, y)| k == HandleKind::ChannelOffset && x.is_finite() && y.is_finite())
        );
    }
}
