//! Durchsuchbare Bibliothek mit einer Auswahl pro Chart. Maus und
//! Darstellung verwenden dieselben Flächen. In kleinen Fenstern rücken
//! die Filter über die Liste und alle Seiten bleiben erreichbar.

mod draw;
mod state;
#[cfg(test)]
mod tests;

use crate::indicators::Indicator;
use crate::nav::normalize_scale;
use crate::topbar::UiBox;
use crate::{Scene, TextMetrics};
pub use state::{Editor, Effect, Favorites, Filter, Hit, Library};

pub const INDICATORS_LABEL: &str = "Indikatoren";
/// Platz rechts in jeder Zeile für ihren Schalter samt Abständen, logisch.
const SWITCH_AREA: i64 = 48;

/// Rechtecke innerhalb des Dialogs sind logisch. Nur an der Grenze zur
/// Szene und zur Maus werden die gemeinsamen Kanten auf Pixel gerundet.
#[derive(Debug, Clone)]
pub struct IndicatorMenuLayout {
    window: (u32, u32),
    scale: f64,
    metrics: TextMetrics,
    bounds: UiBox,
    w: i64,
    h: i64,
    side: i64,
    header: i64,
    footer: i64,
    row_top: i64,
    row_height: i64,
    first: usize,
    pub capacity: usize,
    total: usize,
    targets: Vec<(UiBox, Hit)>,
    chosen: Vec<Indicator>,
    notices: Vec<(Indicator, &'static str)>,
    state: Library,
}

fn contains((x, y, w, h): UiBox, mx: f64, my: f64) -> bool {
    (x as f64..(x + w) as f64).contains(&mx) && (y as f64..(y + h) as f64).contains(&my)
}

impl IndicatorMenuLayout {
    pub fn new(
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        chosen: &[Indicator],
        state: &Library,
    ) -> Option<Self> {
        let scale = normalize_scale(scale);
        let width = (f64::from(win_w) / scale).floor() as i64;
        let height = (f64::from(win_h) / scale).floor() as i64;
        let (max_w, max_h) = if let Some(editor) = &state.editor {
            (520, 199 + 52 * editor.fields.len() as i64)
        } else {
            (880, 666)
        };
        let w = (width - if width >= 600 { 48 } else { 12 }).min(max_w);
        let h = (height - if height >= 440 { 52 } else { 12 }).min(max_h);
        if w < 328 || h < 216 {
            return None;
        }
        let pw = (w as f64 * scale).round() as i64;
        let ph = (h as f64 * scale).round() as i64;
        let x = (i64::from(win_w) - pw) / 2;
        let y = (i64::from(win_h) - ph) / 2;
        let mut layout = Self {
            window: (win_w, win_h),
            scale,
            metrics,
            bounds: (x, y, pw, ph),
            w,
            h,
            side: 0,
            header: 0,
            footer: 0,
            row_top: 0,
            row_height: 0,
            first: 0,
            capacity: 0,
            total: 0,
            targets: Vec::new(),
            chosen: chosen.to_vec(),
            notices: Vec::new(),
            state: state.clone(),
        };
        if let Some(editor) = &state.editor {
            layout.fields(editor);
        } else {
            layout.list(&state.results(chosen));
        }
        Some(layout)
    }

    /// Gründe, warum ein Indikator im aktuellen Chart keine eigene Kurve
    /// hat. Die Konfiguration bleibt für größere Zellen und andere
    /// Kerzengrößen erhalten. Die Klickflächen ändern sich dabei nicht.
    pub fn with_chart(mut self, panes: u32, size: crate::BarSize, live: bool) -> Self {
        for i in crate::studies::pane_groups(&self.chosen)
            .into_iter()
            .skip(panes as usize)
        {
            self.notices
                .push((i, "Nur in der Legende, Chart höher ziehen"));
        }
        if size.is_dated() {
            self.notices
                .push((Indicator::Vwap, "Nur mit Intraday-Kerzen verfügbar"));
        }
        if !live {
            self.notices
                .push((Indicator::YearlyOpen, "Nur im Live-Chart verfügbar"));
        }
        self
    }

    fn notice(&self, entry: Indicator) -> Option<&'static str> {
        self.notices
            .iter()
            .find(|(i, _)| i.same_kind(entry))
            .map(|&(_, text)| text)
    }

