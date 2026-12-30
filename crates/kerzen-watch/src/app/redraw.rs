//! Ein Bild eines Fensters zeichnen.

use super::*;

impl ChartWindow {
    /// Zeichnet ein Bild; `Err` beendet das Programm.
    pub(super) fn redraw(
        &mut self,
        list: &Watchlist,
        drawings: &DrawingStore,
        alerts: &AlertStore,
        toast: Option<&ActiveToast>,
        portfolio: &Portfolio,
        settings: Settings,
    ) -> Result<(), String> {
        let Some(scale) = self.scale() else {
            return Ok(());
        };
        let topbar = self.topbar();
        let top_h = topbar.as_ref().map_or(0, |t| t.height);
        let toolrail = self.toolrail(top_h);
        let sidebar = self.sidebar();
        let area = self.area();
        let cells = self.cells();
        let layout_pop = self.layout_popover(topbar.as_ref());
        let ind_menu = self.indicator_menu(topbar.as_ref()).map(|menu| {
            let chart = self.current();
            let panes = cells
                .get(self.active)
                .map_or(0, |cell| chart.layout(*cell, scale).panes);
            menu.with_chart(panes, chart.bar_size_effective(), chart.live.is_some())
        });
        let style_menu = self.chart_style_menu(topbar.as_ref());
        let search_dd = self.search_dropdown(topbar.as_ref());
        let draw_bar = self.drawing_bar(&cells, drawings);
        let ctx_menu = self.context_menu_layout();
        let toast_box = self.alert_toast_layout(topbar.as_ref(), sidebar, toast);
        let menu = if self.settings_open {
            self.settings_layout(&settings)
        } else {
            None
        };
        let preview = self.draft_preview(&cells, scale);
        let draft_preview = preview.drawing;
        let measure_preview = preview.measure;
        let magnet_snap = preview.magnet;
        let fallback_typed = search_dd
            .is_none()
            .then(|| self.entry.overlay_text())
            .flatten();
        let tool_hint = match &self.draft {
            Some(DraftState::ChannelWidth { .. }) => Some("Kanal: Breite anklicken (Esc)"),
            _ => self.tool.hint(),
        };
        let several = cells.len() > 1;
        let has_chrome = self.has_chrome();
        let now_secs = Timestamp::now().as_second();
        let synced = self.synced_cross_time(&cells, scale);
        let extras: Vec<Extras> = cells
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let p = &self.panes[i];
                let status = fallback_typed
                    .clone()
                    .filter(|_| i == self.active)
                    .or_else(|| {
                        let mut text = p.overlay_text()?;
                        if let Some(live) = p.live.as_ref().filter(|l| l.needs_offline_price())
                            && let Some(price) = list.offline_price(
                                &Item::of(&live.chart_spec()),
                                live.instrument().map(|i| i.con_id),
                            )
                        {
                            text.push('\n');
                            text.push_str(&price);
                        }
                        Some(text)
                    })
                    .or_else(|| {
                        (has_chrome && i == self.active)
                            .then_some(tool_hint)
                            .flatten()
                            .map(str::to_owned)
                    });
                let (lines, options) =
                    pane_lines(p, portfolio, alerts, drawings, settings, several, now_secs);
                let eth_active = p.is_stock_eth_active();
                let name = if has_chrome {
                    let suffix = if eth_active { " · ETH" } else { "" };
                    let mut name = format!(
                        "{} · {}{suffix}",
                        p.display_name(),
                        p.bar_size_effective().label()
                    );
                    if let Some(hint) = p
                        .live
                        .as_ref()
                        .and_then(|l| l.history_hint(&p.chart, &p.nav))
                    {
                        name.push_str(" · ");
                        name.push_str(&hint);
                    }
                    Some(name)
                } else {
                    (several && (p.live.is_some() || p.formula.is_some())).then(|| {
                        if eth_active {
                            format!("{} · ETH", p.display_name())
                        } else {
                            p.display_name()
                        }
                    })
                };
                let pane_drawings = p.drawing_key().map(|key| PaneDrawings {
                    bar_seconds: p.bar_size_effective().seconds(),
                    weekend: p.weekend(),
                    drawings: drawings.get(&key).to_vec(),
                    draft: draft_preview
                        .as_ref()
                        .filter(|(pi, _)| *pi == i)
                        .map(|(_, d)| d.clone()),
                    selected: self
                        .selected_drawing
                        .as_ref()
                        .filter(|(k, _)| k == &key)
                        .map(|(_, id)| *id),
                    hovered: self
                        .hovered_drawing
                        .as_ref()
                        .filter(|(pi, _)| *pi == i)
                        .map(|(_, h)| h.id),
                    measure: measure_preview.filter(|(pi, _)| *pi == i).map(|(_, m)| m),
                    magnet_snap: magnet_snap.filter(|(pi, _)| *pi == i).map(|(_, a)| a),
                    hidden: self.drawings_hidden,
                });
                let countdown = p.countdown_at(now_secs);
                let sync_time = synced.filter(|&(src, _)| src != i).map(|(_, t)| t);
                Extras {
                    status,
                    lines,
                    name,
                    drawings: pane_drawings,
                    auto_hover: self.hover_auto == Some(i),
                    // Eine Formel mit Werten bis null oder darunter hat keine
                    // Log-Skala ([`Pane::set_log_scale`]), also keinen Knopf.
                    show_log: p.shows_log(has_chrome),
                    log_hover: self.hover_log == Some(i),
                    show_grid: settings.grid,
                    show_session_breaks: settings.session_breaks,
                    extended_hours: eth_active,
                    show_last_price: true,
                    countdown,
                    show_jump: has_chrome,
                    jump_hover: self.hover_jump == Some(i),
                    sync_time,
                    options,
                }
            })
            .collect();
        let shown = self.current().current_item();
        if let Some(l) = sidebar {
            let reveal = shown
                .as_ref()
                .filter(|_| self.list_reveal)
                .and_then(|c| list.slot_of(c));
            self.list_first = l.first_row(list.slots().len(), self.list_first, reveal);
            self.list_reveal = false;
        }
        let list_first = self.list_first;
        let active_sym = self.current().display_name();
        let search_text_owned = self.entry.is_open().then(|| self.entry.text().to_owned());
        let top_state = TopBarState {
            symbol: &active_sym,
            search_text: search_text_owned.as_deref(),
            search_invalid: self.entry.is_invalid(),
            bar_size: Some(self.current().bar_size_effective()),
            extended_hours: settings.extended_hours,
            grid: self.grid,
            layout_open: self.layout_open,
            same_size: self.same_size,
            list_open: self.list && self.can_switch(),
            settings_open: self.settings_open,
            can_switch: self.can_switch(),
            indicators_open: self.indicators_open,
            chart_style: self.current().style,
            chart_style_open: self.chart_style_open,
            continuous: self.current().continuous_toggle(),
        };
        let rail_state = self.rail_state(drawings);
        let metrics = self.panes[0].axes.metrics;
        let hover_top = self.hover_top;
        let hover_rail = self.hover_rail;
        let hover_layout = self.hover_layout;
        let hover_indicator = self.hover_indicator;
        let hover_chart_style = self.hover_chart_style;
        let hover_context = self.hover_context;
        let hover_search = self.hover_search;
        let hover_draw_bar = self.hover_draw_bar;
        let hover_list_row = self.hover_list_row;
        let hover_list_add = self.hover_list_add;
        let auto_tip: Option<(kw_core::topbar::UiBox, String, TooltipSide)> =
            self.hover_auto.and_then(|i| {
                let cell = *cells.get(i)?;
                let pane = self.panes.get(i)?;
                if !pane.nav.manual_price() {
                    return None;
                }
                let (bx, by, bw, bh) = pane
                    .layout(cell, scale)
                    .scale_buttons(true, pane.shows_log(has_chrome))
                    .auto?;
                Some((
                    (bx + i64::from(cell.x0), by + i64::from(cell.y0), bw, bh),
                    "Preisskala automatisch (Doppelklick auf Achse)".to_owned(),
                    TooltipSide::Above,
                ))
            });
        let log_tip: Option<(kw_core::topbar::UiBox, String, TooltipSide)> =
            self.hover_log.and_then(|i| {
                let cell = *cells.get(i)?;
                let pane = self.panes.get(i)?;
                let (bx, by, bw, bh) = pane
                    .layout(cell, scale)
                    .scale_buttons(pane.nav.manual_price(), pane.shows_log(has_chrome))
                    .log?;
                let text = if pane.log_scale() {
                    "Logarithmische Preisskala (ein)"
                } else {
                    "Logarithmische Preisskala (aus)"
                };
                Some((
                    (bx + i64::from(cell.x0), by + i64::from(cell.y0), bw, bh),
                    text.to_owned(),
                    TooltipSide::Above,
                ))
            });
        let jump_tip: Option<(kw_core::topbar::UiBox, String, TooltipSide)> =
            self.hover_jump.and_then(|i| {
                let cell = *cells.get(i)?;
                let pane = self.panes.get(i)?;
                let t = pane
                    .targets
                    .iter()
                    .find(|t| t.tag == TargetTag::JumpToLatest)?;
                Some((
                    (
                        i64::from(t.rect.x0) + i64::from(cell.x0),
                        i64::from(t.rect.y0) + i64::from(cell.y0),
                        i64::from(t.rect.width),
                        i64::from(t.rect.height),
                    ),
                    "Zur neuesten Kerze springen (Ende)".to_owned(),
                    TooltipSide::Above,
                ))
            });
        let alarm_symbol = self.current().alert_key();
        let mouse = self.mouse;
        let on_toast = toast_box
            .as_ref()
            .zip(mouse)
            .is_some_and(|(t, (x, y))| t.contains(x, y));
        let show_tooltip = self.dashboard.page.is_none()
            && menu.is_none()
            && ctx_menu.is_none()
            && layout_pop.is_none()
            && ind_menu.is_none()
            && style_menu.is_none()
            && search_dd.is_none()
            && !on_toast
            && self.drag_drawing.is_none()
            && self.draft.is_none()
            && !self.is_price_dragging();
        let search_choices: Vec<String> = self
            .entry
            .choice_texts()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let search_selected = self.entry.selected();
        let grid = self.grid;
        let grid_sync = GridSync {
            size: self.same_size,
            symbol: self.sync_symbol,
            crosshair: self.sync_crosshair,
        };
        let active = self.active;

        let visible_window = self.is_visible_window();
        let Some(g) = self.gfx.as_mut() else {
            return Ok(());
        };
        g.policy.redraw_started();
        // Größe aus dem Fenster selbst: nach einem Skalierungswechsel ist
        // so nicht entscheidend, ob und wann `Resized` folgt.
        let size = g.window.inner_size();
        if (size.width, size.height) != (g.config.width, g.config.height) {
            g.config.width = size.width;
            g.config.height = size.height;
            g.configured = false;
        }
        let ready = g.configured || g.configure();
        if g.device_lost() {
            // Vor jedem Holen einer Textur: eine nie konfigurierte Oberfläche
            // führte in wgpu sonst in den Abbruch.
            return Err("Grafikgerät verloren, Programm endet".to_string());
        }
        if !ready {
            // Größe 0 oder Konfiguration gescheitert: kein Bild, keine
            // Selbstanforderung. Das nächste Ereignis versucht es erneut.
            return Ok(());
        }
        let current = g.surface.get_current_texture();
        let reaction = g.policy.on_acquire(Acquire::of(&current));
        if let Some(message) = reaction.log {
            log::warn!("{message}");
        }
        let frame = match current {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
            _ => None,
        };
        if let (true, Some(frame)) = (reaction.draw, frame) {
            let (mut scene, crosses) = pane::compose(
                &mut self.panes,
                &cells,
                // Ohne Fläche gibt es keine Zellen.
                area.unwrap_or(PlotRect {
                    x0: 0,
                    y0: 0,
                    width: 0,
                    height: 0,
                }),
                active,
                scale,
                &extras,
            );
            // Einheitlicher Rahmen: Kopfleiste oben, Werkzeugleiste links,
            // Watchlist rechts.
            if let Some(tb) = topbar.as_ref() {
                topbar_scene(tb, &top_state, hover_top, &mut scene);
            }
            if let Some(rail) = toolrail.as_ref() {
                toolrail_scene(rail, rail_state, hover_rail, &mut scene);
            }
            self.dashboard.sidebar_notes = panel::Hits::default();
            if let Some(l) = sidebar {
                let slots = list.slots();
                let entries = list.entries_for(shown.as_ref(), &slots);
                sidebar_scene_hover(
                    &l,
                    watchlist::TITLE,
                    &entries,
                    list_first,
                    Some(watchlist::HINT),
                    hover_list_row,
                    &mut scene,
                );
                self.dashboard.sidebar_notes = research_panel::sidebar_notes(
                    &l,
                    list,
                    &slots,
                    &self.dashboard.research_index,
                    list_first,
                    mouse,
                    &mut scene,
                );
                add_mark_scene(&l, hover_list_add, &mut scene);
                dashboard::dock(&l, mouse, alerts, &list.view, &mut scene);
            }
            // Schwebende Kontextleiste der markierten Zeichnung.
            if let Some((ref bar_l, _, ref bar_d)) = draw_bar {
                drawing_bar_scene(bar_l, bar_d, hover_draw_bar, &mut scene);
            }
            // Aufklappbare Menüs über den Charts.
            if let Some(pop) = layout_pop.as_ref() {
                layout_popover_scene(pop, grid, grid_sync, hover_layout, &mut scene);
            }
            if let Some(m) = ind_menu.as_ref() {
                indicator_menu_scene(m, hover_indicator, &mut scene);
            }
            if let Some(m) = style_menu.as_ref() {
                chart_style_menu_scene(m, hover_chart_style, &mut scene);
            }
            if let Some((dd, ref header, is_err)) = search_dd {
                let refs: Vec<&str> = search_choices.iter().map(String::as_str).collect();
                search_dropdown_scene(
                    &dd,
                    header,
                    is_err,
                    &refs,
                    search_selected,
                    hover_search,
                    &mut scene,
                );
            }
            // Rechtsklick-Kontextmenü im Chart.
            if let Some(cm) = ctx_menu.as_ref() {
                context_menu_scene(cm, hover_context, &mut scene);
            }
            // Das Menü der Einstellungen liegt über allem.
            if let Some(m) = menu.as_ref() {
                kw_core::settings::settings_scene_hover(m, self.hover_settings, &mut scene);
            }
            // In-App-Alarm-Toast oben rechts im Chart-Bereich.
            if let Some(t) = toast_box.as_ref() {
                alert_toast_scene(t, &mut scene);
            }
            // Schwebender Tooltip als oberste Ebene (nur ohne offenes Popover/Menü).
            if show_tooltip && let Some((mx, my)) = mouse {
                let tip: Option<(kw_core::topbar::UiBox, String, TooltipSide)> = draw_bar
                    .as_ref()
                    .and_then(|(b, _, d)| b.tooltip_at(mx, my, d))
                    .map(|(a, t)| (a, t, TooltipSide::Below))
                    .or_else(|| {
                        toolrail
                            .as_ref()
                            .and_then(|r| r.tooltip_at(mx, my, rail_state))
                            .map(|(a, t)| (a, t, TooltipSide::Right))
                    })
                    .or_else(|| {
                        topbar
                            .as_ref()
                            .and_then(|t| t.tooltip_at(mx, my, &top_state))
                            .map(|(a, t)| (a, t.to_owned(), TooltipSide::Below))
                    })
                    .or_else(|| {
                        sidebar.and_then(|l| {
                            l.add_at(mx, my).then(|| {
                                let (ax, aw) = l.add_field();
                                (
                                    (ax, l.y0, aw, l.row_h),
                                    "Aktuelles Symbol in Watchlist aufnehmen (+)".to_owned(),
                                    TooltipSide::Below,
                                )
                            })
                        })
                    })
                    .or_else(|| {
                        self.dashboard
                            .sidebar_notes
                            .buttons
                            .iter()
                            .find_map(|(r, a)| {
                                if let panel::Action::Research(t) = a
                                    && panel::contains(*r, mouse)
                                {
                                    Some((
                                        *r,
                                        if self.dashboard.research_index.contains(t) {
                                            format!("{} · Bull Case und Bear Case", t.name())
                                        } else {
                                            format!("{} · Research-Notiz anlegen", t.name())
                                        },
                                        TooltipSide::Below,
                                    ))
                                } else {
                                    None
                                }
                            })
                    })
                    .or(auto_tip)
                    .or(log_tip)
                    .or(jump_tip);
                if let Some((anchor, text, side)) = tip {
                    tooltip_scene(
                        anchor,
                        &text,
                        side,
                        g.config.width,
                        g.config.height,
                        scale,
                        metrics,
                        &mut scene,
                    );
                }
            }
            self.dashboard.draw(
                &mut scene,
                (g.config.width, g.config.height, scale),
                metrics,
                mouse,
                alerts,
                list,
                alarm_symbol.is_some(),
                settings.weekend,
            );
            // Sichtbarkeit der Countdowns erst am fertigen Gesamtbild prüfen,
            // mit den Ebenen von Popovers, Einstellungen und Tooltips.
            self.countdown_drawn = refresh_countdown_visibility(
                &mut self.panes,
                &scene,
                &cells,
                &extras,
                visible_window,
                metrics,
                scale,
            );
            let mut retry = false;
            match g.renderer.prepare(
                &g.gpu.device,
                &g.gpu.queue,
                g.config.width,
                g.config.height,
                scale,
                &scene,
            ) {
                Ok(()) => {
                    for (p, cross) in self.panes.iter_mut().zip(&crosses) {
                        p.drawn_cross = Some(*cross);
                    }
                    self.text_failures = 0;
                }
                Err(e) => {
                    log::error!("{e}");
                    for p in &mut self.panes {
                        p.drawn_cross = None;
                    }
                    self.text_failures += 1;
                    retry = self.text_failures <= TEXT_RETRIES;
                }
            }
            let target = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder =
                g.gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("bild"),
                    });
            if let Err(e) = g.renderer.render(&mut encoder, &target) {
                log::error!("{e}");
            }
            g.gpu.queue.submit(Some(encoder.finish()));
            g.window.pre_present_notify();
            g.gpu.queue.present(frame);
            g.renderer.after_frame();
            g.policy.presented(reaction.request_redraw);
            self.frames += 1;
            log::debug!("Bild {} gezeigt", self.frames);
            if self.frames == 1 {
                log::info!(
                    "Fenster {}: erstes Bild nach {} seit Programmstart",
                    self.id,
                    timing::ms(timing::start().elapsed())
                );
            }
            for p in &mut self.panes {
                let with_bars = !p.chart.bars.is_empty();
                if let Some(live) = p.live.as_mut() {
                    live.frame_drawn(with_bars);
                }
            }
            if retry {
                g.want_frame();
            }
            // `--auto-pan` gibt es nur im Fenster mit einem festen Chart.
            let pane = &mut self.panes[0];
            if let Some(auto) = pane.auto_pan.as_mut() {
                let mut stuck = false;
                if auto.presented(Instant::now()) {
                    // Dauerndes Verschieben; an einer Grenze dreht die Richtung.
                    let step = pace::STEP_LOGICAL * scale * auto.direction();
                    let bars = &pane.chart.bars;
                    let moved = pane.nav.pan_px(bars, step) || {
                        auto.turn();
                        pane.nav.pan_px(bars, -step)
                    };
                    if moved {
                        g.want_frame();
                    } else {
                        // Weder vor noch zurück (eine Kerze, leere Reihe):
                        // keine Messung eines stehenden Bildes.
                        log::warn!("Ansicht lässt sich nicht verschieben, Messung abgebrochen");
                        stuck = true;
                    }
                }
                if stuck {
                    pane.auto_pan = None;
                } else if let Some(auto) = pane.auto_pan.as_ref().filter(|a| a.is_finished()) {
                    if let Some(mhz) = g
                        .window
                        .current_monitor()
                        .and_then(|m| m.refresh_rate_millihertz())
                    {
                        log::info!("Bildschirm meldet {:.1} Hz", f64::from(mhz) / 1000.0);
                    }
                    match auto.describe() {
                        Some(p) => log::info!("{}", p.text()),
                        None => log::info!("Bildtakt: zu wenige Bilder"),
                    }
                    log::info!("Verschieben beendet, ab jetzt Leerlauf");
                    pane.auto_pan = None;
                }
            }
        } else if !reaction.request_redraw {
            // FramePolicy fordert keinen weiteren Versuch an (z. B. verdeckte
            // oder erschöpfte Oberfläche): Countdown-Takt bis zum nächsten
            // echten Ereignis pausieren.
            self.countdown_drawn = false;
            for p in &mut self.panes {
                p.last_countdown_drawn = false;
            }
        }
        // Die Textur ist gezeigt oder verworfen; erst jetzt neu erzeugen und konfigurieren.
        if reaction.recreate {
            match g.gpu.instance.create_surface(g.window.clone()) {
                Ok(s) => {
                    g.surface = s;
                    g.configured = false;
                }
                Err(e) => {
                    return Err(format!("Oberfläche nicht wiederherstellbar: {e}"));
                }
            }
        }
        if reaction.reconfigure {
            g.configure();
        }
        if !g.configured {
            g.policy.surface_not_ready();
        }
        if reaction.request_redraw && g.configured {
            g.window.request_redraw();
        }
        Ok(())
    }
}

