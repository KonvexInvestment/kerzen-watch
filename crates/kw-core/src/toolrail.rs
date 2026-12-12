//! Werkzeugleiste links im Fenster (Zeichentools und Zeichen-Schalter)
//! sowie schwebende Tooltips für alle Chrom-Leisten.
//!
//! ```text
//! ┌────┐
//! │ +  │ ← Fadenkreuz / Auswahl
//! ├────┤
//! │ ╱  │ ← Trendlinie
//! │ ↗  │ ← Strahl
//! │ ─  │ ← Horizontale Linie
//! │ │  │ ← Vertikale Linie
//! ├────┤
//! │ □  │ ← Rechteck / Zone
//! │ ═  │ ← Parallelkanal
//! │ F  │ ← Fibonacci-Retracement
//! │ 📏 │ ← Messen
//! ├────┤
//! │ U  │ ← Magnet (OHLC)
//! │ 🔒 │ ← Zeichenmodus halten
//! │ 👁 │ ← Zeichnungen ausblenden
//! │ 🗑 │ ← Löschen
//! └────┘
//! ```
//!
//! Alle Symbole werden aus Vektor-Linien (`Scene::ui_strokes`) und kleinen
//! Rechtecken zusammengesetzt, sodass sie bei jeder DPI-Skalierung scharf sind
//! und keine fehlenden Schrift-Glyphen brauchen.

use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::drawings::DrawTool;
use crate::geometry::{DrawingColor, Ink, Label, Overlay, Scene, Stroke, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::view::PlotRect;
use crate::{Face, ui};

/// Breite der Werkzeugleiste links in logischen Pixeln.
pub const RAIL_WIDTH_LOGICAL: f64 = 38.0;
/// Seitenlänge einer Schaltfläche in logischen Pixeln.
const BUTTON_LOGICAL: f64 = 30.0;
/// Abstand zwischen Schaltflächen in logischen Pixeln.
const GAP_LOGICAL: f64 = 3.0;
/// Höhe eines Gruppentrenners in logischen Pixeln.
const DIVIDER_LOGICAL: f64 = 9.0;

/// Eintrag in der Werkzeugleiste links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailHit {
    Tool(DrawTool),
    ToggleMagnet,
    ToggleStay,
    ToggleHidden,
    Delete,
    /// Blättert die Werkzeugleiste in sehr niedrigen Fenstern nach oben/unten.
    ScrollUp,
    ScrollDown,
}

/// Laufender Zustand der Werkzeugleiste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RailState {
    pub active: DrawTool,
    pub magnet: bool,
    pub stay_in_tool: bool,
    pub hidden: bool,
    pub has_selection: bool,
    pub has_drawings: bool,
}

/// Knopf-Rechteck `(x, y, w, h, hit)` in der Werkzeugleiste.
type RailButton = (i64, i64, i64, i64, RailHit);

/// Lage der Werkzeugleiste links im Fenster (physische Pixel).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRailLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    pub scale: f64,
    captions: bool,
    /// Tatsächlicher Start-Index (0 = ganz oben), für Blättern in niedrigen Fenstern.
    pub first: usize,
    /// Höchster sinnvoller Start-Index (0, wenn alle Werkzeuge ohne Blättern passen).
    pub max_first: usize,
    /// `(x, y, w, h, hit)` je sichtbarer Schaltfläche.
    buttons: Vec<(i64, i64, i64, i64, RailHit)>,
    /// y-Koordinaten der horizontalen Gruppentrenner.
    dividers: Vec<i64>,
}

/// Breite der Werkzeugleiste in logischen Pixeln.
pub fn toolrail_width_logical() -> f64 {
    RAIL_WIDTH_LOGICAL
}

/// Höhe der kleinen Scroll-Knöpfe (nur bei sehr niedrigen Fenstern).
const SCROLL_BTN_LOGICAL: f64 = 14.0;

impl ToolRailLayout {
    /// Baut die Werkzeugleiste links unterhalb von `top_y` bis `win_height`.
    /// `None`, wenn Breite oder Höhe nicht reichen.
    pub fn new(win_width: u32, win_height: u32, top_y: i64, scale: f64) -> Option<ToolRailLayout> {
        ToolRailLayout::with_scroll(win_width, win_height, top_y, scale, 0)
    }

