//! Tastatur: Eingaben im Fenster und Tastenkürzel.

use super::*;

impl ChartWindow {
    /// Taste im Fenster: Einstellungen, Popovers, Werkzeuge, Zeichnungen und
    /// (bei Live-Charts) Symbol-/Zeitraum-Eingabe sowie Watchlist (`↑`/`↓`,
    /// `+`, `-`).
    pub(super) fn key(
        &mut self,
        event: &KeyEvent,
        list: &Watchlist,
        drawings: &mut DrawingStore,
        alerts: &mut AlertStore,
        settings: &Settings,
    ) -> Option<ListAction> {
        // Bei offenem Menü der Einstellungen wirkt keine Taste auf Chart,
        // Zeichnungen oder Watchlist dahinter; Esc schließt es (Codex
        // Einstellungen R1). Passt das Menü nicht ins Fenster, wird der
        // Zustand sofort zurückgesetzt, statt Eingaben unsichtbar zu schlucken.
        if self.settings_open {
            if self.gfx.is_some() && self.settings_layout(settings).is_none() {
                self.settings_open = false;
            } else {
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape)
                {
                    self.toggle_settings(settings);
                }
                return None;
            }
        }
        if event.state != ElementState::Pressed {
            return None;
        }
        // Menüs der Kopfleiste ohne Platz (Fenster verkleinert): zu, statt
        // Tasten unsichtbar zu sperren.
        if let Some(g) = self.gfx.as_ref() {
            let size = g.window.inner_size();
            let scale = g.window.scale_factor();
            self.close_hidden_menus(size.width, size.height, scale);
        }
        // Escape schließt Kontextmenü, Popovers, Eingabe, laufende
        // Entwürfe/Messungen, wechselt zurück zum Fadenkreuz oder hebt die Auswahl auf.
        if event.logical_key == Key::Named(NamedKey::Escape) {
            if self.close_context_menu() {
                return None;
            }
            if self.close_indicator_menu() {
                return None;
            }
            if self.close_chart_style_menu() {
                return None;
            }
            if self.layout_open {
                self.layout_open = false;
                self.hover_layout = None;
                self.want_frame();
                return None;
            }
            if self.entry.is_open() {
                self.entry.cancel();
                self.hover_search = None;
                self.want_frame();
                return Some(ListAction::Search(String::new()));
            }
            if self.abort_drag(drawings) {
                return None;
            }
            if self.draft.take().is_some() {
                self.pressed = None;
                self.tool = DrawTool::Crosshair;
                self.want_frame();
                return None;
            }
            if self.measure.take().is_some() {
                self.want_frame();
                return None;
            }
            if self.tool != DrawTool::Crosshair {
                self.tool = DrawTool::Crosshair;
                self.want_frame();
                return None;
            }
            if self.selected_drawing.take().is_some() {
                self.want_frame();
                return None;
            }
            return None;
        }

        // Während eines laufenden Ziehens einer Zeichnung lösen andere Tasten
        // weder Symbolwechsel noch Werkzeugwechsel aus (nur Esc bricht oben ab).
        if self.drag_drawing.is_some() {
            return None;
        }

        let m = self.modifiers;
        // `#` und `@` liegen auf manchen Tastaturen hinter Option bzw. AltGr
        // (unter Windows Strg + Alt); als Zeichen gelten sie trotzdem (Codex
        // Paket 2 R1, Formeln R1).
        let hash = modified_sign(event.text.as_deref());

        // Werkzeug-Kürzel: Alt + T/R/H/V/B/C/F/M sowie Alt + A (Preis-Alarm am
        // Mauszeiger), ohne Eingabe, offenes Menü und nicht `#`.
        if self.has_chrome()
            && !self.entry.is_open()
            && !self.layout_open
            && !self.indicators_open
            && !self.chart_style_open
            && self.context_menu.is_none()
            && !event.repeat
            && !hash
        {
            let plain_key = event.key_without_modifiers();
            if m.alt_key()
                && !m.super_key()
                && !m.control_key()
                && !m.shift_key()
                && matches!(&plain_key, Key::Character(c) if c.eq_ignore_ascii_case("a"))
            {
                let cells = self.cells();
                return self.add_price_alert_at_cursor(&cells, alerts);
            }
            if let Some(tool) = tool_shortcut(&plain_key, m) {
                self.tool = if self.tool == tool {
                    DrawTool::Crosshair
                } else {
                    tool
                };
                self.draft = None;
                self.measure = None;
                self.hovered_drawing = None;
                self.layout_open = false;
                self.want_frame();
                return None;
            }
        }

