//! Leiste der Kerzengrößen oben links im Chart (Funktion „Laufzeiten“),
//! mit dem Rasterfeld am Ende (Paket „Raster“).
//!
//! ```text
//! ┌────────────────────────────────────────────┐
//! │ 1m  5m  15m  30m  1h  4h  1D  1W ┃ 2×2     │ ← Leiste, aktuelle unterstrichen
//! │ O 17.10  H 17.25  L 17.00  C 17.15         │ ← Werte des Fadenkreuzes darunter
//! │                    Kerzen                  │
//!
//! │ 1×1  2×1  2×2  3×2  3×3  4×3  4×4 ┃▓2×2▓   │ ← Rasterfeld offen: Vorwahlen
//!
//! │ 1m  5m  15m  30m  1h  4h  1D  1W ┃ 2×2  alle │ ← „alle“ an: unterstrichen
//! ```
//!
//! Je Kerzengröße ein Feld mit ihrer Aufschrift ([`BarSize::label`]) auf
//! dem Hintergrund der Textkästen, damit sie über Kerzen lesbar bleibt. Die
//! aktuelle Größe steht hell und unterstrichen, die übrigen gedimmt. Die
//! Leiste liegt über der Fläche; die Werte des Fadenkreuzes und der Zustand
//! rücken um ihre Höhe nach unten ([`crate::Decor::top`]). Passt sie nicht
//! in die Breite der Fläche, fehlt sie. Treffer einer Maus:
//! [`ToolbarLayout::size_at`], mit Rasterfeld [`ToolbarLayout::hit`].
//!
//! Mit Rasterfeld ([`ToolbarLayout::with_raster`]) folgt nach einer
//! Trennlinie ein Feld mit der Aufschrift des Rasters ([`Grid::label`]),
//! immer hell. Ein Klick darauf öffnet es: Dann stehen statt der
//! Kerzengrößen die Vorwahlen ([`PRESETS`]) in der Leiste, die aktuelle hell
//! und unterstrichen wie eine Kerzengröße, und das Rasterfeld selbst steht
//! umgekehrt: dunkler Text auf einem Kasten in der Farbe des Fadenkreuzes.
//!
//! Bei geschlossenem Rasterfeld und mehr als einer Zelle folgt das Feld
//! „alle“ ([`ToolbarHit::SyncToggle`]): Ist es an (hell und unterstrichen),
//! wechselt eine Kerzengröße alle Charts des Fensters (Wunsch nach dem
//! Live-Test).

use crate::bar::BarSize;
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::raster::{Grid, PRESETS};
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Rasterfeld der Leiste: das Raster des Fensters und ob die Vorwahlen
/// offen sind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RasterField {
    pub grid: Grid,
    /// Statt der Kerzengrößen stehen die Vorwahlen in der Leiste.
    pub open: bool,
    /// Eine Kerzengröße gilt für alle Charts des Fensters.
    pub sync: bool,
}

/// Aufschrift des Feldes [`ToolbarHit::SyncToggle`].
pub const SYNC_LABEL: &str = "alle";

/// Feld der Leiste unter der Maus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarHit {
    /// Eine Kerzengröße.
    Size(BarSize),
    /// Das Rasterfeld: öffnet oder schließt die Vorwahlen.
    RasterToggle,
    /// Eine Vorwahl, nur bei offenem Rasterfeld.
    Raster(Grid),
    /// Das Feld „alle“: Kerzengrößen für alle Charts des Fensters an oder
    /// aus; nur bei geschlossenem Rasterfeld und mehr als einer Zelle.
    SyncToggle,
}

/// Höchstens so viele Felder: alle Kerzengrößen, das Rasterfeld und
/// „alle“.
const MAX_FIELDS: usize = BarSize::ALL.len() + 2;

/// Lage der Leiste, in physischen Pixeln ab der linken oberen Ecke der
/// Fläche.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolbarLayout {
    /// Linker Rand, oberer Rand, Breite und Bedeutung je Feld, Zeile für
    /// Zeile von links nach rechts; gültig sind die ersten `len`. Ohne
    /// Rasterfeld genau die Kerzengrößen in der Reihenfolge von
    /// [`BarSize::ALL`].
    fields: [(i64, i64, i64, ToolbarHit); MAX_FIELDS],
    len: usize,
    raster: Option<RasterField>,
    /// Höhe der ganzen Leiste: so viele Zeilen, wie die Breite verlangt.
    pub height: i64,
    /// Höhe einer Zeile.
    row_h: i64,
    pad_x: i64,
    pad_y: i64,
    /// Dicke der Unterstreichung und der Trennlinie vor dem Rasterfeld.
    line: i64,
}

