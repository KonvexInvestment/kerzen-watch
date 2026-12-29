//! Menü der Darstellung unter ihrem Feld in der Kopfleiste
//! ([`crate::topbar`]): je Art aus [`ChartStyle::ALL`] eine Zeile mit dem
//! Symbol aus der Kopfleiste, Namen, kurzer Beschreibung und einem Haken bei
//! der aktiven. Ein Klick wählt die Art für die aktive Zelle; das Menü
//! schließt dann.
//!
//! ```text
//! ┌───────────────────────────────────────────────────┐
//! │ Darstellung                                       │
//! │ ▯▮  Kerzen       Körper und Docht               ✓ │
//! │ ├┤  Balken       Eröffnung links, Schluss rechts   │
//! │ ╱╲  Linie        Schlusskurse                      │
//! │ ◿   Fläche       Schlusskurse, gefüllt             │
//! │ ▖▘  Heikin-Ashi  Geglättete Kerzen                 │
//! └───────────────────────────────────────────────────┘
//! ```

use crate::chart::PAD_Y_LOGICAL;
use crate::chart_style::ChartStyle;
use crate::geometry::{DrawingColor, Face, Ink, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::{POPOVER_GAP_LOGICAL, UiBox, area, push_ui_line, style_icon, ui_width};
use crate::ui;

/// Überschrift des Menüs.
pub const CHART_STYLE_TITLE: &str = "Darstellung";

/// Treffer im Menü: die Art in der Zeile unter der Maus.
pub type ChartStyleMenuHit = ChartStyle;

/// Kurze Beschreibung einer Art.
pub fn description(style: ChartStyle) -> &'static str {
    match style {
        ChartStyle::Candles => "Körper und Docht",
        ChartStyle::Bars => "Eröffnung links, Schluss rechts",
        ChartStyle::Line => "Schlusskurse",
        ChartStyle::Area => "Schlusskurse, gefüllt",
        ChartStyle::HeikinAshi => "Geglättete Kerzen",
    }
}

/// Lage des Menüs in physischen Pixeln (Fensterkoordinaten).
#[derive(Debug, Clone, PartialEq)]
pub struct ChartStyleMenuLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    scale: f64,
    metrics: TextMetrics,
    /// Zeilen in der Reihenfolge von [`ChartStyle::ALL`].
    rows: Vec<(UiBox, ChartStyle)>,
    /// Aktive Art (mit Haken).
    current: ChartStyle,
    pad: i64,
    /// Abstand des Namens und der Beschreibung vom linken Rand.
    name_x: i64,
    desc_x: i64,
    /// Mit Beschreibungen (sonst zu schmal).
    with_desc: bool,
    header_h: i64,
}