        if swallowed(m, event.text.as_deref()) {
            return None;
        }

        // Entf oder Rücktaste entfernt die markierte Zeichnung oder die
        // Zeichnung unter der Maus (nicht bei offener Eingabe, offenem
        // Layout-Menü oder während eines Ziehens).
        let cells = self.cells();
        if self.has_chrome()
            && !self.entry.is_open()
            && !self.layout_open
            && !self.indicators_open
            && !self.chart_style_open
            && self.context_menu.is_none()
            && !self.drawings_hidden
            && self.drag_drawing.is_none()
            && self.draft.is_none()
            && matches!(
                event.logical_key,
                Key::Named(NamedKey::Delete | NamedKey::Backspace)
            )
        {
            let active_key = self.current().drawing_key();
            let active_selected = self
                .selected_drawing
                .as_ref()
                .is_some_and(|(k, _)| active_key.as_deref() == Some(k.as_str()));
            if active_selected && let Some((key, id)) = self.selected_drawing.take() {
                self.hovered_drawing = None;
                if drawings.remove(&key, id) {
                    self.want_frame();
                    return Some(ListAction::Drawings);
                }
            } else if let Some((i, hit)) = self.drawing_hit_at(drawings, &cells)
                && let Some(key) = self.panes[i].drawing_key()
            {
                self.hovered_drawing = None;
                if drawings.remove(&key, hit.id) {
                    self.want_frame();
                    return Some(ListAction::Drawings);
                }
            }
            return None;
        }

        // Taste `Ende` springt im aktiven Chart zurück an die neueste Kerze.
        if !self.entry.is_open()
            && !self.layout_open
            && !self.indicators_open
            && !self.chart_style_open
            && self.context_menu.is_none()
            && self.drag_drawing.is_none()
            && self.draft.is_none()
            && event.logical_key == Key::Named(NamedKey::End)
        {
            if let (Some(&cell), Some(scale)) = (cells.get(self.active), self.scale())
                && self.panes[self.active].jump_to_latest(cell, scale)
            {
                self.hover_jump = None;
                self.want_frame();
            }
            return None;
        }

        if let Some(action) = self.open_menu_key(&event.logical_key, event.repeat) {
            return action;
        }

        // Testdatei und künstliche Reihe: kein Wechsel, aber Indikatoren
        // lassen sich tippen (`/sma 50`, Codex Indikatoren R1).
        if !self.can_switch() {
            let typed_mark = event
                .text
                .as_deref()
                .is_some_and(|t| t.starts_with(INDICATOR_MARK));
            let indicator = self.entry.text().starts_with(INDICATOR_MARK)
                || (!self.entry.is_open() && typed_mark);
            if !indicator {
                return None;
            }
        }
        if !self.entry.is_open() {
            let current = self.current().current_item();
            match &event.logical_key {
                Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
                    let down = *named == NamedKey::ArrowDown;
                    if let Some(item) = list.step(current.as_ref(), down) {
                        self.switch(item.wish());
                    }
                    return None;
                }
                Key::Character(c) if c == "+" => return current.map(ListAction::Add),
                Key::Character(c) if c == "-" => return current.map(ListAction::Remove),
                _ => {}
            }
        }
        let changed = match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                let was = self.entry.clone();
                match self.entry.submit() {
                    Some(Wish::Group(name)) => {
                        self.hover_search = None;
                        self.want_frame();
                        return Some(ListAction::Group(name));
                    }
                    Some(Wish::Raster(grid)) => {
                        self.hover_search = None;
                        self.want_frame();
                        return Some(ListAction::Raster(grid));
                    }
                    Some(Wish::Indicator(indicator)) => {
                        self.hover_search = None;
                        self.want_frame();
                        return self
                            .toggle_indicator(indicator, true)
                            .then_some(ListAction::Indicators);
                    }
                    Some(wish) => {
                        self.hover_search = None;
                        self.switch(wish);
                    }
                    None => {}
                }
                self.entry != was
            }
            // ↓/↑ wählt in den Treffern der Suche.
            Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
                if self.entry.step(*named == NamedKey::ArrowDown) {
                    self.want_frame();
                }
                return None;
            }
            Key::Named(NamedKey::Backspace) => self.entry.backspace(),
            _ => event.text.as_deref().is_some_and(|t| {
                self.layout_open = false;
                self.close_indicator_menu();
                self.close_chart_style_menu();
                self.close_context_menu();
                self.entry.type_text(t)
            }),
        };
        if !changed {
            return None;
        }
        self.want_frame();
        // Jede Änderung geht an die Suche; ohne Symbol (leer, Escape, Enter,
        // Kerzengröße) als leere Eingabe, damit keine verlassene Suche mehr
        // läuft (Codex Paket 2 R1).
        Some(ListAction::Search(
            self.entry.query().unwrap_or_default().to_owned(),
        ))
    }
}

