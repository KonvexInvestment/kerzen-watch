//! Erweiterte Watchlist mit sortierbaren, ein- und ausblendbaren Spalten.
use super::panel::{Action, Canvas, Page};
use super::*;
use crate::watchlist::market::{Column, Filter, View};
use kw_core::{Direction, Face, Ink, Stroke, topbar::UiBox};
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
            w.dashboard.note = Some("Erst Sortierung und Filter lösen");
        } else if self.watchlist.move_slot(from, to) {
            self.watchlist.save();
            self.refresh_quotes();
            self.sync_prefetch(true);
            for w in &mut self.windows {
                w.dashboard.reset_rows();
                w.want_frame();
            }
        } else if from != to {
            w.dashboard.note = Some("Depot oder Doppeleintrag");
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

fn columns(v: &View, w: i64) -> Vec<(Column, i64, i64)> {
    let mut cols = vec![Column::Price, Column::Day];
    const SYMBOL_AND_GUTTERS: i64 = 128;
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
    let start = w - 14 - cell * cols.len() as i64;
    let mut result = vec![(Column::Symbol, 38, start - 38)];
    result.extend(
        cols.into_iter()
            .enumerate()
            .map(|(i, col)| (col, start + i as i64 * cell, cell)),
    );
    result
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
    let w = c.width;
    let v = &list.view;
    c.title(if options {
        "Watchlist · Spalten"
    } else {
        "Marktübersicht"
    });
    if options {
        let dy = ((c.height - 88) / 5).clamp(30, 46);
        for (i, col) in Column::EXTRA.into_iter().enumerate() {
            let y = 45 + i as i64 * dy;
            let name = match col {
                Column::Spark => "Intraday · 5-Minuten-Kurse",
                Column::High => "Abstand zum 52-Wochen-Hoch",
                _ => col.label(),
            };
            c.button(
                (15, y, w - 144, dy - 5),
                &format!("{}  {name}", if v.shown(col) { "✓" } else { "–" }),
                Action::Toggle(col),
                v.shown(col),
            );
            if v.shown(col) && col != Column::Spark {
                c.button(
                    (w - 120, y, 104, dy - 5),
                    "Sortieren",
                    Action::Sort(col),
                    v.sort == Some(col),
                );
            }
        }
        c.button(
            (w - 120, c.height - 40, 104, 28),
            "Fertig",
            Action::Columns,
            true,
        );
        return;
    }
    c.button((w - 140, 10, 90, 26), "Spalten", Action::Columns, false);
    let compact = w < 464;
    let reset_width = if compact { 78 } else { 110 };
    let button = ((w - reset_width - 28) / 4).min(100);
    for (i, (f, label)) in [
        (Filter::All, "Alle"),
        (Filter::Up, "Gewinner"),
        (Filter::Down, "Verlierer"),
        (Filter::Held, if compact { "Depot" } else { "Positionen" }),
    ]
    .into_iter()
    .enumerate()
    {
        c.button(
            (12 + i as i64 * button, 46, button - 3, 28),
            label,
            Action::Filter(f),
            v.filter == f,
        );
    }
    c.button(
        (w - reset_width - 14, 46, reset_width, 28),
        if compact { "Reset" } else { "Zurücksetzen" },
        Action::Reset,
        false,
    );
    let cols = columns(v, w);
    let slots = list.slots();
    let h = 36;
    let visible = ((c.height - 151) / h).max(1) as usize;
    *first = (*first).min(slots.len().saturating_sub(visible));
    for &(col, x, cw) in &cols {
        let name = col.label();
        if col == Column::Spark {
            c.text((x, 79, cw, 29), name, Face::Button, TextStyle::Normal);
        } else {
            let on = v.sort == Some(col);
            let dir = if !on {
                ""
            } else if v.descending {
                " ▼"
            } else {
                " ▲"
            };
            let rect = (x, 79, cw, 29);
            let hover = c.target(rect, Action::Sort(col));
            if hover {
                c.area(rect, Ink::HoverBack, 5.);
            }
            c.text(
                rect,
                &format!("{name}{dir}"),
                Face::Button,
                if on {
                    TextStyle::Accent
                } else {
                    TextStyle::Normal
                },
            );
        }
    }
    for (i, &slot) in slots.iter().skip(*first).take(visible).enumerate() {
        let y = 110 + i as i64 * h;
        let r = (10, y, w - 20, h - 1);
        let hover = c.target(r, Action::Row(slot));
        if hover || matches!(slot, Slot::Header(_)) {
            c.area(
                r,
                if hover {
                    Ink::HoverBack
                } else {
                    Ink::Background
                },
                5.,
            );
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
            c.area((11, edge, w - 22, 2), Ink::Accent, 0.);
        }
        if let Slot::Header(group) = slot {
            let (name, collapsed) = match group {
                GroupId::User(g) => (&*list.groups()[g].name, list.groups()[g].collapsed),
                GroupId::Depot => (watchlist::DEPOT, list.depot_collapsed()),
            };
            let arrow = if collapsed { "►" } else { "▼" };
            c.mono((21, y, 20, h), arrow, TextStyle::Accent);
            c.text((42, y, w - 60, h), name, Face::Body, TextStyle::Strong);
            continue;
        }
        let Some(row) = list.market_row(slot) else {
            continue;
        };
        if let Some(ticker) = list
            .item_at(slot)
            .and_then(crate::research::Ticker::from_item)
        {
            let field = (14, y, 24, h - 1);
            let filled = index.contains(&ticker);
            let hover = c.target(field, Action::Research(ticker));
            research_panel::note_icon(c.scene, c.rect(field), c.scale, hover, filled);
        }
        for &(col, x, cw) in &cols {
            let num = (x + 4, y, cw - 8, h);
            match col {
                Column::Symbol => {
                    let style = if row.label.held {
                        TextStyle::Drawing(DrawingColor::Amber)
                    } else {
                        TextStyle::Strong
                    };
                    c.mono(num, &row.label.symbol, style);
                }
                Column::Spark => {
                    if row.spark.len() < 2 {
                        c.text(num, "–", Face::Button, TextStyle::Normal);
                    } else {
                        spark(c, (x + 8, y + 7, cw - 16, h - 14), row.spark);
                    }
                }
                Column::Price => c.mono(
                    num,
                    &row.label.price,
                    if row.label.stale {
                        TextStyle::Normal
                    } else {
                        TextStyle::Strong
                    },
                ),
                _ => {
                    let value = row.value(col);
                    let dir = if col == Column::Day && !row.label.stale {
                        row.label.direction
                    } else if value.is_some_and(|x| x >= 0.005) {
                        Direction::Up
                    } else if value.is_some_and(|x| x <= -0.005) {
                        Direction::Down
                    } else {
                        Direction::Flat
                    };
                    let style = match dir {
                        Direction::Up => TextStyle::Up,
                        Direction::Down => TextStyle::Down,
                        _ => TextStyle::Normal,
                    };
                    let text = if col == Column::Day && !row.label.change.is_empty() {
                        row.label.change.clone()
                    } else {
                        value
                            .map(|p| format!("{p:+.2}%"))
                            .unwrap_or_else(|| "–".into())
                    };
                    if col == Column::Day && dir != Direction::Flat {
                        c.area((x + 4, y + 5, cw - 8, h - 10), Ink::Change(dir), 6.);
                    }
                    c.text(num, &text, Face::Button, style);
                }
            }
        }
    }
    if slots.is_empty() {
        c.text(
            (14, 110, w - 28, c.height - 150),
            "Keine Treffer",
            Face::Button,
            TextStyle::Normal,
        );
    }
    let narrow = w < 780;
    let hint = if !v.is_ordered() {
        if compact {
            "Reset für manuelle Reihenfolge"
        } else if narrow {
            "Zurücksetzen für manuelle Reihenfolge"
        } else {
            "Sortierung je Gruppe · Zurücksetzen für manuelle Reihenfolge · ~ Wochenende"
        }
    } else if narrow {
        "Spaltenkopf sortiert"
    } else {
        "Blatt öffnet Research   ·   Zeile öffnet Chart   ·   Ziehen zum Sortieren   ·   ~ Wochenende"
    };
    c.footer(*first, visible, slots.len(), note.unwrap_or(hint));
}
