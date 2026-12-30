//! Erweiterte Watchlist mit sortierbaren, ein- und ausblendbaren Spalten.
use super::panel::{Action, Canvas, Control, PAD, Page, REACH, box_from, box_to, width};
use super::*;
use crate::watchlist::market::{Column, Filter, Row, View};
use kw_core::{Direction, Face, Ink, Stroke, topbar::UiBox, ui::ROW_RADIUS};
use kw_ib::prefetch::market::Needs;

impl App {
    pub(super) fn sync_market(&self) {
        let Some(p) = &self.prefetch else {
            return;
        };
        let view = &self.watchlist.view;
        let open = self
            .windows
            .iter()
            .any(|w| w.dashboard.page == Some(Page::Market));
        let daily = Column::EXTRA[1..]
            .iter()
            .any(|&col| view.sort == Some(col) || (open && view.shown(col)));
        let intraday = open && view.shown(Column::Spark);
        #[cfg(target_os = "macos")]
        let (daily, intraday) = (
            daily || self.mobile.watching(),
            intraday || self.mobile.watching(),
        );
        let needs = Needs { daily, intraday };
        p.market(
            if daily || intraday {
                self.watchlist.market_list()
            } else {
                Vec::new()
            },
            needs,
        );
    }

    pub(super) fn market_action(&mut self, i: usize, action: Action) {
        let d = &mut self.windows[i].dashboard;
        d.note = None;
        d.drag = None;
        d.dragging = false;
        let v = &mut self.watchlist.view;
        match action {
            Action::Sort(col) => {
                v.sort_by(col);
                d.columns = false;
            }
            Action::Filter(f) => v.filter = f,
            Action::Columns => {
                d.columns = !d.columns;
                d.hits = Default::default();
                return;
            }
            Action::Toggle(col) => v.toggle(col),
            Action::Reset => {
                v.sort = None;
                v.descending = false;
                v.filter = Filter::All;
            }
            _ => return,
        }
        self.watchlist.save();
        self.sync_market();
        for w in &mut self.windows {
            w.list_first = 0;
            w.dashboard.reset_rows();
            w.want_frame();
        }
    }

    pub(super) fn market_release(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let d = &mut w.dashboard;
        let Some((from, _)) = d.drag.take() else {
            return;
        };
        let dest = d.row_at(w.mouse);
        let dragging = std::mem::take(&mut d.dragging);
        d.note = None;
        w.want_frame();
        let Some(to) = dest else {
            return;
        };
        if !dragging {
            if from != to {
                return;
            }
            match from {
                Slot::Header(id) => self.list_action(ListAction::Toggle(id)),
                _ => {
                    if let Some(item) = self.watchlist.item_at(from).cloned() {
                        self.dashboard_action(i, Action::Chart(item, None));
                    }
                }
            }
        } else if !self.watchlist.view.is_ordered() {
            w.dashboard.note = Some("Zum Umordnen erst Sortierung und Filter zurücksetzen");
        } else if self.watchlist.move_slot(from, to) {
            self.watchlist.save();
            self.refresh_quotes();
            self.sync_prefetch(true);
            for w in &mut self.windows {
                w.dashboard.reset_rows();
                w.want_frame();
            }
        } else if from != to {
            w.dashboard.note =
                Some("Geht nicht: Das Depot ist fest, und kein Symbol steht doppelt");
        }
    }
}

fn spark(c: &mut Canvas, box_: UiBox, values: &[f64]) {
    if values.len() < 2 {
        return;
    }
    let (x, y, w, h) = c.rect(box_);
    let clip = PlotRect {
        x0: x as i32,
        y0: y as i32,
        width: w as u32,
        height: h as u32,
    };
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let point = |i: usize| {
        let p = if hi > lo {
            (values[i] - lo) / (hi - lo)
        } else {
            0.5
        };
        (
            (x as f64 + 1. + (w - 2) as f64 * (i as f64) / (values.len() - 1) as f64) as f32,
            (y as f64 + 1. + (h - 2) as f64 * (1. - p)) as f32,
        )
    };
    let ink = if values[0] <= values[values.len() - 1] {
        Ink::LastPrice(Direction::Up)
    } else {
        Ink::LastPrice(Direction::Down)
    };
    for i in 1..values.len() {
        let (x0, y0) = point(i - 1);
        let (x1, y1) = point(i);
        c.scene.ui_strokes.push(Stroke {
            x0,
            y0,
            x1,
            y1,
            width: (1.4 * c.scale) as f32,
            ink,
            alpha: 235,
            dash: 0.,
            gap: 0.,
            clip,
        });
    }
}

