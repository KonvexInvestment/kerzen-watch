//! Tests der App und ihrer Fenster.

use super::*;
use crate::zuletzt::ChartSpec;
use kw_core::BarSize;

fn key(c: &str) -> Key {
    Key::Character(c.into())
}

#[test]
fn command_n_and_w_open_and_close_windows() {
    let cmd = ModifiersState::SUPER;
    let ctrl = ModifiersState::CONTROL;
    // Mac: Befehlstaste.
    assert_eq!(
        shortcut_for(&key("n"), true, cmd, true),
        Some(Shortcut::NewWindow)
    );
    assert_eq!(
        shortcut_for(&key("W"), true, cmd, true),
        Some(Shortcut::CloseWindow)
    );
    // Beenden: unter Windows Strg + Q, am Mac macht es das Menü.
    assert_eq!(
        shortcut_for(&key("q"), true, ctrl, false),
        Some(Shortcut::Quit)
    );
    assert_eq!(shortcut_for(&key("q"), true, cmd, true), None);
    assert_eq!(
        shortcut_for(&key("@"), true, ctrl | ModifiersState::ALT, false),
        None,
        "AltGr + Q"
    );
    assert_eq!(shortcut_for(&key("n"), true, ctrl, true), None);
    assert_eq!(shortcut_for(&key("n"), false, cmd, true), None);
    assert_eq!(
        shortcut_for(&key("n"), true, cmd | ModifiersState::SHIFT, true),
        None
    );
    assert_eq!(
        shortcut_for(&key("n"), true, cmd | ModifiersState::ALT, true),
        None
    );
    assert_eq!(shortcut_for(&key("v"), true, cmd, true), None);
    assert_eq!(
        shortcut_for(&key("l"), true, cmd, true),
        Some(Shortcut::ToggleList)
    );
    // Befehl bzw. Strg + Komma: Menü der Einstellungen.
    assert_eq!(
        shortcut_for(&key(","), true, cmd, true),
        Some(Shortcut::Settings)
    );
    assert_eq!(
        shortcut_for(&key(","), true, ModifiersState::CONTROL, false),
        Some(Shortcut::Settings)
    );
    assert_eq!(
        shortcut_for(&key(","), true, ModifiersState::empty(), true),
        None
    );
    // Windows: Strg. Auf AZERTY liegt Z dort, wo sonst W ist; es zählt
    // der Buchstabe, nicht die Lage (Strg + Z ist Rückgängig, nicht Schließen).
    assert_eq!(
        shortcut_for(&key("n"), true, ctrl, false),
        Some(Shortcut::NewWindow)
    );
    assert_eq!(
        shortcut_for(&key("z"), true, ctrl, false),
        Some(Shortcut::Undo)
    );
    assert_eq!(
        shortcut_for(&key("y"), true, ctrl, false),
        Some(Shortcut::Redo)
    );
    assert_eq!(
        shortcut_for(&key("z"), true, ctrl | ModifiersState::SHIFT, false),
        Some(Shortcut::Redo)
    );
    assert_eq!(
        shortcut_for(&key("z"), true, cmd, true),
        Some(Shortcut::Undo)
    );
    assert_eq!(
        shortcut_for(&key("z"), true, cmd | ModifiersState::SHIFT, true),
        Some(Shortcut::Redo)
    );
    assert_eq!(shortcut_for(&key("y"), true, cmd, true), None);
    assert_eq!(shortcut_for(&key("n"), true, cmd, false), None);
    assert_eq!(shortcut_for(&key("n"), true, cmd | ctrl, false), None);
}

#[test]
fn alt_shortcuts_pick_drawing_tools_without_touching_altgr() {
    let alt = ModifiersState::ALT;
    assert_eq!(tool_shortcut(&key("t"), alt), Some(DrawTool::Trendline));
    assert_eq!(tool_shortcut(&key("R"), alt), Some(DrawTool::Ray));
    assert_eq!(
        tool_shortcut(&key("h"), alt),
        Some(DrawTool::HorizontalLine)
    );
    assert_eq!(tool_shortcut(&key("v"), alt), Some(DrawTool::VerticalLine));
    assert_eq!(tool_shortcut(&key("b"), alt), Some(DrawTool::Rectangle));
    assert_eq!(tool_shortcut(&key("c"), alt), Some(DrawTool::Channel));
    assert_eq!(
        tool_shortcut(&key("f"), alt),
        Some(DrawTool::FibRetracement)
    );
    assert_eq!(tool_shortcut(&key("m"), alt), Some(DrawTool::Measure));
    // AltGr (Strg + Alt) darf kein Werkzeug auslösen.
    assert_eq!(
        tool_shortcut(&key("t"), alt | ModifiersState::CONTROL),
        None
    );
    assert_eq!(tool_shortcut(&key("t"), ModifiersState::empty()), None);
}

const METRICS: TextMetrics = TextMetrics {
    advance: 7.0,
    line_height: 14.0,
};

#[test]
fn only_live_windows_are_saved_with_their_frame() {
    let frame = Frame {
        x: 10.0,
        y: 20.0,
        width: 800.0,
        height: 500.0,
    };
    let window = |id: u64, chart: Chart, live: Option<Live>| {
        ChartWindow::new(id + 100, Pane::new(id, chart, live, METRICS), Some(frame))
    };
    let plain = window(1, Chart::synthetic(), None);
    assert_eq!(plain.saved(), None);
    let chart = ChartSpec {
        symbol: "VX".into(),
        exchange: None,
        bar_size: BarSize::M5,
    };
    let live = Live::new("VX", BarSize::M5, None);
    let unknown = window(2, live.empty_chart(), Some(live));
    assert_eq!(
        unknown.saved(),
        None,
        "von der Kommandozeile, noch kein Snapshot"
    );
    let live = Live::new("VX", BarSize::M5, None).with_kept(Some(chart.clone()));
    let mut w = window(3, live.empty_chart(), Some(live));
    assert_eq!(
        w.saved(),
        Some(Saved {
            chart: chart.clone(),
            frame: Some(frame),
            ..Saved::default()
        })
    );
    // Raster: weitere Zellen ohne Snapshot zählen mit ihrer Anfrage.
    let rty = Live::new("RTY", BarSize::H1, None);
    w.panes
        .push(Pane::new(4, rty.empty_chart(), Some(rty), METRICS));
    w.grid = Grid::new(2, 1).unwrap();
    w.active = 1;
    let saved = w.saved().unwrap();
    assert_eq!((saved.grid, saved.active), (w.grid, 1));
    assert_eq!(saved.cells.len(), 1);
    assert_eq!(
        saved.cells[0].as_ref().map(|c| c.bar_size),
        Some(BarSize::H1)
    );
}

#[test]
fn chart_styles_are_chosen_per_cell_shown_in_the_top_bar_and_saved() {
    let spy = ChartSpec {
        symbol: "SPY".into(),
        exchange: None,
        bar_size: BarSize::M5,
    };
    let live = Live::new("SPY", BarSize::M5, None).with_kept(Some(spy));
    let mut w = ChartWindow::new(
        105,
        Pane::new(5, live.empty_chart(), Some(live), METRICS),
        None,
    );
    let rty = Live::new("RTY", BarSize::H1, None);
    w.panes
        .push(Pane::new(6, rty.empty_chart(), Some(rty), METRICS));
    w.grid = Grid::new(2, 1).unwrap();
    w.active = 1;
    w.chart_style_open = true;
    assert!(w.set_chart_style(1, ChartStyle::HeikinAshi));
    assert!(!w.set_chart_style(1, ChartStyle::HeikinAshi));
    assert!(!w.set_chart_style(7, ChartStyle::Line));
    let state = w.topbar_state("RTY", false);
    assert_eq!(state.chart_style, ChartStyle::HeikinAshi);
    assert!(state.chart_style_open);
    // Andere Menüs schließen das der Darstellung.
    w.toggle_settings(&Settings::default());
    assert!(!w.chart_style_open);
    assert!(!w.close_chart_style_menu());
    let saved = w.saved().unwrap();
    assert_eq!(saved.styles, vec![(1, ChartStyle::HeikinAshi)]);
    assert!(w.set_chart_style(1, ChartStyle::Candles));
    assert!(w.saved().unwrap().styles.is_empty());
}

#[test]
fn the_open_chart_style_menu_takes_arrows_enter_and_list_keys() {
    let live = Live::new("SPY", BarSize::M5, None);
    let mut w = ChartWindow::new(
        106,
        Pane::new(7, live.empty_chart(), Some(live), METRICS),
        None,
    );
    let down = Key::Named(NamedKey::ArrowDown);
    let up = Key::Named(NamedKey::ArrowUp);
    let enter = Key::Named(NamedKey::Enter);
    // Zu: Tasten gehen wie sonst an Watchlist und Eingabe.
    assert_eq!(w.open_menu_key(&down, false), None);
    w.chart_style_open = true;
    // ↓ ab der aktiven Art (Kerzen), ↑ zurück; die Watchlist bleibt.
    assert_eq!(w.open_menu_key(&down, false), Some(None));
    assert_eq!(w.hover_chart_style, Some(ChartStyle::Bars));
    assert_eq!(w.open_menu_key(&down, false), Some(None));
    assert_eq!(w.open_menu_key(&down, false), Some(None));
    assert_eq!(w.open_menu_key(&up, false), Some(None));
    assert_eq!(w.hover_chart_style, Some(ChartStyle::Line));
    // `+` und `-` nehmen nichts auf und entfernen nichts.
    assert_eq!(w.open_menu_key(&key("-"), false), Some(None));
    assert_eq!(w.open_menu_key(&key("+"), false), Some(None));
    // Andere Zeichen bleiben für die Eingabe.
    assert_eq!(w.open_menu_key(&key("q"), false), None);
    // Enter übernimmt und schließt.
    assert_eq!(
        w.open_menu_key(&enter, false),
        Some(Some(ListAction::ChartStyle))
    );
    assert!(!w.chart_style_open);
    assert_eq!(w.current().style, ChartStyle::Line);
    // Gehaltenes Enter wählt nicht noch einmal; Pfeile wiederholen.
    w.chart_style_open = true;
    w.hover_chart_style = Some(ChartStyle::Bars);
    assert_eq!(w.open_menu_key(&enter, true), Some(None));
    assert!(w.chart_style_open);
    assert_eq!(w.current().style, ChartStyle::Line);
    assert_eq!(w.open_menu_key(&up, true), Some(None));
    assert_eq!(w.hover_chart_style, Some(ChartStyle::Candles));
    w.hover_chart_style = None;
    // Enter ohne Wahl auf der aktiven Art ändert nichts.
    assert_eq!(w.open_menu_key(&enter, false), Some(None));
    assert!(!w.chart_style_open);
}

