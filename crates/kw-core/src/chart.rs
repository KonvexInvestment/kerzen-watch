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
use crate::crosshair::{self, PriceStats, legend_parts};
use crate::decimal::{MAX_DECIMALS, Tick};
use crate::drawings::{self, DrawingLayer};
use crate::geometry::{self, Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_axis::price_axis;
use crate::price_format::PriceFormat;
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL, PriceLine};
use crate::studies::{self, StudyLayer};
use crate::text::TextMetrics;
use crate::time_axis::TimeIndex;
use crate::view::{PRICE_PADDING, PlotRect, Viewport};

/// Innenabstand der Achsen und Kästen in logischen Pixeln.
pub const PAD_X_LOGICAL: f64 = 8.0;
pub const PAD_Y_LOGICAL: f64 = 4.0;

/// Höchstens so viele Zeichen breit darf die Preisachse einer geladenen Reihe
/// im Automatikmodus sein. Reihen mit längeren Preisen weist die Prüfung beim
/// Laden ab; manuelles Herauszoomen darf die Anzeige darüber hinaus verbreitern.
pub const MAX_PRICE_CHARS: usize = 24;

/// Untergrenze der Fenstergröße in logischen Pixeln.
pub const MIN_WINDOW_LOGICAL: (f64, f64) = (360.0, 240.0);
/// Untergrenze einer Zelle im Raster ([`crate::raster`]) in logischen
/// Pixeln: kleiner als ein Fenster, damit 4 × 4 Charts auf einen
/// Laptop-Bildschirm passen; die Texte des Fadenkreuzes bleiben ganz
/// ([`min_cell_logical`]).
pub const MIN_CELL_LOGICAL: (f64, f64) = (240.0, 160.0);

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
    /// Zahl der Unterflächen (RSI, ATR) zwischen Kerzenfläche und
    /// Zeitachse ([`Self::with_panes`]); jede mit einer Trennlinie darüber.
    pub panes: u32,
    /// Höhe einer Unterfläche ohne Trennlinie.
    pub pane_h: u32,
}

/// Anteil einer Unterfläche an der Höhe über der Zeitachse.
pub const PANE_SHARE: f64 = 0.2;
/// Eine Unterfläche ist mindestens so viele Textzeilen hoch, sonst fehlt sie.
pub const PANE_MIN_ROWS: u32 = 3;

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
        let text_w_f = (price_chars as f64 * metrics.advance * scale).ceil();
        let text_w = if text_w_f.is_finite() && text_w_f < f64::from(u32::MAX) {
            text_w_f as u32
        } else {
            u32::MAX
        };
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
            panes: 0,
            pane_h: 0,
        }
    }

    /// Mit `count` Unterflächen unter der Kerzenfläche. Jede nimmt
    /// [`PANE_SHARE`] der Höhe über der Zeitachse, aber die Kerzenfläche
    /// behält mindestens `keep_plot` Pixel, damit die Texte des
    /// Fadenkreuzes passen ([`min_window_logical`]). Wird eine Unterfläche
    /// so niedriger als [`PANE_MIN_ROWS`] Textzeilen, fehlen alle.
    pub fn with_panes(mut self, count: usize, keep_plot: u32) -> ChartLayout {
        let count = u32::try_from(count).unwrap_or(0);
        if count == 0 || !self.plot.is_drawable() {
            return self;
        }
        let avail = self.plot.height;
        let share = (f64::from(avail) * PANE_SHARE).round() as u32;
        let room = avail.saturating_sub(keep_plot) / count;
        let pane_h = share.min(room.saturating_sub(1));
        if pane_h < PANE_MIN_ROWS * self.box_h {
            return self;
        }
        self.panes = count;
        self.pane_h = pane_h;
        self.plot.height = avail - count * (pane_h + 1);
        self
    }

    /// Höhe aller Unterflächen samt ihren Trennlinien.
    pub fn strip(&self) -> u32 {
        self.panes * (self.pane_h + 1)
    }

    /// Zeile der Trennlinie über der Zeitachse: unter der Kerzenfläche und
    /// den Unterflächen.
    pub fn time_top(&self) -> i64 {
        i64::from(self.plot.y0) + i64::from(self.plot.height) + i64::from(self.strip())
    }

    /// Unterfläche `k` (ohne Trennlinie), so breit wie die Kerzenfläche.
    pub fn pane_rect(&self, k: u32) -> Option<PlotRect> {
        (k < self.panes).then(|| PlotRect {
            x0: self.plot.x0,
            y0: self.plot.y0.saturating_add(
                i32::try_from(self.plot.height + 1 + k * (self.pane_h + 1)).unwrap_or(i32::MAX),
            ),
            width: self.plot.width,
            height: self.pane_h,
        })
    }

    /// `true`, wenn `(x, y)` (physisch, lokal in der Zelle) auf der Preisachse
    /// liegt (ab der senkrechten Trennlinie bis zum rechten Rand, über der
    /// Zeitachse).
    pub fn on_price_axis(&self, x: f64, y: f64) -> bool {
        if !self.plot.is_drawable() || !(x.is_finite() && y.is_finite()) {
            return false;
        }
        let px1 = f64::from(self.plot.x0) + f64::from(self.plot.width);
        let py0 = f64::from(self.plot.y0);
        let py1 = py0 + f64::from(self.plot.height);
        x >= px1 && x < f64::from(self.width) && y >= py0 && y < py1
    }

    /// Rechteck `(x, y, w, h)` (physisch, lokal in der Zelle) der Ecke unter
    /// der Preisachse für die Schaltfläche „Auto“ bei manueller Preisskala.
    pub fn auto_button(&self) -> Option<(i64, i64, i64, i64)> {
        if !self.plot.is_drawable() {
            return None;
        }
        let x = i64::from(self.plot.x0) + i64::from(self.plot.width) + 1;
        let y = self.time_top() + 1;
        let w = i64::from(self.width) - x;
        let h = i64::from(self.height) - y;
        (w > 0 && h > 0).then_some((x, y, w, h))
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
    // Bei Anleihe-Futures in Zweiunddreißigsteln (`112'16.5`).
    let format = PriceFormat::with_decimals(tick, decimals);
    let chars = |x: f64| format.chars(x) + usize::from(x < 0.0);
    chars(lowest).max(chars(highest))
}

/// Zeichen des längsten Preises im sichtbaren Bereich `lo..=hi` (etwa bei
/// manueller Preisskala, wenn der Bereich über die Kerzen hinausgeht).
pub fn price_chars_for_range(lo: f64, hi: f64, tick: Option<Tick>) -> usize {
    if !(lo.is_finite() && hi.is_finite()) {
        return 0;
    }
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let decimals = tick.map_or(MAX_DECIMALS, |t| t.decimals());
    let format = PriceFormat::with_decimals(tick, decimals);
    // Rundungsspielraum an den Enden (z. B. 99,999 → 100,00).
    let round_slack = match format {
        PriceFormat::Decimal(d) => 10_f64.powi(-(d.min(MAX_DECIMALS) as i32)),
        PriceFormat::ThirtySeconds { parts } => 1.0 / f64::from(32 * parts.max(1)),
    };
    let slack = round_slack + hi.abs().max(lo.abs()) * 1e-12;
    let chars = |x: f64| format.chars((x.abs() + slack).min(f64::MAX)) + usize::from(x < 0.0);
    chars(lo).max(chars(hi))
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
    let (w, h) = text_min(price_chars, legend_part_chars, time_line_chars, metrics);
    (w.max(MIN_WINDOW_LOGICAL.0), h.max(MIN_WINDOW_LOGICAL.1))
}

/// Wie [`min_window_logical`], für eine Zelle im Raster: mindestens
/// [`MIN_CELL_LOGICAL`].
pub fn min_cell_logical(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    let (w, h) = text_min(price_chars, legend_part_chars, time_line_chars, metrics);
    (w.max(MIN_CELL_LOGICAL.0), h.max(MIN_CELL_LOGICAL.1))
}

/// Platz für die Texte des Fadenkreuzes, ohne Untergrenze.
fn text_min(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    const SLACK: f64 = 4.0;
    let (adv, line) = (metrics.advance, metrics.line_height);
    let axis_w = price_chars as f64 * adv + 2.0 * PAD_X_LOGICAL + 1.0;
    let legend_w = legend_part_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let time_w = time_line_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let w = (axis_w + legend_w).max(time_w) + SLACK;
    let axis_h = line + 2.0 * PAD_Y_LOGICAL + 1.0;
    let h = axis_h + 4.0 * line + 2.0 * PAD_Y_LOGICAL + line + SLACK;
    (w, h)
}

