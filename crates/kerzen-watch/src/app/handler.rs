//! Die Ereignisschleife der App (winit `ApplicationHandler`).

use super::*;

/// Was ein Ereignis eines Live-Charts für seine Alarme bedeutet
/// ([`chart_alert`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChartAlert {
    Keep,
    /// Basis verwerfen: Wechsel, oder ein Snapshot, der nur in Historie
    /// endet.
    Clear,
    /// Basis neu aus dem letzten Schluss (Snapshot).
    Reset,
    /// Basis setzen, wenn keine da ist („live“).
    Seed,
    /// Kurs auswerten (Update).
    Evaluate,
}

/// Alarm-Schritt für ein Ereignis des Charts `live`: Wechsel, Snapshot der
/// Sitzung `snapshot`, Zustand „live“ oder Update der Sitzung `update`.
/// Kurse gelten nur ohne Wochenendüberlagerung und nur aus einer Kerze des
/// aktuellen Kontrakts ([`Live::own_last`]); endet ein Snapshot einer
/// fortlaufenden Reihe in Historie, gilt keine Basis, bis eine eigene Kerze
/// kommt (Codex R3).
pub(super) fn chart_alert(
    live: &Live,
    switched: bool,
    snapshot: Option<u64>,
    status_live: bool,
    update: Option<u64>,
) -> ChartAlert {
    if switched {
        return ChartAlert::Clear;
    }
    let own = live.own_last();
    if snapshot.is_some() && !own {
        return ChartAlert::Clear;
    }
    let usable = own && live.weekend_from().is_none();
    if snapshot.is_some_and(|s| usable && live.has_snapshot() && live.matches_session(s)) {
        ChartAlert::Reset
    } else if status_live && usable && live.has_snapshot() {
        ChartAlert::Seed
    } else if update.is_some_and(|s| usable && live.is_live_or_weekend() && live.matches_session(s))
    {
        ChartAlert::Evaluate
    } else {
        ChartAlert::Keep
    }
}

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

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Err(e) = self.close_live() {
            log::error!("{e}");
        }
        log::info!("Beendet");
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        for w in &mut self.windows {
            if w.dashboard.page.is_some()
                && matches!(
                    event,
                    UserEvent::Quotes(_)
                        | UserEvent::Live { .. }
                        | UserEvent::Weekend(_)
                        | UserEvent::Prefetched(_)
                )
            {
                w.want_frame();
            }
        }
        match event {
            #[cfg(target_os = "macos")]
            UserEvent::Mobile(event) => self.mobile_event(event),
            #[cfg(target_os = "macos")]
            UserEvent::MobileReady(ready) => self.mobile_ready(ready),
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
                    #[cfg(target_os = "macos")]
                    if let Some(lease) = self.mobile.leases.iter_mut().find(|l| l.pane.owns(chart))
                    {
                        lease.pane.event_from(chart, event);
                        self.sync_chart_sources();
                    }
                    return;
                };
                // Ein anderer Kontrakt (Verfall, Roll) zählt für Alarme wie
                // ein Wechsel: Der Preis davor ist keine Basis für ihn.
                let is_switched = match &event {
                    LiveEvent::Switched { .. } => true,
                    LiveEvent::Instrument(new) => self.windows[i].panes[k]
                        .live
                        .as_ref()
                        .and_then(Live::instrument)
                        .is_some_and(|old| old.con_id != new.con_id),
                    _ => false,
                };
                let snap_session = match event {
                    LiveEvent::Snapshot { session, .. } => Some(session),
                    _ => None,
                };
                let is_status_live = matches!(event, LiveEvent::Status(LiveStatus::Live));
                let upd_session = match event {
                    LiveEvent::Update { session, .. } => Some(session),
                    _ => None,
                };
                let refresh_weekend = !matches!(event, LiveEvent::Rejected { .. });
                // Instrument aufgelöst oder gewechselt: Kennzahlen nur für
                // gezeigte Basiswerte. Nicht je Kurs-Update.
                let refresh_options = !matches!(event, LiveEvent::Update { .. });
                if self.windows[i].live_event(k, chart, event) {
                    self.save();
                }
                if self.persist_alerts {
                    let source = PriceSource::Chart(chart);
                    let found = {
                        let p = &self.windows[i].panes[k];
                        let action = match p.live.as_ref() {
                            Some(l) => chart_alert(
                                l,
                                is_switched,
                                snap_session,
                                is_status_live,
                                upd_session,
                            ),
                            None if is_switched => ChartAlert::Clear,
                            None => ChartAlert::Keep,
                        };
                        let last_close = p.chart.bars.last().map(|b| b.close);
                        (action, p.alert_key(), last_close)
                    };
                    match found {
                        (ChartAlert::Clear, ..) => self.alerts.clear_source(source),
                        // Ersatz-Snapshot (Reconnect / neuer Stream): Baseline
                        // hart zurücksetzen, Lücke nicht als Kreuzung werten.
                        (ChartAlert::Reset, Some(key), Some(lc)) => {
                            self.alerts.reset_source(
                                source,
                                &key,
                                Timestamp::now().as_second(),
                                lc,
                            );
                        }
                        (ChartAlert::Seed, Some(key), Some(lc)) => {
                            self.alerts.seed_source_if_unset(
                                source,
                                &key,
                                Timestamp::now().as_second(),
                                lc,
                            );
                        }
                        // Jedes akzeptierte Live-Update auswerten, auch bei
                        // unverändertem Schlusskurs (für geneigte Trendlinien).
                        (ChartAlert::Evaluate, Some(key), Some(_)) => {
                            self.evaluate_pane_price(i, k, source, &key);
                        }
                        _ => {}
                    }
                }
                if refresh_options {
                    self.sync_option_quotes();
                }
                if refresh_weekend {
                    self.sync_chart_sources();
                    self.sync_weekend_quotes();
                }
                self.ask_older(i);
            }
            UserEvent::Weekend(event) => match event {
                WeekendEvent::Quotes(rows) => {
                    if self.settings.weekend {
                        if rows.is_empty() {
                            self.alerts.clear_source(PriceSource::WeekendQuote);
                        } else if self.persist_alerts {
                            for q in &rows {
                                // Nur laufende Überwachungen: Ein Stand aus
                                // einer schon beendeten legt keine neue
                                // Basis an (Codex Abschluss R3).
                                let watched = self
                                    .weekend_quotes
                                    .iter()
                                    .any(|w| w.key.eq_ignore_ascii_case(&q.key));
                                if !q.stale && watched && !self.watchlist.has_premarket(&q.key) {
                                    self.evaluate_quote_price(
                                        PriceSource::WeekendQuote,
                                        &q.key,
                                        q.price,
                                        Some(q.min_tick),
                                    );
                                }
                            }
                        }
                        let redraw = self.watchlist.weekend_quotes_change_rows(&rows);
                        self.watchlist.set_weekend_quotes(rows);
                        if redraw {
                            for w in &mut self.windows {
                                w.list_changed();
                            }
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
                    let snap_gen = match other {
                        WeekendEvent::ChartSnapshot { generation, .. } => Some(generation),
                        _ => None,
                    };
                    let upd_gen = match other {
                        WeekendEvent::ChartUpdate {
                            generation, stale, ..
                        } if !stale => Some(generation),
                        _ => None,
                    };
                    let is_clear = matches!(other, WeekendEvent::ChartClear { .. });
                    let chart = match &other {
                        WeekendEvent::ChartSnapshot { chart, .. }
                        | WeekendEvent::ChartUpdate { chart, .. }
                        | WeekendEvent::ChartClear { chart, .. } => *chart,
                        WeekendEvent::Quotes(_) | WeekendEvent::ActiveCoins(_) => return,
                    };
                    #[cfg(target_os = "macos")]
                    if let Some(lease) = self.mobile.leases.iter_mut().find(|l| l.pane.id == chart)
                    {
                        if lease.pane.live.as_ref().and_then(Live::premarket).is_none() {
                            lease.pane.weekend_event(other);
                        }
                        return;
                    }
                    if let Some((i, k)) = self.find_pane(chart) {
                        // Auch ein altes ChartClear darf die IB-Alarmbasis
                        // nach dem Quellenwechsel nicht mehr löschen.
                        if self.windows[i].panes[k]
                            .live
                            .as_ref()
                            .and_then(Live::premarket)
                            .is_some()
                        {
                            return;
                        }
                        self.windows[i].weekend_event(k, other);
                        if self.persist_alerts {
                            if is_clear {
                                self.alerts.clear_source(PriceSource::Chart(chart));
                            } else if snap_gen.is_some() || upd_gen.is_some() {
                                let info = {
                                    let p = &self.windows[i].panes[k];
                                    let ok = |g: u64| {
                                        p.live.as_ref().is_some_and(|l| {
                                            l.is_live_or_weekend()
                                                && l.weekend_from().is_some()
                                                && l.generation() == g
                                        })
                                    };
                                    let snap_ok = snap_gen.is_some_and(ok);
                                    let upd_ok = upd_gen.is_some_and(ok);
                                    let last_close = p.chart.bars.last().map(|b| b.close);
                                    p.alert_key().map(|key| (key, snap_ok, upd_ok, last_close))
                                };
                                if let Some((key, snap_ok, upd_ok, Some(lc))) = info {
                                    let source = PriceSource::WeekendChart(chart);
                                    if snap_ok {
                                        self.alerts.clear_source(PriceSource::Chart(chart));
                                        self.alerts.reset_source(
                                            source,
                                            &key,
                                            Timestamp::now().as_second(),
                                            lc,
                                        );
                                    } else if upd_ok {
                                        self.evaluate_pane_price(i, k, source, &key);
                                    }
                                }
                            }
                        }
                    }
                }
            },
            // Weckt nur die Schleife; abgeglichen wird in `about_to_wait`.
            UserEvent::YearOpen => {}
            UserEvent::Market(update) => {
                if self.setup.as_ref().is_some_and(|s| {
                    s.hub.epoch(&update.series) == update.epoch
                        && self.watchlist.listed().iter().any(|l| {
                            l.key == update.key
                                && s.hub
                                    .instrument_in_memory(&l.spec, None)
                                    .is_some_and(|inst| inst.con_id == update.series.con_id)
                        })
                }) {
                    self.watchlist.update_stats(update);
                    for w in &mut self.windows {
                        w.want_frame();
                    }
                }
            }
            UserEvent::Prefetched(con_id) => {
                if self.settings.weekend
                    && let Some(worker) = self.weekend.as_ref()
                    && let Some(hub) = self.setup.as_ref().map(|s| &s.hub)
                {
                    // Auch Symbole nur mit Alarm (Codex Abschluss R2).
                    let keys: Vec<String> = self
                        .quote_list()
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
                if self.persist_alerts {
                    for row in &rows {
                        self.note_generation(row);
                        let premarket = row.premarket_price().is_some();
                        if premarket != self.watchlist.has_premarket(&row.key) {
                            // Eine Pause der jeweiligen Quelle ist keine Kreuzung.
                            self.alerts.forget(PriceSource::WeekendQuote, &row.key);
                            self.alerts.forget(PriceSource::IbQuote, &row.key);
                        }
                        // Nur frische Echtzeit-Ticks (nie verzögert, nie über
                        // aktivem Wochenendkurs) und in ungebündelter Eingangsfolge!
                        if !row.stale
                            && !row.delayed
                            && row.status == QuoteStatus::Live
                            && (premarket
                                || !self.settings.weekend
                                || !self.watchlist.has_weekend_quote(&row.key))
                        {
                            for &price in &row.last_ticks {
                                if !self.is_quoted(&row.key) {
                                    break;
                                }
                                self.evaluate_quote_price(
                                    PriceSource::IbQuote,
                                    &row.key,
                                    price,
                                    row.min_tick,
                                );
                            }
                        }
                    }
                }
                self.check_alert_quotes(&rows);
                let redraw = self.watchlist.quotes_change_rows(&rows);
                self.watchlist.set_quotes(rows);
                if self.sync_premarket() {
                    self.sync_weekend_charts();
                }
                if redraw {
                    for w in &mut self.windows {
                        w.list_changed();
                    }
                }
            }
            UserEvent::Search(result) => {
                let (choices, note) = match &result.matches {
                    Ok(m) if m.is_empty() => (Vec::new(), Some("keine Treffer".to_owned())),
                    Ok(m) => (search_choices(&result.query, m), None),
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
                self.watchlist
                    .set_depot_incomplete(depot_incomplete(&holdings));
                // Gruppe „Depot“: neue Symbole brauchen Kurse und Vorladen.
                if self.watchlist.set_depot(&depot_targets(&holdings)) {
                    log::info!("Depot: {} Ziele", self.watchlist.depot().len());
                    self.refresh_quotes();
                    self.sync_prefetch(true);
                    self.sync_weekend_quotes();
                }
                self.portfolio.holdings = holdings;
                self.sync_option_quotes();
                for w in &mut self.windows {
                    w.want_frame();
                }
            }
            UserEvent::OptionQuotes(quotes) => {
                // Nur was im Bild steht (Preis, IV, Delta, verzögert,
                // veraltet), und nur Fenster mit einem Chart dieser Optionen.
                let greeks = greeks_of(&quotes);
                let changed = drawn_changes(&self.portfolio.greeks, &greeks);
                self.portfolio.greeks = greeks;
                if !changed.is_empty() {
                    let holdings = &self.portfolio.holdings;
                    for w in &mut self.windows {
                        let shown = w.panes.iter().any(|p| {
                            p.live
                                .as_ref()
                                .and_then(Live::instrument)
                                .is_some_and(|i| affects_chart(&changed, holdings, i))
                        });
                        if shown {
                            w.want_frame();
                        }
                    }
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(i) = self.windows.iter().position(|w| w.is_window(id)) else {
            return;
        };
        self.windows[i].room = MAX_CHARTS.saturating_sub(self.charts());
        if self.dashboard_event(i, &event) {
            return;
        }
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
                    p.halt();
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
                Some(Shortcut::Quit) => return self.quit(event_loop),
                Some(Shortcut::Indicators) => {
                    self.windows[i].toggle_library(&self.settings);
                    return;
                }
                Some(Shortcut::Settings) => {
                    self.windows[i].toggle_settings(&self.settings);
                    return;
                }
                Some(Shortcut::ToggleList) => {
                    let w = &mut self.windows[i];
                    // Nicht beim Mitschnitt: Dort gibt es keine Leiste, und
                    // der nächste normale Start soll sie zeigen.
                    if w.can_switch() && !w.indicators_open {
                        w.close_context_menu();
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
                        && !w.indicators_open
                        && !w.entry.is_open()
                        && w.drag_drawing.is_none()
                        && self.drawings.undo()
                    {
                        for win in &mut self.windows {
                            win.close_context_menu();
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
                        if self.alerts.sync_drawings(&self.drawings) {
                            self.save_alerts();
                        }
                    }
                    return;
                }
                Some(Shortcut::Redo) => {
                    let w = &self.windows[i];
                    if w.has_chrome()
                        && !w.settings_open
                        && !w.indicators_open
                        && !w.entry.is_open()
                        && w.drag_drawing.is_none()
                        && self.drawings.redo()
                    {
                        for win in &mut self.windows {
                            win.close_context_menu();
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
                        if self.alerts.sync_drawings(&self.drawings) {
                            self.save_alerts();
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
            &mut self.alerts,
            self.toast.as_ref(),
            &self.portfolio,
            self.settings,
        ) {
            #[cfg(target_os = "macos")]
            Ok(Some(ListAction::Mobile)) => {
                if self.windows[i].can_switch() {
                    self.dashboard_action(i, panel::Action::Open(panel::Page::Mobile));
                }
            }
            Ok(Some(ListAction::Raster(grid))) => self.set_grid(i, grid),
            Ok(Some(
                ListAction::SameSize
                | ListAction::GridSync
                | ListAction::LogScale
                | ListAction::ToggleList
                | ListAction::Indicators
                | ListAction::ChartStyle
                | ListAction::Continuous,
            )) => self.save(),
            Ok(Some(ListAction::IndicatorFavorites(favorites))) => {
                self.settings.indicator_favorites = favorites;
                crate::einstellungen::save(&self.settings);
                for w in &mut self.windows {
                    if w.indicators_open {
                        if w.library.favorites != favorites {
                            w.hover_indicator = None;
                            w.library.set_favorites(favorites);
                        }
                        w.want_frame();
                    }
                }
            }
            Ok(Some(ListAction::Theme(theme))) => self.set_theme(theme),
            Ok(Some(ListAction::Weekend(on))) => self.set_weekend(on),
            Ok(Some(ListAction::ExtendedHours(on))) => self.set_extended_hours(on),
            Ok(Some(ListAction::Grid(on))) => self.set_grid_lines(on),
            Ok(Some(ListAction::SessionBreaks(on))) => self.set_session_breaks(on),
            Ok(Some(ListAction::KeyLevels(on))) => self.set_key_levels(on),
            Ok(Some(ListAction::Positions(on))) => self.set_positions(on),
            Ok(Some(ListAction::AlertSound(on))) => self.set_alert_sound(on),
            Ok(Some(ListAction::FocusToast(symbol))) => {
                self.next_toast();
                if self.windows[i].can_switch()
                    && let Some(item) = Item::parse(&symbol)
                {
                    self.windows[i].switch(item.wish());
                }
                for w in &mut self.windows {
                    w.want_frame();
                }
            }
            Ok(Some(action)) => self.list_action(action),
            Ok(None) => {}
            Err(message) => self.fail(event_loop, message),
        }
        // Nur nach einem tatsächlichen Symbol-/Kerzengrößenwechsel nachziehen
        // (nicht bei Mausbewegung oder Neuzeichnen).
        if self.windows[i].switch_seq != switched_before {
            self.sync_prefetch(false);
            self.sync_option_quotes();
            self.sync_chart_sources();
            self.sync_weekend_quotes();
        }
        // Verschieben, Zoomen oder Größe: vielleicht nah am Anfang.
        self.ask_older(i);
    }

    /// Nur für laufende Countdowns, Meldungen, fällige Historienabfragen und
    /// eine sichtbare Notiz aufwachen. Ohne diese ruht die Schleife mit
    /// `ControlFlow::Wait`.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.failure.is_some() {
            return;
        }
        self.sync_year_opens();
        let now_instant = Instant::now();
        if let Some(toast) = self.toast.as_ref()
            && now_instant.duration_since(toast.shown_at) >= TOAST_TTL
        {
            self.next_toast();
        }
        let now = Timestamp::now();
        let now_secs = now.as_second();
        let mut any_active = false;
        let mut note_deadline = None;
        for w in &mut self.windows {
            if let Some(next) = w.check_note(now_instant) {
                note_deadline = Some(note_deadline.map_or(next, |t: Instant| t.min(next)));
            }
            if w.has_active_countdown(now_secs) {
                any_active = true;
                if self.countdown_sec != Some(now_secs) {
                    w.want_frame();
                }
            } else if w.countdown_drawn && w.is_visible_window() {
                // Countdown ist gerade abgelaufen (z. B. Markt geschlossen oder
                // neue Kerze noch nicht da): genau einen Räum-Versuch anstoßen;
                // schlägt die Oberfläche fehl, übernimmt FramePolicy ohne Schleife.
                w.countdown_drawn = false;
                for p in &mut w.panes {
                    p.last_countdown_drawn = false;
                }
                w.want_frame();
            }
        }
        let countdown_deadline = if any_active {
            self.countdown_sec = Some(now_secs);
            let sub_ns = u64::try_from(now.subsec_nanosecond().max(0)).unwrap_or(0);
            let rem_ns = 1_000_000_000u64.saturating_sub(sub_ns);
            let wait = Duration::from_nanos(rem_ns) + Duration::from_millis(15);
            Some(now_instant + wait)
        } else {
            self.countdown_sec = None;
            None
        };
        if self.levels_due.is_some_and(|due| now_secs >= due) {
            for w in &mut self.windows {
                w.want_frame();
            }
        }
        self.levels_due = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|_| self.settings.key_levels)
            .filter_map(|p| p.next_key_levels(now_secs))
            .min();
        let levels_deadline = self.levels_due.map(|due| {
            let wait = u64::try_from(due - now_secs).unwrap_or(0);
            now_instant + Duration::from_secs(wait)
        });
        self.send_notifications(now_instant);
        let notify_deadline = self.outbox.deadline();
        let toast_deadline = self.toast.as_ref().map(|t| t.shown_at + TOAST_TTL);
        let history_deadline = self.backfill.as_ref().and_then(|b| {
            schedule_history(
                self.windows.iter_mut().flat_map(|w| &mut w.panes),
                &mut self.history_after,
                now_instant,
                |r| b.request(r),
            )
        });
        #[cfg(target_os = "macos")]
        let mobile_deadline = self.mobile_tick(now_instant);
        #[cfg(not(target_os = "macos"))]
        let mobile_deadline = None;
        let next_wake = [
            countdown_deadline,
            toast_deadline,
            notify_deadline,
            levels_deadline,
            history_deadline,
            mobile_deadline,
            note_deadline,
        ]
        .into_iter()
        .flatten()
        .min();
        match next_wake {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}