#[test]
fn the_open_indicator_menu_takes_arrows_and_enter_and_stays_open() {
    let mut w = ChartWindow::new(108, Pane::new(10, Chart::synthetic(), None, METRICS), None);
    let down = Key::Named(NamedKey::ArrowDown);
    let up = Key::Named(NamedKey::ArrowUp);
    let enter = Key::Named(NamedKey::Enter);
    assert_eq!(w.open_menu_key(&down, false), None);
    w.indicators_open = true;
    // Ohne Markierung: Enter tut nichts, ↓ beginnt oben, ↑ unten.
    assert_eq!(w.open_menu_key(&enter, false), Some(None));
    assert_eq!(w.open_menu_key(&up, false), Some(None));
    assert_eq!(w.library.mark, Indicator::MENU.last().copied());
    w.library.mark = None;
    w.library.first = 0;
    assert_eq!(w.open_menu_key(&down, false), Some(None));
    assert_eq!(w.library.mark, Some(Indicator::MENU[0]));
    assert_eq!(w.open_menu_key(&down, false), Some(None));
    assert_eq!(w.library.mark, Some(Indicator::MENU[1]));
    // Auch +DI und -DI gehören nur zur Suche der Bibliothek.
    assert_eq!(w.open_menu_key(&key("-"), false), Some(None));
    assert_eq!(w.open_menu_key(&key("di"), false), Some(None));
    assert_eq!(w.library.mark, Some(Indicator::Adx(14)));
    w.library_key(&Key::Named(NamedKey::Delete), false);
    assert_eq!(w.open_menu_key(&key("+"), false), Some(None));
    assert_eq!(w.open_menu_key(&key("DI"), false), Some(None));
    assert_eq!(w.library.mark, Some(Indicator::Adx(14)));
    w.library_key(&Key::Named(NamedKey::Delete), false);
    w.library_key(&down, false);
    w.library_key(&down, false);
    // Enter schaltet die Art um, das Menü bleibt offen; noch einmal
    // schaltet sie wieder ab.
    let before = w.current().indicators.list();
    assert_eq!(
        w.open_menu_key(&enter, false),
        Some(Some(ListAction::Indicators))
    );
    assert!(w.indicators_open);
    assert_ne!(w.current().indicators.list(), before);
    assert_eq!(w.library.mark, Some(Indicator::MENU[1]));
    assert_eq!(
        w.open_menu_key(&enter, false),
        Some(Some(ListAction::Indicators))
    );
    assert_eq!(w.current().indicators.list(), before);
    // Gehaltenes Enter schaltet nicht im Takt der Wiederholung hin und her
    // und speichert nicht; gehaltene Pfeile laufen weiter (Codex Analyse
    // R2).
    assert_eq!(w.open_menu_key(&enter, true), Some(None));
    assert_eq!(w.open_menu_key(&enter, true), Some(None));
    assert_eq!(w.current().indicators.list(), before);
    assert!(w.indicators_open);
    assert_eq!(w.open_menu_key(&down, true), Some(None));
    assert_eq!(w.library.mark, Some(Indicator::MENU[2]));
    // Text gehört nur zur Suche der Bibliothek.
    assert_eq!(w.open_menu_key(&key("s"), false), Some(None));
    assert_eq!(w.library.query, "s");
    assert!(!w.entry.is_open());
    // Nach Escape gehen die Tasten wieder an die Watchlist.
    assert!(w.close_indicator_menu());
    assert_eq!(w.open_menu_key(&down, false), None);
}

#[test]
fn keyboard_library_edits_only_the_active_chart_and_keeps_favorites_separate() {
    use kw_core::indicator_menu::Filter;
    use winit::keyboard::NamedKey::{ArrowRight, Backspace, End, Enter, Escape, Tab};
    for (mac, mods) in [
        (true, ModifiersState::SUPER),
        (false, ModifiersState::CONTROL),
    ] {
        assert_eq!(
            shortcut_for(&key("I"), true, mods, mac),
            Some(Shortcut::Indicators)
        );
        assert_eq!(shortcut_for(&key("i"), false, mods, mac), None);
        assert_eq!(
            shortcut_for(&key("i"), true, mods | ModifiersState::SHIFT, mac),
            None
        );
    }
    let mut w = ChartWindow::new(109, Pane::new(11, Chart::synthetic(), None, METRICS), None);
    w.panes
        .push(Pane::new(12, Chart::synthetic(), None, METRICS));
    w.grid = Grid::new(2, 1).unwrap();
    w.active = 1;
    let initial = w.current().indicators.list();
    let settings = Settings {
        indicator_favorites: Favorites::parse("vol"),
        ..Settings::default()
    };
    w.entry.type_text("/mac");
    w.toggle_library(&settings);
    assert!(w.indicators_open && !w.entry.is_open());
    assert_eq!(w.open_menu_key(&Key::Named(Tab), false), Some(None));
    assert_eq!(w.library.filter, Filter::Favorites);
    w.modifiers = ModifiersState::SHIFT;
    w.library_key(&Key::Named(Tab), false);
    assert_eq!(w.library.filter, Filter::All);
    w.modifiers = ModifiersState::empty();
    for c in ["s", "m", "a"] {
        assert_eq!(w.open_menu_key(&key(c), false), Some(None));
    }
    assert_eq!(w.library.mark, Some(Indicator::Sma(20)));
    w.modifiers = ModifiersState::SHIFT;
    assert_eq!(
        w.library_key(&Key::Named(Enter), false),
        Some(ListAction::IndicatorFavorites(Favorites::parse("vol,sma")))
    );
    w.modifiers = ModifiersState::empty();
    assert_eq!(w.current().indicators.list(), initial);
    w.library_key(&Key::Named(ArrowRight), false);
    w.library_key(&key("50"), false);
    assert_eq!(
        w.library_key(&Key::Named(Enter), false),
        Some(ListAction::Indicators)
    );
    w.library_key(&Key::Named(ArrowRight), false);
    w.library_key(&key("200"), false);
    w.modifiers = ModifiersState::SHIFT;
    assert_eq!(
        w.library_key(&Key::Named(Enter), false),
        Some(ListAction::Indicators)
    );
    assert_eq!(
        w.current().indicators.list(),
        [Indicator::Volume, Indicator::Sma(50), Indicator::Sma(200)]
    );
    w.modifiers = ModifiersState::empty();
    w.library_action(LibraryHit::Filter(Filter::Active), 6);
    w.library_key(&Key::Named(End), false);
    assert_eq!(w.library.mark, Some(Indicator::Sma(200)));
    w.library_key(&Key::Named(ArrowRight), false);
    w.library_key(&Key::Named(Backspace), false);
    assert_eq!(w.library_key(&Key::Named(Enter), false), None);
    assert!(w.library.editor.is_some());
    w.library_key(&Key::Named(Escape), false);
    assert!(w.indicators_open && w.library.editor.is_none());
    assert_eq!(
        w.library_key(&Key::Named(Enter), false),
        Some(ListAction::Indicators)
    );
    assert_eq!(
        w.current().indicators.list(),
        [Indicator::Volume, Indicator::Sma(50)]
    );
    assert_eq!(w.panes[0].indicators.list(), initial);
    w.library_key(&Key::Named(Escape), false);
    assert!(!w.indicators_open);
    assert_eq!(w.library, Library::default());
}

#[test]
fn library_scroll_accumulates_pixels_and_resets_on_a_filter_change() {
    use kw_core::indicator_menu::Filter;
    use winit::dpi::PhysicalPosition;
    use winit::event::MouseScrollDelta::{LineDelta, PixelDelta};
    let mut w = ChartWindow::new(110, Pane::new(13, Chart::synthetic(), None, METRICS), None);
    w.toggle_library(&Settings::default());
    let layout = IndicatorMenuLayout::new(
        1600,
        1000,
        2.,
        METRICS,
        &w.current().indicators.list(),
        &w.library,
    )
    .unwrap();
    let half = PixelDelta(PhysicalPosition::new(0., -layout.row_pixels() / 2.));
    w.library_scroll(&half, &layout);
    assert_eq!(w.library.first, 0);
    w.library_scroll(&half, &layout);
    assert_eq!(w.library.first, 1);
    w.library_scroll(&LineDelta(0., -3.), &layout);
    assert_eq!(w.library.first, 4);
    w.library_scroll(&LineDelta(1., 0.), &layout);
    assert_eq!(w.library.first, 4);
    w.library_scroll(&half, &layout);
    w.library_action(LibraryHit::Filter(Filter::All), layout.capacity);
    w.library_scroll(&half, &layout);
    assert_eq!(w.library.first, 0);
    assert_eq!(w.current().indicators.list(), [Indicator::Volume]);
}

