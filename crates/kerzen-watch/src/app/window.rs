//! Ein Fenster ([`ChartWindow`]): Leisten, Raster, Weiterreichen der
//! Eingaben an die Zellen, Wechsel und Ereignisse der Worker.

use super::*;

/// Geöffnetes Rechtsklick-Kontextmenü im Fenster.
pub(super) struct OpenContextMenu {
    pub(super) pane: usize,
    pub(super) anchor: (f64, f64),
    pub(super) entries: Vec<ContextEntry>,
}

/// Ein Fenster mit Kopfleiste, Werkzeugleiste links, Charts im Raster und
/// Watchlist rechts.
pub(super) struct ChartWindow {
    pub(super) dashboard: dashboard::Dashboard,
    /// Nummer des Fensters (eigene Grafik bei verlorenem Gerät).
    pub(super) id: u64,
    /// Charts in Lesereihenfolge; immer so viele, wie das Raster Zellen
    /// hat.
    pub(super) panes: Vec<Pane>,
    pub(super) grid: Grid,
    /// Zelle, auf die Watchlist, Tastatur, Kopfleiste und Titel wirken.
    pub(super) active: usize,
    /// Grafisches Layout-Popover unter der Kopfleiste offen.
    pub(super) layout_open: bool,
    /// Feld „alle“: Eine Kerzengröße gilt für alle Zellen.
    pub(super) same_size: bool,
    /// Symbol-Sync im Raster: Symbolwechsel gilt für alle Zellen (behält Kerzengrößen).
    pub(super) sync_symbol: bool,
    /// Zuletzt bestätigtes synchronisiertes `(symbol, exchange)` im Raster,
    /// unabhängig von noch laufenden Umschaltungen in anderen Zellen.
    pub(super) synced_symbol_kept: Option<(String, Option<String>)>,
    /// Zeit-synchrones Fadenkreuz über alle Rasterzellen (Standard an).
    pub(super) sync_crosshair: bool,
    /// Fenster ist vollständig verdeckt (pausiert den Countdown-Timer).
    pub(super) occluded: bool,
    /// Im letzten Bild war mindestens ein Kerzen-Countdown gezeichnet.
    pub(super) countdown_drawn: bool,
    /// Die Indikatorenbibliothek wirkt auf die aktive Zelle.
    pub(super) indicators_open: bool,
    pub(super) library: Library,
    pub(super) library_wheel: f64,
    /// Menü der Einstellungen offen ([`kw_core::settings`]).
    pub(super) settings_open: bool,
    /// Rechtsklick-Kontextmenü im Chart offen ([`kw_core::context_menu`]).
    pub(super) context_menu: Option<OpenContextMenu>,
    /// Menü der Darstellung unter der Kopfleiste offen; es wirkt auf die
    /// aktive Zelle ([`kw_core::chart_style_menu`]).
    pub(super) chart_style_open: bool,
    /// Zeile des Menüs der Darstellung unter der Maus.
    pub(super) hover_chart_style: Option<ChartStyleMenuHit>,
    /// Zelle, in der die Maustaste gedrückt wurde: Bewegung, Rad und
    /// Loslassen gehen bis zum Loslassen dorthin.
    pub(super) pressed: Option<usize>,
    /// Zelle, in der die Maus zuletzt stand.
    pub(super) hover: Option<usize>,
    /// Zelle, die die Maus beim Verlassen des Fensters zuletzt hatte; nur
    /// sie bekommt den Wiedereintritt (sonst stünde unter Windows in jeder
    /// Zelle ein altes Fadenkreuz).
    pub(super) left_from: Option<usize>,
    /// Zuletzt ans Fenster gegebene Mindestgröße.
    pub(super) min_applied: Option<(f64, f64)>,
    /// Bilder ohne Text in Folge.
    pub(super) text_failures: u32,
    pub(super) gfx: Option<Gfx>,
    pub(super) frames: u64,
    /// Getipptes Symbol, Kerzengröße oder Raster.
    pub(super) entry: Entry,
    pub(super) modifiers: ModifiersState,
    /// Lage beim Öffnen.
    pub(super) place: Option<Frame>,
    /// Lage und Größe für `zuletzt.txt`, nachgeführt beim Bewegen und bei
    /// jeder Größenänderung.
    pub(super) frame: Option<Frame>,
    /// Watchlist-Leiste eingeblendet.
    pub(super) list: bool,
    /// Freie Reihen bei IB über alle Fenster (`MAX_CHARTS` weniger
    /// `App::charts`), gesetzt von der App vor jedem Ereignis des Fensters;
    /// eine Formel braucht je Ticker eine.
    pub(super) room: usize,
    /// Letzte Mausposition im Fenster, physisch; `None` draußen.
    pub(super) mouse: Option<(f64, f64)>,
    /// Mausposition beim Verlassen des Fensters.
    pub(super) left_at: Option<(f64, f64)>,
    /// Zuletzt gesetzter Mauszeiger (vermeidet unnötige Aufrufe ans System).
    pub(super) cursor_icon: CursorIcon,
    /// Erste gezeigte Zeile der Leiste (Blättern in langen Listen).
    pub(super) list_first: usize,
    /// Beim nächsten Bild die Zeile des Charts in den sichtbaren Teil holen.
    pub(super) list_reveal: bool,
    /// Angefangene Zeile beim Blättern mit dem Touchpad, physisch.
    pub(super) list_scroll_px: f64,
    /// Start-Index der linken Werkzeugleiste in sehr niedrigen Fenstern.
    pub(super) rail_scroll: usize,
    /// Angefangener Scroll-Schritt der linken Werkzeugleiste (Touchpad).
    pub(super) rail_scroll_px: f64,
    /// Aktives Werkzeug der linken Leiste.
    pub(super) tool: DrawTool,
    /// Standardstil für neue Zeichnungen (merkt sich letzte Wahl).
    pub(super) draw_color: DrawingColor,
    pub(super) draw_style: LineStyle,
    pub(super) draw_width: StrokeWidth,
    /// OHLC-Magnet ein/aus.
    pub(super) magnet: bool,
    /// Nach dem Zeichnen im gewählten Werkzeug bleiben.
    pub(super) stay_in_tool: bool,
    /// Alle Zeichnungen vorübergehend ausblenden.
    pub(super) drawings_hidden: bool,
    /// Aktuell markierte Zeichnung (Symbolschlüssel und ID).
    pub(super) selected_drawing: Option<(String, u64)>,
    /// Zeichnung unter der Maus (Zelle und Treffer).
    pub(super) hovered_drawing: Option<(usize, DrawingHit)>,
    /// Laufendes Ziehen einer Zeichnung: Zelle, Ziehdaten, Stand davor (Undo).
    pub(super) drag_drawing: Option<(usize, DrawingDrag, BTreeMap<String, Vec<Drawing>>)>,
    /// Laufender Entwurf beim Setzen einer neuen Zeichnung.
    pub(super) draft: Option<DraftState>,
    /// Abgeschlossene flüchtige Messung (Zelle und Endpunkte).
    pub(super) measure: Option<(usize, MeasureOverlay)>,
    /// Hover-Zustände für Chrom-Elemente (für direktes visuelles Feedback).
    pub(super) hover_top: Option<TopBarHit>,
    pub(super) hover_rail: Option<RailHit>,
    pub(super) hover_layout: Option<LayoutPopoverHit>,
    pub(super) hover_indicator: Option<LibraryHit>,
    pub(super) hover_settings: Option<SettingsHit>,
    pub(super) hover_context: Option<usize>,
    pub(super) hover_search: Option<usize>,
    pub(super) hover_draw_bar: Option<DrawingBarHit>,
    pub(super) hover_list_row: Option<usize>,
    pub(super) hover_list_add: bool,
    /// Zelle, deren Schaltfläche „Auto“ unter der Preisachse überfahren wird.
    pub(super) hover_auto: Option<usize>,
    /// Zelle, deren Schaltfläche „Log“ unter der Preisachse überfahren wird.
    pub(super) hover_log: Option<usize>,
    /// Zelle, deren Schaltfläche „»“ zum Zurückspringen überfahren wird.
    pub(super) hover_jump: Option<usize>,
    /// Letzter Klick auf eine Preisachse (Zelle, Zeitpunkt, Fensterposition)
    /// zur Erkennung eines Doppelklicks (Zurücksetzen auf Automatik).
    pub(super) price_axis_click: Option<(usize, Instant, (f64, f64))>,
    /// Zählt jeden Symbol- oder Kerzengrößenwechsel einer Zelle (vermeidet
    /// Watch-Scans bei bloßer Mausbewegung oder Neuzeichnen).
    pub(super) switch_seq: u64,
}

