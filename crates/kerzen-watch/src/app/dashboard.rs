//! Modale Eingaben haben Vorrang vor den Chartkürzeln. Die Kursverarbeitung
//! für alle Fenster und die Alarmüberwachung laufen unverändert weiter.
use super::panel::{Action, Canvas, Hits, Page, contains};
use super::research_panel::Research;
use super::*;
use crate::research::Ticker;
use crate::watchlist::market::{Column, Filter, View};
use kw_core::{Face, Ink, Scene, topbar::UiBox, ui};
use kw_core::{sidebar::sort_mark_scene, ui::ui_width};

#[derive(Default)]
pub(super) struct Dashboard {
    pub page: Option<Page>,
    #[cfg(target_os = "macos")]
    pub mobile: mobile::Panel,
    pub(super) hits: Hits,
    pub(super) sidebar_notes: Hits,
    pub(super) research_index: crate::research::Index,
    research: Option<Research>,
    editor: Option<alarms::Editor>,
    readings: HashMap<u64, alarms::Reading>,
    first: usize,
    wheel: f64,
    pub columns: bool,
    pub drag: Option<(Slot, (f64, f64))>,
    pub dragging: bool,
    pub note: Option<&'static str>,
}

pub(super) fn dock_height(s: f64) -> i64 {
    (38. * s).round() as i64
}
/// Klickfelder über der Watchlist; das rechte ist breiter, weil dort auch
/// Filter und Sortierung stehen.
fn dock_boxes(l: &SidebarLayout) -> [UiBox; 2] {
    let h = dock_height(l.scale);
    let left = (88. * l.scale).round() as i64;
    [
        (l.x0, l.y0 - h, left, h),
        (l.x0 + left, l.y0 - h, l.width - left, h),
    ]
}
/// Name der Marktübersicht. Ordnet sie die Watchlist um, ohne dass deren
/// Spaltenköpfe es zeigen, steht der Grund dabei.
fn overview_title(view: &View) -> String {
    match (view.filter, view.sort) {
        (Filter::All, Some(col)) if Column::EXTRA.contains(&col) => {
            format!("Übersicht: {}", col.label())
        }
        (Filter::All, _) => "Übersicht".into(),
        (filter, _) => format!("Übersicht: {}", filter.label()),
    }
}
fn sidebar_actions(l: &SidebarLayout) -> impl Iterator<Item = (UiBox, Action)> {
    dock_boxes(l)
        .into_iter()
        .zip([Action::Open(Page::Alerts), Action::Open(Page::Market)])
        .chain(
            l.column_fields()
                .into_iter()
                .flatten()
                .zip([Column::Symbol, Column::Price, Column::Day].map(Action::Sort)),
        )
}

pub(super) fn dock(
    l: &SidebarLayout,
    mouse: Option<(f64, f64)>,
    store: &AlertStore,
    view: &View,
    scene: &mut Scene,
) {
    let h = dock_height(l.scale);
    ui::surface(
        scene,
        (l.x0, l.y0 - h, l.width, h),
        l.scale,
        0.,
        Ink::PanelBack,
    );
    // Zum Chart dieselbe Haarlinie wie an der Leiste darunter.
    for rect in [(l.x0, l.y0 - h, 1, h), (l.x0, l.y0 - 1, l.width, 1)] {
        ui::surface(scene, rect, l.scale, 0., Ink::Axis);
    }
    let px = |v: f64| (v * l.scale).round() as i64;
    for (i, (r, action)) in sidebar_actions(l).skip(2).enumerate() {
        let Action::Sort(col) = action else { continue };
        if contains(r, mouse) {
            let r = ui::inset(r, px(4.), px(3.));
            ui::surface(scene, r, l.scale, ui::ROW_RADIUS, Ink::HoverBack);
        }
        if view.sort == Some(col) {
            sort_mark_scene(l, i, view.descending, scene);
        }
    }
    // Dieselbe Zahl wie am Reiter der Alarmzentrale.
    let alarms = match store.all().len() {
        0 => "Alarme".to_owned(),
        n => format!("Alarme {n}"),
    };
    let market = overview_title(view);
    let filtered = market != "Übersicht";
    // Beide Texte stehen in der Flucht von Titel und „+ Aufnehmen“ darunter.
    let (left, right) = (l.x0 + l.pad_x, l.x0 + l.width - l.pad_x);
    for (i, (field, title)) in dock_boxes(l).into_iter().zip([alarms, market]).enumerate() {
        let pad = px(10.);
        let w = px(ui_width(&title, Face::Button)) + 2 * pad;
        let x = if i == 0 { left - pad } else { right + pad - w };
        ui::button(
            scene,
            (x, field.1 + px(5.), w, h - 2 * px(5.)),
            l.box_h,
            l.scale,
            &title,
            ui::Control::choice(i == 1 && filtered),
            contains(field, mouse),
        );
    }
}