/// Platz für das Blatt der Notiz vor dem Symbol.
const NOTE_W: i64 = kw_core::sidebar::NOTE_WIDTH as i64;

/// Spalten mit linkem Rand und Breite. Zahlen enden am rechten Rand ihrer
/// Spalte, die letzte in der Flucht der übrigen Texte.
fn columns(v: &View, w: i64) -> Vec<(Column, i64, i64)> {
    let mut cols = vec![Column::Price, Column::Day];
    const SYMBOL_AND_GUTTERS: i64 = 128 + NOTE_W;
    const MIN_CELL: i64 = 84;
    let room = ((w - SYMBOL_AND_GUTTERS) / MIN_CELL - cols.len() as i64).max(0) as usize;
    let mut extras = Column::EXTRA
        .into_iter()
        .filter(|col| v.shown(*col))
        .take(room)
        .collect::<Vec<_>>();
    if let Some(col) = v.sort
        && Column::EXTRA.contains(&col)
        && !extras.contains(&col)
    {
        if extras.is_empty() {
            cols.pop();
        } else {
            extras.pop();
        }
        extras.push(col);
    }
    cols.extend(extras);
    let cell = ((w - SYMBOL_AND_GUTTERS) / cols.len() as i64).clamp(MIN_CELL, 116);
    let start = w - PAD - cell * cols.len() as i64;
    let mut result = vec![(Column::Symbol, PAD + NOTE_W, start - PAD - NOTE_W)];
    result.extend(
        cols.into_iter()
            .enumerate()
            .map(|(i, col)| (col, start + i as i64 * cell, cell)),
    );
    result
}

/// Auswahl der Spalten: Klick auf die Zeile schaltet sie um.
fn draw_options(c: &mut Canvas, v: &View) {
    let w = c.width;
    c.title("Spalten der Marktübersicht");
    let dy = ((c.height - 88) / 5).clamp(30, 46);
    for (i, col) in Column::EXTRA.into_iter().enumerate() {
        let row = (REACH, 45 + i as i64 * dy, w - 2 * REACH, dy - 2);
        let (_, y, _, h) = row;
        let on = v.shown(col);
        if c.target(row, Action::Toggle(col)) {
            c.area(row, Ink::HoverBack, ROW_RADIUS);
        }
        let name = match col {
            Column::Spark => "Tagesverlauf in 5-Minuten-Schritten",
            Column::Week => "Änderung in 1 Woche",
            Column::Month => "Änderung in 1 Monat",
            Column::Year => "Änderung in 1 Jahr",
            Column::High => "Abstand zum 52-Wochen-Hoch",
            _ => col.label(),
        };
        let style = if on {
            TextStyle::Strong
        } else {
            TextStyle::Normal
        };
        c.fitted((PAD, y, w - 158, h), name, Face::Body, style);
        let knob = c.rect((PAD, y, w - 2 * PAD, h));
        kw_core::ui::switch(c.scene, knob, c.scale, on);
        if on && col != Column::Spark {
            let sorted = v.sort == Some(col);
            let text = if sorted { "Sortiert" } else { "Sortieren" };
            let rect = box_to(w - PAD - 28 - 20, y + 2, h - 4, text);
            c.control(rect, text, Action::Sort(col), Control::choice(sorted));
        }
    }
    c.control(
        (w - PAD - 88, c.height - 42, 88, 30),
        "Fertig",
        Action::Columns,
        Control::Primary,
    );
}