    fn list(&mut self, entries: &[Indicator]) {
        let (w, h) = (self.w, self.h);
        self.side = if w >= 712 && h >= 432 { 182 } else { 0 };
        self.header = match (self.side, w, h) {
            (0, 0..494, 340..) => 84,
            (0, ..) => 48,
            _ => 66,
        };
        let header = self.header;
        let close_y = if header == 84 { 5 } else { (header - 30) / 2 };
        self.targets.push(((w - 42, close_y, 30, 30), Hit::Close));
        let search = if header == 84 {
            (12, 41, w - 24, 34)
        } else {
            let left = if w < 494 { 10 } else { self.side.max(152) + 10 };
            let sh = if self.side > 0 { 38 } else { 32 };
            (left, (header - sh) / 2, w - left - 54, sh)
        };
        self.targets.push((search, Hit::Search));
        if !self.state.query.is_empty() {
            let (x, y, sw, sh) = search;
            self.targets.push(((x + sw - 32, y, 32, sh), Hit::Clear));
        }

        let cols = if w >= 728 { 8 } else { 4 };
        let tabs = if self.side > 0 {
            0
        } else {
            28 * (8 / cols) + 8
        };
        for (index, filter) in Filter::all().enumerate() {
            let k = index as i64;
            let rect = if self.side > 0 {
                // Ein Abstand trennt die eigene Auswahl von den Kategorien.
                let top = header + 12 + k * 36 + if k >= 3 { 16 } else { 0 };
                (10, top, self.side - 20, 34)
            } else {
                let x = |n| 8 + n * (w - 16) / cols;
                let col = k % cols;
                (
                    x(col),
                    header + 2 + (k / cols) * 28,
                    x(col + 1) - x(col),
                    27,
                )
            };
            self.targets.push((rect, Hit::Filter(filter)));
        }

        self.footer = if self.side > 0 { 46 } else { 34 };
        self.row_top = header + tabs + if self.side > 0 { 7 } else { 0 };
        let row_area = h - self.row_top - self.footer - if self.side > 0 { 7 } else { 2 };
        let target = if h < 300 {
            35
        } else if self.side > 0 {
            54
        } else {
            47
        };
        self.capacity = (row_area / target).max(1) as usize;
        self.row_height = (row_area / self.capacity as i64).min(60);
        self.row_top += (row_area - self.row_height * self.capacity as i64) / 2;
        self.total = entries.len();
        self.first = self.state.start(entries, self.capacity);
        let x = self.side + 8;
        let width = w - x - 10;
        let rh = self.row_height;
        let pad = (rh - 30) / 2;
        for (k, &entry) in entries
            .iter()
            .skip(self.first)
            .take(self.capacity)
            .enumerate()
        {
            let y = self.row_top + k as i64 * rh;
            self.targets.push(((x, y, width, rh), Hit::Toggle(entry)));
            self.targets
                .push(((x + 2, y + pad, 30, 30), Hit::Favorite(entry)));
            if !entry.parameters().is_empty() {
                let pw = self.parameter_width();
                self.targets.push((
                    (x + width - SWITCH_AREA - pw, y + pad, pw, 30),
                    Hit::Configure(entry),
                ));
            }
        }
        if self.total > self.capacity {
            for (right, by) in [(76, -1), (40, 1)] {
                self.targets.push((
                    (w - right, h - (self.footer + 26) / 2, 30, 26),
                    Hit::Page(by),
                ));
            }
        }
    }

    fn parameter_width(&self) -> i64 {
        match self.w - self.side {
            ..410 => 78,
            410..680 => 96,
            _ => 118,
        }
    }

    fn fields(&mut self, editor: &Editor) {
        let (w, h) = (self.w, self.h);
        let count = editor.fields.len() as i64;
        let full = h >= 190 + 44 * count;
        self.header = if full { 56 } else { 38 };
        self.footer = if full { 62 } else { 42 };
        self.row_top = self.header + if full { 44 } else { 0 };
        self.row_height =
            ((h - self.row_top - self.footer - if full { 36 } else { 22 }) / count).min(52);
        let mid = (self.header - 30) / 2;
        self.targets.push(((9, mid, 32, 30), Hit::Back));
        self.targets.push(((w - 42, mid, 30, 30), Hit::Close));
        let input_h = (self.row_height - 4).min(34);
        let right = w - if full { 22 } else { 10 };
        for i in 0..editor.fields.len() {
            let y = self.row_top + i as i64 * self.row_height + (self.row_height - input_h) / 2;
            self.targets.extend([
                ((right - 154, y, 32, input_h), Hit::Adjust(i, -1)),
                ((right - 118, y, 82, input_h), Hit::Field(i)),
                ((right - 32, y, 32, input_h), Hit::Adjust(i, 1)),
            ]);
        }
        let y = h - (self.footer + 32) / 2;
        let pad = if w >= 440 { 18 } else { 8 };
        let save_w = if w >= 440 { 126 } else { 100 };
        let reset_w = if w >= 440 { 112 } else { 78 };
        self.targets.push(((pad, y, reset_w, 32), Hit::Reset));
        if self.chosen.contains(&editor.original) {
            let extra_w = (w - 2 * pad - reset_w - save_w - 12).min(162);
            self.targets.push((
                (w - pad - save_w - extra_w - 6, y, extra_w, 32),
                Hit::AddAnother,
            ));
        }
        self.targets
            .push(((w - pad - save_w, y, save_w, 32), Hit::Apply));
    }

    fn rect(&self, (x, y, w, h): UiBox) -> UiBox {
        let px = |n: i64| (n as f64 * self.scale).round() as i64;
        (
            self.bounds.0 + px(x),
            self.bounds.1 + px(y),
            px(x + w) - px(x),
            px(y + h) - px(y),
        )
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        contains(self.bounds, x, y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| contains(self.rect(*rect), x, y))
            .map(|(_, hit)| *hit)
    }

    pub fn row_pixels(&self) -> f64 {
        (self.row_height as f64 * self.scale).max(1.0)
    }
}

/// Zeichnet die Bibliothek in einer eigenen Ebene über allen Chartzellen.
pub fn indicator_menu_scene(layout: &IndicatorMenuLayout, hover: Option<Hit>, scene: &mut Scene) {
    draw::library(layout, hover, scene.layer());
}