/// Schaltfläche „Auto“ in der Ecke unter der Preisachse (nur bei manueller
/// Preisskala).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AutoButton {
    /// Manuelle Preisskala aktiv.
    Shown,
    /// Manuelle Preisskala aktiv, Maus über der Schaltfläche.
    Hovered,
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
    /// Waagrechte Preislinien: Positionen und eigene Linien
    /// ([`crate::price_lines`]).
    pub lines: &'a [PriceLine],
    /// Name des Charts, etwa `SPY` (Zellen im Raster): links oben in der
    /// Fläche unter der Leiste, mit Fadenkreuz vor dessen Werten.
    pub name: Option<&'a str>,
    /// Zeitstempel der ersten impliziten Wochenendkerze (Hyperliquid):
    /// ab dort liegt ein dezenter Hintergrund ([`Ink::WeekendBack`]) samt
    /// Trennlinie unter den Kerzen.
    pub weekend_from: Option<i64>,
    /// Zeichentools (Trendlinien, horizontale/vertikale Linien, Zonen,
    /// Kanäle, Fibonacci, Messwerkzeug).
    pub drawings: Option<&'a DrawingLayer<'a>>,
    /// Schaltfläche „Auto“ unter der Preisachse bei manueller Preisskala.
    pub auto_button: Option<AutoButton>,
    /// Volumen und Indikatoren ([`crate::studies`]); die Unterflächen
    /// dafür kommen aus [`ChartLayout::with_panes`].
    pub studies: Option<&'a StudyLayer<'a>>,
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

/// Texte der Preislinien, die [`chart_scene`] noch einordnet.
struct LineLabels {
    /// An der Preisachse: gewünschte obere Kante, Farbe des Kastens und Text.
    /// Wird gemeinsam mit horizontalen Zeichnungen gestapelt, bevor Hintergründe
    /// und Texte ausgegeben werden.
    axis: Vec<(i64, Ink, Label)>,
    /// In der Fläche: Hintergrund (links, oben, Breite, Höhe) und Text. Die
    /// Hintergründe zeichnet [`chart_scene`] erst, wenn klar ist, welche
    /// Texte dem Fadenkreuz weichen.
    plot: Vec<((i64, i64, i64, i64), Label)>,
}

/// Bricht jede Zeile von `text`, die breiter als `inner` Pixel ist
/// (`width_of`), an Leerzeichen um; Zwischenräume innerhalb einer Zeile
/// bleiben. Ein Wort, das allein zu breit ist, steht allein in seiner
/// Zeile. Passt jede Zeile, bleibt `text` unverändert.
fn wrap_rows(text: &str, inner: i64, width_of: impl Fn(&str) -> i64) -> String {
    if text.lines().all(|r| width_of(r) <= inner) {
        return text.to_owned();
    }
    let mut out: Vec<&str> = Vec::new();
    for row in text.lines() {
        let mut rest = row;
        while width_of(rest) > inner {
            // Letztes Leerzeichen nach dem ersten Wort, vor dem der Anfang
            // passt; passt schon das erste Wort nicht, das Leerzeichen danach.
            let start = rest.len() - rest.trim_start().len();
            let mut cut = None;
            for (i, _) in rest
                .char_indices()
                .filter(|&(i, c)| i > start && c.is_whitespace())
            {
                let fits = width_of(rest[..i].trim_end()) <= inner;
                if fits || cut.is_none() {
                    cut = Some(i);
                }
                if !fits {
                    break;
                }
            }
            let Some(i) = cut else {
                break;
            };
            out.push(rest[..i].trim_end());
            rest = rest[i..].trim_start();
        }
        out.push(rest);
    }
    out.join("\n")
}

/// Kürzt den Text einer Preislinie von hinten um ganze Teile „ · …“, bis
/// er höchstens `inner` Pixel breit ist (`width_of`); der erste Teil bleibt
/// immer. So steht in einer schmalen Fläche kein halber Teil wie „-4“ von
/// „-4.2%“ (Bildprüfung Raster).
fn drop_parts(text: &str, inner: i64, width_of: impl Fn(&str) -> i64) -> String {
    let mut end = text.len();
    while width_of(&text[..end]) > inner
        && let Some(i) = text[..end].rfind(" · ")
    {
        end = i;
    }
    text[..end].to_owned()
}

