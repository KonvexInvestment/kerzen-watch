//! Werkzeugleiste links im Fenster (Zeichentools und Zeichen-Schalter)
//! sowie schwebende Tooltips für alle Chrom-Leisten.
//!
//! ```text
//! ┌────┐
//! │ +  │ ← Auswahl
//! │    │
//! │ ╱  │ ← Trendlinie
//! │ ↗  │ ← Strahl
//! │ ─  │ ← Horizontale Linie
//! │ │  │ ← Vertikale Linie
//! │    │
//! │ □  │ ← Rechteck
//! │ ═  │ ← Parallelkanal
//! │ F  │ ← Fibonacci-Retracement
//! │ 📏 │ ← Messen
//! ├────┤
//! │ U  │ ← Magnet (rastet an Kerzen ein)
//! │ 🔒 │ ← Werkzeug fixieren
//! │ 👁 │ ← Zeichnungen ausblenden
//! │ 🗑 │ ← Löschen
//! └────┘
//! ```
//!
//! Werkzeuge trennt nur ein Abstand, die Schalter darunter eine Haarlinie:
//! Das gewählte Werkzeug liegt auf einer grauen Fläche, ein eingeschalteter
//! Schalter trägt den Akzent.
//!
//! Alle Symbole sind Vektor-Linien ([`IconPen`]) in einer Strichstärke. Sie
//! rasten auf ganze Pixel ein und bleiben bei jeder Skalierung scharf.