impl ToolbarLayout {
    /// Leiste über einer Fläche von `plot_width` physischen Pixeln Breite
    /// und `plot_height` Höhe. Reicht die Breite nicht, brechen die Felder
    /// in weitere Zeilen um (Zellen im Raster, Bildprüfung Raster); `None`,
    /// wenn darunter keine Zeile Platz für Kerzen bliebe.
    pub fn new(
        plot_width: u32,
        plot_height: u32,
        scale: f64,
        metrics: TextMetrics,
    ) -> Option<ToolbarLayout> {
        ToolbarLayout::build(plot_width, plot_height, scale, metrics, None)
    }

    /// Wie [`ToolbarLayout::new`], mit dem Rasterfeld am Ende: zu nach den
    /// Kerzengrößen, offen nach den Vorwahlen statt der Kerzengrößen.
    /// `None`, wenn das Ganze nicht hineinpasst.
    pub fn with_raster(
        plot_width: u32,
        plot_height: u32,
        scale: f64,
        metrics: TextMetrics,
        raster: RasterField,
    ) -> Option<ToolbarLayout> {
        ToolbarLayout::build(plot_width, plot_height, scale, metrics, Some(raster))
    }

    fn build(
        plot_width: u32,
        plot_height: u32,
        scale: f64,
        metrics: TextMetrics,
        raster: Option<RasterField>,
    ) -> Option<ToolbarLayout> {
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let line = scale.round().max(1.0) as i64;
        let row_h = i64::from(metrics.box_height(scale)) + 2 * pad_y;
        let mut hits: Vec<ToolbarHit> = match raster {
            Some(RasterField { open: true, .. }) => {
                PRESETS.iter().map(|&g| ToolbarHit::Raster(g)).collect()
            }
            _ => BarSize::ALL.iter().map(|&s| ToolbarHit::Size(s)).collect(),
        };
        hits.extend(raster.map(|_| ToolbarHit::RasterToggle));
        if let Some(RasterField {
            open: false, grid, ..
        }) = raster
            && grid.count() > 1
        {
            hits.push(ToolbarHit::SyncToggle);
        }
        let mut fields = [(0, 0, 0, ToolbarHit::RasterToggle); MAX_FIELDS];
        let (mut left, mut top) = (0, 0);
        let width = i64::from(plot_width);
        for (field, hit) in fields.iter_mut().zip(&hits) {
            let text = text_of(*hit, raster);
            let mut w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
            if *hit == ToolbarHit::RasterToggle {
                w += line;
            }
            if w > width {
                return None;
            }
            if left + w > width {
                left = 0;
                top += row_h;
            }
            *field = (left, top, w, *hit);
            left += w;
        }
        let height = top + row_h;
        // Darunter bleibt mindestens eine Zeile Platz für Kerzen.
        (height + row_h <= i64::from(plot_height)).then_some(ToolbarLayout {
            fields,
            len: hits.len(),
            raster,
            height,
            row_h,
            pad_x,
            pad_y,
            line,
        })
    }

    /// Die belegten Felder von links nach rechts.
    fn fields(&self) -> &[(i64, i64, i64, ToolbarHit)] {
        &self.fields[..self.len]
    }

    /// Breite der ganzen Leiste: die der längsten Zeile.
    pub fn width(&self) -> i64 {
        self.fields()
            .iter()
            .map(|&(left, _, w, _)| left + w)
            .max()
            .unwrap_or(0)
    }

