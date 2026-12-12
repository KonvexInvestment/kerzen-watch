//! Menü der Darstellung unter ihrem Feld in der Kopfleiste
//! ([`crate::topbar`]): je Art aus [`ChartStyle::ALL`] eine Zeile mit
//! Haken bei der aktiven, Namen und kurzer Beschreibung. Ein Klick wählt die
//! Art für die aktive Zelle; das Menü schließt dann.
//!
//! ```text
//! ┌────────────────────────────────────────────────┐
//! │ Darstellung                                    │
//! ├────────────────────────────────────────────────┤
//! │ ✓ Kerzen       Körper und Docht                │
//! │   Balken       Eröffnung links, Schluss rechts │
//! │   Linie        Schlusskurse                    │
//! │   Fläche       Schlusskurse, gefüllt           │
//! │   Heikin-Ashi  Geglättete Kerzen               │
//! └────────────────────────────────────────────────┘
//! ```

use crate::chart::PAD_Y_LOGICAL;
use crate::chart_style::ChartStyle;
use crate::geometry::{Ink, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::{UiBox, area, overlay, push_ui_line};
use crate::{Face, ui};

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
    /// Abstand des Namens und der Beschreibung vom linken Rand.
    name_x: i64,
    desc_x: i64,
    /// Mit Beschreibungen (sonst zu schmal).
    with_desc: bool,
    row_pad: i64,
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
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let pad = (10.0 * scale).round() as i64;
        let pad_y = (if f64::from(win_h) >= 260.0 * scale {
            9.0
        } else {
            PAD_Y_LOGICAL
        } * scale)
            .round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let row_h = box_h + 2 * pad_y;
        let check_w = (18.0 * scale).round() as i64;
        let col_gap = (14.0 * scale).round() as i64;
        let sep = scale.round().max(1.0) as i64;
        let widest = |f: fn(ChartStyle) -> &'static str| {
            ChartStyle::ALL
                .iter()
                .map(|&s| text_w(f(s)))
                .max()
                .unwrap_or(0)
        };
        let name_w = widest(ChartStyle::label);
        let desc_w = widest(description);
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let width_with = |desc: bool| {
            let rows_w = check_w + name_w + if desc { col_gap + desc_w } else { 0 };
            rows_w.max(text_w(CHART_STYLE_TITLE)) + 2 * pad
        };
        // In schmalen Fenstern ohne Beschreibung.
        let with_desc = width_with(true) <= ww;
        let w = width_with(with_desc);
        let header_h = row_h;
        let h = header_h + sep + ChartStyle::ALL.len() as i64 * row_h + pad_y;
        if w > ww || h > wh {
            return None;
        }
        let (ax, ay, aw, ah) = anchor;
        let margin = (4.0 * scale).round() as i64;
        let mx = margin.min((ww - w).max(0) / 2);
        let my = margin.min((wh - h).max(0) / 2);
        let x0 = (ax + aw - w).clamp(mx, ww - w - mx);
        let y0 = (ay + ah + (4.0 * scale).round() as i64).clamp(my, wh - h - my);
        let top = y0 + header_h + sep;
        let rows = ChartStyle::ALL
            .iter()
            .enumerate()
            .map(|(k, &s)| ((x0 + sep, top + k as i64 * row_h, w - 2 * sep, row_h), s))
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
            name_x: pad + check_w,
            desc_x: pad + check_w + name_w + col_gap,
            with_desc,
            row_pad: pad_y,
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
    let sep = l.scale.round().max(1.0) as i64;
    let pad = (10.0 * l.scale).round() as i64;
    let pad_y = l.row_pad;
    let box_h = i64::from(l.metrics.box_height(l.scale));
    let header_h = box_h + 2 * pad_y;
    let clip = area(l.x0, l.y0, l.width, l.height);

    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);
    scene
        .overlays
        .extend(overlay(l.x0, l.y0 + header_h, l.width, sep, Ink::Axis));
    ui::text(
        scene,
        (l.x0 + pad, l.y0, l.width - 2 * pad, header_h),
        box_h,
        CHART_STYLE_TITLE,
        Face::Title,
        TextStyle::Strong,
    );

    let stroke = (1.6 * l.scale).max(1.0) as f32;
    for &((rx, ry, rw, rh), style) in &l.rows {
        let chosen = style == l.current;
        ui::menu_row(
            scene,
            (rx, ry, rw, rh),
            l.scale,
            chosen,
            hover == Some(style),
        );
        if chosen {
            // Haken links in der Zeile.
            let cx = (l.x0 + pad) as f64;
            let cy = ry as f64 + rh as f64 * 0.5;
            let s = l.scale;
            push_ui_line(
                scene,
                cx,
                cy,
                cx + 3.5 * s,
                cy + 3.5 * s,
                stroke,
                Ink::Accent,
                clip,
            );
            push_ui_line(
                scene,
                cx + 3.5 * s,
                cy + 3.5 * s,
                cx + 10.0 * s,
                cy - 4.0 * s,
                stroke,
                Ink::Accent,
                clip,
            );
        }
        let name_style = if chosen {
            TextStyle::Crosshair
        } else {
            TextStyle::Strong
        };
        ui::text(
            scene,
            (l.x0 + l.name_x, ry, l.desc_x - l.name_x, rh),
            box_h,
            style.label(),
            Face::Body,
            name_style,
        );
        if l.with_desc {
            ui::text(
                scene,
                (l.x0 + l.desc_x, ry, l.width - l.desc_x - pad / 2, rh),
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
        // Der Name der aktiven Art ist betont, ein Haken (zwei Striche) steht
        // in ihrer Zeile, die überfahrene Zeile ist hinterlegt.
        let active = menu.labels.iter().find(|t| t.text == "Balken").unwrap();
        assert_eq!(active.style, TextStyle::Crosshair);
        assert_eq!(menu.ui_strokes.len(), 2);
        let ((_, ry, _, rh), _) = l.rows[1];
        assert!(
            menu.ui_strokes
                .iter()
                .all(|k| (ry as f32..(ry + rh) as f32).contains(&k.y0))
        );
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