impl Dashboard {
    pub(super) fn reset_rows(&mut self) {
        self.first = 0;
        self.drag = None;
        self.dragging = false;
        self.hits = Hits::default();
    }
    pub(super) fn row_at(&self, mouse: Option<(f64, f64)>) -> Option<Slot> {
        if let Some(Action::Row(slot)) = self.hits.hit(mouse) {
            Some(slot)
        } else {
            None
        }
    }

    fn show(&mut self, page: Option<Page>) {
        *self = Self {
            page,
            ..Self::default()
        };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        scene: &mut Scene,
        size: (u32, u32, f64),
        metrics: TextMetrics,
        mouse: Option<(f64, f64)>,
        store: &AlertStore,
        list: &Watchlist,
        can_create: bool,
        weekend_on: bool,
    ) {
        let Some(page) = self.page else {
            return;
        };
        if let Some(research) = self.research.as_mut() {
            let mut c = Canvas::new(scene, &mut self.hits, mouse, metrics, size, (748, 670));
            research.draw(&mut c, &mut self.first);
            return;
        }
        #[cfg(target_os = "macos")]
        if page == Page::Mobile {
            let mut c = Canvas::new(scene, &mut self.hits, mouse, metrics, size, (680, 426));
            self.mobile.draw(&mut c);
            return;
        }
        let max = if self.editor.is_some() || self.columns {
            (548, 348)
        } else if page == Page::Market {
            (1040, 750)
        } else {
            (880, 646)
        };
        let mut c = Canvas::new(scene, &mut self.hits, mouse, metrics, size, max);
        if let Some(editor) = &self.editor {
            editor.draw(&mut c, weekend_on);
        } else if page == Page::Market {
            market::draw(
                &mut c,
                list,
                &mut self.first,
                self.columns,
                self.drag.filter(|_| self.dragging).map(|d| d.0),
                self.note,
                &self.research_index,
            );
        } else {
            alarms::draw(
                &mut c,
                page,
                &mut self.first,
                store,
                &self.readings,
                can_create,
            );
        }
    }

    fn scroll(&mut self, amount: i32) {
        self.first = self
            .first
            .saturating_add_signed(amount as isize)
            .min(self.hits.max_scroll);
    }

    fn key(&mut self, key: &KeyEvent, m: ModifiersState) -> Option<Action> {
        if key.state != ElementState::Pressed {
            return None;
        }
        if key.logical_key == Key::Named(NamedKey::Escape) {
            return Some(
                if self.editor.is_some() || self.columns || self.drag.is_some() {
                    Action::Cancel
                } else {
                    Action::Close
                },
            );
        }
        if let Some(e) = &mut self.editor {
            if key.logical_key == Key::Named(NamedKey::Enter) {
                return Some(Action::Save);
            }
            if !m.control_key() && !m.super_key() {
                e.input(&key.logical_key, key.text.as_deref());
            }
            return None;
        }
        match key.logical_key {
            Key::Named(NamedKey::ArrowUp) => Some(Action::Scroll(-1)),
            Key::Named(NamedKey::ArrowDown) => Some(Action::Scroll(1)),
            Key::Named(NamedKey::PageUp) => Some(Action::Scroll(-8)),
            Key::Named(NamedKey::PageDown) => Some(Action::Scroll(8)),
            _ => None,
        }
    }
}

impl ChartWindow {
    pub(super) fn check_note(&mut self, now: Instant) -> Option<Instant> {
        if self.dashboard.research.is_none() || !self.is_visible_window() {
            return None;
        }
        let (next, changed) = self.dashboard.research.as_mut()?.check(now);
        if changed {
            self.dashboard.hits = Hits::default();
            self.dashboard.research_index = Default::default();
            self.want_frame();
        }
        Some(next)
    }

