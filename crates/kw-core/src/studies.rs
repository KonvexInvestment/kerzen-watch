//! Zeichnen von Volumen und Indikatoren ([`crate::indicators`]), rein.
//!
//! - **Volumen:** halbtransparente Balken im unteren [`VOLUME_SHARE`] der
//!   Kerzenfläche, in der Farbe ihrer Kerze, ohne eigene Achse; der höchste
//!   sichtbare Wert füllt die Höhe. Liegen mehrere Kerzen in einer
//!   Pixelspalte, steht dort die mit dem größten Volumen.
//! - **Im Chart** stehen Linien auf der Preisskala und Punkte für den SAR.
//!   Kanäle und die Ichimoku-Wolke sind zwischen ihren Grenzen getönt.
//!   Ohne Wert (NaN) bricht die Linie ab. Bei mehr Kerzen als
//!   Pixelspalten zählt je Spalte die letzte Kerze.
//! - **Volumenprofil** ([`Indicator::VolumeProfile`]): waagrechtes
//!   Histogramm der sichtbaren Kerzen am rechten Rand der Kerzenfläche
//!   ([`crate::volume_profile`]), unter den Kerzen und schwach deckend; die
//!   Zeile mit dem größten Volumen ist [`PROFILE_SHARE`] der Breite breit.
//!   Der Wertbereich ist kräftiger gefüllt, der Kontrollpunkt eine dünne
//!   waagrechte Linie über die ganze Breite.
//! - **Pivots** ([`Indicator::Pivots`]): der Preis jedes Pivots in der
//!   Farbe des Indikators, mittig über dem Hoch bzw. unter dem Tief
//!   ([`pivot_marks`]); wo er eine gezeichnete Kerze, einen anderen Preis
//!   oder einen Kasten des Charts (Fadenkreuz, Legende, Zustand, Texte der
//!   Preislinien) verdecken würde, etwa herausgezoomt, nur ein kleiner
//!   Punkt.
//! - **TD Sequential** ([`Indicator::TdSequential`]): Zahlen von Setup und
//!   Countdown an den Kerzen und gestrichelte TDST-Linien
//!   ([`td_sequential`]); die Zahlen weichen den Pivots.
//! - **Unterflächen** ([`ChartLayout::with_panes`]) werden je Art gruppiert
//!   ([`pane_groups`]). Rechts steht die Werteachse mit festem oder an den
//!   sichtbaren Bereich angepasstem Maßstab. MACD erscheint
//!   immer mit der Nulllinie. Das Histogramm des MACD steht als Balken um
//!   die Nulllinie, über null in der Farbe steigender Kerzen, darunter in
//!   der fallender; kräftig, solange es sich von null entfernt (über null
//!   steigt, unter null fällt), sonst blass. Steht die Maus in einer
//!   Unterfläche, zeigt sie eine waagrechte Linie und den Wert an der
//!   Achse.
//! - **Legende:** je Indikator eine Zeile mit Name, Wert an der Spalte des
//!   Fadenkreuzes (sonst der letzten Kerze) und `×` zum Entfernen (eine
//!   Klickfläche, [`TargetTag::RemoveIndicator`]): Volumen und Indikatoren
//!   im Chart unter den Werten des Fadenkreuzes, die der Unterflächen oben
//!   links in ihrer Fläche. Hat keine der sichtbaren Kerzen Volumen (etwa
//!   ein Index), stehen Volumen, Volumenprofil und ein VWAP ohne Wert
//!   gedämpft als `Name · ohne Volumen` da ([`NO_VOLUME_HINT`]); passt der
//!   Hinweis nicht, bleibt der gedämpfte Name.
//! - **Farben** folgen der Auswahl ([`Ink::Study`]). Mehrere Kurven wie %K
//!   und %D bekommen eigene Farben. Trendrichtungen nutzen die Kerzenfarben.

use crate::DrawingColor;
use crate::bar::Bar;
use crate::chart::ChartLayout;
use crate::crosshair::price_format_exact;
use crate::decimal::Tick;
use crate::geometry::{
    Direction, Fill, Ink, Label, Overlay, Scene, Stroke, Target, TargetTag, TextStyle,
};
use crate::indicators::{
    Indicator, MACD_HISTOGRAM, MACD_LINE, MACD_SIGNAL, Output, PIVOT_HIGH, PIVOT_LOW, Place,
};
use crate::price_format::PriceFormat;
use crate::text::TextMetrics;
use crate::view::{PlotRect, SUBPIXEL, Viewport};
use crate::volume_profile::{ProfileCache, ProfileKey, volume_profile};

mod td_sequential;
mod trend;
mod yearly_open;

pub(crate) use yearly_open::draw_year_pieces;

/// Zahl der Farben für Indikatoren (Palette in `kw-render`).
pub const STUDY_COLORS: u8 = 8;
/// Anteil der Kerzenfläche für das Volumen.
pub const VOLUME_SHARE: f64 = 0.2;
/// Deckkraft der Volumenbalken.
pub const VOLUME_ALPHA: u8 = 0x58;
/// Deckkraft der Fläche zwischen den Bändern eines Kanals.
pub const BAND_ALPHA: u8 = 0x07;
/// Kleinste halbe Höhe der Fläche des MACD in Ticks.
pub const MACD_FLOOR_TICKS: f64 = 0.01;
/// Linienstärke der Indikatoren in logischen Pixeln.
pub const LINE_LOGICAL: f64 = 1.5;
/// Werte des RSI mit Hilfslinie.
pub const RSI_GUIDES: [f64; 2] = [70.0, 30.0];
/// Zeichen zum Entfernen eines Indikators in der Legende.
pub const REMOVE_MARK: &str = "×";
/// Hinweis in der Legende hinter einem Indikator, der aus dem Volumen
/// rechnet, wenn die sichtbaren Kerzen keines haben.
pub const NO_VOLUME_HINT: &str = "ohne Volumen";
/// Größte Breite des Volumenprofils als Anteil der Kerzenfläche.
pub const PROFILE_SHARE: f64 = 0.25;
/// Deckkraft der Zeilen des Volumenprofils außerhalb und innerhalb des
/// Wertbereichs. Gemischt wird linear; schon kleine Werte sind deutlich
/// zu sehen.
pub const PROFILE_ALPHA: u8 = 0x0c;
pub const VALUE_AREA_ALPHA: u8 = 0x1e;
/// Deckkraft der Linie des Kontrollpunkts.
pub const CONTROL_ALPHA: u8 = 0xb0;
/// Deckkraft der Balken des MACD-Histogramms, die sich von null entfernen,
/// und der übrigen.
pub const HISTOGRAM_ALPHA: u8 = 0xc0;
pub const HISTOGRAM_FADING_ALPHA: u8 = 0x60;
/// Abstand der Preise und Punkte der Pivots vom Hoch bzw. Tief in
/// logischen Pixeln.
pub const PIVOT_GAP_LOGICAL: f64 = 3.0;
/// Kantenlänge des Punkts eines Pivots ohne Platz für den Preis, logisch.
pub const PIVOT_DOT_LOGICAL: f64 = 3.0;

/// Werte der Indikatoren eines Charts zum Zeichnen.
#[derive(Debug, Clone, Copy)]
pub struct StudyLayer<'a> {
    /// In der Reihenfolge der Auswahl, gleich lang wie die Reihe.
    pub outputs: &'a [Output],
}

impl StudyLayer<'_> {
    pub(crate) fn shows_volume(&self) -> bool {
        self.outputs
            .iter()
            .any(|o| o.indicator == Indicator::Volume)
    }
}

/// Je eine Unterfläche für jede Art mit eigener Fläche, in der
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

/// Eigene Farben für zwei Linien, z. B. %K und %D. Trendrichtungen
/// verwenden die Farben steigender und fallender Kerzen.
fn color_slots(indicator: Indicator) -> u8 {
    match indicator {
        Indicator::Volume => 0,
        Indicator::Ichimoku(..) => 3,
        Indicator::Macd(..) | Indicator::Stochastic(..) | Indicator::StochRsi(..) => 2,
        _ => 1,
    }
}

/// Erste Farbe je Ausgabe: Volumen ohne, sonst fortlaufend.
fn colors(outputs: &[Output]) -> Vec<u8> {
    let mut next = 0u8;
    outputs
        .iter()
        .map(|o| {
            let slots = color_slots(o.indicator);
            if slots == 0 {
                return 0;
            }
            let c = next;
            next = (next + slots) % STUDY_COLORS;
            c
        })
        .collect()
}

/// Die Farbe nach `c`, etwa für das Signal des MACD.
fn second_color(c: u8) -> u8 {
    (c + 1) % STUDY_COLORS
}

