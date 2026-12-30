//! Geometrie, Darstellung und Klickziele der beiden Übersichten. Die
//! Ereignisse verwenden immer die Ziele des zuletzt gezeichneten Bildes.
use super::*;
use crate::watchlist::market::{Column, Filter};
use kw_core::ui::{ui_fitted, ui_width};
use kw_core::{DrawingColor, Face, Ink, Scene, Stroke, topbar::UiBox, ui};
pub(super) use ui::Control;

/// Texte beginnen und enden mit diesem Abstand zum Rand, logisch.
pub(super) const PAD: i64 = 16;
/// Um so viel ragt die Fläche einer Schaltfläche oder Zeile über ihren
/// Text hinaus. Ihr Text steht damit in der Flucht der übrigen Texte.
pub(super) const REACH: i64 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    #[cfg(target_os = "macos")]
    Mobile,
    Alerts,
    History,
    Market,
    Research,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action {
    #[cfg(target_os = "macos")]
    Mobile(mobile::Command),
    Open(Page),
    Research(crate::research::Ticker),
    EditResearch,
    ReloadResearch,
    Source(usize),
    Close,
    Edit(u64),
    Pause(u64),
    Delete,
    Save,
    Price,
    Note,
    Repeat,
    Weekend,
    Condition(AlertCondition),
    Cancel,
    Chart(Item, Option<BarSize>),
    New,
    Sort(Column),
    Filter(Filter),
    Columns,
    Toggle(Column),
    Reset,
    Row(Slot),
    Scroll(i32),
}

#[derive(Default)]
pub(super) struct Hits {
    pub bounds: UiBox,
    pub buttons: Vec<(UiBox, Action)>,
    pub max_scroll: usize,
}

pub(super) fn contains((x, y, w, h): UiBox, pos: Option<(f64, f64)>) -> bool {
    pos.is_some_and(|(mx, my)| {
        (x as f64..(x + w) as f64).contains(&mx) && (y as f64..(y + h) as f64).contains(&my)
    })
}

impl Hits {
    pub fn hit(&self, pos: Option<(f64, f64)>) -> Option<Action> {
        self.buttons
            .iter()
            .rev()
            .find(|(r, _)| contains(*r, pos))
            .map(|(_, a)| a.clone())
    }
}

pub(super) struct Canvas<'a> {
    pub scene: &'a mut Scene,
    pub hits: &'a mut Hits,
    pub mouse: Option<(f64, f64)>,
    pub scale: f64,
    pub metrics: TextMetrics,
    pub width: i64,
    pub height: i64,
}

