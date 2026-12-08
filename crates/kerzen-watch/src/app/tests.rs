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
    assert_eq!(shortcut_for(&key("q"), true, ctrl, false), None);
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