    fn active_sidebar(&self) -> Option<SidebarLayout> {
        if self.settings_open
            || self.layout_open
            || self.context_menu.is_some()
            || self.indicators_open
            || self.chart_style_open
            || self.entry.is_open()
        {
            return None;
        }
        self.sidebar()
    }

    pub(super) fn dock_hit(&self) -> Option<Action> {
        let side = self.active_sidebar()?;
        sidebar_actions(&side)
            .find_map(|(r, p)| contains(r, self.mouse).then_some(p))
            .or_else(|| self.dashboard.sidebar_notes.hit(self.mouse))
    }

    fn dashboard_input(&mut self, event: &WindowEvent) -> Option<Action> {
        let scale = self.scale().unwrap_or(1.);
        let pos = self.mouse;
        let d = &mut self.dashboard;
        let hit = d.hits.hit(pos);
        match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => d.key(event, self.modifiers),
            WindowEvent::CursorMoved { .. } => {
                if let (Some((_, (x, y))), Some((mx, my))) = (d.drag, pos)
                    && (x - mx).hypot(y - my) > 4. * scale
                {
                    d.dragging = true;
                }
                if let Some(g) = self.gfx.as_ref() {
                    g.window.set_cursor(if d.dragging {
                        CursorIcon::Grabbing
                    } else if hit.is_some() {
                        CursorIcon::Pointer
                    } else {
                        CursorIcon::Default
                    });
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let (Some(Action::Row(slot)), Some(mouse)) = (&hit, pos) {
                    d.drag = Some((*slot, mouse));
                    d.dragging = false;
                    return None;
                }
                if !contains(d.hits.bounds, pos) && d.hits.bounds.2 > 0 && pos.is_some() {
                    return Some(if d.editor.is_some() || d.columns {
                        Action::Cancel
                    } else {
                        Action::Close
                    });
                }
                hit
            }
            WindowEvent::MouseWheel { delta, .. } if d.editor.is_none() && !d.columns => {
                d.wheel += match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => -f64::from(*y),
                    winit::event::MouseScrollDelta::PixelDelta(p) => -p.y / (32. * scale),
                };
                let rows = d.wheel.trunc();
                d.wheel -= rows;
                Some(Action::Scroll(rows as i32))
            }
            _ => None,
        }
    }
}