impl ChartWindow {
    pub(super) fn new(id: u64, pane: Pane, place: Option<Frame>) -> ChartWindow {
        ChartWindow {
            id,
            panes: vec![pane],
            grid: Grid::ONE,
            active: 0,
            layout_open: false,
            indicators_open: false,
            library: Library::default(),
            library_wheel: 0.0,
            same_size: false,
            sync_symbol: false,
            synced_symbol_kept: None,
            sync_crosshair: true,
            occluded: false,
            countdown_drawn: false,
            dashboard: dashboard::Dashboard::default(),
            settings_open: false,
            context_menu: None,
            chart_style_open: false,
            hover_chart_style: None,
            pressed: None,
            hover: None,
            left_from: None,
            min_applied: None,
            text_failures: 0,
            gfx: None,
            frames: 0,
            entry: Entry::default(),
            modifiers: ModifiersState::empty(),
            place,
            frame: place,
            list: true,
            room: usize::MAX,
            mouse: None,
            left_at: None,
            cursor_icon: CursorIcon::Crosshair,
            list_first: 0,
            list_reveal: true,
            list_scroll_px: 0.0,
            rail_scroll: 0,
            rail_scroll_px: 0.0,
            tool: DrawTool::Crosshair,
            draw_color: DrawingColor::Blue,
            draw_style: LineStyle::Solid,
            draw_width: StrokeWidth::Thin,
            magnet: false,
            stay_in_tool: false,
            drawings_hidden: false,
            selected_drawing: None,
            hovered_drawing: None,
            drag_drawing: None,
            draft: None,
            measure: None,
            hover_top: None,
            hover_rail: None,
            hover_layout: None,
            hover_indicator: None,
            hover_settings: None,
            hover_context: None,
            hover_search: None,
            hover_draw_bar: None,
            hover_list_row: None,
            hover_list_add: false,
            hover_auto: None,
            hover_log: None,
            hover_jump: None,
            price_axis_click: None,
            switch_seq: 0,
        }
    }

    /// Ein neues Bild.
    pub(super) fn want_frame(&mut self) {
        if let Some(g) = self.gfx.as_mut() {
            g.want_frame();
        }
    }

    /// Der Chart der aktiven Zelle.
    pub(super) fn current(&self) -> &Pane {
        &self.panes[self.active]
    }

    /// Live-Charts, die wechseln können (kein Mitschnitt, keine Testdatei).
    pub(super) fn can_switch(&self) -> bool {
        self.panes.first().is_some_and(Pane::can_switch)
    }

    /// Kopfleiste und linke Werkzeugleiste zeigen: bei allen Live-Fenstern
    /// ohne `--record` und bei interaktiven Datei-/künstlichen Charts.
    pub(super) fn has_chrome(&self) -> bool {
        self.can_switch()
            || self
                .panes
                .first()
                .is_some_and(|p| p.live.is_none() && p.auto_pan.is_none())
    }

    pub(super) fn scale(&self) -> Option<f64> {
        Some(self.gfx.as_ref()?.window.scale_factor())
    }

    /// Mindestgröße der reinen Chart-Fläche (ohne Kopfleiste, Werkzeugleiste
    /// und Watchlist), in logischen Punkten.
    pub(super) fn chart_min_size(&self) -> (f64, f64) {
        if self.grid == Grid::ONE {
            return self.panes[0].axes.min_window;
        }
        let (mut w, mut h) = (0.0_f64, 0.0_f64);
        for p in &self.panes {
            w = w.max(p.axes.min_cell.0);
            h = h.max(p.axes.min_cell.1);
        }
        let (cols, rows) = (f64::from(self.grid.cols), f64::from(self.grid.rows));
        let w = cols * w + (cols - 1.0) * SEP_LOGICAL;
        let h = rows * h + (rows - 1.0) * SEP_LOGICAL;
        (w.max(MIN_WINDOW_LOGICAL.0), h.max(MIN_WINDOW_LOGICAL.1))
    }

    /// Kleinste Fenstergröße in logischen Punkten, inkl. Kopfleiste und linker
    /// Werkzeugleiste.
    pub(super) fn min_size(&self) -> (f64, f64) {
        let (w, h) = self.chart_min_size();
        if !self.has_chrome() {
            return (w, h);
        }
        let top_h = topbar_height_logical(self.panes[0].axes.metrics);
        let rail_w = toolrail_width_logical();
        (w + rail_w, h + top_h)
    }

    /// Gibt eine neue Mindestgröße ans Fenster; ist es kleiner, wächst es
    /// mit.
    pub(super) fn apply_min_size(&mut self) {
        let (min_w, min_h) = self.min_size();
        if self.min_applied == Some((min_w, min_h)) {
            return;
        }
        let Some(g) = self.gfx.as_ref() else {
            return;
        };
        self.min_applied = Some((min_w, min_h));
        g.window
            .set_min_inner_size(Some(LogicalSize::new(min_w, min_h)));
        let size = g
            .window
            .inner_size()
            .to_logical::<f64>(g.window.scale_factor());
        let small = size.width + 0.5 < min_w || size.height + 0.5 < min_h;
        if small && size.width > 0.0 && size.height > 0.0 {
            let _ = g.window.request_inner_size(LogicalSize::new(
                size.width.max(min_w),
                size.height.max(min_h),
            ));
        }
    }

    /// Nach einem größeren Raster: Platz für alle Zellen und, wenn sie
    /// eingeblendet ist, die Watchlist daneben. Der Bildschirm kann das
    /// Fenster kleiner halten; dann fehlt die Leiste.
    pub(super) fn make_room(&self) {
        let Some(g) = self.gfx.as_ref() else {
            return;
        };
        let (min_w, min_h) = self.min_size();
        let list = if self.list && self.can_switch() {
            sidebar_width_logical(self.panes[0].axes.metrics)
        } else {
            0.0
        };
        let size = g
            .window
            .inner_size()
            .to_logical::<f64>(g.window.scale_factor());
        let want = (size.width.max(min_w + list), size.height.max(min_h));
        if size.width > 0.0 && size.height > 0.0 && want != (size.width, size.height) {
            let _ = g
                .window
                .request_inner_size(LogicalSize::new(want.0, want.1));
        }
    }

    /// Titel des Fensters: der Chart der aktiven Zelle.
    pub(super) fn show_title(&self) {
        if let Some(g) = self.gfx.as_ref() {
            g.window.set_title(&self.current().chart.title);
        }
    }

    /// Kopfleiste oben im Fenster.
    pub(super) fn topbar(&self) -> Option<TopBarLayout> {
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        self.topbar_at(size.width, size.height, window.scale_factor())
    }

    /// Kopfleiste bei einer Fenstergröße von `width × height` physischen
    /// Pixeln.
    pub(super) fn topbar_at(&self, width: u32, height: u32, scale: f64) -> Option<TopBarLayout> {
        if !self.has_chrome() {
            return None;
        }
        let sym = self.current().display_name();
        let state = self.topbar_state(&sym, false);
        TopBarLayout::new(width, height, scale, self.panes[0].axes.metrics, &state)
    }