/// Kopf einer Spalte: Zahlen rechtsbündig wie ihre Werte, der Pfeil steht
/// auf der freien Seite.
fn column_head(c: &mut Canvas, v: &View, (col, x, cw): (Column, i64, i64)) {
    let name = col.label();
    let rect = (x, 80, cw, 28);
    let sorted = v.sort == Some(col);
    let style = if sorted {
        TextStyle::Strong
    } else {
        TextStyle::Normal
    };
    if col != Column::Spark && c.target(rect, Action::Sort(col)) {
        let back = (
            x + if col == Column::Symbol { -REACH } else { REACH },
            81,
            cw,
            26,
        );
        c.area(back, Ink::HoverBack, ROW_RADIUS);
    }
    let w = width(name, Face::Caption);
    let arrow = if col == Column::Symbol {
        c.text(rect, name, Face::Caption, style);
        x + w + 9
    } else {
        c.right(rect, name, Face::Caption, style);
        x + cw - w - 9
    };
    if sorted {
        let dir = if v.descending { 1.8 } else { -1.8 };
        c.chevron((arrow, 94), [(-3.6, -dir), (0., dir), (3.6, -dir)], true);
    }
}

/// Überschrift einer Gruppe; `shown` sind ihre gezeigten Zeilen.
fn group_head(c: &mut Canvas, list: &Watchlist, group: GroupId, shown: usize, (y, h): (i64, i64)) {
    let (name, collapsed, count) = match group {
        GroupId::User(g) => {
            let g = &list.groups()[g];
            (&*g.name, g.collapsed, g.items.len())
        }
        GroupId::Depot => (
            watchlist::DEPOT,
            list.depot_collapsed(),
            list.depot_shown().len(),
        ),
    };
    let count = if collapsed || list.view.filter == Filter::All {
        count
    } else {
        shown
    };
    let points = if collapsed {
        [(-1.8, -3.6), (1.8, 0.), (-1.8, 3.6)]
    } else {
        [(-3.6, -1.8), (0., 1.8), (3.6, -1.8)]
    };
    c.chevron((PAD + 4, y + h / 2), points, false);
    let x = PAD + 17;
    let w = c.fitted(
        (x, y, c.width / 2, h),
        name,
        Face::Caption,
        TextStyle::Normal,
    );
    c.text(
        (x + w + 5, y, 40, h),
        &count.to_string(),
        Face::Caption,
        TextStyle::Faint,
    );
}

/// Eine Zelle einer Symbolzeile. Farbe tragen nur Änderungen; der Abstand
/// zum Hoch ist nie positiv und bleibt darum grau.
fn cell(c: &mut Canvas, row: &Row<'_>, col: Column, r: UiBox, depot: bool) {
    let (x, y, cw, h) = r;
    match col {
        Column::Symbol => {
            let dot = row.label.held && !depot;
            let room = cw - if dot { 14 } else { 0 };
            let w = c.fitted(
                (x, y, room, h),
                &row.label.symbol,
                Face::Body,
                TextStyle::Strong,
            );
            if dot {
                c.dot((x + w + 5, y, 6, h), Ink::Icon);
            }
        }
        Column::Spark if row.spark.len() >= 2 => {
            spark(c, (x + 24, y + 9, cw - 24, h - 18), row.spark);
        }
        Column::Price => {
            let style = if row.label.stale {
                TextStyle::Normal
            } else {
                TextStyle::Strong
            };
            c.right(r, &row.label.price, Face::Mono, style);
        }
        _ => {
            let value = row.value(col);
            let text = if col == Column::Day && !row.label.change.is_empty() {
                Some(row.label.change.clone())
            } else {
                value.map(|p| format!("{p:+.2}%"))
            };
            let direction = if col == Column::Day && !row.label.stale {
                row.label.direction
            } else {
                match value {
                    Some(p) if p >= 0.005 => Direction::Up,
                    Some(p) if p <= -0.005 => Direction::Down,
                    _ => Direction::Flat,
                }
            };
            let style = match direction {
                _ if text.is_none() => TextStyle::Faint,
                _ if col == Column::High => TextStyle::Normal,
                Direction::Up => TextStyle::Up,
                Direction::Down => TextStyle::Down,
                Direction::Flat => TextStyle::Normal,
            };
            c.right(r, text.as_deref().unwrap_or("–"), Face::Mono, style);
        }
    }
}

