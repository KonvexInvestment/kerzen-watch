//! Zeichentools im Fenster: Entwurf, Vorschau, Abschluss und die
//! Eingaben beim Zeichnen.

use super::*;

/// Vorschau eines laufenden Entwurfs, einer Messung und eines Magnet-Fangpunkts.
#[derive(Default)]
pub(super) struct DraftPreview {
    pub(super) drawing: Option<(usize, Drawing)>,
    pub(super) measure: Option<(usize, MeasureOverlay)>,
    pub(super) magnet: Option<(usize, DrawAnchor)>,
}

/// Laufender Entwurf beim Setzen einer neuen Zeichnung.
#[derive(Debug, Clone)]
pub(super) enum DraftState {
    /// Erster Punkt gesetzt; zweiter Punkt folgt der Maus.
    TwoPoint {
        pane: usize,
        tool: DrawTool,
        a: DrawAnchor,
        press_px: (f64, f64),
        holding: bool,
    },
    /// Basislinie eines Parallelkanals steht; Breite folgt der Maus.
    ChannelWidth {
        pane: usize,
        a: DrawAnchor,
        b: DrawAnchor,
    },
}

impl ChartWindow {
    /// Live-Vorschau der Zeichnung in Arbeit (oder 1-Klick-Vorschau für
    /// horizontale/vertikale Linien) samt Magnet-Fangpunkt.
    pub(super) fn draft_preview(&mut self, cells: &[PlotRect], scale: f64) -> DraftPreview {
        let mut preview_draw = None;
        let mut preview_measure = self.measure;
        let mut magnet_snap = None;
        let shift = self.modifiers.shift_key();
        let magnet = self.magnet;

        // 1. Laufender Entwurf (2-Punkt oder Kanal-Breite).
        if let Some(draft) = self.draft.clone() {
            match draft {
                DraftState::TwoPoint {
                    pane: pi, tool, a, ..
                } => {
                    if let Some(cell) = cells.get(pi).copied()
                        && let Some(mouse) = self.mouse
                    {
                        let local = pane::local_point(mouse, cell);
                        let p = &mut self.panes[pi];
                        let bar_secs = p.bar_size_effective().seconds();
                        if let Some(view) = p.view(cell, scale)
                            && let Some((raw_b, snapped)) = anchor_at(
                                &p.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                p.chart.min_tick,
                                magnet,
                            )
                        {
                            if snapped {
                                magnet_snap = Some((pi, raw_b));
                            }
                            let b = match tool {
                                DrawTool::Trendline | DrawTool::Ray | DrawTool::Channel => {
                                    constrain_anchor(
                                        &p.chart.bars,
                                        bar_secs,
                                        &view,
                                        a,
                                        raw_b,
                                        p.chart.min_tick,
                                        shift,
                                        tool != DrawTool::Channel,
                                    )
                                }
                                _ => raw_b,
                            };
                            if tool == DrawTool::Measure {
                                preview_measure = Some((pi, MeasureOverlay { a, b }));
                            } else if let Some(shape) = shape_for_two_points(tool, a, b) {
                                preview_draw = Some((
                                    pi,
                                    Drawing {
                                        id: 0,
                                        shape,
                                        color: self.draw_color,
                                        style: self.draw_style,
                                        width: self.draw_width,
                                    },
                                ));
                            }
                        }
                    }
                }
                DraftState::ChannelWidth { pane: pi, a, b } => {
                    if let Some(cell) = cells.get(pi).copied()
                        && let Some(mouse) = self.mouse
                    {
                        let local = pane::local_point(mouse, cell);
                        let p = &mut self.panes[pi];
                        let bar_secs = p.bar_size_effective().seconds();
                        if let Some(view) = p.view(cell, scale) {
                            let offset = channel_offset_at(
                                a,
                                b,
                                &p.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                p.chart.min_tick,
                            );
                            preview_draw = Some((
                                pi,
                                Drawing {
                                    id: 0,
                                    shape: DrawingShape::Channel {
                                        a,
                                        b,
                                        price_offset: offset,
                                    },
                                    color: self.draw_color,
                                    style: self.draw_style,
                                    width: self.draw_width,
                                },
                            ));
                        }
                    }
                }
            }
            return DraftPreview {
                drawing: preview_draw,
                measure: preview_measure,
                magnet: magnet_snap,
            };
        }

        // 2. Vorschau vor dem ersten Klick für aktive Zeichentools.
        if self.tool != DrawTool::Crosshair
            && let Some((pi, _)) = self.under_mouse(cells)
            && let Some((local, view, bar_secs, _)) = self.plot_cursor_in(pi, cells, scale)
        {
            let p = &self.panes[pi];
            if let Some((a, snapped)) = anchor_at(
                &p.chart.bars,
                bar_secs,
                &view,
                local,
                p.chart.min_tick,
                magnet,
            ) {
                if snapped {
                    magnet_snap = Some((pi, a));
                }
                let shape = match self.tool {
                    DrawTool::HorizontalLine => {
                        Some(DrawingShape::HorizontalLine { price: a.price })
                    }
                    DrawTool::VerticalLine => Some(DrawingShape::VerticalLine { time: a.time }),
                    _ => None,
                };
                if let Some(shape) = shape {
                    preview_draw = Some((
                        pi,
                        Drawing {
                            id: 0,
                            shape,
                            color: self.draw_color,
                            style: self.draw_style,
                            width: self.draw_width,
                        },
                    ));
                }
            } else if self.tool == DrawTool::HorizontalLine {
                // Auch bei leerer Kerzenreihe geht eine horizontale Linie.
                let price = snap(view.y_to_price(local.1), p.chart.min_tick);
                if price.is_finite() {
                    preview_draw = Some((
                        pi,
                        Drawing {
                            id: 0,
                            shape: DrawingShape::HorizontalLine { price },
                            color: self.draw_color,
                            style: self.draw_style,
                            width: self.draw_width,
                        },
                    ));
                }
            }
        }
        DraftPreview {
            drawing: preview_draw,
            measure: preview_measure,
            magnet: magnet_snap,
        }
    }