    /// Wie [`Self::new`], mit Start-Werkzeug `scroll` für sehr niedrige Fenster
    /// (z. B. 240 px Mindesthöhe), sodass auch Magnet, Ausblenden und Löschen
    /// immer erreichbar bleiben.
    pub fn with_scroll(
        win_width: u32,
        win_height: u32,
        top_y: i64,
        scale: f64,
        scroll: usize,
    ) -> Option<ToolRailLayout> {
        Self::fitting(
            win_width,
            win_height,
            top_y,
            scale,
            scroll,
            i64::from(win_width),
        )
    }

    /// Die Werkzeugnamen weichen, wenn ein Raster oder eine sichtbare
    /// Watchlist den Platz brauchen. max_width ist in physischen Pixeln.
    pub fn fitting(
        win_width: u32,
        win_height: u32,
        top_y: i64,
        scale: f64,
        scroll: usize,
        max_width: i64,
    ) -> Option<Self> {
        let scale = normalize_scale(scale);
        let h = i64::from(win_height) - top_y;
        const LABELED_WIDTH: f64 = 74.0;
        let captions = max_width >= (LABELED_WIDTH * scale).round() as i64
            && f64::from(win_width) >= 1040.0 * scale
            && h as f64 >= 622.0 * scale;
        let w = ((if captions {
            LABELED_WIDTH
        } else {
            RAIL_WIDTH_LOGICAL
        }) * scale)
            .round()
            .max(1.0) as i64;
        if w > max_width || w >= i64::from(win_width) || h <= 0 {
            return None;
        }
        let btn = (BUTTON_LOGICAL * scale).round().max(16.0) as i64;
        let gap = (GAP_LOGICAL * scale).round().max(1.0) as i64;
        let div = (DIVIDER_LOGICAL * scale).round().max(5.0) as i64;
        let margin_top = (8.0 * scale).round().max(2.0) as i64;
        let button_width = if captions {
            w - (8.0 * scale).round() as i64
        } else {
            btn
        };
        let bx = (w - 1 - button_width).max(0) / 2;

        #[derive(Clone, Copy)]
        enum Entry {
            Hit(RailHit),
            Div,
        }
        let plan = [
            Entry::Hit(RailHit::Tool(DrawTool::Crosshair)),
            Entry::Div,
            Entry::Hit(RailHit::Tool(DrawTool::Trendline)),
            Entry::Hit(RailHit::Tool(DrawTool::Ray)),
            Entry::Hit(RailHit::Tool(DrawTool::HorizontalLine)),
            Entry::Hit(RailHit::Tool(DrawTool::VerticalLine)),
            Entry::Div,
            Entry::Hit(RailHit::Tool(DrawTool::Rectangle)),
            Entry::Hit(RailHit::Tool(DrawTool::Channel)),
            Entry::Hit(RailHit::Tool(DrawTool::FibRetracement)),
            Entry::Hit(RailHit::Tool(DrawTool::Measure)),
            Entry::Div,
            Entry::Hit(RailHit::ToggleMagnet),
            Entry::Hit(RailHit::ToggleStay),
            Entry::Hit(RailHit::ToggleHidden),
            Entry::Hit(RailHit::Delete),
        ];

        let total_buttons = plan.iter().filter(|e| matches!(e, Entry::Hit(_))).count();
        // In der breiten Leiste bleiben alle Namen ohne Blättern sichtbar.
        let count = total_buttons as i64;
        let available = h - 2 * margin_top - 3 * div - (count - 1) * gap;
        let btn = if captions {
            (available / count).min((51.0 * scale).round() as i64)
        } else {
            btn
        };
        let layout_from =
            |start_btn: usize, y_start: i64, y_end: i64| -> (Vec<RailButton>, Vec<i64>, usize) {
                let mut buttons = Vec::with_capacity(total_buttons);
                let mut dividers = Vec::with_capacity(3);
                let mut y = y_start;
                let mut seen = 0usize;
                for entry in plan {
                    match entry {
                        Entry::Hit(hit) => {
                            if seen < start_btn {
                                seen += 1;
                                continue;
                            }
                            if y + btn > y_end {
                                break;
                            }
                            buttons.push((bx, y, button_width, btn, hit));
                            y += btn + gap;
                            seen += 1;
                        }
                        Entry::Div => {
                            if seen <= start_btn || buttons.is_empty() {
                                continue;
                            }
                            if y + div + btn > y_end {
                                break;
                            }
                            dividers.push(y + (div - gap) / 2);
                            y += div;
                        }
                    }
                }
                let shown = buttons.len();
                (buttons, dividers, shown)
            };

        let full_top = top_y + margin_top;
        let full_bottom = top_y + h - margin_top;
        let (all_btns, all_divs, all_shown) = layout_from(0, full_top, full_bottom);
        if all_shown >= total_buttons {
            return Some(ToolRailLayout {
                x0: 0,
                y0: top_y,
                width: w,
                height: h,
                scale,
                captions,
                first: 0,
                max_first: 0,
                buttons: all_btns,
                dividers: all_divs,
            });
        }

        let arrow_h = (SCROLL_BTN_LOGICAL * scale).round().max(10.0) as i64;
        let inner_top = top_y + arrow_h + gap;
        let inner_bottom = top_y + h - arrow_h - gap;
        let (buttons, dividers, first, max_first) = if inner_bottom - inner_top >= btn {
            let mut max_first = total_buttons.saturating_sub(1);
            for start in (0..total_buttons).rev() {
                let (_, _, shown) = layout_from(start, inner_top, inner_bottom);
                if start + shown >= total_buttons {
                    max_first = start;
                } else {
                    break;
                }
            }
            let first = scroll.min(max_first);
            let (mut b, d, shown) = layout_from(first, inner_top, inner_bottom);
            if first > 0 {
                b.push((
                    bx,
                    top_y + (2.0 * scale).round() as i64,
                    btn,
                    arrow_h,
                    RailHit::ScrollUp,
                ));
            }
            if first + shown < total_buttons {
                b.push((
                    bx,
                    top_y + h - arrow_h - (2.0 * scale).round() as i64,
                    btn,
                    arrow_h,
                    RailHit::ScrollDown,
                ));
            }
            (b, d, first, max_first)
        } else {
            (all_btns, all_divs, 0, 0)
        };

        Some(ToolRailLayout {
            x0: 0,
            y0: top_y,
            width: w,
            height: h,
            scale,
            captions,
            first,
            max_first,
            buttons,
            dividers,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<RailHit> {
        self.buttons
            .iter()
            .find(|&&(bx, by, bw, bh, _)| {
                (bx as f64..(bx + bw) as f64).contains(&x)
                    && (by as f64..(by + bh) as f64).contains(&y)
            })
            .map(|&(.., hit)| hit)
    }

    /// Rechteck `(x, y, w, h)` und Tooltip-Text für den Knopf unter `(x, y)`.
    pub fn tooltip_at(
        &self,
        x: f64,
        y: f64,
        state: RailState,
    ) -> Option<((i64, i64, i64, i64), String)> {
        let &(bx, by, bw, bh, hit) = self.buttons.iter().find(|&&(bx, by, bw, bh, _)| {
            (bx as f64..(bx + bw) as f64).contains(&x) && (by as f64..(by + bh) as f64).contains(&y)
        })?;
        let text = match hit {
            RailHit::Tool(t) => t.tooltip().to_owned(),
            RailHit::ToggleMagnet => format!(
                "Magnet: an Kerzen-OHLC einrasten ({})",
                if state.magnet { "ein" } else { "aus" }
            ),
            RailHit::ToggleStay => format!(
                "Zeichenmodus halten ({})",
                if state.stay_in_tool { "ein" } else { "aus" }
            ),
            RailHit::ToggleHidden => {
                if state.hidden {
                    "Zeichnungen einblenden".into()
                } else {
                    "Zeichnungen ausblenden".into()
                }
            }
            RailHit::Delete => {
                if state.has_selection {
                    "Markierte Zeichnung löschen (Entf)".into()
                } else if state.has_drawings {
                    "Alle Zeichnungen dieses Charts löschen".into()
                } else {
                    "Zeichnungen löschen".into()
                }
            }
            RailHit::ScrollUp => "Werkzeuge nach oben blättern".into(),
            RailHit::ScrollDown => "Weitere Werkzeuge anzeigen".into(),
        };
        Some(((bx, by, bw, bh), text))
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

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

/// Zeichnet die Werkzeugleiste links in `scene`.
pub fn toolrail_scene(
    l: &ToolRailLayout,
    state: RailState,
    hover: Option<RailHit>,
    scene: &mut Scene,
) {
    let sep = l.scale.round().max(1.0) as i64;
    let clip = area(l.x0, l.y0, l.width, l.height);
    scene
        .overlays
        .extend(overlay(l.x0, l.y0, l.width, l.height, Ink::PanelBack));
    scene.overlays.extend(overlay(
        l.x0 + l.width - sep,
        l.y0,
        sep,
        l.height,
        Ink::Axis,
    ));

    let div_pad = (7.0 * l.scale).round() as i64;
    for &dy in &l.dividers {
        scene.overlays.extend(overlay(
            l.x0 + div_pad,
            dy,
            (l.width - sep - 2 * div_pad).max(1),
            sep,
            Ink::Axis,
        ));
    }

    for &(bx, by, bw, bh, hit) in &l.buttons {
        let active = match hit {
            RailHit::Tool(t) => state.active == t,
            RailHit::ToggleMagnet => state.magnet,
            RailHit::ToggleStay => state.stay_in_tool,
            RailHit::ToggleHidden => state.hidden,
            RailHit::Delete | RailHit::ScrollUp | RailHit::ScrollDown => false,
        };
        let is_hover = hover == Some(hit);
        if active || is_hover {
            ui::surface(
                scene,
                (bx, by, bw, bh),
                l.scale,
                9.0,
                if active {
                    Ink::ActiveCell
                } else {
                    Ink::HoverBack
                },
            );
        }
        let ink = match hit {
            RailHit::Delete if is_hover && (state.has_selection || state.has_drawings) => {
                Ink::Drawing(DrawingColor::Red)
            }
            RailHit::Delete if !state.has_selection && !state.has_drawings => Ink::Axis,
            _ if active => Ink::Accent,
            _ if is_hover => Ink::Drawing(DrawingColor::Gray),
            _ => Ink::Icon,
        };
        let offset = if l.captions {
            (15.0 * l.scale).round() as i64
        } else {
            0
        };
        draw_rail_icon(
            scene,
            (bx, by, bw, bh - offset),
            hit,
            state,
            ink,
            l.scale,
            clip,
        );
        if l.captions {
            let name = match hit {
                RailHit::Tool(t) => match t {
                    DrawTool::Crosshair => "Auswahl",
                    DrawTool::Trendline => "Trendlinie",
                    DrawTool::Ray => "Strahl",
                    DrawTool::HorizontalLine => "Horizontal",
                    DrawTool::VerticalLine => "Vertikal",
                    DrawTool::Rectangle => "Rechteck",
                    DrawTool::Channel => "Kanal",
                    DrawTool::FibRetracement => "Fibonacci",
                    DrawTool::Measure => "Messen",
                },
                RailHit::ToggleMagnet => "Magnet",
                RailHit::ToggleStay => "Fixieren",
                RailHit::ToggleHidden => {
                    if state.hidden {
                        "Einblenden"
                    } else {
                        "Ausblenden"
                    }
                }
                RailHit::Delete => "Löschen",
                RailHit::ScrollUp | RailHit::ScrollDown => continue,
            };
            let style = match ink {
                Ink::Accent => TextStyle::Accent,
                Ink::Drawing(DrawingColor::Red) => TextStyle::Down,
                Ink::Drawing(_) => TextStyle::Strong,
                _ => TextStyle::Normal,
            };
            let line = (16.0 * l.scale).round() as i64;
            ui::text(
                scene,
                (
                    bx,
                    by + bh - line - (3.0 * l.scale).round() as i64,
                    bw,
                    line,
                ),
                line,
                name,
                Face::Tool,
                style,
            );
        }
    }
}

struct IconPen<'a> {
    strokes: &'a mut Vec<Stroke>,
    cx: f64,
    cy: f64,
    u: f64,
    scale: f64,
    ink: Ink,
    clip: PlotRect,
    dot_w: f32,
}

impl IconPen<'_> {
    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, w: f32, dashed: bool) {
        let (dash, gap) = if dashed {
            ((2.6 * self.scale) as f32, (2.2 * self.scale) as f32)
        } else {
            (0.0, 0.0)
        };
        self.strokes.push(Stroke {
            x0: (self.cx + x0 * self.u) as f32,
            y0: (self.cy + y0 * self.u) as f32,
            x1: (self.cx + x1 * self.u) as f32,
            y1: (self.cy + y1 * self.u) as f32,
            width: w,
            dash,
            gap,
            ink: self.ink,
            alpha: 255,
            clip: self.clip,
        });
    }

    fn dot(&mut self, x: f64, y: f64) {
        let px = (self.cx + x * self.u) as f32;
        let py = (self.cy + y * self.u) as f32;
        self.strokes.push(Stroke {
            x0: px,
            y0: py,
            x1: px,
            y1: py,
            width: self.dot_w,
            dash: 0.0,
            gap: 0.0,
            ink: self.ink,
            alpha: 255,
            clip: self.clip,
        });
    }
}

/// Zeichnet ein scharfes Vektor-Symbol im Rechteck `(bx, by, bw, bh)`.
fn draw_rail_icon(
    scene: &mut Scene,
    (bx, by, bw, bh): (i64, i64, i64, i64),
    hit: RailHit,
    state: RailState,
    ink: Ink,
    scale: f64,
    clip: PlotRect,
) {
    let sw = (1.5 * scale).max(1.0) as f32;
    let thin = (1.15 * scale).max(1.0) as f32;
    let mut pen = IconPen {
        strokes: &mut scene.ui_strokes,
        cx: bx as f64 + bw as f64 * 0.5,
        cy: by as f64 + bh as f64 * 0.5,
        u: scale,
        scale,
        ink,
        clip,
        dot_w: (3.4 * scale).max(2.5) as f32,
    };

    match hit {
        RailHit::Tool(DrawTool::Crosshair) => {
            pen.line(-8.0, 0.0, -2.5, 0.0, sw, false);
            pen.line(2.5, 0.0, 8.0, 0.0, sw, false);
            pen.line(0.0, -8.0, 0.0, -2.5, sw, false);
            pen.line(0.0, 2.5, 0.0, 8.0, sw, false);
        }
        RailHit::Tool(DrawTool::Trendline) => {
            pen.line(-7.0, 6.5, 7.0, -6.5, sw, false);
            pen.dot(-7.0, 6.5);
            pen.dot(7.0, -6.5);
        }
        RailHit::Tool(DrawTool::Ray) => {
            pen.line(-7.0, 6.5, 7.5, -6.5, sw, false);
            pen.dot(-7.0, 6.5);
            // Pfeilspitze rechts oben.
            pen.line(7.5, -6.5, 3.0, -6.5, sw, false);
            pen.line(7.5, -6.5, 7.5, -2.0, sw, false);
        }
        RailHit::Tool(DrawTool::HorizontalLine) => {
            pen.line(-8.5, 0.0, 8.5, 0.0, sw, false);
            pen.dot(0.0, 0.0);
        }
        RailHit::Tool(DrawTool::VerticalLine) => {
            pen.line(0.0, -8.5, 0.0, 8.5, sw, false);
            pen.dot(0.0, 0.0);
        }
        RailHit::Tool(DrawTool::Rectangle) => {
            pen.line(-7.5, -5.0, 7.5, -5.0, sw, false);
            pen.line(7.5, -5.0, 7.5, 5.0, sw, false);
            pen.line(7.5, 5.0, -7.5, 5.0, sw, false);
            pen.line(-7.5, 5.0, -7.5, -5.0, sw, false);
            pen.dot(-7.5, -5.0);
            pen.dot(7.5, 5.0);
        }
        RailHit::Tool(DrawTool::Channel) => {
            pen.line(-7.5, 2.5, 5.5, -7.5, sw, false);
            pen.line(-5.5, 7.5, 7.5, -2.5, sw, false);
            pen.line(-6.5, 5.0, 6.5, -5.0, thin, true);
            pen.dot(-7.5, 2.5);
            pen.dot(7.5, -2.5);
        }
        RailHit::Tool(DrawTool::FibRetracement) => {
            pen.line(-8.0, -6.5, 8.0, -6.5, sw, false);
            pen.line(-8.0, -2.0, 8.0, -2.0, thin, true);
            pen.line(-8.0, 2.0, 8.0, 2.0, sw, false);
            pen.line(-8.0, 6.5, 8.0, 6.5, sw, false);
        }
        RailHit::Tool(DrawTool::Measure) => {
            // Lineal mit Teilstrichen.
            pen.line(-7.5, 4.5, 4.5, -7.5, sw, false);
            pen.line(-4.0, 8.0, 8.0, -4.0, sw, false);
            pen.line(-7.5, 4.5, -4.0, 8.0, sw, false);
            pen.line(4.5, -7.5, 8.0, -4.0, sw, false);
            pen.line(-3.5, 0.5, -1.5, 2.5, thin, false);
            pen.line(-0.5, -2.5, 1.5, -0.5, thin, false);
            pen.line(2.5, -5.5, 4.5, -3.5, thin, false);
        }
        RailHit::ToggleMagnet => {
            // Hufeisen mit zwei farblich getrennten Polenden.
            for dir in [-1.0, 1.0] {
                for r in [3.0, 7.0] {
                    pen.line(dir * r, -1.0, dir * r, 6.0, sw, false);
                    for i in 0..8 {
                        let angle = |k: i32| std::f64::consts::FRAC_PI_2 * f64::from(k) / 8.0;
                        let (a, b) = (angle(i), angle(i + 1));
                        pen.line(
                            dir * r * a.cos(),
                            -1.0 - r * a.sin(),
                            dir * r * b.cos(),
                            -1.0 - r * b.sin(),
                            sw,
                            false,
                        );
                    }
                }
                for dy in [2.0, 6.0] {
                    pen.line(dir * 3.0, dy, dir * 7.0, dy, sw, false);
                }
            }
        }
        RailHit::ToggleStay => {
            // Schloss / Zeichenmodus-Fixierung.
            pen.line(-5.5, -1.0, 5.5, -1.0, sw, false);
            pen.line(5.5, -1.0, 5.5, 7.0, sw, false);
            pen.line(5.5, 7.0, -5.5, 7.0, sw, false);
            pen.line(-5.5, 7.0, -5.5, -1.0, sw, false);
            pen.line(-3.2, -1.0, -3.2, -4.5, sw, false);
            pen.line(-3.2, -4.5, -1.5, -6.5, sw, false);
            pen.line(-1.5, -6.5, 1.5, -6.5, sw, false);
            pen.line(1.5, -6.5, 3.2, -4.5, sw, false);
            pen.line(3.2, -4.5, 3.2, -1.0, sw, false);
            pen.dot(0.0, 3.0);
        }
        RailHit::ToggleHidden => {
            for sign in [-1.0, 1.0] {
                let arc = |x: f64| sign * 5.5 * (1.0 - (x / 8.0).powi(2));
                for k in -8..8 {
                    let x = f64::from(k);
                    pen.line(x, arc(x), x + 1.0, arc(x + 1.0), sw, false);
                }
            }
            pen.dot(0.0, 0.0);
            if state.hidden {
                pen.line(-7.0, 6.5, 7.0, -6.5, sw, false);
            }
        }
        RailHit::Delete => {
            // Papierkorb.
            pen.line(-6.5, -4.5, 6.5, -4.5, sw, false);
            pen.line(-2.5, -4.5, -2.5, -7.0, sw, false);
            pen.line(-2.5, -7.0, 2.5, -7.0, sw, false);
            pen.line(2.5, -7.0, 2.5, -4.5, sw, false);
            pen.line(-5.0, -4.5, -4.0, 7.0, sw, false);
            pen.line(-4.0, 7.0, 4.0, 7.0, sw, false);
            pen.line(4.0, 7.0, 5.0, -4.5, sw, false);
            pen.line(-1.8, -1.5, -1.5, 4.5, thin, false);
            pen.line(1.8, -1.5, 1.5, 4.5, thin, false);
        }
        RailHit::ScrollUp => {
            pen.line(-4.5, 2.0, 0.0, -2.5, sw, false);
            pen.line(0.0, -2.5, 4.5, 2.0, sw, false);
        }
        RailHit::ScrollDown => {
            pen.line(-4.5, -2.0, 0.0, 2.5, sw, false);
            pen.line(0.0, 2.5, 4.5, -2.0, sw, false);
        }
    }
}

/// Wo ein schwebender Tooltip relativ zu seinem Auslöser steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipSide {
    /// Rechts neben dem Knopf (Werkzeugleiste links).
    Right,
    /// Unter dem Knopf (Kopfleiste oder Kontextleiste).
    Below,
    /// Über dem Knopf (z. B. Schaltfläche „Auto“ am unteren Rand).
    Above,
}

/// Zeichnet einen schwebenden Tooltip zu `anchor` (`(x, y, w, h)` physisch)
/// innerhalb von `win_w × win_h` und verdeckt darunterliegenden Text.
#[allow(clippy::too_many_arguments)]
pub fn tooltip_scene(
    anchor: (i64, i64, i64, i64),
    text: &str,
    side: TooltipSide,
    win_w: u32,
    win_h: u32,
    scale: f64,
    metrics: TextMetrics,
    scene: &mut Scene,
) {
    if text.is_empty() || win_w == 0 || win_h == 0 {
        return;
    }
    let scale = normalize_scale(scale);
    let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
    let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
    let box_h = i64::from(metrics.box_height(scale));
    let w = i64::from(metrics.box_width(text, scale)) + 2 * pad_x;
    let h = box_h + 2 * pad_y;
    let gap = (6.0 * scale).round().max(2.0) as i64;
    let (ww, wh) = (i64::from(win_w), i64::from(win_h));
    if w > ww || h > wh {
        return;
    }
    let (ax, ay, aw, ah) = anchor;
    let (mut x0, mut y0) = match side {
        TooltipSide::Right => (ax + aw + gap, ay + (ah - h) / 2),
        TooltipSide::Below => (ax + (aw - w) / 2, ay + ah + gap),
        TooltipSide::Above => (ax + (aw - w) / 2, ay - h - gap),
    };
    let margin = (4.0 * scale).round() as i64;
    let mx = margin.min((ww - w).max(0) / 2);
    let my = margin.min((wh - h).max(0) / 2);
    x0 = x0.clamp(mx, ww - w - mx);
    y0 = y0.clamp(my, wh - h - my);

    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    ui::outlined(
        scene,
        (x0, y0, w, h),
        scale,
        7.0,
        Ink::HoverBack,
        Ink::LabelBack,
    );
    if let (Ok(left), Ok(top)) = (i32::try_from(x0 + pad_x), i32::try_from(y0 + pad_y)) {
        scene.labels.push(Label {
            face: Face::Button,
            text: text.to_owned(),
            left,
            top,
            style: TextStyle::Strong,
            clip: area(x0, y0, w, h),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    #[test]
    fn rail_lays_out_all_tools_and_controls() {
        let l = ToolRailLayout::new(1200, 700, 32, 1.0).unwrap();
        assert_eq!(l.width, 74);
        assert_eq!(l.y0, 32);
        assert_eq!(l.buttons.len(), 13);
        let first = l.buttons[0];
        assert_eq!(
            l.hit(first.0 as f64 + 5.0, first.1 as f64 + 5.0),
            Some(RailHit::Tool(DrawTool::Crosshair))
        );
        assert_eq!(l.hit(74.0, first.1 as f64 + 5.0), None);
        assert!(
            l.tooltip_at(
                first.0 as f64 + 5.0,
                first.1 as f64 + 5.0,
                RailState::default()
            )
            .is_some()
        );

        let mut scene = Scene::default();
        toolrail_scene(
            &l,
            RailState {
                active: DrawTool::Trendline,
                magnet: true,
                ..RailState::default()
            },
            Some(RailHit::Tool(DrawTool::Ray)),
            &mut scene,
        );
        assert!(!scene.ui_strokes.is_empty());
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::ActiveCell && o.radius > 0)
        );
        assert_eq!(scene.labels.len(), 13);
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text == "Trendlinie" && l.style == TextStyle::Accent)
        );
    }