impl App {
    pub(super) fn dashboard_event(&mut self, i: usize, event: &WindowEvent) -> bool {
        if !self.windows[i].can_switch() {
            return false;
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            #[cfg(target_os = "macos")]
            if self.windows[i].dashboard.page == Some(Page::Mobile) {
                self.windows[i].dashboard.mobile = self.mobile.panel();
            }
            if self.windows[i].dashboard.page == Some(Page::Alerts) {
                self.windows[i].dashboard.readings = self.readings();
            }
            return false;
        }
        let w = &mut self.windows[i];
        let open = w.dashboard.page.is_some();
        if matches!(event, WindowEvent::Focused(true)) {
            w.dashboard.research_index = Default::default();
            if let Some(view) = &mut w.dashboard.research {
                view.reload();
                w.dashboard.hits = Hits::default();
            }
            w.want_frame();
        }
        if matches!(
            event,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
        ) {
            w.dashboard.sidebar_notes = Hits::default();
        }
        let shortcut_page = match event {
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic: false,
                ..
            } if key.state == ElementState::Pressed
                && !key.repeat
                && w.modifiers.shift_key()
                && (if cfg!(target_os = "macos") {
                    w.modifiers.super_key()
                } else {
                    w.modifiers.control_key()
                }) =>
            {
                match key.key_without_modifiers() {
                    #[cfg(target_os = "macos")]
                    Key::Character(c) if c.eq_ignore_ascii_case("k") => Some(Page::Mobile),
                    Key::Character(c) if c.eq_ignore_ascii_case("a") => Some(Page::Alerts),
                    Key::Character(c) if c.eq_ignore_ascii_case("m") => Some(Page::Market),
                    Key::Character(c)
                        if c.eq_ignore_ascii_case("r")
                            && (!open || w.dashboard.page == Some(Page::Research)) =>
                    {
                        Some(Page::Research)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if !open && (w.drag_drawing.is_some() || w.pressed.is_some() || w.is_price_dragging()) {
            return false;
        }
        if !open
            && let WindowEvent::CursorMoved { position, .. } = event
            && let Some(l) = w.sidebar()
            && [w.mouse, Some((position.x, position.y))]
                .into_iter()
                .any(|m| {
                    sidebar_actions(&l).any(|(r, _)| contains(r, m))
                        || w.dashboard.sidebar_notes.hit(m).is_some()
                })
        {
            w.want_frame();
        }
        if !open
            && let WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } = event
            && let Some(action) = w.dock_hit()
        {
            self.dashboard_action(i, action);
            return true;
        }
        if !open
            && w.draft.is_none()
            && matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Right,
                    ..
                }
            )
            && let Some(side) = w.active_sidebar()
            && let Some(action) =
                research_panel::note_for_row(&side, &w.dashboard.sidebar_notes, w.mouse)
        {
            self.dashboard_action(i, action);
            return true;
        }
        if let Some(page) = shortcut_page {
            let same = w.dashboard.page == Some(page);
            self.dashboard_action(
                i,
                if same {
                    Action::Close
                } else {
                    Action::Open(page)
                },
            );
            return true;
        }
        if !open {
            return false;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => w.mouse = Some((position.x, position.y)),
            WindowEvent::CursorLeft { .. } => w.left_at = w.mouse.take(),
            WindowEvent::CursorEntered { .. } => w.mouse = w.left_at,
            WindowEvent::Focused(false)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => {
                w.dashboard.drag = None;
                w.dashboard.dragging = false;
                w.dashboard.hits = Hits::default();
                w.want_frame();
                return false;
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if w.dashboard.drag.is_some() => {
                self.market_release(i);
                return true;
            }
            WindowEvent::KeyboardInput { event: key, .. }
                if matches!(
                    shortcut(key, w.modifiers),
                    Some(Shortcut::CloseWindow | Shortcut::Quit)
                ) =>
            {
                return false;
            }
            WindowEvent::MouseWheel { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::PinchGesture { .. }
            | WindowEvent::KeyboardInput { .. } => {}
            _ => return false,
        }
        let action = w.dashboard_input(event);
        w.want_frame();
        if let Some(a) = action {
            self.dashboard_action(i, a);
        }
        true
    }

    pub(super) fn dashboard_action(&mut self, i: usize, action: Action) {
        #[cfg(target_os = "macos")]
        if let Action::Mobile(command) = action {
            self.mobile_command(command);
            return;
        }
        let w = &mut self.windows[i];
        w.want_frame();
        let mut changed = false;
        let action = if action == Action::Open(Page::Research) {
            let Some(ticker) = w
                .current()
                .current_item()
                .as_ref()
                .and_then(Ticker::from_item)
            else {
                return;
            };
            Action::Research(ticker)
        } else {
            action
        };
        match action {
            Action::Research(_) | Action::Open(_) => {
                w.settings_open = false;
                w.close_context_menu();
                w.close_indicator_menu();
                w.close_chart_style_menu();
                w.entry.cancel();
                w.layout_open = false;
                w.price_axis_click = None;
                if let Action::Research(ticker) = action {
                    let back =
                        (w.dashboard.page == Some(Page::Market)).then_some(w.dashboard.first);
                    w.dashboard.show(Some(Page::Research));
                    w.dashboard.research = Some(Research::new(ticker, back));
                } else if let Action::Open(page) = action {
                    w.dashboard.show(Some(page));
                }
            }
            Action::EditResearch | Action::ReloadResearch | Action::Source(_) => {
                w.dashboard.research_index = Default::default();
                if let Some(view) = &mut w.dashboard.research {
                    match action {
                        Action::EditResearch => view.edit(),
                        Action::ReloadResearch => view.reload(),
                        Action::Source(n) => view.link(n),
                        _ => unreachable!(),
                    }
                }
            }
            Action::Close => {
                if let Some(first) = w
                    .dashboard
                    .research
                    .as_ref()
                    .and_then(|view| view.market_first)
                {
                    w.dashboard.show(Some(Page::Market));
                    w.dashboard.first = first;
                    self.sync_market();
                    return;
                }
                w.dashboard.show(None);
                if let Some(g) = w.gfx.as_ref() {
                    g.window.set_cursor(CursorIcon::Default);
                }
                w.rehit();
            }
            Action::Cancel => {
                w.dashboard.editor = None;
                w.dashboard.columns = false;
                w.dashboard.drag = None;
                w.dashboard.dragging = false;
            }
            Action::Scroll(n) => {
                w.dashboard.scroll(n);
                return;
            }
            Action::New => {
                if let Some(sym) = w.current().alert_key() {
                    let price = w.current().chart.bars.last().map(|b| b.close);
                    w.dashboard.editor = Some(alarms::Editor::new(sym, price));
                }
            }
            Action::Edit(id) => {
                w.dashboard.editor = self
                    .alerts
                    .all()
                    .iter()
                    .find(|a| a.id == id)
                    .map(alarms::Editor::edit)
            }
            Action::Pause(id) => {
                if let Some(a) = self.alerts.all().iter().find(|a| a.id == id).cloned() {
                    let mut next = a.clone();
                    next.enabled = !a.enabled;
                    changed = self.alerts.replace(&a, next);
                }
            }
            Action::Chart(item, size) => {
                w.dashboard.show(None);
                // Bei Linienalarmen möglichst die bereits passende Zelle
                // aktivieren. Sonst die für die Geometrie nötige Größe laden.
                if let Some(size) = size
                    && let Some(k) = w.panes.iter().position(|p| {
                        p.current_item().as_ref() == Some(&item) && p.bar_size() == Some(size)
                    })
                {
                    w.activate(k);
                } else {
                    w.switch(item.wish());
                    if let Some(size) = size {
                        w.switch(Wish::BarSize(size));
                    }
                }
                w.rehit();
                self.sync_market();
                self.sync_prefetch(false);
                self.sync_option_quotes();
                self.sync_chart_sources();
                self.sync_weekend_quotes();
                return;
            }
            Action::Sort(_)
            | Action::Filter(_)
            | Action::Columns
            | Action::Toggle(_)
            | Action::Reset => {
                self.market_action(i, action);
                return;
            }
            _ => {
                if let Some(e) = &mut w.dashboard.editor
                    && e.act(action, &mut self.alerts)
                {
                    w.dashboard.editor = None;
                    changed = true;
                }
            }
        }
        w.dashboard.hits = Hits::default();
        #[cfg(target_os = "macos")]
        self.mobile_panel_closed();
        if changed {
            self.save_alerts();
            for w in &mut self.windows {
                w.want_frame();
            }
        }
        self.sync_market();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_ib::cache::SeriesKey;
    use kw_ib::prefetch::market::{Data, Update};
    use kw_ib::quotes::Quote;

    fn example() -> (Dashboard, AlertStore, Watchlist) {
        let mut d = Dashboard {
            page: Some(Page::Alerts),
            research_index: crate::research::Index::example(),
            ..Dashboard::default()
        };
        let mut store = AlertStore::default();
        let mut list =
            Watchlist::parse("[Indizes]\nALFA\nBETA\nGAMMA\n[Ideen]\nDELTA\nEPSI\nZETA\n");
        let mut quotes = vec![];
        for (i, key) in ["ALFA", "BETA", "GAMMA", "DELTA", "EPSI", "ZETA"]
            .into_iter()
            .enumerate()
        {
            let weekend = i == 3;
            let source = if weekend {
                PriceSource::WeekendQuote
            } else {
                PriceSource::IbQuote
            };
            let price = [132.75, 60.9, 492.75, 98.33, 46.94, 224.50][i];
            let change = [1.23, -0.27, 0.3, -1.89, 0.18, -0.80][i];
            let target = price + if change > 0. { 2.0 } else { -0.5 };
            let cond = if change > 0. {
                AlertCondition::CrossingUp
            } else {
                AlertCondition::CrossingDown
            };
            let id = store
                .add_price_alert(key, target, cond, i == 1, "".into())
                .unwrap();
            let original = store.all()[i].clone();
            let mut a = original.clone();
            a.enabled = i != 2;
            a.weekend = weekend;
            if i == 4 {
                a.target = kw_core::AlertTarget::Drawing {
                    drawing_id: 7,
                    log_scale: false,
                    bar_size: Some(BarSize::M5),
                };
            }
            if i == 0 {
                a.note = "Vortageshoch".into();
            }
            store.replace(&original, a);
            let tick = Tick::of(0.01);
            store.record(
                &[TriggeredAlert {
                    alert_id: id,
                    symbol: key.into(),
                    price,
                    target_price: target,
                    triggered_at: 1797091000 + i as i64 * 1000,
                    crossed_up: change > 0.,
                    note: String::new(),
                }],
                source,
                tick,
            );
            let status = [
                "Überwacht",
                "Überwacht",
                "Pausiert",
                "~ Wochenendkurs",
                "Chart 5m nicht offen",
                "Nur verzögerter Kurs",
            ][i];
            d.readings.insert(
                id,
                alarms::Reading {
                    price: (i != 5).then_some(price),
                    target: (i != 4).then_some(target),
                    status: status.into(),
                    tick,
                    active: i < 2 || weekend,
                    weekend,
                },
            );
            quotes.push(QuoteRow {
                key: key.into(),
                quote: Quote {
                    last: Some(price),
                    close: Some(price / (1. + change / 100.)),
                },
                min_tick: Some(0.01),
                status: QuoteStatus::Live,
                stale: false,
                delayed: false,
                name: None,
                unknown: false,
                premarket: false,
                last_ticks: vec![],
                con_id: Some(i as i64 + 1),
                generation: 1,
            });
            let series = SeriesKey {
                con_id: i as i64 + 1,
                bar_size: BarSize::D1,
                hours: kw_ib::cache::SeriesHours::Regular,
                continuous: false,
            };
            let values = [0.99, 1.04, 0.88, 1.22].map(|f| Some(price * f + i as f64));
            list.update_stats(Update {
                key: key.into(),
                series,
                epoch: 1,
                data: Data::Daily(values),
            });
            let closes = (0..60)
                .map(|k| {
                    let v = f64::from(k);
                    v * change / 8. + (v * 0.43).sin() + (v * 1.72).sin() * 0.43
                })
                .collect();
            list.update_stats(Update {
                key: key.into(),
                series: SeriesKey {
                    bar_size: BarSize::M5,
                    ..series
                },
                epoch: 1,
                data: Data::Session(closes),
            });
        }
        list.set_quotes(quotes);
        list.set_held(vec!["BETA".into(), "ZETA".into()]);
        (d, store, list)
    }

    fn panels(mut check: impl FnMut(&str, &Scene, (u32, u32, f64))) {
        for (w, h, s) in [(1100, 650, 1.), (606, 438, 1.5), (1540, 1030, 2.)] {
            let size = (w, h, s);
            let (mut d, store, mut list) = example();
            let l = SidebarLayout::with_top(w, h, dock_height(s), s, kw_render::metrics()).unwrap();
            // „leiste-filter“: Die Übersicht ordnet die Leiste sichtbar um,
            // der Zeiger steht auf „+ Aufnehmen“.
            for (name, filter) in [("leiste", Filter::All), ("leiste-filter", Filter::Down)] {
                let mut sidebar = Scene::default();
                let mut view = View::default();
                view.sort_by(Column::Day);
                view.filter = filter;
                list.view = view.clone();
                let filtered = filter != Filter::All;
                let current = Item::parse("BETA").filter(|_| filtered);
                kw_core::sidebar::sidebar_scene(
                    &l,
                    watchlist::TITLE,
                    &list.entries(current.as_ref()),
                    0,
                    Some(watchlist::HINT),
                    &mut sidebar,
                );
                kw_core::sidebar::add_mark_scene(&l, filtered, &mut sidebar);
                let links = research_panel::sidebar_notes(
                    &l,
                    &list,
                    &list.slots(),
                    &d.research_index,
                    0,
                    None,
                    &mut sidebar,
                );
                assert!(!links.buttons.is_empty());
                dock(&l, None, &store, &view, &mut sidebar);
                let title = if filtered {
                    "Übersicht: Verlierer"
                } else {
                    "Übersicht"
                };
                assert!(sidebar.labels.iter().any(|t| t.text == title));
                check(name, &sidebar, size);
            }
            for (r, action) in sidebar_actions(&l) {
                let center = ((r.0 + r.2 / 2) as f64, (r.1 + r.3 / 2) as f64);
                assert_eq!(
                    sidebar_actions(&l).find(|(b, _)| contains(*b, Some(center))),
                    Some((r, action))
                );
                assert!(l.row_at(center.0, center.1, 10, 0).is_none());
            }
            for (name, page) in [
                ("alarme", Page::Alerts),
                ("editor", Page::Alerts),
                ("editor-fehler", Page::Alerts),
                ("verlauf", Page::History),
                ("markt", Page::Market),
                ("markt-sortiert", Page::Market),
                ("markt-leer", Page::Market),
                ("spalten", Page::Market),
                ("research", Page::Research),
            ] {
                d.page = Some(page);
                d.first = 0;
                d.editor = name
                    .starts_with("editor")
                    .then(|| alarms::Editor::edit(&store.all()[0]));
                if name == "editor-fehler"
                    && let Some(e) = &mut d.editor
                {
                    let mut store = AlertStore::default();
                    e.act(Action::Weekend, &mut store);
                    e.act(Action::Repeat, &mut store);
                    e.input(&Key::Named(NamedKey::Delete), None);
                    assert!(!e.act(Action::Save, &mut store));
                }
                d.columns = name == "spalten";
                d.research = (name == "research").then(Research::example);
                list.view = View::default();
                // Der Zeiger steht auf einer Symbolzeile.
                let mut mouse = None;
                if name == "markt-sortiert" {
                    list.view.sort_by(Column::Week);
                    list.view.filter = Filter::Down;
                    mouse = Some((f64::from(w) / 2., f64::from(h) / 2. - 40. * s));
                } else if name == "markt-leer" {
                    list.view.filter = Filter::Held;
                    list.set_held(vec![]);
                }
                let mut scene = Scene::default();
                d.draw(
                    &mut scene,
                    size,
                    kw_render::metrics(),
                    mouse,
                    &store,
                    &list,
                    true,
                    true,
                );
                let (left, top, width, height) = d.hits.bounds;
                for (rect, action) in &d.hits.buttons {
                    let &(x, y, b, h) = rect;
                    assert!(
                        x >= left
                            && y >= top
                            && b > 0
                            && h > 0
                            && x + b <= left + width
                            && y + h <= top + height,
                        "{name} {w} {action:?} {rect:?}"
                    );
                }
                for t in scene.all_labels().filter(|t| t.face != Face::Mono) {
                    let used = if t.face == Face::Button {
                        0
                    } else {
                        t.left - t.clip.x0
                    };
                    let room = f64::from(t.clip.width) - f64::from(used);
                    let needed = (ui_width(&t.text, t.face) - 1.) * s;
                    assert!(needed <= room, "{name} {w}: {} {needed} {room}", t.text);
                }
                assert!(d.hits.buttons.iter().any(|(_, act)| *act == Action::Close));
                if name == "research" {
                    assert!(
                        scene
                            .all_labels()
                            .any(|t| t.text == "Bull Case" && t.style == TextStyle::Strong)
                    );
                    assert!(
                        d.hits
                            .buttons
                            .iter()
                            .any(|(_, a)| *a == Action::EditResearch)
                    );
                    if w == 1100 {
                        assert!(
                            scene
                                .all_labels()
                                .any(|t| t.text == "Bear Case" && t.style == TextStyle::Strong)
                        );
                        assert_eq!(
                            d.hits
                                .buttons
                                .iter()
                                .filter(|(_, a)| matches!(a, Action::Source(_)))
                                .count(),
                            2
                        );
                    }
                }
                if name == "alarme" {
                    assert!(
                        d.hits
                            .buttons
                            .iter()
                            .any(|(_, act)| matches!(act, Action::Pause(1)))
                    );
                    // Der Normalfall steht einmal oben, jede Zeile nennt nur
                    // einen Grund, aus dem ihr Alarm gerade ruht.
                    assert!(scene.all_labels().any(|t| t.text == "3 überwacht"));
                    assert!(scene.all_labels().any(|t| t.text.starts_with("Pausiert")));
                    if w == 1100 {
                        let chart = Action::Chart(Item::parse("EPSI").unwrap(), Some(BarSize::M5));
                        assert!(d.hits.buttons.iter().any(|(_, action)| *action == chart));
                    }
                }
                check(name, &scene, size);
            }
        }
    }

    #[test]
    fn notes_match_sorted_filtered_scrolled_rows_and_leave_chart_buttons_intact() {
        let (mut d, store, mut list) = example();
        list.view.sort_by(Column::Day);
        list.view.filter = crate::watchlist::market::Filter::Up;
        let slots = list.slots();
        let metrics = kw_render::metrics();
        let l = SidebarLayout::new(1080, 480, 1.25, metrics).unwrap();
        let mut scene = Scene::default();
        let links = research_panel::sidebar_notes(
            &l,
            &list,
            &slots,
            &d.research_index,
            1,
            None,
            &mut scene,
        );
        assert!(links.buttons.len() >= 2);
        for (i, &slot) in slots.iter().skip(1).enumerate() {
            let (x, y, w, h) = l.note_field(i);
            let pos = (x as f64 + 1., y as f64 + (h / 2) as f64);
            let want = list
                .item_at(slot)
                .and_then(Ticker::from_item)
                .map(Action::Research);
            assert_eq!(links.hit(Some(pos)), want);
            assert_eq!(
                research_panel::note_for_row(&l, &links, Some((pos.0 + 100., pos.1))),
                want
            );
            assert_eq!(
                research_panel::note_for_row(&l, &links, Some((l.x0 as f64 - 1., pos.1))),
                None
            );
            assert_eq!(links.hit(Some((pos.0 + w as f64, pos.1))), None);
        }
        d.page = Some(Page::Market);
        d.draw(
            &mut scene,
            (1080, 620, 1.0),
            metrics,
            None,
            &store,
            &list,
            true,
            true,
        );
        let mut found = 0;
        for (r, action) in &d.hits.buttons {
            if let Action::Research(ticker) = action {
                let x = (r.0 + 4) as f64;
                let y = (r.1 + 4) as f64;
                assert_eq!(d.hits.hit(Some((x, y))), Some(action.clone()));
                let Some(Action::Row(slot)) = d.hits.hit(Some((x + 38., y))) else {
                    panic!("Zeile fehlt")
                };
                assert_eq!(list.item_at(slot).unwrap().symbol, ticker.name());
                found += 1;
            }
        }
        assert_eq!(found, links.buttons.len());
    }

    #[test]
    fn notes_skip_headers_collapsed_groups_formulas_and_share_a_ticker() {
        let list =
            Watchlist::parse("[Erste]\nTEST\n=SPY/QQQ\n[Zweite] zu\nHIDDEN\n[Dritte]\nTEST@NYSE");
        let index = crate::research::Index::example();
        let l = SidebarLayout::new(1000, 620, 1., kw_render::metrics()).unwrap();
        let hits = research_panel::sidebar_notes(
            &l,
            &list,
            &list.slots(),
            &index,
            0,
            None,
            &mut Scene::default(),
        );
        assert_eq!(hits.buttons.len(), 2);
        assert_eq!(hits.buttons[0].1, hits.buttons[1].1);
        assert_ne!(hits.buttons[0].0, hits.buttons[1].0);
    }

    #[test]
    fn overview_names_what_reorders_the_watchlist_and_fits_its_field() {
        let mut view = View::default();
        assert_eq!(overview_title(&view), "Übersicht");
        // Den Pfeil zeigt schon der Spaltenkopf der Leiste.
        view.sort_by(Column::Day);
        assert_eq!(overview_title(&view), "Übersicht");
        view.sort_by(Column::Week);
        assert_eq!(overview_title(&view), "Übersicht: 1 Woche");
        view.filter = Filter::Held;
        assert_eq!(overview_title(&view), "Übersicht: Depot");
        let l = SidebarLayout::with_top(1200, 800, dock_height(1.), 1., kw_render::metrics());
        let l = l.unwrap();
        let room = (dock_boxes(&l)[1].2 - l.pad_x) as f64;
        for view in Filter::ALL
            .map(|filter| View {
                filter,
                ..View::default()
            })
            .into_iter()
            .chain(Column::EXTRA.map(|col| View {
                sort: Some(col),
                ..View::default()
            }))
        {
            let title = overview_title(&view);
            assert!(ui_width(&title, Face::Button) + 10. <= room, "{title}");
        }
    }

    #[test]
    fn dashboard_buttons_stay_inside_at_minimum_and_fractional_sizes() {
        panels(|_, _, _| {});
    }

    #[test]
    #[ignore = "Manuelle Bildprüfung mit synthetischen Kursen"]
    fn snapshot_dashboard() {
        let g = kw_render::Headless::new().expect("Grafikadapter");
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../captures/dashboard");
        std::fs::create_dir_all(&out).unwrap();
        for (theme, tag) in [(Theme::Standard, ""), (Theme::Black, "-schwarz")] {
            panels(|name, scene, size| {
                crate::snapshot::render_ppm(
                    &g,
                    size,
                    Palette::of_theme(theme),
                    scene,
                    &out.join(format!("{name}-{}{tag}.ppm", size.0)),
                )
            });
        }
    }
}