/// Überschneiden sich zwei Rechtecke (links, oben, Breite, Höhe)?
fn intersects(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Schiebt Kästen mit den gewünschten oberen Kanten `tops` (aufsteigend)
/// so, dass je zwei mindestens `step` auseinander liegen, möglichst
/// zwischen `lo` und `hi`. Reicht der Platz nicht, überlappen sie oben.
fn stack(tops: &mut [i64], step: i64, lo: i64, hi: i64) {
    let mut prev: Option<i64> = None;
    for t in tops.iter_mut() {
        *t = (*t).max(lo);
        if let Some(p) = prev {
            *t = (*t).max(p + step);
        }
        prev = Some(*t);
    }
    let mut next: Option<i64> = None;
    for t in tops.iter_mut().rev() {
        *t = (*t).min(hi);
        if let Some(n) = next {
            *t = (*t).min(n - step);
        }
        next = Some(*t);
    }
}

/// Preislinien ([`crate::price_lines`]): In der Ansicht eine Linie über
/// die Fläche (gestrichelt beim Breakeven) und ein Kasten an der Achse in
/// ihrer Farbe; Texte rechts in der Fläche auf der Höhe ihrer Linie,
/// Linien außerhalb der Ansicht mit ▲ oben bzw. ▼ unten. Kästen, die sich
/// überlappen würden, rücken auseinander. Texte in der Fläche beginnen
/// nicht über `pin_top`.
fn draw_lines(
    scene: &mut Scene,
    lines: &[PriceLine],
    view: &Viewport,
    layout: &ChartLayout,
    metrics: TextMetrics,
    format: PriceFormat,
    pin_top: i64,
) -> LineLabels {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let w = i64::from(layout.width);
    let (pad_x, box_h) = (i64::from(layout.pad_x), i64::from(layout.box_h));
    let scale = layout.scale;
    let price_clip = area(pw + 1, 0, w - pw - 1, ph);
    let dash = ((DASH_LOGICAL * scale).round() as i64).max(1);
    let gap = ((GAP_LOGICAL * scale).round() as i64).max(1);
    // (gewünschte obere Kante, Reihenfolge, Art, Text)
    let mut axis: Vec<(i64, usize, crate::LineKind, String)> = Vec::new();
    let mut plot: Vec<(i64, usize, crate::LineKind, String)> = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        if !l.price.is_finite() {
            continue;
        }
        let row = view.local_row(l.price);
        // Ein Breakeven ohne Text (schlicht, [`crate::price_lines::plain_lines`])
        // fehlt außerhalb der Ansicht ganz.
        if l.dashed && l.text.is_empty() && !(0..ph).contains(&row) {
            continue;
        }
        // Einstand und Breakeven liegen nicht immer auf dem Tick.
        let price = format.exact_text(l.price);
        let text = if l.text.is_empty() {
            price.clone()
        } else {
            l.text.clone()
        };
        if row < 0 {
            plot.push((i64::MIN, k, l.kind, format!("▲ {text}")));
            continue;
        }
        if row >= ph {
            plot.push((i64::MAX, k, l.kind, format!("▼ {text}")));
            continue;
        }
        let ink = Ink::Line(l.kind);
        if l.dashed {
            let mut x = 0;
            while x < pw {
                scene
                    .overlays
                    .extend(overlay(x, row, dash.min(pw - x), 1, ink));
                x += dash + gap;
            }
        } else {
            scene.overlays.extend(overlay(0, row, pw, 1, ink));
        }
        let top = row - (box_h - 1) / 2;
        axis.push((top, k, l.kind, price));
        if !l.text.is_empty() {
            plot.push((top, k, l.kind, l.text.clone()));
        }
    }
    let mut out = LineLabels {
        axis: Vec::new(),
        plot: Vec::new(),
    };
    for (top, _, kind, text) in axis {
        out.axis.extend(
            label(text, pw + 1 + pad_x, top, TextStyle::OnLine, price_clip)
                .map(|l| (top, Ink::Line(kind), l)),
        );
    }
    // Ist die Fläche unter `pin_top` niedriger als ein Text, steht in ihr
    // keiner (Codex Optionen R1: sonst `clamp` mit oberer < unterer Grenze).
    let lowest = ph - box_h;
    if lowest < pin_top {
        return out;
    }
    plot.sort_by_key(|&(t, k, ..)| (t, k));
    let mut tops: Vec<i64> = plot.iter().map(|a| a.0.clamp(pin_top, lowest)).collect();
    stack(&mut tops, box_h + 1, pin_top, lowest);
    for ((_, _, kind, text), top) in plot.into_iter().zip(tops) {
        if top < 0 || top + box_h > ph {
            continue;
        }
        let text = drop_parts(&text, pw - 2 * pad_x, |t| {
            i64::from(metrics.box_width(t, scale))
        });
        let box_w = (i64::from(metrics.box_width(&text, scale)) + 2 * pad_x).min(pw);
        let left = (pw - box_w - pad_x).max(0);
        out.plot.extend(
            label(text, left + pad_x, top, TextStyle::Line(kind), p)
                .map(|l| ((left, top, box_w, box_h), l)),
        );
    }
    out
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
    if let Some(status) = decor.status {
        for hint in &mut scene.hints {
            hint.text = status.to_owned();
        }
    }
    // Breiter als die Fläche, etwa ein Zustand in einer kleinen Zelle des
    // Rasters: umbrechen statt links und rechts abschneiden (Bildprüfung
    // Raster).
    let hint_inner = i64::from(layout.plot.width) - 2 * i64::from(layout.pad_x);
    for hint in &mut scene.hints {
        hint.text = wrap_rows(&hint.text, hint_inner, |t| {
            i64::from(decor.metrics.box_width(t, layout.scale))
        });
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
    // Zeitachse unter der Kerzenfläche und den Unterflächen (Indikatoren).
    let tt = layout.time_top();
    let time_clip = area(0, tt + 1, w, h - tt - 1);
    // Trennlinien; die senkrechte endet an der Zeitachse. Über jeder
    // Unterfläche und über der Zeitachse eine waagrechte.
    scene.overlays.extend(overlay(pw, 0, 1, tt, Ink::Axis));
    scene.overlays.extend(overlay(0, ph, w, 1, Ink::Axis));
    for k in 1..=i64::from(layout.panes) {
        let y = ph + k * (i64::from(layout.pane_h) + 1);
        scene.overlays.extend(overlay(0, y, w, 1, Ink::Axis));
    }
    // Wochenendbereich: dezente Unterlage ab der Grenze zur ersten
    // Hyperliquid-Kerze, darunter keine Kerze verdeckend.
    if let Some(from) = decor.weekend_from {
        let i = bars.partition_point(|b| b.time < from);
        if i < bars.len() {
            let edge = if i > 0 {
                (view.local_column(i - 1) + view.local_column(i)).div_euclid(2)
            } else {
                view.local_column(0)
            };
            let left = edge.clamp(0, i128::from(pw)) as i64;
            if left < pw {
                scene
                    .underlays
                    .extend(overlay(left, 0, pw - left, ph, Ink::WeekendBack));
            }
            if i > 0 && (0..i128::from(pw)).contains(&edge) {
                scene
                    .underlays
                    .extend(overlay(edge as i64, 0, 1, ph, Ink::Axis));
            }
        }
    }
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
    // Volumen unter die Kerzen, Linien der Indikatoren darüber.
    if let Some(layer) = decor.studies {
        studies::draw_plot(&mut scene, bars, view, layer);
    }
    let mut legend_right = 0;
    let mut legend_bottom = decor.top;
    let name = decor.name.filter(|n| !n.is_empty());

    let axis = price_axis(view, decor.tick, layout.box_h);
    let price_x = pw + 1 + pad_x;
    let time_y = tt + 1 + pad_y;
    let mut prices: Vec<(i64, Label)> = axis
        .labels
        .into_iter()
        .filter_map(|l| {
            let top = l.top;
            label(l.text, price_x, top, TextStyle::Normal, price_clip).map(|lab| (top, lab))
        })
        .collect();
    // Preislinien unter dem Fadenkreuz; ihre Kästen an der Achse
    // verdrängen die Beschriftung dort. Ihre Texte in der Fläche beginnen
    // unter dem Zustand oben rechts.
    let status_rows = decor.status.map_or(0, |s| s.lines().count().max(1)) as i64;
    let status_h = if decor.status.is_some() && !bars.is_empty() {
        status_rows * box_h + 2 * pad_y + 1
    } else {
        0
    };
    let mut line_labels = draw_lines(
        &mut scene,
        decor.lines,
        view,
        layout,
        metrics,
        axis.format,
        decor.top + status_h,
    );
    let mut draw_time_axis: Vec<(i64, i64, Ink, Label)> = Vec::new();
    let mut axis_tags: Vec<(i64, usize, Ink, Label)> = line_labels
        .axis
        .into_iter()
        .enumerate()
        .map(|(k, (top, ink, lab))| (top, k, ink, lab))
        .collect();
    if let Some(layer) = decor.drawings {
        let dl = drawings::draw_layer(
            &mut scene,
            bars,
            view,
            layout,
            decor.index,
            metrics,
            axis.format,
            layer,
        );
        let base_idx = axis_tags.len();
        axis_tags.extend(
            dl.price_axis
                .into_iter()
                .enumerate()
                .map(|(k, (top, ink, lab))| (top, base_idx + k, ink, lab)),
        );
        // Überlappende Zeit-Badges vertikaler Linien vermeiden.
        let mut raw_time = dl.time_axis;
        raw_time.sort_by_key(|&(left, ..)| left);
        let mut last_right: Option<i64> = None;
        for entry in raw_time {
            if last_right.is_none_or(|r| entry.0 >= r + 2) {
                last_right = Some(entry.0 + entry.1);
                draw_time_axis.push(entry);
            }
        }
        line_labels.plot.extend(dl.plot);
    }
    // Positions- und Zeichnungs-Preistags gemeinsam an der Preisachse stapeln,
    // damit nahe Linien sich niemals gegenseitig überschreiben.
    let mut stacked_price_axis: Vec<(i64, Ink, Label)> = Vec::new();
    if ph >= box_h && !axis_tags.is_empty() {
        axis_tags.sort_by_key(|&(top, k, ..)| (top, k));
        let mut tops: Vec<i64> = axis_tags.iter().map(|a| a.0).collect();
        stack(&mut tops, box_h, 0, ph - box_h);
        for ((_, _, ink, mut lab), top) in axis_tags.into_iter().zip(tops) {
            if let Ok(top_i32) = i32::try_from(top) {
                lab.top = top_i32;
                stacked_price_axis.push((top, ink, lab));
            }
        }
    }
    for (b, _, _) in &stacked_price_axis {
        prices.retain(|(t, _)| *t + box_h + pad_y <= *b || *t >= *b + box_h + pad_y);
    }
    // Hier kommen die Hintergründe der Texte in der Fläche hinein: über die
    // Linien, unter das Fadenkreuz.
    let plot_backs_at = scene.overlays.len();
    // Kästen des Fadenkreuzes in der Fläche, denen diese Texte weichen.
    let mut cross_boxes: Vec<(i64, i64, i64, i64)> = Vec::new();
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
    for &(dl, dw, _, _) in &draw_time_axis {
        times.retain(|(l, r, _)| *r + pad_x <= dl || *l >= dl + dw + pad_x);
    }

    let cross = crosshair::crosshair(bars, view, cursor);
    // Steht die Maus in einer Unterfläche, gibt es Spalte, Zeit und Werte,
    // aber keinen Preis; Linie und Wert dort zeichnet [`studies`].
    let column = cross.as_ref().map(|c| c.column).or_else(|| {
        let (x, y) = cursor?;
        let row = (y.is_finite() && y.abs() < 1e9).then(|| y.floor() as i64 - i64::from(p.y0))?;
        (layout.panes > 0 && row > ph && row < tt)
            .then(|| crosshair::column_at(bars, view, x))
            .flatten()
    });
    if let Some(column) = column {
        let cx = column.x - i64::from(p.x0);
        scene.overlays.extend(overlay(cx, 0, 1, tt, Ink::Crosshair));
        if let Some(c) = &cross {
            scene
                .overlays
                .extend(overlay(0, c.row, pw, 1, Ink::Crosshair));
        }

        // Zeit der Spalte im Kasten auf der Zeitachse; passt sie nicht in
        // die Breite des Fensters, in zwei Zeilen nach oben über die Fläche.
        let (first, last) = (column.first, column.last);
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
        cross_boxes.push((left, box_top, box_w, h - box_top));
        let clip = area(0, box_top, w, h - box_top);
        for (k, text) in lines.into_iter().enumerate() {
            let top = box_top + pad_y + k as i64 * box_h;
            scene
                .labels
                .extend(label(text, left + pad_x, top, TextStyle::Crosshair, clip));
        }
        times.retain(|(l, r, _)| *r + pad_x <= left || *l >= left + box_w + pad_x);
        draw_time_axis.retain(|&(dl, dw, _, _)| dl + dw <= left || dl >= left + box_w);
        // Reicht ein zweizeiliger Kasten in die Preisachse, endet die Achse
        // für Beschriftung und Preiskasten über ihm (Codex S4 R2).
        let gutter_end = if left + box_w > pw + 1 {
            box_top.min(ph)
        } else {
            ph
        };
        if gutter_end < ph {
            prices.retain(|(t, _)| *t + box_h + pad_y <= gutter_end);
            stacked_price_axis.retain(|(t, _, _)| *t + box_h <= gutter_end);
        }

        // Preis an der Maus im Kasten auf der Preisachse, nie unter die
        // Fläche oder in den Zeitkasten hinein.
        if let Some(c) = &cross {
            let top = (c.row - (box_h - 1) / 2).clamp(0, (gutter_end - box_h).max(0));
            scene.overlays.extend(overlay(
                pw + 1,
                top,
                w - pw - 1,
                box_h.min(gutter_end - top),
                Ink::LabelBack,
            ));
            let text = axis.format.text(c.price);
            scene
                .labels
                .extend(label(text, price_x, top, TextStyle::Crosshair, price_clip));
            // Achsenbeschriftungen weichen dem Kasten samt Rand, Texte der
            // Preislinien dem Kasten selbst.
            prices.retain(|(t, _)| *t + box_h + pad_y <= top || *t >= top + box_h + pad_y);
            stacked_price_axis.retain(|(t, _, _)| *t + box_h <= top || *t >= top + box_h);
        }

        // Werte links oben in der Fläche: so wenige Zeilen wie möglich,
        // eine, zwei oder vier. Mit Namen steht er vorn oder in einer
        // eigenen ersten Zeile, aber nur, wo das Ganze hinpasst; sonst gehen
        // die vier Werte vor (Codex Raster R2).
        let parts = legend_parts(&column, decor.tick);
        let avail = pw - 2 * pad_x;
        let wide = |ls: &Vec<String>| ls.iter().all(|t| width_of(t) <= avail);
        let tall = |ls: &Vec<String>| ls.len() as i64 * box_h + 2 * pad_y <= ph - decor.top;
        let halves = [
            format!("{}  {}", parts[0], parts[1]),
            format!("{}  {}", parts[2], parts[3]),
        ];
        let named: Vec<Vec<String>> = name.map_or_else(Vec::new, |n| {
            vec![
                vec![format!("{n}  {}", parts.join("  "))],
                vec![format!("{n}  {}", halves[0]), halves[1].clone()],
                vec![n.to_owned(), halves[0].clone(), halves[1].clone()],
                std::iter::once(n.to_owned()).chain(parts.clone()).collect(),
            ]
        });
        let plain = [vec![parts.join("  ")], halves.to_vec()];
        let lines = named
            .into_iter()
            .find(|ls| wide(ls) && tall(ls))
            .or_else(|| plain.into_iter().find(wide))
            .unwrap_or_else(|| parts.to_vec());
        let legend_w = lines.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad_x;
        let legend_h = lines.len() as i64 * box_h + 2 * pad_y;
        legend_right = legend_w.min(pw);
        legend_bottom = decor.top + legend_h.min(ph - decor.top);
        cross_boxes.push((0, decor.top, legend_w.min(pw), legend_h.min(ph - decor.top)));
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
    // Ohne Fadenkreuz steht an seiner Stelle nur der Name, schlicht im
    // Kasten der Werte (Raster, Wunsch nach dem Live-Test). Ohne Kerzen
    // rückt der mittige Hinweis unter ihn (Bildprüfung Raster); passt er
    // dort nicht ganz, etwa die Treffer der Tickersuche in einer kleinen
    // Zelle, geht er vor und der Name fehlt (Codex Raster R2).
    if legend_right == 0
        && let Some(n) = name
    {
        let box_w = width_of(n) + 2 * pad_x;
        let name_h = box_h + 2 * pad_y;
        let below = (decor.top + name_h + pad_y) as f64;
        let y0 = f64::from(p.y0);
        let moved: Option<Vec<f64>> = scene
            .hints
            .iter()
            .map(|hint| {
                let half = (hint.text.lines().count().max(1) as i64 * box_h) as f64 / 2.0;
                if hint.center_y - half - y0 >= below {
                    Some(hint.center_y)
                } else if below + 2.0 * half <= ph as f64 {
                    Some(y0 + below + half)
                } else {
                    None
                }
            })
            .collect();
        if box_w <= pw
            && decor.top + name_h <= ph
            && let Some(moved) = moved
        {
            for (hint, y) in scene.hints.iter_mut().zip(moved) {
                hint.center_y = y;
            }
            legend_right = box_w;
            legend_bottom = decor.top + name_h;
            cross_boxes.push((0, decor.top, box_w, name_h));
            scene
                .overlays
                .extend(overlay(0, decor.top, box_w, name_h, Ink::LabelBack));
            scene.labels.extend(label(
                n.to_owned(),
                pad_x,
                decor.top + pad_y,
                TextStyle::Crosshair,
                p,
            ));
        }
    }
    // Indikatoren: Zeilen unter den Werten des Fadenkreuzes bzw. dem Namen,
    // Unterflächen samt ihrem Fadenkreuz. Werte an der Spalte der Maus,
    // sonst an der letzten Kerze.
    if let Some(layer) = decor.studies {
        // Erste und letzte Kerze der Spalte: Linien zeigen die letzte, das
        // Volumen das größte, wie gezeichnet (Codex Indikatoren R1).
        let span = column
            .map(|c| (c.first, c.last))
            .or(bars.len().checked_sub(1).map(|l| (l, l)));
        let tick_decimals = decor.tick.map_or(2, |t| t.decimals() as usize);
        let top = if legend_bottom > decor.top {
            legend_bottom
        } else {
            decor.top
        };
        if let Some((right, bottom)) = studies::legend(
            &mut scene,
            bars,
            layer,
            span,
            layout,
            metrics,
            &axis.format,
            tick_decimals,
            top,
        ) {
            cross_boxes.push((0, top, right, bottom - top));
            legend_right = legend_right.max(right);
            legend_bottom = bottom;
        }
        studies::draw_panes(
            &mut scene,
            bars,
            view,
            layout,
            layer,
            metrics,
            &axis.format,
            tick_decimals,
            span,
            // Fadenkreuz in den Unterflächen nur über Kerzen, wie der
            // Schlüssel des Bildes ([`crosshair::column_at`], Codex
            // Indikatoren R1).
            cursor.filter(|_| column.is_some()),
        );
    }
    // Zustand oben rechts in der Fläche, mit kleinem Abstand unter der
    // Leiste der Kerzengrößen. Mehrere Zeilen (Eingabe und Treffer der
    // Tickersuche) stehen linksbündig in einem Kasten: die erste und eine
    // mit `>` beginnende betont, die übrigen gedimmt. Neben den Werten des
    // Fadenkreuzes, wenn er dort ungekürzt passt; sonst darunter, wenn er
    // dort ungekürzt passt; sonst gekürzt, wo die erste Zeile ganz passt.
    // Zeilen, die unten nicht mehr passen, fallen weg. Passt nicht einmal die erste Zeile, steht er nur im Fenstertitel
    // (Bildprüfung Paket 2).
    if let Some(status) = decor.status.filter(|_| !bars.is_empty()) {
        let rows: Vec<&str> = status.lines().collect();
        let gap = if decor.top > 0 { (pad_y / 2).max(1) } else { 0 };
        // Gekürzt wird an einer Wortgrenze, damit kein halbes Wort wie „S“
        // von „STK“ stehen bleibt.
        let fit = |text: &str, inner: i64| -> String {
            let mut out: String = text.to_owned();
            while !out.is_empty() && width_of(&out) > inner {
                out.pop();
            }
            let cut_in_word = text[out.len()..].starts_with(|c: char| !c.is_whitespace());
            if cut_in_word && let Some(space) = out.rfind(char::is_whitespace) {
                out.truncate(space);
            }
            out.trim_end().to_owned()
        };
        // Kasten mit Breite höchstens `avail` ab `top`: Zeilen und Breite,
        // oder `None`, wenn die erste Zeile nicht ganz hineinpasst.
        let place = |avail: i64, top: i64| -> Option<(Vec<String>, i64)> {
            let inner = avail - 2 * pad_x;
            let first = *rows.first()?;
            if width_of(first) > inner || top + box_h + 2 * pad_y > ph {
                return None;
            }
            let fits_rows = usize::try_from((ph - top - 2 * pad_y) / box_h).unwrap_or(0);
            // Passen nicht alle Zeilen, bleibt die gewählte (`>`) sichtbar:
            // Die Zeilen darüber fallen dann weg, die erste bleibt (Codex
            // Paket 2 R1).
            let selected = rows.iter().position(|r| r.starts_with('>'));
            let shown: Vec<&str> = match selected {
                Some(sel) if fits_rows >= 2 && sel >= fits_rows => {
                    let from = sel + 2 - fits_rows;
                    std::iter::once(first)
                        .chain(rows[from..=sel].iter().copied())
                        .collect()
                }
                _ => rows.iter().take(fits_rows).copied().collect(),
            };
            let texts: Vec<String> = shown
                .into_iter()
                .map(|r| fit(r, inner))
                .filter(|t| !t.is_empty())
                .collect();
            let box_w = texts.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad_x;
            Some((texts, box_w))
        };
        let beside_top = decor.top + gap;
        let below_top = legend_bottom + gap;
        let beside = place(pw - legend_right, beside_top).map(|p| (beside_top, p));
        let below = (legend_bottom > decor.top)
            .then(|| place(pw, below_top).map(|p| (below_top, p)))
            .flatten();
        let whole = |c: &Option<(i64, (Vec<String>, i64))>| {
            c.as_ref()
                .is_some_and(|(_, (t, _))| t.iter().zip(&rows).all(|(a, b)| a == b.trim_end()))
        };
        let chosen = if whole(&beside) || (!whole(&below) && beside.is_some()) {
            beside
        } else {
            below.or(beside)
        };
        if let Some((top, (texts, box_w))) = chosen {
            let left = pw - box_w;
            let height = texts.len() as i64 * box_h + 2 * pad_y;
            scene
                .overlays
                .extend(overlay(left, top, box_w, height, Ink::LabelBack));
            cross_boxes.push((left, top, box_w, height));
            for (k, row) in texts.into_iter().enumerate() {
                let style = if k == 0 || row.starts_with('>') {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                };
                scene.labels.extend(label(
                    row,
                    left + pad_x,
                    top + pad_y + k as i64 * box_h,
                    style,
                    p,
                ));
            }
        }
    }
    // Kästen der Positions- und Zeichnungslinien an den Achsen (unter dem
    // Fadenkreuz, über der regulären Achsenbeschriftung).
    let mut axis_backs: Vec<Overlay> = Vec::new();
    for &(top, ink, _) in &stacked_price_axis {
        axis_backs.extend(overlay(pw + 1, top, w - pw - 1, box_h, ink));
    }
    // Schaltfläche „Auto“ in der Ecke unter der Preisachse bei manueller
    // Preisskala; weicht einem Zeitkasten des Fadenkreuzes und verdrängt
    // überlappende Zeit-Beschriftungen/Tags.
    let mut auto_label: Option<Label> = None;
    let show_auto = decor
        .auto_button
        .zip(layout.auto_button())
        .filter(|&(_, (ax, ay, aw, ah))| {
            !cross_boxes.iter().any(|c| intersects((ax, ay, aw, ah), *c))
        });
    if let Some((_, (ax, _, aw, _))) = show_auto {
        times.retain(|(l, r, _)| *r + pad_x <= ax || *l >= ax + aw);
        draw_time_axis.retain(|&(dl, dw, _, _)| dl + dw <= ax || dl >= ax + aw);
    }
    for &(left, box_w, ink, _) in &draw_time_axis {
        axis_backs.extend(overlay(left, tt + 1, box_w, h - tt - 1, ink));
    }
    if let Some((auto_state, (ax, ay, aw, ah))) = show_auto {
        axis_backs.extend(overlay(pw, ay, 1, ah, Ink::Axis));
        let back = match auto_state {
            AutoButton::Shown => Ink::HoverBack,
            AutoButton::Hovered => Ink::ActiveCell,
        };
        axis_backs.extend(overlay(ax, ay, aw, ah, back));
        let text = if width_of("Auto") + 2 <= aw {
            Some("Auto")
        } else if width_of("A") + 2 <= aw {
            Some("A")
        } else {
            None
        };
        if let Some(text) = text
            && box_h <= ah
        {
            let tw = width_of(text);
            let style = match auto_state {
                AutoButton::Shown => TextStyle::Accent,
                AutoButton::Hovered => TextStyle::Crosshair,
            };
            auto_label = label(
                text.to_owned(),
                ax + (aw - tw) / 2,
                ay + (ah - box_h) / 2,
                style,
                area(ax, ay, aw, ah),
            );
        }
    }
    // Texte der Preislinien und Zeichnungen in der Fläche weichen den Werten
    // und dem Zeitkasten des Fadenkreuzes (Codex Optionen R1).
    line_labels
        .plot
        .retain(|(r, _)| !cross_boxes.iter().any(|c| intersects(*r, *c)));
    let backs: Vec<Overlay> = axis_backs
        .into_iter()
        .chain(
            line_labels
                .plot
                .iter()
                .filter_map(|&((x, y, bw, bh), _)| overlay(x, y, bw, bh, Ink::LabelBack)),
        )
        .collect();
    scene.overlays.splice(plot_backs_at..plot_backs_at, backs);
    // Achsentext vor dem Text des Fadenkreuzes, damit dessen Kästen oben liegen.
    let mut labels: Vec<Label> = prices.into_iter().map(|(_, l)| l).collect();
    labels.extend(stacked_price_axis.into_iter().map(|(_, _, l)| l));
    labels.extend(times.into_iter().map(|(_, _, l)| l));
    labels.extend(draw_time_axis.into_iter().map(|(_, _, _, l)| l));
    labels.extend(auto_label);
    labels.extend(line_labels.plot.into_iter().map(|(_, l)| l));
    labels.append(&mut scene.labels);
    scene.labels = labels;
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decimal::format_fixed;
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
                    volume: 0.0,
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
            volume: 0.0,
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
            volume: 0.0,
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
            volume: 0.0,
        });
        assert_eq!(price_chars(&wider, Tick::of(1e-16)), 24);
        let huge = [Bar {
            time: 0,
            open: 1e300,
            high: 1e300,
            low: 1e300,
            close: 1e300,
            volume: 0.0,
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
                    Bar { time: i as i64, open: p, high: p, low: p, close: p, volume: 0.0 }
                })
                .collect();
            let tick = Tick::of(tick_f).unwrap();
            let chars = price_chars(&data, Some(tick));
            let from = from.min(n - 1);
            let part = &data[from..(from + len).min(n)];
            let (vlo, vhi) = view_range(part, tick_f);
            for x in [vlo, vhi] {
                // Mit der Schreibweise der Achse; bei 1/32 Zweiunddreißigstel.
                let format = PriceFormat::with_decimals(Some(tick), tick.decimals());
                let text = format.text(x.trunc());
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
                    volume: 0.0,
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
            let legend = crosshair::legend_part_chars(&data, tick);
            let (wl, hl) = min_window_logical(pc, legend, index.crosshair_line_chars(), METRICS);
            // Auch die kleinere Mindestgröße einer Zelle im Raster.
            let (cl, rl) = min_cell_logical(pc, legend, index.crosshair_line_chars(), METRICS);
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
                status: None,
                gaps: &[],
                top: 0,
                lines: &[],
                name: None,
                weekend_from: None,
                drawings: None,
                auto_button: None,
                studies: None,
            };
            // Auch mit Namen wie in einer Zelle des Rasters (Codex Raster R2)
            // und mit eingeblendeter „Auto“-Schaltfläche.
            for (scale, decor) in [1.0, 1.25, 1.5, 2.0].into_iter().flat_map(|s| {
                [
                    (s, decor),
                    (
                        s,
                        Decor {
                            name: Some("TESTZ6"),
                            auto_button: Some(AutoButton::Shown),
                            ..decor
                        },
                    ),
                ]
            }) {
                let (wmin, hmin) = ((wl * scale).ceil() as u32, (hl * scale).ceil() as u32);
                let cell = ((cl * scale).ceil() as u32, (rl * scale).ceil() as u32);
                for (w, h) in [(wmin, hmin), cell, (wmin + 37, hmin + 11), (1800, 1050)] {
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
                        let mut hit_count = 0usize;
                        for k in 0..24 {
                            for y in [0.5, ph / 2.0, ph - 0.5] {
                                let x = (f64::from(k) + 0.5) * pw / 24.0;
                                let has_hit =
                                    crosshair::crosshair(&data, view, Some((x, y))).is_some();
                                let scene = chart_scene(&data, view, &layout, decor, Some((x, y)));
                                let cross = scene
                                    .labels
                                    .iter()
                                    .filter(|l| l.style == TextStyle::Crosshair)
                                    .count();
                                if has_hit {
                                    hit_count += 1;
                                    assert!(cross >= 3, "{w}×{h} @{scale}: {cross}");
                                }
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
                                    if o.x == layout.plot.width as i32 + 1
                                        && o.y < layout.plot.height as i32
                                    {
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
                                if cross >= 4 && y == ph - 0.5 && k >= 16 {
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
                        assert!(hit_count >= 16 * 3, "{w}×{h} @{scale}: {hit_count}");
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
        assert_eq!(min_cell_logical(7, 9, 23, METRICS), MIN_CELL_LOGICAL);
        // Viel Text: Zelle und Fenster brauchen gleich viel Breite.
        assert_eq!(
            min_cell_logical(24, 60, 40, METRICS).0,
            min_window_logical(24, 60, 40, METRICS).0
        );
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
                lines: &[],
                name: None,
                weekend_from: None,
                drawings: None,
                auto_button: None,
                studies: None,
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
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let scene = chart_scene(&[], &view, &layout, decor, None);
        let texts: Vec<&str> = scene.hints.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts, ["lädt"]);
        // Ohne Kerzen kein Kasten oben rechts.
        assert!(scene.labels.iter().all(|l| l.text != "lädt"));
        let plain = Decor {
            status: None,
            ..decor
        };
        let scene = chart_scene(&[], &view, &layout, plain, None);
        let texts: Vec<&str> = scene.hints.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts, [geometry::EMPTY_HINT]);
    }

    #[test]
    fn a_wide_status_wraps_in_a_narrow_plot() {
        // Fläche 220 − (32 + 17) = 171 breit, innen 155: 19 Zeichen.
        let index = TimeIndex::new(&[], chicago(), 300);
        let layout = ChartLayout::new(220, 300, 1.0, METRICS, 4);
        let view = Navigator::new(0.25).layout(&[], layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: Some("getrennt, neuer Versuch in 5 s"),
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let scene = chart_scene(&[], &view, &layout, decor, None);
        let texts: Vec<&str> = scene.hints.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts, ["getrennt, neuer\nVersuch in 5 s"]);
        // Breit genug: unverändert.
        let wide = ChartLayout::new(1200, 300, 1.0, METRICS, 4);
        let view = Navigator::new(0.25).layout(&[], wide.plot, 1.0);
        let scene = chart_scene(&[], &view, &wide, decor, None);
        assert_eq!(scene.hints[0].text, "getrennt, neuer Versuch in 5 s");
    }

    #[test]
    fn wrap_rows_breaks_at_spaces_and_keeps_inner_gaps() {
        let len = |t: &str| t.chars().count() as i64;
        assert_eq!(wrap_rows("abc def ghi", 7, len), "abc def\nghi");
        assert_eq!(wrap_rows("abc def ghi", 11, len), "abc def ghi");
        // Ein zu langes Wort steht allein.
        assert_eq!(wrap_rows("abcdefghij kl", 5, len), "abcdefghij\nkl");
        assert_eq!(wrap_rows("abcdefghij", 5, len), "abcdefghij");
        // Spalten der Tickersuche bleiben, führende Leerzeichen auch.
        assert_eq!(wrap_rows("> AB   CD   EFGH", 11, len), "> AB   CD\nEFGH");
        assert_eq!(wrap_rows("  ab cd", 4, len), "  ab\ncd");
        // Nur zu breite Zeilen werden umbrochen.
        assert_eq!(
            wrap_rows("Eingabe: X\n> ABCD STK NASDAQ", 12, len),
            "Eingabe: X\n> ABCD STK\nNASDAQ"
        );
        assert_eq!(wrap_rows("a\nb c", 10, len), "a\nb c");
        assert_eq!(wrap_rows("", 0, len), "");
    }

    #[test]
    fn line_texts_drop_whole_parts_in_a_narrow_plot() {
        use crate::price_lines::{LineKind, PriceLine};
        let len = |t: &str| t.chars().count() as i64;
        let full = "-2 P 540 · 19.12. · 17 T · -4.2%";
        assert_eq!(drop_parts(full, 32, len), full);
        assert_eq!(drop_parts(full, 31, len), "-2 P 540 · 19.12. · 17 T");
        assert_eq!(drop_parts(full, 24, len), "-2 P 540 · 19.12. · 17 T");
        assert_eq!(drop_parts(full, 10, len), "-2 P 540");
        // Der erste Teil bleibt, auch wenn er nicht passt.
        assert_eq!(drop_parts(full, 3, len), "-2 P 540");
        assert_eq!(drop_parts("xxxxx", 2, len), "xxxxx");

        // In der Szene: In einer schmalen Fläche steht der Text gekürzt
        // und ganz sichtbar, in einer breiten ungekürzt.
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let text = "-2 P 4005 · 19.12. · 17 T · -0.1%";
        let lines = [PriceLine {
            price: 4005.0,
            kind: LineKind::ShortPut,
            text: text.into(),
            dashed: false,
        }];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        for (width, whole) in [(1200, true), (260, false)] {
            let layout = ChartLayout::new(width, 300, 1.0, METRICS, price_chars(&data, tick));
            let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
            let scene = chart_scene(&data, &view, &layout, decor, None);
            let l = scene
                .labels
                .iter()
                .find(|l| l.style == TextStyle::Line(LineKind::ShortPut))
                .expect("Text der Linie");
            assert_eq!(l.text == text, whole, "{width}: {}", l.text);
            assert!(text.starts_with(&l.text));
            assert!(text[l.text.len()..].is_empty() || text[l.text.len()..].starts_with(" · "));
            let right = l.left + METRICS.box_width(&l.text, 1.0) as i32;
            assert!(
                right <= l.clip.x0 + l.clip.width as i32,
                "{width}: ganz sichtbar"
            );
        }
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
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width, f64::from(layout.plot.height));
        let cursor = Some((f64::from(pw) / 2.0, ph / 2.0));
        let scene = chart_scene(&data, &view, &layout, decor, cursor);
        let s = scene.labels.iter().find(|l| l.text == status).unwrap();
        // Mit kleinem Abstand unter der Leiste, damit beide Kästen nicht
        // verschmelzen (Bildprüfung Paket 2).
        let gap = (layout.pad_y as i32 / 2).max(1);
        assert_eq!(s.top, 40 + gap + layout.pad_y as i32);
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
    fn the_name_stands_below_the_toolbar_and_leads_the_legend() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some("lädt"),
            gaps: &[],
            top: 40,
            lines: &[],
            name: Some("TESTZ6"),
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let pad_y = layout.pad_y as i32;
        // Ohne Fadenkreuz: nur der Name, links unter der Leiste, im Kasten;
        // der Zustand steht rechts daneben.
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let n = scene.labels.iter().find(|l| l.text == "TESTZ6").unwrap();
        assert_eq!((n.left, n.top), (layout.pad_x as i32, 40 + pad_y));
        assert_eq!(n.style, TextStyle::Crosshair);
        let back = scene
            .overlays
            .iter()
            .find(|o| o.ink == Ink::LabelBack && o.x == 0 && o.y == 40)
            .unwrap();
        assert_eq!(back.h, layout.box_h + 2 * layout.pad_y);
        let s = scene.labels.iter().find(|l| l.text == "lädt").unwrap();
        assert!(s.left > n.left + back.w as i32);
        // Mit Fadenkreuz steht er vor den Werten, nicht zweimal.
        let (pw, ph) = (layout.plot.width, f64::from(layout.plot.height));
        let cursor = Some((f64::from(pw) / 2.0, ph / 2.0));
        let crossed = chart_scene(&data, &view, &layout, decor, cursor);
        let named: Vec<&Label> = crossed
            .labels
            .iter()
            .filter(|l| l.text.contains("TESTZ6"))
            .collect();
        assert_eq!(named.len(), 1);
        assert!(named[0].text.starts_with("TESTZ6  O "), "{}", named[0].text);
        // Ohne Kerzen rückt der Hinweis unter den Namen.
        let flat = ChartLayout::new(600, 190, 2.0, METRICS, pc);
        let empty_view = Navigator::new(0.25).layout(&[], flat.plot, 2.0);
        let empty = chart_scene(&[], &empty_view, &flat, decor, None);
        let name_box = empty
            .overlays
            .iter()
            .find(|o| o.ink == Ink::LabelBack && o.y == 40)
            .unwrap();
        let hint = &empty.hints[0];
        assert!(
            hint.center_y > f64::from(flat.plot.height) / 2.0,
            "gerückt: {hint:?}"
        );
        let rows = hint.text.lines().count() as f64;
        let hint_top = hint.center_y - rows * f64::from(flat.box_h) / 2.0;
        assert!(
            hint_top >= f64::from(name_box.y) + f64::from(name_box.h),
            "{hint:?}"
        );
        // Passen die Treffer der Suche nicht unter den Namen, gehen sie vor.
        let rows = "Eingabe: ABC\n> ABCD  STK\n  ABCE  STK";
        let search = Decor {
            status: Some(rows),
            ..decor
        };
        let short = ChartLayout::new(600, 170, 2.0, METRICS, pc);
        let short_view = Navigator::new(0.25).layout(&[], short.plot, 2.0);
        let found = chart_scene(&[], &short_view, &short, search, None);
        assert!(found.labels.iter().all(|l| l.text != "TESTZ6"));
        let center = f64::from(short.plot.y0) + f64::from(short.plot.height) / 2.0;
        assert_eq!(found.hints[0].center_y, center, "nicht gerückt");
        // In einer schmalen Fläche bekommt er eine eigene Zeile.
        let narrow = ChartLayout::new(420, 600, 2.0, METRICS, pc);
        let view = nav.layout(&data, narrow.plot, 2.0);
        let cursor = Some((f64::from(narrow.plot.width) / 2.0, 200.0));
        let small = chart_scene(&data, &view, &narrow, decor, cursor);
        let first = small
            .labels
            .iter()
            .filter(|l| l.left < narrow.plot.width as i32 && l.style == TextStyle::Crosshair)
            .min_by_key(|l| l.top)
            .unwrap();
        assert_eq!(first.text, "TESTZ6");
        // Ohne Namen bleibt alles wie bisher.
        let plain = chart_scene(
            &data,
            &view,
            &narrow,
            Decor {
                name: None,
                ..decor
            },
            None,
        );
        assert!(plain.labels.iter().all(|l| !l.text.contains("TESTZ6")));
    }

    #[test]
    fn a_status_of_several_rows_is_one_box_with_left_aligned_rows() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "Eingabe: AAP\n> AAPL  STK NASDAQ\n  AAP   STK NYSE";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, price_chars(&data, tick));
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let rows: Vec<_> = status
            .lines()
            .map(|r| scene.labels.iter().find(|l| l.text == r).unwrap())
            .collect();
        assert!(rows.iter().all(|l| l.left == rows[0].left));
        assert!(rows[1].top > rows[0].top && rows[2].top > rows[1].top);
        let back = scene
            .overlays
            .iter()
            .find(|o| o.ink == Ink::LabelBack && o.y == 0)
            .unwrap();
        assert_eq!(back.x + back.w as i32, layout.plot.width as i32);
        assert!(back.y + back.h as i32 > rows[2].top);
        assert_eq!(rows[0].style, TextStyle::Crosshair);
        assert_eq!(rows[1].style, TextStyle::Crosshair, "gewählt");
        assert_eq!(rows[2].style, TextStyle::Normal, "gedimmt");
        // Niedrige Fläche: Die gewählte Zeile bleibt sichtbar.
        let many = "Eingabe: A\n  A1\n  A2\n  A3\n  A4\n> A5";
        let decor_many = Decor {
            status: Some(many),
            ..decor
        };
        let pc = price_chars(&data, tick);
        let low = ChartLayout::new(1800, 120, 1.0, METRICS, pc);
        let view = Navigator::new(0.25).layout(&data, low.plot, 1.0);
        let scene = chart_scene(&data, &view, &low, decor_many, None);
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert!(
            texts.contains(&"Eingabe: A") && texts.contains(&"> A5"),
            "{texts:?}"
        );
        assert!(!texts.contains(&"  A1"));
        // Schmale Fläche mit Fadenkreuz: Eingabe bleibt, Treffer gekürzt.
        let layout = ChartLayout::new(560, 1050, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let cursor = Some((f64::from(layout.plot.width) / 2.0, 300.0));
        let scene = chart_scene(&data, &view, &layout, decor, cursor);
        assert!(scene.labels.iter().any(|l| l.text == "Eingabe: AAP"));
        for l in scene
            .labels
            .iter()
            .filter(|l| l.text.starts_with('>') || l.text.starts_with("  "))
        {
            let w = METRICS.box_width(&l.text, 1.0) as i32;
            assert!(
                l.left >= 0 && l.left + w <= layout.plot.width as i32,
                "{}",
                l.text
            );
        }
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
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as f64);
        for cursor in [None, Some((f64::from(pw) / 2.0, ph / 2.0))] {
            let scene = chart_scene(&data, &view, &layout, decor, cursor);
            assert!(scene.hints.is_empty());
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
        // Werte des Fadenkreuzes: mit Fadenkreuz rückt er darunter, damit
        // eine Eingabe sichtbar bleibt (Bildprüfung Paket 2).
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
        let legend = crossed
            .labels
            .iter()
            .find(|l| l.text.starts_with("O "))
            .unwrap();
        let moved = crossed.labels.iter().find(|l| l.text == status).unwrap();
        assert!(
            moved.top > legend.top + layout.box_h as i32,
            "unter den Werten"
        );
        // Eine Fläche, in die er gar nicht passt: kein Kasten.
        let narrow = ChartLayout::new(box_w - 10 + axis, 1050, 1.0, METRICS, pc);
        let view = Navigator::new(0.25).layout(&data, narrow.plot, 1.0);
        let none = chart_scene(&data, &view, &narrow, decor, None);
        assert!(none.labels.iter().all(|l| l.text != status));
    }

    #[test]
    fn line_texts_give_way_to_the_crosshair_and_short_plots_do_not_panic() {
        use crate::price_lines::{LineKind, PriceLine};
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        // Über der Ansicht: Text oben, mit langem Text bis in die Werte des
        // Fadenkreuzes links oben.
        let long = "x".repeat(200);
        let lines = [PriceLine {
            price: 9000.0,
            kind: LineKind::ShortCall,
            text: long.clone(),
            dashed: false,
        }];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let pinned = format!("▲ {long}");
        let without = chart_scene(&data, &view, &layout, decor, None);
        assert!(without.labels.iter().any(|l| l.text == pinned));
        // Auf der letzten Kerze, damit es ein Fadenkreuz gibt.
        let last_x = view.local_column(data.len() - 1) as f64 + 0.5;
        let cursor = Some((last_x, 300.0));
        let with = chart_scene(&data, &view, &layout, decor, cursor);
        assert!(with.labels.iter().any(|l| l.style == TextStyle::Crosshair));
        assert!(!with.labels.iter().any(|l| l.text == pinned));
        // Mit dem Text fällt auch sein Hintergrund weg.
        let backs = |s: &Scene| {
            s.overlays
                .iter()
                .filter(|o| o.ink == Ink::LabelBack)
                .count()
        };
        assert_eq!(
            backs(&with),
            backs(&chart_scene(
                &data,
                &view,
                &layout,
                Decor {
                    lines: &[],
                    ..decor
                },
                cursor
            ))
        );
        // Fläche niedriger als ein Text unter dem Zustand: kein Absturz.
        for height in 30..80 {
            let layout = ChartLayout::new(400, height, 1.0, METRICS, price_chars(&data, tick));
            if !layout.plot.is_drawable() {
                continue;
            }
            let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
            let decor = Decor {
                status: Some("keine Verbindung"),
                top: 20,
                ..decor
            };
            let _ = chart_scene(&data, &view, &layout, decor, cursor);
        }
    }

    #[test]
    fn price_lines_draw_line_axis_box_and_text() {
        use crate::price_lines::{LineKind, PriceLine};
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let line = |price: f64, kind, text: &str, dashed| PriceLine {
            price,
            kind,
            text: text.into(),
            dashed,
        };
        let lines = [
            line(4005.0, LineKind::ShortPut, "-2 P 4005", false),
            line(4002.0, LineKind::ShortPut, "BE P 4005", true),
            line(5000.0, LineKind::Manual, "", false),
            line(3000.0, LineKind::LongOption, "+1 P 3000", false),
        ];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as i32);
        let box_h = layout.box_h as i32;
        let row = |p: f64| view.local_row(p) as i32;
        let put = Ink::Line(LineKind::ShortPut);
        // Durchgezogen über die ganze Fläche.
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == put && (o.x, o.y, o.w, o.h) == (0, row(4005.0), pw as u32, 1))
        );
        // Gestrichelt: Striche von 6 px im Abstand von 10 px.
        let dashes: Vec<_> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == put && o.y == row(4002.0))
            .collect();
        assert_eq!(dashes.len() as i32, (pw + 9) / 10);
        assert!(dashes.iter().all(|o| o.h == 1 && o.w <= 6 && o.x % 10 == 0));
        // Kasten an der Achse in der Farbe der Linie, Preis darauf.
        let axis_box = scene
            .overlays
            .iter()
            .find(|o| o.ink == put && o.x == pw + 1)
            .unwrap();
        assert_eq!(axis_box.h as i32, box_h);
        assert!(axis_box.y <= row(4005.0) && row(4005.0) < axis_box.y + box_h);
        let price = scene.labels.iter().find(|l| l.text == "4005.00").unwrap();
        assert_eq!(price.style, TextStyle::OnLine);
        // Text in der Fläche in der Farbe der Linie.
        let text = scene.labels.iter().find(|l| l.text == "-2 P 4005").unwrap();
        assert_eq!(text.style, TextStyle::Line(LineKind::ShortPut));
        assert!(text.left < pw);
        // Außerhalb: nur Text am Rand, ohne Linie; ohne eigenen Text der Preis.
        let up = scene.labels.iter().find(|l| l.text == "▲ 5000.00").unwrap();
        assert_eq!((up.top, up.style), (0, TextStyle::Line(LineKind::Manual)));
        let down = scene
            .labels
            .iter()
            .find(|l| l.text == "▼ +1 P 3000")
            .unwrap();
        assert_eq!(down.top, ph - box_h);
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Line(LineKind::Manual))
        );
        // Die Achsenbeschriftung weicht den Kästen.
        let boxes: Vec<_> = scene
            .overlays
            .iter()
            .filter(|o| matches!(o.ink, Ink::Line(_)) && o.x == pw + 1)
            .collect();
        assert_eq!(boxes.len(), 2);
        for l in scene
            .labels
            .iter()
            .filter(|l| l.style == TextStyle::Normal && l.left > pw)
        {
            for b in &boxes {
                assert!(l.top + box_h <= b.y || l.top >= b.y + box_h, "{}", l.text);
            }
        }
        // Die Kästen der beiden Linien nah beieinander überlappen nicht.
        assert!((boxes[0].y - boxes[1].y).abs() >= box_h);
    }

    #[test]
    fn stacking_keeps_order_and_distance() {
        let mut t = [5, 6, 6, 100];
        stack(&mut t, 10, 0, 200);
        assert_eq!(t, [5, 15, 25, 100]);
        let mut t = [195, 196];
        stack(&mut t, 10, 0, 190);
        assert_eq!(t, [180, 190]);
        let mut t = [-50, 0];
        stack(&mut t, 10, 4, 190);
        assert_eq!(t, [4, 14]);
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
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: None,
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

    #[test]
    fn weekend_from_draws_underlay_and_boundary_line() {
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: Some(data[30].time),
            drawings: None,
            auto_button: None,
            studies: None,
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let back: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::WeekendBack)
            .collect();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].x + back[0].w as i32, layout.plot.width as i32);
        assert_eq!(back[0].h, layout.plot.height);
        let sep: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.w == 1)
            .collect();
        assert_eq!(sep.len(), 1);
        assert_eq!(sep[0].x, back[0].x);
        let x = i128::from(sep[0].x);
        assert!(view.local_column(29) < x && x < view.local_column(30));
    }

    #[test]
    fn horizontal_drawings_and_position_lines_stack_together_on_price_axis() {
        let data = bars(80);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let layout = ChartLayout::new(1000, 600, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let mid = data[40].close;
        let pos = [crate::PriceLine {
            price: mid,
            kind: crate::LineKind::ShortPut,
            text: "-1 P".into(),
            dashed: false,
        }];
        let drawn = [
            crate::Drawing {
                id: 1,
                shape: crate::DrawingShape::HorizontalLine { price: mid + 0.05 },
                color: crate::DrawingColor::Blue,
                style: crate::LineStyle::Solid,
                width: crate::StrokeWidth::Thin,
            },
            crate::Drawing {
                id: 2,
                shape: crate::DrawingShape::HorizontalLine { price: mid - 0.05 },
                color: crate::DrawingColor::Teal,
                style: crate::LineStyle::Solid,
                width: crate::StrokeWidth::Thin,
            },
        ];
        let layer = crate::DrawingLayer {
            bar_seconds: 300,
            drawings: &drawn,
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &pos,
            name: None,
            weekend_from: None,
            drawings: Some(&layer),
            auto_button: None,
            studies: None,
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let pw = layout.plot.width as i32;
        let box_h = layout.box_h as i32;
        let price_labels: Vec<&Label> = scene.labels.iter().filter(|l| l.left > pw).collect();
        assert!(price_labels.len() >= 3);
        for (i, a) in price_labels.iter().enumerate() {
            for b in price_labels.iter().skip(i + 1) {
                assert!(
                    !overlaps(a, b, METRICS, 1.0, box_h),
                    "Preistags auf der Achse überlappen sich: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn price_axis_hit_and_auto_button_render_cleanly() {
        let data = bars(80);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let layout = ChartLayout::new(1000, 600, 1.0, METRICS, price_chars(&data, tick));
        let (pw, ph) = (f64::from(layout.plot.width), f64::from(layout.plot.height));
        assert!(!layout.on_price_axis(pw - 0.5, ph / 2.0));
        assert!(layout.on_price_axis(pw, ph / 2.0));
        assert!(layout.on_price_axis(pw + 10.0, 0.0));
        assert!(!layout.on_price_axis(pw + 10.0, ph));
        assert!(!layout.on_price_axis(1000.0, ph / 2.0));
        assert!(!layout.on_price_axis(f64::NAN, 10.0));

        let (ax, ay, aw, ah) = layout.auto_button().unwrap();
        assert_eq!(
            (ax, ay),
            (layout.plot.width as i64 + 1, layout.plot.height as i64 + 1)
        );
        assert!(aw > 0 && ah > 0);

        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: Some(AutoButton::Shown),
            studies: None,
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let auto = scene
            .labels
            .iter()
            .find(|l| l.text == "Auto")
            .expect("Auto-Schaltfläche");
        assert_eq!(auto.style, TextStyle::Accent);
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| { o.ink == Ink::HoverBack && o.x == ax as i32 && o.y == ay as i32 })
        );

        // Gehovert: ActiveCell + Crosshair-Textfarbe.
        let hovered = chart_scene(
            &data,
            &view,
            &layout,
            Decor {
                auto_button: Some(AutoButton::Hovered),
                ..decor
            },
            None,
        );
        let auto_h = hovered
            .labels
            .iter()
            .find(|l| l.text == "Auto")
            .expect("Auto gehovert");
        assert_eq!(auto_h.style, TextStyle::Crosshair);
        assert!(
            hovered
                .overlays
                .iter()
                .any(|o| { o.ink == Ink::ActiveCell && o.x == ax as i32 && o.y == ay as i32 })
        );

        // Sehr schmale Preisachse (1 Zeichen): Fallback „A“.
        let narrow_axis = ChartLayout::new(600, 400, 1.0, METRICS, 1);
        let v_narrow = Navigator::new(1.0).layout(&data, narrow_axis.plot, 1.0);
        let s_narrow = chart_scene(&data, &v_narrow, &narrow_axis, decor, None);
        assert!(s_narrow.labels.iter().any(|l| l.text == "A"));
    }

    #[test]
    fn price_chars_for_range_covers_widened_manual_prices_and_rounding() {
        let cents = Tick::of(0.01);
        assert_eq!(price_chars_for_range(1.0, 6.0, cents), 4);
        assert_eq!(price_chars_for_range(-1000.0, 1006.0, cents), 8);
        assert_eq!(price_chars_for_range(0.0, 99.999, cents), 6);
        assert_eq!(price_chars_for_range(0.0, 99.5, cents), 5);
        assert_eq!(price_chars_for_range(f64::NAN, 10.0, cents), 0);
        let bond = Tick::of(1.0 / 64.0);
        assert_eq!(
            price_chars_for_range(-100.0, 120.0, bond),
            PriceFormat::of(bond.unwrap()).chars(100.0) + 1
        );
        // Manuelle Preisskala darf auch über `MAX_PRICE_CHARS` (24) hinaus
        // verbreitert werden (z. B. 1e-16-Tick weit herausgezoomt → 27 Zeichen).
        let wide_layout = ChartLayout::new(1200, 600, 1.0, METRICS, 27);
        let cap_layout = ChartLayout::new(1200, 600, 1.0, METRICS, MAX_PRICE_CHARS);
        assert!(wide_layout.plot.width < cap_layout.plot.width);
    }

    #[test]
    fn studies_draw_volume_lines_panes_and_their_removal_marks() {
        use crate::geometry::{Stroke, TargetTag};
        use crate::indicators::{Indicator, IndicatorSet, SessionRule};
        use crate::{BarSize, Change, InstrumentKind};
        let mut data = bars(300);
        for (i, b) in data.iter_mut().enumerate() {
            b.volume = 1000.0 + (i % 17) as f64 * 100.0;
        }
        let index = TimeIndex::new(&data, chicago(), 300);
        let list = [
            Indicator::Volume,
            Indicator::Sma(20),
            Indicator::Bollinger(20, 20),
            Indicator::Rsi(14),
            Indicator::Atr(14),
        ];
        let rule = SessionRule::new(InstrumentKind::Future, chicago(), BarSize::M5);
        let mut set = IndicatorSet::new(&list, rule);
        set.update(&data, Change::Full);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let base = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let layout = base.with_panes(2, 300);
        assert_eq!(layout.panes, 2);
        // Die Zeitachse bleibt unten, die Kerzenfläche gibt die Höhe ab.
        assert_eq!(layout.time_top(), base.time_top());
        assert!(layout.plot.height >= 300);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: Some(&layer),
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        // Volumen im unteren Fünftel der Kerzenfläche.
        let bottom = (layout.plot.y0 + layout.plot.height as i32) as f32;
        let top = bottom - layout.plot.height as f32 * studies::VOLUME_SHARE as f32 - 0.01;
        let volume: Vec<_> = scene
            .fills
            .iter()
            .filter(|f| matches!(f.ink, Ink::Volume(_)))
            .collect();
        assert!(!volume.is_empty());
        assert!(volume.iter().all(|f| {
            f.points
                .iter()
                .all(|&(_, y)| y >= top && y <= bottom + 0.01)
        }));
        // SMA 0, Bollinger 1 im Chart; RSI 2 und ATR 3 je in ihrer Fläche.
        let study = |c: u8| -> Vec<&Stroke> {
            scene
                .strokes
                .iter()
                .filter(|s| s.ink == Ink::Study(c))
                .collect()
        };
        assert!(study(0).iter().all(|s| s.clip == layout.plot));
        assert!(study(0).len() > 50);
        assert!(!study(1).is_empty());
        let rsi = layout.pane_rect(0).unwrap();
        let atr = layout.pane_rect(1).unwrap();
        assert!(!study(2).is_empty() && study(2).iter().all(|s| s.clip == rsi));
        assert!(!study(3).is_empty() && study(3).iter().all(|s| s.clip == atr));
        assert!(rsi.y0 > layout.plot.y0 + layout.plot.height as i32);
        assert_eq!(i64::from(atr.y0) + i64::from(atr.height), layout.time_top());
        // Je Indikator ein ×.
        let mut tags: Vec<usize> = scene
            .targets
            .iter()
            .map(|t| match t.tag {
                TargetTag::RemoveIndicator(k) => k,
            })
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, [0, 1, 2, 3, 4]);
        // Werte der letzten Kerze in der Legende.
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.starts_with("SMA 20  ")), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("RSI 14  ")), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("Vol  ")), "{texts:?}");
        // Zu wenig Höhe: keine Flächen.
        let low = ChartLayout::new(600, 160, 1.0, METRICS, 7).with_panes(2, 100);
        assert_eq!(low.panes, 0);
    }

    #[test]
    fn removal_marks_stay_inside_a_narrow_plot() {
        use crate::indicators::{Indicator, IndicatorSet, SessionRule};
        use crate::{BarSize, Change, InstrumentKind};
        let data = bars(80);
        let index = TimeIndex::new(&data, chicago(), 300);
        let list = [Indicator::Volume, Indicator::Bollinger(20, 25)];
        let rule = SessionRule::new(InstrumentKind::Future, chicago(), BarSize::M5);
        let mut set = IndicatorSet::new(&list, rule);
        set.update(&data, Change::Full);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let layout = ChartLayout::new(300, 400, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: None,
            gaps: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            studies: Some(&layer),
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let right = layout.plot.x0 + layout.plot.width as i32;
        // Die Zeile der Bänder ist breiter als die Fläche: ihr × fehlt,
        // das des Volumens bleibt.
        assert_eq!(scene.targets.len(), 1);
        assert!(
            scene
                .targets
                .iter()
                .all(|t| t.rect.x0 + t.rect.width as i32 <= right)
        );
    }
}