/// Preislinien einer Zelle und die Teile der Optionen fürs Bild, in dieser
/// Reihenfolge: Positionen, Levels, Alarme. Einzige Stelle, an der
/// Positionen ins Bild kommen: Bei `settings.positions` aus fehlen ihre
/// Linien samt Kennzahlen der Optionen, die Linien der erwarteten Bewegung,
/// Verfallsmarken und Auszahlungsprofil ([`Pane::position_lines`]); Levels
/// (bei `settings.key_levels`) und Alarme bleiben, ebenso Zeichnungen, die
/// eigene Wege gehen ([`PaneDrawings`]). Im Raster (`several`) werden nur
/// Positions- und Breakeven-Linien vereinfacht; Levels (`Vortag Hoch`) und
/// Alarme behalten ihre Beschriftung, verzögerte Bänder der erwarteten
/// Bewegung fehlen dort.
pub(super) fn pane_lines(
    p: &Pane,
    portfolio: &Portfolio,
    alerts: &AlertStore,
    drawings: &DrawingStore,
    settings: Settings,
    several: bool,
    now_secs: i64,
) -> (Vec<kw_core::PriceLine>, Option<kw_core::OptionDecor>) {
    let (mut lines, options) = if settings.positions {
        p.position_lines(&portfolio.holdings, &portfolio.greeks, several)
    } else {
        (Vec::new(), None)
    };
    if several {
        kw_core::plain_lines(&mut lines);
    }
    if settings.key_levels {
        lines.extend(p.key_levels(now_secs));
    }
    // Ein gewählter Indikator, unabhängig vom Schalter der Kursmarken.
    lines.extend(p.year_open_line());
    if let Some(ak) = p.alert_key() {
        let eval_time = p
            .live
            .as_ref()
            .is_some_and(Live::is_live_or_weekend)
            .then_some(now_secs)
            .or_else(|| p.chart.bars.last().map(|b| b.time))
            .unwrap_or(now_secs);
        let geom = [p.alert_geom()];
        lines.extend(alerts.lines_for(&ak, drawings, eval_time, &geom));
    }
    (lines, options)
}

