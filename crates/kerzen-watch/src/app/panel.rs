//! Geometrie, Darstellung und Klickziele der beiden Übersichten. Die
//! Ereignisse verwenden immer die Ziele des zuletzt gezeichneten Bildes.
use super::*;
use crate::watchlist::market::{Column, Filter};
use kw_core::{Face, Ink, Scene, topbar::UiBox, ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Alerts,
    History,
    Market,
    Research,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action {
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
    pub fn button(&mut self, rect: UiBox, text: &str, action: Action, on: bool) {
        let hover = self.target(rect, action.clone());
        let ink = if hover {
            Ink::HoverBack
        } else if on {
            Ink::ActiveCell
        } else {
            Ink::Background
        };
        self.area(rect, ink, 6.);
        let style = if action == Action::Delete {
            TextStyle::Down
        } else if on {
            TextStyle::Accent
        } else if hover {
            TextStyle::Crosshair
        } else {
            TextStyle::Strong
        };
        self.text(rect, text, Face::Button, style);
    }
    pub fn title(&mut self, title: &str) {
        self.text(
            (17, 6, self.width - 76, 36),
            title,
            Face::Title,
            TextStyle::Strong,
        );
        self.button((self.width - 43, 10, 30, 26), "×", Action::Close, false);
    }
    pub fn footer(&mut self, first: usize, visible: usize, total: usize, hint: &str) {
        let (w, y) = (self.width, self.height - 40);
        self.area((1, y, w - 2, 1), Ink::Axis, 0.);
        let has_pages = total > visible;
        let right = if has_pages { 164 } else { 10 };
        self.text(
            (16, y + 1, w - right - 20, 38),
            hint,
            Face::Caption,
            TextStyle::Normal,
        );
        self.hits.max_scroll = total.saturating_sub(visible);
        if has_pages {
            self.button(
                (w - 154, y + 7, 28, 26),
                "▲",
                Action::Scroll(-(visible as i32)),
                false,
            );
            self.text(
                (w - 124, y + 5, 80, 30),
                &format!("{}–{} / {}", first + 1, first + visible, total),
                Face::Button,
                TextStyle::Normal,
            );
            self.button(
                (w - 41, y + 7, 28, 26),
                "▼",
                Action::Scroll(visible as i32),
                false,
            );
        }
    }
}