    /// Beendet eine 2-Punkt-Zeichnung (entweder beim zweiten Klick oder beim
    /// Loslassen nach Ziehen).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_two_point(
        &mut self,
        pane_idx: usize,
        tool: DrawTool,
        a: DrawAnchor,
        local: (f64, f64),
        cells: &[PlotRect],
        scale: f64,
        drawings: &mut DrawingStore,
    ) -> Option<ListAction> {
        let cell = *cells.get(pane_idx)?;
        let shift = self.modifiers.shift_key();
        let magnet = self.magnet;
        let pane = &mut self.panes[pane_idx];
        let key = pane.drawing_key()?;
        let bar_secs = pane.bar_size_effective().seconds();
        let view = pane.view(cell, scale)?;
        let (raw_b, _) = anchor_at(
            &pane.chart.bars,
            bar_secs,
            &view,
            local,
            pane.chart.min_tick,
            magnet,
        )?;
        let b = match tool {
            DrawTool::Trendline | DrawTool::Ray | DrawTool::Channel => constrain_anchor(
                &pane.chart.bars,
                bar_secs,
                &view,
                a,
                raw_b,
                pane.chart.min_tick,
                shift,
                tool != DrawTool::Channel,
            ),
            _ => raw_b,
        };
        let degenerate = a.time == b.time && (a.price - b.price).abs() <= 1e-12;
        if tool == DrawTool::Channel {
            // Ein Parallelkanal speichert den Abstand als Preisversatz; eine
            // rein senkrechte Basislinie hätte Fläche 0.
            if a.time == b.time {
                if let Some(DraftState::TwoPoint { holding, .. }) = self.draft.as_mut() {
                    *holding = false;
                }
                return None;
            }
            self.draft = Some(DraftState::ChannelWidth {
                pane: pane_idx,
                a,
                b,
            });
            self.want_frame();
            return None;
        }
        if tool == DrawTool::Ray && degenerate {
            if let Some(DraftState::TwoPoint { holding, .. }) = self.draft.as_mut() {
                *holding = false;
            }
            return None;
        }
        self.draft = None;
        if tool == DrawTool::Measure {
            self.measure = Some((pane_idx, MeasureOverlay { a, b }));
            if !self.stay_in_tool {
                self.tool = DrawTool::Crosshair;
            }
            self.want_frame();
            return None;
        }
        let shape = shape_for_two_points(tool, a, b)?;
        let id = drawings.add(
            &key,
            shape,
            self.draw_color,
            self.draw_style,
            self.draw_width,
        )?;
        self.selected_drawing = Some((key, id));
        self.drawings_hidden = false;
        if !self.stay_in_tool {
            self.tool = DrawTool::Crosshair;
        }
        self.want_frame();
        Some(ListAction::Drawings)
    }

    /// Eingaben für Zeichnungen (Werkzeuge, Auswahl, Ziehen, Alt+Klick-Kürzel).
    /// `Some(action)`, wenn das Ereignis erledigt ist und der Chart sich nicht
    /// verschieben soll.
    pub(super) fn drawing_input(
        &mut self,
        event: &WindowEvent,
        drawings: &mut DrawingStore,
        cells: &[PlotRect],
    ) -> Option<Option<ListAction>> {
        let scale = self.scale()?;
        match event {
            // Rechtsklick bricht Entwurf ab, verlässt aktives Werkzeug oder hebt
            // Auswahl/Messung auf.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                if self.draft.take().is_some()
                    || self.measure.take().is_some()
                    || self.selected_drawing.take().is_some()
                    || self.tool != DrawTool::Crosshair
                {
                    self.tool = DrawTool::Crosshair;
                    self.want_frame();
                    return Some(None);
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (i, cell) = self.under_mouse(cells)?;
                let (local, view, bar_secs, key) = self.plot_cursor_in(i, cells, scale)?;

                // 1. Laufender Entwurf (Klick 2 oder 3).
                if let Some(draft) = self.draft.clone() {
                    match draft {
                        DraftState::TwoPoint {
                            pane: pi, tool, a, ..
                        } if pi == i => {
                            let action =
                                self.finish_two_point(pi, tool, a, local, cells, scale, drawings);
                            return Some(action);
                        }
                        DraftState::ChannelWidth { pane: pi, a, b } if pi == i => {
                            let pane = &self.panes[pi];
                            let offset = channel_offset_at(
                                a,
                                b,
                                &pane.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                pane.chart.min_tick,
                            );
                            self.draft = None;
                            let shape = DrawingShape::Channel {
                                a,
                                b,
                                price_offset: offset,
                            };
                            let action = drawings
                                .add(
                                    &key,
                                    shape,
                                    self.draw_color,
                                    self.draw_style,
                                    self.draw_width,
                                )
                                .map(|id| {
                                    self.selected_drawing = Some((key, id));
                                    self.drawings_hidden = false;
                                    ListAction::Drawings
                                });
                            if !self.stay_in_tool {
                                self.tool = DrawTool::Crosshair;
                            }
                            self.want_frame();
                            return Some(action);
                        }
                        _ => {
                            self.draft = None;
                        }
                    }
                }

                // 2. Aktives Zeichentool (Klick 1).
                if self.tool != DrawTool::Crosshair {
                    self.measure = None;
                    let magnet = self.magnet;
                    let pane = &self.panes[i];
                    let min_tick = pane.chart.min_tick;
                    match self.tool {
                        DrawTool::HorizontalLine => {
                            let price = anchor_at(
                                &pane.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                min_tick,
                                magnet,
                            )
                            .map(|(a, _)| a.price)
                            .unwrap_or_else(|| snap(view.y_to_price(local.1), min_tick));
                            let action = drawings
                                .add(
                                    &key,
                                    DrawingShape::HorizontalLine { price },
                                    self.draw_color,
                                    self.draw_style,
                                    self.draw_width,
                                )
                                .map(|id| {
                                    self.selected_drawing = Some((key, id));
                                    self.drawings_hidden = false;
                                    ListAction::Drawings
                                });
                            if !self.stay_in_tool {
                                self.tool = DrawTool::Crosshair;
                            }
                            self.want_frame();
                            return Some(action);
                        }
                        DrawTool::VerticalLine => {
                            if let Some((a, _)) =
                                anchor_at(&pane.chart.bars, bar_secs, &view, local, min_tick, false)
                            {
                                let action = drawings
                                    .add(
                                        &key,
                                        DrawingShape::VerticalLine { time: a.time },
                                        self.draw_color,
                                        self.draw_style,
                                        self.draw_width,
                                    )
                                    .map(|id| {
                                        self.selected_drawing = Some((key, id));
                                        self.drawings_hidden = false;
                                        ListAction::Drawings
                                    });
                                if !self.stay_in_tool {
                                    self.tool = DrawTool::Crosshair;
                                }
                                self.want_frame();
                                return Some(action);
                            }
                            return Some(None);
                        }
                        tool @ (DrawTool::Trendline
                        | DrawTool::Ray
                        | DrawTool::Rectangle
                        | DrawTool::Channel
                        | DrawTool::FibRetracement
                        | DrawTool::Measure) => {
                            if let Some((a, _)) = anchor_at(
                                &pane.chart.bars,
                                bar_secs,
                                &view,
                                local,
                                min_tick,
                                magnet,
                            ) {
                                self.selected_drawing = None;
                                self.draft = Some(DraftState::TwoPoint {
                                    pane: i,
                                    tool,
                                    a,
                                    press_px: local,
                                    holding: true,
                                });
                                self.pressed = Some(i);
                                self.want_frame();
                            }
                            return Some(None);
                        }
                        DrawTool::Crosshair => {}
                    }
                }

                // 3. Fadenkreuz-Modus: Alt+Klick-Kürzel für schnelle horizontale Linie.
                if self.modifiers.alt_key() && !self.drawings_hidden {
                    let hit = hit_test(
                        drawings.get(&key),
                        &self.panes[i].chart.bars,
                        bar_secs,
                        &view,
                        local,
                        None,
                    );
                    let changed = match hit {
                        Some(h)
                            if matches!(
                                drawings.find(&key, h.id).map(|d| &d.shape),
                                Some(DrawingShape::HorizontalLine { .. })
                            ) =>
                        {
                            if self
                                .selected_drawing
                                .as_ref()
                                .is_some_and(|(_, id)| *id == h.id)
                            {
                                self.selected_drawing = None;
                            }
                            drawings.remove(&key, h.id)
                        }
                        _ => {
                            let price =
                                snap(view.y_to_price(local.1), self.panes[i].chart.min_tick);
                            drawings
                                .add(
                                    &key,
                                    DrawingShape::HorizontalLine { price },
                                    self.draw_color,
                                    self.draw_style,
                                    self.draw_width,
                                )
                                .is_some()
                        }
                    };
                    self.hovered_drawing = None;
                    if changed {
                        self.want_frame();
                    }
                    return Some(changed.then_some(ListAction::Drawings));
                }

                // 4. Bestehende Zeichnung anklicken / greifen zum Ziehen.
                if !self.drawings_hidden {
                    let selected = self
                        .selected_drawing
                        .as_ref()
                        .filter(|(k, _)| k == &key)
                        .map(|(_, id)| *id);
                    if let Some(hit) = hit_test(
                        drawings.get(&key),
                        &self.panes[i].chart.bars,
                        bar_secs,
                        &view,
                        local,
                        selected,
                    ) && let Some(d) = drawings.find(&key, hit.id)
                    {
                        self.selected_drawing = Some((key.clone(), hit.id));
                        self.measure = None;
                        self.drag_drawing = Some((
                            i,
                            DrawingDrag {
                                key,
                                id: hit.id,
                                handle: hit.handle,
                                origin: d.shape.clone(),
                                start_px: local,
                            },
                            drawings.snapshot(),
                        ));
                        self.pressed = Some(i);
                        self.want_frame();
                        let _ = cell;
                        return Some(None);
                    }
                }

                // Klick ins Leere: Auswahl und Messung aufheben, Chart normal verschieben.
                if self.selected_drawing.take().is_some() || self.measure.take().is_some() {
                    self.want_frame();
                }
                None
            }
            WindowEvent::CursorMoved { .. } => {
                // Laufendes Ziehen einer bestehenden Zeichnung (nur das kleine
                // `DrawingDrag` kopieren, nie die gesamte Undo-Sicherung).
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
                    // Fadenkreuz läuft weiter mit.
                    return None;
                }
                // Live-Vorschau beim Zeichnen oder bei aktivem Werkzeug.
                if self.draft.is_some() || self.tool != DrawTool::Crosshair {
                    self.want_frame();
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            }
            | WindowEvent::Focused(false) => {
                let is_release = matches!(event, WindowEvent::MouseInput { .. });
                // Laufendes Ziehen einer Zeichnung beenden.
                if let Some((_, drag, before)) = self.drag_drawing.take() {
                    let changed = drawings
                        .find(&drag.key, drag.id)
                        .is_some_and(|d| d.shape != drag.origin);
                    if changed {
                        drawings.push_undo(before);
                        return Some(Some(ListAction::Drawings));
                    }
                    return Some(None);
                }
                // Ziehen-und-Loslassen beim 2-Punkt-Entwurf.
                if let Some(DraftState::TwoPoint {
                    pane: pi,
                    tool,
                    a,
                    press_px,
                    holding: true,
                }) = self.draft.clone()
                {
                    if !is_release {
                        self.draft = None;
                        self.want_frame();
                        return Some(None);
                    }
                    if let Some(&cell) = cells.get(pi)
                        && let Some(mouse) = self.mouse
                    {
                        let local = pane::local_point(mouse, cell);
                        let dist = (local.0 - press_px.0).hypot(local.1 - press_px.1);
                        if dist >= DRAG_DRAW_THRESHOLD_LOGICAL * scale {
                            let action =
                                self.finish_two_point(pi, tool, a, local, cells, scale, drawings);
                            return Some(action);
                        }
                    }
                    // Normaler Klick (kaum bewegt): Entwurf bleibt offen für Klick 2.
                    if let Some(DraftState::TwoPoint { holding, .. }) = self.draft.as_mut() {
                        *holding = false;
                    }
                    return Some(None);
                }
                None
            }
            _ => None,
        }
    }
}