use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::drawings::DrawTool;
use crate::geometry::{DrawingColor, Ink, Overlay, Scene, Stroke, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::UiBox;
use crate::view::PlotRect;
use crate::{Face, ui};

/// Breite der Werkzeugleiste links in logischen Pixeln.
pub const RAIL_WIDTH_LOGICAL: f64 = 38.0;
/// Seitenlänge einer Schaltfläche in logischen Pixeln.
const BUTTON_LOGICAL: f64 = 30.0;
/// Abstand zwischen Schaltflächen in logischen Pixeln.
const GAP_LOGICAL: f64 = 3.0;
/// Abstand zwischen zwei Gruppen von Werkzeugen in logischen Pixeln.
const GROUP_LOGICAL: f64 = 8.0;
/// Abstand vor den Schaltern, mit Haarlinie in der Mitte.
const DIVIDER_LOGICAL: f64 = 11.0;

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
    /// y-Koordinate der Haarlinie vor den Schaltern, wenn beide Seiten
    /// sichtbar sind.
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
        let group = (GROUP_LOGICAL * scale).round().max(4.0) as i64;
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
            /// Nur Abstand.
            Group,
            /// Abstand mit Haarlinie.
            Div,
        }
        let plan = [
            Entry::Hit(RailHit::Tool(DrawTool::Crosshair)),
            Entry::Group,
            Entry::Hit(RailHit::Tool(DrawTool::Trendline)),
            Entry::Hit(RailHit::Tool(DrawTool::Ray)),
            Entry::Hit(RailHit::Tool(DrawTool::HorizontalLine)),
            Entry::Hit(RailHit::Tool(DrawTool::VerticalLine)),
            Entry::Group,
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
        let available = h - 2 * margin_top - 2 * group - div - (count - 1) * gap;
        let btn = if captions {
            (available / count).min((51.0 * scale).round() as i64)
        } else {
            btn
        };
        let layout_from =
            |start_btn: usize, y_start: i64, y_end: i64| -> (Vec<RailButton>, Vec<i64>, usize) {
                let mut buttons = Vec::with_capacity(total_buttons);
                let mut dividers = Vec::with_capacity(1);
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
                        Entry::Group | Entry::Div => {
                            if seen <= start_btn || buttons.is_empty() {
                                continue;
                            }
                            let line = matches!(entry, Entry::Div);
                            let space = if line { div } else { group };
                            if y + space + btn > y_end {
                                break;
                            }
                            if line {
                                dividers.push(y + (space - gap) / 2);
                            }
                            y += space;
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
            RailHit::ToggleMagnet if state.magnet => "Magnet ausschalten".into(),
            RailHit::ToggleMagnet => "Magnet: an Kerzen einrasten".into(),
            RailHit::ToggleStay if state.stay_in_tool => "Fixierung lösen".into(),
            RailHit::ToggleStay => "Fixieren: mehrmals nacheinander zeichnen".into(),
            RailHit::ToggleHidden if state.hidden => "Zeichnungen einblenden".into(),
            RailHit::ToggleHidden => "Zeichnungen ausblenden".into(),
            RailHit::Delete if state.has_selection => "Markierte Zeichnung löschen (Entf)".into(),
            RailHit::Delete if state.has_drawings => {
                "Alle Zeichnungen dieses Charts löschen".into()
            }
            RailHit::Delete => "Noch keine Zeichnungen in diesem Chart".into(),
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

    let div_pad = (16.0 * l.scale).round().min(l.width as f64 / 4.0) as i64;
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
        let look = RailLook::of(hit, state, hover == Some(hit));
        if let Some(back) = look.back {
            ui::surface(scene, (bx, by, bw, bh), l.scale, ui::CONTROL_RADIUS, back);
        }
        let caption_h = if l.captions {
            (15.0 * l.scale).round() as i64
        } else {
            0
        };
        draw_rail_icon(
            scene,
            (bx, by, bw, bh - caption_h),
            hit,
            state.hidden,
            look.icon,
            l.scale,
            clip,
        );
        if l.captions
            && let Some(name) = caption(hit, state.hidden)
        {
            let line = (16.0 * l.scale).round() as i64;
            let bottom = (3.0 * l.scale).round() as i64;
            ui::text(
                scene,
                (bx, by + bh - line - bottom, bw, line),
                line,
                name,
                Face::Tool,
                look.caption,
            );
        }
    }
}

/// Aussehen eines Eintrags: Fläche, Symbol und Beschriftung.
struct RailLook {
    back: Option<Ink>,
    icon: Ink,
    caption: TextStyle,
}

impl RailLook {
    fn of(hit: RailHit, state: RailState, hover: bool) -> RailLook {
        let look = |back, icon, caption| RailLook {
            back,
            icon,
            caption,
        };
        const STRONG: Ink = Ink::Drawing(DrawingColor::Gray);
        let on = match hit {
            RailHit::Tool(t) if t == state.active => {
                return look(Some(Ink::ActiveCell), STRONG, TextStyle::Strong);
            }
            RailHit::Delete if !state.has_selection && !state.has_drawings => {
                return look(None, Ink::Edge, TextStyle::Faint);
            }
            RailHit::Delete if hover => {
                return look(
                    Some(Ink::HoverBack),
                    Ink::Drawing(DrawingColor::Red),
                    TextStyle::Down,
                );
            }
            RailHit::ToggleMagnet => state.magnet,
            RailHit::ToggleStay => state.stay_in_tool,
            RailHit::ToggleHidden => state.hidden,
            _ => false,
        };
        let back = hover.then_some(Ink::HoverBack);
        if on {
            look(back, Ink::Accent, TextStyle::Strong)
        } else if hover {
            look(back, STRONG, TextStyle::Strong)
        } else {
            look(None, Ink::Icon, TextStyle::Normal)
        }
    }
}

/// Beschriftung unter dem Symbol; die Blätterknöpfe haben keine.
fn caption(hit: RailHit, hidden: bool) -> Option<&'static str> {
    Some(match hit {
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
        RailHit::ToggleHidden if hidden => "Einblenden",
        RailHit::ToggleHidden => "Ausblenden",
        RailHit::Delete => "Löschen",
        RailHit::ScrollUp | RailHit::ScrollDown => return None,
    })
}

/// Strichstärke aller Symbole in logischen Pixeln.
const ICON_WEIGHT: f64 = 1.3;

/// Zeichnet Symbole aus Linien mit runden Enden und Ecken. Koordinaten in
/// logischen Pixeln um die Mitte.
pub(crate) struct IconPen<'a> {
    strokes: &'a mut Vec<Stroke>,
    cx: f64,
    cy: f64,
    scale: f64,
    weight: f64,
    ink: Ink,
    clip: PlotRect,
}