    pub(super) fn topbar_state<'a>(
        &'a self,
        symbol: &'a str,
        extended_hours: bool,
    ) -> TopBarState<'a> {
        TopBarState {
            symbol,
            search_text: self.entry.is_open().then(|| self.entry.text()),
            search_invalid: self.entry.is_invalid(),
            bar_size: Some(self.current().bar_size_effective()),
            extended_hours,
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
        }
    }

    /// Werkzeugleiste links unterhalb der Kopfleiste; `None`, wenn zu wenig
    /// Breite bliebe oder kein Chrom aktiv ist.
    pub(super) fn toolrail(&self, top_h: i64) -> Option<ToolRailLayout> {
        if !self.has_chrome() {
            return None;
        }
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let free = i64::from(size.width) - ((self.chart_min_size().0 - 0.5) * scale).ceil() as i64;
        let side = (sidebar_width_logical(self.panes[0].axes.metrics) * scale).ceil() as i64;
        let reserve = self.list
            && self.can_switch()
            && free - side >= (toolrail_width_logical() * scale).round() as i64;
        ToolRailLayout::fitting(
            size.width,
            size.height,
            top_h,
            scale,
            self.rail_scroll,
            if reserve { free - side } else { free },
        )
    }

    /// Lage der Watchlist-Leiste; `None`, wenn sie fehlt: ausgeblendet,
    /// kein Wechsel möglich (Testdatei, Mitschnitt) oder das Fenster zu
    /// schmal, damit den Charts ihre Mindestbreite bleibt.
    pub(super) fn sidebar(&self) -> Option<SidebarLayout> {
        if !self.list || !self.can_switch() {
            return None;
        }
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let top_h = self.topbar().map_or(0, |t| t.height);
        let rail_w = self.toolrail(top_h).map_or(0, |r| r.width);
        let l = SidebarLayout::with_top(
            size.width,
            size.height,
            top_h + dashboard::dock_height(scale),
            scale,
            self.panes[0].axes.metrics,
        )?;
        let remain = i64::from(l.chart_width()) - rail_w;
        (remain as f64 / scale + 0.5 >= self.chart_min_size().0).then_some(l)
    }

    /// Fläche aller Charts zwischen Werkzeugleiste links, Kopfleiste oben und
    /// Watchlist rechts, physisch.
    pub(super) fn area(&self) -> Option<PlotRect> {
        let size = self.gfx.as_ref()?.window.inner_size();
        let top_h = self.topbar().map_or(0, |t| t.height);
        let rail_w = self.toolrail(top_h).map_or(0, |r| r.width);
        let right = self.sidebar().map_or(i64::from(size.width), |l| {
            i64::from(l.chart_width()).min(i64::from(size.width))
        });
        let width = u32::try_from((right - rail_w).max(0)).unwrap_or(0);
        let height = u32::try_from((i64::from(size.height) - top_h).max(0)).unwrap_or(0);
        Some(PlotRect {
            x0: i32::try_from(rail_w).unwrap_or(0),
            y0: i32::try_from(top_h).unwrap_or(0),
            width,
            height,
        })
    }

    /// Zellen der Charts, physisch, in Lesereihenfolge; leer, wenn das
    /// Fenster zu klein ist (etwa minimiert).
    pub(super) fn cells(&self) -> Vec<PlotRect> {
        match (self.area(), self.scale()) {
            (Some(area), Some(scale)) => {
                raster::cells(area, self.grid, raster::separator_px(scale))
            }
            _ => Vec::new(),
        }
    }

    /// Grafisches Layout-Popover unter dem Layout-Schalter der Kopfleiste.
    pub(super) fn layout_popover(
        &self,
        topbar: Option<&TopBarLayout>,
    ) -> Option<LayoutPopoverLayout> {
        if !self.layout_open || !self.can_switch() {
            return None;
        }
        let anchor = topbar?.layout_box?;
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        LayoutPopoverLayout::new(
            anchor,
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            self.grid.count() > 1,
        )
    }

    /// Indikatorenbibliothek für die aktive Zelle.
    pub(super) fn indicator_menu(
        &self,
        topbar: Option<&TopBarLayout>,
    ) -> Option<IndicatorMenuLayout> {
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        self.indicator_menu_at(topbar, size.width, size.height, window.scale_factor())
    }

    /// Wie [`Self::indicator_menu`] bei einer gegebenen Fenstergröße.
    fn indicator_menu_at(
        &self,
        topbar: Option<&TopBarLayout>,
        width: u32,
        height: u32,
        scale: f64,
    ) -> Option<IndicatorMenuLayout> {
        if !self.indicators_open {
            return None;
        }
        topbar?.indicators_box?;
        IndicatorMenuLayout::new(
            width,
            height,
            scale,
            self.panes[0].axes.metrics,
            &self.current().indicators.list(),
            &self.library,
        )
    }

    /// Menü „Indikatoren“ schließen; `true`, wenn es offen war.
    pub(super) fn close_indicator_menu(&mut self) -> bool {
        let was = self.indicators_open;
        self.indicators_open = false;
        self.hover_indicator = None;
        if was {
            self.library = Library::default();
            self.library_wheel = 0.0;
            self.want_frame();
        }
        was
    }

    /// Menü der Darstellung unter ihrem Feld der Kopfleiste, mit der
    /// Darstellung der aktiven Zelle.
    pub(super) fn chart_style_menu(
        &self,
        topbar: Option<&TopBarLayout>,
    ) -> Option<ChartStyleMenuLayout> {
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        self.chart_style_menu_at(topbar, size.width, size.height, window.scale_factor())
    }

    /// Wie [`Self::chart_style_menu`] bei einer gegebenen Fenstergröße.
    fn chart_style_menu_at(
        &self,
        topbar: Option<&TopBarLayout>,
        width: u32,
        height: u32,
        scale: f64,
    ) -> Option<ChartStyleMenuLayout> {
        if !self.chart_style_open {
            return None;
        }
        ChartStyleMenuLayout::new(
            topbar?.chart_style_box?,
            width,
            height,
            scale,
            self.panes[0].axes.metrics,
            self.current().style,
        )
    }

    /// Schließt die Menüs der Darstellung und „Indikatoren“, wenn sie bei
    /// dieser Fenstergröße keinen Platz haben oder ihr Feld fehlt (etwa
    /// nach dem Verkleinern); sonst blieben sie unsichtbar offen, sperrten
    /// Tasten und gingen beim Verbreitern ohne Klick wieder auf. `true`,
    /// wenn eines zuging.
    pub(super) fn close_hidden_menus(&mut self, width: u32, height: u32, scale: f64) -> bool {
        if !self.chart_style_open && !self.indicators_open {
            return false;
        }
        let topbar = self.topbar_at(width, height, scale);
        let top = topbar.as_ref();
        let style_gone = self.chart_style_open
            && self
                .chart_style_menu_at(top, width, height, scale)
                .is_none();
        let indicators_gone =
            self.indicators_open && self.indicator_menu_at(top, width, height, scale).is_none();
        let mut closed = false;
        if style_gone {
            closed |= self.close_chart_style_menu();
        }
        if indicators_gone {
            closed |= self.close_indicator_menu();
        }
        closed
    }

    /// Menü der Darstellung schließen; `true`, wenn es offen war.
    pub(super) fn close_chart_style_menu(&mut self) -> bool {
        let was = self.chart_style_open;
        self.chart_style_open = false;
        self.hover_chart_style = None;
        if was {
            self.want_frame();
        }
        was
    }

    /// Such-Dropdown direkt unter dem Symbolfeld der Kopfleiste.
    pub(super) fn search_dropdown(
        &self,
        topbar: Option<&TopBarLayout>,
    ) -> Option<(SearchDropdownLayout, String, bool)> {
        if !self.entry.is_open() || !self.can_switch() {
            return None;
        }
        let tb = topbar?;
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let choices = self.entry.choice_texts();
        let (header, is_err) = if self.entry.is_invalid() {
            ("Eingabe nicht erkannt, Esc bricht ab".to_owned(), true)
        } else if self.entry.text().is_empty() {
            (kw_core::topbar::SEARCH_HELP.to_owned(), false)
        } else if let Some(note) = self.entry.note() {
            (note.to_owned(), false)
        } else if choices.is_empty() {
            ("Enter öffnet, Esc bricht ab".to_owned(), false)
        } else {
            (kw_core::topbar::SEARCH_KEYS.to_owned(), false)
        };
        let dd = SearchDropdownLayout::new(
            tb.symbol_box,
            tb.height,
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            &header,
            &choices,
        )?;
        Some((dd, header, is_err))
    }

    /// Schwebende Kontextleiste für die markierte Zeichnung in der aktiven Zelle.
    pub(super) fn drawing_bar(
        &self,
        cells: &[PlotRect],
        drawings: &DrawingStore,
    ) -> Option<(DrawingBarLayout, String, Drawing)> {
        if self.drawings_hidden || self.drag_drawing.is_some() || self.draft.is_some() {
            return None;
        }
        let (key, id) = self.selected_drawing.as_ref()?;
        let active_key = self.current().drawing_key()?;
        if &active_key != key {
            return None;
        }
        let drawing = drawings.find(key, *id)?.clone();
        let cell = *cells.get(self.active)?;
        let scale = self.scale()?;
        let layout = DrawingBarLayout::new(cell, scale, self.panes[0].axes.metrics)?;
        Some((layout, key.clone(), drawing))
    }

    /// Aktueller Zustand der Werkzeugleiste links.
    pub(super) fn rail_state(&self, drawings: &DrawingStore) -> RailState {
        let key = self.current().drawing_key();
        let has_drawings = key.as_deref().is_some_and(|k| !drawings.get(k).is_empty());
        let has_selection = self.selected_drawing.as_ref().is_some_and(|(k, id)| {
            key.as_deref() == Some(k.as_str()) && drawings.find(k, *id).is_some()
        });
        RailState {
            active: self.tool,
            magnet: self.magnet,
            stay_in_tool: self.stay_in_tool,
            hidden: self.drawings_hidden,
            has_selection,
            has_drawings,
        }
    }

    /// Menü der Einstellungen mitten im Fenster; `None`, wenn es nicht
    /// passt oder es keine Grafik gibt.
    pub(super) fn settings_layout(&self, settings: &Settings) -> Option<SettingsLayout> {
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let layout = SettingsLayout::new(
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            settings,
        );
        #[cfg(target_os = "macos")]
        if self.can_switch() {
            return layout.map(|mut l| {
                l.enable_mobile();
                l
            });
        }
        layout
    }

    /// Menü der Einstellungen auf oder zu. Beim Öffnen bleibt es geschlossen,
    /// wenn das Fenster selbst für die kompakte Darstellung zu klein ist, damit
    /// kein unsichtbares Modal Tastatureingaben schluckt.
    pub(super) fn toggle_settings(&mut self, settings: &Settings) {
        if self.settings_open {
            self.settings_open = false;
        } else if self.gfx.is_none() || self.settings_layout(settings).is_some() {
            self.settings_open = true;
            self.layout_open = false;
            self.close_indicator_menu();
            self.close_chart_style_menu();
            self.close_context_menu();
            self.entry.cancel();
        }
        self.want_frame();
    }

    /// Layout des offenen Rechtsklick-Kontextmenüs.
    pub(super) fn context_menu_layout(&self) -> Option<ContextMenuLayout> {
        let menu = self.context_menu.as_ref()?;
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        ContextMenuLayout::new(
            menu.anchor,
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            &menu.entries,
        )
    }

    /// Schließt das Rechtsklick-Kontextmenü; `true`, wenn es offen war.
    pub(super) fn close_context_menu(&mut self) -> bool {
        let was = self.context_menu.take().is_some();
        self.hover_context = None;
        if was {
            self.want_frame();
        }
        was
    }

    /// Berechnet das Layout eines aktiven Alarm-Toasts oben rechts im Chart-Bereich.
    pub(super) fn alert_toast_layout(
        &self,
        topbar: Option<&TopBarLayout>,
        sidebar: Option<SidebarLayout>,
        toast: Option<&ActiveToast>,
    ) -> Option<AlertToastLayout> {
        let toast = toast?;
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let top_y = topbar.map_or(0, |t| t.height);
        let chart_right = sidebar.map_or(i64::from(size.width), |l| i64::from(l.chart_width()));
        let right_edge =
            crate::pane::toast_right_edge(&self.panes, &self.cells(), window.scale_factor())
                .map_or(chart_right, |e| e.min(chart_right));
        AlertToastLayout::new(
            top_y,
            right_edge,
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            &toast.text,
            toast.extra_count,
        )
    }

    /// Bestimmt den Kurs unter `(mx, my)` innerhalb der Haupt-Kerzenfläche oder
    /// Preisachse von Zelle `pane`, samt Toleranz für nahe Preis-Alarme (~8 logische px).
    pub(super) fn price_at_cursor(
        &mut self,
        pane: usize,
        pos: (f64, f64),
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<(f64, f64)> {
        let cell = *cells.get(pane)?;
        let (lx, ly) = pane::local_point(pos, cell);
        let p = self.panes.get_mut(pane)?;
        let layout = p.layout(cell, scale);
        let in_plot = lx >= f64::from(layout.plot.x0)
            && lx < f64::from(layout.plot.x0) + f64::from(layout.plot.width)
            && ly >= f64::from(layout.plot.y0)
            && ly < f64::from(layout.plot.y0) + f64::from(layout.plot.height);
        if !in_plot && !layout.on_price_axis(lx, ly) {
            return None;
        }
        let view = p.view(cell, scale)?;
        let raw = view.y_to_price(ly);
        if !raw.is_finite() {
            return None;
        }
        let price = snap(raw, p.chart.min_tick);
        if !price.is_finite() {
            return None;
        }
        let p_lo = view.y_to_price(ly + 8.0 * scale);
        let p_hi = view.y_to_price(ly - 8.0 * scale);
        let tol = if p_lo.is_finite() && p_hi.is_finite() {
            ((p_hi - p_lo).abs() * 0.5).max(p.chart.min_tick)
        } else {
            p.chart.min_tick.max(0.01)
        };
        Some((price, tol))
    }

    /// Standard-Bedingung für einen neuen Preis-Alarm anhand des letzten Kurses.
    fn default_alert_condition(pane: &Pane, target_price: f64) -> AlertCondition {
        match pane.chart.bars.last().map(|b| b.close) {
            Some(last) if target_price > last => AlertCondition::CrossingUp,
            Some(last) if target_price < last => AlertCondition::CrossingDown,
            _ => AlertCondition::Crossing,
        }
    }

    /// Öffnet das Rechtsklick-Kontextmenü für Zelle `pane` an `anchor`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_context_menu(
        &mut self,
        pane: usize,
        anchor: (f64, f64),
        cells: &[PlotRect],
        scale: f64,
        drawings: &DrawingStore,
        alerts: &AlertStore,
        settings: Settings,
    ) {
        if !self.has_chrome() || pane >= self.panes.len() {
            return;
        }
        let clicked = self.price_at_cursor(pane, anchor, cells, scale);
        let hit_drawing = (!self.drawings_hidden)
            .then(|| self.drawing_hit_at(drawings, cells))
            .flatten()
            .filter(|(pi, _)| *pi == pane)
            .map(|(_, h)| h.id);
        let draw_key = self.panes[pane].drawing_key();
        let alert_key = self.panes[pane].alert_key();
        let now_secs = Timestamp::now().as_second();
        // Alarme laufen nach der Uhr, auch wenn der Chart gerade verzögert
        // oder getrennt ist; nur eine geöffnete Datei endet mit ihrer Kerze.
        let eval_time = match (&self.panes[pane].live, self.panes[pane].chart.bars.last()) {
            (None, Some(last)) => last.time,
            _ => now_secs,
        };
        let geom = self.panes[pane].alert_geom();
        let geoms = [geom];

        let mut entries = Vec::new();
        if let (Some(did), Some(dk)) = (hit_drawing, draw_key.as_deref())
            && let Some(d) = drawings.find(dk, did)
        {
            if supports_drawing_alert(&d.shape)
                && let Some(ak) = alert_key.as_deref()
            {
                let existing = alerts.find_drawing_alert(ak, did);
                // Eine Trendlinie, die vor jetzt endet, erreicht kein Kurs
                // mehr: Ihr Alarm bliebe stumm.
                let ended = line_ended(
                    &AlertTarget::Drawing {
                        drawing_id: did,
                        log_scale: false,
                        bar_size: Some(self.panes[pane].bar_size_effective()),
                    },
                    drawings.get(dk),
                    eval_time,
                    &geoms,
                );
                if ended && extended_right(&d.shape).is_some() {
                    entries.push(ContextEntry::command(
                        if existing.is_some() {
                            "Linie für den Alarm verlängern"
                        } else {
                            "Linie verlängern und Alarm anlegen"
                        },
                        ContextAction::ExtendLineAlert(did),
                    ));
                }
                if let Some(aid) = existing {
                    entries.push(ContextEntry::command(
                        "Linien-Alarm entfernen",
                        ContextAction::RemoveAlert(aid),
                    ));
                } else if !ended {
                    entries.push(ContextEntry::command(
                        "Linien-Alarm anlegen",
                        ContextAction::AddDrawingAlert(did),
                    ));
                }
            }
            entries.push(ContextEntry::command(
                "Zeichnung löschen",
                ContextAction::RemoveDrawing(did),
            ));
        }
        if let Some((price, tol)) = clicked {
            if let Some(ak) = alert_key.as_deref() {
                if let Some(aid) = alerts.find_price_alert_near(ak, price, tol) {
                    let ap = alerts
                        .target_price(aid, drawings, eval_time, &geoms)
                        .unwrap_or(price);
                    entries.push(ContextEntry::command(
                        format!(
                            "Alarm bei {} entfernen",
                            self.panes[pane].price_text_exact(ap)
                        ),
                        ContextAction::RemoveAlert(aid),
                    ));
                }
                entries.push(ContextEntry::command(
                    format!(
                        "Alarm bei {} anlegen (Alt+A)",
                        self.panes[pane].price_text_exact(price)
                    ),
                    ContextAction::AddPriceAlert(price),
                ));
            }
            if draw_key.is_some() {
                entries.push(ContextEntry::command(
                    format!(
                        "Horizontale Linie bei {}",
                        self.panes[pane].price_text_exact(price)
                    ),
                    ContextAction::AddHorizontalLine(price),
                ));
            }
        }
        if !entries.is_empty() {
            entries.push(ContextEntry::Separator);
        }
        if self.panes[pane].nav.manual_price() {
            entries.push(ContextEntry::command(
                "Preisskala automatisch",
                ContextAction::ResetPriceScale,
            ));
        }
        entries.push(ContextEntry::toggle(
            kw_core::context_menu::LOG_SCALE_LABEL,
            self.panes[pane].log_scale(),
            ContextAction::ToggleLogScale,
        ));
        if self.can_switch() {
            entries.push(ContextEntry::toggle(
                kw_core::context_menu::EXTENDED_HOURS_LABEL,
                settings.extended_hours,
                ContextAction::ToggleExtendedHours,
            ));
        }
        entries.push(ContextEntry::toggle(
            kw_core::context_menu::GRID_LABEL,
            settings.grid,
            ContextAction::ToggleGrid,
        ));
        entries.push(ContextEntry::toggle(
            kw_core::context_menu::SESSION_BREAKS_LABEL,
            settings.session_breaks,
            ContextAction::ToggleSessionBreaks,
        ));
        entries.push(ContextEntry::toggle(
            kw_core::context_menu::KEY_LEVELS_LABEL,
            settings.key_levels,
            ContextAction::ToggleKeyLevels,
        ));
        entries.push(ContextEntry::toggle(
            kw_core::settings::POSITIONS_LABEL,
            settings.positions,
            ContextAction::TogglePositions,
        ));
        if let Some(ak) = alert_key.as_deref() {
            let count = alerts.symbol_ids(ak).len();
            if count > 0 {
                entries.push(ContextEntry::Separator);
                entries.push(ContextEntry::command(
                    format!("Alle Alarme löschen ({count})"),
                    ContextAction::AskClearSymbolAlerts,
                ));
            }
        }

        self.layout_open = false;
        self.hover_layout = None;
        self.close_indicator_menu();
        self.close_chart_style_menu();
        self.entry.cancel();
        self.hover_context = None;
        self.context_menu = Some(OpenContextMenu {
            pane,
            anchor,
            entries,
        });
        if self.gfx.is_some() && self.context_menu_layout().is_none() {
            self.context_menu = None;
            return;
        }
        self.want_frame();
    }

    /// Führt eine gewählte Aktion aus dem Rechtsklick-Kontextmenü aus.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn execute_context_action(
        &mut self,
        pane: usize,
        action: ContextAction,
        cells: &[PlotRect],
        scale: f64,
        drawings: &mut DrawingStore,
        alerts: &mut AlertStore,
        settings: Settings,
    ) -> Option<ListAction> {
        if action == ContextAction::AskClearSymbolAlerts {
            let ids = alerts.symbol_ids(&self.panes.get(pane)?.alert_key()?);
            let entry = self.context_menu.as_mut()?.entries.iter_mut().find(|e| {
                matches!(
                    e,
                    ContextEntry::Item {
                        action: ContextAction::AskClearSymbolAlerts,
                        ..
                    }
                )
            })?;
            *entry = ContextEntry::command(
                format!("Wirklich löschen? ({})", ids.len()),
                ContextAction::ClearSymbolAlerts(ids),
            );
            self.want_frame();
            return None;
        }
        self.close_context_menu();
        if pane >= self.panes.len() {
            return None;
        }
        let draw_key = self.panes[pane].drawing_key();
        let alert_key = self.panes[pane].alert_key();
        match action {
            ContextAction::AddPriceAlert(price) => {
                let key = alert_key?;
                let cond = Self::default_alert_condition(&self.panes[pane], price);
                if self.panes[pane]
                    .live
                    .as_ref()
                    .is_some_and(Live::is_live_or_weekend)
                    && let Some(source) = self.panes[pane].alert_price_source()
                    && let Some(last) = self.panes[pane].chart.bars.last()
                {
                    alerts.seed_source_if_unset(
                        source,
                        &key,
                        Timestamp::now().as_second(),
                        last.close,
                    );
                }
                alerts
                    .add_price_alert(&key, price, cond, false, String::new())
                    .map(|_| ListAction::AlertsChanged)
            }
            ContextAction::RemoveAlert(id) => {
                alerts.remove(id).then_some(ListAction::AlertsChanged)
            }
            ContextAction::AddDrawingAlert(did) => {
                let key = alert_key?;
                let draw_key = draw_key.as_deref().unwrap_or(&key);
                let shape = drawings.find(draw_key, did).map(|d| &d.shape);
                let is_sloped = shape.is_some_and(|s| {
                    matches!(s, DrawingShape::Trendline { .. } | DrawingShape::Ray { .. })
                });
                let log_scale = is_sloped && self.panes[pane].log_scale();
                let bar_size = is_sloped.then(|| self.panes[pane].bar_size_effective());
                if self.panes[pane]
                    .live
                    .as_ref()
                    .is_some_and(Live::is_live_or_weekend)
                    && let Some(source) = self.panes[pane].alert_price_source()
                    && let Some(last) = self.panes[pane].chart.bars.last()
                {
                    alerts.seed_source_if_unset(
                        source,
                        &key,
                        Timestamp::now().as_second(),
                        last.close,
                    );
                }
                alerts
                    .add_drawing_alert(
                        &key,
                        did,
                        log_scale,
                        bar_size,
                        AlertCondition::Crossing,
                        false,
                        String::new(),
                    )
                    .map(|id| {
                        alerts.rebase(id, Timestamp::now().as_second());
                        ListAction::AlertsChanged
                    })
            }
            ContextAction::ExtendLineAlert(did) => {
                let key = draw_key?;
                let shape = extended_right(&drawings.find(&key, did)?.shape)?;
                let existing = alerts.find_drawing_alert(&alert_key?, did);
                if let Some(id) = existing {
                    alerts.rebase(id, Timestamp::now().as_second());
                } else {
                    // Legt den Alarm an wie an jeder Linie; ist kein Platz
                    // mehr, bleibt auch die Linie, wie sie ist.
                    self.execute_context_action(
                        pane,
                        ContextAction::AddDrawingAlert(did),
                        cells,
                        scale,
                        drawings,
                        alerts,
                        settings,
                    )?;
                }
                let before = drawings.snapshot();
                if drawings.update_shape_live(&key, did, shape) {
                    drawings.push_undo(before);
                }
                self.want_frame();
                Some(ListAction::LineAlert)
            }
            ContextAction::RemoveDrawing(did) => {
                let key = draw_key?;
                if drawings.remove(&key, did) {
                    if self.selected_drawing.as_ref() == Some(&(key, did)) {
                        self.selected_drawing = None;
                    }
                    self.hovered_drawing = None;
                    self.want_frame();
                    Some(ListAction::Drawings)
                } else {
                    None
                }
            }
            ContextAction::AddHorizontalLine(price) => {
                let key = draw_key?;
                let shape = DrawingShape::HorizontalLine { price };
                drawings.add(
                    &key,
                    shape,
                    self.draw_color,
                    self.draw_style,
                    self.draw_width,
                )?;
                self.drawings_hidden = false;
                self.want_frame();
                Some(ListAction::Drawings)
            }
            ContextAction::ResetPriceScale => {
                if let Some(&cell) = cells.get(pane)
                    && self.panes[pane].reset_price_scale(cell, scale)
                {
                    self.hover_auto = None;
                    self.want_frame();
                }
                None
            }
            ContextAction::ToggleLogScale => {
                let cell = *cells.get(pane)?;
                let next = !self.panes[pane].log_scale();
                if self.panes[pane].set_log_scale(cell, scale, next) {
                    self.want_frame();
                    Some(ListAction::LogScale)
                } else {
                    None
                }
            }
            ContextAction::ToggleExtendedHours => self
                .can_switch()
                .then_some(ListAction::ExtendedHours(!settings.extended_hours)),
            ContextAction::ToggleGrid => Some(ListAction::Grid(!settings.grid)),
            ContextAction::ToggleSessionBreaks => {
                Some(ListAction::SessionBreaks(!settings.session_breaks))
            }
            ContextAction::ToggleKeyLevels => Some(ListAction::KeyLevels(!settings.key_levels)),
            ContextAction::TogglePositions => Some(ListAction::Positions(!settings.positions)),
            // Oben behandelt.
            ContextAction::AskClearSymbolAlerts => None,
            ContextAction::ClearSymbolAlerts(ids) => {
                let key = alert_key?;
                (alerts.clear_symbol(&key, &ids) > 0).then_some(ListAction::AlertsChanged)
            }
        }
    }

    /// Setzt per `Alt+A` einen Preis-Alarm genau am Mauszeiger (im Chart oder
    /// auf der Preisachse).
    pub(super) fn add_price_alert_at_cursor(
        &mut self,
        cells: &[PlotRect],
        alerts: &mut AlertStore,
    ) -> Option<ListAction> {
        let pos = self.mouse?;
        let scale = self.scale()?;
        let (pane, _) = self.under_mouse(cells)?;
        let (price, _) = self.price_at_cursor(pane, pos, cells, scale)?;
        let key = self.panes[pane].alert_key()?;
        let cond = Self::default_alert_condition(&self.panes[pane], price);
        if self.panes[pane]
            .live
            .as_ref()
            .is_some_and(Live::is_live_or_weekend)
            && let Some(source) = self.panes[pane].alert_price_source()
            && let Some(last) = self.panes[pane].chart.bars.last()
        {
            alerts.seed_source_if_unset(source, &key, Timestamp::now().as_second(), last.close);
        }
        alerts
            .add_price_alert(&key, price, cond, false, String::new())
            .map(|_| {
                self.want_frame();
                ListAction::AlertsChanged
            })
    }

    /// Zelle unter der Maus mit ihrer Lage (nur innerhalb der Chart-Fläche).
    pub(super) fn under_mouse(&self, cells: &[PlotRect]) -> Option<(usize, PlotRect)> {
        let (x, y) = self.mouse?;
        let i = raster::cell_at(cells, x, y)?;
        Some((i, cells[i]))
    }

    /// `true`, solange eine Zelle an ihrer Preisachse gezogen wird.
    pub(super) fn is_price_dragging(&self) -> bool {
        self.pressed
            .is_some_and(|i| self.panes.get(i).is_some_and(|p| p.nav.is_price_dragging()))
    }

    /// Zelle und Lage, wenn die Maus über der Preisachse einer Zelle steht.
    pub(super) fn price_axis_at(
        &self,
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<(usize, PlotRect)> {
        let (i, cell) = self.under_mouse(cells)?;
        let (lx, ly) = pane::local_point(self.mouse?, cell);
        let layout = self.panes[i].layout(cell, scale);
        layout.on_price_axis(lx, ly).then_some((i, cell))
    }

    /// Zelle, Lage und Fenster-Rechteck der Schaltfläche „Auto“, wenn die Maus
    /// darüber steht und die Zelle im manuellen Preisskala-Modus ist.
    pub(super) fn auto_button_at(
        &self,
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<(usize, PlotRect, kw_core::topbar::UiBox)> {
        let (i, cell) = self.under_mouse(cells)?;
        if !self.panes[i].nav.manual_price() {
            return None;
        }
        let (lx, ly) = pane::local_point(self.mouse?, cell);
        let layout = self.panes[i].layout(cell, scale);
        let show_log = self.panes[i].shows_log(self.has_chrome());
        let (bx, by, bw, bh) = layout.scale_buttons(true, show_log).auto?;
        let hit =
            lx >= bx as f64 && lx < (bx + bw) as f64 && ly >= by as f64 && ly < (by + bh) as f64;
        hit.then_some((
            i,
            cell,
            (bx + i64::from(cell.x0), by + i64::from(cell.y0), bw, bh),
        ))
    }

    /// Zelle, Lage und Fenster-Rechteck der Schaltfläche „Log“, wenn die Maus
    /// darüber steht.
    pub(super) fn log_button_at(
        &self,
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<(usize, PlotRect, kw_core::topbar::UiBox)> {
        let (i, cell) = self.under_mouse(cells)?;
        if !self.panes[i].shows_log(self.has_chrome()) {
            return None;
        }
        let (lx, ly) = pane::local_point(self.mouse?, cell);
        let layout = self.panes[i].layout(cell, scale);
        let (bx, by, bw, bh) = layout
            .scale_buttons(self.panes[i].nav.manual_price(), true)
            .log?;
        let hit =
            lx >= bx as f64 && lx < (bx + bw) as f64 && ly >= by as f64 && ly < (by + bh) as f64;
        hit.then_some((
            i,
            cell,
            (bx + i64::from(cell.x0), by + i64::from(cell.y0), bw, bh),
        ))
    }

    /// Quell-Zelle und Zeitstempel des synchronisierten Fadenkreuzes im Raster.
    pub(super) fn synced_cross_time(
        &self,
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<(usize, kw_core::SyncPoint)> {
        if !self.sync_crosshair
            || self.panes.len() <= 1
            || self.drag_drawing.is_some()
            || self.draft.is_some()
            || self.is_price_dragging()
        {
            return None;
        }
        let src = self.hover?;
        let cell = *cells.get(src)?;
        let time = self.panes.get(src)?.sync_time_at(cell, scale)?;
        Some((src, time))
    }

    /// `true`, wenn das Fenster sichtbar ist (nicht verdeckt, nicht minimiert,
    /// nicht Größe 0).
    pub(super) fn is_visible_window(&self) -> bool {
        if self.occluded {
            return false;
        }
        let Some(g) = self.gfx.as_ref() else {
            return false;
        };
        g.window.is_minimized() != Some(true) && g.config.width > 0 && g.config.height > 0
    }

    /// `true`, wenn das Fenster sichtbar ist und mindestens eine Zelle einen
    /// sichtbaren, zeichenbaren Kerzen-Countdown hat.
    pub(super) fn has_active_countdown(&self, now_secs: i64) -> bool {
        self.is_visible_window() && self.panes.iter().any(|p| p.has_visible_countdown(now_secs))
    }

    /// Klickfläche (× in der Legende) unter der Maus mit ihrer Zelle.
    pub(super) fn target_at(&self, cells: &[PlotRect]) -> Option<(usize, TargetTag)> {
        let (i, cell) = self.under_mouse(cells)?;
        let tag = self.panes[i].target_at(pane::local_point(self.mouse?, cell))?;
        Some((i, tag))
    }

    /// Neue Auswahl der Indikatoren für die Zelle `i`; `true`, wenn sie
    /// sich änderte (dann `zuletzt.txt` neu schreiben).
    pub(super) fn set_indicators(&mut self, i: usize, list: &[Indicator]) -> bool {
        let Some(p) = self.panes.get_mut(i) else {
            return false;
        };
        if !p.set_indicators(list) {
            return false;
        }
        p.drawn_cross = None;
        self.want_frame();
        true
    }

    /// Neue Darstellung für die Zelle `i`; `true`, wenn sie sich änderte
    /// (dann `zuletzt.txt` neu schreiben).
    pub(super) fn set_chart_style(&mut self, i: usize, style: ChartStyle) -> bool {
        let Some(p) = self.panes.get_mut(i) else {
            return false;
        };
        if !p.set_chart_style(style) {
            return false;
        }
        self.want_frame();
        true
    }

    /// Die getippte Variante unabhängig von anderen Perioden umschalten.
    pub(super) fn toggle_indicator(&mut self, indicator: Indicator) -> bool {
        let mut list = self.current().indicators.list();
        indicators::toggle(&mut list, indicator) && self.set_indicators(self.active, &list)
    }

    /// Macht die Zelle `i` aktiv: Titel, Watchlist und Rahmen folgen.
    /// Eine Auswahl aus einer anderen Symbol-Zelle wird dabei aufgehoben.
    pub(super) fn activate(&mut self, i: usize) {
        if i == self.active || i >= self.panes.len() {
            return;
        }
        self.active = i;
        let active_key = self.current().drawing_key();
        if self
            .selected_drawing
            .as_ref()
            .is_some_and(|(k, _)| active_key.as_deref() != Some(k.as_str()))
        {
            self.selected_drawing = None;
        }
        self.list_reveal = true;
        self.show_title();
        self.want_frame();
    }

    /// Bricht ein laufendes Live-Ziehen sauber ab und stellt den Stand davor
    /// im gemeinsamen Speicher wieder her.
    pub(super) fn abort_drag(&mut self, drawings: &mut DrawingStore) -> bool {
        let Some((_, _, before)) = self.drag_drawing.take() else {
            return false;
        };
        drawings.restore_live(before);
        self.pressed = None;
        self.hovered_drawing = None;
        self.want_frame();
        true
    }

    /// Prüft, ob die Maus in Zelle `i` innerhalb der Kerzenfläche liegt, und
    /// liefert `((local_x, local_y), view, key)`.
    pub(super) fn plot_cursor_in(
        &mut self,
        i: usize,
        cells: &[PlotRect],
        scale: f64,
    ) -> Option<((f64, f64), kw_core::Viewport, String)> {
        let cell = *cells.get(i)?;
        let (x, y) = pane::local_point(self.mouse?, cell);
        let pane = &mut self.panes[i];
        let key = pane.drawing_key()?;
        let view = pane.view(cell, scale)?;
        let plot = view.plot;
        let inside = x >= f64::from(plot.x0)
            && x < f64::from(plot.x0) + f64::from(plot.width)
            && y >= f64::from(plot.y0)
            && y < f64::from(plot.y0) + f64::from(plot.height);
        inside.then_some(((x, y), view, key))
    }

    /// Zeichnung unter der Maus (Zelle und Treffer).
    pub(super) fn drawing_hit_at(
        &mut self,
        drawings: &DrawingStore,
        cells: &[PlotRect],
    ) -> Option<(usize, DrawingHit)> {
        if self.drawings_hidden {
            return None;
        }
        let (i, cell) = self.under_mouse(cells)?;
        let scale = self.scale()?;
        let (x, y) = pane::local_point(self.mouse?, cell);
        let pane = &mut self.panes[i];
        let key = pane.drawing_key()?;
        let view = pane.view(cell, scale)?;
        let selected = self
            .selected_drawing
            .as_ref()
            .filter(|(k, _)| k == &key)
            .map(|(_, id)| *id);
        let hit = hit_test(drawings.get(&key), &pane.clock(), &view, (x, y), selected)?;
        Some((i, hit))
    }

    /// Setzt den Mauszeiger nur bei Änderung.
    pub(super) fn set_cursor_icon(&mut self, icon: CursorIcon) {
        if self.cursor_icon == icon {
            return;
        }
        self.cursor_icon = icon;
        if let Some(g) = self.gfx.as_ref() {
            g.window.set_cursor(icon);
        }
    }

    /// Blättert die Leiste um `rows` Zeilen (positiv: nach unten).
    pub(super) fn scroll_list(&mut self, rows: i64, list: &Watchlist) {
        let Some(l) = self.sidebar() else { return };
        let n = list.slots().len();
        let first = i64::try_from(self.list_first).unwrap_or(0) + rows;
        let first = l.first_row(n, usize::try_from(first.max(0)).unwrap_or(0), None);
        if first != self.list_first {
            self.list_first = first;
            self.want_frame();
        }
    }

    pub(super) fn is_window(&self, id: WindowId) -> bool {
        self.gfx.as_ref().is_some_and(|g| g.window.id() == id)
    }

    /// Lage und Größe aus dem Fenster; minimiert (Größe 0) bleibt die alte.
    pub(super) fn track_frame(&mut self) {
        if let Some(f) = self.gfx.as_ref().and_then(|g| frame_of(&g.window)) {
            self.frame = Some(f);
        }
    }

    /// Fenster für `zuletzt.txt`; ohne Live-Chart keins. Ein Fenster mit
    /// einem Chart gilt erst mit seinem ersten Snapshot (Tippfehler von der
    /// Kommandozeile); im Raster zählen Zellen ohne Snapshot mit ihrer
    /// Anfrage, damit die anderen nicht verloren gehen (Codex Raster R1).
    /// Ist Symbol-Sync aktiv und wurde das Zielsymbol bereits in mindestens
    /// einer Zelle (typisch der aktiven Quellzelle) bestätigt, übernehmen alle
    /// noch wartenden Zellen dieses bestätigte Symbol statt eines veralteten
    /// `kept` in Zelle 0.
    pub(super) fn saved(&self) -> Option<Saved> {
        let sync_confirmed = if self.sync_symbol && self.grid != Grid::ONE {
            let want = self.current().live.as_ref().map(Live::chart_spec);
            let live_match = want.and_then(|w| {
                let order = std::iter::once(self.active)
                    .chain((0..self.panes.len()).filter(|&k| k != self.active));
                order.into_iter().find_map(|k| {
                    let kept = self.panes.get(k)?.live.as_ref()?.kept()?;
                    (kept.symbol == w.symbol && kept.exchange == w.exchange)
                        .then(|| (kept.symbol.clone(), kept.exchange.clone()))
                })
            });
            live_match.or_else(|| self.synced_symbol_kept.clone())
        } else {
            None
        };
        // Eine Formel behält ihren Text; Symbol-Sync gilt den Symbolen.
        let apply_sync = |mut c: ChartSpec| -> ChartSpec {
            if let Some((ref sym, ref exch)) = sync_confirmed
                && marked_formula(&c.symbol).is_none()
            {
                c.symbol.clone_from(sym);
                c.exchange.clone_from(exch);
            }
            c
        };
        let spec = |p: &Pane| Some(apply_sync(p.kept().cloned().or_else(|| p.chart_spec())?));
        let first = self.panes.first()?;
        let chart = match first.kept() {
            Some(c) => apply_sync(c.clone()),
            None if self.grid != Grid::ONE && self.panes.iter().any(|p| p.kept().is_some()) => {
                apply_sync(first.chart_spec()?)
            }
            None => return None,
        };
        let cells = self.panes[1..].iter().map(spec).collect();
        let indicators = self
            .panes
            .iter()
            .enumerate()
            .map(|(k, p)| (k, p.indicators.list()))
            .filter(|(_, l)| *l != kw_core::indicators::default_list())
            .collect();
        let styles = self
            .panes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.style != ChartStyle::default())
            .map(|(k, p)| (k, p.style))
            .collect();
        let log_panes = self
            .panes
            .iter()
            .enumerate()
            .filter_map(|(k, p)| p.log_scale().then_some(k))
            .collect();
        let continuous_panes = self
            .panes
            .iter()
            .enumerate()
            .filter_map(|(k, p)| p.saved_continuous().then_some(k))
            .collect();
        Some(Saved {
            list: self.list,
            chart,
            frame: self.frame,
            grid: self.grid,
            active: self.active,
            cells,
            same_size: self.same_size,
            sync_symbol: self.sync_symbol,
            sync_crosshair: self.sync_crosshair,
            log_panes,
            indicators,
            styles,
            continuous_panes,
        })
    }

    /// Fadenkreuze aller Zellen gleich denen des letzten Bildes.
    pub(super) fn crosses_drawn(&self, cells: &[PlotRect], scale: f64) -> bool {
        let synced = self.synced_cross_time(cells, scale);
        self.panes.iter().zip(cells).enumerate().all(|(i, (p, c))| {
            let sync_time = synced.filter(|&(src, _)| src != i).map(|(_, t)| t);
            Some(p.cross_key_with_sync(*c, scale, sync_time)) == p.drawn_cross
        })
    }

    /// Eingabe an die Zelle `i`, in deren Koordinaten. Ohne Zellen (Fenster
    /// minimiert) kommen Loslassen, Verlassen und Betreten trotzdem an,
    /// sonst zöge der Chart danach ohne gedrückte Taste (Codex Raster R1).
    pub(super) fn send(&mut self, i: usize, input: Input, cells: &[PlotRect], scale: f64) -> bool {
        let Some(p) = self.panes.get_mut(i) else {
            return false;
        };
        match cells.get(i) {
            Some(c) => p.input(pane::local(input, *c), *c, scale),
            None if matches!(
                input,
                Input::Release | Input::CursorLeft | Input::CursorEntered
            ) =>
            {
                p.nav.input(&p.chart.bars, input)
            }
            None => false,
        }
    }

    /// Nach einem neuen Raster: Jede Zelle vergisst die Maus, dann bekommt
    /// die Zelle unter ihr die Lage neu (Codex Raster R1).
    pub(super) fn rehit(&mut self) {
        let cells = self.cells();
        let scale = self.scale().unwrap_or(1.0);
        for i in 0..self.panes.len() {
            self.send(i, Input::CursorLeft, &cells, scale);
        }
        self.hover = None;
        self.left_from = None;
        self.hover_auto = None;
        self.hover_log = None;
        self.hover_jump = None;
        self.price_axis_click = None;
        if let Some((x, y)) = self.mouse {
            let under = self.under_mouse(&cells).map(|(i, _)| i);
            self.route(Input::CursorMoved { x, y }, under, &cells, scale);
        }
    }

    /// Synchronisiert die lokale Mausposition der Zielzelle, falls sich ihr
    /// Ursprung ohne `CursorMoved` verschoben hat (z. B. Watchlist-Toggle oder
    /// Rasterwechsel bei stehender Maus).
    pub(super) fn sync_cursor_for(
        &mut self,
        target: usize,
        cells: &[PlotRect],
        scale: f64,
    ) -> bool {
        let (Some((x, y)), Some(&cell)) = (self.mouse, cells.get(target)) else {
            return false;
        };
        let want = pane::local_point((x, y), cell);
        if self.panes[target].nav.cursor() == Some(want) {
            return false;
        }
        let mut changed = false;
        if let Some(h) = self.hover.filter(|&h| h != target) {
            changed |= self.send(h, Input::CursorLeft, cells, scale);
        }
        changed |= self.send(target, Input::CursorMoved { x, y }, cells, scale);
        self.hover = Some(target);
        changed
    }

    /// Verteilt eine Eingabe auf die Zellen (Modulkopf von [`crate::pane`]):
    /// Bewegung, Rad und Pinch an die Zelle unter der Maus, beim Ziehen an
    /// die, in der es begann; verlässt die Maus eine Zelle, verliert diese
    /// ihr Fadenkreuz. `true`, wenn sich eine Ansicht änderte.
    pub(super) fn route(
        &mut self,
        input: Input,
        under: Option<usize>,
        cells: &[PlotRect],
        scale: f64,
    ) -> bool {
        let n = self.panes.len();
        let mut changed = false;
        match input {
            Input::CursorMoved { .. } => {
                let target = self.pressed.or(under);
                if let Some(h) = self.hover.filter(|h| Some(*h) != target) {
                    changed |= self.send(h, Input::CursorLeft, cells, scale);
                }
                if let Some(t) = target {
                    changed |= self.send(t, input, cells, scale);
                }
                self.hover = target;
            }
            Input::CursorLeft => {
                self.left_from = self.hover.take().or(self.left_from);
                for i in 0..n {
                    changed |= self.send(i, Input::CursorLeft, cells, scale);
                }
            }
            Input::CursorEntered => {
                if let Some(i) = self.left_from.take() {
                    changed |= self.send(i, Input::CursorEntered, cells, scale);
                    self.hover = Some(i);
                }
            }
            Input::Press => {
                self.pressed = under;
                if let Some(i) = under {
                    changed |= self.sync_cursor_for(i, cells, scale);
                    changed |= self.send(i, Input::Press, cells, scale);
                }
            }
            Input::Release => {
                let pressed = self.pressed.take();
                for i in 0..n {
                    changed |= self.send(i, Input::Release, cells, scale);
                }
                // Endet ein Ziehen außerhalb des Fensters oder in einer
                // anderen Zelle, gilt die Maus dort als draußen, auch wenn
                // das System beim Ziehen kein Verlassen gemeldet hat; sonst
                // stünde das Fadenkreuz nach einem Vergrößern an der alten
                // Stelle (Codex S4 R3). Die Zelle unter der Maus bekommt
                // die Lage.
                if let Some(p) = pressed.filter(|p| Some(*p) != under) {
                    changed |= self.send(p, Input::CursorLeft, cells, scale);
                    if let (Some(u), Some((x, y))) = (under, self.mouse) {
                        changed |= self.send(u, Input::CursorMoved { x, y }, cells, scale);
                    }
                }
                self.hover = under;
            }
            Input::Lines { .. } | Input::Pixels { .. } | Input::Pinch(_) => {
                if let Some(t) = self.pressed.or(under) {
                    if self.pressed.is_none() {
                        changed |= self.sync_cursor_for(t, cells, scale);
                    }
                    changed |= self.send(t, input, cells, scale);
                }
            }
        }
        changed
    }

    /// Auch ein leerer Offline-Chart kann den gespeicherten Kurs zeigen.
    pub(super) fn list_changed(&mut self) {
        if self.sidebar().is_some()
            || self
                .panes
                .iter()
                .any(|p| p.live.as_ref().is_some_and(|l| l.needs_offline_price()))
        {
            self.want_frame();
        }
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße in der aktiven Zelle;
    /// Kerzengröße mit „alle“ in jeder Zelle, Symbol mit Symbol-Sync ebenso.
    pub(super) fn switch(&mut self, wish: Wish) {
        match wish {
            Wish::BarSize(size) => self.switch_size(self.active, size),
            Wish::Indicator(indicator) => {
                self.toggle_indicator(indicator);
            }
            Wish::Symbol(_) | Wish::Listed { .. } => self.switch_symbol(self.active, wish),
            wish => self.switch_pane(self.active, wish),
        }
    }

    /// Symbol `wish` für die Zelle `i`; mit Symbol-Sync auch in jeder anderen
    /// Zelle des Rasters (deren Kerzengröße bleibt unverändert). Zellen, die
    /// denselben vorderen Kontrakt bereits zeigen, werden nicht neu geladen.
    pub(super) fn switch_symbol(&mut self, i: usize, wish: Wish) {
        if self.sync_symbol && self.panes.len() > 1 {
            let target = match &wish {
                Wish::Symbol(s) => Some(InstrumentSpec::parse(s, None)),
                Wish::Listed { symbol, exchange } => {
                    Some(InstrumentSpec::parse(symbol, exchange.as_deref()))
                }
                _ => None,
            };
            for k in 0..self.panes.len() {
                if let Some(ref want) = target
                    && self.panes[k]
                        .live
                        .as_ref()
                        .is_some_and(|l| l.matches_front_spec(want))
                {
                    continue;
                }
                self.switch_pane(k, wish.clone());
            }
        } else {
            self.switch_pane(i, wish);
        }
    }

    /// Schaltet Symbol-Sync im Raster um und übernimmt beim Aktivieren das
    /// Symbol (inkl. Kontraktmonat und bestätigtem `kept`) der aktiven Zelle.
    pub(super) fn toggle_sync_symbol(&mut self) {
        self.sync_symbol = !self.sync_symbol;
        if self.sync_symbol {
            self.synced_symbol_kept = self
                .current()
                .live
                .as_ref()
                .and_then(Live::kept)
                .map(|k| (k.symbol.clone(), k.exchange.clone()));
            if self.panes.len() > 1
                && let Some((spec, month, _)) = self.current().live.as_ref().map(Live::request)
            {
                self.sync_other_panes_spec(self.active, spec, month);
            }
        } else {
            self.synced_symbol_kept = None;
        }
    }

    /// Übernimmt die volle Anfrage `(spec, month)` der Zelle `source` in alle
    /// anderen Rasterzellen (beim Einschalten von Symbol-Sync; bewahrt auch
    /// explizite Futures-Monate aus `--month`).
    pub(super) fn sync_other_panes_spec(
        &mut self,
        source: usize,
        spec: InstrumentSpec,
        month: Option<String>,
    ) {
        if self.drag_drawing.is_some() {
            return;
        }
        for k in 0..self.panes.len() {
            if k == source {
                continue;
            }
            if self.panes[k].live.as_ref().is_some_and(|l| {
                let (s, m, _) = l.request();
                s == spec && m == month
            }) {
                continue;
            }
            if self.panes[k].switch_to_spec(spec.clone(), month.clone()) {
                self.after_pane_switched(k);
            }
        }
    }

    /// Schaltet die fortlaufende Futures-Reihe der Zelle `i` um; `true`, wenn
    /// sie neu lädt (dann `zuletzt.txt` neu schreiben).
    pub(super) fn set_continuous(&mut self, i: usize, on: bool) -> bool {
        if self.drag_drawing.is_some() {
            return false;
        }
        let Some(pane) = self.panes.get_mut(i) else {
            return false;
        };
        if !pane.set_continuous(on) {
            return false;
        }
        self.after_pane_switched(i);
        true
    }

    /// Schaltet Vor-/Nachbörse (`ETH`) in allen betroffenen Zellen um.
    pub(super) fn set_extended_hours(&mut self, enabled: bool) {
        for i in 0..self.panes.len() {
            if self.panes[i].set_extended_hours(enabled) {
                self.after_pane_switched(i);
            }
        }
        self.want_frame();
    }

    /// Kerzengröße `size` für die Zelle `i`, mit „alle“ für jede Zelle, die
    /// eine andere hat.
    pub(super) fn switch_size(&mut self, i: usize, size: BarSize) {
        let cells: Vec<usize> = if self.same_size && self.panes.len() > 1 {
            (0..self.panes.len()).collect()
        } else {
            vec![i]
        };
        for k in cells {
            if self.panes[k].bar_size().is_some_and(|s| s != size) {
                self.switch_pane(k, Wish::BarSize(size));
            }
        }
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße in der Zelle `i`.
    pub(super) fn switch_pane(&mut self, i: usize, wish: Wish) {
        if self.drag_drawing.is_some() {
            return;
        }
        let Some(pane) = self.panes.get_mut(i) else {
            return;
        };
        // Eine Formel zählt je Ticker gegen `MAX_CHARTS`; die Zelle gibt
        // ihre bisherigen Reihen frei (Codex Formeln R1).
        let (freed, needed) = match &wish {
            Wish::Formula(text) => (
                pane.streams(),
                Formula::parse(text).map_or(1, |f| f.symbols().len()),
            ),
            Wish::Symbol(_) | Wish::Listed { .. } => (pane.streams(), 1),
            _ => (0, 0),
        };
        if needed > self.room.saturating_add(freed) {
            log::warn!(
                "Höchstens {} Charts: Formel nicht geöffnet",
                super::MAX_CHARTS
            );
            return;
        }
        if !pane.switch(wish) {
            return;
        }
        self.room = self.room.saturating_add(freed) - needed;
        self.after_pane_switched(i);
    }

    fn after_pane_switched(&mut self, i: usize) {
        if matches!(
            self.draft,
            Some(DraftState::TwoPoint { pane: p, .. } | DraftState::ChannelWidth { pane: p, .. }) if p == i
        ) {
            self.draft = None;
        }
        if self.measure.is_some_and(|(p, _)| p == i) {
            self.measure = None;
        }
        if self.hovered_drawing.is_some_and(|(p, _)| p == i) {
            self.hovered_drawing = None;
        }
        if self.hover_auto == Some(i) {
            self.hover_auto = None;
        }
        if self.hover_log == Some(i) {
            self.hover_log = None;
        }
        if self.hover_jump == Some(i) {
            self.hover_jump = None;
        }
        if self.price_axis_click.is_some_and(|(p, ..)| p == i) {
            self.price_axis_click = None;
        }
        if self.context_menu.as_ref().is_some_and(|m| m.pane == i) {
            self.close_context_menu();
        }
        let active_key = self.current().drawing_key();
        if self
            .selected_drawing
            .as_ref()
            .is_some_and(|(k, _)| active_key.as_deref() != Some(k.as_str()))
        {
            self.selected_drawing = None;
        }
        self.switch_seq = self.switch_seq.wrapping_add(1);
        if i == self.active {
            self.list_reveal = true;
            self.show_title();
        }
        self.apply_min_size();
        self.want_frame();
    }

    /// Ereignis des Workers der Zelle `i`; `true`, wenn der Chart zum
    /// Speichern neu ist.
    pub(super) fn live_event(&mut self, i: usize, chart: u64, event: LiveEvent) -> bool {
        let Some(pane) = self.panes.get_mut(i) else {
            return false;
        };
        let changed = pane.event_from(chart, event);
        // Eine Formel ist kein Symbol für den Sync.
        if changed.kept && self.sync_symbol && pane.formula.is_none() {
            self.synced_symbol_kept = pane
                .live
                .as_ref()
                .and_then(Live::kept)
                .map(|k| (k.symbol.clone(), k.exchange.clone()));
        }
        if changed.min_size {
            self.apply_min_size();
        }
        if changed.title && i == self.active {
            self.show_title();
        }
        if changed.frame {
            self.want_frame();
        }
        changed.kept
    }

    /// Ereignis des Wochenend-Workers für die Zelle `i`.
    pub(super) fn weekend_event(&mut self, i: usize, event: WeekendEvent) {
        let Some(pane) = self.panes.get_mut(i) else {
            return;
        };
        let changed = pane.weekend_event(event);
        if changed.min_size {
            self.apply_min_size();
        }
        if changed.title && i == self.active {
            self.show_title();
        }
        if changed.frame {
            self.want_frame();
        }
    }

    /// Entfernt laufende Wochenendüberlagerungen in allen Zellen des Fensters.
    pub(super) fn clear_weekend(&mut self) {
        let mut min_size = false;
        let mut title = false;
        let mut frame = false;
        for (i, pane) in self.panes.iter_mut().enumerate() {
            let changed = pane.clear_weekend();
            min_size |= changed.min_size;
            title |= changed.title && i == self.active;
            frame |= changed.frame;
        }
        if min_size {
            self.apply_min_size();
        }
        if title {
            self.show_title();
        }
        if frame {
            self.want_frame();
        }
    }

    /// Ältere Kerzen in den Chart der Zelle `i`.
    pub(super) fn older(&mut self, i: usize, answer: OlderBars) {
        let Some(pane) = self.panes.get_mut(i) else {
            return;
        };
        let changed = pane.older(answer);
        if changed.min_size {
            self.apply_min_size();
        }
        if changed.frame {
            self.want_frame();
        }
    }

    /// Fenster und Grafik; das gemeinsame Gerät `shared` entsteht mit dem
    /// ersten Fenster.
    pub(super) fn start(
        &mut self,
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        shared: &mut Option<Rc<Gpu>>,
    ) -> Result<Gfx, String> {
        let (min_w, min_h) = self.min_size();
        self.min_applied = Some((min_w, min_h));
        let (width, height) = self.place.map_or(DEFAULT_SIZE, |f| (f.width, f.height));
        let mut attrs = Window::default_attributes()
            .with_title(self.current().chart.title.clone())
            .with_inner_size(LogicalSize::new(width.max(min_w), height.max(min_h)))
            .with_min_inner_size(LogicalSize::new(min_w, min_h));
        #[cfg(windows)]
        {
            use winit::dpi::PhysicalSize;
            use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
            use winit::window::Icon;
            // Die erste Ressource aus kerzen-watch.rc enthält alle Auflösungen.
            let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
            attrs = attrs
                .with_window_icon(icon(32))
                .with_taskbar_icon(icon(256));
        }
        if let Some(f) = self.place.filter(|f| on_screen(event_loop, f)) {
            attrs = if LOGICAL_POSITION {
                attrs.with_position(LogicalPosition::new(f.x, f.y))
            } else {
                attrs.with_position(winit::dpi::PhysicalPosition::new(
                    f.x.round() as i32,
                    f.y.round() as i32,
                ))
            };
        }
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("Fenster nicht erzeugt: {e}"))?,
        );
        window.set_cursor(winit::window::CursorIcon::Crosshair);
        let instance = shared
            .as_ref()
            .map_or_else(gpu::instance, |g| g.instance.clone());
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("Oberfläche nicht erzeugt: {e}"))?;
        let gpu = match shared.as_ref() {
            Some(g) if g.adapter.is_surface_supported(&surface) => g.clone(),
            Some(_) => {
                log::warn!(
                    "Fenster {}: Oberfläche passt nicht zum gemeinsamen Adapter, eigene Grafik",
                    self.id
                );
                Rc::new(Gpu::new(instance, &surface, proxy, Some(self.id))?)
            }
            None => {
                let g = Rc::new(Gpu::new(instance, &surface, proxy, None)?);
                *shared = Some(g.clone());
                g
            }
        };
        let config = surface_config(&surface, &gpu.adapter, window.inner_size())?;
        log::info!(
            "Oberfläche {:?}, {:?}, {:?}, Skalierung {}, Innenfläche {}×{} px bei {:?}",
            config.format,
            config.present_mode,
            config.alpha_mode,
            window.scale_factor(),
            config.width,
            config.height,
            window.inner_position().ok()
        );
        let renderer = Renderer::new(&gpu.device, &gpu.queue, config.format, Palette::default());
        let mut g = Gfx {
            window,
            gpu,
            surface,
            config,
            configured: false,
            renderer,
            policy: FramePolicy::default(),
        };
        g.configure();
        Ok(g)
    }
}