/// Aktualisiert `last_countdown_drawn` je Zelle anhand der im fertigen
/// Gesamtbild sichtbaren Labels und liefert das neue `countdown_drawn`-Flag
/// des Fensters. Ein Label gilt nur dann als verdeckt, wenn sein ganzer
/// sichtbarer Kasten (Text in `metrics` und `scale`, beschnitten auf seinen
/// Ausschnitt) unter einer Ebene mit Einstellungen, Popovers oder Tooltips
/// liegt ([`kw_core::Scene::layer_covers`]); halb verdeckte Countdowns
/// laufen weiter.
pub(super) fn refresh_countdown_visibility(
    panes: &mut [Pane],
    scene: &kw_core::Scene,
    cells: &[PlotRect],
    extras: &[Extras],
    visible_window: bool,
    metrics: kw_core::TextMetrics,
    scale: f64,
) -> bool {
    for p in panes.iter_mut().skip(cells.len()) {
        p.last_countdown_drawn = false;
    }
    for ((p, cell), extra) in panes.iter_mut().zip(cells).zip(extras) {
        let x0 = cell.x0;
        let y0 = cell.y0;
        let x1 = x0.saturating_add(i32::try_from(cell.width).unwrap_or(i32::MAX));
        let y1 = y0.saturating_add(i32::try_from(cell.height).unwrap_or(i32::MAX));
        p.last_countdown_drawn = p.last_countdown_drawn
            && extra.countdown.as_deref().is_some_and(|cd| {
                scene.labels.iter().any(|l| {
                    l.style == TextStyle::OnLine
                        && l.text == cd
                        && l.left >= x0
                        && l.left < x1
                        && l.top >= y0
                        && l.top < y1
                        && !label_hidden(scene, l, metrics, scale)
                })
            });
    }
    visible_window && panes.iter().any(|p| p.last_countdown_drawn)
}