    #[test]
    fn labels_yield_to_charts_and_the_watchlist() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let (w, h, top) = ((1300.0 * s) as u32, (700.0 * s) as u32, (53.0 * s) as i64);
            let rail = ToolRailLayout::fitting(w, h, top, s, 0, (40.0 * s) as i64).unwrap();
            assert!(!rail.captions);
            assert_eq!(rail.buttons.len(), 13);
            let full = ToolRailLayout::new(w, h, top, s).unwrap();
            assert!(full.captions);
            assert_eq!(full.buttons.len(), 13);
            for (x, y, w, h, tool) in &full.buttons {
                assert_eq!(
                    full.hit((x + w / 2) as f64, (y + h / 2) as f64),
                    Some(*tool)
                );
            }
        }
    }

    #[test]
    fn small_window_scrolls_rail_to_reach_all_controls() {
        let l0 = ToolRailLayout::with_scroll(360, 272, 32, 1.0, 0).unwrap();
        assert!(l0.max_first > 0);
        assert!(l0.buttons.iter().any(|b| b.4 == RailHit::ScrollDown));
        let l_end = ToolRailLayout::with_scroll(360, 272, 32, 1.0, l0.max_first).unwrap();
        assert!(l_end.buttons.iter().any(|b| b.4 == RailHit::ToggleHidden));
        assert!(l_end.buttons.iter().any(|b| b.4 == RailHit::Delete));
        assert!(l_end.buttons.iter().any(|b| b.4 == RailHit::ScrollUp));
        for &(_, by, _, bh, _) in &l_end.buttons {
            assert!(by >= 32 && by + bh <= 272);
        }
        assert!(ToolRailLayout::new(30, 200, 32, 1.0).is_none());
        assert!(ToolRailLayout::new(400, 30, 32, 1.0).is_none());
    }

    #[test]
    fn tooltip_exact_fit_without_margin_does_not_panic() {
        let mut scene = Scene::default();
        tooltip_scene(
            (0, 0, 20, 20),
            "1234567890",
            TooltipSide::Below,
            94,
            40,
            1.0,
            METRICS,
            &mut scene,
        );
        assert_eq!(scene.all_labels().count(), 1);
    }

    #[test]
    fn tooltip_stays_inside_window_and_occludes_labels_below() {
        let mut scene = Scene::default();
        scene.labels.push(Label {
            face: Default::default(),
            text: "Alte Zeile".into(),
            left: 50,
            top: 50,
            style: TextStyle::Normal,
            clip: area(0, 0, 800, 600),
        });
        tooltip_scene(
            (4, 44, 30, 30),
            "Trendlinie (Alt+T)",
            TooltipSide::Right,
            800,
            600,
            1.0,
            METRICS,
            &mut scene,
        );
        // Die alte Zeile bleibt in der Grundebene, der Tooltip liegt als
        // eigene Ebene darüber.
        assert_eq!(scene.labels.len(), 1);
        assert_eq!(scene.layers[0].labels.len(), 1);
        assert_eq!(scene.layers[0].labels[0].text, "Trendlinie (Alt+T)");

        // Tooltip über einer Schaltfläche unten rechts bleibt im Fenster.
        let mut above = Scene::default();
        tooltip_scene(
            (740, 575, 60, 25),
            "Preisskala automatisch",
            TooltipSide::Above,
            800,
            600,
            1.0,
            METRICS,
            &mut above,
        );
        let tip = &above.layers[0].labels;
        assert_eq!(tip.len(), 1);
        assert!(tip[0].top < 575);
        assert!(tip[0].left + METRICS.box_width(&tip[0].text, 1.0) as i32 <= 800);
    }
}