#[test]
fn a_hidden_indicator_menu_closes_when_the_window_shrinks() {
    let mut w = ChartWindow::new(109, Pane::new(11, Chart::synthetic(), None, METRICS), None);
    w.indicators_open = true;
    w.library.mark = Some(Indicator::MENU[2]);
    assert!(!w.close_hidden_menus(1200, 800, 1.0));
    assert!(w.indicators_open);
    // Ohne Feld „Indikatoren“ (zu schmal) geht das Menü zu.
    let narrow = (1..1200)
        .rev()
        .find(|&lw| {
            w.topbar_at(lw, 800, 1.0)
                .is_some_and(|t| t.indicators_box.is_none())
        })
        .unwrap();
    assert!(w.close_hidden_menus(narrow, 800, 1.0));
    assert!(!w.indicators_open);
    assert_eq!(w.library.mark, None);
    assert!(!w.close_hidden_menus(1200, 800, 1.0));
    assert!(!w.indicators_open);
    // Zu niedrig für das Menü, obwohl das Feld da ist: ebenfalls zu.
    w.indicators_open = true;
    let low = (60..800)
        .find(|&h| {
            w.topbar_at(1200, h, 1.0)
                .is_some_and(|t| t.indicators_box.is_some())
        })
        .unwrap();
    assert!(w.close_hidden_menus(1200, low, 1.0));
    assert!(!w.indicators_open);
}

#[test]
fn a_hidden_chart_style_menu_closes_when_the_window_shrinks() {
    // Künstliche Reihe: Kopfleiste mit Indikatoren und Darstellung auch
    // ohne Verbindung.
    let mut w = ChartWindow::new(107, Pane::new(8, Chart::synthetic(), None, METRICS), None);
    w.panes
        .push(Pane::new(9, Chart::synthetic(), None, METRICS));
    w.grid = Grid::new(1, 2).unwrap();
    w.chart_style_open = true;
    // Breit genug: Feld und Menü passen, das Menü bleibt offen.
    assert!(!w.close_hidden_menus(1200, 800, 1.0));
    assert!(w.chart_style_open);
    assert!(
        w.topbar_at(1200, 800, 1.0)
            .is_some_and(|t| t.chart_style_box.is_some())
    );
    // So schmal, dass das Feld fehlt: zu, und es geht beim Verbreitern
    // nicht von selbst wieder auf.
    let narrow = (200..1200)
        .rev()
        .find(|&lw| {
            w.topbar_at(lw, 800, 2.0)
                .is_some_and(|t| t.chart_style_box.is_none())
        })
        .unwrap();
    w.hover_chart_style = Some(ChartStyle::Area);
    assert!(w.close_hidden_menus(narrow, 800, 2.0));
    assert!(!w.chart_style_open);
    assert_eq!(w.hover_chart_style, None);
    assert!(!w.close_hidden_menus(1200, 800, 1.0));
    assert!(!w.chart_style_open);
}

#[test]
fn double_click_distance_tolerates_jitter_and_rejects_drags() {
    // 1–2 px Wackler beim Klicken bleiben innerhalb des Doppelklick-Radius.
    assert!(within_double_click_dist(
        (770.0, 200.0),
        (770.0, 201.0),
        1.0
    ));
    assert!(within_double_click_dist(
        (770.0, 200.0),
        (773.0, 204.0),
        1.0
    ));
    assert!(!within_double_click_dist(
        (770.0, 200.0),
        (770.0, 207.0),
        1.0
    ));
    // Bei 2× Skalierung skaliert der physische Radius mit.
    assert!(within_double_click_dist(
        (770.0, 200.0),
        (770.0, 212.0),
        2.0
    ));
    assert!(!within_double_click_dist(
        (770.0, 200.0),
        (770.0, 213.0),
        2.0
    ));
}

#[test]
fn axis_input_uses_current_pane_origin_after_layout_shift_without_cursor_moved() {
    let mut w = ChartWindow::new(100, Pane::new(1, Chart::synthetic(), None, METRICS), None);
    w.panes
        .push(Pane::new(2, Chart::synthetic(), None, METRICS));
    w.grid = Grid::new(2, 1).unwrap();

    // Vor Watchlist-Toggle: zwei breite Spalten; Maus steht bei x = 900 in
    // der Kerzenfläche der rechten Zelle (lokal 398 < plot.width ~430).
    let before_cells = [
        PlotRect {
            x0: 0,
            y0: 0,
            width: 500,
            height: 500,
        },
        PlotRect {
            x0: 502,
            y0: 0,
            width: 500,
            height: 500,
        },
    ];
    w.mouse = Some((900.0, 200.0));
    w.route(
        Input::CursorMoved { x: 900.0, y: 200.0 },
        Some(1),
        &before_cells,
        1.0,
    );
    assert!(
        !w.panes[1]
            .layout(before_cells[1], 1.0)
            .on_price_axis(900.0 - 502.0, 200.0)
    );

    // Nach Watchlist-Toggle ohne neues CursorMoved: rechte Zelle ist
    // verschoben/schmaler, sodass dieselbe Fensterposition (900, 200) nun
    // auf der Preisachse der rechten Zelle liegt.
    let after_cells = [
        PlotRect {
            x0: 0,
            y0: 0,
            width: 460,
            height: 500,
        },
        PlotRect {
            x0: 462,
            y0: 0,
            width: 460,
            height: 500,
        },
    ];
    assert!(
        w.panes[1]
            .layout(after_cells[1], 1.0)
            .on_price_axis(900.0 - 462.0, 200.0)
    );

    // Scrollen bei stehender Maus muss die Preisskala zoomen, nicht die Zeit.
    let spacing_before = w.panes[1].nav.view().unwrap().spacing;
    assert!(w.route(Input::Lines { x: 0.0, y: 1.0 }, Some(1), &after_cells, 1.0));
    assert!(w.panes[1].nav.manual_price());
    assert_eq!(w.panes[1].nav.view().unwrap().spacing, spacing_before);

    // Auch Drücken bei stehender Maus startet ein Preisachsen-Ziehen.
    w.panes[1].reset_price_scale(after_cells[1], 1.0);
    w.route(
        Input::CursorMoved { x: 900.0, y: 200.0 },
        Some(1),
        &before_cells,
        1.0,
    );
    w.route(Input::Press, Some(1), &after_cells, 1.0);
    assert!(w.panes[1].nav.is_price_dragging());
    w.route(Input::Release, Some(1), &after_cells, 1.0);
}

#[test]
fn multi_pane_crosshair_sync_and_saved_grid_flags() {
    let mut w = ChartWindow::new(200, Pane::new(1, Chart::synthetic(), None, METRICS), None);
    let mut p2 = Pane::new(2, Chart::synthetic(), None, METRICS);
    p2.set_log_scale_initial(true);
    w.panes.push(p2);
    w.grid = Grid::new(2, 1).unwrap();
    for p in &mut w.panes {
        p.raster = true;
    }
    let cells = [
        PlotRect {
            x0: 0,
            y0: 0,
            width: 500,
            height: 500,
        },
        PlotRect {
            x0: 502,
            y0: 0,
            width: 500,
            height: 500,
        },
    ];
    let _ = w.panes[0].view(cells[0], 1.0);
    let _ = w.panes[1].view(cells[1], 1.0);
    // Maus in Zelle 0 bewegt → synchronisierte Zeit für Zelle 1.
    w.mouse = Some((250.0, 200.0));
    w.route(
        Input::CursorMoved { x: 250.0, y: 200.0 },
        Some(0),
        &cells,
        1.0,
    );
    let (src, sync_t) = w.synced_cross_time(&cells, 1.0).expect("Sync-Zeit");
    assert_eq!(src, 0);
    // Ohne `drawn_cross` erkennt `crosses_drawn` den Änderungsbedarf.
    assert!(!w.crosses_drawn(&cells, 1.0));
    // Nach dem Zeichnen stimmen lokale und synchronisierte Fadenkreuze.
    let extras = vec![
        Extras {
            show_last_price: true,
            ..Extras::default()
        },
        Extras {
            show_last_price: true,
            sync_time: Some(sync_t),
            ..Extras::default()
        },
    ];
    let (_, crosses) = pane::compose(
        &mut w.panes,
        &cells,
        PlotRect {
            x0: 0,
            y0: 0,
            width: 1002,
            height: 500,
        },
        0,
        1.0,
        &extras,
    );
    assert_eq!(crosses[1].map(|(_, _, r)| r), Some(i64::MIN));
    for (p, c) in w.panes.iter_mut().zip(&crosses) {
        p.drawn_cross = Some(*c);
    }
    assert!(w.crosses_drawn(&cells, 1.0));
    // Ausschalten von Crosshair-Sync löscht das synchronisierte Kreuz.
    w.sync_crosshair = false;
    assert_eq!(w.synced_cross_time(&cells, 1.0), None);
    assert!(!w.crosses_drawn(&cells, 1.0));
}

#[test]
fn symbol_sync_preserves_futures_month_and_skips_matching_active_pane() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let hub = Arc::new(Hub::new(kw_ib::ib::Endpoint {
        host: "127.0.0.1".into(),
        port,
        client_id: 81,
    }));
    let mk_pane = |id: u64, sym: &str, month: Option<&str>, size: BarSize| {
        let spec = InstrumentSpec::parse(sym, None);
        let mut live =
            Live::new(sym, size, None).with_request(spec.clone(), month.map(str::to_owned));
        let req = LiveRequest {
            spec,
            month: month.map(str::to_owned),
            bar_size: size,
            extended_hours: false,
            continuous: false,
        };
        live.set_worker(Worker::start(hub.clone(), req, |_| true).unwrap());
        let chart = live.empty_chart();
        Pane::new(id, chart, Some(live), METRICS)
    };
    let mut w = ChartWindow::new(300, mk_pane(1, "ES", Some("2026-12"), BarSize::M5), None);
    w.panes.push(mk_pane(2, "SPY", None, BarSize::H1));
    w.grid = Grid::new(2, 1).unwrap();
    w.sync_symbol = true;

    // 1) Aktivieren von Symbol-Sync auf ES 2026-12 übernimmt den Kontraktmonat
    //    in Zelle 1 und behält deren Kerzengröße (1h).
    let (spec, month, _) = w.current().live.as_ref().unwrap().request();
    w.sync_other_panes_spec(0, spec, month);
    let (s1, m1, b1) = w.panes[1].live.as_ref().unwrap().request();
    assert_eq!(s1, InstrumentSpec::parse("ES", None));
    assert_eq!(m1.as_deref(), Some("2026-12"));
    assert_eq!(b1, BarSize::H1);

    // 2) Wechsel auf vorderen Kontrakt SPY schaltet beide Zellen um;
    //    erneutes Wählen von SPY darf die aktive Zelle nicht noch einmal laden.
    w.switch_symbol(0, Wish::Symbol("SPY".into()));
    let seq_after_spy = w.switch_seq;
    assert_eq!(w.panes[0].live.as_ref().unwrap().chart_spec().symbol, "SPY");
    assert_eq!(w.panes[1].live.as_ref().unwrap().chart_spec().symbol, "SPY");
    assert_eq!(w.panes[1].bar_size(), Some(BarSize::H1));

    w.switch_symbol(0, Wish::Symbol("SPY".into()));
    assert_eq!(
        w.switch_seq, seq_after_spy,
        "erneutes Wählen desselben Symbols darf keine Zelle neu laden"
    );
}