impl<'a> IconPen<'a> {
    /// Stift um die Mitte von `rect` (physisch).
    pub(crate) fn new(
        scene: &'a mut Scene,
        (x, y, w, h): UiBox,
        scale: f64,
        ink: Ink,
        clip: PlotRect,
    ) -> IconPen<'a> {
        let weight = (ICON_WEIGHT * scale).max(1.0);
        // Eine Linie ungerader Breite ist scharf, wenn ihre Mitte auf einer
        // Pixelmitte liegt, eine gerader Breite auf einer Pixelgrenze.
        let snap = |v: f64| {
            if weight.round() as i64 % 2 == 1 {
                v.floor() + 0.5
            } else {
                v.round()
            }
        };
        IconPen {
            strokes: &mut scene.ui_strokes,
            cx: snap(x as f64 + w as f64 * 0.5),
            cy: snap(y as f64 + h as f64 * 0.5),
            scale,
            weight,
            ink,
            clip,
        }
    }

    fn stroke(&mut self, (x0, y0): (f64, f64), (x1, y1): (f64, f64), width: f64) {
        self.strokes.push(Stroke {
            x0: (self.cx + x0) as f32,
            y0: (self.cy + y0) as f32,
            x1: (self.cx + x1) as f32,
            y1: (self.cy + y1) as f32,
            width: width as f32,
            dash: 0.0,
            gap: 0.0,
            ink: self.ink,
            alpha: 255,
            clip: self.clip,
        });
    }

    fn joined(&mut self, points: impl Iterator<Item = (f64, f64)>) {
        let mut last = None;
        for p in points {
            if let Some(q) = last {
                self.stroke(q, p, self.weight);
            }
            self.stroke(p, p, self.weight);
            last = Some(p);
        }
    }

    /// Linienzug für schräge und runde Formen.
    pub(crate) fn path(&mut self, points: &[(f64, f64)]) {
        let s = self.scale;
        self.joined(points.iter().map(|&(x, y)| (x * s, y * s)));
    }

    /// Linienzug aus waagrechten und senkrechten Strecken, auf ganze Pixel
    /// eingerastet.
    pub(crate) fn crisp(&mut self, points: &[(f64, f64)]) {
        let s = self.scale;
        self.joined(
            points
                .iter()
                .map(|&(x, y)| ((x * s).round(), (y * s).round())),
        );
    }

    pub(crate) fn dot(&mut self, x: f64, y: f64, diameter: f64) {
        let p = ((x * self.scale).round(), (y * self.scale).round());
        self.stroke(p, p, (diameter * self.scale).max(2.0));
    }
}

/// Punkte eines Bogens um `(x, y)` von `from` bis `to` (Grad, im
/// Uhrzeigersinn ab rechts), für [`IconPen::path`].
pub(crate) fn arc((x, y): (f64, f64), r: f64, from: f64, to: f64) -> Vec<(f64, f64)> {
    const STEPS: u32 = 16;
    (0..=STEPS)
        .map(|i| {
            let deg = from + (to - from) * f64::from(i) / f64::from(STEPS);
            let (sin, cos) = deg.to_radians().sin_cos();
            (x + r * cos, y + r * sin)
        })
        .collect()
}

