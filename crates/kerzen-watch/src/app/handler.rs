//! Die Ereignisschleife der App (winit `ApplicationHandler`).

use super::*;

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started || self.failure.is_some() {
            return;
        }
        self.started = true;
        for i in 0..self.windows.len() {
            if self.failure.is_some() {
                return;
            }
            self.open(event_loop, i);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::DeviceLost { chart, reason } => {
                // Nur, wenn ein Fenster mit diesem Gerät noch zeichnet; ein
                // schon geschlossenes beendet die anderen nicht (Codex
                // Mehrere Charts R1). Das gemeinsame Gerät trifft die
                // Fenster, die es nutzen; nutzt es keines mehr, wird es
                // verworfen und das nächste Fenster holt ein neues (Codex
                // Leistung R1).
                let shared = self.gpu.clone();
                let uses = |w: &ChartWindow| match (chart, w.gfx.as_ref()) {
                    (_, None) => false,
                    (Some(c), Some(_)) => w.id == c,
                    (None, Some(g)) => shared.as_ref().is_some_and(|s| Rc::ptr_eq(s, &g.gpu)),
                };
                if self.windows.iter().any(uses) {
                    self.fail(
                        event_loop,
                        format!("Grafikgerät verloren ({reason}), Programm endet"),
                    );
                } else if chart.is_none() {
                    log::warn!("Gemeinsames Grafikgerät verloren ({reason}), ohne Fenster");
                    self.gpu = None;
                }
            }
            UserEvent::Live { chart, event } => {
                let Some((i, k)) = self.find_pane(chart) else {
                    return;
                };
                let refresh_weekend = !matches!(event, LiveEvent::Rejected { .. });
                if self.windows[i].live_event(k, event) {
                    self.save();
                }
                if refresh_weekend {
                    self.sync_weekend_charts();
                    self.sync_weekend_quotes();
                }
                self.ask_older(i);
            }
            UserEvent::Weekend(event) => match event {
                WeekendEvent::Quotes(rows) => {
                    if self.settings.weekend {
                        self.watchlist.set_weekend_quotes(rows);
                        for w in &mut self.windows {
                            w.list_changed();
                        }
                    }
                }
                WeekendEvent::ActiveCoins(coins) => {
                    if self.weekend_active_coins != coins {
                        self.weekend_active_coins = coins;
                        self.sync_weekend_prefetch();
                    }
                }
                other => {
                    if !self.settings.weekend {
                        return;
                    }
                    let chart = match &other {
                        WeekendEvent::ChartSnapshot { chart, .. }
                        | WeekendEvent::ChartUpdate { chart, .. }
                        | WeekendEvent::ChartClear { chart, .. } => *chart,
                        WeekendEvent::Quotes(_) | WeekendEvent::ActiveCoins(_) => return,
                    };
                    if let Some((i, k)) = self.find_pane(chart) {
                        self.windows[i].weekend_event(k, other);
                    }
                }
            },
            UserEvent::Prefetched(con_id) => {
                if self.settings.weekend
                    && let Some(worker) = self.weekend.as_ref()
                    && let Some(hub) = self.setup.as_ref().map(|s| &s.hub)
                {
                    let keys: Vec<String> = self
                        .watchlist
                        .listed()
                        .into_iter()
                        .filter(|l| {
                            hub.instrument_in_memory(&l.spec, None)
                                .is_some_and(|i| i.con_id == con_id)
                        })
                        .map(|l| l.key)
                        .collect();
                    worker.refresh_cache_for(con_id, keys);
                }
            }
            UserEvent::Older(answer) => {
                let Some((i, k)) = self.find_pane(answer.chart) else {
                    return;
                };
                self.windows[i].older(k, answer);
                // Reicht es noch nicht über eine Bildbreite, gleich weiter.
                self.ask_older(i);
            }
            UserEvent::Quotes(rows) => {
                self.watchlist.set_quotes(rows);
                for w in &mut self.windows {
                    w.list_changed();
                }
            }
            UserEvent::Search(result) => {
                let (choices, note) = match &result.matches {
                    Ok(m) if m.is_empty() => (Vec::new(), Some("keine Treffer".to_owned())),
                    Ok(m) => (m.iter().filter_map(choice_of).collect(), None),
                    Err(e) => (Vec::new(), Some(e.to_string())),
                };
                log::debug!("Suche: {} Treffer", choices.len());
                for w in &mut self.windows {
                    if w.entry
                        .query()
                        .is_some_and(|q| q.eq_ignore_ascii_case(&result.query))
                    {
                        w.entry
                            .set_choices(&result.query, choices.clone(), note.clone());
                        w.want_frame();
                    }
                }
            }
            UserEvent::Holdings(holdings) => {
                self.watchlist.set_held(held_symbols(&holdings));
                // Gruppe „Depot“: neue Symbole brauchen Kurse und Vorladen.
                if self.watchlist.set_depot(&depot_targets(&holdings)) {
                    log::info!("Depot: {} Ziele", self.watchlist.depot().len());
                    if let Some(q) = self.quotes.as_ref() {
                        q.set_list(self.watchlist.listed());
                    }
                    self.sync_prefetch(true);
                    self.sync_weekend_quotes();
                }
                self.holdings = holdings;
                for w in &mut self.windows {
                    w.want_frame();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(i) = self.windows.iter().position(|w| w.is_window(id)) else {
            return;
        };
        match &event {
            WindowEvent::CloseRequested => {
                self.close_window(event_loop, i);
                return;
            }
            // Kein Schließen durch den Nutzer: Beim Beenden (Befehl + Q)
            // meldet winit jedes Fenster so. Das Fenster bleibt in
            // `zuletzt.txt` (Codex Mehrere Charts R1); nur Grafik und Worker
            // halten an.
            WindowEvent::Destroyed => {
                let w = &mut self.windows[i];
                w.gfx = None;
                for p in &mut w.panes {
                    if let Some(live) = p.live.as_mut() {
                        live.stop();
                    }
                }
                if self.windows.iter().all(|w| w.gfx.is_none()) {
                    event_loop.exit();
                }
                return;
            }
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic: false,
                ..
            } => match shortcut(key, self.windows[i].modifiers) {
                Some(Shortcut::NewWindow) => return self.new_window(event_loop, i),
                Some(Shortcut::CloseWindow) => return self.close_window(event_loop, i),
                Some(Shortcut::Settings) => {
                    self.windows[i].toggle_settings();
                    return;
                }
                Some(Shortcut::ToggleList) => {
                    let w = &mut self.windows[i];
                    // Nicht beim Mitschnitt: Dort gibt es keine Leiste, und
                    // der nächste normale Start soll sie zeigen.
                    if w.can_switch() {
                        w.list = !w.list;
                        if w.pressed.is_none() {
                            w.rehit();
                        }
                        if let Some(g) = w.gfx.as_mut() {
                            g.want_frame();
                        }
                        self.save();
                    }
                    return;
                }
                Some(Shortcut::Undo) => {
                    let w = &self.windows[i];
                    if w.has_chrome()
                        && !w.settings_open
                        && !w.entry.is_open()
                        && w.drag_drawing.is_none()
                        && self.drawings.undo()
                    {
                        for win in &mut self.windows {
                            if let Some((ref k, id)) = win.selected_drawing
                                && self.drawings.find(k, id).is_none()
                            {
                                win.selected_drawing = None;
                            }
                            win.hovered_drawing = None;
                            win.want_frame();
                        }
                        if self.setup.is_some() {
                            self.drawings.save();
                        }
                    }
                    return;
                }
                Some(Shortcut::Redo) => {
                    let w = &self.windows[i];
                    if w.has_chrome()
                        && !w.settings_open
                        && !w.entry.is_open()
                        && w.drag_drawing.is_none()
                        && self.drawings.redo()
                    {
                        for win in &mut self.windows {
                            if let Some((ref k, id)) = win.selected_drawing
                                && self.drawings.find(k, id).is_none()
                            {
                                win.selected_drawing = None;
                            }
                            win.hovered_drawing = None;
                            win.want_frame();
                        }
                        if self.setup.is_some() {
                            self.drawings.save();
                        }
                    }
                    return;
                }
                None => {}
            },
            _ => {}
        }
        let switched_before = self.windows[i].switch_seq;
        match self.windows[i].window_event(
            event,
            &self.watchlist,
            &mut self.drawings,
            &self.holdings,
            self.settings,
        ) {
            Ok(Some(ListAction::Raster(grid))) => self.set_grid(i, grid),
            Ok(Some(ListAction::SameSize | ListAction::ToggleList | ListAction::Indicators)) => {
                self.save()
            }
            Ok(Some(ListAction::Theme(theme))) => self.set_theme(theme),
            Ok(Some(ListAction::Weekend(on))) => self.set_weekend(on),
            Ok(Some(action)) => self.list_action(action),
            Ok(None) => {}
            Err(message) => self.fail(event_loop, message),
        }
        // Nur nach einem tatsächlichen Symbol-/Kerzengrößenwechsel nachziehen
        // (nicht bei Mausbewegung oder Neuzeichnen).
        if self.windows[i].switch_seq != switched_before {
            self.sync_prefetch(false);
            self.sync_weekend_charts();
            self.sync_weekend_quotes();
        }
        // Verschieben, Zoomen oder Größe: vielleicht nah am Anfang.
        self.ask_older(i);
    }
}