    /// `true`, wenn `(x, y)` (physisch, ab der Fläche) auf einem Feld der
    /// Leiste liegt; rechts neben einer kürzeren Zeile ist Chart.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.hit(x, y).is_some()
    }

    /// Feld unter der Maus bei `(x, y)`; `None` außerhalb.
    pub fn hit(&self, x: f64, y: f64) -> Option<ToolbarHit> {
        self.fields()
            .iter()
            .find(|&&(left, top, w, _)| {
                (left as f64..(left + w) as f64).contains(&x)
                    && (top as f64..(top + self.row_h) as f64).contains(&y)
            })
            .map(|&(.., hit)| hit)
    }

    /// Kerzengröße unter der Maus bei `(x, y)`; `None` außerhalb und auf
    /// den übrigen Feldern.
    pub fn size_at(&self, x: f64, y: f64) -> Option<BarSize> {
        match self.hit(x, y)? {
            ToolbarHit::Size(size) => Some(size),
            ToolbarHit::RasterToggle | ToolbarHit::Raster(_) | ToolbarHit::SyncToggle => None,
        }
    }
}

/// Aufschrift eines Feldes.
fn text_of(hit: ToolbarHit, raster: Option<RasterField>) -> String {
    match hit {
        ToolbarHit::Size(size) => size.label().to_owned(),
        ToolbarHit::Raster(grid) => grid.label(),
        ToolbarHit::RasterToggle => raster.map_or(Grid::ONE, |r| r.grid).label(),
        ToolbarHit::SyncToggle => SYNC_LABEL.to_owned(),
    }
}

/// Hängt die Leiste an `scene` an, mit `current` hervorgehoben (bei
/// offenem Rasterfeld stattdessen das Raster unter den Vorwahlen). Sie
/// liegt über allem, was schon in `scene` steht.
pub fn toolbar_scene(l: &ToolbarLayout, current: BarSize, scene: &mut Scene) {
    let clip = area(0, 0, l.width(), l.height);
    // Hintergrund je Zeile, so breit wie ihre Felder.
    let mut top = 0;
    while top < l.height {
        let width = l
            .fields()
            .iter()
            .filter(|f| f.1 == top)
            .map(|&(left, _, w, _)| left + w)
            .max()
            .unwrap_or(0);
        scene
            .overlays
            .extend(overlay(0, top, width, l.row_h, Ink::LabelBack));
        top += l.row_h;
    }
    let grid = l.raster.map(|r| r.grid);
    let open = l.raster.is_some_and(|r| r.open);
    for &(left, top, w, hit) in l.fields() {
        let (text_left, style) = match hit {
            ToolbarHit::Size(size) => (
                left + l.pad_x,
                mark(l, left, top, w, size == current, scene),
            ),
            ToolbarHit::Raster(g) => (
                left + l.pad_x,
                mark(l, left, top, w, Some(g) == grid, scene),
            ),
            ToolbarHit::SyncToggle => (
                left + l.pad_x,
                mark(l, left, top, w, l.raster.is_some_and(|r| r.sync), scene),
            ),
            ToolbarHit::RasterToggle => {
                // Trennlinie über die ganze Höhe, dann das Feld; offen
                // umgekehrt auf einem Kasten in der Farbe des Fadenkreuzes.
                scene
                    .overlays
                    .extend(overlay(left, top, l.line, l.row_h, Ink::Axis));
                let style = if open {
                    scene.overlays.extend(overlay(
                        left + l.line,
                        top,
                        w - l.line,
                        l.row_h,
                        Ink::Crosshair,
                    ));
                    TextStyle::OnLine
                } else {
                    TextStyle::Crosshair
                };
                (left + l.line + l.pad_x, style)
            }
        };
        scene.labels.extend(label(
            &text_of(hit, l.raster),
            text_left,
            top + l.pad_y,
            style,
            clip,
        ));
    }
}

/// Stil eines Feldes der Auswahl; das gewählte wird unterstrichen, am
/// unteren Rand des Feldes, ohne Rand links und rechts.
fn mark(
    l: &ToolbarLayout,
    left: i64,
    top: i64,
    w: i64,
    chosen: bool,
    scene: &mut Scene,
) -> TextStyle {
    if !chosen {
        return TextStyle::Normal;
    }
    scene.overlays.extend(overlay(
        left + l.pad_x / 2,
        top + l.row_h - l.line,
        w - l.pad_x,
        l.line,
        Ink::Crosshair,
    ));
    TextStyle::Crosshair
}

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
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