/// Zeichnet das Symbol eines Eintrags mittig im Rechteck (physisch).
pub(crate) fn draw_rail_icon(
    scene: &mut Scene,
    rect: UiBox,
    hit: RailHit,
    hidden: bool,
    ink: Ink,
    scale: f64,
    clip: PlotRect,
) {
    /// Ankerpunkte an Linien.
    const DOT: f64 = 3.6;
    let mut pen = IconPen::new(scene, rect, scale, ink, clip);
    match hit {
        RailHit::Tool(DrawTool::Crosshair) => {
            for d in [-1.0, 1.0] {
                pen.crisp(&[(d * 3.0, 0.0), (d * 7.0, 0.0)]);
                pen.crisp(&[(0.0, d * 3.0), (0.0, d * 7.0)]);
            }
        }
        RailHit::Tool(DrawTool::Trendline) => {
            pen.path(&[(-6.0, 6.0), (6.0, -6.0)]);
            pen.dot(-6.0, 6.0, DOT);
            pen.dot(6.0, -6.0, DOT);
        }
        RailHit::Tool(DrawTool::Ray) => {
            pen.path(&[(-6.0, 6.0), (6.0, -6.0)]);
            pen.dot(-6.0, 6.0, DOT);
            pen.path(&[(1.5, -6.0), (6.0, -6.0), (6.0, -1.5)]);
        }
        RailHit::Tool(DrawTool::HorizontalLine) => {
            pen.crisp(&[(-7.0, 0.0), (7.0, 0.0)]);
            pen.dot(0.0, 0.0, DOT);
        }
        RailHit::Tool(DrawTool::VerticalLine) => {
            pen.crisp(&[(0.0, -7.0), (0.0, 7.0)]);
            pen.dot(0.0, 0.0, DOT);
        }
        RailHit::Tool(DrawTool::Rectangle) => {
            pen.crisp(&[
                (-7.0, -5.0),
                (7.0, -5.0),
                (7.0, 5.0),
                (-7.0, 5.0),
                (-7.0, -5.0),
            ]);
            pen.dot(-7.0, -5.0, DOT);
            pen.dot(7.0, 5.0, DOT);
        }
        RailHit::Tool(DrawTool::Channel) => {
            pen.path(&[(-7.0, 2.0), (4.0, -6.5)]);
            pen.path(&[(-4.0, 6.5), (7.0, -2.0)]);
            pen.dot(-7.0, 2.0, DOT);
            pen.dot(7.0, -2.0, DOT);
        }
        RailHit::Tool(DrawTool::FibRetracement) => {
            // Abstände wie die Stufen 0, 0,382, 0,618 und 1.
            for y in [-6.0, -1.5, 1.5, 6.0] {
                pen.crisp(&[(-7.0, y), (7.0, y)]);
            }
        }
        RailHit::Tool(DrawTool::Measure) => {
            // Lineal mit Teilstrichen.
            pen.path(&[
                (-7.0, 3.0),
                (3.0, -7.0),
                (7.0, -3.0),
                (-3.0, 7.0),
                (-7.0, 3.0),
            ]);
            for (at, len) in [(0.25, 1.6), (0.5, 2.4), (0.75, 1.6)] {
                let (x, y) = (-7.0 + 10.0 * at, 3.0 - 10.0 * at);
                pen.path(&[(x, y), (x + len, y + len)]);
            }
        }
        RailHit::ToggleMagnet => {
            // Hufeisen, die Pole durch einen Strich abgesetzt.
            let mut points = vec![(-6.5, 6.0)];
            points.extend(arc((0.0, 0.0), 6.5, 180.0, 360.0));
            points.extend([(6.5, 6.0), (2.5, 6.0)]);
            points.extend(arc((0.0, 0.0), 2.5, 360.0, 180.0));
            points.extend([(-2.5, 6.0), (-6.5, 6.0)]);
            pen.path(&points);
            for d in [-1.0, 1.0] {
                pen.path(&[(d * 6.5, 2.5), (d * 2.5, 2.5)]);
            }
        }
        RailHit::ToggleStay => {
            // Schloss.
            pen.crisp(&[
                (-5.0, -1.0),
                (5.0, -1.0),
                (5.0, 6.5),
                (-5.0, 6.5),
                (-5.0, -1.0),
            ]);
            let mut shackle = vec![(-3.0, -1.0)];
            shackle.extend(arc((0.0, -4.0), 3.0, 180.0, 360.0));
            shackle.push((3.0, -1.0));
            pen.path(&shackle);
            pen.dot(0.0, 2.75, 2.4);
        }
        RailHit::ToggleHidden => {
            for sign in [-1.0, 1.0] {
                let lid: Vec<_> = (-7..=7)
                    .map(|k| {
                        let x = f64::from(k);
                        (x, sign * 4.75 * (1.0 - (x / 7.0).powi(2)))
                    })
                    .collect();
                pen.path(&lid);
            }
            pen.dot(0.0, 0.0, 4.0);
            if hidden {
                pen.path(&[(-6.0, 6.0), (6.0, -6.0)]);
            }
        }
        RailHit::Delete => {
            // Papierkorb.
            pen.crisp(&[(-6.0, -4.0), (6.0, -4.0)]);
            pen.crisp(&[(-2.0, -4.0), (-2.0, -6.5), (2.0, -6.5), (2.0, -4.0)]);
            pen.path(&[(-4.75, -4.0), (-4.0, 6.5), (4.0, 6.5), (4.75, -4.0)]);
            for x in [-1.5, 1.5] {
                pen.path(&[(x, -1.0), (x, 3.75)]);
            }
        }
        RailHit::ScrollUp => pen.path(&[(-4.0, 2.0), (0.0, -2.0), (4.0, 2.0)]),
        RailHit::ScrollDown => pen.path(&[(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]),
    }
}

/// Vorschub der ASCII-Zeichen ab dem Leerzeichen in Inter SemiBold,
/// Tausendstel der Schriftgröße.
const INTER_ADVANCE: [u16; 95] = [
    252, 321, 500, 644, 660, 1004, 663, 326, 373, 373, 540, 673, 319, 465, 319, 379, 660, 423, 623,
    636, 666, 612, 640, 595, 640, 640, 319, 329, 673, 673, 673, 543, 1000, 742, 659, 737, 722, 605,
    588, 749, 746, 277, 580, 703, 565, 922, 759, 769, 645, 773, 652, 650, 660, 736, 742, 1042, 720,
    713, 652, 373, 379, 373, 500, 500, 350, 574, 624, 583, 624, 591, 348, 625, 612, 262, 262, 569,
    262, 900, 612, 609, 624, 624, 407, 549, 346, 612, 587, 839, 569, 588, 566, 400, 350, 400, 673,
];

/// Breite eines Texts der Bedienoberfläche in physischen Pixeln, damit
/// Kürzel rechtsbündig stehen und Menüs so breit wie ihr Inhalt sind. Die
/// Tabelle weicht wenige Prozent vom Satz ab
/// (`kw-render/tests/ui_text_width.rs`); [`TextMetrics`] zählt dagegen
/// gleich breite Zeichen und gilt nur für [`Face::Mono`].
pub fn ui_text_width(text: &str, face: Face, scale: f64) -> i64 {
    let size = match face {
        Face::Title => 15.0 * 1.02,
        Face::Mono | Face::Body | Face::Button => 13.0,
        Face::Caption => 11.5,
        Face::Tool => 10.5,
    };
    let units: u32 = text
        .chars()
        .map(|c| {
            let base = match c {
                'ä' => 'a',
                'ö' => 'o',
                'ü' => 'u',
                'Ä' => 'A',
                'Ö' => 'O',
                'Ü' => 'U',
                '·' => '.',
                c => c,
            };
            let index = u32::from(base).wrapping_sub(32) as usize;
            u32::from(match base {
                '…' | '▲' | '▼' => 1050,
                _ => *INTER_ADVANCE.get(index).unwrap_or(&680),
            })
        })
        .sum();
    (f64::from(units) / 1000.0 * size * scale).ceil() as i64
}

/// Trennt ein Tastenkürzel vom Text: „Trendlinie (Alt+T)“ ergibt
/// „Trendlinie“ und „Alt+T“. Andere Klammern bleiben stehen.
pub fn split_shortcut(text: &str) -> (&str, Option<&str>) {
    const KEYS: [&str; 5] = ["Esc", "Entf", "Ende", "Enter", "+"];
    const MODIFIERS: [&str; 5] = ["Alt", "Strg", "Befehl", "Umschalt", "Shift"];
    let is_key = |key: &str| {
        KEYS.contains(&key)
            || key.contains('+')
                && MODIFIERS.contains(&key.split(['+', '/', ' ']).next().unwrap_or_default())
    };
    match text.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) {
        Some((name, key)) if is_key(key) => (name, Some(key)),
        _ => (text, None),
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
/// innerhalb von `win_w × win_h` und verdeckt darunterliegenden Text. Ein
/// Tastenkürzel am Ende ([`split_shortcut`]) steht zurückgenommen daneben.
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
    let (name, key) = split_shortcut(text);
    let name_w = ui_text_width(name, Face::Caption, scale);
    let key_gap = (10.0 * scale).round() as i64;
    let key_w = key.map_or(0, |k| ui_text_width(k, Face::Caption, scale));
    let w = 2 * pad_x + name_w + if key.is_some() { key_gap + key_w } else { 0 };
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
        ui::CONTROL_RADIUS,
        Ink::PopupBack,
        Ink::Edge,
    );
    // Bis zum rechten Rand offen, falls der Satz etwas breiter ausfällt.
    let mut put = |x: i64, value: &str, style| {
        let room = (x, y0, x0 + w - x, h);
        ui::text(scene, room, box_h, value, Face::Caption, style);
    };
    put(x0 + pad_x, name, TextStyle::Strong);
    if let Some(key) = key {
        put(x0 + w - pad_x - key_w, key, TextStyle::Faint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Label;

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
                .any(|l| l.text == "Trendlinie" && l.style == TextStyle::Strong)
        );
        // Der eingeschaltete Magnet trägt den Akzent, aber keine Fläche:
        // Nur das gewählte Werkzeug ist hinterlegt.
        let style = |name: &str| scene.labels.iter().find(|l| l.text == name).unwrap().style;
        assert_eq!(style("Magnet"), TextStyle::Strong);
        assert!(scene.ui_strokes.iter().any(|s| s.ink == Ink::Accent));
        assert_eq!(style("Fixieren"), TextStyle::Normal);
        // Ohne Zeichnungen ist nichts zu löschen.
        assert_eq!(style("Löschen"), TextStyle::Faint);
        let backs = |ink| scene.overlays.iter().filter(|o| o.ink == ink).count();
        assert_eq!((backs(Ink::ActiveCell), backs(Ink::HoverBack)), (1, 1));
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
        let tip: Vec<_> = scene.layers[0]
            .labels
            .iter()
            .map(|l| (l.text.as_str(), l.style))
            .collect();
        assert_eq!(
            tip,
            [
                ("Trendlinie", TextStyle::Strong),
                ("Alt+T", TextStyle::Faint)
            ]
        );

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
        assert!(i64::from(tip[0].left) + ui_text_width(&tip[0].text, Face::Caption, 1.0) <= 800);
    }

    #[test]
    fn only_real_shortcuts_are_split_off() {
        for (text, name, key) in [
            ("Strahl (Alt+R)", "Strahl", "Alt+R"),
            ("Zeichnung löschen (Entf)", "Zeichnung löschen", "Entf"),
            ("Symbol aufnehmen (+)", "Symbol aufnehmen", "+"),
            (
                "Einstellungen (Befehl/Strg+,)",
                "Einstellungen",
                "Befehl/Strg+,",
            ),
            ("Indikatoren (Befehl + I)", "Indikatoren", "Befehl + I"),
        ] {
            assert_eq!(split_shortcut(text), (name, Some(key)));
        }
        for text in [
            "Alle Alarme löschen (3)",
            "Preisskala (ein)",
            "Raster (z. B. 2×2)",
            "Formel (A+B)",
            "ohne Klammer",
        ] {
            assert_eq!(split_shortcut(text), (text, None));
        }
    }

    #[test]
    fn straight_icon_lines_are_sharp_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for top in [53, 54, 107] {
                let rail = ToolRailLayout::new(3000, 2400, top, scale).unwrap();
                let mut scene = Scene::default();
                toolrail_scene(&rail, RailState::default(), None, &mut scene);
                let weight = (ICON_WEIGHT * scale).max(1.0).round();
                let sharp = |v: f32| (f64::from(v) - weight / 2.0).rem_euclid(1.0) < 1e-6;
                for s in &scene.ui_strokes {
                    let (dx, dy) = (s.x1 - s.x0, s.y1 - s.y0);
                    // Lange Geraden; Bögen und Schrägen dürfen dazwischen liegen.
                    if dy == 0.0 && f64::from(dx.abs()) > 12.0 * scale {
                        assert!(sharp(s.y0), "{scale}: {s:?}");
                    }
                    if dx == 0.0 && f64::from(dy.abs()) > 12.0 * scale {
                        assert!(sharp(s.x0), "{scale}: {s:?}");
                    }
                }
            }
        }
    }
}