impl<'a> Canvas<'a> {
    pub fn new(
        scene: &'a mut Scene,
        hits: &'a mut Hits,
        mouse: Option<(f64, f64)>,
        metrics: TextMetrics,
        size: (u32, u32, f64),
        max: (i64, i64),
    ) -> Self {
        let (w, h, scale) = size;
        let width = (i64::from(w) as f64 / scale).floor() as i64;
        let height = (i64::from(h) as f64 / scale).floor() as i64;
        let width = (width - if width < 600 { 12 } else { 48 }).clamp(1, max.0);
        let height = (height - if height < 440 { 12 } else { 56 }).clamp(1, max.1);
        let pw = (width as f64 * scale).round() as i64;
        let ph = (height as f64 * scale).round() as i64;
        *hits = Hits {
            bounds: ((i64::from(w) - pw) / 2, (i64::from(h) - ph) / 2, pw, ph),
            ..Hits::default()
        };
        let scene = scene.layer();
        let clip = PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        };
        let (w, h) = (w as f32, h as f32);
        scene.fills.push(kw_core::Fill {
            points: [(0., 0.), (w, 0.), (w, h), (0., h)],
            ink: Ink::Background,
            alpha: 166,
            clip,
        });
        ui::popup(scene, hits.bounds, scale);
        Self {
            scene,
            hits,
            mouse,
            scale,
            metrics,
            width,
            height,
        }
    }
    pub fn rect(&self, (x, y, w, h): UiBox) -> UiBox {
        let px = |v: i64| (v as f64 * self.scale).round() as i64;
        let (x0, y0, _, _) = self.hits.bounds;
        (x0 + px(x), y0 + px(y), px(x + w) - px(x), px(y + h) - px(y))
    }
    pub fn area(&mut self, box_: UiBox, ink: Ink, r: f64) {
        ui::surface(self.scene, self.rect(box_), self.scale, r, ink);
    }
    pub fn text(&mut self, box_: UiBox, value: &str, face: Face, style: TextStyle) {
        let rect = self.rect(box_);
        ui::text(
            self.scene,
            rect,
            i64::from(self.metrics.box_height(self.scale)),
            value,
            face,
            style,
        );
    }
    pub fn mono(&mut self, rect: UiBox, value: &str, style: TextStyle) {
        let n = (rect.2 as f64 / self.metrics.advance).floor() as usize;
        let mut text = value.to_owned();
        if value.chars().count() > n {
            text = value
                .chars()
                .take(n.saturating_sub(1))
                .chain(['…'])
                .collect();
        }
        self.text(rect, &text, Face::Mono, style);
    }
    pub fn target(&mut self, box_: UiBox, action: Action) -> bool {
        let r = self.rect(box_);
        self.hits.buttons.push((r, action));
        contains(r, self.mouse)
    }
    /// Text der Bedienschrift, mit `…` gekürzt; gibt seine Breite zurück.
    pub fn fitted(&mut self, r: UiBox, value: &str, face: Face, style: TextStyle) -> i64 {
        let text = ui_fitted(value, face, r.2 as f64);
        self.text(r, &text, face, style);
        width(&text, face).min(r.2)
    }
    /// Einzeiliger Text, der rechts in `r` endet.
    pub fn right(&mut self, r: UiBox, value: &str, face: Face, style: TextStyle) {
        if face == Face::Mono {
            let w = self.mono_width(value).min(r.2);
            self.mono((r.0 + r.2 - w, r.1, w, r.3), value, style);
        } else {
            let w = (ui_width(value, face).round() as i64).min(r.2);
            self.text((r.0 + r.2 - w, r.1, w + 3, r.3), value, face, style);
        }
    }
    pub fn mono_width(&self, value: &str) -> i64 {
        (value.chars().count() as f64 * self.metrics.advance).ceil() as i64
    }
    /// Punkt von 6 Pixeln, mittig in der Höhe von `r` an dessen linkem Rand.
    pub fn dot(&mut self, r: UiBox, ink: Ink) {
        self.area((r.0, r.1 + (r.3 - 6) / 2, 6, 6), ink, 3.);
    }
    /// Winkel um die Mitte `(x, y)`, etwa der Pfeil einer Gruppe.
    pub fn chevron(&mut self, (x, y): (i64, i64), points: [(f64, f64); 3], strong: bool) {
        let (cx, cy, _, _) = self.rect((x, y, 0, 0));
        let (x0, y0, w, h) = self.hits.bounds;
        let clip = PlotRect {
            x0: x0 as i32,
            y0: y0 as i32,
            width: w as u32,
            height: h as u32,
        };
        let at = |(dx, dy): (f64, f64)| {
            (
                (cx as f64 + dx * self.scale) as f32,
                (cy as f64 + dy * self.scale) as f32,
            )
        };
        for pair in points.windows(2) {
            let ((x0, y0), (x1, y1)) = (at(pair[0]), at(pair[1]));
            self.scene.ui_strokes.push(Stroke {
                x0,
                y0,
                x1,
                y1,
                width: (1.5 * self.scale) as f32,
                dash: 0.,
                gap: 0.,
                ink: if strong {
                    Ink::Drawing(DrawingColor::Gray)
                } else {
                    Ink::Crosshair
                },
                alpha: 255,
                clip,
            });
        }
    }
    pub fn control(&mut self, rect: UiBox, text: &str, action: Action, control: Control) {
        let hover = self.target(rect, action);
        let rect = self.rect(rect);
        let line = i64::from(self.metrics.box_height(self.scale));
        ui::button(self.scene, rect, line, self.scale, text, control, hover);
    }
    pub fn button(&mut self, rect: UiBox, text: &str, action: Action, on: bool) {
        self.control(rect, text, action, Control::choice(on));
    }
    pub fn title(&mut self, title: &str) {
        self.fitted(
            (PAD, 6, self.width - 60, 36),
            title,
            Face::Title,
            TextStyle::Strong,
        );
        self.button((self.width - 34, 10, 28, 28), "×", Action::Close, false);
    }
    pub fn footer(&mut self, first: usize, visible: usize, total: usize, hint: &str) {
        let (w, y) = (self.width, self.height - 40);
        self.area((1, y, w - 2, 1), Ink::Axis, 0.);
        let has_pages = total > visible;
        let right = if has_pages { 156 } else { PAD };
        self.fitted(
            (PAD, y + 1, w - right - PAD, 38),
            hint,
            Face::Caption,
            TextStyle::Faint,
        );
        self.hits.max_scroll = total.saturating_sub(visible);
        if has_pages {
            let step = visible as i32;
            for (x, action, dir) in [
                (w - 152, Action::Scroll(-step), -1.),
                (w - 38, Action::Scroll(step), 1.),
            ] {
                self.button((x, y + 6, 28, 28), "", action, false);
                let points = [(-4., -2. * dir), (0., 2. * dir), (4., -2. * dir)];
                self.chevron((x + 14, y + 20), points, true);
            }
            self.text(
                (w - 124, y + 6, 86, 28),
                &format!("{}–{} von {}", first + 1, first + visible, total),
                Face::Button,
                TextStyle::Normal,
            );
        }
    }
}

/// Breite in der Bedienschrift, auf ganze logische Pixel aufgerundet, mit
/// einem Pixel Zugabe für die Schätzung.
pub(super) fn width(text: &str, face: Face) -> i64 {
    ui_width(text, face).ceil() as i64 + 1
}

/// Schaltfläche, deren Text bei `x` beginnt.
pub(super) fn box_from(x: i64, y: i64, h: i64, text: &str) -> UiBox {
    (x - REACH, y, width(text, Face::Button) + 2 * REACH, h)
}

/// Schaltfläche, deren Text bei `right` endet.
pub(super) fn box_to(right: i64, y: i64, h: i64, text: &str) -> UiBox {
    let w = width(text, Face::Button) + 2 * REACH;
    (right + REACH - w, y, w, h)
}