/// Folge einer Taste in einem offenen Menü ([`step_menu`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuKey<T> {
    /// Taste verbraucht; die markierte Zeile kann sich geändert haben.
    Used,
    /// Enter auf dieser Zeile.
    Chosen(T),
}

/// Taste in einem offenen Menü mit den Zeilen `rows`: ↑/↓ verschiebt die
/// Markierung `mark` um eine Zeile und bleibt an den Enden stehen (ohne
/// Markierung ab `from`, sonst ab der ersten bzw. letzten Zeile); Enter
/// wählt die markierte Zeile, ohne Markierung `from`. `+` und `-` werden
/// verschluckt, damit die Watchlist dahinter unberührt bleibt. `None`: Die
/// Taste geht ihren üblichen Weg (andere Zeichen schließen das Menü und
/// beginnen die Eingabe).
pub(super) fn step_menu<T: Copy + PartialEq>(
    key: &Key,
    rows: &[T],
    mark: &mut Option<T>,
    from: Option<T>,
) -> Option<MenuKey<T>> {
    match key {
        Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
            let down = *named == NamedKey::ArrowDown;
            let last = rows.len().saturating_sub(1);
            let at = mark
                .or(from)
                .and_then(|m| rows.iter().position(|&r| r == m));
            let next = match at {
                Some(i) if down => (i + 1).min(last),
                Some(i) => i.saturating_sub(1),
                None if down => 0,
                None => last,
            };
            if let Some(&row) = rows.get(next) {
                *mark = Some(row);
            }
            Some(MenuKey::Used)
        }
        Key::Named(NamedKey::Enter) => Some(mark.or(from).map_or(MenuKey::Used, MenuKey::Chosen)),
        Key::Character(c) if c == "+" || c == "-" => Some(MenuKey::Used),
        _ => None,
    }
}

impl ChartWindow {
    /// Taste bei offenem Menü der Darstellung oder „Indikatoren“
    /// ([`step_menu`]). Darstellung: Enter übernimmt die Art für die aktive
    /// Zelle und schließt. Indikatoren: Enter schaltet die Art um, das Menü
    /// bleibt offen, weil oft mehrere gewählt werden. `Some`, wenn die
    /// Taste verbraucht ist, mit der Folge für die App.
    ///
    /// `repeat`: Die Taste wird gehalten. Ein wiederholtes Enter wird
    /// verschluckt, sonst schaltete gehaltenes Enter dieselbe Art im Takt
    /// der Wiederholung an und aus und speicherte jedes Mal (Codex Analyse
    /// R2); Pfeile dürfen wiederholen.
    pub(super) fn open_menu_key(&mut self, key: &Key, repeat: bool) -> Option<Option<ListAction>> {
        if self.entry.is_open() {
            return None;
        }
        if repeat
            && (self.chart_style_open || self.indicators_open)
            && *key == Key::Named(NamedKey::Enter)
        {
            return Some(None);
        }
        if self.chart_style_open {
            let mut mark = self.hover_chart_style;
            let used = step_menu(key, &ChartStyle::ALL, &mut mark, Some(self.current().style))?;
            self.hover_chart_style = mark;
            self.want_frame();
            return Some(match used {
                MenuKey::Used => None,
                MenuKey::Chosen(style) => {
                    self.close_chart_style_menu();
                    self.set_chart_style(self.active, style)
                        .then_some(ListAction::ChartStyle)
                }
            });
        }
        if self.indicators_open {
            let mut mark = self.hover_indicator;
            let used = step_menu(key, &Indicator::MENU, &mut mark, None)?;
            self.hover_indicator = mark;
            self.want_frame();
            return Some(match used {
                MenuKey::Used => None,
                MenuKey::Chosen(indicator) => self
                    .toggle_indicator(indicator, false)
                    .then_some(ListAction::Indicators),
            });
        }
        None
    }
}