pub(super) fn draw(
    c: &mut Canvas,
    list: &Watchlist,
    first: &mut usize,
    options: bool,
    drag: Option<Slot>,
    note: Option<&str>,
    index: &crate::research::Index,
) {
    let v = &list.view;
    if options {
        return draw_options(c, v);
    }
    let w = c.width;
    c.title("Marktübersicht");
    let rect = box_to(w - 46, 10, 28, "Spalten");
    c.button(rect, "Spalten", Action::Columns, false);
    let mut x = PAD;
    for f in Filter::ALL {
        let rect = box_from(x, 46, 28, f.label());
        c.button(rect, f.label(), Action::Filter(f), v.filter == f);
        x += rect.2 + 2;
    }
    if !v.is_ordered() {
        let rect = box_to(w - PAD, 46, 28, "Zurücksetzen");
        c.button(rect, "Zurücksetzen", Action::Reset, false);
    }
    let cols = columns(v, w);
    for &col in &cols {
        column_head(c, v, col);
    }
    c.area((PAD, 109, w - 2 * PAD, 1), Ink::Axis, 0.);
    let slots = list.slots();
    let h = 36;
    let visible = ((c.height - 151) / h).max(1) as usize;
    *first = (*first).min(slots.len().saturating_sub(visible));
    for (i, &slot) in slots.iter().skip(*first).take(visible).enumerate() {
        let y = 110 + i as i64 * h;
        let r = (REACH, y + 1, w - 2 * REACH, h - 2);
        let hover = c.target(r, Action::Row(slot));
        if hover {
            c.area(r, Ink::HoverBack, ROW_RADIUS);
        }
        if hover
            && let Some(from) = drag
            && from != slot
            && v.is_ordered()
        {
            // Innerhalb einer Gruppe rutscht der Zielindex beim Entfernen
            // der ursprünglichen Zeile nach oben.
            let after = match (from, slot) {
                (Slot::Item(a, i), Slot::Item(b, j)) => a == b && i < j,
                (Slot::Header(GroupId::User(a)), Slot::Header(GroupId::User(b))) => a < b,
                (Slot::Item(..), Slot::Header(_)) => true,
                _ => false,
            };
            let edge = if after { y + h - 2 } else { y };
            c.area((PAD, edge, w - 2 * PAD, 2), Ink::Accent, 0.);
        }
        if let Slot::Header(group) = slot {
            if i > 0 {
                c.area((PAD, y, w - 2 * PAD, 1), Ink::Axis, 0.);
            }
            let shown = slots[*first + i + 1..]
                .iter()
                .take_while(|s| matches!(s, Slot::Item(..)))
                .count();
            group_head(c, list, group, shown, (y, h));
            continue;
        }
        let Some(row) = list.market_row(slot) else {
            continue;
        };
        let depot = matches!(slot, Slot::Item(GroupId::Depot, _));
        if let Some(ticker) = list
            .item_at(slot)
            .and_then(crate::research::Ticker::from_item)
        {
            let field = (PAD - 6, y, NOTE_W + 2, h - 1);
            let filled = index.contains(&ticker);
            let hover = c.target(field, Action::Research(ticker));
            research_panel::note_icon(c.scene, c.rect(field), c.scale, hover, filled);
        }
        for &(col, x, cw) in &cols {
            cell(c, &row, col, (x, y, cw, h), depot);
        }
    }
    if slots.is_empty() {
        c.text(
            (14, 110, w - 28, c.height - 150),
            "Kein Symbol passt zum Filter",
            Face::Button,
            TextStyle::Normal,
        );
    }
    let hint = match (v.is_ordered(), w < 600) {
        (true, true) => "Klick öffnet, Ziehen ordnet um",
        (true, false) => {
            "Klick öffnet den Chart, Ziehen ordnet um. Kurse mit ~ sind berechnete Wochenendkurse."
        }
        (false, true) => "Zurücksetzen zeigt wieder alles",
        (false, false) => "„Zurücksetzen“ zeigt wieder alle Symbole in deiner Reihenfolge.",
    };
    c.footer(*first, visible, slots.len(), note.unwrap_or(hint));
}