impl ChartStyleMenuLayout {
    /// Menü unter `anchor` (dem Feld der Kopfleiste), rechtsbündig; `None`,
    /// wenn es nicht ins Fenster passt.
    pub fn new(
        anchor: UiBox,
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        current: ChartStyle,
    ) -> Option<ChartStyleMenuLayout> {
        let scale = normalize_scale(scale);
        let px = |n: f64| (n * scale).round() as i64;
        let pad = px(12.0);
        let pad_y = px(if f64::from(win_h) >= 260.0 * scale {
            8.0
        } else {
            PAD_Y_LOGICAL
        });
        let row_h = i64::from(metrics.box_height(scale)) + 2 * pad_y;
        let sep = scale.round().max(1.0) as i64;
        let widest = |f: fn(ChartStyle) -> &'static str| {
            ChartStyle::ALL
                .iter()
                .map(|&s| ui_width(f(s), Face::Body, metrics, scale))
                .max()
                .unwrap_or(0)
        };
        let name_x = pad + px(16.0 + 10.0);
        let name_w = widest(ChartStyle::label);
        let desc_x = name_x + name_w + px(16.0);
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        // Rechts Platz für den Haken.
        let width_with = |desc: bool| {
            let end = if desc {
                desc_x + widest(description)
            } else {
                name_x + name_w
            };
            end + px(11.0 + 12.0) + pad
        };
        // In schmalen Fenstern ohne Beschreibung.
        let with_desc = width_with(true) <= ww;
        let w = width_with(with_desc);
        let h = row_h + ChartStyle::ALL.len() as i64 * row_h + px(4.0);
        if w > ww || h > wh {
            return None;
        }
        let (ax, ay, aw, ah) = anchor;
        let margin = px(4.0);
        let mx = margin.min((ww - w).max(0) / 2);
        let my = margin.min((wh - h).max(0) / 2);
        let x0 = (ax + aw - w).clamp(mx, ww - w - mx);
        let y0 = (ay + ah + px(POPOVER_GAP_LOGICAL)).clamp(my, wh - h - my);
        let rows = ChartStyle::ALL
            .iter()
            .enumerate()
            .map(|(k, &s)| {
                let y = y0 + row_h + k as i64 * row_h;
                ((x0 + sep, y, w - 2 * sep, row_h), s)
            })
            .collect();
        Some(ChartStyleMenuLayout {
            x0,
            y0,
            width: w,
            height: h,
            scale,
            metrics,
            rows,
            current,
            pad,
            name_x,
            desc_x,
            with_desc,
            header_h: row_h,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    /// Art in der Zeile unter der Maus.
    pub fn hit(&self, x: f64, y: f64) -> Option<ChartStyleMenuHit> {
        self.rows
            .iter()
            .find(|((rx, ry, rw, rh), _)| {
                (*rx as f64..(rx + rw) as f64).contains(&x)
                    && (*ry as f64..(ry + rh) as f64).contains(&y)
            })
            .map(|&(_, s)| s)
    }
}

/// Zeichnet das Menü als eigene Ebene über alles Darunterliegende;
/// `hover`: Zeile unter der Maus.
pub fn chart_style_menu_scene(
    l: &ChartStyleMenuLayout,
    hover: Option<ChartStyleMenuHit>,
    scene: &mut Scene,
) {
    let scene = scene.layer();
    let s = l.scale;
    let box_h = i64::from(l.metrics.box_height(s));
    let clip = area(l.x0, l.y0, l.width, l.height);

    ui::popup(scene, (l.x0, l.y0, l.width, l.height), s);
    ui::text(
        scene,
        (l.x0 + l.pad, l.y0, l.width - 2 * l.pad, l.header_h),
        box_h,
        CHART_STYLE_TITLE,
        Face::Caption,
        TextStyle::Normal,
    );

    let strong = Ink::Drawing(DrawingColor::Gray);
    for &(row, style) in &l.rows {
        let (_, ry, _, rh) = row;
        let chosen = style == l.current;
        ui::menu_row(scene, row, s, chosen, hover == Some(style));
        let cy = ry as f64 + rh as f64 * 0.5;
        let at = ((l.x0 + l.pad) as f64 + 8.0 * s, cy);
        style_icon(
            scene,
            style,
            at,
            s,
            if chosen { strong } else { Ink::Icon },
            clip,
        );
        if chosen {
            // Haken rechts in der Zeile.
            let x = (l.x0 + l.width - l.pad) as f64;
            let corner = (x - 7.0 * s, cy + 4.0 * s);
            for (px, py) in [(x - 11.0 * s, cy), (x, cy - 4.0 * s)] {
                let width = (1.6 * s).max(1.0) as f32;
                push_ui_line(scene, px, py, corner.0, corner.1, width, strong, clip);
            }
        }
        ui::text(
            scene,
            (l.x0 + l.name_x, ry, l.desc_x - l.name_x, rh),
            box_h,
            style.label(),
            Face::Body,
            TextStyle::Strong,
        );
        if l.with_desc {
            ui::text(
                scene,
                (l.x0 + l.desc_x, ry, l.width - l.desc_x - l.pad, rh),
                box_h,
                description(style),
                Face::Body,
                TextStyle::Normal,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 16.0,
    };

    #[test]
    fn rows_hit_their_style_and_the_menu_stays_in_the_window() {
        let l =
            ChartStyleMenuLayout::new((800, 4, 100, 24), 1200, 800, 1.0, METRICS, ChartStyle::Area)
                .expect("passt");
        assert_eq!(l.rows.len(), ChartStyle::ALL.len());
        // Rechtsbündig am Feld, unter der Kopfleiste, ganz im Fenster.
        assert_eq!(l.x0 + l.width, 900);
        assert!(l.y0 >= 28 && l.y0 + l.height <= 800);
        for (k, &((x, y, w, h), s)) in l.rows.iter().enumerate() {
            assert_eq!(s, ChartStyle::ALL[k]);
            assert_eq!(l.hit((x + w / 2) as f64, (y + h / 2) as f64), Some(s));
        }
        // Überschrift und Rand treffen keine Zeile.
        assert_eq!(l.hit(l.x0 as f64 + 2.0, l.y0 as f64 + 2.0), None);
        assert!(l.contains(l.x0 as f64, l.y0 as f64));
        assert!(!l.contains((l.x0 + l.width) as f64, l.y0 as f64));
        assert!(l.with_desc);
    }

    #[test]
    fn the_scene_is_a_layer_with_a_check_on_the_active_style() {
        let l =
            ChartStyleMenuLayout::new((300, 4, 100, 24), 1200, 800, 2.0, METRICS, ChartStyle::Bars)
                .unwrap();
        let mut scene = Scene::default();
        chart_style_menu_scene(&l, Some(ChartStyle::Line), &mut scene);
        // Alles in einer Ebene über der Szene.
        assert!(scene.labels.is_empty() && scene.overlays.is_empty());
        assert_eq!(scene.layers.len(), 1);
        let menu = &scene.layers[0];
        let texts: Vec<&str> = menu.labels.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts[0], CHART_STYLE_TITLE);
        for s in ChartStyle::ALL {
            assert!(texts.contains(&s.label()), "{s:?}");
            assert!(texts.contains(&description(s)), "{s:?}");
        }
        // Jede Zeile beginnt mit ihrem Symbol; nur die aktive ist grau
        // hinterlegt und trägt rechts einen Haken (zwei Striche).
        let strokes = |k: usize, right: bool| {
            let ((rx, ry, rw, rh), _) = l.rows[k];
            let middle = (rx + rw / 2) as f32;
            menu.ui_strokes
                .iter()
                .filter(|s| (ry as f32..(ry + rh) as f32).contains(&s.y0))
                .filter(|s| (s.x0 > middle) == right)
                .count()
        };
        for (k, s) in ChartStyle::ALL.into_iter().enumerate() {
            assert!(strokes(k, false) > 0, "{s:?}");
            let check = if s == ChartStyle::Bars { 2 } else { 0 };
            assert_eq!(strokes(k, true), check, "{s:?}");
        }
        let backs: Vec<i64> = menu
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::ActiveCell)
            .map(|o| i64::from(o.y))
            .collect();
        assert_eq!(backs, [l.rows[1].0.1 + 2]);
        let ((hx, hy, hw, hh), _) = l.rows[2];
        let hovered = menu
            .overlays
            .iter()
            .find(|o| o.ink == Ink::HoverBack)
            .unwrap();
        assert_eq!(
            (
                i64::from(hovered.x),
                i64::from(hovered.y),
                i64::from(hovered.w),
                i64::from(hovered.h)
            ),
            ui::inset((hx, hy, hw, hh), 8, 2)
        );
        // Die Rundung lässt die Ecke frei, der Innenbereich ist deckend.
        assert!(!scene.layer_covers(l.x0 as i32, l.y0 as i32, 1, 1));
        assert!(scene.layer_covers(l.x0 as i32 + 8, l.y0 as i32 + 8, 20, 10));
    }

    #[test]
    fn narrow_windows_drop_descriptions_and_tiny_ones_get_no_menu() {
        let wide =
            ChartStyleMenuLayout::new((100, 4, 80, 24), 1200, 600, 1.0, METRICS, ChartStyle::Line)
                .unwrap();
        let narrow =
            ChartStyleMenuLayout::new((100, 4, 80, 24), 150, 600, 1.0, METRICS, ChartStyle::Line)
                .unwrap();
        assert!(wide.with_desc && !narrow.with_desc);
        assert!(narrow.width <= 150 && narrow.x0 >= 0);
        let mut scene = Scene::default();
        chart_style_menu_scene(&narrow, None, &mut scene);
        assert!(
            scene.layers[0]
                .labels
                .iter()
                .all(|t| t.text != description(ChartStyle::Line))
        );
        assert!(
            ChartStyleMenuLayout::new((0, 0, 50, 20), 200, 100, 1.0, METRICS, ChartStyle::Line)
                .is_none()
        );
    }
}