/// Tastenkürzel für Fenster und Zeichen-Verlauf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    NewWindow,
    CloseWindow,
    /// Watchlist-Leiste ein- oder ausblenden.
    ToggleList,
    /// Menü der Einstellungen auf oder zu (Befehl bzw. Strg + Komma).
    Settings,
    /// Letzte Zeichenänderung rückgängig machen (Befehl/Strg + Z).
    Undo,
    /// Rückgängig gemachte Zeichenänderung wiederholen (Befehl+Shift+Z / Strg+Y / Strg+Shift+Z).
    Redo,
}

/// Befehl + N, W, L, Komma, Z (und Shift+Z) am Mac, sonst Strg + N, W, L,
/// Komma, Z, Y (und Shift+Z); ohne Wiederholung.
pub fn shortcut(event: &KeyEvent, m: ModifiersState) -> Option<Shortcut> {
    let pressed = event.state == ElementState::Pressed && !event.repeat;
    shortcut_for(
        &event.key_without_modifiers(),
        pressed,
        m,
        cfg!(target_os = "macos"),
    )
}

/// Wie [`shortcut`], ohne `KeyEvent`. Der Buchstabe gilt nach der Belegung
/// ohne Umschalttasten (`key_without_modifiers`), damit Strg ihn nicht
/// verdeckt und auf AZERTY Strg + Z nicht schließt (Codex Mehrere Charts R1).
pub(super) fn shortcut_for(
    key: &Key,
    pressed: bool,
    m: ModifiersState,
    mac: bool,
) -> Option<Shortcut> {
    let command = if mac {
        m.super_key() && !m.control_key()
    } else {
        m.control_key() && !m.super_key()
    };
    if !pressed || !command || m.alt_key() {
        return None;
    }
    if m.shift_key() {
        return match key {
            Key::Character(k) if k.eq_ignore_ascii_case("z") => Some(Shortcut::Redo),
            _ => None,
        };
    }
    match key {
        Key::Character(k) if k.eq_ignore_ascii_case("n") => Some(Shortcut::NewWindow),
        Key::Character(k) if k.eq_ignore_ascii_case("w") => Some(Shortcut::CloseWindow),
        Key::Character(k) if k.eq_ignore_ascii_case("l") => Some(Shortcut::ToggleList),
        Key::Character(k) if k == "," => Some(Shortcut::Settings),
        Key::Character(k) if k.eq_ignore_ascii_case("z") => Some(Shortcut::Undo),
        Key::Character(k) if !mac && k.eq_ignore_ascii_case("y") => Some(Shortcut::Redo),
        _ => None,
    }
}

/// Zeichen der Eingabe, die auf manchen Tastaturen hinter Option bzw. AltGr
/// liegen (unter Windows Strg + Alt): `#` für Gruppen und Kontrakte, `@` für
/// die Börse eines Tickers (`SPY@ARCA/QQQ`).
fn modified_sign(text: Option<&str>) -> bool {
    matches!(text, Some("#" | "@"))
}

/// Taste mit Umschalttasten, die nicht in die Eingabe geht: Befehl immer,
/// Strg und Alt außer für [`modified_sign`].
fn swallowed(m: ModifiersState, text: Option<&str>) -> bool {
    m.super_key() || ((m.control_key() || m.alt_key()) && !modified_sign(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_at_behind_option_or_altgr_reach_the_entry() {
        let alt = ModifiersState::ALT;
        let altgr = ModifiersState::ALT | ModifiersState::CONTROL;
        // Deutsche Mac-Tastatur: Option + L ist `@`, Option + 3 ist `#`
        // (je nach Belegung); unter Windows AltGr + Q als Strg + Alt.
        for m in [alt, altgr] {
            assert!(!swallowed(m, Some("@")));
            assert!(!swallowed(m, Some("#")));
            assert!(swallowed(m, Some("l")));
        }
        assert!(swallowed(ModifiersState::SUPER, Some("@")));
        assert!(!swallowed(ModifiersState::SHIFT, Some("A")));
        assert!(!swallowed(ModifiersState::empty(), Some("/")));
    }
}
