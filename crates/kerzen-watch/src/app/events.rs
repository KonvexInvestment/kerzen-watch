//! Ereignisse eines Fensters (Maus, Größe, Skalierung, Sichtbarkeit).

use super::*;

impl ChartWindow {
    /// Ereignis dieses Fensters außer Schließen; `Err` beendet das
    /// Programm, `Some` ändert Watchlist, Zeichnungen, Raster oder Einstellungen.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn window_event(
        &mut self,
        event: WindowEvent,
        list: &Watchlist,
        drawings: &mut DrawingStore,
        alerts: &mut AlertStore,
        toast: Option<&ActiveToast>,
        portfolio: &Portfolio,
        settings: Settings,
    ) -> Result<Option<ListAction>, String> {
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Some((position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => self.left_at = self.mouse.take(),
            // Windows meldet beim Wiedereintritt auf denselben Pixel keine
            // Bewegung; die letzte Lage gilt dann weiter (Modulkopf von
            // `kw_core::nav`, Codex Raster R1).
            WindowEvent::CursorEntered { .. } if input::pointer() == Pointer::Physical => {
                self.mouse = self.left_at;
            }
            _ => {}
        }
        let scale = self.scale().unwrap_or(1.0);
        let topbar = self.topbar();
        let top_h = topbar.as_ref().map_or(0, |t| t.height);
        let toolrail = self.toolrail(top_h);
        let sidebar = self.sidebar();
        let cells = self.cells();
        let layout_pop = self.layout_popover(topbar.as_ref());
        let ind_menu = self.indicator_menu(topbar.as_ref());
        let style_menu = self.chart_style_menu(topbar.as_ref());
        let search_dd = self.search_dropdown(topbar.as_ref());
        let draw_bar = self.drawing_bar(&cells, drawings);
        let ctx_menu = self.context_menu_layout();
        if self.context_menu.is_some() && self.gfx.is_some() && ctx_menu.is_none() {
            self.context_menu = None;
            self.hover_context = None;
        }
        let toast_box = self.alert_toast_layout(topbar.as_ref(), sidebar, toast);
        let menu = if self.settings_open {
            self.settings_layout(&settings)
        } else {
            None
        };

        let on_toast = toast_box
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(t, (x, y))| t.contains(x, y));
        let on_ctx = ctx_menu
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(m, (x, y))| m.contains(x, y));
        let on_menu = menu
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(m, (x, y))| m.contains(x, y));
        let on_layout = layout_pop
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(p, (x, y))| p.contains(x, y));
        let on_ind_menu = ind_menu
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(m, (x, y))| m.contains(x, y));
        let on_style_menu = style_menu
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(m, (x, y))| m.contains(x, y));
        let on_search = search_dd
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|((d, ..), (x, y))| d.contains(x, y));
        let on_top = topbar
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(t, (x, y))| t.contains(x, y));
        let on_rail = toolrail
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(r, (x, y))| r.contains(x, y));
        let on_draw_bar = draw_bar
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|((b, ..), (x, y))| b.contains(x, y));
        let on_list = sidebar.zip(self.mouse).is_some_and(|(l, (x, y))| {
            l.contains(x) && y >= (l.y0 - dashboard::dock_height(l.scale)) as f64
        });

        let press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        );
        let right_press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            }
        );

        // 0. In-App-Alarm-Toast (oberste Ebene): Klick öffnet das Symbol,
        //    Klick auf `×` oder Rechtsklick schließt sofort.
        if let Some(t) = toast_box.as_ref()
            && on_toast
        {
            if press {
                self.price_axis_click = None;
                return match self.mouse.and_then(|(x, y)| t.hit(x, y)) {
                    Some(AlertToastHit::Dismiss) => Ok(Some(ListAction::DismissToast)),
                    Some(AlertToastHit::Focus) => {
                        Ok(toast.map(|a| ListAction::FocusToast(a.symbol.clone())))
                    }
                    None => Ok(None),
                };
            }
            if right_press {
                self.price_axis_click = None;
                return Ok(Some(ListAction::DismissToast));
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) {
                return Ok(None);
            }
        }

        let settings_hit = menu
            .as_ref()
            .zip(self.mouse)
            .and_then(|(m, (x, y))| m.hit(x, y));
        if settings_hit != self.hover_settings {
            self.hover_settings = settings_hit;
            self.want_frame();
        }

        // 1. Modales Menü der Einstellungen: Klick darin wählt, Klick daneben
        //    schließt; Rad und Pinch darüber bewegen keinen Chart.
        if let Some(m) = menu.as_ref() {
            match &event {
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.price_axis_click = None;
                    match self.mouse.and_then(|(x, y)| m.hit(x, y)) {
                        Some(SettingsHit::Theme(t)) => return Ok(Some(ListAction::Theme(t))),
                        Some(SettingsHit::Weekend(on)) => return Ok(Some(ListAction::Weekend(on))),
                        Some(SettingsHit::ExtendedHours(on)) => {
                            return Ok(Some(ListAction::ExtendedHours(on)));
                        }
                        Some(SettingsHit::Grid(on)) => return Ok(Some(ListAction::Grid(on))),
                        Some(SettingsHit::SessionBreaks(on)) => {
                            return Ok(Some(ListAction::SessionBreaks(on)));
                        }
                        Some(SettingsHit::KeyLevels(on)) => {
                            return Ok(Some(ListAction::KeyLevels(on)));
                        }
                        Some(SettingsHit::Positions(on)) => {
                            return Ok(Some(ListAction::Positions(on)));
                        }
                        Some(SettingsHit::AlertSound(on)) => {
                            return Ok(Some(ListAction::AlertSound(on)));
                        }
                        Some(SettingsHit::Close) => self.toggle_settings(&settings),
                        None if !on_menu => self.toggle_settings(&settings),
                        None => {}
                    }
                    return Ok(None);
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Right,
                    ..
                } if !on_menu => {
                    self.toggle_settings(&settings);
                    return Ok(None);
                }
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. } if on_menu => {
                    return Ok(None);
                }
                _ => {}
            }
        }

        // 1b. Rechtsklick-Kontextmenü im Chart.
        if let Some(cm) = ctx_menu.as_ref() {
            let next_hc = if on_ctx {
                self.mouse.and_then(|(x, y)| cm.hit(x, y))
            } else {
                None
            };
            if next_hc != self.hover_context {
                self.hover_context = next_hc;
                self.want_frame();
            }
            if press {
                self.price_axis_click = None;
                if let Some(idx) = self.mouse.and_then(|(x, y)| cm.hit(x, y))
                    && let Some((pane, action)) =
                        self.context_menu
                            .as_ref()
                            .and_then(|m| match m.entries.get(idx) {
                                Some(ContextEntry::Item { action, .. }) => {
                                    Some((m.pane, action.clone()))
                                }
                                _ => None,
                            })
                {
                    return Ok(self.execute_context_action(
                        pane, action, &cells, scale, drawings, alerts, settings,
                    ));
                }
                self.close_context_menu();
                return Ok(None);
            }
            if right_press {
                self.price_axis_click = None;
                self.close_context_menu();
                if !on_ctx
                    && !on_menu
                    && !on_layout
                    && !on_ind_menu
                    && !on_style_menu
                    && !on_search
                    && !on_top
                    && !on_rail
                    && !on_draw_bar
                    && !on_list
                    && !on_toast
                    && let Some((i, _)) = self.under_mouse(&cells)
                    && let Some(pos) = self.mouse
                {
                    self.activate(i);
                    self.open_context_menu(i, pos, &cells, scale, drawings, alerts, settings);
                }
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) && on_ctx
            {
                return Ok(None);
            }
        } else if self.hover_context.take().is_some() {
            self.want_frame();
        }

        // 2. Layout-Popover unter der Kopfleiste.
        if let Some(pop) = layout_pop.as_ref() {
            let next_hl = if on_layout {
                self.mouse.and_then(|(x, y)| pop.hit(x, y))
            } else {
                None
            };
            if next_hl != self.hover_layout {
                self.hover_layout = next_hl;
                self.want_frame();
            }
            if press {
                self.price_axis_click = None;
                if let Some(hit) = self.mouse.and_then(|(x, y)| pop.hit(x, y)) {
                    match hit {
                        LayoutPopoverHit::Grid(grid) => {
                            self.layout_open = false;
                            self.hover_layout = None;
                            self.want_frame();
                            return Ok(Some(ListAction::Raster(grid)));
                        }
                        LayoutPopoverHit::SyncToggle => {
                            self.same_size = !self.same_size;
                            if self.same_size
                                && let Some(size) = self.current().bar_size()
                            {
                                self.switch_size(self.active, size);
                            }
                            self.want_frame();
                            return Ok(Some(ListAction::SameSize));
                        }
                        LayoutPopoverHit::SyncSymbol => {
                            self.toggle_sync_symbol();
                            self.want_frame();
                            return Ok(Some(ListAction::GridSync));
                        }
                        LayoutPopoverHit::SyncCrosshair => {
                            self.sync_crosshair = !self.sync_crosshair;
                            for p in &mut self.panes {
                                p.drawn_cross = None;
                            }
                            self.want_frame();
                            return Ok(Some(ListAction::GridSync));
                        }
                    }
                }
                if !on_layout {
                    self.layout_open = false;
                    self.hover_layout = None;
                    self.want_frame();
                }
                return Ok(None);
            }
            if right_press {
                self.layout_open = false;
                self.hover_layout = None;
                self.want_frame();
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) && on_layout
            {
                return Ok(None);
            }
        } else if self.hover_layout.take().is_some() {
            self.want_frame();
        }

        // Die markierte Zeile der Menüs „Indikatoren“ und Darstellung folgt
        // nur Mausbewegungen, damit eine mit ↑/↓ gewählte Zeile bei Tasten
        // stehen bleibt.
        let pointer = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::CursorEntered { .. }
        );

        // 2b. Menü „Indikatoren“: Klick auf eine Zeile schaltet die Art in
        //     der aktiven Zelle um, das Menü bleibt offen; Klick daneben
        //     schließt.
        if let Some(m) = ind_menu.as_ref() {
            let next = if on_ind_menu {
                self.mouse.and_then(|(x, y)| m.hit(x, y))
            } else {
                None
            };
            if pointer && next != self.hover_indicator {
                self.hover_indicator = next;
                self.want_frame();
            }
            if press {
                self.price_axis_click = None;
                if let Some(entry) = self.mouse.and_then(|(x, y)| m.hit(x, y)) {
                    return Ok(self
                        .toggle_indicator(entry, false)
                        .then_some(ListAction::Indicators));
                }
                if !on_ind_menu {
                    self.close_indicator_menu();
                }
                return Ok(None);
            }
            if right_press {
                self.close_indicator_menu();
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) && on_ind_menu
            {
                return Ok(None);
            }
        } else if self.hover_indicator.take().is_some() {
            self.want_frame();
        }

        // 2c. Menü der Darstellung: Klick auf eine Zeile wählt die Art für
        //     die aktive Zelle und schließt das Menü; Klick daneben schließt.
        if let Some(m) = style_menu.as_ref() {
            let next = if on_style_menu {
                self.mouse.and_then(|(x, y)| m.hit(x, y))
            } else {
                None
            };
            if pointer && next != self.hover_chart_style {
                self.hover_chart_style = next;
                self.want_frame();
            }
            if press {
                self.price_axis_click = None;
                if let Some(style) = self.mouse.and_then(|(x, y)| m.hit(x, y)) {
                    self.close_chart_style_menu();
                    return Ok(self
                        .set_chart_style(self.active, style)
                        .then_some(ListAction::ChartStyle));
                }
                if !on_style_menu {
                    self.close_chart_style_menu();
                }
                return Ok(None);
            }
            if right_press {
                self.close_chart_style_menu();
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) && on_style_menu
            {
                return Ok(None);
            }
        } else if self.hover_chart_style.take().is_some() {
            self.want_frame();
        }

        // 3. Such-Dropdown unter dem Symbolfeld.
        if let Some((dd, ..)) = search_dd.as_ref() {
            let next_hs = if on_search {
                self.mouse.and_then(|(x, y)| dd.choice_at(x, y))
            } else {
                None
            };
            if next_hs != self.hover_search {
                self.hover_search = next_hs;
                self.want_frame();
            }
            if press {
                self.price_axis_click = None;
                if let Some(idx) = self.mouse.and_then(|(x, y)| dd.choice_at(x, y)) {
                    if let Some(wish) = self.entry.submit_choice(idx) {
                        self.hover_search = None;
                        self.want_frame();
                        match wish {
                            Wish::Group(name) => return Ok(Some(ListAction::Group(name))),
                            Wish::Raster(grid) => return Ok(Some(ListAction::Raster(grid))),
                            other => {
                                self.switch(other);
                                return Ok(Some(ListAction::Search(String::new())));
                            }
                        }
                    }
                    return Ok(None);
                }
                let on_sym = topbar
                    .as_ref()
                    .zip(self.mouse)
                    .and_then(|(t, (x, y))| t.hit(x, y))
                    == Some(TopBarHit::SymbolSearch);
                if on_search || on_sym {
                    return Ok(None);
                }
                self.entry.cancel();
                self.hover_search = None;
                self.want_frame();
                return Ok(Some(ListAction::Search(String::new())));
            }
            if right_press {
                self.entry.cancel();
                self.hover_search = None;
                self.want_frame();
                return Ok(Some(ListAction::Search(String::new())));
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) && on_search
            {
                return Ok(None);
            }
        } else if self.hover_search.take().is_some() {
            self.want_frame();
        }

        let modal_open = menu.is_some()
            || ctx_menu.is_some()
            || layout_pop.is_some()
            || ind_menu.is_some()
            || style_menu.is_some()
            || search_dd.is_some();
        let on_ui = on_toast
            || on_ctx
            || on_menu
            || on_layout
            || on_ind_menu
            || on_style_menu
            || on_search
            || on_top
            || on_rail
            || on_draw_bar
            || on_list;
        // Über Chrom oder Menüs gibt es keine Zelle unter der Maus (kein
        // Fadenkreuz dahinter); ein laufendes Ziehen bekommt das Loslassen
        // trotzdem über `ChartWindow::route`.
        let under = self.under_mouse(&cells).filter(|_| !on_ui);
        let auto_hit = (!on_ui)
            .then(|| self.auto_button_at(&cells, scale))
            .flatten();
        let log_hit = (!on_ui)
            .then(|| self.log_button_at(&cells, scale))
            .flatten();
        let price_axis_hit = (!on_ui)
            .then(|| self.price_axis_at(&cells, scale))
            .flatten();
        let target_hit = (!on_ui).then(|| self.target_at(&cells)).flatten();

        // Hover-Zustände der Chrom-Leisten und der Zeichnungen nachführen.
        let dragging = self.drag_drawing.is_some();
        let drafting = self.draft.is_some();
        let panning = self.pressed.is_some() && !dragging && !drafting;
        let active_hover = !modal_open && !dragging && !drafting && !panning;

        let new_hover_top = if active_hover && on_top {
            topbar
                .as_ref()
                .zip(self.mouse)
                .and_then(|(t, (x, y))| t.hit(x, y))
        } else {
            None
        };
        let new_hover_rail = if active_hover && on_rail {
            toolrail
                .as_ref()
                .zip(self.mouse)
                .and_then(|(r, (x, y))| r.hit(x, y))
        } else {
            None
        };
        let new_hover_draw_bar = if active_hover && on_draw_bar {
            draw_bar
                .as_ref()
                .zip(self.mouse)
                .and_then(|((b, ..), (x, y))| b.hit(x, y))
        } else {
            None
        };
        let (new_hover_list_row, new_hover_list_add) = if active_hover && on_list {
            match (sidebar, self.mouse) {
                (Some(l), Some((x, y))) => {
                    if l.add_at(x, y) {
                        (None, true)
                    } else {
                        (l.row_at(x, y, list.slots().len(), self.list_first), false)
                    }
                }
                _ => (None, false),
            }
        } else {
            (None, false)
        };
        let new_hover_auto = active_hover.then(|| auto_hit.map(|(i, ..)| i)).flatten();
        let new_hover_log = active_hover.then(|| log_hit.map(|(i, ..)| i)).flatten();
        let new_hover_jump = active_hover
            .then_some(match target_hit {
                Some((i, TargetTag::JumpToLatest)) => Some(i),
                _ => None,
            })
            .flatten();
        if (
            new_hover_top,
            new_hover_rail,
            new_hover_draw_bar,
            new_hover_list_row,
            new_hover_list_add,
            new_hover_auto,
            new_hover_log,
            new_hover_jump,
        ) != (
            self.hover_top,
            self.hover_rail,
            self.hover_draw_bar,
            self.hover_list_row,
            self.hover_list_add,
            self.hover_auto,
            self.hover_log,
            self.hover_jump,
        ) {
            self.hover_top = new_hover_top;
            self.hover_rail = new_hover_rail;
            self.hover_draw_bar = new_hover_draw_bar;
            self.hover_list_row = new_hover_list_row;
            self.hover_list_add = new_hover_list_add;
            self.hover_auto = new_hover_auto;
            self.hover_log = new_hover_log;
            self.hover_jump = new_hover_jump;
            self.want_frame();
        }

        // Zeichnung unter der Maus (nur im Fadenkreuz-Modus außerhalb von Chrom).
        match &event {
            WindowEvent::CursorMoved { .. } if !dragging && !drafting => {
                let next_hit = if !on_ui && !panning && self.tool == DrawTool::Crosshair {
                    self.drawing_hit_at(drawings, &cells)
                } else {
                    None
                };
                if next_hit != self.hovered_drawing {
                    self.hovered_drawing = next_hit;
                    self.want_frame();
                }
            }
            WindowEvent::CursorLeft { .. } if self.hovered_drawing.take().is_some() => {
                self.want_frame();
            }
            _ => {}
        }

        // Mauszeiger passend zum Kontext.
        let release = matches!(input::translate(&event), Some(Input::Release));
        let price_dragging = !release && self.is_price_dragging();
        let over_auto = (auto_hit.is_some() || log_hit.is_some() || target_hit.is_some())
            && !drafting
            && (!panning || release);
        let over_price = price_axis_hit.is_some() && !drafting && (!panning || release);
        let cursor_icon = if let Some((_, ref drag, _)) = self.drag_drawing {
            match drag.handle {
                HandleKind::Body => match drag.origin {
                    DrawingShape::HorizontalLine { .. } => CursorIcon::NsResize,
                    DrawingShape::VerticalLine { .. } => CursorIcon::EwResize,
                    _ => CursorIcon::Grabbing,
                },
                HandleKind::ChannelOffset => CursorIcon::NsResize,
                HandleKind::AnchorA | HandleKind::AnchorB | HandleKind::RectCorner { .. } => {
                    CursorIcon::Move
                }
            }
        } else if price_dragging {
            CursorIcon::NsResize
        } else if on_toast {
            CursorIcon::Pointer
        } else if on_ctx {
            if self.hover_context.is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else if on_menu || on_layout || on_ind_menu || on_style_menu || on_search {
            if settings_hit.is_some()
                || self.hover_layout.is_some()
                || self.hover_indicator.is_some()
                || self.hover_chart_style.is_some()
                || self.hover_search.is_some()
            {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else if on_top {
            match self.hover_top {
                Some(TopBarHit::SymbolSearch) => CursorIcon::Text,
                Some(_) => CursorIcon::Pointer,
                None => CursorIcon::Default,
            }
        } else if on_rail {
            if self.hover_rail.is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else if on_draw_bar {
            if self.hover_draw_bar.is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else if on_list {
            if self.hover_list_row.is_some() || self.hover_list_add || self.dock_hit().is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else if over_auto {
            CursorIcon::Pointer
        } else if over_price {
            CursorIcon::NsResize
        } else if self.tool != DrawTool::Crosshair || drafting {
            CursorIcon::Crosshair
        } else if let Some((pi, hit)) = self.hovered_drawing {
            let shape = self
                .panes
                .get(pi)
                .and_then(Pane::drawing_key)
                .and_then(|k| drawings.find(&k, hit.id))
                .map(|d| &d.shape);
            match hit.handle {
                HandleKind::Body => match shape {
                    Some(DrawingShape::HorizontalLine { .. }) => CursorIcon::NsResize,
                    Some(DrawingShape::VerticalLine { .. }) => CursorIcon::EwResize,
                    _ => CursorIcon::Grab,
                },
                HandleKind::ChannelOffset => CursorIcon::NsResize,
                HandleKind::AnchorA | HandleKind::AnchorB | HandleKind::RectCorner { .. } => {
                    CursorIcon::Move
                }
            }
        } else {
            CursorIcon::Crosshair
        };
        self.set_cursor_icon(cursor_icon);

        if (press || right_press) && on_ui {
            self.price_axis_click = None;
        }

        // 4. Kopfleiste (Klick / Rad / Pinch).
        if on_top && !dragging && !panning {
            if press {
                if let Some(hit) = topbar
                    .as_ref()
                    .zip(self.mouse)
                    .and_then(|(t, (x, y))| t.hit(x, y))
                {
                    match hit {
                        TopBarHit::SymbolSearch if self.can_switch() => {
                            self.entry.open();
                            self.layout_open = false;
                            self.close_indicator_menu();
                            self.close_chart_style_menu();
                            self.want_frame();
                        }
                        TopBarHit::BarSize(size) if self.can_switch() => {
                            self.switch_size(self.active, size);
                        }
                        TopBarHit::ExtendedHours if self.can_switch() => {
                            return Ok(Some(ListAction::ExtendedHours(!settings.extended_hours)));
                        }
                        TopBarHit::Continuous if self.can_switch() => {
                            let on = self.current().continuous_toggle() == Some(false);
                            self.want_frame();
                            return Ok(self
                                .set_continuous(self.active, on)
                                .then_some(ListAction::Continuous));
                        }
                        TopBarHit::LayoutToggle if self.can_switch() => {
                            if self.layout_open {
                                self.layout_open = false;
                            } else {
                                self.layout_open = true;
                                if self.layout_popover(topbar.as_ref()).is_none() {
                                    self.layout_open = false;
                                }
                            }
                            self.close_indicator_menu();
                            self.close_chart_style_menu();
                            self.entry.cancel();
                            self.want_frame();
                        }
                        TopBarHit::SyncToggle if self.can_switch() => {
                            self.same_size = !self.same_size;
                            if self.same_size
                                && let Some(size) = self.current().bar_size()
                            {
                                self.switch_size(self.active, size);
                            }
                            self.want_frame();
                            return Ok(Some(ListAction::SameSize));
                        }
                        TopBarHit::ToggleList if self.can_switch() => {
                            self.list = !self.list;
                            if self.pressed.is_none() {
                                self.rehit();
                            }
                            self.want_frame();
                            return Ok(Some(ListAction::ToggleList));
                        }
                        TopBarHit::Settings => self.toggle_settings(&settings),
                        TopBarHit::Indicators => {
                            self.indicators_open = !self.indicators_open;
                            self.hover_indicator = None;
                            self.layout_open = false;
                            self.close_chart_style_menu();
                            self.entry.cancel();
                            self.want_frame();
                        }
                        TopBarHit::ChartStyle => {
                            self.chart_style_open = !self.chart_style_open;
                            self.hover_chart_style = None;
                            self.layout_open = false;
                            self.close_indicator_menu();
                            self.entry.cancel();
                            self.want_frame();
                        }
                        _ => {}
                    }
                }
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) {
                return Ok(None);
            }
        }

        // 5. Linke Werkzeugleiste (Klick / Rad / Pinch).
        if on_rail && !dragging && !panning {
            if press {
                if let Some(hit) = toolrail
                    .as_ref()
                    .zip(self.mouse)
                    .and_then(|(r, (x, y))| r.hit(x, y))
                {
                    match hit {
                        RailHit::Tool(t) => {
                            self.tool = t;
                            self.draft = None;
                            self.measure = None;
                            self.hovered_drawing = None;
                            self.want_frame();
                        }
                        RailHit::ToggleMagnet => {
                            self.magnet = !self.magnet;
                            self.want_frame();
                        }
                        RailHit::ToggleStay => {
                            self.stay_in_tool = !self.stay_in_tool;
                            self.want_frame();
                        }
                        RailHit::ToggleHidden => {
                            self.drawings_hidden = !self.drawings_hidden;
                            if self.drawings_hidden {
                                self.selected_drawing = None;
                                self.hovered_drawing = None;
                                self.draft = None;
                            }
                            self.want_frame();
                        }
                        RailHit::Delete => {
                            let active_key = self.current().drawing_key();
                            let active_selected = self
                                .selected_drawing
                                .as_ref()
                                .is_some_and(|(k, _)| active_key.as_deref() == Some(k.as_str()));
                            if active_selected
                                && let Some((key, id)) = self.selected_drawing.take()
                                && drawings.remove(&key, id)
                            {
                                self.hovered_drawing = None;
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            } else if let Some(key) = active_key
                                && drawings.clear_symbol(&key)
                            {
                                self.selected_drawing = None;
                                self.hovered_drawing = None;
                                self.draft = None;
                                self.measure = None;
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            }
                        }
                        RailHit::ScrollUp => {
                            let next = self.rail_scroll.saturating_sub(2);
                            if next != self.rail_scroll {
                                self.rail_scroll = next;
                                self.want_frame();
                            }
                        }
                        RailHit::ScrollDown => {
                            let max_first = toolrail.as_ref().map_or(0, |r| r.max_first);
                            let next = (self.rail_scroll + 2).min(max_first);
                            if next != self.rail_scroll {
                                self.rail_scroll = next;
                                self.want_frame();
                            }
                        }
                    }
                }
                return Ok(None);
            }
            if let WindowEvent::MouseWheel { delta, .. } = &event {
                if let Some(rail) = toolrail.as_ref()
                    && rail.max_first > 0
                {
                    let step_px = (33.0 * scale).max(16.0);
                    let steps = match *delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => -(y.round() as i64),
                        winit::event::MouseScrollDelta::PixelDelta(p) => {
                            self.rail_scroll_px -= p.y;
                            let s = (self.rail_scroll_px / step_px).trunc();
                            self.rail_scroll_px -= s * step_px;
                            s as i64
                        }
                    };
                    let next = (rail.first as i64 + steps).clamp(0, rail.max_first as i64) as usize;
                    if next != self.rail_scroll {
                        self.rail_scroll = next;
                        self.want_frame();
                    }
                }
                return Ok(None);
            }
            if matches!(event, WindowEvent::PinchGesture { .. }) {
                return Ok(None);
            }
        }

        // 6. Schwebende Kontextleiste der markierten Zeichnung.
        if on_draw_bar && !dragging && !panning {
            if press {
                if let Some(((bar_l, key, drawing), (x, y))) = draw_bar.as_ref().zip(self.mouse)
                    && let Some(hit) = bar_l.hit(x, y)
                {
                    match hit {
                        DrawingBarHit::Color(c) => {
                            self.draw_color = c;
                            if drawings.set_color(key, drawing.id, c) {
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            }
                        }
                        DrawingBarHit::ToggleStyle => {
                            if let Some(st) = drawings.toggle_style(key, drawing.id) {
                                self.draw_style = st;
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            }
                        }
                        DrawingBarHit::ToggleWidth => {
                            if let Some(w) = drawings.toggle_width(key, drawing.id) {
                                self.draw_width = w;
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            }
                        }
                        DrawingBarHit::Delete => {
                            if drawings.remove(key, drawing.id) {
                                self.selected_drawing = None;
                                self.hovered_drawing = None;
                                self.want_frame();
                                return Ok(Some(ListAction::Drawings));
                            }
                        }
                    }
                }
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) {
                return Ok(None);
            }
        }

        // 7. Watchlist-Leiste rechts.
        if on_list && !dragging && !panning {
            match &event {
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    if let (Some(l), Some((x, y))) = (sidebar, self.mouse)
                        && l.add_at(x, y)
                    {
                        return Ok(self.current().current_item().map(ListAction::Add));
                    }
                    let slots = list.slots();
                    let slot = match (sidebar, self.mouse) {
                        (Some(l), Some((x, y))) => l
                            .row_at(x, y, slots.len(), self.list_first)
                            .and_then(|k| slots.get(k).copied()),
                        _ => None,
                    };
                    if let Some(Slot::Header(group)) = slot {
                        return Ok(Some(ListAction::Toggle(group)));
                    }
                    let item = slot.and_then(|s| list.item_at(s));
                    let current = self.current().current_item();
                    if let Some(item) = item.filter(|i| {
                        Some(*i) != current.as_ref() || (self.sync_symbol && self.panes.len() > 1)
                    }) {
                        self.switch(item.wish());
                    }
                    return Ok(None);
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let rows = match *delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => -(y.round() as i64),
                        winit::event::MouseScrollDelta::PixelDelta(p) => {
                            let row_h = sidebar.map_or(1, |l| l.row_h.max(1)) as f64;
                            self.list_scroll_px -= p.y;
                            let rows = (self.list_scroll_px / row_h).trunc();
                            self.list_scroll_px -= rows * row_h;
                            rows as i64
                        }
                    };
                    self.scroll_list(rows, list);
                    return Ok(None);
                }
                WindowEvent::PinchGesture { .. } => return Ok(None),
                _ => {}
            }
        }

        // 7a. Klickflächen im Chart (× der Indikator-Legende und „»“ zum Ende).
        if press
            && !dragging
            && !drafting
            && !panning
            && let Some((i, tag)) = target_hit
        {
            self.activate(i);
            self.price_axis_click = None;
            match tag {
                TargetTag::RemoveIndicator(k) => {
                    let mut list = self.panes[i].indicators.list();
                    if k < list.len() {
                        list.remove(k);
                    }
                    return Ok(self
                        .set_indicators(i, &list)
                        .then_some(ListAction::Indicators));
                }
                TargetTag::JumpToLatest => {
                    if let Some(&cell) = cells.get(i)
                        && self.panes[i].jump_to_latest(cell, scale)
                    {
                        self.hover_jump = None;
                        self.set_cursor_icon(CursorIcon::Crosshair);
                        self.want_frame();
                    }
                    return Ok(None);
                }
            }
        }

        // 7b. Schaltflächen „Log“ und „Auto“ in der Ecke unter der Preisachse.
        if let Some((i, cell, _)) = log_hit
            && !dragging
            && !drafting
            && !panning
        {
            if press {
                self.activate(i);
                self.price_axis_click = None;
                let next = !self.panes[i].log_scale();
                if self.panes[i].set_log_scale(cell, scale, next) {
                    self.want_frame();
                    return Ok(Some(ListAction::LogScale));
                }
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) {
                return Ok(None);
            }
        }
        if let Some((i, cell, _)) = auto_hit
            && !dragging
            && !drafting
            && !panning
        {
            if press {
                self.activate(i);
                self.price_axis_click = None;
                if self.panes[i].reset_price_scale(cell, scale) {
                    self.hover_auto = None;
                    self.set_cursor_icon(CursorIcon::Crosshair);
                    self.want_frame();
                }
                return Ok(None);
            }
            if matches!(
                event,
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
            ) {
                return Ok(None);
            }
        }

        // 7c. Doppelklick auf die Preisachse setzt auf automatische Skalierung zurück.
        if press && !dragging && !drafting && !panning {
            if let Some((i, cell)) = price_axis_hit {
                let is_double = self.price_axis_click.is_some_and(|(pi, at, pos)| {
                    pi == i
                        && at.elapsed() <= DOUBLE_CLICK_TIME
                        && self
                            .mouse
                            .is_some_and(|m| within_double_click_dist(m, pos, scale))
                });
                if is_double {
                    self.price_axis_click = None;
                    self.activate(i);
                    if self.panes[i].reset_price_scale(cell, scale) {
                        self.hover_auto = None;
                        self.want_frame();
                    }
                    return Ok(None);
                }
                self.price_axis_click = self.mouse.map(|pos| (i, Instant::now(), pos));
            } else {
                self.price_axis_click = None;
            }
        } else if right_press {
            self.price_axis_click = None;
        }

        // 8. Klick in eine Zelle macht sie aktiv.
        if press && let Some((i, _)) = under {
            self.activate(i);
        }

        // 9. Zeichentools, Auswahl und Ziehen von Zeichnungen (Loslassen /
        //    Fokusverlust enden auch über den Leisten).
        if (dragging || drafting || !on_ui)
            && let Some(action) = self.drawing_input(&event, drawings, &cells)
        {
            if matches!(input::translate(&event), Some(Input::Release)) {
                self.route(Input::Release, under.map(|(i, _)| i), &cells, scale);
                self.want_frame();
            }
            return Ok(action);
        }

        // 9b. Rechtsklick im Chart oder auf der Preisachse öffnet das Kontextmenü
        //     (sofern kein laufender Entwurf / Werkzeug in Schritt 9 abgebrochen wurde).
        if right_press
            && !dragging
            && !drafting
            && !panning
            && !on_ui
            && self.has_chrome()
            && let Some((i, _)) = under
            && let Some(pos) = self.mouse
        {
            self.activate(i);
            self.open_context_menu(i, pos, &cells, scale, drawings, alerts, settings);
            return Ok(None);
        }

        // 10. Normale Chart-Navigation (Fadenkreuz, Verschieben, Zoomen).
        if let Some(input) = input::translate(&event) {
            let gesture_target = self.pressed.or(under.map(|(i, _)| i));
            let changed = self.route(input, under.map(|(i, _)| i), &cells, scale);
            if matches!(
                event,
                WindowEvent::PinchGesture {
                    phase: TouchPhase::Ended | TouchPhase::Cancelled,
                    ..
                } | WindowEvent::MouseWheel {
                    phase: TouchPhase::Ended | TouchPhase::Cancelled,
                    ..
                }
            ) && let Some(t) = gesture_target
                && let Some(pane) = self.panes.get_mut(t)
            {
                pane.nav.end_gesture();
            }
            // Ein echtes Ziehen über den Doppelklick-Radius hinaus oder Scrollen
            // hebt den gemerkten ersten Klick auf; 1–2 px Wackler bleiben erlaubt.
            if matches!(
                input,
                Input::Lines { .. } | Input::Pixels { .. } | Input::Pinch(_)
            ) || (self.pressed.is_some()
                && self
                    .price_axis_click
                    .zip(self.mouse)
                    .is_some_and(|((_, _, pos), m)| !within_double_click_dist(m, pos, scale)))
            {
                self.price_axis_click = None;
            }
            // Das Fadenkreuz folgt der Maus, auch ohne Änderung der Ansicht.
            let cross_moved = !self.crosses_drawn(&cells, scale);
            let Some(g) = self.gfx.as_mut() else {
                return Ok(None);
            };
            if changed || cross_moved {
                g.want_frame();
            } else if g.policy.external_event() {
                g.window.request_redraw();
            }
            return Ok(None);
        }
        match event {
            WindowEvent::RedrawRequested => {
                self.redraw(list, drawings, alerts, toast, portfolio, settings)?;
            }
            WindowEvent::ModifiersChanged(m) => {
                let shift_changed = m.state().shift_key() != self.modifiers.shift_key();
                self.modifiers = m.state();
                if shift_changed {
                    if let Some((pi, drag)) = self
                        .drag_drawing
                        .as_ref()
                        .map(|(pi, drag, _)| (*pi, drag.clone()))
                        && let Some(&cell) = cells.get(pi)
                        && let Some(mouse) = self.mouse
                    {
                        let local = pane::local_point(mouse, cell);
                        let shift = self.modifiers.shift_key();
                        let magnet = self.magnet;
                        let pane = &mut self.panes[pi];
                        let bar_secs = pane.bar_size_effective().seconds();
                        if let Some(view) = pane.view(cell, scale) {
                            let next = apply_drag(
                                &drag,
                                &pane.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                pane.chart.min_tick,
                                magnet,
                                shift,
                            );
                            if drawings.update_shape_live(&drag.key, drag.id, next) {
                                self.want_frame();
                            }
                        }
                    } else if self.draft.is_some() {
                        self.want_frame();
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => return Ok(self.key(&event, list, drawings, alerts, &settings)),
            WindowEvent::Resized(size) => {
                self.price_axis_click = None;
                self.close_context_menu();
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                g.config.width = size.width;
                g.config.height = size.height;
                g.configure();
                g.policy.want_frame();
                if g.configured {
                    g.window.request_redraw();
                }
                if self.settings_open && self.settings_layout(&settings).is_none() {
                    self.settings_open = false;
                }
                if self.layout_open && self.layout_popover(self.topbar().as_ref()).is_none() {
                    self.layout_open = false;
                    self.hover_layout = None;
                }
                if let Some(scale) = self.scale() {
                    self.close_hidden_menus(size.width, size.height, scale);
                }
                self.track_frame();
                if self.pressed.is_none() {
                    self.rehit();
                }
            }
            WindowEvent::Moved(_) => self.track_frame(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.price_axis_click = None;
                self.close_context_menu();
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                log::info!("Skalierung {scale_factor}");
                g.want_frame();
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                if occluded {
                    self.countdown_drawn = false;
                    for p in &mut self.panes {
                        p.last_countdown_drawn = false;
                    }
                } else if let Some(g) = self.gfx.as_mut() {
                    g.want_frame();
                }
            }
            _ => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                if g.policy.external_event() {
                    g.window.request_redraw();
                }
            }
        }
        Ok(None)
    }
}