#[test]
fn saved_persists_confirmed_source_symbol_when_enabling_symbol_sync() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let hub = Arc::new(Hub::new(kw_ib::ib::Endpoint {
        host: "127.0.0.1".into(),
        port,
        client_id: 81,
    }));
    let mk_confirmed = |id: u64, sym: &str, size: BarSize| {
        let spec = InstrumentSpec::parse(sym, None);
        let kept = ChartSpec {
            symbol: sym.into(),
            exchange: None,
            bar_size: size,
        };
        let mut live = Live::new(sym, size, None)
            .with_request(spec.clone(), None)
            .with_kept(Some(kept));
        let req = LiveRequest {
            spec,
            month: None,
            bar_size: size,
            extended_hours: false,
            continuous: false,
        };
        live.set_worker(Worker::start(hub.clone(), req, |_| true).unwrap());
        let chart = live.empty_chart();
        Pane::new(id, chart, Some(live), METRICS)
    };
    let mut w = ChartWindow::new(301, mk_confirmed(1, "SPY", BarSize::M5), None);
    w.panes.push(mk_confirmed(2, "QQQ", BarSize::M15));
    w.grid = Grid::new(2, 1).unwrap();
    w.active = 1; // QQQ 15m ist die aktive, bereits bestätigte Quellzelle.

    // Symbol-Sync aktivieren: Zelle 0 fragt jetzt QQQ an, hat aber noch keinen
    // neuen Snapshot (ihr `kept` steht noch auf SPY).
    w.toggle_sync_symbol();
    assert_eq!(
        w.panes[0].live.as_ref().unwrap().kept().unwrap().symbol,
        "SPY"
    );

    let saved = w.saved().expect("Fenster muss speicherbar sein");
    assert_eq!(
        saved.chart,
        ChartSpec {
            symbol: "QQQ".into(),
            exchange: None,
            bar_size: BarSize::M5,
        },
        "Zelle 0 muss das bestätigte Quellsymbol QQQ mit eigener Kerzengröße sichern"
    );
    assert_eq!(
        saved.cells[0],
        Some(ChartSpec {
            symbol: "QQQ".into(),
            exchange: None,
            bar_size: BarSize::M15,
        })
    );

    // Unbestätigter weiterer Wechsel (z. B. Tippfehler oder langsamer Snapshot)
    // bevor Zelle 0 QQQ bestätigt hat: `saved()` darf nicht auf das alte SPY
    // von Zelle 0 zurückfallen, sondern muss QQQ für beide Zellen bewahren.
    w.switch_symbol(1, Wish::Symbol("ZZZZZZ".into()));
    let saved_pending = w.saved().expect("Fenster bleibt speicherbar");
    assert_eq!(saved_pending.chart.symbol, "QQQ");
    assert_eq!(saved_pending.chart.bar_size, BarSize::M5);
    assert_eq!(saved_pending.cells[0].as_ref().unwrap().symbol, "QQQ");
    assert_eq!(
        saved_pending.cells[0].as_ref().unwrap().bar_size,
        BarSize::M15
    );

    // Vollständiger Save-/Restore-Roundtrip über `zuletzt.txt` + `restore_raster`.
    let text = crate::zuletzt::Zuletzt {
        host: "127.0.0.1".into(),
        port,
        windows: vec![saved_pending],
    }
    .to_text();
    let parsed = crate::zuletzt::Zuletzt::parse(&text);
    assert_eq!(parsed.windows.len(), 1);
    let win_saved = &parsed.windows[0];
    assert!(win_saved.sync_symbol);
    assert_eq!(win_saved.chart.symbol, "QQQ");
    assert_eq!(win_saved.chart.bar_size, BarSize::M5);
    assert_eq!(
        win_saved.cells[0],
        Some(ChartSpec {
            symbol: "QQQ".into(),
            exchange: None,
            bar_size: BarSize::M15,
        })
    );
}

#[test]
fn overlay_occlusion_clears_countdown_visibility_after_window_menus() {
    let t0 = "2026-12-08T15:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_second();
    let bars = vec![kw_core::Bar {
        time: t0,
        open: 100.0,
        high: 102.0,
        low: 99.0,
        close: 100.5,
        volume: 100.0,
    }];
    let mk_pane = |id: u64| {
        let chart = Chart {
            title: "SPY 5m".into(),
            bars: bars.clone(),
            min_tick: 0.01,
            time_zone: kw_core::tz::exchange_zone("America/New_York").unwrap(),
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        };
        Pane::new(id, chart, None, METRICS)
    };
    let mut w = ChartWindow::new(302, mk_pane(1), None);
    w.panes.push(mk_pane(2));
    w.grid = Grid::new(2, 1).unwrap();
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: 800,
        height: 400,
    };
    let cells = raster::cells(area, w.grid, 1);
    let extras = vec![
        Extras {
            show_last_price: true,
            countdown: Some("04:12".into()),
            ..Extras::default()
        },
        Extras {
            show_last_price: true,
            countdown: None,
            ..Extras::default()
        },
    ];
    let (mut scene, _) = pane::compose(&mut w.panes, &cells, area, 0, 1.0, &extras);
    assert!(w.panes[0].last_countdown_drawn);
    assert!(!w.panes[1].last_countdown_drawn);
    // Ohne verdeckendes Menü bleibt der Countdown sichtbar.
    w.countdown_drawn = redraw::refresh_countdown_visibility(
        &mut w.panes,
        &scene,
        &cells,
        &extras,
        true,
        METRICS,
        1.0,
    );
    assert!(w.panes[0].last_countdown_drawn);
    assert!(w.countdown_drawn);

    // Einstellungsmenü mitten über die Preisachse von Zelle 0 (x ≈ 350..400) legen:
    // `settings_scene` legt eine deckende Ebene über das Countdown-Label.
    let menu = SettingsLayout::new(800, 400, 1.0, METRICS, &Settings::default()).unwrap();
    kw_core::settings_scene(&menu, &mut scene);
    w.countdown_drawn = redraw::refresh_countdown_visibility(
        &mut w.panes,
        &scene,
        &cells,
        &extras,
        true,
        METRICS,
        1.0,
    );
    assert!(
        !w.panes[0].last_countdown_drawn,
        "durch Einstellungsmenü verdeckter Countdown muss last_countdown_drawn löschen"
    );
    assert!(!w.countdown_drawn);

    // Ein Kasten über nur dem Anfang des Countdowns lässt die Sekunden
    // sichtbar: der Takt läuft weiter. Erst ein Kasten über allem stoppt ihn.
    let refresh = |w: &mut ChartWindow, cover: Option<(i32, i32, u32, u32)>| {
        let (mut scene, _) = pane::compose(&mut w.panes, &cells, area, 0, 1.0, &extras);
        let cd = scene
            .labels
            .iter()
            .find(|l| l.text == "04:12")
            .expect("Countdown im Bild")
            .clone();
        if let Some((dx, dy, cw, ch)) = cover {
            scene.layer().overlays.push(kw_core::Overlay {
                radius: 0,
                x: cd.left + dx,
                y: cd.top + dy,
                w: cw,
                h: ch,
                ink: kw_core::Ink::PanelBack,
            });
        }
        w.countdown_drawn = redraw::refresh_countdown_visibility(
            &mut w.panes,
            &scene,
            &cells,
            &extras,
            true,
            METRICS,
            1.0,
        );
    };
    let text_w = METRICS.box_width("04:12", 1.0);
    let text_h = METRICS.box_height(1.0);
    refresh(&mut w, Some((-2, -2, text_w / 2, text_h + 4)));
    assert!(
        w.panes[0].last_countdown_drawn,
        "halb verdeckt läuft weiter"
    );
    assert!(w.countdown_drawn);
    refresh(&mut w, Some((-2, -2, text_w + 4, text_h + 4)));
    assert!(!w.panes[0].last_countdown_drawn, "ganz verdeckt stoppt");
    assert!(!w.countdown_drawn);
}