fn label(text: &str, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
        face: Default::default(),
        text: text.to_owned(),
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 15.0,
    };

    #[test]
    fn every_size_has_a_cell_from_left_to_right() {
        let l = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mid = l.height as f64 / 2.0;
        let mut seen = Vec::new();
        let mut x = 0.0;
        while x < l.width() as f64 {
            let s = l.size_at(x, mid).unwrap();
            if seen.last() != Some(&s) {
                seen.push(s);
            }
            x += 1.0;
        }
        assert_eq!(seen, BarSize::ALL);
        assert_eq!(l.size_at(l.width() as f64, mid), None, "rechts daneben");
        assert_eq!(l.size_at(1.0, l.height as f64), None, "darunter");
        assert_eq!(l.size_at(-1.0, mid), None);
        // Bei Skalierung 2 doppelt so groß.
        let big = ToolbarLayout::new(1200, 700, 2.0, METRICS).unwrap();
        assert_eq!(big.height, 2 * l.height);
        assert!((big.width() - 2 * l.width()).abs() <= 8, "Rundung je Feld");
    }

    #[test]
    fn a_narrow_plot_wraps_and_a_low_one_has_no_bar() {
        let l = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let (w, h) = (l.width() as u32, l.height as u32);
        assert_eq!(
            ToolbarLayout::new(w, 700, 1.0, METRICS).unwrap().height,
            l.height
        );
        // Eine Spur schmaler: das letzte Feld in einer zweiten Zeile.
        let two = ToolbarLayout::new(w - 1, 700, 1.0, METRICS).unwrap();
        assert_eq!(two.height, 2 * l.height);
        assert_eq!(
            two.hit(1.0, l.height as f64 + 1.0),
            Some(ToolbarHit::Size(BarSize::W1))
        );
        assert_eq!(
            two.hit(40.0, l.height as f64 + 1.0),
            None,
            "neben der kurzen Zeile"
        );
        assert!(!two.contains(40.0, l.height as f64 + 1.0));
        // Je Zeile ein Hintergrund, so breit wie ihre Felder.
        let mut scene = Scene::default();
        toolbar_scene(&two, BarSize::W1, &mut scene);
        let backs: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::LabelBack)
            .collect();
        assert_eq!(backs.len(), 2);
        assert_eq!(i64::from(backs[1].y), l.height);
        assert!(i64::from(backs[1].w) < i64::from(backs[0].w));
        let mark = scene
            .overlays
            .iter()
            .find(|o| o.ink == Ink::Crosshair)
            .unwrap();
        assert_eq!(
            i64::from(mark.y) + i64::from(mark.h),
            2 * l.height,
            "unter 1W"
        );
        assert_eq!(scene.labels[7].top, scene.labels[0].top + l.height as i32);
        // Schmaler als ein Feld oder ohne Platz für eine Zeile Kerzen: keine.
        assert!(ToolbarLayout::new(20, 700, 1.0, METRICS).is_none());
        assert!(ToolbarLayout::new(1200, 2 * h, 1.0, METRICS).is_some());
        assert!(ToolbarLayout::new(1200, 2 * h - 1, 1.0, METRICS).is_none());
        // Zwei Zeilen brauchen Platz für drei.
        assert!(ToolbarLayout::new(w - 1, 3 * h, 1.0, METRICS).is_some());
        assert!(ToolbarLayout::new(w - 1, 3 * h - 1, 1.0, METRICS).is_none());
    }

    #[test]
    fn the_current_size_is_bright_and_underlined() {
        let l = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::H4, &mut scene);
        let texts: Vec<(&str, TextStyle)> = scene
            .labels
            .iter()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        let labels: Vec<&str> = texts.iter().map(|t| t.0).collect();
        assert_eq!(labels, ["1m", "5m", "15m", "30m", "1h", "4h", "1D", "1W"]);
        for (text, style) in texts {
            let want = if text == "4h" {
                TextStyle::Crosshair
            } else {
                TextStyle::Normal
            };
            assert_eq!(style, want, "{text}");
        }
        // Hintergrund über die ganze Leiste, eine Unterstreichung.
        assert_eq!(scene.overlays[0].ink, Ink::LabelBack);
        assert_eq!(scene.overlays[0].w as i64, l.width());
        let lines: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Crosshair)
            .collect();
        assert_eq!(lines.len(), 1);
        let x = f64::from(lines[0].x) + f64::from(lines[0].w) / 2.0;
        assert_eq!(l.size_at(x, 1.0), Some(BarSize::H4), "unter dem Feld 4h");
        assert_eq!(i64::from(lines[0].y) + i64::from(lines[0].h), l.height);
    }

    fn grid(cols: u8, rows: u8) -> Grid {
        Grid::new(cols, rows).unwrap()
    }

    fn field(cols: u8, rows: u8, open: bool) -> RasterField {
        RasterField {
            grid: grid(cols, rows),
            open,
            sync: false,
        }
    }

    /// Felder der Leiste von links nach rechts, Pixel für Pixel abgetastet:
    /// je Feld der Treffer, linker Rand und Breite.
    fn sweep(l: &ToolbarLayout) -> Vec<(ToolbarHit, i64, i64)> {
        let mid = l.height as f64 / 2.0;
        let mut out: Vec<(ToolbarHit, i64, i64)> = Vec::new();
        for x in 0..l.width() {
            let hit = l.hit(x as f64, mid).expect("jedes Pixel ein Feld");
            match out.last_mut() {
                Some((h, _, w)) if *h == hit => *w += 1,
                _ => out.push((hit, x, 1)),
            }
        }
        out
    }

    fn texts(scene: &Scene) -> Vec<(&str, TextStyle)> {
        scene
            .labels
            .iter()
            .map(|t| (t.text.as_str(), t.style))
            .collect()
    }

    #[test]
    fn new_is_unchanged_and_has_no_raster_field() {
        // Vorschub 7, Zeile 15, Skalierung 1: Ränder 8 und 4, Höhe 15 + 8.
        // Felder „1m“ … je 2 · 7 + 16 = 30, „15m“ und „30m“ je 37.
        let l = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        assert_eq!((l.width(), l.height), (254, 23));
        let fields = sweep(&l);
        let lefts: Vec<i64> = fields.iter().map(|f| f.1).collect();
        assert_eq!(lefts, [0, 30, 60, 97, 134, 164, 194, 224]);
        let hits: Vec<ToolbarHit> = fields.iter().map(|f| f.0).collect();
        let sizes: Vec<ToolbarHit> = BarSize::ALL.into_iter().map(ToolbarHit::Size).collect();
        assert_eq!(hits, sizes);
        for (hit, left, w) in fields {
            let x = (left + w / 2) as f64;
            let ToolbarHit::Size(size) = hit else {
                panic!("{hit:?}")
            };
            assert_eq!(l.size_at(x, 1.0), Some(size));
        }
        assert_eq!(l.hit(254.0, 1.0), None);
        assert_eq!(l.hit(1.0, 23.0), None);
        // Bild: Hintergrund und eine Unterstreichung, keine Trennlinie.
        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M1, &mut scene);
        assert_eq!(scene.overlays.len(), 2);
        assert_eq!(scene.labels.len(), 8);
    }

    #[test]
    fn a_closed_raster_field_follows_the_sizes() {
        let plain = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, field(1, 1, false)).unwrap();
        assert_eq!(l.height, plain.height);
        // Die Kerzengrößen liegen wie ohne Rasterfeld; dahinter das Feld
        // „1×1“: Trennlinie 1, Text 3 · 7, Ränder 2 · 8.
        let fields = sweep(&l);
        assert_eq!(&fields[..8], &sweep(&plain)[..]);
        assert_eq!(fields[8], (ToolbarHit::RasterToggle, 254, 38));
        assert_eq!(l.width(), 292);
        assert_eq!(l.hit(254.0, 0.0), Some(ToolbarHit::RasterToggle));
        assert_eq!(l.hit(291.9, 22.9), Some(ToolbarHit::RasterToggle));
        assert_eq!(l.hit(292.0, 1.0), None);
        assert_eq!(l.size_at(260.0, 1.0), None, "Rasterfeld ist keine Größe");
        assert_eq!(l.size_at(230.0, 1.0), Some(BarSize::W1));

        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M15, &mut scene);
        let want: Vec<(&str, TextStyle)> = ["1m", "5m", "15m", "30m", "1h", "4h", "1D", "1W"]
            .into_iter()
            .map(|t| {
                let style = if t == "15m" {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                };
                (t, style)
            })
            .chain([("1×1", TextStyle::Crosshair)])
            .collect();
        assert_eq!(texts(&scene), want, "Rasterfeld immer hell");
        // Text des Rasterfelds nach Trennlinie und Rand.
        assert_eq!(scene.labels[8].left, 254 + 1 + 8);
        assert_eq!(scene.labels[8].top, 4);
        assert_eq!(i64::from(scene.labels[8].clip.width), l.width());
        // Hintergrund über alles, Unterstreichung nur unter 15m, Trennlinie
        // vor dem Rasterfeld, kein Kasten.
        assert_eq!(scene.overlays[0].ink, Ink::LabelBack);
        assert_eq!(i64::from(scene.overlays[0].w), l.width());
        let lines: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Crosshair)
            .collect();
        assert_eq!(lines.len(), 1);
        let x = f64::from(lines[0].x) + f64::from(lines[0].w) / 2.0;
        assert_eq!(l.size_at(x, 1.0), Some(BarSize::M15));
        let dividers: Vec<(i32, i32, u32, u32)> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Axis)
            .map(|o| (o.x, o.y, o.w, o.h))
            .collect();
        assert_eq!(dividers, [(254, 0, 1, 23)]);
    }

    #[test]
    fn an_open_raster_field_shows_the_presets() {
        let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, field(3, 2, true)).unwrap();
        // Sieben Vorwahlen je 3 · 7 + 16 = 37, dann das Rasterfeld mit 38.
        let fields = sweep(&l);
        let hits: Vec<ToolbarHit> = fields.iter().map(|f| f.0).collect();
        let mut want: Vec<ToolbarHit> = PRESETS.into_iter().map(ToolbarHit::Raster).collect();
        want.push(ToolbarHit::RasterToggle);
        assert_eq!(hits, want);
        assert!(fields[..7].iter().all(|f| f.2 == 37), "{fields:?}");
        assert_eq!(fields[7], (ToolbarHit::RasterToggle, 259, 38));
        assert_eq!(l.width(), 297);
        // Offen gibt es keine Kerzengröße zu treffen.
        for x in 0..l.width() {
            assert_eq!(l.size_at(x as f64, 1.0), None, "x = {x}");
        }

        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M5, &mut scene);
        let got = texts(&scene);
        let labels: Vec<&str> = got.iter().map(|t| t.0).collect();
        assert_eq!(
            labels,
            ["1×1", "2×1", "2×2", "3×2", "3×3", "4×3", "4×4", "3×2"]
        );
        for (k, (text, style)) in got.iter().enumerate() {
            let want = match k {
                3 => TextStyle::Crosshair, // aktuelle Vorwahl
                7 => TextStyle::OnLine,    // Rasterfeld auf seinem Kasten
                _ => TextStyle::Normal,
            };
            assert_eq!(*style, want, "{k}: {text}");
        }
        // Unterstreichung unter der Vorwahl 3×2 und Kasten über dem
        // Rasterfeld hinter der Trennlinie, beide in der Farbe des
        // Fadenkreuzes.
        let marks: Vec<(i32, i32, u32, u32)> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Crosshair)
            .map(|o| (o.x, o.y, o.w, o.h))
            .collect();
        assert_eq!(marks.len(), 2);
        let (ux, uy, uw, uh) = marks[0];
        let x = f64::from(ux) + f64::from(uw) / 2.0;
        assert_eq!(l.hit(x, 1.0), Some(ToolbarHit::Raster(grid(3, 2))));
        assert_eq!(i64::from(uy) + i64::from(uh), l.height);
        assert_eq!(marks[1], (260, 0, 37, 23));
        assert_eq!(scene.labels[7].left, 259 + 1 + 8);
    }

    #[test]
    fn a_grid_without_preset_marks_none_of_them() {
        let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, field(1, 4, true)).unwrap();
        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M5, &mut scene);
        let got = texts(&scene);
        assert!(got[..7].iter().all(|t| t.1 == TextStyle::Normal), "{got:?}");
        assert_eq!(got[7], ("1×4", TextStyle::OnLine));
        let marks = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Crosshair)
            .count();
        assert_eq!(marks, 1, "nur der Kasten");
    }

    #[test]
    fn a_raster_field_wraps_like_the_sizes() {
        for raster in [field(1, 1, false), field(4, 4, true)] {
            let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, raster).unwrap();
            let (w, h) = (l.width() as u32, l.height as u32);
            let at = |pw, ph| ToolbarLayout::with_raster(pw, ph, 1.0, METRICS, raster);
            assert_eq!(at(w, 700).unwrap().height, l.height, "{raster:?}");
            let two = at(w - 1, 700).unwrap();
            assert_eq!(two.height, 2 * l.height, "{raster:?}");
            // Das Rasterfeld bleibt erreichbar, vorn in der zweiten Zeile.
            assert_eq!(
                two.hit(1.0, l.height as f64 + 1.0),
                Some(ToolbarHit::RasterToggle),
                "{raster:?}"
            );
            assert!(at(1200, 2 * h).is_some(), "{raster:?}");
            assert!(at(1200, 2 * h - 1).is_none(), "{raster:?}");
        }
        // Wo die Leiste ohne Rasterfeld gerade passt, steht das Feld in
        // einer zweiten Zeile.
        let plain = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let w = plain.width() as u32;
        let closed = ToolbarLayout::with_raster(w, 700, 1.0, METRICS, field(1, 1, false)).unwrap();
        assert_eq!(closed.height, 2 * plain.height);
    }

    #[test]
    fn a_sync_field_follows_a_closed_raster_of_several_cells() {
        // Nach dem Rasterfeld (254, 38) „alle“: Text 4 · 7, Ränder 2 · 8.
        let off = field(2, 2, false);
        let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, off).unwrap();
        let fields = sweep(&l);
        assert_eq!(fields.len(), 10);
        assert_eq!(fields[8], (ToolbarHit::RasterToggle, 254, 38));
        assert_eq!(fields[9], (ToolbarHit::SyncToggle, 292, 44));
        assert_eq!(l.size_at(300.0, 1.0), None, "„alle“ ist keine Größe");
        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M5, &mut scene);
        assert_eq!(texts(&scene)[9], (SYNC_LABEL, TextStyle::Normal));
        let marks = |scene: &Scene| -> Vec<i32> {
            scene
                .overlays
                .iter()
                .filter(|o| o.ink == Ink::Crosshair)
                .map(|o| o.x)
                .collect()
        };
        assert_eq!(marks(&scene).len(), 1, "nur unter 5m");

        // An: hell und unterstrichen wie eine gewählte Kerzengröße.
        let on = RasterField { sync: true, ..off };
        let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, on).unwrap();
        let mut scene = Scene::default();
        toolbar_scene(&l, BarSize::M5, &mut scene);
        assert_eq!(texts(&scene)[9], (SYNC_LABEL, TextStyle::Crosshair));
        let marked = marks(&scene);
        assert_eq!(marked.len(), 2);
        assert_eq!(
            l.hit(f64::from(marked[1]), 1.0),
            Some(ToolbarHit::SyncToggle)
        );

        // Kein „alle“ bei einer Zelle und bei offenem Rasterfeld.
        for raster in [field(1, 1, false), RasterField { open: true, ..on }] {
            let l = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, raster).unwrap();
            assert!(
                sweep(&l).iter().all(|f| f.0 != ToolbarHit::SyncToggle),
                "{raster:?}"
            );
        }
    }

    #[test]
    fn the_raster_field_grows_with_the_scale() {
        // Skalierung 2: Trennlinie und Unterstreichung 2 px, Felder doppelt.
        let raster = field(2, 2, false);
        let one = ToolbarLayout::with_raster(1200, 700, 1.0, METRICS, raster).unwrap();
        let two = ToolbarLayout::with_raster(1200, 700, 2.0, METRICS, raster).unwrap();
        assert_eq!(two.height, 2 * one.height);
        assert_eq!(sweep(&two)[8], (ToolbarHit::RasterToggle, 508, 76));
        let mut scene = Scene::default();
        toolbar_scene(&two, BarSize::M1, &mut scene);
        let divider = scene.overlays.iter().find(|o| o.ink == Ink::Axis).unwrap();
        assert_eq!((divider.x, divider.w, divider.h), (508, 2, 46));
    }
}