/// `true`, wenn vom Label nichts zu sehen ist: sein Kasten, beschnitten auf
/// seinen Ausschnitt, ist leer oder ganz unter einer Ebene.
fn label_hidden(
    scene: &kw_core::Scene,
    l: &kw_core::Label,
    metrics: kw_core::TextMetrics,
    scale: f64,
) -> bool {
    let w = i64::from(metrics.box_width(&l.text, scale));
    let h = i64::from(metrics.box_height(scale));
    let (cx0, cy0) = (i64::from(l.clip.x0), i64::from(l.clip.y0));
    let (cx1, cy1) = (
        cx0 + i64::from(l.clip.width),
        cy0 + i64::from(l.clip.height),
    );
    let x0 = i64::from(l.left).max(cx0);
    let y0 = i64::from(l.top).max(cy0);
    let x1 = (i64::from(l.left) + w).min(cx1);
    let y1 = (i64::from(l.top) + h).min(cy1);
    if x1 <= x0 || y1 <= y0 {
        return true;
    }
    let (Ok(x), Ok(y), Ok(bw), Ok(bh)) = (
        i32::try_from(x0),
        i32::try_from(y0),
        u32::try_from(x1 - x0),
        u32::try_from(y1 - y0),
    ) else {
        return false;
    };
    scene.layer_covers(x, y, bw, bh)
}