#[test]
fn context_menu_creates_price_and_drawing_alerts_and_prunes_on_delete() {
    let t0 = "2026-12-08T15:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_second();
    let bars: Vec<kw_core::Bar> = (0..20)
        .map(|i| {
            // Erst steigend bis ~115, dann zurück auf ~105, sodass y = 40 klar
            // oberhalb des letzten Schlusses liegt.
            let p = if i < 12 {
                100.0 + f64::from(i) * 1.2
            } else {
                114.0 - f64::from(i - 12) * 1.2
            };
            kw_core::Bar {
                time: t0 + i64::from(i) * 300,
                open: p,
                high: p + 0.6,
                low: p - 0.4,
                close: p + 0.2,
                volume: 100.0,
            }
        })
        .collect();
    let last_close = bars.last().unwrap().close;
    let chart = Chart {
        title: "SPY 5m".into(),
        bars,
        min_tick: 0.01,
        time_zone: kw_core::tz::exchange_zone("America/New_York").unwrap(),
        bar_size: BarSize::M5,
        kind: kw_core::InstrumentKind::Stock,
    };
    let mut w = ChartWindow::new(401, Pane::new(1, chart, None, METRICS), None);
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: 800,
        height: 400,
    };
    let cells = vec![area];
    let _ = w.panes[0].view(cells[0], 1.0);
    let mut drawings = DrawingStore::default();
    let mut alerts = AlertStore::default();
    let settings = Settings::default();

    // Kontextmenü oben in der Fläche öffnen → Kurs oberhalb des letzten Schlusses.
    let anchor_hi = (200.0, 40.0);
    w.mouse = Some(anchor_hi);
    w.open_context_menu(0, anchor_hi, &cells, 1.0, &drawings, &alerts, settings);
    let menu = w.context_menu.as_ref().expect("Kontextmenü offen");
    let add_alert = menu
        .entries
        .iter()
        .find_map(|e| match e {
            ContextEntry::Item {
                action: ContextAction::AddPriceAlert(p),
                ..
            } => Some(*p),
            _ => None,
        })
        .expect("AddPriceAlert-Eintrag vorhanden");
    assert!(add_alert > last_close);
    // Schalter „Positionen“ wie die Levels: Stand aus den Einstellungen,
    // die Wahl schaltet um.
    let positions_entry = |w: &ChartWindow| {
        w.context_menu.as_ref().and_then(|m| {
            m.entries.iter().find_map(|e| match e {
                ContextEntry::Item {
                    label,
                    active,
                    action: ContextAction::TogglePositions,
                } => Some((label.clone(), *active)),
                _ => None,
            })
        })
    };
    assert_eq!(
        positions_entry(&w),
        Some(("Positionen im Chart".to_owned(), Some(true)))
    );
    let off = Settings {
        positions: false,
        ..settings
    };
    w.open_context_menu(0, anchor_hi, &cells, 1.0, &drawings, &alerts, off);
    assert_eq!(
        positions_entry(&w),
        Some(("Positionen im Chart".to_owned(), Some(false)))
    );
    for (now, want) in [(settings, false), (off, true)] {
        assert_eq!(
            w.execute_context_action(
                0,
                ContextAction::TogglePositions,
                &cells,
                1.0,
                &mut drawings,
                &mut alerts,
                now,
            ),
            Some(ListAction::Positions(want))
        );
    }
    w.open_context_menu(0, anchor_hi, &cells, 1.0, &drawings, &alerts, settings);
    assert_eq!(
        w.execute_context_action(
            0,
            ContextAction::AddPriceAlert(add_alert),
            &cells,
            1.0,
            &mut drawings,
            &mut alerts,
            settings,
        ),
        Some(ListAction::AlertsChanged)
    );
    assert!(w.context_menu.is_none());
    assert_eq!(alerts.active_count("_OFFLINE"), 1);

    // Horizontale Linie anlegen, Linien-Alarm anhängen und Zeichnung löschen → Alarm wird gepruned.
    assert_eq!(
        w.execute_context_action(
            0,
            ContextAction::AddHorizontalLine(105.0),
            &cells,
            1.0,
            &mut drawings,
            &mut alerts,
            settings,
        ),
        Some(ListAction::Drawings)
    );
    let did = drawings.get("_OFFLINE")[0].id;
    assert_eq!(
        w.execute_context_action(
            0,
            ContextAction::AddDrawingAlert(did),
            &cells,
            1.0,
            &mut drawings,
            &mut alerts,
            settings,
        ),
        Some(ListAction::AlertsChanged)
    );
    assert_eq!(alerts.find_drawing_alert("_OFFLINE", did), Some(2));
    assert_eq!(
        w.execute_context_action(
            0,
            ContextAction::RemoveDrawing(did),
            &cells,
            1.0,
            &mut drawings,
            &mut alerts,
            settings,
        ),
        Some(ListAction::Drawings)
    );
    // Löschen parkt den Alarm; Undo stellt Zeichnung + Alarm wieder her!
    assert!(alerts.sync_drawings(&drawings));
    assert_eq!(alerts.find_drawing_alert("_OFFLINE", did), None);
    assert_eq!(alerts.active_count("_OFFLINE"), 1);
    assert!(drawings.undo());
    assert!(alerts.sync_drawings(&drawings));
    assert_eq!(alerts.find_drawing_alert("_OFFLINE", did), Some(2));
    assert_eq!(alerts.active_count("_OFFLINE"), 2);

    // Eine Trendlinie, die vor jetzt endet: Das Menü bietet statt eines
    // stummen Alarms an, sie zu verlängern.
    let (t0, t1) = {
        let b = &w.panes[0].chart.bars;
        (b[0].time, b[1].time)
    };
    let anchor = |time| DrawAnchor { time, price: 100.0 };
    let ended = drawings
        .add(
            "_OFFLINE",
            DrawingShape::Trendline {
                a: anchor(t0),
                b: anchor(t1),
            },
            w.draw_color,
            w.draw_style,
            w.draw_width,
        )
        .unwrap();
    let run = |w: &mut ChartWindow, action, drawings: &mut _, alerts: &mut _| {
        w.execute_context_action(0, action, &cells, 1.0, drawings, alerts, settings)
    };
    assert_eq!(
        run(
            &mut w,
            ContextAction::ExtendLineAlert(ended),
            &mut drawings,
            &mut alerts
        ),
        Some(ListAction::LineAlert)
    );
    assert!(matches!(
        drawings.find("_OFFLINE", ended).unwrap().shape,
        DrawingShape::Ray { .. }
    ));
    let aid = alerts.find_drawing_alert("_OFFLINE", ended).unwrap();
    // Rückgängig nimmt nur die Verlängerung zurück.
    assert!(drawings.undo());
    assert!(matches!(
        drawings.find("_OFFLINE", ended).unwrap().shape,
        DrawingShape::Trendline { .. }
    ));

    // „Alle Alarme löschen“ zählt auch pausierte und fragt erst nach.
    let old = alerts.all().iter().find(|a| a.id == aid).unwrap().clone();
    let paused = kw_core::Alert {
        enabled: false,
        ..old.clone()
    };
    assert!(alerts.replace(&old, paused));
    assert_eq!(alerts.active_count("_OFFLINE"), 2);
    w.open_context_menu(0, anchor_hi, &cells, 1.0, &drawings, &alerts, settings);
    let last_entry = |w: &ChartWindow| match w.context_menu.as_ref().unwrap().entries.last() {
        Some(ContextEntry::Item { label, action, .. }) => (label.clone(), action.clone()),
        other => panic!("{other:?}"),
    };
    let (label, ask) = last_entry(&w);
    assert_eq!(label, "Alle Alarme löschen (3)");
    assert_eq!(run(&mut w, ask, &mut drawings, &mut alerts), None);
    let ids = alerts.symbol_ids("_OFFLINE");
    assert_eq!(ids.len(), 3);
    let (label, clear) = last_entry(&w);
    assert_eq!(label, "Wirklich löschen? (3)");
    assert_eq!(clear, ContextAction::ClearSymbolAlerts(ids));
    // Kommt vor der Bestätigung einer dazu, bleibt er.
    let late = alerts
        .add_price_alert(
            "_OFFLINE",
            500.0,
            AlertCondition::Crossing,
            false,
            String::new(),
        )
        .unwrap();

    // ClearSymbolAlerts räumt die bestätigten Alarme auf.
    assert_eq!(
        run(&mut w, clear, &mut drawings, &mut alerts),
        Some(ListAction::AlertsChanged)
    );
    assert_eq!(alerts.symbol_ids("_OFFLINE"), vec![late]);
}

#[test]
fn ib_and_weekend_quotes_are_isolated_per_source() {
    let drawings = DrawingStore::default();
    let mut alerts = AlertStore::default();
    alerts.add_price_alert("AAPL", 202.0, AlertCondition::Crossing, true, String::new());
    // Erster IB-Watchlist-Kurs setzt nur Baseline (200.0) für IbQuote.
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "AAPL",
                1000,
                200.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );
    // Live-Chart-Pane 1 steigt 200 -> 205 → Alarm löst genau einmal aus.
    alerts.reset_source(PriceSource::Chart(1), "AAPL", 1005, 200.0);
    let fired = alerts.on_observation(
        PriceSource::Chart(1),
        "AAPL",
        1010,
        205.0,
        true,
        &drawings,
        &[],
    );
    assert_eq!(fired.len(), 1);
    assert!(fired[0].crossed_up);
    // Unveränderter oder leicht bewegender RTH-Watchlist-Kurs (200 -> 201) darf
    // nicht gegen Chart-Pane 1 (205) verglichen werden!
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "AAPL",
                1200,
                200.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "AAPL",
                1210,
                201.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );

    // Ungebündelte Watchlist-Spitze 99 -> 101 -> 99 löst Alarm bei 100 zuverlässig aus.
    alerts.add_price_alert(
        "SPY",
        100.0,
        AlertCondition::CrossingUp,
        false,
        String::new(),
    );
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "SPY",
                1500,
                99.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );
    let spike = alerts.on_observation(
        PriceSource::IbQuote,
        "SPY",
        1500,
        101.0,
        false,
        &drawings,
        &[],
    );
    assert_eq!(spike.len(), 1);
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "SPY",
                1500,
                99.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );

    // Wochenendkurs setzt zunächst keinen Fehlalarm und löst erst bei echter Bewegung aus.
    alerts.add_price_alert(
        "ES",
        6010.0,
        AlertCondition::CrossingUp,
        false,
        String::new(),
    );
    assert!(
        alerts
            .on_observation(
                PriceSource::WeekendQuote,
                "ES",
                2000,
                6005.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );
    assert!(
        alerts
            .on_observation(
                PriceSource::WeekendQuote,
                "ES",
                2010,
                6005.0,
                false,
                &drawings,
                &[],
            )
            .is_empty()
    );
    let wk = alerts.on_observation(
        PriceSource::WeekendQuote,
        "ES",
        2020,
        6012.0,
        false,
        &drawings,
        &[],
    );
    assert_eq!(wk.len(), 1);
    alerts.clear_source(PriceSource::WeekendQuote);
}

