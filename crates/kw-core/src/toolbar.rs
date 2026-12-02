//! Leiste der Kerzengrößen oben links im Chart (Funktion „Laufzeiten“).
//!
//! ```text
//! ┌────────────────────────────────────────────┐
//! │ 1m  5m  15m  30m  1h  4h  1D  1W           │ ← Leiste, aktuelle unterstrichen
//! │ O 17.10  H 17.25  L 17.00  C 17.15         │ ← Werte des Fadenkreuzes darunter
//! │                    Kerzen                  │
//! ```
//!
//! Je Kerzengröße ein Feld mit ihrer Aufschrift ([`BarSize::label`]) auf
//! dem Hintergrund der Textkästen, damit sie über Kerzen lesbar bleibt. Die
//! aktuelle Größe steht hell und unterstrichen, die übrigen gedimmt. Die
//! Leiste liegt über der Fläche; die Werte des Fadenkreuzes und der Zustand
//! rücken um ihre Höhe nach unten ([`crate::Decor::top`]). Passt sie nicht
//! in die Breite der Fläche, fehlt sie. Treffer einer Maus:
//! [`ToolbarLayout::size_at`].

use crate::bar::BarSize;
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Lage der Leiste, in physischen Pixeln ab der linken oberen Ecke der
/// Fläche.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolbarLayout {
    /// Linker Rand und Breite je Feld, in der Reihenfolge von
    /// [`BarSize::ALL`].
    cells: [(i64, i64); 8],
    pub height: i64,
    pad_x: i64,
    pad_y: i64,
    /// Dicke der Unterstreichung.
    line: i64,
}

impl ToolbarLayout {
    /// Leiste über einer Fläche von `plot_width` physischen Pixeln Breite
    /// und `plot_height` Höhe; `None`, wenn sie nicht ganz hineinpasst.
    pub fn new(
        plot_width: u32,
        plot_height: u32,
        scale: f64,
        metrics: TextMetrics,
    ) -> Option<ToolbarLayout> {
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let height = i64::from(metrics.box_height(scale)) + 2 * pad_y;
        let mut cells = [(0, 0); 8];
        let mut left = 0;
        for (cell, size) in cells.iter_mut().zip(BarSize::ALL) {
            let w = i64::from(metrics.box_width(size.label(), scale)) + 2 * pad_x;
            *cell = (left, w);
            left += w;
        }
        // Die Leiste braucht ihre Breite und darunter noch Platz für Kerzen.
        (left <= i64::from(plot_width) && 2 * height <= i64::from(plot_height)).then_some(
            ToolbarLayout {
                cells,
                height,
                pad_x,
                pad_y,
                line: scale.round().max(1.0) as i64,
            },
        )
    }

    /// Breite der ganzen Leiste.
    pub fn width(&self) -> i64 {
        let (left, w) = self.cells[7];
        left + w
    }

    /// `true`, wenn `(x, y)` (physisch, ab der Fläche) auf der Leiste liegt.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        (0.0..self.width() as f64).contains(&x) && (0.0..self.height as f64).contains(&y)
    }

    /// Kerzengröße unter der Maus bei `(x, y)`; `None` außerhalb.
    pub fn size_at(&self, x: f64, y: f64) -> Option<BarSize> {
        if !self.contains(x, y) {
            return None;
        }
        self.cells
            .iter()
            .position(|&(left, w)| (left as f64..(left + w) as f64).contains(&x))
            .map(|k| BarSize::ALL[k])
    }
}

/// Hängt die Leiste an `scene` an, mit `current` hervorgehoben. Sie liegt
/// über allem, was schon in `scene` steht.
pub fn toolbar_scene(l: &ToolbarLayout, current: BarSize, scene: &mut Scene) {
    let clip = area(0, 0, l.width(), l.height);
    scene
        .overlays
        .extend(overlay(0, 0, l.width(), l.height, Ink::LabelBack));
    for (&(left, w), size) in l.cells.iter().zip(BarSize::ALL) {
        let style = if size == current {
            // Unterstrichen am unteren Rand des Feldes, ohne Rand links und
            // rechts.
            scene.overlays.extend(overlay(
                left + l.pad_x / 2,
                l.height - l.line,
                w - l.pad_x,
                l.line,
                Ink::Crosshair,
            ));
            TextStyle::Crosshair
        } else {
            TextStyle::Normal
        };
        scene
            .labels
            .extend(label(size.label(), left + l.pad_x, l.pad_y, style, clip));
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

fn label(text: &str, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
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
    fn a_narrow_or_low_plot_has_no_bar() {
        let l = ToolbarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let (w, h) = (l.width() as u32, l.height as u32);
        assert!(ToolbarLayout::new(w, 700, 1.0, METRICS).is_some());
        assert!(ToolbarLayout::new(w - 1, 700, 1.0, METRICS).is_none());
        assert!(ToolbarLayout::new(1200, 2 * h, 1.0, METRICS).is_some());
        assert!(ToolbarLayout::new(1200, 2 * h - 1, 1.0, METRICS).is_none());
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
}