/// Erzeugt die Geometrie einer 2-Punkt-Zeichnung (bei Parallelkanal die
/// vorläufige Basislinie für die Vorschau vor Schritt 3).
pub(super) fn shape_for_two_points(
    tool: DrawTool,
    a: DrawAnchor,
    b: DrawAnchor,
) -> Option<DrawingShape> {
    let shape = match tool {
        DrawTool::Trendline => DrawingShape::Trendline { a, b },
        DrawTool::Ray => DrawingShape::Ray { a, b },
        DrawTool::Rectangle => DrawingShape::Rectangle { a, b },
        DrawTool::FibRetracement => DrawingShape::FibRetracement { a, b },
        DrawTool::Channel => DrawingShape::Trendline { a, b },
        _ => return None,
    };
    shape.is_valid().then_some(shape)
}

/// Werkzeug-Kürzel `Alt + T/R/H/V/B/C/F/M` (ohne Strg, Super oder Shift,
/// damit AltGr unter Windows kein Werkzeug auslöst).
pub(super) fn tool_shortcut(key: &Key, m: ModifiersState) -> Option<DrawTool> {
    if !m.alt_key() || m.control_key() || m.super_key() || m.shift_key() {
        return None;
    }
    let Key::Character(k) = key else {
        return None;
    };
    match k.to_ascii_lowercase().as_str() {
        "t" => Some(DrawTool::Trendline),
        "r" => Some(DrawTool::Ray),
        "h" => Some(DrawTool::HorizontalLine),
        "v" => Some(DrawTool::VerticalLine),
        "b" => Some(DrawTool::Rectangle),
        "c" => Some(DrawTool::Channel),
        "f" => Some(DrawTool::FibRetracement),
        "m" => Some(DrawTool::Measure),
        _ => None,
    }
}