#[test]
fn alert_symbols_without_a_watchlist_row_get_quotes() {
    let list = Watchlist::parse("SPY\nQQQ@NASDAQ\n");
    let mut alerts = AlertStore::default();
    alerts.add_price_alert("spy", 600.0, AlertCondition::Crossing, false, String::new());
    alerts.add_price_alert("IWM", 220.0, AlertCondition::Crossing, false, String::new());
    alerts.add_price_alert(
        "#756733",
        5.0,
        AlertCondition::Crossing,
        false,
        String::new(),
    );
    // Reihenfolge nach dem ältesten Alarm je Symbol.
    let symbols = alerts.watched_symbols();
    assert_eq!(symbols, vec!["SPY", "IWM", "#756733"]);
    let quoted = quote_list_for(&list, &symbols);
    let keys: Vec<String> = quoted.iter().map(|l| l.key.clone()).collect();
    // SPY steht schon in der Watchlist und zählt nur einmal.
    assert_eq!(keys, vec!["SPY", "QQQ@NASDAQ", "IWM", "#756733"]);
    // Nur-Alarm-Symbole laufen im Takt des Hintergrunds.
    assert!(quoted[2..].iter().all(|l| l.background));
    assert_eq!(&quoted[..2], &list.listed()[..]);
    assert!(uncovered_alert_symbols(&keys, &symbols).is_empty());

    // Ohne Alarme bleibt es die Watchlist; zu viele Alarm-Symbole werden gekappt.
    assert_eq!(quote_list_for(&list, &[]), list.listed());
    let mut many_alerts = AlertStore::default();
    for i in 0..MAX_ALERT_QUOTES + 5 {
        many_alerts.add_price_alert(
            &format!("X{i}"),
            1.0,
            AlertCondition::Crossing,
            false,
            String::new(),
        );
    }
    let many = many_alerts.watched_symbols();
    let capped = quote_list_for(&list, &many);
    assert_eq!(capped.len(), list.listed().len() + MAX_ALERT_QUOTES);
    let keys: Vec<String> = capped.iter().map(|l| l.key.clone()).collect();
    // Die ältesten bleiben überwacht; die fünf neuesten nicht, und sie
    // werden gemeldet. Ein später angelegtes Symbol, das alphabetisch vorne
    // stünde, verdrängt keins (Codex Abschluss R1).
    assert!(keys.contains(&"X0".to_owned()) && keys.contains(&"X19".to_owned()));
    let open = uncovered_alert_symbols(&keys, &many);
    assert_eq!(open, vec!["X20", "X21", "X22", "X23", "X24"]);
    many_alerts.add_price_alert("A", 1.0, AlertCondition::Crossing, false, String::new());
    let again = many_alerts.watched_symbols();
    let keys_again: Vec<String> = quote_list_for(&list, &again)
        .into_iter()
        .map(|l| l.key)
        .collect();
    assert_eq!(keys_again, keys);
    assert_eq!(
        uncovered_alert_symbols(&keys_again, &again).last().unwrap(),
        "A"
    );
}

#[test]
fn forgetting_a_quote_baseline_needs_a_fresh_one() {
    let mut alerts = AlertStore::default();
    alerts.add_price_alert("IWM", 220.0, AlertCondition::Crossing, false, String::new());
    alerts.seed_source_if_unset(PriceSource::IbQuote, "IWM", 100, 210.0);
    let drawings = DrawingStore::default();
    // Gegenprobe: Mit Basis 210 löste 230 aus.
    let mut kept = alerts.clone();
    assert_eq!(
        kept.on_observation(
            PriceSource::IbQuote,
            "IWM",
            200,
            230.0,
            false,
            &drawings,
            &[]
        )
        .len(),
        1
    );
    alerts.forget(PriceSource::IbQuote, "iwm");
    // Nach dem Vergessen ist der erste Kurs nur die neue Basis: kein Alarm,
    // obwohl er auf der anderen Seite der Linie liegt.
    assert!(
        alerts
            .on_observation(
                PriceSource::IbQuote,
                "IWM",
                200,
                230.0,
                false,
                &drawings,
                &[]
            )
            .is_empty()
    );
}

#[test]
fn hidden_alert_quotes_without_realtime_are_reported_once() {
    let row = |key: &str, status: QuoteStatus, delayed: bool, stale: bool| QuoteRow {
        key: key.to_owned(),
        quote: kw_ib::quotes::Quote::default(),
        min_tick: None,
        status,
        stale,
        delayed,
        name: None,
        unknown: false,
        premarket: false,
        last_ticks: Vec::new(),
        con_id: None,
        generation: 0,
    };
    let alert_only = vec!["IWM".to_owned(), "#756733".to_owned()];
    let mut known = Vec::new();
    let rows = vec![
        row("SPY", QuoteStatus::Failed("kein Abo"), false, false),
        row("IWM", QuoteStatus::Failed("kein Abo"), false, false),
        row("#756733", QuoteStatus::Live, true, false),
    ];
    // Watchlist-Zeilen (SPY) zeigen ihren Zustand selbst; gemeldet werden
    // nur die Nur-Alarm-Symbole, jedes einmal.
    assert_eq!(
        track_quote_problems(&rows, &alert_only, &mut known),
        vec!["IWM kein Abo", "#756733 nur verzögert"]
    );
    assert!(track_quote_problems(&rows, &alert_only, &mut known).is_empty());
    // Veraltet oder wartend ändert nichts; frische Echtzeitkurse heben die
    // Meldung auf, ein neuer Ausfall meldet wieder.
    let waiting = vec![row("IWM", QuoteStatus::Waiting, false, false)];
    assert!(track_quote_problems(&waiting, &alert_only, &mut known).is_empty());
    assert_eq!(known.len(), 2);
    let live = vec![row("IWM", QuoteStatus::Live, false, false)];
    assert!(track_quote_problems(&live, &alert_only, &mut known).is_empty());
    assert_eq!(known, vec!["#756733"]);
    assert_eq!(
        track_quote_problems(&rows[1..2], &alert_only, &mut known),
        vec!["IWM kein Abo"]
    );
}

#[test]
fn option_quotes_only_for_options_of_shown_charts() {
    use kw_core::holdings::{Holding, HoldingKind, OptionTerms, Right};
    let option = |con_id: i64, underlying: Option<i64>| Holding {
        currency: "USD".into(),
        con_id,
        kind: HoldingKind::Option,
        symbol: "DEMO".into(),
        quantity: -1.0,
        avg_cost: 100.0,
        multiplier: 100.0,
        option: Some(OptionTerms {
            right: Right::Put,
            strike: 100.0,
            expiry: jiff::civil::date(2026, 12, 18),
        }),
        underlying,
        exchange: Some("SMART".into()),
        trading_class: Some("DEMO".into()),
    };
    let chart = |con_id: i64| kw_core::Instrument {
        con_id,
        kind: kw_core::InstrumentKind::Stock,
        symbol: "DEMO".into(),
        local_symbol: "DEMO".into(),
        exchange: "SMART".into(),
        primary_exchange: None,
        trading_class: "DEMO".into(),
        currency: "USD".into(),
        multiplier: None,
        min_tick: 0.01,
        time_zone: "US/Eastern".into(),
        contract_month: None,
        last_trade_date: None,
        liquid_hours: None,
        trading_hours: None,
    };
    let unreadable = Holding {
        option: None,
        ..option(5, Some(10))
    };
    let holdings = [
        option(1, Some(10)),
        option(2, Some(20)),
        option(3, Some(10)),
        // Ohne Basiswert gehört sie noch in keinen Chart.
        option(4, None),
        unreadable,
    ];
    let ids = |list: Vec<OptionListed>| list.into_iter().map(|l| l.con_id).collect::<Vec<_>>();
    let (a, b) = (chart(10), chart(20));
    // Nur Optionen, deren Basiswert ein offener Chart zeigt; ohne Charts
    // keine Abos.
    assert_eq!(ids(option_list(&holdings, &[&a], true)), [1, 3]);
    assert_eq!(ids(option_list(&holdings, &[&b, &a, &a], true)), [1, 2, 3]);
    assert!(option_list(&holdings, &[], true).is_empty());
    assert!(option_list(&holdings, &[&chart(30)], true).is_empty());
    // Schalter „Positionen“ aus: keine Abos, auch für gezeigte Charts;
    // wieder an, kommen sie zurück.
    assert!(option_list(&holdings, &[&b, &a], false).is_empty());
    assert_eq!(ids(option_list(&holdings, &[&b, &a], true)), [1, 2, 3]);
}