/// Eine gemeinsame Farbzuordnung für die gezeichnete Kurve und ihren
/// Wert am Fadenkreuz. Maßgeblich ist die Nummer der Datenreihe, auch
/// wenn z. B. +DI und −DI schon vor dem ersten ADX vorliegen.
fn line_color(study: Indicator, index: usize, color: u8) -> (Ink, TextStyle) {
    use Indicator::*;
    let study_color = |c| (Ink::Study(c), TextStyle::Study(c));
    match (study, index) {
        (Supertrend(..), 0) | (Adx(_), 1) | (Ichimoku(..), 2) => {
            (Ink::Drawing(DrawingColor::Teal), TextStyle::Up)
        }
        (Supertrend(..), 1) | (Adx(_), 2) | (Ichimoku(..), 3) => {
            (Ink::Drawing(DrawingColor::Red), TextStyle::Down)
        }
        (Stochastic(..) | StochRsi(..) | Ichimoku(..), 1) | (Macd(..), MACD_SIGNAL) => {
            study_color(second_color(color))
        }
        (Ichimoku(..), 4) => study_color(second_color(second_color(color))),
        _ => study_color(color),
    }
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        radius: 0,
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

fn label(text: String, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
        face: Default::default(),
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
pub(crate) fn draw_volume(scene: &mut Scene, bars: &[Bar], view: &Viewport) {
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

/// `true` für Indikatoren, die Linien in die Kerzenfläche zeichnen
/// oder dort Punkte wie beim Parabolic SAR setzen.
fn draws_line(indicator: Indicator) -> bool {
    indicator.place() == Place::Price
        && !matches!(
            indicator,
            Indicator::VolumeProfile(_)
                | Indicator::Pivots(..)
                | Indicator::TdSequential
                | Indicator::YearlyOpen
        )
}

/// `true`, wenn einer der Indikatoren Linien in die Kerzenfläche zeichnet
/// und sie dafür abgetastet werden muss.
fn draws_lines(outputs: &[Output]) -> bool {
    outputs.iter().any(|o| draws_line(o.indicator))
}

/// Volumen, Profil und Linien im Chart: Volumen und Profil unter die
/// Kerzen, Linien darüber.
#[cfg(test)]
pub(crate) fn draw_plot(scene: &mut Scene, bars: &[Bar], view: &Viewport, layer: &StudyLayer<'_>) {
    if layer.shows_volume() {
        draw_volume(scene, bars, view);
    }
    draw_indicators_beside(scene, bars, view, layer, 0.0);
}

/// Profil und Linien ohne die bereits mit den Kerzen gezeichneten Volumenbalken.
/// Das Profil endet `right_inset` Pixel vor dem rechten Rand der Kerzenfläche,
/// damit es neben dem Auszahlungsprofil der Optionen steht statt darunter.
pub(crate) fn draw_indicators_beside(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layer: &StudyLayer<'_>,
    right_inset: f64,
) {
    let colors = colors(layer.outputs);
    // Profile zuerst: Sie hängen am sichtbaren Bereich und am Speicher,
    // nicht an der Abtastung, die bei jeder Bewegung des Fadenkreuzes alle
    // sichtbaren Kerzen abläuft (Codex Analyse R2).
    for (o, &c) in layer.outputs.iter().zip(&colors) {
        if let Indicator::VolumeProfile(rows) = o.indicator {
            draw_profile(
                scene,
                bars,
                view,
                rows,
                Ink::Study(c),
                &o.profile,
                right_inset,
            );
        }
    }
    // TDST-Linien von TD Sequential.
    for (o, &c) in layer.outputs.iter().zip(&colors) {
        if o.indicator == Indicator::TdSequential {
            td_sequential::draw_levels(scene, bars.len(), view, o, Ink::Study(c));
        }
    }
    // Ohne Linien im Chart (etwa nur Volumen und Profil) keine Abtastung.
    if !draws_lines(layer.outputs) {
        return;
    }
    let points = sample(view, bars.len());
    let width = (LINE_LOGICAL * view.scale) as f32;
    let y_of = |v: f64| view.price_to_y(v);
    for (o, &c) in layer.outputs.iter().zip(&colors) {
        if !draws_line(o.indicator) {
            continue;
        }
        let ink = Ink::Study(c);
        if let Indicator::Ichimoku(_, _, _, shift) = o.indicator {
            trend::ichimoku(scene, view, &points, o, shift as usize, c);
            continue;
        }
        if matches!(o.indicator, Indicator::ParabolicSar(..)) {
            if let Some(values) = o.lines.first() {
                trend::dots(scene, view, &points, values, ink);
            }
            continue;
        }
        if matches!(
            o.indicator,
            Indicator::Bollinger(..) | Indicator::Keltner(..) | Indicator::Donchian(_)
        ) && o.lines.len() == 3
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
        for (index, line) in o.lines.iter().enumerate() {
            let (ink, _) = line_color(o.indicator, index, c);
            polyline(scene, &points, line, y_of, width, ink, view.plot);
        }
    }
}

/// Kasten `(x, y, Breite, Höhe)` in physischen Pixeln.
pub(crate) type PixelBox = (i64, i64, i64, i64);

fn boxes_meet(a: PixelBox, b: PixelBox) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Texte und Punkte an Kerzen (Pivots, TD Sequential), je mit seinem
/// Kasten, damit der Chart es mit seinen anderen Kästen abgleichen kann.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StudyMarks {
    /// Preise.
    pub texts: Vec<(PixelBox, Label)>,
    /// Punkte, wo kein Text Platz hat.
    pub dots: Vec<(PixelBox, Overlay)>,
}

/// Texte und Punkte aller Indikatoren an Kerzen: erst die Pivots
/// ([`pivot_marks`]), dann TD Sequential (`td_sequential::td_marks`), das
/// auch den Pivots weicht.
#[allow(clippy::too_many_arguments)]
pub(crate) fn study_marks(
    bars: &[Bar],
    drawn: &[Bar],
    view: &Viewport,
    layer: &StudyLayer<'_>,
    metrics: TextMetrics,
    tick: Option<Tick>,
    taken: &[PixelBox],
) -> StudyMarks {
    let mut marks = pivot_marks(bars, drawn, view, layer, metrics, tick, taken);
    if layer
        .outputs
        .iter()
        .any(|o| o.indicator == Indicator::TdSequential)
    {
        let taken: Vec<PixelBox> = taken
            .iter()
            .copied()
            .chain(marks.texts.iter().map(|(r, _)| *r))
            .chain(marks.dots.iter().map(|(r, _)| *r))
            .collect();
        let td = td_sequential::td_marks(bars, drawn, view, layer.outputs, metrics, &taken);
        marks.texts.extend(td.texts);
        marks.dots.extend(td.dots);
    }
    marks
}

/// Preise oder Punkte der Pivots an den sichtbaren Kerzen, mittig über
/// jedem Hoch und unter jedem Tief ([`PIVOT_GAP_LOGICAL`] Abstand), in der
/// Farbe des Indikators, ganz in der Kerzenfläche (am oberen oder unteren
/// Rand rücken sie hinein). Der Preis steht genau wie gemeldet, wie im
/// Fadenkreuz ([`crate::crosshair::price_format_exact`]).
///
/// Ein Preis steht nur, wo er Platz hat: höchstens so breit wie die
/// Kerzen, die der Pivot zu jeder Seite prüft, waagrecht ganz in der
/// Fläche, ohne eine der gezeichneten Kerzen `drawn` (etwa Heikin-Ashi),
/// einen Preis weiter rechts oder einen der belegten Kästen `taken` zu
/// berühren. Sonst steht dort ein kleiner Punkt ([`PIVOT_DOT_LOGICAL`]),
/// waagrecht auf die Fläche beschnitten; einer, der den davor gesetzten
/// derselben Seite oder einen belegten Kasten berührt, fällt weg.
/// Herausgezoomt sind es nur Punkte; Preise werden dann gar nicht erst
/// geschrieben.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pivot_marks(
    bars: &[Bar],
    drawn: &[Bar],
    view: &Viewport,
    layer: &StudyLayer<'_>,
    metrics: TextMetrics,
    tick: Option<Tick>,
    taken: &[PixelBox],
) -> StudyMarks {
    let mut out = StudyMarks::default();
    if !layer
        .outputs
        .iter()
        .any(|o| matches!(o.indicator, Indicator::Pivots(..)))
    {
        return out;
    }
    let drawn = if drawn.len() == bars.len() {
        drawn
    } else {
        bars
    };
    let p = view.plot;
    let (left_edge, right_edge) = (i64::from(p.x0), i64::from(p.x0) + i64::from(p.width));
    let (top_edge, bottom_edge) = (i64::from(p.y0), i64::from(p.y0) + i64::from(p.height));
    let text_h = i64::from(metrics.box_height(view.scale));
    let dot = ((PIVOT_DOT_LOGICAL * view.scale).round() as i64).max(1);
    if dot > bottom_edge - top_edge {
        return out;
    }
    let gap = (PIVOT_GAP_LOGICAL * view.scale).round() as i64;
    let spacing = view.spacing as f64 / SUBPIXEL as f64;
    let glyph = metrics.width("0", view.scale);
    let half_body = i64::try_from(view.body_half()).unwrap_or(0);
    let range = view.drawn_range(bars.len());
    let colors = colors(layer.outputs);
    // Spalten und Zeilen der gezeichneten Kerze `j`.
    let candle = |j: usize| -> Option<PixelBox> {
        let col = left_edge + i64::try_from(view.local_column(j)).ok()?;
        let (hi, lo) = (
            view.price_to_y(drawn[j].high),
            view.price_to_y(drawn[j].low),
        );
        if !hi.is_finite() || !lo.is_finite() {
            return None;
        }
        let (hi, lo) = (hi.floor() as i64, lo.floor() as i64);
        Some((
            col - half_body,
            hi.min(lo),
            2 * half_body + 1,
            (lo - hi).abs() + 1,
        ))
    };
    for (o, &c) in layer.outputs.iter().zip(&colors) {
        let Indicator::Pivots(left, right) = o.indicator else {
            continue;
        };
        if o.lines.len() != 2 {
            continue;
        }
        let side = left.min(right) as usize;
        // Halbe Breite, die ein Preis höchstens haben darf; reicht sie
        // nicht einmal für ein Zeichen, gibt es nur Punkte.
        let reach = side as f64 * spacing;
        let texts_possible = 2.0 * reach >= glyph && text_h <= bottom_edge - top_edge;
        let mut last_dot: [Option<PixelBox>; 2] = [None, None];
        for i in range.clone().rev() {
            for (k, above) in [(PIVOT_HIGH, true), (PIVOT_LOW, false)] {
                let Some(v) = o.lines[k].get(i).copied().filter(|v| v.is_finite()) else {
                    continue;
                };
                let y = view.price_to_y(v);
                if !y.is_finite() {
                    continue;
                }
                // Der Pivot selbst liegt außerhalb der Fläche: nichts.
                let row = y.floor() as i64;
                if row < top_edge || row >= bottom_edge {
                    continue;
                }
                let Ok(center) = i64::try_from(view.local_column(i)) else {
                    continue;
                };
                let center = left_edge + center;
                let place = |h: i64| {
                    let top = if above { row - gap - h } else { row + 1 + gap };
                    top.clamp(top_edge, (bottom_edge - h).max(top_edge))
                };
                let free = |r: PixelBox| !taken.iter().any(|t| boxes_meet(r, *t));
                if texts_possible {
                    let text = price_format_exact(v, tick).text(v);
                    let w = i64::from(metrics.box_width(&text, view.scale));
                    let x = center - w / 2;
                    let rect = (x, place(text_h), w, text_h);
                    // Nur die Kerzen in Reichweite können unter dem Text
                    // liegen.
                    let near = i.saturating_sub(side + 1)..(i + side + 2).min(drawn.len());
                    let fits = w as f64 / 2.0 <= reach
                        && x >= left_edge
                        && x + w <= right_edge
                        && free(rect)
                        && !out.texts.iter().any(|(r, _)| boxes_meet(*r, rect))
                        && !near.filter_map(candle).any(|b| boxes_meet(b, rect));
                    if fits && let Some(l) = label(text, x, rect.1, TextStyle::Study(c), p) {
                        out.texts.push((rect, l));
                        continue;
                    }
                }
                let x0 = (center - dot / 2).max(left_edge);
                let x1 = (center - dot / 2 + dot).min(right_edge);
                let rect = (x0, place(dot), x1 - x0, dot);
                if rect.2 <= 0 || !free(rect) || last_dot[k].is_some_and(|d| boxes_meet(d, rect)) {
                    continue;
                }
                if let Some(d) = overlay(rect.0, rect.1, rect.2, rect.3, Ink::Study(c)) {
                    out.dots.push((rect, d));
                    last_dot[k] = Some(rect);
                }
            }
        }
    }
    out
}

/// Rechteck von `left` bis `right` und `top` bis `bottom` als Fläche.
fn quad(left: f64, top: f64, right: f64, bottom: f64, ink: Ink, alpha: u8, clip: PlotRect) -> Fill {
    Fill {
        points: [
            (left as f32, top as f32),
            (right as f32, top as f32),
            (right as f32, bottom as f32),
            (left as f32, bottom as f32),
        ],
        ink,
        alpha,
        clip,
    }
}

/// Volumenprofil der sichtbaren Kerzen am rechten Rand der Kerzenfläche:
/// je Zeile ein Balken nach links (unter den Kerzen), dazu die Linie des
/// Kontrollpunkts über die ganze Breite. Ohne Volumen nichts. Gerechnet
/// wird nur bei anderem Ausschnitt oder nach einer Änderung der Kerzen
/// ([`ProfileCache`]); Fadenkreuz und Countdown zeichnen nur (Codex
/// Analyse R1).
fn draw_profile(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    rows: u32,
    ink: Ink,
    cache: &ProfileCache,
    right_inset: f64,
) {
    let range = view.drawn_range(bars.len());
    let key = ProfileKey::of(bars, range.clone(), rows);
    let Some(profile) = cache.get_or_compute(key, || volume_profile(&bars[range], rows)) else {
        return;
    };
    let p = view.plot;
    let left = f64::from(p.x0);
    let right = left + f64::from(p.width) - right_inset.clamp(0.0, f64::from(p.width) / 2.0);
    let max_w = f64::from(p.width) * PROFILE_SHARE;
    let max_v = profile.max_volume();
    // Ein Pixel (bei Skalierung 2 zwei) Abstand zwischen hohen Zeilen.
    let gap = view.scale.round().max(1.0);
    for (row, &v) in profile.volumes.iter().enumerate() {
        if v <= 0.0 {
            continue;
        }
        let (lo, hi) = profile.row_edges(row);
        let (top, bottom) = (view.price_to_y(hi), view.price_to_y(lo));
        if !(top.is_finite() && bottom.is_finite()) {
            continue;
        }
        let top = if bottom - top >= 4.0 * gap {
            top + gap
        } else {
            top
        };
        let w = (v / max_v * max_w).max(1.0);
        let alpha = if profile.in_value_area(row) {
            VALUE_AREA_ALPHA
        } else {
            PROFILE_ALPHA
        };
        scene
            .fills
            .push(quad(right - w, top, right, bottom, ink, alpha, p));
    }
    let y = view.price_to_y(profile.control_price());
    if y.is_finite() {
        scene.strokes.push(Stroke {
            x0: left as f32,
            y0: y as f32,
            x1: right as f32,
            y1: y as f32,
            width: view.scale.max(1.0) as f32,
            dash: 0.0,
            gap: 0.0,
            ink,
            alpha: CONTROL_ALPHA,
            clip: p,
        });
    }
}

/// Histogramm des MACD: je abgetasteter Kerze ein Balken von der Nulllinie
/// bis zum Wert, so breit wie ein Kerzenkörper. Über null in der Farbe
/// steigender Kerzen, darunter in der fallender; kräftig, wenn der Wert
/// sich von null entfernt (über null größer, unter null kleiner als bei der
/// Kerze davor) oder keiner davor ist, sonst blass. Null zeichnet nichts.
fn histogram(
    scene: &mut Scene,
    points: &[(usize, f64)],
    values: &[f64],
    half: f64,
    y_of: &impl Fn(f64) -> f64,
    clip: PlotRect,
) {
    let base = y_of(0.0);
    if !base.is_finite() {
        return;
    }
    for &(i, x) in points {
        let h = values.get(i).copied().unwrap_or(f64::NAN);
        let y = y_of(h);
        if !(h.is_finite() && y.is_finite()) || h == 0.0 {
            continue;
        }
        let before = i
            .checked_sub(1)
            .and_then(|j| values.get(j))
            .copied()
            .filter(|v| v.is_finite());
        let (direction, growing) = if h > 0.0 {
            (Direction::Up, before.is_none_or(|b| h > b))
        } else {
            (Direction::Down, before.is_none_or(|b| h < b))
        };
        // Mindestens ein Pixel hoch, damit kleine Werte sichtbar bleiben.
        let (top, bottom) = if h > 0.0 {
            (y.min(base - 1.0), base)
        } else {
            (base, y.max(base + 1.0))
        };
        let alpha = if growing {
            HISTOGRAM_ALPHA
        } else {
            HISTOGRAM_FADING_ALPHA
        };
        scene.fills.push(quad(
            x - 0.5 - half,
            top,
            x + 0.5 + half,
            bottom,
            Ink::Volume(direction),
            alpha,
            clip,
        ));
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

/// OBV und die A/D-Linie können negativ sein und sehr große Werte annehmen.
fn signed_volume_text(v: f64) -> String {
    if v.abs() < 1000.0 {
        return fixed(v, 2)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    format!("{sign}{}", volume_text(v.abs()))
}

/// Abstand zwischen Name und Werten einer Zeile der Legende.
const VALUE_GAP: &str = "  ";

/// Zahl mit `decimals` Stellen, ohne Minus vor einer gerundeten Null
/// (`-0.000` wird `0.000`).
fn fixed(v: f64, decimals: usize) -> String {
    let text = format!("{v:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_owned(),
        _ => text,
    }
}

/// Werte einer Spalte. Die Zuordnung zur Linie geschieht vor dem Auslassen
/// noch nicht berechneter Werte, insbesondere bei ADX und Ichimoku.
fn value_parts(
    o: &Output,
    bars: &[Bar],
    span: (usize, usize),
    format: &PriceFormat,
    decimals: usize,
    color: u8,
) -> Vec<(String, TextStyle)> {
    let (first, i) = span;
    let at = |k: usize| {
        o.lines
            .get(k)
            .and_then(|l| l.get(i))
            .copied()
            .filter(|v| v.is_finite())
    };
    let style = |index| line_color(o.indicator, index, color).1;
    let value = match o.indicator {
        // Das größte Volumen der Spalte, wie [`draw_volume`] es zeichnet.
        Indicator::Volume => {
            return bars
                .get(first.min(i)..=i)
                .map(|b| {
                    (
                        volume_text(b.iter().map(|b| b.volume).fold(0.0, f64::max)),
                        TextStyle::Normal,
                    )
                })
                .into_iter()
                .collect();
        }
        // Gerechnete Preise liegen selten auf einem Tick: bei Anleihen dann
        // dezimal ([`PriceFormat::exact_text`], Codex Indikatoren R1).
        Indicator::Sma(_)
        | Indicator::Ema(_)
        | Indicator::Vwap
        | Indicator::Wma(_)
        | Indicator::Hma(_)
        | Indicator::Dema(_)
        | Indicator::Vwma(_)
        | Indicator::ParabolicSar(..) => at(0).map(|v| format.exact_text(v)),
        Indicator::Ichimoku(_, _, _, shift) => {
            return trend::ichimoku_values(o, i, shift as usize, format, color);
        }
        Indicator::Bollinger(..) | Indicator::Keltner(..) | Indicator::Donchian(_) => {
            return (0..3)
                .filter_map(at)
                .map(|v| (format.exact_text(v), style(0)))
                .collect();
        }
        Indicator::Supertrend(..) => {
            return (0..2)
                .find_map(|k| at(k).map(|v| (format.exact_text(v), style(k))))
                .into_iter()
                .collect();
        }
        Indicator::Rsi(_) | Indicator::WilliamsR(_) | Indicator::Cci(_) | Indicator::Mfi(_) => {
            at(0).map(|v| fixed(v, 2))
        }
        Indicator::Stochastic(..) | Indicator::StochRsi(..) | Indicator::Adx(_) => {
            let names: &[&str] = if matches!(o.indicator, Indicator::Adx(_)) {
                &["", "+DI ", "-DI "]
            } else {
                &["%K ", "%D "]
            };
            return names
                .iter()
                .enumerate()
                .filter_map(|(k, name)| at(k).map(|v| (format!("{name}{v:.2}"), style(k))))
                .collect();
        }
        Indicator::Cmf(_) => at(0).map(|v| fixed(v, 3)),
        Indicator::RelativeVolume(_) => at(0).map(|v| format!("{v:.2}×")),
        Indicator::Roc(_) => at(0).map(|v| format!("{}%", fixed(v, 2))),
        Indicator::Obv | Indicator::AdLine => at(0).map(signed_volume_text),
        Indicator::Atr(_) | Indicator::StdDev(_) | Indicator::Momentum(_) => {
            at(0).map(|v| fixed(v, decimals))
        }
        // Linie, Signal und Histogramm mit denselben Stellen wie der ATR.
        Indicator::Macd(..) => {
            let (Some(line), Some(signal), Some(histogram)) =
                (at(MACD_LINE), at(MACD_SIGNAL), at(MACD_HISTOGRAM))
            else {
                return Vec::new();
            };
            let bar = if histogram > 0. {
                TextStyle::Up
            } else if histogram < 0. {
                TextStyle::Down
            } else {
                TextStyle::Normal
            };
            return vec![
                (fixed(line, decimals), style(MACD_LINE)),
                (fixed(signal, decimals), style(MACD_SIGNAL)),
                (fixed(histogram, decimals), bar),
            ];
        }
        // Das Profil hängt am sichtbaren Bereich, nicht an einer Kerze; die
        // Pivots stehen als Texte im Chart.
        Indicator::VolumeProfile(_)
        | Indicator::Pivots(..)
        | Indicator::TdSequential
        | Indicator::YearlyOpen => None,
    };
    value.map(|v| (v, style(0))).into_iter().collect()
}

#[cfg(test)]
fn value_text(
    o: &Output,
    bars: &[Bar],
    span: (usize, usize),
    format: &PriceFormat,
    decimals: usize,
) -> Option<String> {
    let parts = value_parts(o, bars, span, format, decimals, 0);
    (!parts.is_empty()).then(|| {
        parts
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(VALUE_GAP)
    })
}

/// Eine Zeile hat eine gemeinsame Breite und eine einzige Klickfläche.
/// Farbwechsel merken sich die Byteposition im fertigen Text. So bleiben
/// alle Werte auch bei gebrochener Skalierung im selben Zeichenraster.
struct LegendRow {
    text: String,
    style: TextStyle,
    changes: Vec<(usize, TextStyle)>,
}

impl LegendRow {
    fn new(text: String, style: TextStyle) -> Self {
        Self {
            text,
            style,
            changes: Vec::new(),
        }
    }

    /// Ganze Werte von links übernehmen, bis der nächste nicht mehr passt.
    fn fitted(
        name: &str,
        style: TextStyle,
        parts: &[(String, TextStyle)],
        fits: impl Fn(&str) -> bool,
    ) -> Option<Self> {
        if !fits(name) {
            return None;
        }
        let mut row = Self::new(name.to_owned(), style);
        let mut current = style;
        for (text, style) in parts {
            let end = row.text.len();
            row.text.push_str(VALUE_GAP);
            let start = row.text.len();
            row.text.push_str(text);
            if !fits(&row.text) {
                row.text.truncate(end);
                break;
            }
            if *style != current {
                row.changes.push((start, *style));
                current = *style;
            }
        }
        Some(row)
    }
}

/// Größte Zahl von Stellen bis `max`, mit der `lo` und `hi` (die breitesten
/// Werte des Bereichs) nach `fits` an die Achse passen; sonst 0.
fn fit_decimals(lo: f64, hi: f64, max: usize, fits: impl Fn(&str) -> bool) -> usize {
    (0..=max)
        .rev()
        .find(|&d| fits(&fixed(lo, d)) && fits(&fixed(hi, d)))
        .unwrap_or(0)
}

/// Eine Zeile der Legende mit einem gemeinsamen × für alle Werte.
#[allow(clippy::too_many_arguments)]
fn legend_row(
    scene: &mut Scene,
    k: usize,
    row: &LegendRow,
    left: i64,
    top: i64,
    metrics: TextMetrics,
    layout: &ChartLayout,
    clip: PlotRect,
) -> i64 {
    let scale = layout.scale;
    let width_of = |t: &str| i64::from(metrics.box_width(t, scale));
    let gap = width_of(" ");
    let text_w = width_of(&row.text);
    let mark_w = width_of(REMOVE_MARK);
    let mark_left = left + text_w + gap;
    let mut start = 0;
    let mut style = row.style;
    for (end, next) in row
        .changes
        .iter()
        .copied()
        .chain([(row.text.len(), row.style)])
    {
        let text = row.text[start..end].trim_end().to_owned();
        scene.labels.extend(label(
            text,
            left + width_of(&row.text[..start]),
            top,
            style,
            clip,
        ));
        start = end;
        style = next;
    }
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

/// Feiner als so viele Stellen über dem Tick (ein Tausendstel Tick) zeigen
/// ATR und MACD nichts mehr an.
pub const STUDY_EXTRA_DECIMALS: usize = 3;

/// Stellen für ATR und MACD: mindestens die des ATR ([`atr_decimals`]),
/// dazu so viele, dass `magnitude` (der größte Betrag des gezeigten
/// Bereichs) drei gültige Ziffern hat, aber höchstens
/// [`STUDY_EXTRA_DECIMALS`] mehr als der Tick. Bei feinem Tick (etwa
/// 0,0000005) stehen so Werte um 0,00001 nicht als 0.0000 da (Codex
/// Analyse R3). An die Breite der Achse passt sie danach [`fit_decimals`]
/// an.
fn study_decimals(tick_decimals: usize, magnitude: f64) -> usize {
    let wanted = if magnitude.is_finite() && magnitude > 0.0 {
        (2.0 - magnitude.log10().floor()).max(0.0) as usize
    } else {
        0
    };
    atr_decimals(tick_decimals).max(wanted.min(tick_decimals + STUDY_EXTRA_DECIMALS))
}

/// Größter Betrag der Linien eines Indikators an Kerze `i`; 0 ohne Wert.
fn magnitude_at(o: &Output, i: usize) -> f64 {
    o.lines
        .iter()
        .filter_map(|l| l.get(i))
        .filter(|v| v.is_finite())
        .fold(0.0, |m, v| m.max(v.abs()))
}

/// Alle Studien der Volumenkategorie setzen Umsatzdaten voraus.
fn needs_volume(indicator: Indicator) -> bool {
    indicator.info().category == crate::indicators::Category::Volume
}

/// `true`, wenn eine der Kerzen Volumen hat (endlich und über 0).
fn any_volume(bars: &[Bar]) -> bool {
    bars.iter().any(|b| b.volume > 0.0 && b.volume.is_finite())
}

/// Zeilen der Indikatoren im Chart (Volumen, SMA, EMA, VWAP, Bollinger) ab
/// `top` in der Kerzenfläche, in einem Kasten wie die Werte des
/// Fadenkreuzes. `span`: erste und letzte Kerze der Spalte der Werte;
/// `visible`: die gezeichneten Kerzen ([`Viewport::drawn_range`]), für den
/// Hinweis [`NO_VOLUME_HINT`]. Gibt Breite und untere Kante des Kastens
/// zurück, `None` ohne Zeilen.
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
    visible: std::ops::Range<usize>,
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
    // Erst Platz für Name und ×, dann so viele Werte, wie passen; das gilt
    // auch für eine Unterfläche ohne Platz, deren Zeile hier steht (Codex
    // Analyse R2). Passt nicht einmal der Name, steht er abgeschnitten da.
    let width_of = |t: &str| i64::from(metrics.box_width(t, layout.scale));
    let mark_w = width_of(" ") + width_of(REMOVE_MARK);
    let row_fits = |t: &str| pad_x + width_of(t) + mark_w <= pw;
    // Sichtbare Kerzen ohne Volumen: Volumen und Profil zeichnen nichts, der
    // VWAP hat ohne Volumen der Sitzung keinen Wert. Ohne Kerzen (etwa beim
    // Laden) kein Hinweis. Abgelaufen werden die sichtbaren Kerzen nur,
    // wenn ein solcher Indikator gewählt ist, und nur bis zur ersten mit
    // Volumen.
    let without_volume = layer.outputs.iter().any(|o| needs_volume(o.indicator))
        && !visible.is_empty()
        && bars.get(visible).is_some_and(|v| !any_volume(v));
    // Das Volumen zeigt den Wert der Kerze in `span`. Liegt sie außerhalb
    // des Bildes (Maus außerhalb, letzte Kerze) und hat Volumen, bleibt ihr
    // Wert stehen, auch wenn der sichtbare Ausschnitt keines hat (Codex
    // Feinschliff R1).
    let span_volume = span
        .and_then(|(a, b)| bars.get(a.min(b)..=a.max(b)))
        .is_some_and(any_volume);
    let fits = usize::try_from((ph - top - 2 * pad_y) / box_h.max(1)).unwrap_or(0);
    let rows = layer
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| shown(o.indicator))
        .take(fits)
        .map(|(k, o)| {
            let parts = span
                .map(|i| {
                    let decimals = study_decimals(tick_decimals, magnitude_at(o, i.1));
                    value_parts(o, bars, i, format, decimals, colors[k])
                })
                .unwrap_or_default();
            let label = o.indicator.label();
            // Ein VWAP, der seinen Wert aus der Sitzung vor dem sichtbaren
            // Bereich weiterträgt, zeigt ihn wie sonst.
            let keeps_value = match o.indicator {
                Indicator::Vwap | Indicator::Vwma(_) => !parts.is_empty(),
                Indicator::Volume => span_volume,
                _ => false,
            };
            if without_volume && needs_volume(o.indicator) && !keeps_value {
                let hint = format!("{label} · {NO_VOLUME_HINT}");
                let text = if row_fits(&hint) { hint } else { label };
                return (k, LegendRow::new(text, TextStyle::Normal));
            }
            let style = match o.indicator {
                Indicator::Volume => TextStyle::Normal,
                Indicator::Supertrend(..) if !parts.is_empty() => parts[0].1,
                _ => TextStyle::Study(colors[k]),
            };
            (
                k,
                LegendRow::fitted(&label, style, &parts, row_fits)
                    .unwrap_or_else(|| LegendRow::new(label, style)),
            )
        });
    let backs_at = scene.overlays.len();
    let mut right = 0;
    let mut count = 0;
    for (k, row) in rows {
        let row_top = top + pad_y + count * box_h;
        let w = legend_row(scene, k, &row, pad_x, row_top, metrics, layout, p);
        right = right.max(w + 2 * pad_x);
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let right = right.min(pw);
    let height = count * box_h + 2 * pad_y;
    if let Some(mut o) = overlay(0, top, right, height, Ink::PanelBack) {
        o.radius = (5.0 * layout.scale).round() as u16;
        scene.overlays.insert(backs_at, o);
    }
    Some((right, top + height))
}

/// Feste Skalen und zugehörige Referenzlinien.
fn bounded(indicator: Indicator) -> Option<(f64, f64, [f64; 2])> {
    use Indicator::*;
    match indicator {
        Rsi(_) => Some((0.0, 100.0, RSI_GUIDES)),
        Stochastic(..) | StochRsi(..) | Mfi(_) => Some((0.0, 100.0, [80.0, 20.0])),
        WilliamsR(_) => Some((-100.0, 0.0, [-20.0, -80.0])),
        Adx(_) => Some((0.0, 100.0, [50.0, 25.0])),
        _ => None,
    }
}

/// Wertebereich einer Unterfläche: Oszillatoren fest, sonst kleinster bis größter
/// sichtbarer Wert mit etwas Rand; beim MACD immer mit der Null, damit das
/// Histogramm auf seiner Grundlinie steht, und mindestens `±macd_floor`,
/// damit Rundungsreste einer flachen Reihe nicht die Fläche füllen (Codex
/// Analyse R1).
fn pane_range(
    group: Indicator,
    outputs: &[&Output],
    points: &[(usize, f64)],
    macd_floor: f64,
) -> Option<(f64, f64)> {
    if let Some((lo, hi, _)) = bounded(group) {
        return Some((lo, hi));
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
    match group {
        Indicator::Macd(..) => {
            lo = lo.min(-macd_floor);
            hi = hi.max(macd_floor);
        }
        Indicator::Roc(_) | Indicator::Momentum(_) | Indicator::Cmf(_) => {
            lo = lo.min(0.0);
            hi = hi.max(0.0);
        }
        Indicator::Cci(_) => {
            lo = lo.min(-100.0);
            hi = hi.max(100.0);
        }
        Indicator::RelativeVolume(_) => {
            lo = 0.0;
            hi = hi.max(1.0);
        }
        _ => {}
    }
    let span = hi - lo;
    let pad = if span > 0.0 {
        span * 0.1
    } else {
        (hi.abs() * 0.01).max(1e-9)
    };
    Some((lo - pad, hi + pad))
}

/// Stellen und Wert des Ticks; ohne Tick zwei Stellen und 0,01.
pub(crate) fn tick_parts(tick: Option<Tick>) -> (usize, f64) {
    tick.map_or((2, 0.01), |t| (t.decimals() as usize, t.value()))
}

/// Unterflächen: Linien, Hilfslinien, Werteachse, Zeilen mit Namen und
/// Wert, und das Fadenkreuz, wenn die Maus in einer steht. `span`: Kerzen
/// der Werte; `cursor`: Mausposition in der Zelle; `tick`: kleinster
/// Schritt des Instruments, für die Stellen von ATR und MACD
/// ([`study_decimals`]) und die Mindesthöhe des MACD
/// ([`MACD_FLOOR_TICKS`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_panes(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    layer: &StudyLayer<'_>,
    metrics: TextMetrics,
    format: &PriceFormat,
    tick: Option<Tick>,
    span: Option<(usize, usize)>,
    cursor: Option<(f64, f64)>,
) {
    if layout.panes == 0 {
        return;
    }
    let (tick_decimals, tick_value) = tick_parts(tick);
    // Mindesthöhe aus dem echten Tick, nicht aus seiner letzten Stelle:
    // Bei 1/32 sind das 0,0003125, nicht 0,0000001 (Codex Analyse R2).
    let macd_floor = MACD_FLOOR_TICKS * tick_value;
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
        let without_volume = needs_volume(*group)
            && !bars.is_empty()
            && !any_volume(&bars[view.drawn_range(bars.len())]);
        let range = if without_volume {
            None
        } else {
            pane_range(*group, &outs, &points, macd_floor)
        };
        let y_of = |v: f64| match range {
            Some((lo, hi)) if hi > lo => y0 + (hi - v) / (hi - lo) * height,
            _ => f64::NAN,
        };
        // Werte an der Achse und am Fadenkreuz mit so vielen Stellen, wie
        // in die Achse passen; sie ist so breit wie die Preisachse, Werte
        // mit Vorzeichen können breiter sein (Codex Analyse R1).
        let axis_room = w - pw - 1 - 2 * pad_x;
        // Genauigkeit aus Tick und gezeigtem Bereich (Codex Analyse R3).
        let max_decimals = match group {
            Indicator::Cmf(_) => 3,
            Indicator::Atr(_)
            | Indicator::StdDev(_)
            | Indicator::Macd(..)
            | Indicator::Momentum(_) => study_decimals(
                tick_decimals,
                range.map_or(0.0, |(lo, hi)| lo.abs().max(hi.abs())),
            ),
            _ => 2,
        };
        let decimals = range.map_or(max_decimals, |(lo, hi)| {
            fit_decimals(lo, hi, max_decimals, |t| width_of(t) <= axis_room)
        });
        let text_of = |v: f64| match group {
            Indicator::AdLine | Indicator::Obv => signed_volume_text(v),
            _ => fixed(v, decimals),
        };
        // Gestrichelte Hilfslinie über die ganze Fläche.
        let guide = |scene: &mut Scene, y: f64| {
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
        };
        // Fest begrenzte Oszillatoren beschriften ihre Hilfslinien,
        // alle anderen Bereiche die obere und die untere Achsenmarke.
        let mut axis: Vec<(i64, String)> = Vec::new();
        if let Some((_, _, guides)) = bounded(*group)
            && range.is_some()
        {
            for v in guides {
                let y = y_of(v);
                guide(scene, y);
                axis.push((y.round() as i64, format!("{}", v as i64)));
            }
        } else if let Some((lo, hi)) = range {
            let guides: &[f64] = match group {
                Indicator::Macd(..)
                | Indicator::Roc(_)
                | Indicator::Momentum(_)
                | Indicator::Cmf(_) => &[0.0],
                Indicator::Cci(_) => &[-100.0, 100.0],
                Indicator::RelativeVolume(_) => &[1.0],
                _ => &[],
            };
            for &v in guides {
                guide(scene, y_of(v));
            }
            let span = hi - lo;
            for v in [hi - span * 0.1, lo + span * 0.1] {
                axis.push((y_of(v).round() as i64, text_of(v)));
            }
        }
        let half = view.body_half() as f64;
        for &(k, o) in &members {
            if range.is_none() {
                break;
            }
            if let Indicator::Macd(..) = o.indicator
                && o.lines.len() == 3
            {
                histogram(scene, &points, &o.lines[MACD_HISTOGRAM], half, &y_of, rect);
            }
            for (index, line) in o.lines.iter().enumerate() {
                if matches!(o.indicator, Indicator::Macd(..)) && index == MACD_HISTOGRAM {
                    continue;
                }
                let (ink, _) = line_color(o.indicator, index, colors[k]);
                polyline(scene, &points, line, y_of, line_w, ink, rect);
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
        // Erst Platz für Name und ×, dann so viele Werte, wie passen (Codex
        // Analyse R1).
        let mark_w = width_of(" ") + width_of(REMOVE_MARK);
        for (n, (k, o)) in members.iter().enumerate().take(rows_fit) {
            let fits = |t: &str| pad_x + width_of(t) + mark_w <= pw;
            let (parts, style) = if without_volume {
                (
                    vec![(NO_VOLUME_HINT.into(), TextStyle::Normal)],
                    TextStyle::Normal,
                )
            } else {
                (
                    span.map(|i| value_parts(o, bars, i, format, max_decimals, colors[*k]))
                        .unwrap_or_default(),
                    TextStyle::Study(colors[*k]),
                )
            };
            let Some(row) = LegendRow::fitted(&o.indicator.label(), style, &parts, fits) else {
                continue;
            };
            let top = i64::from(rect.y0) + pad_y / 2 + n as i64 * box_h;
            let w = legend_row(scene, *k, &row, pad_x, top, metrics, layout, rect);
            right = right.max(w + 2 * pad_x);
            rows = n + 1;
        }
        if rows > 0
            && let Some(mut o) = overlay(
                0,
                i64::from(rect.y0),
                right.min(pw),
                pad_y + rows as i64 * box_h,
                Ink::PanelBack,
            )
        {
            o.radius = (5.0 * layout.scale).round() as u16;
            scene.overlays.insert(backs_at, o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BarSize;
    use crate::bar::Change;
    use crate::chart::{ChartLayout, Decor, chart_scene};
    use crate::geometry::Direction;
    use crate::indicators::{IndicatorSet, SessionRule};
    use crate::instrument::InstrumentKind;
    use crate::nav::Navigator;
    use crate::time_axis::TimeIndex;
    use crate::volume_profile::VolumeProfile;

    /// Farbige Teilstücke stehen vor dem gemeinsamen ×. Auch die
    /// Zwischenräume prüfen, damit die Legende trotz Rundung ausgerichtet bleibt.
    fn displayed_row(scene: &Scene, name: &str, metrics: TextMetrics, scale: f64) -> String {
        let start = scene
            .labels
            .iter()
            .position(|l| l.text.starts_with(name))
            .expect(name);
        let first = &scene.labels[start];
        let mut row = String::new();
        for part in &scene.labels[start..] {
            assert_eq!(part.top, first.top);
            assert_eq!(part.clip, first.clip);
            if part.text == REMOVE_MARK {
                let x = first.left
                    + metrics.box_width(&row, scale) as i32
                    + metrics.box_width(" ", scale) as i32;
                assert_eq!(part.left, x);
                return row;
            }
            if !row.is_empty() {
                row.push_str(VALUE_GAP);
            }
            assert_eq!(
                part.left,
                first.left + metrics.box_width(&row, scale) as i32
            );
            row.push_str(&part.text);
        }
        panic!("Entfernen fehlt für {name}")
    }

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
        let out = |i| Output::new(i, Vec::new());
        let outputs = [
            out(Indicator::Volume),
            out(Indicator::Sma(20)),
            out(Indicator::Rsi(14)),
        ];
        assert_eq!(colors(&outputs), [0, 0, 1]);
        // Der MACD nimmt zwei Farben (Linie und Signal), das Volumenprofil
        // eine.
        let outputs = [
            out(Indicator::Macd(12, 26, 9)),
            out(Indicator::Volume),
            out(Indicator::VolumeProfile(24)),
            out(Indicator::Sma(20)),
        ];
        assert_eq!(colors(&outputs), [0, 0, 2, 3]);
        assert_eq!(second_color(0), 1);
        assert_eq!(second_color(STUDY_COLORS - 1), 0);
    }

    #[test]
    fn volume_is_short() {
        assert_eq!(volume_text(987.0), "987");
        assert_eq!(volume_text(12_345.0), "12.3K");
        assert_eq!(volume_text(4_560_000.0), "4.56M");
        assert_eq!(volume_text(123_400_000.0), "123M");
        assert_eq!(volume_text(1_200_000_000.0), "1.20B");
        assert_eq!(volume_text(0.0), "0");
        assert_eq!(signed_volume_text(-12_345.0), "-12.3K");
        assert_eq!(signed_volume_text(-0.02), "-0.02");
        assert_eq!(signed_volume_text(-0.0001), "0");
        assert_eq!(signed_volume_text(500.0), "500");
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
        let volume = Output::new(Indicator::Volume, Vec::new());
        let f = PriceFormat::Decimal(2);
        // Teilen sich Kerzen eine Spalte, zählt das größte Volumen.
        assert_eq!(value_text(&volume, &bars, (0, 1), &f, 2).unwrap(), "1.00K");
        assert_eq!(value_text(&volume, &bars, (1, 1), &f, 2).unwrap(), "10");
        // Ein gerechneter Preis neben dem Raster der Zweiunddreißigstel
        // steht dezimal, einer darauf in Zweiunddreißigsteln.
        let bond = PriceFormat::ThirtySeconds { parts: 1 };
        let sma = |v: f64| Output::new(Indicator::Sma(3), vec![vec![v; 3]]);
        let off = value_text(&sma(112.0 + 16.5 / 32.0), &bars, (2, 2), &bond, 2).unwrap();
        assert!(!off.contains('\''), "{off}");
        let on = value_text(&sma(112.5), &bars, (2, 2), &bond, 2).unwrap();
        assert!(on.contains('\''), "{on}");
        assert_eq!(atr_decimals(2), 3);
        assert_eq!(atr_decimals(5), 4);
        // MACD: Linie, Signal und Histogramm mit den übergebenen Stellen; das
        // Volumenprofil hat keinen Wert je Kerze.
        let macd = Output::new(
            Indicator::Macd(12, 26, 9),
            vec![vec![0.5; 3], vec![0.25; 3], vec![0.25; 3]],
        );
        assert_eq!(
            value_text(&macd, &bars, (2, 2), &f, 3).unwrap(),
            "0.500  0.250  0.250"
        );
        let early = Output::new(
            Indicator::Macd(12, 26, 9),
            vec![vec![0.5; 3], vec![f64::NAN; 3], vec![f64::NAN; 3]],
        );
        assert_eq!(value_text(&early, &bars, (2, 2), &f, 3), None);
        let profile = Output::new(Indicator::VolumeProfile(24), Vec::new());
        assert_eq!(value_text(&profile, &bars, (2, 2), &f, 3), None);
    }

    // ---- Volumenprofil und MACD im Bild -----------------------------------

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 16.0,
    };

    fn ny() -> jiff::tz::TimeZone {
        crate::tz::exchange_zone("US/Eastern").unwrap()
    }

    /// Erfundene Minutenkerzen auf einer Welle um 100 mit Tick 0,01, damit
    /// der MACD über und unter null liegt.
    fn wave(n: usize) -> Vec<Bar> {
        wave_around(n, 100.0, 5.0)
    }

    /// Wie [`wave`] um `mid` mit Ausschlag `amp`; `amp = 0` ist flach.
    fn wave_around(n: usize, mid: f64, amp: f64) -> Vec<Bar> {
        let cents = |p: f64| (p * 100.0).round() / 100.0;
        (0..n)
            .map(|i| {
                let t = i as f64;
                let center = mid + amp * (t / 15.0).sin();
                let open = cents(center - 0.06 * amp * (t / 4.0).cos());
                let close = cents(center + 0.06 * amp * (t / 4.0).cos());
                let bar = Bar {
                    time: 1_800_000_000 + 60 * i as i64,
                    open,
                    high: cents(open.max(close) + 0.04 * amp),
                    low: cents(open.min(close) - 0.04 * amp),
                    close,
                    volume: 1000.0 + (i % 13) as f64 * 50.0,
                };
                bar.validate().unwrap();
                bar
            })
            .collect()
    }

    fn computed(list: &[Indicator], bars: &[Bar]) -> IndicatorSet {
        let rule = SessionRule::new(InstrumentKind::Stock, ny(), BarSize::M1);
        let mut set = IndicatorSet::new(list, rule);
        set.update(bars, Change::Full);
        set
    }

    /// Fläche 800 × 500 mit dem Ausschnitt der neuesten Kerzen.
    fn plot_view(bars: &[Bar]) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        Navigator::new(0.01).layout(bars, plot, 1.0)
    }

    /// Das Profil der Kerzen, die `view` zeichnet.
    fn visible_profile(bars: &[Bar], view: &Viewport, rows: u32) -> VolumeProfile {
        volume_profile(&bars[view.drawn_range(bars.len())], rows).unwrap()
    }

    #[test]
    fn the_profile_ends_before_a_reserved_strip_on_the_right() {
        let bars = wave(400);
        let set = computed(&[Indicator::VolumeProfile(24)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let view = plot_view(&bars);
        let mut scene = Scene::default();
        draw_indicators_beside(&mut scene, &bars, &view, &layer, 72.0);
        let right = 800.0_f32 - 72.0;
        assert!(!scene.fills.is_empty());
        for f in &scene.fills {
            assert!(f.points.iter().all(|&(x, _)| x <= right), "{:?}", f.points);
            assert_eq!(f.points[1].0, right);
        }
        // Die Linie des Kontrollpunkts endet ebenfalls davor.
        assert!(
            scene
                .strokes
                .iter()
                .chain(&scene.ui_strokes)
                .all(|l| l.x0.max(l.x1) <= right + 0.01)
        );
    }

    #[test]
    fn the_profile_stands_in_the_right_strip_under_the_candles() {
        let bars = wave(400);
        let set = computed(&[Indicator::VolumeProfile(24)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let view = plot_view(&bars);
        let mut scene = Scene::default();
        draw_plot(&mut scene, &bars, &view, &layer);
        let profile = visible_profile(&bars, &view, 24);
        let right = 800.0_f32;
        let strip = right - 800.0 * PROFILE_SHARE as f32;
        // Je Zeile mit Volumen ein Balken in der Farbe des Indikators, nur
        // im rechten Viertel; der des Kontrollpunkts ist ganz breit.
        let rows = profile.volumes.iter().filter(|&&v| v > 0.0).count();
        assert_eq!(scene.fills.len(), rows);
        assert!(rows > 10, "{rows}");
        for f in &scene.fills {
            assert_eq!(f.ink, Ink::Study(0));
            assert_eq!(f.clip, view.plot);
            assert!(
                f.points
                    .iter()
                    .all(|&(x, _)| x >= strip - 0.01 && x <= right)
            );
            assert_eq!(f.points[1].0, right);
        }
        let widest = scene
            .fills
            .iter()
            .map(|f| f.points[1].0 - f.points[0].0)
            .fold(0.0, f32::max);
        assert!((widest - 200.0).abs() < 0.01, "{widest}");
        // Wertbereich kräftiger als der Rest, beides kommt vor.
        let (lo, hi) = profile.value_area;
        let strong = scene
            .fills
            .iter()
            .filter(|f| f.alpha == VALUE_AREA_ALPHA)
            .count();
        let in_area = (lo..=hi).filter(|&r| profile.volumes[r] > 0.0).count();
        assert_eq!(strong, in_area);
        assert!(strong > 0 && strong < rows);
        assert!(
            scene
                .fills
                .iter()
                .all(|f| f.alpha == VALUE_AREA_ALPHA || f.alpha == PROFILE_ALPHA)
        );
        // Die Zeilen liegen zwischen Tief und Hoch des Bereichs.
        let (top, bottom) = (
            view.price_to_y(profile.high) as f32,
            view.price_to_y(profile.low) as f32,
        );
        assert!(scene.fills.iter().all(|f| {
            f.points
                .iter()
                .all(|&(_, y)| y >= top - 0.01 && y <= bottom + 0.01)
        }));
        // Kontrollpunkt: eine waagrechte Linie über die ganze Breite.
        assert_eq!(scene.strokes.len(), 1);
        let line = scene.strokes[0];
        let y = view.price_to_y(profile.control_price()) as f32;
        assert_eq!((line.x0, line.x1), (0.0, right));
        assert_eq!((line.y0, line.y1), (y, y));
        assert_eq!((line.ink, line.alpha), (Ink::Study(0), CONTROL_ALPHA));
    }

    #[test]
    fn the_profile_follows_the_visible_bars_and_needs_volume() {
        // Ohne Volumen (Index) kein Profil, auch keine Linie.
        let index: Vec<Bar> = wave(400)
            .into_iter()
            .map(|b| Bar { volume: 0.0, ..b })
            .collect();
        let set = computed(&[Indicator::VolumeProfile(24)], &index);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let mut scene = Scene::default();
        draw_plot(&mut scene, &index, &plot_view(&index), &layer);
        assert!(scene.fills.is_empty() && scene.strokes.is_empty());

        // Älteren Kerzen ein riesiges Volumen geben, das nicht zu sehen ist:
        // das Profil bleibt gleich.
        let bars = wave(400);
        let view = plot_view(&bars);
        let first = view.drawn_range(bars.len()).start;
        assert!(first > 10, "{first}");
        let mut heavy = bars.clone();
        for b in &mut heavy[..first] {
            b.volume = 1e9;
        }
        let draw = |bars: &[Bar]| {
            let set = computed(&[Indicator::VolumeProfile(12)], bars);
            let layer = StudyLayer {
                outputs: set.outputs(),
            };
            let mut scene = Scene::default();
            draw_plot(&mut scene, bars, &view, &layer);
            scene
        };
        assert_eq!(draw(&bars), draw(&heavy));
    }

    #[test]
    fn the_macd_pane_has_lines_a_zero_line_and_a_histogram() {
        let bars = wave(400);
        let list = [Indicator::Volume, Indicator::Macd(12, 26, 9)];
        let set = computed(&list, &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 7).with_panes(1, 300);
        assert_eq!(layout.panes, 1);
        let rect = layout.pane_rect(0).unwrap();
        let view = Navigator::new(0.01).layout(&bars, layout.plot, 1.0);
        let mut scene = Scene::default();
        let last = bars.len() - 1;
        draw_panes(
            &mut scene,
            &bars,
            &view,
            &layout,
            &layer,
            METRICS,
            &PriceFormat::Decimal(2),
            None,
            Some((last, last)),
            None,
        );
        // Nulllinie: gestrichelt über die ganze Fläche, innerhalb der
        // Fläche (der Bereich enthält die Null).
        let zero: Vec<&Stroke> = scene
            .strokes
            .iter()
            .filter(|s| s.ink == Ink::Crosshair && s.dash > 0.0)
            .collect();
        assert_eq!(zero.len(), 1);
        let zero_y = zero[0].y0;
        assert_eq!(zero[0].y1, zero_y);
        assert!(zero_y > rect.y0 as f32 && zero_y < (rect.y0 + rect.height as i32) as f32);
        // MACD-Linie in der ersten Farbe, Signal in der zweiten, beide in
        // der Fläche.
        for c in [0, 1] {
            let lines: Vec<&Stroke> = scene
                .strokes
                .iter()
                .filter(|s| s.ink == Ink::Study(c))
                .collect();
            assert!(lines.len() > 50, "Farbe {c}: {}", lines.len());
            assert!(lines.iter().all(|s| s.clip == rect));
        }
        // Histogramm: Balken über der Nulllinie steigend gefärbt, darunter
        // fallend; kräftige und blasse kommen vor.
        let bars_of = |d: Direction| -> Vec<&Fill> {
            scene
                .fills
                .iter()
                .filter(|f| f.ink == Ink::Volume(d))
                .collect()
        };
        let (up, down) = (bars_of(Direction::Up), bars_of(Direction::Down));
        assert!(!up.is_empty() && !down.is_empty());
        assert_eq!(up.len() + down.len(), scene.fills.len());
        assert!(
            up.iter()
                .all(|f| f.points.iter().all(|&(_, y)| y <= zero_y + 0.01))
        );
        assert!(
            down.iter()
                .all(|f| f.points.iter().all(|&(_, y)| y >= zero_y - 0.01))
        );
        assert!(scene.fills.iter().all(|f| f.clip == rect));
        for alpha in [HISTOGRAM_ALPHA, HISTOGRAM_FADING_ALPHA] {
            assert!(scene.fills.iter().any(|f| f.alpha == alpha), "{alpha}");
        }
        // Legende in der Fläche mit den drei Werten und dem × des MACD
        // (Nummer 1 in der Auswahl).
        let macd = &set.outputs()[1].lines;
        let row = format!(
            "MACD 12 26 9  {:.3}  {:.3}  {:.3}",
            macd[MACD_LINE][last], macd[MACD_SIGNAL][last], macd[MACD_HISTOGRAM][last]
        );
        assert_eq!(displayed_row(&scene, "MACD", METRICS, 1.), row);
        assert!(
            scene
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::RemoveIndicator(1))
        );
    }

    #[test]
    fn histogram_colors_follow_sign_and_direction() {
        // Werte 1, 2, 1, −1, −2, −1, 0 an den Stellen 0 bis 6, Nulllinie
        // bei y = 50, 10 Pixel je Einheit.
        let values = [1.0, 2.0, 1.0, -1.0, -2.0, -1.0, 0.0];
        let points: Vec<(usize, f64)> = (0..values.len())
            .map(|i| (i, 10.0 * i as f64 + 5.5))
            .collect();
        let clip = PlotRect {
            x0: 0,
            y0: 0,
            width: 100,
            height: 100,
        };
        let mut scene = Scene::default();
        histogram(
            &mut scene,
            &points,
            &values,
            2.0,
            &|v| 50.0 - 10.0 * v,
            clip,
        );
        // Null zeichnet nichts.
        assert_eq!(scene.fills.len(), 6);
        let look: Vec<(Ink, u8)> = scene.fills.iter().map(|f| (f.ink, f.alpha)).collect();
        let (up, down) = (Ink::Volume(Direction::Up), Ink::Volume(Direction::Down));
        assert_eq!(
            look,
            [
                // Erster Wert ohne Vorgänger: kräftig.
                (up, HISTOGRAM_ALPHA),
                // Über null steigend: kräftig; fallend: blass.
                (up, HISTOGRAM_ALPHA),
                (up, HISTOGRAM_FADING_ALPHA),
                // Unter null fallend: kräftig; steigend: blass.
                (down, HISTOGRAM_ALPHA),
                (down, HISTOGRAM_ALPHA),
                (down, HISTOGRAM_FADING_ALPHA),
            ]
        );
        // Balken von der Nulllinie bis zum Wert, Körper ± 2 Pixel um die
        // Spalte: Wert 2 an Stelle 1 von y 30 bis 50, x 13 bis 18.
        assert_eq!(
            scene.fills[1].points,
            [(13.0, 30.0), (18.0, 30.0), (18.0, 50.0), (13.0, 50.0)]
        );
        assert_eq!(
            scene.fills[4].points,
            [(43.0, 50.0), (48.0, 50.0), (48.0, 70.0), (43.0, 70.0)]
        );
    }

    #[test]
    fn a_chart_shows_profile_and_macd_with_legend_rows() {
        let bars = wave(300);
        let list = [
            Indicator::Volume,
            Indicator::VolumeProfile(24),
            Indicator::Macd(12, 26, 9),
        ];
        let set = computed(&list, &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let index = TimeIndex::new(&bars, ny(), 60);
        let layout = ChartLayout::new(1000, 700, 1.0, METRICS, 7).with_panes(1, 300);
        let view = Navigator::new(0.01).layout(&bars, layout.plot, 1.0);
        let mut decor = Decor::minimal(&index, Tick::of(0.01), METRICS);
        decor.studies = Some(&layer);
        let scene = chart_scene(&bars, &view, &layout, decor, None);
        // Profil in der ersten Farbe im rechten Viertel der Kerzenfläche,
        // MACD in den beiden folgenden in seiner Fläche.
        let right = (layout.plot.x0 + layout.plot.width as i32) as f32;
        let profile: Vec<&Fill> = scene
            .fills
            .iter()
            .filter(|f| f.ink == Ink::Study(0))
            .collect();
        assert!(!profile.is_empty());
        let strip = right - layout.plot.width as f32 * PROFILE_SHARE as f32 - 0.01;
        assert!(
            profile
                .iter()
                .all(|f| f.points.iter().all(|&(x, _)| x >= strip && x <= right))
        );
        let rect = layout.pane_rect(0).unwrap();
        for c in [1, 2] {
            assert!(
                scene
                    .strokes
                    .iter()
                    .any(|s| s.ink == Ink::Study(c) && s.clip == rect)
            );
        }
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.contains(&"VP 24"), "{texts:?}");
        assert!(
            texts.iter().any(|t| t.starts_with("MACD 12 26 9  ")),
            "{texts:?}"
        );
        // Je Indikator ein ×.
        let mut tags: Vec<usize> = scene
            .targets
            .iter()
            .filter_map(|t| match t.tag {
                TargetTag::RemoveIndicator(k) => Some(k),
                TargetTag::JumpToLatest => None,
            })
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, [0, 1, 2]);
    }

    // ---- Pivots ------------------------------------------------------------

    /// Pivots der Kerzen bis `range` als `(Index, Wert, über)`.
    fn pivots_in(o: &Output, range: std::ops::Range<usize>) -> Vec<(usize, f64, bool)> {
        let mut out = Vec::new();
        for i in range {
            for (k, above) in [(PIVOT_HIGH, true), (PIVOT_LOW, false)] {
                let v = o.lines[k][i];
                if v.is_finite() {
                    out.push((i, v, above));
                }
            }
        }
        out
    }

    fn cent() -> Option<Tick> {
        Tick::of(0.01)
    }

    /// Kasten der Kerze `j` wie gezeichnet: Spalten des Körpers, Zeilen
    /// von Hoch bis Tief.
    fn candle_box(view: &Viewport, bars: &[Bar], j: usize) -> PixelBox {
        let half = view.body_half() as i64;
        let hi = view.price_to_y(bars[j].high).floor() as i64;
        let lo = view.price_to_y(bars[j].low).floor() as i64;
        (
            view.local_column(j) as i64 - half,
            hi,
            2 * half + 1,
            lo - hi + 1,
        )
    }

    #[test]
    fn pivot_prices_stand_over_highs_and_under_lows_where_they_cover_no_bar() {
        let bars = wave(400);
        let set = computed(&[Indicator::Sma(20), Indicator::Pivots(5, 5)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let p = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let gap = PIVOT_GAP_LOGICAL as i64;
        let dot = PIVOT_DOT_LOGICAL as i64;
        // Nah, mittel und weit herausgezoomt.
        let mut nav = Navigator::new(0.01);
        let mut seen_texts = Vec::new();
        for pinches in [0, 3, 10] {
            nav.layout(&bars, p, 1.0);
            for _ in 0..pinches {
                nav.input(&bars, crate::nav::Input::Pinch(-0.5));
            }
            let view = nav.layout(&bars, p, 1.0);
            let marks = pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &[]);
            let range = view.drawn_range(bars.len());
            let pivots = pivots_in(&set.outputs()[1], range.clone());
            // Jeder sichtbare Pivot hat einen Preis oder einen Punkt; weit
            // herausgezoomt fallen Punkte weg, die einander berühren.
            let marked = marks.texts.len() + marks.dots.len();
            assert!(marked <= pivots.len() && marked > 0);
            if pinches == 0 {
                assert_eq!(marked, pivots.len());
            }
            let spacing = view.spacing as f64 / SUBPIXEL as f64;
            let at = |i: usize, v: f64, above: bool, h: i64| {
                let row = view.price_to_y(v).floor() as i64;
                let top = if above { row - gap - h } else { row + 1 + gap };
                (view.local_column(i) as i64, top.clamp(0, 500 - h))
            };
            for (n, (rect, l)) in marks.texts.iter().enumerate() {
                // Zweite Farbe (die erste hat die SMA), ganz in der Fläche,
                // nicht breiter als fünf Kerzen je Seite, über keiner Kerze.
                assert_eq!(l.style, TextStyle::Study(1));
                assert_eq!(l.clip, p);
                assert_eq!((i64::from(l.left), i64::from(l.top)), (rect.0, rect.1));
                assert!(rect.0 >= 0 && rect.0 + rect.2 <= 800);
                assert!(rect.1 >= 0 && rect.1 + rect.3 <= 500);
                assert!(rect.2 as f64 / 2.0 <= 5.0 * spacing);
                for j in range.clone() {
                    assert!(!boxes_meet(*rect, candle_box(&view, &bars, j)), "{l:?} {j}");
                }
                let found = pivots.iter().any(|&(i, v, above)| {
                    let (center, top) = at(i, v, above, rect.3);
                    l.text == price_format_exact(v, cent()).text(v)
                        && rect.0 == center - rect.2 / 2
                        && rect.1 == top
                });
                assert!(found, "{l:?}");
                for (other, _) in &marks.texts[n + 1..] {
                    assert!(!boxes_meet(*rect, *other), "{rect:?} {other:?}");
                }
            }
            for (rect, d) in &marks.dots {
                assert_eq!(d.ink, Ink::Study(1));
                assert!(rect.0 >= 0 && rect.0 + rect.2 <= 800 && rect.2 > 0);
                let found = pivots.iter().any(|&(i, v, above)| {
                    let (center, top) = at(i, v, above, dot);
                    (center - dot / 2).max(0) == rect.0 && rect.1 == top
                });
                assert!(found, "{rect:?}");
            }
            seen_texts.push(marks.texts.len());
        }
        // Nah Preise, weit nur noch Punkte.
        assert!(seen_texts[0] > 0, "{seen_texts:?}");
        assert_eq!(seen_texts[2], 0, "{seen_texts:?}");
        // Ohne Pivots in der Auswahl nichts.
        let set = computed(&[Indicator::Sma(20)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let view = plot_view(&bars);
        assert_eq!(
            pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &[]),
            StudyMarks::default()
        );
    }

    #[test]
    fn a_pivot_price_is_exact_and_without_room_becomes_a_dot() {
        let mut bars = wave(400);
        let view = plot_view(&bars);
        let range = view.drawn_range(bars.len());
        // Ein Hoch neben dem Tick, weit über allen anderen: Pivot mit dem
        // gemeldeten Preis, wie im Fadenkreuz.
        let i = range.start + range.len() / 2;
        bars[i].high = 120.125;
        let set = computed(&[Indicator::Pivots(10, 10)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let view = plot_view(&bars);
        let marks = pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &[]);
        let (rect, _) = marks
            .texts
            .iter()
            .find(|(_, l)| l.text == "120.125")
            .expect("Preis des Hochs");
        // Belegt ein Kasten des Charts den linken Rand des Preises, steht
        // dort ein Punkt.
        let taken = [(rect.0, rect.1, 2, rect.3)];
        let marks = pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &taken);
        assert!(marks.texts.iter().all(|(_, l)| l.text != "120.125"));
        let center = view.local_column(i) as i64;
        assert!(
            marks
                .dots
                .iter()
                .any(|(r, _)| r.0 <= center && center < r.0 + r.2 && !boxes_meet(*r, taken[0]))
        );
        // Gezeichnet als Heikin-Ashi mit einer Kerze, die über den Preis
        // reicht: ein Punkt statt des Preises.
        let mut drawn = bars.clone();
        drawn[i + 1].high = 121.0;
        let marks = pivot_marks(&bars, &drawn, &view, &layer, METRICS, cent(), &[]);
        assert!(marks.texts.iter().all(|(_, l)| l.text != "120.125"));
        assert!(
            marks
                .dots
                .iter()
                .any(|(r, _)| r.0 <= center && center < r.0 + r.2)
        );
    }

    #[test]
    fn pivot_marks_at_the_edge_stay_in_the_plot() {
        // Das höchste Hoch ist ein Pivot nah am oberen Rand: Preis oder
        // Punkt rücken in die Fläche, über keiner Kerze.
        let bars = wave(120);
        let set = computed(&[Indicator::Pivots(3, 3)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let p = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 300,
        };
        let view = Navigator::new(0.01).layout(&bars, p, 1.0);
        let range = view.drawn_range(bars.len());
        let pivots = pivots_in(&set.outputs()[0], range.clone());
        let (top_i, top) = pivots
            .iter()
            .filter(|&&(_, _, above)| above)
            .map(|&(i, v, _)| (i, v))
            .fold((0, f64::MIN), |a, b| if b.1 > a.1 { b } else { a });
        assert!(
            (view.price_to_y(top).floor() as i64) < PIVOT_GAP_LOGICAL as i64 + 16,
            "Testannahme: Hoch nah am Rand"
        );
        let marks = pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &[]);
        let center = view.local_column(top_i) as i64;
        let at_top = marks
            .texts
            .iter()
            .map(|(r, _)| *r)
            .chain(marks.dots.iter().map(|(r, _)| *r))
            .any(|r| r.0 <= center && center < r.0 + r.2 && r.1 >= 0);
        assert!(at_top);
        for (r, _) in &marks.texts {
            assert!(r.1 >= 0 && r.1 + r.3 <= 300);
            for j in range.clone() {
                assert!(!boxes_meet(*r, candle_box(&view, &bars, j)));
            }
        }
        assert!(marks.dots.iter().all(|(r, _)| r.1 >= 0 && r.1 + r.3 <= 300));
    }

    #[test]
    fn pivot_prices_yield_to_the_legend_in_the_chart() {
        let layout = ChartLayout::new(1000, 700, 1.0, METRICS, 7);
        // Ein Pivot ganz oben links, wo die Legende steht.
        let mut bars = wave(400);
        let first = Navigator::new(0.01)
            .layout(&bars, layout.plot, 1.0)
            .drawn_range(bars.len())
            .start;
        let spike = &mut bars[first + 3];
        spike.high += 20.0;
        let list = [
            Indicator::Volume,
            Indicator::Sma(20),
            Indicator::Pivots(2, 2),
        ];
        let set = computed(&list, &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let index = TimeIndex::new(&bars, ny(), 60);
        let view = Navigator::new(0.01).layout(&bars, layout.plot, 1.0);
        let mut decor = Decor::minimal(&index, Tick::of(0.01), METRICS);
        decor.studies = Some(&layer);
        let cursor = Some((300.0, 200.0));
        let scene = chart_scene(&bars, &view, &layout, decor, cursor);
        let price_texts: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.style == TextStyle::Study(1) && !l.text.starts_with("Pivots"))
            .collect();
        let dots: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Study(1))
            .collect();
        let free = pivot_marks(&bars, &bars, &view, &layer, METRICS, cent(), &[]);
        assert!(price_texts.len() + dots.len() > 0);
        // Weniger als ohne Legende und Fadenkreuz, und keiner auf einem
        // Kasten in der Fläche.
        assert!(price_texts.len() + dots.len() < free.texts.len() + free.dots.len());
        let boxes: Vec<PixelBox> = scene
            .overlays
            .iter()
            .filter(|o| matches!(o.ink, Ink::LabelBack | Ink::PanelBack))
            .map(|o| {
                (
                    i64::from(o.x),
                    i64::from(o.y),
                    i64::from(o.w),
                    i64::from(o.h),
                )
            })
            .collect();
        assert!(!boxes.is_empty());
        let h = i64::from(METRICS.box_height(1.0));
        let rects = price_texts
            .iter()
            .map(|l| {
                let w = i64::from(METRICS.box_width(&l.text, 1.0));
                (i64::from(l.left), i64::from(l.top), w, h)
            })
            .chain(dots.iter().map(|o| {
                (
                    i64::from(o.x),
                    i64::from(o.y),
                    i64::from(o.w),
                    i64::from(o.h),
                )
            }));
        for r in rects {
            assert!(boxes.iter().all(|b| !boxes_meet(r, *b)), "{r:?}");
        }
    }

    #[test]
    fn a_series_without_volume_says_so_in_the_legend() {
        let list = [
            Indicator::Volume,
            Indicator::VolumeProfile(24),
            Indicator::Vwap,
            Indicator::Sma(20),
        ];
        let layout = ChartLayout::new(1000, 700, 1.0, METRICS, 7);
        let chart = |bars: &[Bar]| {
            let set = computed(&list, bars);
            let layer = StudyLayer {
                outputs: set.outputs(),
            };
            let index = TimeIndex::new(bars, ny(), 60);
            let view = Navigator::new(0.01).layout(bars, layout.plot, 1.0);
            let mut decor = Decor::minimal(&index, Tick::of(0.01), METRICS);
            decor.studies = Some(&layer);
            chart_scene(bars, &view, &layout, decor, None)
        };
        let style_of = |scene: &Scene, text: &str| {
            scene
                .labels
                .iter()
                .find(|l| l.text == text)
                .map(|l| l.style)
        };
        let hinted = |scene: &Scene| -> Vec<String> {
            let mut texts: Vec<String> = scene
                .labels
                .iter()
                .filter(|l| l.text.contains(NO_VOLUME_HINT))
                .map(|l| l.text.clone())
                .collect();
            texts.sort();
            texts
        };

        // Index: Volumen, Profil und VWAP gedämpft mit Hinweis, der SMA wie
        // sonst; jedes × bleibt.
        let index: Vec<Bar> = wave(300)
            .into_iter()
            .map(|b| Bar { volume: 0.0, ..b })
            .collect();
        let scene = chart(&index);
        assert_eq!(
            hinted(&scene),
            [
                "VP 24 · ohne Volumen",
                "VWAP · ohne Volumen",
                "Vol · ohne Volumen"
            ]
        );
        for text in hinted(&scene) {
            assert_eq!(style_of(&scene, &text), Some(TextStyle::Normal), "{text}");
        }
        let sma = scene
            .labels
            .iter()
            .find(|l| l.text.starts_with("SMA 20  "))
            .expect("SMA mit Wert");
        assert!(matches!(sma.style, TextStyle::Study(_)));
        let removable = scene
            .targets
            .iter()
            .filter(|t| matches!(t.tag, TargetTag::RemoveIndicator(_)))
            .count();
        assert_eq!(removable, 4);

        // Mit Volumen: kein Hinweis, das Profil in seiner Farbe.
        let bars = wave(300);
        let scene = chart(&bars);
        assert!(hinted(&scene).is_empty());
        assert!(matches!(
            style_of(&scene, "VP 24"),
            Some(TextStyle::Study(_))
        ));

        // Volumen nur vor dem sichtbaren Bereich: Volumen und Profil zeigen
        // nichts und sagen es; der VWAP trägt seinen Wert aus der Sitzung
        // weiter und bleibt ohne Hinweis.
        let first = Navigator::new(0.01)
            .layout(&bars, layout.plot, 1.0)
            .drawn_range(bars.len())
            .start;
        assert!(first > 0, "{first}");
        let mut early = bars.clone();
        for b in &mut early[first..] {
            b.volume = 0.0;
        }
        let scene = chart(&early);
        assert_eq!(
            hinted(&scene),
            ["VP 24 · ohne Volumen", "Vol · ohne Volumen"]
        );
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text.starts_with("VWAP  ") && matches!(l.style, TextStyle::Study(_)))
        );

        // Ohne Kerzen (etwa beim Laden) kein Hinweis.
        let set = computed(&list, &[]);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let format = PriceFormat::Decimal(2);
        let mut scene = Scene::default();
        legend(
            &mut scene,
            &[],
            &layer,
            None,
            &layout,
            METRICS,
            &format,
            2,
            0,
            0..0,
        );
        assert!(hinted(&scene).is_empty());
        assert!(style_of(&scene, "VP 24").is_some());

        // In leere Historie geschoben, Maus außerhalb: Die Legende zeigt die
        // letzte Kerze, die außerhalb des Bildes liegt und Volumen hat. Ihr
        // Wert bleibt stehen; nur das Profil des Ausschnitts sagt, dass es
        // dort keines gibt (Codex Feinschliff R1).
        let mut late = bars.clone();
        for b in &mut late[..200] {
            b.volume = 0.0;
        }
        let set = computed(&list, &late);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let last = late.len() - 1;
        assert!(late[last].volume > 0.0);
        let mut scene = Scene::default();
        legend(
            &mut scene,
            &late,
            &layer,
            Some((last, last)),
            &layout,
            METRICS,
            &format,
            2,
            0,
            50..150,
        );
        assert_eq!(hinted(&scene), ["VP 24 · ohne Volumen"]);
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text.starts_with("Vol  ") && l.style == TextStyle::Normal),
            "{:?}",
            scene.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
        );

        // Zu schmal für den Hinweis: nur der Name, gedämpft.
        let set = computed(&list, &index);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let narrow = ChartLayout::new(150, 700, 1.0, METRICS, 7);
        let last = index.len() - 1;
        let mut scene = Scene::default();
        legend(
            &mut scene,
            &index,
            &layer,
            Some((last, last)),
            &narrow,
            METRICS,
            &format,
            2,
            0,
            0..index.len(),
        );
        assert!(hinted(&scene).is_empty());
        assert_eq!(style_of(&scene, "VP 24"), Some(TextStyle::Normal));
    }

    // ---- Codex Analyse R1 -----------------------------------------------

    /// Unterflächen der Indikatoren für `bars` in `layout`, Werte an der letzten
    /// Kerze, Maus an `cursor`.
    fn pane_scene(
        bars: &[Bar],
        set: &IndicatorSet,
        layout: &ChartLayout,
        cursor: Option<(f64, f64)>,
    ) -> Scene {
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let view = Navigator::new(0.01).layout(bars, layout.plot, 1.0);
        let mut scene = Scene::default();
        let last = bars.len() - 1;
        draw_panes(
            &mut scene,
            bars,
            &view,
            layout,
            &layer,
            METRICS,
            &PriceFormat::Decimal(2),
            None,
            Some((last, last)),
            cursor,
        );
        scene
    }

    #[test]
    fn ichimoku_projects_beyond_the_last_close_and_offsets_the_legend() {
        let bars = wave(400);
        let mut view = plot_view(&bars);
        view.anchor = 399;
        view.anchor_center = SUBPIXEL * 500;
        view.spacing = SUBPIXEL * 8;
        let set = computed(&[Indicator::Ichimoku(9, 26, 52, 26)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let mut scene = Scene::default();
        draw_plot(&mut scene, &bars, &view, &layer);
        let last = |ink| {
            scene
                .strokes
                .iter()
                .filter(|s| s.ink == ink)
                .map(|s| s.x1)
                .reduce(f32::max)
        };
        assert_eq!(last(Ink::Study(0)), Some(500.5));
        assert_eq!(last(Ink::Study(2)), Some(500.5 - 26. * 8.));
        assert_eq!(
            last(Ink::Drawing(DrawingColor::Teal)),
            Some(500.5 + 26. * 8.)
        );
        assert!(scene.fills.iter().any(|f| f.points[1].0 > 500.5));
        let out = &set.outputs()[0];
        let fmt = PriceFormat::Decimal(2);
        let parts = value_parts(out, &bars, (370, 370), &fmt, 2, 0);
        assert_eq!(
            parts[2].0,
            format!("A {}", fmt.exact_text(out.lines[2][344]))
        );
        assert_eq!(
            parts[4].0,
            format!("Ch {}", fmt.exact_text(bars[396].close))
        );
        assert_eq!(value_parts(out, &bars, (399, 399), &fmt, 2, 0).len(), 4);
        assert_eq!(
            parts.iter().map(|p| p.1).collect::<Vec<_>>(),
            [
                TextStyle::Study(0),
                TextStyle::Study(1),
                TextStyle::Up,
                TextStyle::Down,
                TextStyle::Study(2),
            ]
        );
        // Am Anfang fehlen beide Wolkenwerte. Die zurückversetzte Linie
        // behält trotzdem ihre dritte Farbe, auch am Ende der Palette.
        let early = value_parts(out, &bars, (34, 34), &fmt, 2, STUDY_COLORS - 1);
        assert_eq!(early.len(), 3);
        assert!(early[2].0.starts_with("Ch "));
        assert_eq!(early[2].1, TextStyle::Study(1));
    }

    #[test]
    fn parabolic_sar_draws_separate_points_inside_the_plot() {
        let bars = wave(400);
        let view = plot_view(&bars);
        let set = computed(&[Indicator::ParabolicSar(2, 20)], &bars);
        let mut scene = Scene::default();
        draw_plot(
            &mut scene,
            &bars,
            &view,
            &StudyLayer {
                outputs: set.outputs(),
            },
        );
        assert!(scene.strokes.is_empty());
        assert!(scene.overlays.len() > 50);
        for dot in scene.overlays {
            assert!(dot.w == dot.h && dot.radius > 0);
            assert!(dot.x >= 0 && dot.x as u32 + dot.w <= view.plot.width);
            assert!(dot.y >= 0 && dot.y as u32 + dot.h <= view.plot.height);
        }
    }

    #[test]
    fn channel_fills_and_supertrend_directions_use_the_price_plot() {
        let bars = wave(400);
        let view = plot_view(&bars);
        for channel in [Indicator::Keltner(20, 10, 20), Indicator::Donchian(20)] {
            let set = computed(&[channel, Indicator::Supertrend(10, 30)], &bars);
            let mut scene = Scene::default();
            draw_plot(
                &mut scene,
                &bars,
                &view,
                &StudyLayer {
                    outputs: set.outputs(),
                },
            );
            assert!(!scene.fills.is_empty());
            assert!(
                scene.fills.iter().all(|f| f.ink == Ink::Study(0)
                    && f.clip == view.plot
                    && f.alpha == BAND_ALPHA)
            );
            for ink in [
                Ink::Study(0),
                Ink::Drawing(DrawingColor::Teal),
                Ink::Drawing(DrawingColor::Red),
            ] {
                assert!(
                    scene
                        .strokes
                        .iter()
                        .any(|s| s.ink == ink && s.clip == view.plot),
                    "{channel} {ink:?}"
                );
            }
        }
    }

    #[test]
    fn oscillator_lines_guides_and_removal_marks_are_in_the_correct_pane() {
        use Indicator::*;
        let bars = wave(400);
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 7).with_panes(1, 300);
        let rect = layout.pane_rect(0).unwrap();
        for (i, guides, tag) in [
            (Stochastic(14, 3, 3), 2, "%K "),
            (StochRsi(14, 14, 3, 3), 2, "%D "),
            (WilliamsR(14), 2, "W%R"),
            (Adx(14), 2, "+DI "),
            (Cci(20), 2, "CCI"),
            (Mfi(14), 2, "MFI"),
            (Cmf(20), 1, "CMF"),
            (StdDev(20), 0, "StdDev"),
            (Momentum(10), 1, "Mom"),
            (Roc(12), 1, "%"),
            (RelativeVolume(20), 1, "RVOL"),
            (AdLine, 0, "A/D"),
            (Obv, 0, "OBV"),
        ] {
            let scene = pane_scene(&bars, &computed(&[i], &bars), &layout, None);
            let has = |ink| scene.strokes.iter().any(|s| s.ink == ink && s.clip == rect);
            assert!(has(Ink::Study(0)), "{i}");
            if matches!(i, Stochastic(..) | StochRsi(..)) {
                assert!(has(Ink::Study(1)));
            } else if matches!(i, Adx(_)) {
                assert!(has(Ink::Drawing(DrawingColor::Teal)));
                assert!(has(Ink::Drawing(DrawingColor::Red)));
            }
            assert_eq!(
                scene
                    .strokes
                    .iter()
                    .filter(|s| s.dash > 0. && s.clip == rect)
                    .count(),
                guides,
                "{i}"
            );
            let text = displayed_row(&scene, &i.label(), METRICS, 1.);
            assert!(text.contains(tag), "{i}: {text}");
            let styled = |name: &str, style| {
                scene
                    .labels
                    .iter()
                    .any(|l| l.text.contains(name) && l.style == style)
            };
            match i {
                Stochastic(..) | StochRsi(..) => {
                    assert!(styled("%K ", TextStyle::Study(0)));
                    assert!(styled("%D ", TextStyle::Study(1)));
                }
                Adx(_) => {
                    assert!(styled("+DI ", TextStyle::Up));
                    assert!(styled("-DI ", TextStyle::Down));
                }
                _ => {}
            }
            assert_eq!(scene.targets.len(), 1);
            assert_eq!(scene.targets[0].tag, TargetTag::RemoveIndicator(0));
        }
    }

    #[test]
    fn early_directional_values_keep_their_colors_in_a_scaled_chart_legend() {
        let bars = wave(25);
        let set = computed(&[Indicator::Adx(14)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let out = &set.outputs()[0];
        let last = bars.len() - 1;
        assert!(out.lines[0][last].is_nan());
        let plus = format!("+DI {:.2}", out.lines[1][last]);
        let minus = format!("-DI {:.2}", out.lines[2][last]);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let layout = ChartLayout::new(900, 400, scale, METRICS, 7);
            let mut scene = Scene::default();
            legend(
                &mut scene,
                &bars,
                &layer,
                Some((last, last)),
                &layout,
                METRICS,
                &PriceFormat::Decimal(2),
                2,
                0,
                0..bars.len(),
            );
            assert_eq!(
                displayed_row(&scene, "ADX", METRICS, scale),
                format!("ADX 14  {plus}  {minus}")
            );
            assert_eq!(scene.labels[0].style, TextStyle::Study(0));
            assert_eq!(scene.labels[1].style, TextStyle::Up);
            assert_eq!(scene.labels[2].style, TextStyle::Down);
            assert_eq!(scene.targets.len(), 1);
            assert_eq!(scene.targets[0].tag, TargetTag::RemoveIndicator(0));
        }
    }

    #[test]
    fn no_volume_means_no_misleading_oscillator_values() {
        use Indicator::*;
        let mut bars = wave(200);
        for b in &mut bars {
            b.volume = 0.;
        }
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 7).with_panes(1, 300);
        for i in [Obv, AdLine, Cmf(20), Mfi(14), RelativeVolume(20)] {
            let scene = pane_scene(&bars, &computed(&[i], &bars), &layout, None);
            assert!(scene.strokes.is_empty(), "{i}");
            assert!(
                scene
                    .labels
                    .iter()
                    .any(|l| l.text.contains(NO_VOLUME_HINT) && l.style == TextStyle::Normal)
            );
            assert_eq!(scene.targets[0].tag, TargetTag::RemoveIndicator(0));
        }
    }

    #[test]
    fn the_profile_is_computed_once_per_view_and_data() {
        let draw = |bars: &[Bar], set: &IndicatorSet, view: &Viewport| {
            let layer = StudyLayer {
                outputs: set.outputs(),
            };
            let mut scene = Scene::default();
            draw_plot(&mut scene, bars, view, &layer);
            scene
        };
        let list = [Indicator::VolumeProfile(24)];
        let mut bars = wave(400);
        let mut set = computed(&list, &bars);
        let view = plot_view(&bars);
        let first = draw(&bars, &set, &view);
        // Kerzen ändern, ohne die Auswahl zu benachrichtigen: Das gemerkte
        // Profil bleibt, es wird nur gezeichnet (wie beim Fadenkreuz).
        let last = bars.len() - 1;
        assert!(view.drawn_range(bars.len()).contains(&last));
        bars[last].volume *= 1000.0;
        assert_eq!(draw(&bars, &set, &view), first);
        // Mit der Meldung der laufenden Kerze neu gerechnet, wie ohne
        // Speicher.
        set.update(&bars, Change::LastBar);
        let fresh = draw(&bars, &set, &view);
        assert_ne!(fresh, first);
        assert_eq!(fresh, draw(&bars, &computed(&list, &bars), &view));
        // Anderer Ausschnitt: neu gerechnet.
        let moved = Viewport {
            anchor_center: view.anchor_center - 300 * SUBPIXEL,
            ..view
        };
        assert_ne!(moved.drawn_range(bars.len()), view.drawn_range(bars.len()));
        assert_eq!(
            draw(&bars, &set, &moved),
            draw(&bars, &computed(&list, &bars), &moved)
        );
    }

    #[test]
    fn narrow_panes_keep_the_name_and_the_removal_mark() {
        // 240 Pixel breit: Die Fläche des MACD passt, Name und drei Werte
        // nicht. Name und × bleiben, dazu so viele Werte, wie passen.
        let bars = wave(400);
        let set = computed(&[Indicator::Macd(12, 26, 9)], &bars);
        let layout = ChartLayout::new(240, 700, 1.0, METRICS, 7).with_panes(1, 300);
        assert_eq!(layout.panes, 1);
        let scene = pane_scene(&bars, &set, &layout, None);
        let width = |t: &str| i64::from(METRICS.box_width(t, 1.0));
        let row = scene
            .labels
            .iter()
            .find(|l| l.text.starts_with("MACD 12 26 9"))
            .expect("Name in der Fläche");
        let last = bars.len() - 1;
        let all = value_parts(
            &set.outputs()[0],
            &bars,
            (last, last),
            &PriceFormat::Decimal(2),
            3,
            0,
        );
        assert_eq!(all.len(), 3);
        assert_eq!(row.text, format!("MACD 12 26 9  {}", all[0].0));
        assert_eq!(displayed_row(&scene, "MACD", METRICS, 1.), row.text);
        assert!(
            i64::from(layout.pad_x) + width(&row.text) + width(" ") + width(REMOVE_MARK)
                <= i64::from(layout.plot.width)
        );
        assert!(
            scene
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::RemoveIndicator(0))
        );
    }

    #[test]
    fn rows_take_values_from_the_front_as_room_allows() {
        let parts = [
            ("-4.357".to_owned(), TextStyle::Study(0)),
            ("-3.550".into(), TextStyle::Study(1)),
            ("-0.807".into(), TextStyle::Down),
        ];
        let fits = |max: usize| move |t: &str| t.chars().count() <= max;
        let fitted_row =
            |name: &str, values: &[(String, TextStyle)], fits: &dyn Fn(&str) -> bool| {
                LegendRow::fitted(name, TextStyle::Study(0), values, fits).map(|row| row.text)
            };
        assert_eq!(
            fitted_row("MACD 12 26 9", &parts, &fits(40)).unwrap(),
            "MACD 12 26 9  -4.357  -3.550  -0.807"
        );
        assert_eq!(
            fitted_row("MACD 12 26 9", &parts, &fits(30)).unwrap(),
            "MACD 12 26 9  -4.357  -3.550"
        );
        assert_eq!(
            fitted_row("MACD 12 26 9", &parts, &fits(12)).unwrap(),
            "MACD 12 26 9"
        );
        assert_eq!(fitted_row("MACD 12 26 9", &parts, &fits(11)), None);
        assert_eq!(fitted_row("ATR 14", &[], &fits(6)).unwrap(), "ATR 14");
    }

    #[test]
    fn axis_values_use_as_many_decimals_as_fit() {
        assert_eq!(fixed(-0.0004, 3), "0.000");
        assert_eq!(fixed(-0.5, 1), "-0.5");
        assert_eq!(fixed(1.25, 0), "1");
        let fits = |max: usize| move |t: &str| t.chars().count() <= max;
        assert_eq!(fit_decimals(-0.312, 0.29, 3, fits(6)), 3);
        assert_eq!(fit_decimals(-0.312, 0.29, 3, fits(4)), 1);
        assert_eq!(fit_decimals(-12.5, 3.0, 3, fits(2)), 0);
        // Kleine Kurse um 1,50 mit vier Zeichen breiter Preisachse: Der
        // MACD ist negativ und hätte mit drei Stellen sechs Zeichen. Alle
        // Werte an der Achse, auch der am Fadenkreuz, passen hinein.
        let bars = wave_around(400, 1.5, 0.3);
        let set = computed(&[Indicator::Macd(12, 26, 9)], &bars);
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 4).with_panes(1, 300);
        let rect = layout.pane_rect(0).unwrap();
        let cursor = (100.0, f64::from(rect.y0) + f64::from(rect.height) * 0.55);
        let scene = pane_scene(&bars, &set, &layout, Some(cursor));
        let pw = i64::from(layout.plot.width);
        let room = i64::from(layout.width) - pw - 1 - 2 * i64::from(layout.pad_x);
        let axis: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| i64::from(l.left) > pw)
            .collect();
        assert_eq!(axis.len(), 3, "{axis:?}");
        assert!(axis.iter().any(|l| l.style == TextStyle::Crosshair));
        assert!(axis.iter().any(|l| l.text.starts_with('-')));
        for l in axis {
            let w = i64::from(METRICS.box_width(&l.text, 1.0));
            assert!(w <= room, "{} ist {w} breit, Platz {room}", l.text);
        }
    }

    #[test]
    fn a_flat_series_has_a_flat_macd_pane() {
        // Konstante Kurse: MACD genau 0, kein Histogramm, Linien auf der
        // Nulllinie in der Mitte der Fläche.
        let bars = wave_around(200, 100.2, 0.0);
        let set = computed(&[Indicator::Macd(12, 26, 9)], &bars);
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 7).with_panes(1, 300);
        let rect = layout.pane_rect(0).unwrap();
        let scene = pane_scene(&bars, &set, &layout, None);
        assert!(scene.fills.is_empty());
        let middle = rect.y0 as f32 + rect.height as f32 / 2.0;
        for s in &scene.strokes {
            assert!((s.y0 - middle).abs() < 0.01 && (s.y1 - middle).abs() < 0.01);
        }
        // Rundungsreste (1e-14) füllen die Fläche nicht: höchstens ein
        // Pixel hohe Balken, Linien auf der Nulllinie.
        let n = bars.len();
        let residue = Output::new(
            Indicator::Macd(12, 26, 9),
            vec![vec![1e-14; n], vec![0.0; n], vec![1e-14; n]],
        );
        let layer = StudyLayer {
            outputs: std::slice::from_ref(&residue),
        };
        let view = Navigator::new(0.01).layout(&bars, layout.plot, 1.0);
        let mut scene = Scene::default();
        draw_panes(
            &mut scene,
            &bars,
            &view,
            &layout,
            &layer,
            METRICS,
            &PriceFormat::Decimal(2),
            None,
            None,
            None,
        );
        assert!(!scene.fills.is_empty());
        for f in &scene.fills {
            let h = f.points[2].1 - f.points[0].1;
            assert!(h <= 1.01, "{h}");
        }
        for s in scene
            .strokes
            .iter()
            .filter(|s| matches!(s.ink, Ink::Study(_)))
        {
            assert!((s.y0 - middle).abs() < 0.01, "{}", s.y0);
        }
    }

    #[test]
    fn the_macd_floor_follows_the_real_tick() {
        // Anleihe-Future mit Tick 1/32: Mindesthöhe 0,01 Ticks = 0,0003125.
        // Ein Rest von 1e-6 bleibt unter einem Pixel; mit der letzten Stelle
        // des Ticks (0,00001 · 0,01) füllte er die Fläche (Codex Analyse
        // R2).
        let tick = Tick::of(0.03125).unwrap();
        assert_eq!(tick_parts(Some(tick)), (5, 0.03125));
        assert_eq!(tick_parts(None), (2, 0.01));
        let bars = wave_around(200, 112.5, 0.0);
        let n = bars.len();
        let residue = Output::new(
            Indicator::Macd(12, 26, 9),
            vec![vec![1e-6; n], vec![0.0; n], vec![1e-6; n]],
        );
        let layer = StudyLayer {
            outputs: std::slice::from_ref(&residue),
        };
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 9).with_panes(1, 300);
        let rect = layout.pane_rect(0).unwrap();
        let view = Navigator::new(tick.value()).layout(&bars, layout.plot, 1.0);
        let mut scene = Scene::default();
        draw_panes(
            &mut scene,
            &bars,
            &view,
            &layout,
            &layer,
            METRICS,
            &PriceFormat::ThirtySeconds { parts: 1 },
            Some(tick),
            None,
            None,
        );
        assert!(!scene.fills.is_empty());
        for f in &scene.fills {
            let h = f.points[2].1 - f.points[0].1;
            assert!(h <= 1.01, "{h}");
        }
        let middle = rect.y0 as f32 + rect.height as f32 / 2.0;
        for s in scene
            .strokes
            .iter()
            .filter(|s| matches!(s.ink, Ink::Study(_)))
        {
            assert!((s.y0 - middle).abs() < 1.0, "{}", s.y0);
        }
        // An der Achse der Bereich der Mindesthöhe, mit drei gültigen
        // Ziffern seines größten Betrags 0,000375 ([`study_decimals`]).
        let pw = i64::from(layout.plot.width);
        let mut axis: Vec<&str> = scene
            .labels
            .iter()
            .filter(|l| i64::from(l.left) > pw)
            .map(|l| l.text.as_str())
            .collect();
        axis.sort_unstable();
        assert_eq!(axis, ["-0.000300", "0.000300"]);
    }

    #[test]
    fn macd_values_of_a_fine_tick_are_not_rounded_to_zero() {
        // Tick 0,0000005 (etwa ein Yen-Future): MACD 0,000012, Signal
        // 0,000015, Histogramm −0,000003. Mit höchstens vier Stellen
        // stünden Legende, Achse und Fadenkreuz auf 0.0000, während sich
        // die Fläche bewegt (Codex Analyse R3).
        let tick = Tick::of(0.0000005).unwrap();
        assert_eq!(tick_parts(Some(tick)).0, 7);
        assert_eq!(study_decimals(7, 0.0000168), 7);
        // Übliche Ticks wie bisher: eine Stelle mehr als der Tick, bei
        // kleinen Werten mehr, höchstens ein Tausendstel Tick.
        assert_eq!(study_decimals(2, 25.0), 3);
        assert_eq!(study_decimals(2, 1.2), 3);
        assert_eq!(study_decimals(2, 0.05), 4);
        assert_eq!(study_decimals(2, 1e-14), 5);
        assert_eq!(study_decimals(5, 0.2), 4);
        assert_eq!(study_decimals(2, 0.0), 3);
        assert_eq!(study_decimals(2, f64::NAN), 3);
        let bars = wave_around(200, 1.0, 0.0);
        let n = bars.len();
        let macd = Output::new(
            Indicator::Macd(12, 26, 9),
            vec![vec![0.000012; n], vec![0.000015; n], vec![-0.000003; n]],
        );
        assert_eq!(magnitude_at(&macd, n - 1), 0.000015);
        let layer = StudyLayer {
            outputs: std::slice::from_ref(&macd),
        };
        let format = PriceFormat::Decimal(7);
        let last = n - 1;
        let row = "MACD 12 26 9  0.0000120  0.0000150  -0.0000030";
        // In der Unterfläche: Legende, Achse und Fadenkreuz.
        let layout = ChartLayout::new(900, 700, 1.0, METRICS, 10).with_panes(1, 300);
        let rect = layout.pane_rect(0).unwrap();
        let view = Navigator::new(tick.value()).layout(&bars, layout.plot, 1.0);
        // Maus bei 55 % der Höhe, zwischen den Werten der Achse: Bereich
        // −0,0000048 bis 0,0000168 (mit Rand), dort etwa 0,0000049.
        let cursor = (100.0, f64::from(rect.y0) + f64::from(rect.height) * 0.55);
        let mut scene = Scene::default();
        draw_panes(
            &mut scene,
            &bars,
            &view,
            &layout,
            &layer,
            METRICS,
            &format,
            Some(tick),
            Some((last, last)),
            Some(cursor),
        );
        assert_eq!(displayed_row(&scene, "MACD", METRICS, 1.), row);
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text == "0.0000150" && l.style == TextStyle::Study(1))
        );
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text == "-0.0000030" && l.style == TextStyle::Down)
        );
        let pw = i64::from(layout.plot.width);
        let axis: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| i64::from(l.left) > pw)
            .collect();
        let cross = axis
            .iter()
            .find(|l| l.style == TextStyle::Crosshair)
            .expect("Wert am Fadenkreuz");
        let value: f64 = cross.text.parse().unwrap();
        assert!((value - 0.0000049).abs() < 0.0000002, "{}", cross.text);
        let mut marks: Vec<&str> = axis
            .iter()
            .filter(|l| l.style != TextStyle::Crosshair)
            .map(|l| l.text.as_str())
            .collect();
        marks.sort_unstable();
        assert_eq!(marks, ["-0.0000026", "0.0000146"]);
        // Ohne Platz für die Fläche: dieselben Werte in der Legende.
        let flat = ChartLayout::new(900, 700, 1.0, METRICS, 10);
        let mut scene = Scene::default();
        legend(
            &mut scene,
            &bars,
            &layer,
            Some((last, last)),
            &flat,
            METRICS,
            &format,
            7,
            0,
            0..bars.len(),
        );
        assert_eq!(displayed_row(&scene, "MACD", METRICS, 1.), row);
    }

    #[test]
    fn a_pane_row_in_the_chart_legend_keeps_its_remove_mark() {
        // Schmale, niedrige Zelle: Die Fläche des MACD passt nicht, seine
        // Zeile steht in der Legende des Charts. Name und × passen, die
        // drei Werte nicht alle; es bleiben so viele, wie Platz haben
        // (Codex Analyse R2).
        let bars = wave(400);
        let set = computed(&[Indicator::Volume, Indicator::Macd(12, 26, 9)], &bars);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let layout = ChartLayout::new(240, 160, 1.0, METRICS, 7);
        assert_eq!(layout.panes, 0);
        let mut scene = Scene::default();
        let last = bars.len() - 1;
        let format = PriceFormat::Decimal(2);
        let legend_box = legend(
            &mut scene,
            &bars,
            &layer,
            Some((last, last)),
            &layout,
            METRICS,
            &format,
            2,
            0,
            0..bars.len(),
        );
        assert!(legend_box.is_some());
        let pw = i64::from(layout.plot.width);
        let width = |t: &str| i64::from(METRICS.box_width(t, 1.0));
        let row = scene
            .labels
            .iter()
            .find(|l| l.text.starts_with("MACD 12 26 9"))
            .expect("Zeile des MACD");
        let all = value_parts(&set.outputs()[1], &bars, (last, last), &format, 3, 0);
        assert_eq!(all.len(), 3);
        assert!(row.text.len() > "MACD 12 26 9".len(), "{}", row.text);
        let all: Vec<_> = all.into_iter().map(|v| v.0).collect();
        let text = displayed_row(&scene, "MACD", METRICS, 1.);
        assert_ne!(text, format!("MACD 12 26 9  {}", all.join("  ")));
        assert_eq!(text, row.text);
        assert!(i64::from(layout.pad_x) + width(&row.text) + width(" ") + width(REMOVE_MARK) <= pw);
        let right = i64::from(layout.plot.x0) + pw;
        let marks: Vec<_> = scene
            .targets
            .iter()
            .filter(|t| t.tag == TargetTag::RemoveIndicator(1))
            .collect();
        assert_eq!(marks.len(), 1);
        assert!(i64::from(marks[0].rect.x0) + i64::from(marks[0].rect.width) <= right);
    }

    #[test]
    fn only_line_indicators_need_the_sampling() {
        // Volumen und Profil tasten nicht ab: Beim Profil kommt das Bild
        // bei unverändertem Ausschnitt aus dem Speicher (Codex Analyse R2).
        assert!(draws_line(Indicator::Sma(20)));
        assert!(draws_line(Indicator::Bollinger(20, 20)));
        assert!(!draws_line(Indicator::VolumeProfile(24)));
        assert!(!draws_line(Indicator::Volume));
        assert!(!draws_line(Indicator::Macd(12, 26, 9)));
        let bars = wave(120);
        let only = computed(&[Indicator::Volume, Indicator::VolumeProfile(24)], &bars);
        assert!(!draws_lines(only.outputs()));
        let both = computed(&[Indicator::VolumeProfile(24), Indicator::Ema(9)], &bars);
        assert!(draws_lines(both.outputs()));
        // Mit Profil allein entsteht das Profil, aber keine Linie über den
        // Kerzen außer der des Kontrollpunkts.
        let layout = ChartLayout::new(900, 600, 1.0, METRICS, 7);
        let view = Navigator::new(0.01).layout(&bars, layout.plot, 1.0);
        let mut scene = Scene::default();
        draw_plot(
            &mut scene,
            &bars,
            &view,
            &StudyLayer {
                outputs: only.outputs(),
            },
        );
        assert!(!scene.fills.is_empty());
        assert_eq!(scene.strokes.len(), 1);
        assert!(only.outputs()[1].profile.is_filled());
        // Mit EMA dazu: Profil wie vorher, die EMA als Linienzug darüber.
        let mut lines = Scene::default();
        draw_plot(
            &mut lines,
            &bars,
            &view,
            &StudyLayer {
                outputs: both.outputs(),
            },
        );
        assert!(lines.fills.iter().any(|f| matches!(f.ink, Ink::Study(_))));
        assert!(lines.strokes.len() > 1);
    }
}