#[cfg(test)]
mod tests {
    use kw_core::{ChartLayout, Decor, Navigator, TimeIndex, chart_scene};
    use kw_ib::live::Status;

    /// Der Kern erkennt Warnungen am Text des Zustands
    /// (`chart/plot_text.rs`). Ein neuer oder umbenannter Zustand fällt hier
    /// auf, statt still wie eine ruhige Angabe auszusehen.
    #[test]
    fn every_state_without_live_prices_warns_in_the_chart() {
        let metrics = kw_render::metrics();
        let layout = ChartLayout::new(1200, 700, 1.0, metrics, 7);
        let view = Navigator::new(0.25).layout(&[], layout.plot, 1.0);
        let index = TimeIndex::new(&[], jiff::tz::TimeZone::UTC, 300);
        let warn = kw_core::TextStyle::Drawing(kw_core::DrawingColor::Amber);
        let states = [
            (Status::Loading, "Lädt …"),
            (Status::Delayed, "Kurse verzögert"),
            (Status::Stale, "Kurse veraltet"),
            (
                Status::Disconnected { retry_in: 5 },
                "TWS getrennt, neuer Versuch in 5 s",
            ),
            (Status::NoData, "Keine Daten"),
            (Status::NoPermission, "Keine Berechtigung"),
            (
                Status::CompetingSession { retry_in: 5 },
                "Andere Sitzung aktiv, neuer Versuch in 5 s",
            ),
            (Status::UnknownContract, "Kontrakt unbekannt"),
            (Status::ClientIdInUse, "Client-ID belegt"),
            (
                Status::ClientIdWait { retry_in: 5 },
                "Client-ID belegt, neuer Versuch in 5 s",
            ),
        ];
        for (state, shown) in states {
            let text = state.text();
            let mut decor = Decor::minimal(&index, None, metrics);
            decor.status = Some(&text);
            let scene = chart_scene(&[], &view, &layout, decor, None);
            let label = scene.labels.iter().find(|l| l.text == shown);
            let style = label.unwrap_or_else(|| panic!("{shown} fehlt")).style;
            assert_eq!(style == warn, state != Status::Loading, "{shown}");
        }
    }
}