#[test]
fn switching_positions_off_hides_their_lines_and_option_parts_only() {
    use kw_core::holdings::{Holding, HoldingKind, OptionTerms, Right};
    use kw_core::{Bar, Instrument, InstrumentKind, LineKind, Navigator, OptionGreeks};

    // Live-Chart mit Worker gegen einen Port ohne TWS: Nur so hat die Zelle
    // Schlüssel für Alarme und Zeichnungen; Ereignisse gibt der Test selbst.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let hub = Arc::new(Hub::new(kw_ib::ib::Endpoint {
        host: "127.0.0.1".into(),
        port,
        client_id: 81,
    }));
    let spec = InstrumentSpec::parse("DEMO", None);
    let mut live = Live::new("DEMO", BarSize::D1, None).with_request(spec.clone(), None);
    let req = LiveRequest {
        spec,
        month: None,
        bar_size: BarSize::D1,
        extended_hours: false,
        continuous: false,
    };
    live.set_worker(Worker::start(hub, req, |_| true).unwrap());
    let instrument = Instrument {
        con_id: 1,
        kind: InstrumentKind::Stock,
        symbol: "DEMO".into(),
        local_symbol: "DEMO".into(),
        exchange: "SMART".into(),
        primary_exchange: None,
        trading_class: "DEMO".into(),
        currency: "USD".into(),
        multiplier: None,
        min_tick: 0.01,
        time_zone: "US/Eastern".into(),
        contract_month: None,
        last_trade_date: None,
        liquid_hours: None,
        trading_hours: None,
    };
    let mut chart = live.empty_chart();
    let mut nav = Navigator::new(chart.min_tick);
    live.apply(
        LiveEvent::Instrument(Box::new(instrument)),
        &mut chart,
        &mut nav,
    );
    // Tageskerzen bis heute (Börsenzeit wie `Pane::position_lines`).
    let zone = kw_core::tz::exchange_zone("US/Eastern").unwrap();
    let today = Timestamp::now().to_zoned_datetime(zone.clone()).date();
    let weekday = |d: jiff::civil::Date| d.weekday().to_monday_one_offset() <= 5;
    let mut days = Vec::new();
    let mut d = today;
    while days.len() < 60 {
        if weekday(d) {
            days.push(d);
        }
        d = d.yesterday().unwrap();
    }
    days.reverse();
    chart.bars = days
        .iter()
        .enumerate()
        .map(|(i, day)| {
            let p = 100.0 + 4.0 * (i as f64 / 6.0).sin();
            Bar {
                time: day
                    .to_zoned_datetime(zone.clone())
                    .unwrap()
                    .timestamp()
                    .as_second(),
                open: p - 0.5,
                high: p + 1.5,
                low: p - 1.5,
                close: p + 0.5,
                volume: 1.0e6,
            }
        })
        .collect();
    let last = chart.bars.last().unwrap().close;
    let pane = Pane::new(1, chart, Some(live), METRICS);
    assert_eq!(pane.alert_key().as_deref(), Some("DEMO"));

    // Ein verkaufter Put mit einem Verfall in rund zwei Wochen: Linie mit
    // Kennzahlen, erwartete Bewegung, Verfallsmarke und Profil.
    let mut expiry = today.checked_add(jiff::Span::new().days(12)).unwrap();
    while !weekday(expiry) {
        expiry = expiry.tomorrow().unwrap();
    }
    let put = Holding {
        currency: "USD".into(),
        con_id: 11,
        kind: HoldingKind::Option,
        symbol: "DEMO".into(),
        quantity: -2.0,
        avg_cost: 150.0,
        multiplier: 100.0,
        option: Some(OptionTerms {
            right: Right::Put,
            strike: (last * 0.95).round(),
            expiry,
        }),
        underlying: Some(1),
        exchange: Some("SMART".into()),
        trading_class: Some("DEMO".into()),
    };
    let greek = OptionGreeks {
        con_id: 11,
        implied_vol: Some(0.25),
        delta: Some(-0.2),
        bid: Some(1.2),
        ask: Some(1.4),
        ..OptionGreeks::default()
    };
    let portfolio = Portfolio {
        holdings: vec![put],
        greeks: [(11, greek)].into_iter().collect(),
    };
    let mut alerts = AlertStore::default();
    alerts.add_price_alert(
        "DEMO",
        last + 3.0,
        AlertCondition::Crossing,
        false,
        String::new(),
    );
    let mut drawings = DrawingStore::default();
    drawings
        .add(
            "DEMO",
            DrawingShape::HorizontalLine { price: last - 2.0 },
            DrawingColor::Blue,
            LineStyle::Solid,
            StrokeWidth::default(),
        )
        .unwrap();

    let on = Settings {
        key_levels: true,
        ..Settings::default()
    };
    let off = Settings {
        positions: false,
        ..on
    };
    let now = Timestamp::now().as_second();
    let lines = |portfolio: &Portfolio, settings: Settings| {
        redraw::pane_lines(&pane, portfolio, &alerts, &drawings, settings, false, now)
    };
    let kinds = |l: &[kw_core::PriceLine]| l.iter().map(|l| l.kind).collect::<Vec<_>>();
    let (with, with_options) = lines(&portfolio, on);
    assert!(kinds(&with).contains(&LineKind::ShortPut), "{with:?}");
    assert!(kinds(&with).contains(&LineKind::ExpectedMove), "{with:?}");
    let with_options = with_options.expect("Teile der Optionen");
    assert_eq!(with_options.expiries.len(), 1);
    assert!(!with_options.legs.is_empty(), "Auszahlungsprofil");
    // Aus: nur Levels und Alarme, wie ganz ohne Positionen.
    let (without, without_options) = lines(&portfolio, off);
    assert!(without_options.is_none());
    assert!(
        without
            .iter()
            .all(|l| matches!(l.kind, LineKind::KeyLevel | LineKind::Alert)),
        "{without:?}"
    );
    assert!(kinds(&without).contains(&LineKind::Alert));
    assert!(kinds(&without).contains(&LineKind::KeyLevel));
    assert_eq!((without.clone(), None), lines(&Portfolio::default(), on));
    // An bleiben Levels und Alarme dieselben.
    assert_eq!(
        with.iter()
            .filter(|l| matches!(l.kind, LineKind::KeyLevel | LineKind::Alert))
            .collect::<Vec<_>>(),
        without.iter().collect::<Vec<_>>()
    );
    // Auch im Raster fehlen sie.
    let (grid, grid_options) =
        redraw::pane_lines(&pane, &portfolio, &alerts, &drawings, off, true, now);
    assert!(grid_options.is_none());
    assert!(
        grid.iter()
            .all(|l| matches!(l.kind, LineKind::KeyLevel | LineKind::Alert))
    );

    // Jahreseröffnung: nur mit dem Indikator, auch ohne die Kursmarken, und nur
    // für den Kontrakt, den die Zelle zeigt; die neueste über den ganzen
    // Chart, ältere als Stücke.
    let mut pane = pane;
    let yo = |year, open| kw_core::YearOpen {
        year,
        time: 0,
        open,
    };
    let years = |con_id| crate::pane::PaneYears {
        con_id,
        revision: 0,
        checked_at: 0,
        opens: vec![yo(2025, 91.5), yo(2026, 97.25)],
    };
    pane.year_opens = Some(years(1));
    let year_lines = |pane: &Pane, settings: Settings| {
        let (l, _) = redraw::pane_lines(
            pane,
            &Portfolio::default(),
            &alerts,
            &drawings,
            settings,
            true,
            now,
        );
        l.into_iter()
            .filter(|l| l.text.starts_with("YO "))
            .collect::<Vec<_>>()
    };
    assert!(year_lines(&pane, on).is_empty());
    assert!(pane.year_open_pieces().is_empty());
    pane.set_indicators(&[kw_core::Indicator::Volume, kw_core::Indicator::YearlyOpen]);
    let no_levels = Settings {
        key_levels: false,
        ..on
    };
    let lines = year_lines(&pane, no_levels);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        (
            lines[0].price,
            lines[0].text.as_str(),
            lines[0].kind,
            lines[0].dashed
        ),
        (97.25, "YO 2026", LineKind::KeyLevel, false)
    );
    assert_eq!(pane.year_open_pieces(), [yo(2025, 91.5)]);
    assert_eq!(pane.year_open_target().map(|(i, _)| i.con_id), Some(1));
    pane.year_opens = Some(years(2));
    assert!(year_lines(&pane, on).is_empty(), "anderer Kontrakt");
    assert!(pane.year_open_pieces().is_empty());
    pane.year_opens = None;
    pane.set_indicators(&[kw_core::Indicator::Volume]);

    // In der Szene: aus gleicht dem Bild ohne Positionen; Zeichnung, Alarm
    // und Levels stehen in beiden.
    let mut w = ChartWindow::new(303, pane, None);
    let area = PlotRect {
        x0: 0,
        y0: 0,
        width: 1000,
        height: 600,
    };
    let cells = vec![area];
    // Platz rechts für den Verfall in zwei Wochen.
    let _ = w.panes[0].view(area, 1.0);
    let p0 = &mut w.panes[0];
    assert!(p0.nav.pan_px(&p0.chart.bars, -300.0));
    let scene = |w: &mut ChartWindow, portfolio: &Portfolio, settings: Settings| {
        let (lines, options) = redraw::pane_lines(
            &w.panes[0],
            portfolio,
            &alerts,
            &drawings,
            settings,
            false,
            now,
        );
        let extras = [Extras {
            lines,
            options,
            drawings: Some(PaneDrawings {
                bar_seconds: BarSize::D1.seconds(),
                drawings: drawings.get("DEMO").to_vec(),
                ..PaneDrawings::default()
            }),
            show_last_price: true,
            ..Extras::default()
        }];
        pane::compose(&mut w.panes, &cells, area, 0, 1.0, &extras).0
    };
    let shown = scene(&mut w, &portfolio, on);
    let hidden = scene(&mut w, &portfolio, off);
    let none = scene(&mut w, &Portfolio::default(), on);
    assert_ne!(shown, hidden);
    assert_eq!(hidden, none);
    let styled = |s: &kw_core::Scene, kind: LineKind| {
        s.all_labels().any(|l| l.style == TextStyle::Line(kind))
    };
    for kind in [LineKind::ShortPut, LineKind::ExpectedMove] {
        assert!(styled(&shown, kind), "{kind:?} an");
        assert!(!styled(&hidden, kind), "{kind:?} aus");
    }
    for kind in [LineKind::Alert, LineKind::KeyLevel] {
        assert!(styled(&shown, kind) && styled(&hidden, kind), "{kind:?}");
    }
    let expiry_mark = |s: &kw_core::Scene| s.all_labels().any(|l| l.text.starts_with("Verfall "));
    assert!(expiry_mark(&shown));
    assert!(!expiry_mark(&hidden));
    assert!(shown.fills.len() > hidden.fills.len(), "Auszahlungsprofil");
    // Die Zeichnung steht auch bei aus im Bild.
    let bare = {
        let (lines, options) =
            redraw::pane_lines(&w.panes[0], &portfolio, &alerts, &drawings, off, false, now);
        let extras = [Extras {
            lines,
            options,
            show_last_price: true,
            ..Extras::default()
        }];
        pane::compose(&mut w.panes, &cells, area, 0, 1.0, &extras).0
    };
    assert_ne!(hidden.strokes, bare.strokes, "Zeichnung bleibt");
}

