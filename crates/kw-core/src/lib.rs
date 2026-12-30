//! Reiner Kern von kerzen-watch.
//!
//! Hier liegt alles, was ohne Grafikkarte und ohne TWS testbar sein muss:
//! Kerzen und ihre Prüfregeln, Instrumente, Handelszeitpläne und -zeiten, die
//! Ansicht mit der Kerzenform in physischen Pixeln, Verschieben und Zoomen
//! ([`nav`]), Achsen und Fadenkreuz ([`chart`]), die Live-Zusammenführung
//! ([`live`]), die Aufteilung eines Fensters in mehrere Charts
//! ([`raster`]), Optionen im Chart des Basiswerts ([`option_view`]) und
//! das gemeinsame JSON-Schema der Testdateien. Kein Modul hier darf Ein-
//! oder Ausgabe machen, außer den ausdrücklich benannten Lese- und
//! Schreibhilfen für Testdateien in [`fixture`].

pub mod alerts;
pub mod bar;
pub mod bar_clock;
pub mod cache;
pub mod chart;
pub mod context_menu;
pub mod continuous;
pub mod crosshair;
pub mod decimal;
pub mod drawings;
mod exact;
pub mod fixture;
pub mod formula;
pub mod geometry;
pub mod holdings;
pub mod hours;
pub mod indicator_menu;
pub mod indicators;
pub mod instrument;
pub mod levels;
pub mod live;
pub mod nav;
pub mod option_view;
pub mod price_axis;
pub mod price_format;
pub mod price_lines;
pub mod raster;
pub mod roll_view;
pub mod schedule;
pub mod settings;
pub mod sidebar;
pub mod studies;
pub mod text;
pub mod time_axis;
pub mod toolbar;
pub mod toolrail;
pub mod topbar;
pub mod tz;
pub mod ui;
pub mod view;
pub mod volume_profile;
pub mod weekend;

// Darstellung der Reihe (Charttypen) und ihr Menü.
pub mod chart_style;
pub mod chart_style_menu;

pub use alerts::{
    Alert, AlertCondition, AlertGeom, AlertTarget, AlertToastHit, AlertToastLayout, TriggeredAlert,
    alert_lines, alert_toast_scene, evaluate_alerts, extended_right, line_ended,
    resolve_target_price, supports_drawing_alert,
};
pub use bar::{Bar, BarError, BarSize, Change, Series, SeriesError};
pub use bar_clock::BarClock;
pub use cache::{CachedSeries, Fetch, Lookback};
pub use chart::{
    AutoButton, BarContext, ChartLayout, Decor, JumpButton, LastPrice, LogButton, ScaleButtons,
    SyncPoint, bar_countdown, bar_countdown_session, bar_end_time, chart_scene,
    countdown_min_chars, sync_column, sync_column_at,
};
pub use context_menu::{ContextAction, ContextEntry, ContextMenuLayout, context_menu_scene};
pub use continuous::{ContractTag, RollMark, RollRule};
pub use decimal::Tick;
pub use drawings::{
    Anchor as DrawAnchor, DrawTool, Drawing, DrawingBarHit, DrawingBarLayout, DrawingDrag,
    DrawingHit, DrawingLayer, DrawingShape, HandleKind, LineStyle, MeasureOverlay, StrokeWidth,
    drawing_bar_scene,
};
pub use fixture::{Fixture, FixtureError, SCHEMA_VERSION};
pub use formula::{
    Formula, FormulaError, FormulaSymbol, MAX_FORMULA_SYMBOLS, PartBars, change_between, combine,
    formula_tick, value_tick,
};
pub use geometry::{
    Column, Direction, DrawingColor, Face, Fill, Hint, Ink, Label, Overlay, Part, Rect, Scene,
    Stroke, Target, TargetTag, TextStyle,
};
pub use holdings::{DepotKey, DepotTarget, Holding, HoldingKind, OptionTerms, Right};
pub use hours::{MarketHours, MarketStatus};
pub use indicator_menu::{IndicatorMenuLayout, indicator_menu_scene};
pub use indicators::yearly_open::{
    YearOpen, first_bar, split_newest, year_of, year_open_line, year_span, year_start,
};
pub use indicators::{Indicator, IndicatorSet, Output, Place, SessionRule};
pub use instrument::{Instrument, InstrumentKind};
pub use levels::{key_levels, next_session_start, session_break_times};
pub use live::{Edit, LiveSeries, Refused, Span};
pub use nav::{Input, Navigator, Pointer, ViewMark};
pub use option_view::{
    ExpectedMove, OptionDecor, OptionGreeks, OptionOverlay, affects_chart, drawn_changes,
    expected_move, expected_move_lines, expiry_index, expiry_index_closing, option_decor,
    option_overlay, payoff_at_expiry, position_pnl, sigma_distance,
};
pub use price_format::PriceFormat;
pub use price_lines::{LineKind, PriceLine, plain_lines};
pub use raster::Grid;
pub use schedule::{Session, TradingSchedule};
pub use settings::{Settings, SettingsHit, SettingsLayout, Theme, settings_scene};
pub use sidebar::{
    SidebarEntry, SidebarHeader, SidebarLayout, SidebarRow, add_mark_scene, menu_mark_scene,
    sidebar_scene, sidebar_scene_hover, sidebar_width_logical,
};
pub use text::TextMetrics;
pub use time_axis::TimeIndex;
pub use toolbar::{RasterField, ToolbarHit, ToolbarLayout, toolbar_scene};
pub use toolrail::{
    RailHit, RailState, ToolRailLayout, TooltipSide, split_shortcut, toolrail_scene,
    toolrail_width_logical, tooltip_scene,
};
pub use topbar::{
    ETH_LABEL, GridSync, LAYOUT_PRESETS, LayoutPopoverHit, LayoutPopoverLayout,
    SearchDropdownLayout, TopBarHit, TopBarLayout, TopBarState, layout_popover_scene,
    search_dropdown_scene, topbar_height_logical, topbar_scene,
};
pub use view::{PlotRect, Viewport};
pub use weekend::{Anchor, MarketMatch, MatchKind, WeekendWindow};

pub use chart::chart_scene_styled;
pub use chart_style::{ChartStyle, SeriesLook, heikin_ashi, update_heikin_ashi};
pub use chart_style_menu::{ChartStyleMenuHit, ChartStyleMenuLayout, chart_style_menu_scene};