#[test]
fn the_continuous_switch_belongs_to_a_futures_cell_restarts_it_and_is_saved() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let hub = Arc::new(Hub::new(kw_ib::ib::Endpoint {
        host: "127.0.0.1".into(),
        port,
        client_id: 81,
    }));
    let mk_pane = |id: u64, sym: &str| {
        let spec = InstrumentSpec::parse(sym, None);
        let kept = ChartSpec {
            symbol: sym.into(),
            exchange: None,
            bar_size: BarSize::M5,
        };
        let mut live = Live::new(sym, BarSize::M5, None)
            .with_request(spec.clone(), None)
            .with_kept(Some(kept));
        let req = LiveRequest {
            spec,
            month: None,
            bar_size: BarSize::M5,
            extended_hours: false,
            continuous: false,
        };
        live.set_worker(Worker::start(hub.clone(), req, |_| true).unwrap());
        let chart = live.empty_chart();
        Pane::new(id, chart, Some(live), METRICS)
    };
    let mut w = ChartWindow::new(302, mk_pane(1, "SPY"), None);
    w.panes.push(mk_pane(2, "ES"));
    w.grid = Grid::new(2, 1).unwrap();
    // Die Aktie hat ETH, keinen Schalter „fortl.“.
    assert_eq!(w.topbar_state("SPY", false).continuous, None);
    assert!(!w.set_continuous(0, true));
    w.active = 1;
    assert_eq!(w.topbar_state("ES", false).continuous, Some(false));
    let seq = w.switch_seq;
    assert!(w.set_continuous(1, true));
    assert!(w.switch_seq > seq, "die Zelle lädt neu");
    assert!(!w.set_continuous(1, true), "schon an");
    assert_eq!(w.topbar_state("ES", false).continuous, Some(true));
    assert_eq!(w.current().display_name(), "ES fortl.");
    // Gespeichert wird der Modus, mit dem die Zelle geladen hat, wie ihr
    // Chart ([`Live::kept`], Codex R3): erst mit dem Snapshot.
    assert!(w.saved().unwrap().continuous_panes.is_empty());
    let load = |w: &mut ChartWindow| {
        use kw_core::{Bar, Span};
        use kw_ib::worker::LiveEvent;
        let generation = w.panes[1].live.as_ref().unwrap().generation();
        let id = w.panes[1].id;
        w.live_event(1, id, LiveEvent::Switched { generation });
        let bar = Bar {
            time: 1_800_000_000,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        };
        w.live_event(
            1,
            id,
            LiveEvent::Snapshot {
                session: 1,
                span: Span {
                    from: bar.time,
                    to: bar.time + 300,
                },
                bars: vec![bar],
                rejected: 0,
                epoch: 0,
            },
        )
    };
    assert!(load(&mut w), "neu zu speichern");
    assert_eq!(w.saved().unwrap().continuous_panes, vec![1]);
    // Kerzengröße behält ihn.
    w.switch_size(1, BarSize::H1);
    assert_eq!(w.saved().unwrap().continuous_panes, vec![1]);
    // Ein Ticker, der (noch) nicht lädt: gespeichert bleibt ES
    // fortlaufend, nicht der Modus der neuen Anfrage.
    w.switch_pane(1, Wish::Symbol("QQQ".into()));
    assert_eq!(w.topbar_state("QQQ", false).continuous, None);
    let saved = w.saved().unwrap();
    assert_eq!(saved.cells[0].as_ref().unwrap().symbol, "ES");
    assert_eq!(saved.continuous_panes, vec![1]);
    // Lädt die Aktie, gilt sie, ohne den Schalter.
    load(&mut w);
    let saved = w.saved().unwrap();
    assert_eq!(saved.cells[0].as_ref().unwrap().symbol, "QQQ");
    assert!(saved.continuous_panes.is_empty());
}

#[test]
fn alerts_take_a_base_only_from_a_bar_of_the_current_contract() {
    // Codex R3: Endet der Snapshot einer fortlaufenden Reihe in Historie
    // (der aktuelle Kontrakt hat noch keine Kerze), gilt keine Basis; die
    // erste eigene Kerze setzt sie.
    use super::handler::{ChartAlert, chart_alert};
    use kw_core::{Bar, Navigator, Span};
    use kw_ib::cache::SeriesKey;
    use kw_ib::live::Status;
    use kw_ib::worker::LiveEvent;
    let bar = |time, close| Bar {
        time,
        open: close,
        high: close + 1.0,
        low: close - 1.0,
        close,
        volume: 1.0,
    };
    let own_from = 1_800_000_000;
    let snapshot = |bars: Vec<Bar>| LiveEvent::Snapshot {
        session: 1,
        span: Span {
            from: bars[0].time,
            to: own_from,
        },
        bars,
        rejected: 0,
        epoch: 0,
    };
    let run = |continuous: bool| {
        let mut live = Live::new("ES", BarSize::M5, None)
            .with_request(InstrumentSpec::parse("ES", None), None)
            .with_continuous(continuous);
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Series {
                key: SeriesKey {
                    con_id: 7,
                    bar_size: BarSize::M5,
                    hours: kw_ib::cache::SeriesHours::Full,
                    continuous,
                },
                own_from: continuous.then_some(own_from),
            },
            &mut chart,
            &mut nav,
        );
        let mut steps = Vec::new();
        let history: Vec<Bar> = (1..=20)
            .rev()
            .map(|i| bar(own_from - 300 * i, 10.0))
            .collect();
        live.apply(snapshot(history), &mut chart, &mut nav);
        steps.push(chart_alert(&live, false, Some(1), false, None));
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        steps.push(chart_alert(&live, false, None, true, None));
        live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(own_from, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        steps.push(chart_alert(&live, false, None, false, Some(1)));
        steps.push(chart_alert(&live, false, None, false, Some(2)));
        steps.push(chart_alert(&live, true, None, false, None));
        steps
    };
    use ChartAlert::*;
    assert_eq!(run(false), [Reset, Seed, Evaluate, Keep, Clear]);
    assert_eq!(run(true), [Clear, Keep, Evaluate, Keep, Clear]);
}

#[test]
fn history_loads_in_turn_without_panning_and_stops_at_the_first_available_bar() {
    use kw_core::{Bar, Instrument, InstrumentKind, Span};
    use kw_ib::backfill::{OlderOutcome, OlderRequest};
    let bar = |time| Bar {
        time,
        open: 10.0,
        high: 12.0,
        low: 10.0,
        close: 11.0,
        volume: 5.0,
    };
    let start = 1_451_883_600; // 04.01.2016, Mitternacht in New York
    let pane = |id, size: BarSize, kind| {
        let live = Live::new("TEST", size, None);
        let mut p = Pane::new(id, live.empty_chart(), Some(live), METRICS);
        p.live_event(LiveEvent::Instrument(Box::new(Instrument {
            con_id: 1,
            kind,
            symbol: "TEST".into(),
            local_symbol: "TEST".into(),
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: "TEST".into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        })));
        let step = size.seconds();
        let bars = (1..=500).map(|i| bar(start + i * step)).collect();
        p.live_event(LiveEvent::Snapshot {
            session: 1,
            span: Span {
                from: start + step,
                to: start + 500 * step,
            },
            bars,
            rejected: 0,
            epoch: 0,
        });
        p.live_event(LiveEvent::Status(LiveStatus::Live));
        p.nav.layout(
            &p.chart.bars,
            PlotRect {
                x0: 0,
                y0: 0,
                width: 800,
                height: 400,
            },
            1.0,
        );
        assert!(!p.nav.near_start(&p.chart.bars));
        p
    };
    let now = Instant::now();
    let mut panes = [
        pane(1, BarSize::D1, InstrumentKind::Stock),
        pane(2, BarSize::W1, InstrumentKind::Index),
        pane(3, BarSize::M1, InstrumentKind::Stock),
        pane(4, BarSize::D1, InstrumentKind::Future),
    ];
    let answer = |r: OlderRequest, outcome| OlderBars {
        chart: r.chart,
        generation: r.generation,
        con_id: r.instrument.con_id,
        before: r.before,
        outcome,
        rolls: Vec::new(),
        epoch: r.epoch,
        took: Duration::ZERO,
    };
    let mut after = None;
    let mut step = |panes: &mut [Pane], now| {
        let mut sent = None;
        let wake = schedule_history(panes.iter_mut(), &mut after, now, |r| sent = Some(r));
        (wake, sent)
    };
    let (wake, first) = step(&mut panes, now);
    assert!(first.is_none(), "Durchklicken abwarten");
    let due = wake.unwrap();
    let (next, first) = step(&mut panes, due);
    let first = first.unwrap();
    assert_eq!((first.chart, first.before), (1, start + 86400));
    assert!(step(&mut panes, due).1.is_none(), "gemeinsamer Takt");
    let (next, second) = step(&mut panes, next.unwrap());
    let second = second.unwrap();
    assert_eq!(second.chart, 2);
    assert_eq!(
        step(&mut panes, next.unwrap()),
        (None, None),
        "beide laufen"
    );
    let shown =
        |p: &Pane| p.chart.bars[p.nav.view().unwrap().drawn_range(p.chart.bars.len())].to_vec();
    let before = shown(&panes[0]);
    panes[0].older(answer(first, OlderOutcome::Bars(vec![bar(start)])));
    assert_eq!(shown(&panes[0]), before);
    panes[1].older(answer(second, OlderOutcome::End));
    let (_, last) = step(&mut panes, next.unwrap() + Duration::from_secs(2));
    let last = last.unwrap();
    assert_eq!((last.chart, last.before), (1, start));
    assert!(panes[0].older(answer(last, OlderOutcome::End)).frame);
    assert_eq!(
        step(&mut panes, next.unwrap() + Duration::from_secs(60)),
        (None, None)
    );
    let p = &mut panes[0];
    let l = p.live.as_ref().unwrap();
    assert!(l.history_hint(&p.chart, &p.nav).is_none());
    p.nav.pan_px(&p.chart.bars, 100000.0);
    assert_eq!(
        l.history_hint(&p.chart, &p.nav).as_deref(),
        Some("TWS ab 04.01.2016")
    );
}
