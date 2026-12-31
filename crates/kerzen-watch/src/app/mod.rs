//! Lebenszyklus nach winit 0.30 und wgpu 30 (Plan S2.3).
//!
//! - Fenster und Oberfläche entstehen bei `Resumed`; danach wird das erste
//!   Bild angefordert.
//! - Gezeichnet wird nur bei `RedrawRequested`, auch nach Invalidierung
//!   durch das System. Ein neues Bild verlangen Start, Größenänderung,
//!   Skalierungswechsel, Sichtbarkeit, jede Wiederherstellung der
//!   Oberfläche und jede Eingabe, die die Ansicht ändert (Plan S3); andere
//!   Ereignisse fordern nur an, solange ein Bild aussteht
//!   ([`crate::frame`]). Sonst bleibt die Schleife still
//!   (`ControlFlow::Wait`).
//! - Die Ansicht lebt im [`Navigator`], unabhängig von Fenster und
//!   Oberfläche; jedes Bild holt sie mit der aktuellen Größe und Skalierung.
//! - Achsen und Fadenkreuz (Plan S4): Das Fenster teilt sich in Fläche,
//!   Preisachse rechts und Zeitachse unten ([`kw_core::ChartLayout`]). Eine
//!   Mausbewegung fordert nur dann ein Bild an, wenn das Fadenkreuz eine
//!   andere Spalte oder Zeile trifft oder verschwindet; der Vergleich kostet
//!   zwei Binärsuchen ([`crosshair::cross_key`]). Das Fenster hat eine
//!   Mindestgröße, ab der jeder Text des Fadenkreuzes ganz zu sehen ist.
//! - Ist die Fläche leer (Fenster kleiner als die Achsen), bleibt die
//!   Ansicht unverändert, und das Bild ist leer (Codex S4 R1).
//! - Unter der Mindestgröße (nur von außen erzwingbar, etwa mit
//!   `SetWindowPos`) entfällt das Fadenkreuz; Kerzen und Achsen bleiben.
//!   So überdeckt kein Kasten einen anderen.
//! - Live (Plan S5): Ereignisse des Workers kommen als [`UserEvent::Live`]
//!   und gehen durch [`Live::apply`]; danach Achsen und Mindestgröße neu,
//!   der Zustand in den Titel und, außer bei „live“, ins Bild. Schließen
//!   beendet den Worker, ohne zu warten.
//! - Tastatur im Live-Chart ([`crate::entry`]): Symbol oder Kerzengröße
//!   tippen, Enter wechselt, Escape bricht ab. Die Eingabe steht im Bild
//!   statt des Zustands. Mit Befehls-, Steuerungs- oder Wahltaste zählt
//!   kein Tastendruck (Menükürzel wie Befehl + Q).
//! - Mehrere Charts: Jedes Fenster hat seine Charts, seine Grafik und je
//!   Chart einen Live-Worker ([`ChartWindow`]); die Worker teilen sich
//!   eine TWS-Verbindung ([`kw_ib::hub::Hub`]). Befehl + N (Windows Strg +
//!   N) öffnet ein neues Fenster mit demselben Chart, leicht versetzt;
//!   Befehl + W bzw. Strg + W schließt eines. Das letzte Fenster beendet das
//!   Programm. Gespeichert werden alle Fenster mit Lage und Größe
//!   ([`crate::zuletzt`]): bei jedem neu geladenen Chart, beim Öffnen und
//!   Schließen eines Fensters und am Ende.
//! - Watchlist ([`crate::watchlist`]): eine Leiste rechts in jedem
//!   Live-Fenster ([`kw_core::sidebar`]); der Chart wird um sie schmaler.
//!   Klick auf eine Zeile oder ↑/↓ wechselt den Chart des Fensters, `+` und
//!   `-` nehmen ihn auf oder entfernen ihn, Befehl + L bzw. Strg + L blendet
//!   die Leiste aus. Ist das Fenster zu schmal für Chart und Leiste, fehlt
//!   die Leiste. Die Liste und ihre Kurse ([`kw_ib::quotes::QuoteWorker`])
//!   gehören der App und gelten für alle Fenster.
//! - Optionen im Chart: Der Thread der Positionen
//!   ([`kw_ib::positions::PositionWorker`]) meldet den Stand als
//!   [`UserEvent::Holdings`]; jedes Bild zeichnet die Positionen seines
//!   Charts ([`kw_core::holdings::position_lines`]) und die eigenen Linien
//!   des Symbols ([`crate::lines`]). Alt + Klick in die Fläche setzt oder
//!   entfernt eine eigene Linie, Ziehen verschiebt sie, Entf oder die
//!   Rücktaste entfernt die Linie unter der Maus. Die Maus zeigt über einer
//!   eigenen Linie einen senkrechten Doppelpfeil. Positionen, Linien und
//!   die Markierung in der Watchlist gelten für alle Fenster.
//! - Raster (Paket 3): Ein Fenster zeigt bis zu 4 × 4 Charts
//!   ([`crate::pane`], [`kw_core::raster`]). Jede Zelle hat Navigator,
//!   Achsen, Leiste und Worker wie früher ein Fenster; Eingaben verteilt
//!   [`ChartWindow::route`]. Watchlist, Tastatur und Titel gelten der
//!   aktiven Zelle, ein Klick macht eine Zelle aktiv. Das Raster wählt das
//!   Feld am Ende der Leiste der ersten Zelle oder eine Eingabe wie `2x2`
//!   ([`App::set_grid`]); höchstens [`MAX_CHARTS`] Charts über alle Fenster.
//! - Scheitert das Vorbereiten des Texts, gilt das Fadenkreuz als nicht
//!   gezeichnet, und es folgen höchstens [`TEXT_RETRIES`] weitere Bilder.
//! - Größe 0 × 0 wird übersprungen: keine Konfiguration, kein Bild.
//! - Jede Konfiguration läuft geprüft ([`gpu::configure_surface`]); eine
//!   Textur wird nur von einer erfolgreich konfigurierten Oberfläche geholt.
//! - Instanz, Adapter, Gerät und Warteschlange entstehen mit dem ersten
//!   Fenster und gelten für alle weiteren ([`Gpu`], Funktion „Leistung“);
//!   jedes Fenster hat nur seine Oberfläche und seinen Renderer. Kann der
//!   Adapter die Oberfläche eines Fensters nicht bedienen, bekommt dieses
//!   eine eigene Grafik. Die Textmaße misst die App einmal.
//! - Fehler des Geräts landen im Log statt im Abbruch
//!   (`on_uncaptured_error`, vor dem ersten Bild gesetzt). Ein verlorenes
//!   Gerät beendet das Programm mit klarer Meldung. wgpu meldet den Verlust
//!   nur über den Rückruf, nicht über die Fehlerbereiche der Konfiguration;
//!   der Rückruf setzt deshalb sofort eine Marke, die vor jedem Holen einer
//!   Textur geprüft wird.
//!
//! Gliederung: hier die App ([`App`]) mit Watchlist, Threads und Fenstern;
//! das Fenster selbst in `window` (Leisten, Raster, Weiterreichen, Wechsel),
//! `events` (Ereignisse des Fensters), `keys` (Tastatur und Kürzel),
//! `draw_tools` (Zeichentools), `redraw` (ein Bild), `gfx` (Gerät und
//! Oberfläche) und `handler` (Ereignisschleife).

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::Formula;
use kw_core::alerts::{AlertTarget, extended_right, line_ended};
use kw_core::chart::MIN_WINDOW_LOGICAL;
use kw_core::drawings::{anchor_at, apply_drag, channel_offset_at, constrain_anchor, hit_test};
use kw_core::holdings::{belongs_to, depot_incomplete, depot_targets, held_symbols};
use kw_core::indicator_menu::{Effect as LibraryEffect, Favorites, Hit as LibraryHit, Library};
use kw_core::indicators::{self, Indicator};
use kw_core::price_lines::snap;
use kw_core::raster::{self, Grid};
use kw_core::sidebar::sidebar_width_logical;
use kw_core::weekend::{anchor_time_of, weekend_window};
use kw_core::{
    AlertCondition, AlertGeom, AlertToastHit, AlertToastLayout, BarSize, ContextAction,
    ContextEntry, ContextMenuLayout, DrawAnchor, DrawTool, Drawing, DrawingBarHit,
    DrawingBarLayout, DrawingColor, DrawingDrag, DrawingHit, DrawingShape, GridSync, HandleKind,
    Holding, Input, LayoutPopoverHit, LayoutPopoverLayout, LineStyle, MeasureOverlay, PlotRect,
    Pointer, RailHit, RailState, SearchDropdownLayout, Settings, SettingsHit, SettingsLayout,
    SidebarLayout, StrokeWidth, TargetTag, TextMetrics, TextStyle, Theme, Tick, ToolRailLayout,
    TooltipSide, TopBarHit, TopBarLayout, TopBarState, TriggeredAlert, add_mark_scene,
    alert_toast_scene, context_menu_scene, drawing_bar_scene, layout_popover_scene,
    search_dropdown_scene, sidebar_scene_hover, supports_drawing_alert, toolrail_scene,
    toolrail_width_logical, tooltip_scene, topbar_height_logical, topbar_scene,
};
use kw_core::{ChartStyle, ChartStyleMenuHit, ChartStyleMenuLayout, chart_style_menu_scene};
use kw_core::{
    IndicatorMenuLayout, OptionGreeks, affects_chart, drawn_changes, indicator_menu_scene,
};
use kw_hl::worker::{ChartWatch, QuoteRef, QuoteWatch, WeekendEvent, WeekendWorker};
use kw_ib::backfill::{Backfill, OlderBars};
use kw_ib::greeks::{OptionListed, OptionQuote, OptionQuoteWorker};
use kw_ib::hub::Hub;
use kw_ib::live::Status as LiveStatus;
use kw_ib::positions::PositionWorker;
use kw_ib::prefetch::Prefetcher;
use kw_ib::quotes::{Listed, QuoteRow, QuoteStatus, QuoteWorker};
use kw_ib::search::{SearchResult, SearchWorker};
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker};
use kw_render::gpu::{self, Configured};
use kw_render::{Palette, Renderer, TARGET_FORMAT};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::alerts_store::{AlertStore, PriceSource};
use crate::chart::Chart;
use crate::drawings_store::DrawingStore;
use crate::entry::{Entry, INDICATOR_MARK, Wish, search_choices};
use crate::formula_chart::{FormulaChart, Starter};
use crate::frame::{Acquire, FramePolicy};
use crate::input;
use crate::live::{Live, spec_symbol};
use crate::notify;
use crate::pace::{self, AutoPan};
use crate::pane::{self, Extras, Pane, PaneDrawings, PaneYears};
use crate::timing;
use crate::watchlist::{self, GroupId, Item, Slot, Watchlist};
use crate::zuletzt::{
    ChartSpec, DEFAULT_SYMBOL, Frame, MAX_WINDOWS, Saved, Zuletzt, marked_formula,
};

mod alarms;
mod dashboard;
mod draw_tools;
mod events;
mod gfx;
mod handler;
mod keys;
mod library;
mod market;
#[cfg(target_os = "macos")]
mod mobile;
mod panel;
mod redraw;
mod research_panel;
#[cfg(test)]
mod tests;
mod window;

use draw_tools::{DraftState, tool_shortcut};
use gfx::{Gfx, Gpu, surface_config};
#[cfg(test)]
use keys::shortcut_for;
use keys::{Shortcut, shortcut};
use window::ChartWindow;

/// Ereignisse von außerhalb der Schleife.
#[derive(Debug)]
pub enum UserEvent {
    #[cfg(target_os = "macos")]
    Mobile(crate::mobile::server::Event),
    #[cfg(target_os = "macos")]
    MobileReady(Result<Box<crate::mobile::tailscale::Ready>, &'static str>),
    /// Das Grafikgerät ist verloren: das gemeinsame (`None`) oder das
    /// eigene des Fensters mit der Nummer `chart`.
    DeviceLost {
        chart: Option<u64>,
        reason: String,
    },
    /// Vom Worker des Live-Charts mit der Nummer `chart`.
    Live {
        chart: u64,
        event: LiveEvent,
    },
    /// Stand der Kurse der Watchlist.
    Quotes(Vec<QuoteRow>),
    /// Ältere Kerzen für ein Fenster (Funktion „Schneller“).
    Older(OlderBars),
    /// Stand der offenen Positionen (Funktion „Optionen im Chart“).
    Holdings(Vec<Holding>),
    /// Kennzahlen der Optionen im Depot (Funktion „Options-Vorteil“).
    OptionQuotes(Vec<OptionQuote>),
    /// Treffer der Tickersuche (Paket 2).
    Search(SearchResult),
    /// Wochenenddaten aus Hyperliquid (Charts und Watchlist).
    Weekend(WeekendEvent),
    /// Vorlader hat eine IB-Cache-Reihe (`!= 1W`) für `con_id` gespeichert
    /// oder am Wochenende aufgefrischt.
    Prefetched(i64),
    Market(kw_ib::prefetch::market::Update),
    /// Vorlader hat gezeigte Jahreseröffnungen geändert
    /// ([`kw_ib::year_open`]); die Zellen holen sie in
    /// [`App::sync_year_opens`].
    YearOpen,
}

/// Änderung der Watchlist oder der eigenen Linien aus einem Fenster; sie
/// gilt für alle.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ListAction {
    #[cfg(target_os = "macos")]
    Mobile,
    Add(Item),
    Remove(Item),
    /// Gruppe aktiv machen, neu, falls es sie nicht gibt (`#Name`).
    Group(String),
    /// Klick auf eine Überschrift der Leiste.
    Toggle(GroupId),
    /// Tickersuche nach dem getippten Text; ändert die Watchlist nicht.
    Search(String),
    /// Zeichnungen geändert: speichern (bei Live) und alle Fenster neu zeichnen.
    Drawings,
    /// Linie verlängert und Alarm daran angelegt: beides speichern.
    LineAlert,
    /// Raster des Fensters ändern (Paket 3); braucht die App für neue
    /// Worker, die Grenze und die Watchlist.
    Raster(Grid),
    /// Feld „alle“ umgeschaltet: `zuletzt.txt` neu schreiben.
    SameSize,
    /// Raster-Sync (Symbol oder Fadenkreuz) umgeschaltet: `zuletzt.txt` neu schreiben.
    GridSync,
    /// Logarithmische Preisskala einer Zelle umgeschaltet: `zuletzt.txt` neu schreiben.
    LogScale,
    /// Watchlist über die Kopfleiste ein-/ausgeblendet: `zuletzt.txt` neu schreiben.
    ToggleList,
    /// Farben im Menü der Einstellungen gewählt: gilt für alle Fenster.
    Theme(Theme),
    /// Wochenendhandel im Menü der Einstellungen umgeschaltet.
    Weekend(bool),
    /// Vor-/Nachbörse (`ETH`) für US-Aktien umgeschaltet.
    ExtendedHours(bool),
    /// Gitterlinien im Hintergrund umgeschaltet.
    Grid(bool),
    /// Sitzungsgrenzen (vertikale gestrichelte Linien) umgeschaltet.
    SessionBreaks(bool),
    /// Kursmarken von Vortag, Vorbörse und Nacht umgeschaltet.
    KeyLevels(bool),
    /// Positionslinien und Options-Teile im Chart umgeschaltet
    /// ([`App::set_positions`]).
    Positions(bool),
    /// Desktop-Ton und Benachrichtigung für Alarme umgeschaltet.
    AlertSound(bool),
    /// Alarme geändert: speichern (bei Live) und alle Fenster neu zeichnen.
    AlertsChanged,
    /// In-App-Alarm-Toast schließen.
    DismissToast,
    /// Klick auf den Alarm-Toast: Symbol im Fenster öffnen und Toast schließen.
    FocusToast(String),
    /// Auswahl der Indikatoren einer Zelle geändert: `zuletzt.txt` neu
    /// schreiben.
    Indicators,
    /// Bibliotheksfavoriten gelten für alle Fenster.
    IndicatorFavorites(Favorites),
    /// Darstellung einer Zelle geändert: `zuletzt.txt` neu schreiben.
    ChartStyle,
    /// Fortlaufende Futures-Reihe einer Zelle umgeschaltet: `zuletzt.txt`
    /// neu schreiben.
    Continuous,
}

/// Laufender In-App-Alarm-Toast.
#[derive(Debug, Clone)]
pub(super) struct ActiveToast {
    pub(super) symbol: String,
    pub(super) text: String,
    pub(super) extra_count: usize,
    pub(super) shown_at: Instant,
    /// Hinweis ([`App::notice`]) statt ausgelöstem Alarm.
    pub(super) notice: bool,
}

/// Höchstens so viele Hinweise warten hinter dem gezeigten Toast.
const MAX_QUEUED_NOTICES: usize = 4;

/// Anzeigedauer eines Alarm-Toasts, bevor er sich selbst ausblendet.
const TOAST_TTL: Duration = Duration::from_secs(12);

/// So oft (Sekunden) prüft eine Zelle, ob ihre Jahreseröffnungen noch
/// gelten ([`App::sync_year_opens`]).
const YEAR_OPENS_RECHECK: i64 = 60;

/// Versatz eines neuen Fensters gegen seine Vorlage, in logischen Punkten.
pub const CASCADE: f64 = 30.0;
/// Größe eines Fensters ohne gespeicherte Größe.
pub const DEFAULT_SIZE: (f64, f64) = (1200.0, 700.0);

/// Höchstens so viele Bilder folgen auf ein Bild ohne Text.
pub const TEXT_RETRIES: u32 = 3;

/// Höchstens so viele Charts über alle Fenster (Paket 3 „Raster“): IB
/// erlaubt 50 offene Historienabfragen; der Rest bleibt für Vorladen und
/// Nachladen. Gleiche Reihen teilen ohnehin einen Stream.
pub const MAX_CHARTS: usize = 32;

/// Platz einer Trennlinie in logischen Punkten für die Mindestgröße; die
/// Linie selbst ist gerundet `scale` physische Pixel breit
/// ([`raster::separator_px`]), höchstens also 1,5 logische.
const SEP_LOGICAL: f64 = 2.0;

/// Mindest-Ziehweg in logischen Pixeln, ab dem Loslassen einen 2-Punkt-Entwurf
/// direkt abschließt (unterstützt sowohl Klick-Klick als auch Ziehen-Loslassen).
const DRAG_DRAW_THRESHOLD_LOGICAL: f64 = 6.0;

/// Zeitfenster und Abstand für einen Doppelklick auf die Preisachse.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(400);
const DOUBLE_CLICK_DIST_LOGICAL: f64 = 6.0;

fn within_double_click_dist(a: (f64, f64), b: (f64, f64), scale: f64) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= DOUBLE_CLICK_DIST_LOGICAL * scale
}

/// Gemeinsames aller Live-Fenster.
pub struct LiveSetup {
    /// Die eine TWS-Verbindung.
    pub hub: Arc<Hub>,
    /// Adresse der TWS für `zuletzt.txt`.
    pub host: String,
    pub port: u16,
}

/// Lädt pro Takt höchstens einen Block für den am längsten wartenden
/// Einzelchart. Erst beim Senden auswählen, damit gewechselte und geschlossene
/// Charts nicht weiterladen. Für Formeln gilt weiter die Auswahl der Teile
/// mit dem spätesten Beginn beim Scrollen.
fn schedule_history<'a>(
    panes: impl Iterator<Item = &'a mut Pane>,
    after: &mut Option<Instant>,
    now: Instant,
    send: impl FnOnce(kw_ib::backfill::OlderRequest),
) -> Option<Instant> {
    let (at, id, live) = panes
        .filter_map(|p| {
            let live = p.live.as_mut()?;
            Some((live.auto_older_at()?, p.id, live))
        })
        .min_by_key(|&(at, _, _)| at)?;
    let due = at.max(after.unwrap_or(at));
    if now < due {
        return Some(due);
    }
    send(live.older_request(id, true)?);
    *after = Some(now + kw_ib::throttle::BACKGROUND_GAP);
    *after
}

/// Alle Fenster des Programms.
pub struct App {
    #[cfg(target_os = "macos")]
    mobile: mobile::Mobile,
    /// Gegen die Drosselung verdeckter Programme, solange Geräte oder
    /// Alarme auf den Mac warten ([`Self::mobile_tick`]).
    #[cfg(target_os = "macos")]
    no_nap: crate::nap::NoNap,
    windows: Vec<ChartWindow>,
    proxy: EventLoopProxy<UserEvent>,
    /// Ohne: Testdatei oder künstliche Reihe, nur ein Fenster.
    setup: Option<LiveSetup>,
    failure: Option<String>,
    /// Ergebnis von [`Self::close_live`], sobald es gelaufen ist.
    closed: Option<Result<(), String>>,
    /// Tagesbuch der Datenlinien; schreibt seinen Rest beim Schließen.
    pub journal: Option<crate::datenlinien::Journal>,
    /// Nächste Nummer für Fenster und Worker; geteilt mit dem
    /// [`Starter`] der Zellen, die Formeln anlegen.
    ids: Rc<std::cell::Cell<u64>>,
    started: bool,
    /// Watchlist aller Fenster.
    watchlist: Watchlist,
    /// Thread der Kurse; ohne Live-Verbindung und bei `--record` keiner.
    quotes: Option<QuoteWorker>,
    /// Vorladen der Watchlist (Funktion „Schneller“), mit den Kursen.
    prefetch: Option<Prefetcher>,
    /// Ältere Kerzen beim Verschieben nach links und im Hintergrund.
    backfill: Option<Backfill>,
    /// Gemeinsamer Mindestabstand der automatischen Abfragen aller Fenster.
    history_after: Option<Instant>,
    /// Zuletzt ans Vorladen gegebene Kerzengrößen der Fenster.
    prefetch_sizes: Vec<BarSize>,
    /// Kontrakte der Zellen mit Jahreseröffnung und ältestes Jahr ihrer
    /// Charts, zuletzt dem Vorlader gegeben ([`Self::sync_year_opens`]).
    year_open_targets: Vec<(i64, i16)>,
    /// Gemeinsame Grafik, ab dem ersten Fenster.
    gpu: Option<Rc<Gpu>>,
    /// Textmaße, einmal gemessen.
    metrics: TextMetrics,
    /// Zeichnungen aller Fenster samt Rückgängig-/Wiederholen-Verlauf.
    drawings: DrawingStore,
    /// Preis- und Linien-Alarme über alle Symbole (`alarme.json`).
    alerts: AlertStore,
    /// `true`, wenn Alarme geladen wurden und gespeichert/benachrichtigt werden
    /// dürfen (aktiv im Live-Betrieb ohne `--record`).
    persist_alerts: bool,
    /// Aktiver In-App-Alarm-Toast (blendet sich nach [`TOAST_TTL`] aus).
    toast: Option<ActiveToast>,
    /// Alarm-Meldungen für das System ([`App::send_notifications`]).
    outbox: notify::Outbox,
    /// Einstellungen aller Fenster ([`crate::einstellungen`]).
    settings: Settings,
    /// Offene Positionen und Kennzahlen ihrer Optionen, zuletzt gemeldet.
    portfolio: Portfolio,
    /// Thread der Positionen; wie die Kurse nicht bei `--record`.
    positions: Option<PositionWorker>,
    /// Thread der Kennzahlen der Optionen im Depot; nicht bei `--record`.
    option_quotes: Option<OptionQuoteWorker>,
    /// Zuletzt an [`App::option_quotes`] gegebene Liste
    /// ([`App::sync_option_quotes`]).
    option_listed: Vec<OptionListed>,
    /// Tickersuche (Paket 2); nicht beim Mitschnitt.
    search: Option<SearchWorker>,
    /// Wochenendhandel über Hyperliquid (HIP-3); nicht bei `--record`.
    weekend: Option<WeekendWorker>,
    /// Zuletzt an den Wochenend-Worker gemeldete Charts (vermeidet unnötige Nachrichten).
    weekend_charts: Vec<ChartWatch>,
    /// Zuletzt an den Wochenend-Worker gemeldete Watchlist-Referenzen.
    weekend_quotes: Vec<QuoteWatch>,
    /// Schlüssel der zuletzt an den Kurs-Thread gegebenen Liste
    /// ([`Self::quote_list`]); endet ein Abo, wird seine Alarm-Basis
    /// vergessen.
    quoted_keys: Vec<String>,
    /// Offene US-Charts brauchen vorbörslich auch ohne Watchlist ein Last-Abo.
    chart_quotes: Vec<Listed>,
    /// Symbole, die nur wegen eines Alarms ein Kursabo haben.
    alert_quote_keys: Vec<String>,
    /// Alarm-Symbole ohne Kursabo (über [`MAX_ALERT_QUOTES`]); ein neues
    /// zeigt einen Hinweis.
    uncovered_alerts: Vec<String>,
    /// Nur-Alarm-Symbole, deren Abo keine Echtzeitkurse liefert (schon
    /// gemeldet).
    alert_quote_problems: Vec<String>,
    /// Zuletzt gesehene Abo-Nummer je Kursschlüssel (groß geschrieben,
    /// [`QuoteRow::generation`]).
    quote_generations: std::collections::HashMap<String, u64>,
    /// Hinweise, die hinter dem gezeigten Toast warten: Sie verdrängen nie
    /// einen ausgelösten Alarm (Codex Abschluss R3).
    notices: std::collections::VecDeque<ActiveToast>,
    /// Aktive Hyperliquid-Perps aus `allPerpMetas` für die gezielte
    /// Wochenend-Auffrischung von Watchlist und Depot im IB-Vorlader.
    weekend_active_coins: Vec<String>,
    /// Zuletzt gezeichnete Wanduhr-Sekunde für den Kerzen-Countdown (`None`
    /// im Leerlauf, sodass kein unnötiger Timer läuft).
    countdown_sec: Option<i64>,
    /// Wann der „Vortag“ eines Charts als Nächstes wechselt; dann einmal neu
    /// zeichnen, auch ohne neue Kerze.
    levels_due: Option<i64>,
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> App {
        App {
            #[cfg(target_os = "macos")]
            mobile: mobile::Mobile::default(),
            #[cfg(target_os = "macos")]
            no_nap: crate::nap::NoNap::default(),
            windows: Vec::new(),
            proxy,
            setup: None,
            failure: None,
            closed: None,
            journal: None,
            ids: Rc::new(std::cell::Cell::new(1)),
            started: false,
            watchlist: Watchlist::default(),
            quotes: None,
            prefetch: None,
            prefetch_sizes: Vec::new(),
            year_open_targets: Vec::new(),
            backfill: None,
            history_after: None,
            gpu: None,
            metrics: kw_render::metrics(),
            drawings: DrawingStore::default(),
            alerts: AlertStore::default(),
            persist_alerts: false,
            toast: None,
            outbox: notify::Outbox::default(),
            settings: Settings::default(),
            portfolio: Portfolio::default(),
            positions: None,
            option_quotes: None,
            option_listed: Vec::new(),
            search: None,
            weekend: None,
            weekend_charts: Vec::new(),
            weekend_quotes: Vec::new(),
            quoted_keys: Vec::new(),
            chart_quotes: Vec::new(),
            alert_quote_keys: Vec::new(),
            uncovered_alerts: Vec::new(),
            alert_quote_problems: Vec::new(),
            quote_generations: std::collections::HashMap::new(),
            notices: std::collections::VecDeque::new(),
            weekend_active_coins: Vec::new(),
            countdown_sec: None,
            levels_due: None,
        }
    }

    /// Zeichnungen aller Fenster (aus `zeichnungen.json` bzw. `linien.txt`).
    pub fn with_drawings(mut self, drawings: DrawingStore) -> App {
        self.drawings = drawings;
        self
    }

    /// Preis- und Linien-Alarme aller Fenster (aus `alarme.json`).
    /// Gleicht verwaiste Zeichnungs-Alarme sofort beim Laden gegen `self.drawings`
    /// ab (unter Wahrung von `keep_file`), bevor neue Zeichen-IDs vergeben werden.
    pub fn with_alerts(mut self, mut alerts: AlertStore) -> App {
        if alerts.prune_missing_drawings(&self.drawings) && self.setup.is_some() {
            alerts.save();
        }
        self.alerts = alerts;
        self.persist_alerts = true;
        self
    }

    /// Einstellungen aus `einstellungen.txt`.
    pub fn with_settings(mut self, settings: Settings) -> App {
        self.settings = settings;
        self
    }

    /// Neue Farben für alle Fenster, gespeichert in `einstellungen.txt`.
    fn set_theme(&mut self, theme: Theme) {
        if self.settings.theme == theme {
            return;
        }
        self.settings.theme = theme;
        crate::einstellungen::save(&self.settings);
        log::info!("Farben: {}", theme.label());
        for w in &mut self.windows {
            if let Some(g) = w.gfx.as_mut() {
                g.renderer.set_palette(Palette::of_theme(theme));
            }
            w.want_frame();
        }
    }

    /// Wochenendhandel (Hyperliquid) ein- oder ausschalten, gespeichert in
    /// `einstellungen.txt`.
    fn set_weekend(&mut self, enabled: bool) {
        if self.settings.weekend == enabled {
            return;
        }
        self.settings.weekend = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Wochenendhandel: {}", if enabled { "ein" } else { "aus" });
        if let Some(worker) = self.weekend.as_ref() {
            worker.set_enabled(enabled);
        }
        if !enabled {
            self.watchlist.set_weekend_quotes(Vec::new());
            #[cfg(target_os = "macos")]
            for lease in &mut self.mobile.leases {
                lease.pane.clear_weekend();
            }
            self.alerts.clear_source(PriceSource::WeekendQuote);
            for w in &mut self.windows {
                for p in &w.panes {
                    if p.live.as_ref().is_some_and(|l| l.weekend_from().is_some()) {
                        self.alerts.clear_source(PriceSource::Chart(p.id));
                    }
                }
                w.clear_weekend();
                w.want_frame();
            }
        } else {
            self.sync_chart_sources();
            self.sync_option_quotes();
            self.sync_weekend_quotes();
            for w in &mut self.windows {
                w.want_frame();
            }
        }
        self.sync_weekend_prefetch();
    }

    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen umschalten,
    /// gespeichert in `einstellungen.txt`.
    fn set_extended_hours(&mut self, enabled: bool) {
        if self.settings.extended_hours == enabled {
            return;
        }
        self.settings.extended_hours = enabled;
        #[cfg(target_os = "macos")]
        for lease in &mut self.mobile.leases {
            lease.pane.set_extended_hours(enabled);
        }
        crate::einstellungen::save(&self.settings);
        log::info!(
            "Vor-/Nachbörse (ETH): {}",
            if enabled { "ein" } else { "aus" }
        );
        if let Some(p) = self.prefetch.as_ref() {
            p.set_extended_hours(enabled);
        }
        for w in &mut self.windows {
            w.set_extended_hours(enabled);
        }
        self.sync_chart_sources();
        self.sync_option_quotes();
        self.sync_weekend_quotes();
    }

    /// Nach einer Einstellung, die in allen Fenstern gilt und im
    /// Rechtsklick-Menü steht (Gitter, Sitzungsgrenzen, Levels,
    /// Positionen): offene Rechtsklick-Menüs schließen und alle Fenster neu
    /// zeichnen. Ein offenes Menü zeigte sonst den alten Haken, und ein
    /// Klick darauf kehrte die eben getroffene Wahl wieder um, weil er den
    /// heutigen Wert umschaltet (Codex Positionen R1).
    fn redraw_after_setting(&mut self) {
        for w in &mut self.windows {
            w.close_context_menu();
            w.want_frame();
        }
    }

    /// Gitterlinien im Hintergrund umschalten, gespeichert in `einstellungen.txt`.
    fn set_grid_lines(&mut self, enabled: bool) {
        if self.settings.grid == enabled {
            return;
        }
        self.settings.grid = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Gitterlinien: {}", if enabled { "ein" } else { "aus" });
        self.redraw_after_setting();
    }

    /// Sitzungsgrenzen (vertikale Trennlinien) umschalten, gespeichert in `einstellungen.txt`.
    fn set_session_breaks(&mut self, enabled: bool) {
        if self.settings.session_breaks == enabled {
            return;
        }
        self.settings.session_breaks = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Sitzungsgrenzen: {}", if enabled { "ein" } else { "aus" });
        self.redraw_after_setting();
    }

    /// Kursmarken von Vortag, Vorbörse und Nacht
    /// umschalten, gespeichert in `einstellungen.txt`.
    fn set_key_levels(&mut self, enabled: bool) {
        if self.settings.key_levels == enabled {
            return;
        }
        self.settings.key_levels = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Levels: {}", if enabled { "ein" } else { "aus" });
        self.redraw_after_setting();
    }

    /// Positionen im Chart umschalten (Linien der Positionen, Kennzahlen
    /// der Optionen, erwartete Bewegung, Verfallsmarken und
    /// Auszahlungsprofil), gespeichert in `einstellungen.txt`. Der Thread
    /// der Positionen läuft weiter; die Abos der Kennzahlen enden bei aus
    /// und kommen bei an wieder ([`Self::sync_option_quotes`]).
    fn set_positions(&mut self, enabled: bool) {
        if self.settings.positions == enabled {
            return;
        }
        self.settings.positions = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Positionen: {}", if enabled { "ein" } else { "aus" });
        self.sync_option_quotes();
        self.redraw_after_setting();
    }

    /// Desktop-Benachrichtigung und Ton bei ausgelösten Alarmen umschalten.
    fn set_alert_sound(&mut self, enabled: bool) {
        if self.settings.alert_sound == enabled {
            return;
        }
        self.settings.alert_sound = enabled;
        crate::einstellungen::save(&self.settings);
        log::info!("Alarm-Ton: {}", if enabled { "ein" } else { "aus" });
        for w in &mut self.windows {
            w.want_frame();
        }
    }

    fn save_alerts(&mut self) {
        if self.setup.is_some() && self.persist_alerts {
            self.alerts.save();
        }
        self.refresh_quotes();
    }

    /// Zeigt einen Hinweis im Toast der Alarme (ohne Ton und
    /// System-Mitteilung); `symbol` öffnet ein Klick. Steht schon ein Toast,
    /// wartet der Hinweis dahinter ([`Self::next_toast`]).
    fn notice(&mut self, symbol: String, text: String) {
        let toast = ActiveToast {
            symbol,
            text,
            extra_count: 0,
            shown_at: Instant::now(),
            notice: true,
        };
        let busy = self
            .toast
            .as_ref()
            .is_some_and(|t| t.shown_at.elapsed() < TOAST_TTL);
        if busy {
            if self.notices.len() < MAX_QUEUED_NOTICES {
                self.notices.push_back(toast);
            }
            return;
        }
        self.toast = Some(toast);
        for w in &mut self.windows {
            w.want_frame();
        }
    }

    /// Beendet den gezeigten Toast; der nächste wartende Hinweis folgt.
    fn next_toast(&mut self) {
        self.toast = self.notices.pop_front().map(|t| ActiveToast {
            shown_at: Instant::now(),
            ..t
        });
        for w in &mut self.windows {
            w.want_frame();
        }
    }

    /// Merkt die Abo-Nummer einer Kurszeile; bei einem neuen Abo unter
    /// demselben Schlüssel vergisst der Alarm-Speicher die alte Basis
    /// (Codex Abschluss R3).
    fn note_generation(&mut self, row: &QuoteRow) {
        let key = row.key.to_ascii_uppercase();
        if self.quote_generations.get(&key) != Some(&row.generation) {
            self.alerts.forget(PriceSource::IbQuote, &row.key);
            self.quote_generations.insert(key, row.generation);
        }
    }

    /// `true`, wenn Ticks von `key` aus dem laufenden Abo stammen können:
    /// Nach dem Ende eines Abos (etwa weil sein letzter Einmal-Alarm mitten
    /// in einem Batch auslöste) zählen die restlichen Ticks nicht mehr und
    /// legen keine neue Basis an (Codex Abschluss R2). Ohne Kurs-Thread
    /// (Tests) gilt jeder Schlüssel.
    fn is_quoted(&self, key: &str) -> bool {
        self.quotes.is_none() || self.quoted_keys.iter().any(|k| k.eq_ignore_ascii_case(key))
    }

    /// Meldet Symbole, die nur wegen eines Alarms abonniert sind und doch
    /// keine Echtzeitkurse bekommen (kein Abo bei IB, nur verzögert): Sie
    /// haben keine Zeile in der Leiste, die das zeigen könnte, und ihre
    /// Alarme lösen dann nur mit offenem Chart aus (Codex Abschluss R2).
    /// Jedes Symbol einmal, bis es wieder Echtzeitkurse hat.
    fn check_alert_quotes(&mut self, rows: &[QuoteRow]) {
        let fresh =
            track_quote_problems(rows, &self.alert_quote_keys, &mut self.alert_quote_problems);
        if let Some(first) = fresh.first() {
            log::warn!("Alarm-Symbole ohne IB-Echtzeitkurs: {}", fresh.join(", "));
            let symbol = first.split(' ').next().unwrap_or_default().to_owned();
            // Nicht „nur mit offenem Chart“: Am Wochenende können implizite
            // Kurse den Alarm weiter auslösen (Codex Abschluss R3).
            self.notice(
                symbol,
                format!("{} · kein IB-Echtzeitkurs für Alarm", fresh.join(", ")),
            );
        }
    }

    /// Symbole für den Kurs-Thread: die Watchlist ([`Watchlist::listed`]),
    /// dahinter Symbole mit aktivem Alarm ohne eigene Kurszeile (höchstens
    /// [`MAX_ALERT_QUOTES`]), damit ihre Alarme auch ohne Watchlist-Eintrag
    /// und ohne offenen Chart auslösen. Sie erscheinen nicht in der Leiste.
    fn quote_list(&self) -> Vec<Listed> {
        quote_list_for(&self.watchlist, &self.alerts.watched_symbols())
    }

    /// Gibt dem Kurs-Thread die aktuelle Liste ([`Self::quote_list`]).
    /// Endet dabei ein Abo, vergisst der Alarm-Speicher dessen letzten Kurs
    /// (Codex Abschluss R1). Ändern sich die Symbole nur wegen eines Alarms,
    /// ziehen Wochenendkurse und ihr Vorladen nach. Ein Alarm-Symbol, das
    /// neu ohne Abo bleibt (Grenze [`MAX_ALERT_QUOTES`]), zeigt einen Hinweis
    /// statt still nicht überwacht zu werden.
    fn refresh_quotes(&mut self) {
        let list = self.quote_list();
        let keys: Vec<String> = list.iter().map(|l| l.key.clone()).collect();
        // Beginnt oder endet ein Abo, gilt keine alte Basis (Codex Abschluss
        // R1, R2): Der erste Kurs eines neuen Abos ist nur die neue Basis.
        for old in &self.quoted_keys {
            if !keys.iter().any(|k| k.eq_ignore_ascii_case(old)) {
                self.alerts.forget(PriceSource::IbQuote, old);
            }
        }
        for new in &keys {
            if !self.quoted_keys.iter().any(|k| k.eq_ignore_ascii_case(new)) {
                self.alerts.forget(PriceSource::IbQuote, new);
            }
        }
        let listed = self.watchlist.listed();
        let alert_only: Vec<String> = keys
            .iter()
            .filter(|k| !listed.iter().any(|l| l.key.eq_ignore_ascii_case(k)))
            .cloned()
            .collect();
        let uncovered = uncovered_alert_symbols(&keys, &self.alerts.watched_symbols());
        let fresh: Vec<String> = uncovered
            .iter()
            .filter(|u| {
                !self
                    .uncovered_alerts
                    .iter()
                    .any(|o| o.eq_ignore_ascii_case(u))
            })
            .cloned()
            .collect();
        if self.quotes.is_some() && !fresh.is_empty() {
            // Die Symbole zuerst und vollständig im Log (Codex Abschluss R2,
            // R3): Der Toast kürzt bei schmalem Fenster.
            log::warn!(
                "Alarm-Symbole ohne Kursabo (höchstens {MAX_ALERT_QUOTES}): {}",
                uncovered.join(", ")
            );
            self.notice(
                fresh[0].clone(),
                format!(
                    "{} · Alarm nur mit offenem Chart (über {MAX_ALERT_QUOTES} ohne Watchlist)",
                    fresh.join(", ")
                ),
            );
        }
        self.uncovered_alerts = uncovered;
        self.quoted_keys = keys;
        self.send_quote_list(list);
        if alert_only != self.alert_quote_keys {
            self.alert_quote_keys = alert_only;
            self.sync_weekend_quotes();
            self.sync_weekend_prefetch();
        }
    }

    /// Verarbeitet gerade ausgelöste Alarme: speichern, Toast anzeigen,
    /// optional Desktop-Ton/Mitteilung senden und alle Fenster neu zeichnen.
    fn handle_triggered_alerts(
        &mut self,
        source: PriceSource,
        fired: Vec<TriggeredAlert>,
        tick: Option<Tick>,
    ) {
        if fired.is_empty() {
            return;
        }
        self.alerts.record(&fired, source, tick);
        self.save_alerts();
        let first = &fired[0];
        let origin = if source.weekend() {
            "Wochenende ~"
        } else {
            "IB"
        };
        let text = format!("{origin} · {}", first.message(tick));
        self.outbox.push(
            fired
                .iter()
                .map(|a| format!("{origin} · {}", a.message(tick))),
        );
        for a in &fired {
            // Freitext aus der Alarmzentrale gehört nicht ins Log.
            log::info!("{origin} · Alarm {} ausgelöst", a.alert_id);
        }
        let now = Instant::now();
        let live = self
            .toast
            .take()
            .filter(|t| now.duration_since(t.shown_at) < TOAST_TTL);
        let extra_prev = match &live {
            Some(t) if !t.notice => t.extra_count + 1,
            _ => 0,
        };
        // Ein verdrängter Hinweis kommt nach dem Alarm wieder.
        if let Some(t) = live.filter(|t| t.notice) {
            self.notices.push_front(t);
            self.notices.truncate(MAX_QUEUED_NOTICES);
        }
        let extra_count = extra_prev + fired.len().saturating_sub(1);
        self.send_notifications(now);
        self.toast = Some(ActiveToast {
            symbol: first.symbol.clone(),
            text,
            extra_count,
            shown_at: now,
            notice: false,
        });
        for w in &mut self.windows {
            w.want_frame();
        }
    }

    /// Schickt gesammelte Alarm-Meldungen ans System, sobald der Abstand zur
    /// letzten Mitteilung es zulässt ([`notify::Outbox`]).
    fn send_notifications(&mut self, now: Instant) {
        if !(self.persist_alerts && self.settings.alert_sound) {
            self.outbox.clear();
        } else if let Some(text) = self.outbox.take(now) {
            notify::send_alert("kerzen-watch", &text);
        }
    }

    fn evaluate_pane_price(&mut self, wi: usize, pi: usize, source: PriceSource, symbol: &str) {
        let now_secs = Timestamp::now().as_second();
        let pane = &self.windows[wi].panes[pi];
        let Some(last) = pane.chart.bars.last() else {
            return;
        };
        let price = last.close;
        let tick = pane.tick();
        let geoms = geoms_for_symbol(&self.windows, symbol);
        let fired = self.alerts.on_observation(
            source,
            symbol,
            now_secs,
            price,
            true,
            &self.drawings,
            &geoms,
        );
        self.handle_triggered_alerts(source, fired, tick);
    }

    fn evaluate_quote_price(
        &mut self,
        source: PriceSource,
        symbol: &str,
        price: f64,
        min_tick: Option<f64>,
    ) {
        let now_secs = Timestamp::now().as_second();
        let geoms = geoms_for_symbol(&self.windows, symbol);
        let fired = self.alerts.on_observation(
            source,
            symbol,
            now_secs,
            price,
            false,
            &self.drawings,
            &geoms,
        );
        if !fired.is_empty() {
            let tick = min_tick
                .and_then(Tick::of)
                .or_else(|| tick_for_symbol(&self.windows, symbol));
            self.handle_triggered_alerts(source, fired, tick);
        }
    }

    /// Watchlist aller Fenster.
    pub fn with_watchlist(mut self, list: Watchlist) -> App {
        self.watchlist = list;
        self
    }

    /// Startet die Threads an der gemeinsamen Verbindung: Kurse, Vorladen,
    /// Nachladen und Positionen.
    pub fn start_quotes(&mut self) -> Result<(), String> {
        let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) else {
            return Err("Kurse ohne Verbindung".into());
        };
        let proxy = self.proxy.clone();
        let worker = QuoteWorker::start(hub, self.quote_list(), move |rows| {
            proxy.send_event(UserEvent::Quotes(rows)).is_ok()
        })
        .map_err(|e| format!("Kurs-Thread nicht gestartet: {e}"))?;
        self.quotes = Some(worker);
        self.refresh_quotes();
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone())
            && hub.has_cache()
        {
            let proxy = self.proxy.clone();
            let year_proxy = self.proxy.clone();
            let market_proxy = self.proxy.clone();
            let started = Prefetcher::start_with_market(
                hub,
                move |con_id| {
                    let _ = proxy.send_event(UserEvent::Prefetched(con_id));
                },
                move |_| {
                    let _ = year_proxy.send_event(UserEvent::YearOpen);
                },
                move |update| {
                    let _ = market_proxy.send_event(UserEvent::Market(update));
                },
            );
            match started {
                Ok(p) => {
                    p.set_extended_hours(self.settings.extended_hours);
                    self.prefetch = Some(p);
                    // Ein neuer Vorlader kennt die Kontrakte noch nicht.
                    self.year_open_targets.clear();
                }
                Err(e) => log::warn!("Vorladen nicht gestartet: {e}"),
            }
        }
        self.sync_prefetch(true);
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) {
            let proxy = self.proxy.clone();
            match Backfill::start(hub, move |a| proxy.send_event(UserEvent::Older(a)).is_ok()) {
                Ok(b) => self.backfill = Some(b),
                Err(e) => log::warn!("Nachladen nicht gestartet: {e}"),
            }
        }
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) {
            let proxy = self.proxy.clone();
            match PositionWorker::start(hub, move |h| {
                proxy.send_event(UserEvent::Holdings(h)).is_ok()
            }) {
                Ok(p) => self.positions = Some(p),
                Err(e) => log::warn!("Positionen nicht gestartet: {e}"),
            }
        }
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) {
            let proxy = self.proxy.clone();
            let list = self.shown_option_list();
            match OptionQuoteWorker::start(hub, list.clone(), move |q| {
                proxy.send_event(UserEvent::OptionQuotes(q)).is_ok()
            }) {
                Ok(o) => {
                    self.option_quotes = Some(o);
                    self.option_listed = list;
                }
                Err(e) => log::warn!("Kennzahlen der Optionen nicht gestartet: {e}"),
            }
        }
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) {
            let proxy = self.proxy.clone();
            match SearchWorker::start(hub, move |r| proxy.send_event(UserEvent::Search(r)).is_ok())
            {
                Ok(s) => self.search = Some(s),
                Err(e) => log::warn!("Tickersuche nicht gestartet: {e}"),
            }
        }
        {
            let proxy = self.proxy.clone();
            let hub_cache = self.setup.as_ref().map(|s| s.hub.clone());
            // Plattencache-Lesen läuft ausschließlich im Hintergrund-Thread des
            // Wochenend-Workers (nur im Wochenendfenster, nie auf dem UI-Thread).
            struct HubCacheLookup {
                hub: Option<Arc<Hub>>,
            }

            impl HubCacheLookup {
                fn find_for(
                    &self,
                    instrument: &kw_core::Instrument,
                    wall: Timestamp,
                ) -> Option<QuoteRef> {
                    const CACHE_SIZES: [BarSize; 7] = [
                        BarSize::M1,
                        BarSize::M5,
                        BarSize::M15,
                        BarSize::M30,
                        BarSize::H1,
                        BarSize::H4,
                        BarSize::D1,
                    ];
                    let hub = self.hub.as_ref()?;
                    let window = weekend_window(instrument.kind, &instrument.currency, wall)?;
                    let tz = instrument.exchange_time_zone().unwrap_or(TimeZone::UTC);
                    // Erste Kerzengröße (kleinste zuerst), deren jüngste gecachte
                    // Kerze tatsächlich den letzten Sitzungsschluss vor `window` bildet.
                    for bs in CACHE_SIZES {
                        let Some((bar, saved_at, _, _)) =
                            hub.series_tail(&Hub::series_key(instrument, bs))
                        else {
                            continue;
                        };
                        if anchor_time_of(
                            &bar,
                            bs,
                            instrument.kind,
                            &instrument.currency,
                            &tz,
                            saved_at,
                            window,
                        )
                        .is_some()
                        {
                            return Some(QuoteRef {
                                instrument: instrument.clone(),
                                bar,
                                bar_size: bs,
                                ib_covered_at: saved_at,
                                ib_live: false,
                            });
                        }
                    }
                    None
                }
            }

            impl kw_hl::worker::QuoteCacheLookup for HubCacheLookup {
                fn lookup(&mut self, key: &str, wall: Timestamp) -> Option<QuoteRef> {
                    let hub = self.hub.as_ref()?;
                    let item = Item::parse(key)?;
                    let instrument = hub.instrument(&item.spec(), None)?;
                    self.find_for(&instrument, wall)
                }

                fn lookup_instrument(
                    &mut self,
                    instrument: &kw_core::Instrument,
                    wall: Timestamp,
                ) -> Option<QuoteRef> {
                    self.find_for(instrument, wall)
                }
            }

            let lookup_cache = HubCacheLookup { hub: hub_cache };
            match WeekendWorker::start(self.settings.weekend, lookup_cache, move |ev| {
                proxy.send_event(UserEvent::Weekend(ev)).is_ok()
            }) {
                Ok(w) => self.weekend = Some(w),
                Err(e) => log::warn!("Wochenend-Thread nicht gestartet: {e}"),
            }
        }
        self.sync_chart_sources();
        self.sync_option_quotes();
        self.sync_weekend_quotes();
        Ok(())
    }

    /// Meldet dem Wochenend-Worker alle offenen Live-Charts, wenn sich der
    /// Stand geändert hat.
    /// Optionen, deren Basiswert ein offener Chart zeigt (alle Fenster und
    /// Zellen, [`option_list`]); leer, solange die Positionen aus sind.
    fn shown_option_list(&self) -> Vec<OptionListed> {
        let charts: Vec<&kw_core::Instrument> = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter_map(|p| p.live.as_ref().and_then(Live::instrument))
            .collect();
        option_list(&self.portfolio.holdings, &charts, self.settings.positions)
    }

    /// Gibt dem Kennzahlen-Thread die Optionen der gezeigten Charts, nur
    /// wenn sich die Liste geändert hat (neue Positionen, Wechsel von
    /// Symbol, Zelle oder Fenster, aufgelöstes Instrument).
    fn sync_option_quotes(&mut self) {
        let Some(o) = self.option_quotes.as_ref() else {
            return;
        };
        let list = self.shown_option_list();
        if list != self.option_listed {
            o.set_list(list.clone());
            self.option_listed = list;
        }
    }

    /// Ein einziges Abo je Schlüssel. Für geöffnete Charts gilt der
    /// Vordergrundtakt, auch wenn sie nur im Depot stehen.
    fn send_quote_list(&self, mut list: Vec<Listed>) {
        if let Some(q) = self.quotes.as_ref() {
            // Beim Start zuerst den sichtbaren Chart abonnieren. Bestehende
            // Abos bleiben beim Umsortieren im Kurs-Thread erhalten.
            list.retain(|l| !self.chart_quotes.iter().any(|c| c.key == l.key));
            list.splice(..0, self.chart_quotes.iter().cloned());
            q.set_list(list);
        }
    }

    /// Die Vorbörse kommt aus demselben IB-Kursabo wie die Watchlist. Vor
    /// der HL-Vorschau abgleichen, damit ein Wechsel kein altes Bild zeigt.
    /// Liefert bei einem Quellenwechsel true. Reine Preisänderungen
    /// brauchen keinen Abgleich mit dem Wochenend-Worker.
    fn sync_premarket(&mut self) -> bool {
        let open = kw_ib::quotes::premarket_start(Timestamp::now()).is_some();
        let mut source_changed = false;
        #[cfg(target_os = "macos")]
        for lease in &mut self.mobile.leases {
            let p = &mut lease.pane;
            if let Some(live) = &mut p.live {
                let price = live
                    .premarket_instrument()
                    .filter(|_| open)
                    .and_then(|i| self.watchlist.premarket_price(i.con_id));
                let applied = live.set_premarket(price, &mut p.chart, &mut p.nav);
                source_changed |= applied.title;
                if let Some(c) = applied.data {
                    p.data_changed(c);
                }
            }
        }
        if !open && self.chart_quotes.is_empty() {
            return source_changed;
        }
        let mut charts = Vec::new();
        for w in &mut self.windows {
            let mut min_size = false;
            let mut title = false;
            let mut frame = false;
            for (index, p) in w.panes.iter_mut().enumerate() {
                let mut price = None;
                if open
                    && let Some(inst) = p.live.as_ref().and_then(Live::premarket_instrument)
                    && let Some(item) = p.current_item()
                {
                    price = self.watchlist.premarket_price(inst.con_id);
                    let entry = Listed {
                        key: item.key(),
                        spec: item.spec(),
                        background: false,
                    };
                    if !charts.contains(&entry) {
                        charts.push(entry);
                    }
                }
                let Some(live) = p.live.as_mut() else {
                    continue;
                };
                let changed = live.set_premarket(price, &mut p.chart, &mut p.nav);
                if changed.title {
                    source_changed = true;
                    // Chart schließt die Wochenendbeobachtungen derselben Zelle ein.
                    self.alerts.clear_source(PriceSource::Chart(p.id));
                }
                if let Some(change) = changed.data {
                    min_size |= p.data_changed(change);
                }
                title |= changed.title && index == w.active;
                frame |= changed.frame;
            }
            if min_size {
                w.apply_min_size();
            }
            if title {
                w.show_title();
            }
            if frame {
                w.want_frame();
            }
        }
        if self.chart_quotes != charts {
            self.chart_quotes = charts;
            self.send_quote_list(self.quote_list());
        }
        source_changed
    }

    fn sync_chart_sources(&mut self) {
        self.sync_premarket();
        self.sync_weekend_charts();
    }

    fn sync_weekend_charts(&mut self) {
        if !self.settings.weekend {
            return;
        }
        let Some(worker) = self.weekend.as_ref() else {
            return;
        };
        let charts: Vec<ChartWatch> = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter_map(Pane::chart_watch)
            .collect();
        #[cfg(target_os = "macos")]
        let charts: Vec<_> = charts
            .into_iter()
            .chain(
                self.mobile
                    .leases
                    .iter()
                    .filter_map(|l| l.pane.chart_watch()),
            )
            .collect();
        if charts != self.weekend_charts {
            let contracts_changed = charts
                .iter()
                .map(|c| c.instrument.con_id)
                .ne(self.weekend_charts.iter().map(|c| c.instrument.con_id));
            let previews = worker.set_charts_with_previews(charts.clone(), |watch| {
                watch.last_ib_bar.is_some()
                    && !self.weekend_charts.contains(watch)
                    && self.find_pane(watch.chart).is_some_and(|(i, k)| {
                        self.windows[i].panes[k]
                            .live
                            .as_ref()
                            .is_some_and(|l| l.weekend_from().is_none())
                    })
            });
            self.weekend_charts = charts;
            for preview in previews {
                if let WeekendEvent::ChartSnapshot { chart, .. } = preview
                    && let Some((i, k)) = self.find_pane(chart)
                {
                    log::info!("Wochenendkerzen für Chart {chart} vor dem Zeichnen übernommen");
                    self.windows[i].weekend_event(k, preview);
                }
            }
            if contracts_changed {
                self.sync_weekend_prefetch();
            }
        }
    }

    /// Meldet dem Wochenend-Worker die Watchlist-Symbole rein aus dem Speicher
    /// (offene Charts liefern ihre datierte IB-Kerze mit; alle anderen schlägt
    /// der Worker im Wochenendfenster selbst im Hintergrund-Cache nach).
    fn sync_weekend_quotes(&mut self) {
        if !self.settings.weekend {
            return;
        }
        let Some(worker) = self.weekend.as_ref() else {
            return;
        };
        let listed = self.quote_list();
        let mut watches = Vec::with_capacity(listed.len());
        for l in listed {
            if l.spec.is_early() {
                continue;
            }
            // Offener Chart mit genau dieser Anfrage (vorderer Kontrakt, != 1W);
            // kleinste Kerzengröße gewinnt für den genauesten Freitagsanker.
            let open_pane = self
                .windows
                .iter()
                .flat_map(|w| &w.panes)
                .filter_map(|p| p.live.as_ref())
                .filter(|live| live.matches_front_spec(&l.spec))
                .filter_map(Live::quote_ref)
                .min_by_key(|r| r.bar_size.seconds());
            watches.push(QuoteWatch {
                key: l.key,
                open_pane,
            });
        }
        if watches != self.weekend_quotes {
            worker.set_quotes(watches.clone());
            // Beginn und Ende einer Wochenend-Überwachung: keine alte Basis
            // (Codex Abschluss R1, R3).
            for old in &self.weekend_quotes {
                if !watches.iter().any(|w| w.key.eq_ignore_ascii_case(&old.key)) {
                    self.alerts.forget(PriceSource::WeekendQuote, &old.key);
                }
            }
            for new in &watches {
                if !self
                    .weekend_quotes
                    .iter()
                    .any(|w| w.key.eq_ignore_ascii_case(&new.key))
                {
                    self.alerts.forget(PriceSource::WeekendQuote, &new.key);
                }
            }
            self.weekend_quotes = watches;
        }
    }

    /// Fragt für die Charts des Fensters `i` ältere Kerzen an, wenn sie
    /// sie brauchen.
    fn ask_older(&mut self, i: usize) {
        let (Some(b), Some(w)) = (self.backfill.as_ref(), self.windows.get_mut(i)) else {
            return;
        };
        for p in &mut w.panes {
            for r in p.older_requests() {
                b.request(r);
            }
        }
    }

    /// Charts in allen Fenstern.
    pub fn charts(&self) -> usize {
        self.windows
            .iter()
            .flat_map(|w| &w.panes)
            .map(Pane::streams)
            .sum()
    }

    /// Fenster und Zelle des Charts mit der Nummer `id`.
    fn find_pane(&self, id: u64) -> Option<(usize, usize)> {
        self.windows.iter().enumerate().find_map(|(i, w)| {
            let k = w.panes.iter().position(|p| p.owns(id))?;
            Some((i, k))
        })
    }

    /// Jahreseröffnungen ([`kw_core::Indicator::YearlyOpen`]): Zellen mit
    /// dem Indikator holen die geltenden Werte aus dem Hub
    /// ([`kw_ib::year_open::valid_opens`]), sobald sich sein Stand
    /// ([`kw_ib::hub::Hub::year_opens_revision`]) oder ihr Kontrakt ändert,
    /// sonst alle [`YEAR_OPENS_RECHECK`] Sekunden (die Grundlage eines
    /// Futures wechselt mit der Uhr, auch ohne Verbindung); Zellen ohne ihn
    /// vergessen sie. Der Vorlader bekommt die Kontrakte mit
    /// dem ältesten Jahr ihrer Charts, wenn sich die Liste geändert hat.
    /// Billig genug für jede Runde der Ereignisschleife.
    pub(super) fn sync_year_opens(&mut self) {
        let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) else {
            return;
        };
        let revision = hub.year_opens_revision();
        let now = jiff::Timestamp::now().as_second();
        let mut wanted: Vec<(i64, i16)> = Vec::new();
        for w in &mut self.windows {
            let mut changed = false;
            for p in &mut w.panes {
                let Some((con_id, from)) = p.year_open_target().map(|(i, from)| (i.con_id, from))
                else {
                    p.year_opens = None;
                    continue;
                };
                match wanted.iter_mut().find(|(id, _)| *id == con_id) {
                    Some(entry) => entry.1 = entry.1.min(from),
                    None => wanted.push((con_id, from)),
                }
                if p.year_opens.as_ref().is_some_and(|y| {
                    y.con_id == con_id
                        && y.revision == revision
                        && now - y.checked_at < YEAR_OPENS_RECHECK
                }) {
                    continue;
                }
                let Some((instrument, _)) = p.year_open_target() else {
                    continue;
                };
                let opens = kw_ib::year_open::valid_opens(&hub, instrument, now);
                let shown = p
                    .year_opens
                    .as_ref()
                    .is_some_and(|y| y.con_id == con_id && y.opens == opens);
                p.year_opens = Some(PaneYears {
                    con_id,
                    revision,
                    checked_at: now,
                    opens,
                });
                changed |= !shown;
            }
            if changed {
                w.want_frame();
            }
        }
        if wanted == self.year_open_targets {
            return;
        }
        let Some(prefetch) = self.prefetch.as_ref() else {
            return;
        };
        let mut targets: Vec<(kw_core::Instrument, i16)> = Vec::new();
        for p in self.windows.iter().flat_map(|w| &w.panes) {
            if let Some((i, _)) = p.year_open_target()
                && let Some(&(_, from)) = wanted.iter().find(|(id, _)| *id == i.con_id)
                && !targets.iter().any(|(t, _)| t.con_id == i.con_id)
            {
                targets.push((i.clone(), from));
            }
        }
        prefetch.set_year_opens(targets);
        self.year_open_targets = wanted;
    }

    /// Gibt dem Vorladen Watchlist und Kerzengrößen der offenen Fenster,
    /// wenn sich etwas geändert hat (`list`: die Watchlist).
    fn sync_prefetch(&mut self, list: bool) {
        let Some(p) = self.prefetch.as_ref() else {
            return;
        };
        let mut sizes: Vec<BarSize> = Vec::new();
        for p in self.windows.iter().flat_map(|w| &w.panes) {
            if let Some(b) = p.bar_size()
                && !sizes.contains(&b)
            {
                sizes.push(b);
            }
        }
        if !list && sizes == self.prefetch_sizes {
            return;
        }
        let specs = self
            .watchlist
            .listed()
            .into_iter()
            .map(|l| l.spec)
            .collect();
        p.set_wanted(specs, sizes.clone());
        self.prefetch_sizes = sizes;
        if list {
            self.sync_market();
            self.sync_weekend_prefetch();
        }
    }

    /// Übergibt dem Vorlader Watchlist- und Depot-Symbole (eigene Gruppen zuerst)
    /// samt aktiven Hyperliquid-Perps für die Wochenend-Anker-Auffrischung.
    fn sync_weekend_prefetch(&mut self) {
        let Some(p) = self.prefetch.as_ref() else {
            return;
        };
        if !self.settings.weekend || self.weekend_active_coins.is_empty() {
            p.set_weekend(false, Vec::new(), Vec::new());
            return;
        }
        let listed = self.quote_list();
        let mut specs = Vec::with_capacity(listed.len());
        for l in listed.iter().filter(|l| !l.background) {
            specs.push(l.spec.clone());
        }
        for l in listed.iter().filter(|l| l.background) {
            specs.push(l.spec.clone());
        }
        // Auch offen gezeigte Live-Charts (z. B. grober 1h-Futures-Chart an
        // einem verkürzten Feiertag, der einen feinen 5m-Anker braucht).
        for pane in self.windows.iter().flat_map(|w| &w.panes) {
            if let Some(live) = pane.live.as_ref() {
                let (spec, month, _) = live.request();
                if month.is_none() && !specs.contains(&spec) {
                    specs.push(spec);
                }
            }
        }
        p.set_weekend(true, specs, self.weekend_active_coins.clone());
    }

    /// Übernimmt eine Änderung der Watchlist: speichern, Kurse und alle
    /// Leisten nachziehen.
    fn list_action(&mut self, action: ListAction) {
        let changed = match &action {
            #[cfg(target_os = "macos")]
            ListAction::Mobile => return,
            ListAction::Add(item) => self.watchlist.add(item.clone()),
            ListAction::Remove(item) => self.watchlist.remove(item),
            ListAction::Group(name) => self.watchlist.select_group(name),
            ListAction::Search(text) => {
                self.search_for(text);
                return;
            }
            ListAction::Toggle(group) => {
                self.watchlist.toggle(*group);
                true
            }
            ListAction::Drawings | ListAction::LineAlert => {
                if self.setup.is_some() {
                    self.drawings.save();
                }
                if self.alerts.sync_drawings(&self.drawings)
                    || matches!(action, ListAction::LineAlert)
                {
                    self.save_alerts();
                }
                for w in &mut self.windows {
                    w.want_frame();
                }
                return;
            }
            ListAction::AlertsChanged => {
                self.save_alerts();
                for w in &mut self.windows {
                    w.want_frame();
                }
                return;
            }
            ListAction::DismissToast => {
                self.next_toast();
                return;
            }
            // Gilt einem Fenster oder allen ([`App::set_grid`],
            // [`App::save`], [`App::set_theme`], [`App::set_weekend`]).
            ListAction::Raster(_)
            | ListAction::SameSize
            | ListAction::GridSync
            | ListAction::LogScale
            | ListAction::ToggleList
            | ListAction::Theme(_)
            | ListAction::Weekend(_)
            | ListAction::ExtendedHours(_)
            | ListAction::Grid(_)
            | ListAction::SessionBreaks(_)
            | ListAction::KeyLevels(_)
            | ListAction::Positions(_)
            | ListAction::AlertSound(_)
            | ListAction::FocusToast(_)
            | ListAction::Indicators
            | ListAction::IndicatorFavorites(_)
            | ListAction::ChartStyle
            | ListAction::Continuous => return,
        };
        log::info!(
            "Watchlist: {action:?}{}",
            if changed { "" } else { " (ohne Änderung)" }
        );
        if !changed {
            return;
        }
        for w in &mut self.windows {
            if w.dashboard.page == Some(panel::Page::Market) {
                if matches!(action, ListAction::Toggle(_)) {
                    w.dashboard.hits = Default::default();
                } else {
                    w.dashboard.reset_rows();
                }
                w.want_frame();
            }
        }
        self.watchlist.save();
        self.refresh_quotes();
        self.sync_prefetch(true);
        self.sync_weekend_quotes();
        for w in &mut self.windows {
            w.list_changed();
        }
    }

    /// Tickersuche nach `text`; der Thread entprellt und fragt nur die
    /// jüngste Eingabe an.
    fn search_for(&mut self, text: &str) {
        if let Some(s) = self.search.as_ref() {
            s.search(text);
        }
    }

    pub fn with_live_setup(mut self, setup: LiveSetup) -> App {
        self.setup = Some(setup);
        self
    }

    /// Fenster mit fester Reihe (Testdatei, künstliche Reihe); mit
    /// `auto_pan` verschiebt es nach dem ersten Bild so lange in jedem Bild
    /// (Beweis 7).
    pub fn add_chart(&mut self, chart: Chart, auto_pan: Option<Duration>) {
        let id = self.next_id();
        let mut pane = Pane::new(id, chart, None, self.metrics);
        pane.auto_pan = auto_pan.map(AutoPan::new);
        let w = ChartWindow::new(self.next_id(), pane, None);
        self.windows.push(w);
    }

    /// Live-Fenster: startet den Worker an der gemeinsamen Verbindung; das
    /// Fenster selbst entsteht mit `Resumed` bzw. sofort, wenn die Schleife
    /// schon läuft.
    pub fn add_live(
        &mut self,
        live: Live,
        request: LiveRequest,
        place: Option<Frame>,
        list: bool,
    ) -> Result<(), String> {
        let pane = self.live_pane(live, request)?;
        let mut w = ChartWindow::new(self.next_id(), pane, place);
        w.list = list;
        self.windows.push(w);
        Ok(())
    }

    /// Fenster mit einer Formel (Start aus `zuletzt.txt` mit ihr als
    /// gespeicherter, von der Kommandozeile ohne).
    pub fn add_formula(
        &mut self,
        spec: &ChartSpec,
        kept: Option<ChartSpec>,
        place: Option<Frame>,
        list: bool,
    ) -> Result<(), String> {
        let pane = self.formula_pane(spec, kept)?;
        let mut w = ChartWindow::new(self.next_id(), pane, place);
        w.list = list;
        self.windows.push(w);
        Ok(())
    }

    /// Chart mit seinem Worker an der gemeinsamen Verbindung.
    fn live_pane(&mut self, mut live: Live, request: LiveRequest) -> Result<Pane, String> {
        let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone()) else {
            return Err("Live-Fenster ohne Verbindung".into());
        };
        let id = self.next_id();
        log::info!(
            "Chart {id}: {} {}",
            spec_symbol(&request.spec),
            request.bar_size.as_str()
        );
        let proxy = self.proxy.clone();
        let worker = Worker::start(hub, request, move |event| {
            proxy
                .send_event(UserEvent::Live { chart: id, event })
                .is_ok()
        })
        .map_err(|e| format!("Live-Thread nicht gestartet: {e}"))?;
        live.set_worker(worker);
        let chart = live.empty_chart();
        let mut pane = Pane::new(id, chart, Some(live), self.metrics);
        pane.starter = self.starter();
        Ok(pane)
    }

    /// Zelle mit der Formel `spec.symbol` (aus `zuletzt.txt`, der Watchlist
    /// oder als Kopie); bis zum ersten vollständigen Laden gilt `kept` als
    /// die gespeicherte (bei einer neuen Formel von der Kommandozeile
    /// keine).
    fn formula_pane(&mut self, spec: &ChartSpec, kept: Option<ChartSpec>) -> Result<Pane, String> {
        let starter = self
            .starter()
            .ok_or_else(|| "Formel ohne Verbindung oder beim Mitschnitt".to_owned())?;
        let formula = marked_formula(&spec.symbol)
            .ok_or_else(|| format!("Formel {} nicht lesbar", spec.symbol))?;
        let f = FormulaChart::start(
            formula,
            spec.bar_size,
            self.settings.extended_hours,
            &starter,
        )?
        .with_kept(kept);
        let chart = f.empty_chart();
        let id = self.next_id();
        let mut pane = Pane::new(id, chart, None, self.metrics);
        pane.formula = Some(f);
        pane.starter = Some(starter);
        Ok(pane)
    }

    /// Chart für `spec` (aus `zuletzt.txt` oder der Watchlist), vorderer
    /// Kontrakt; mit `continuous` die fortlaufende Reihe, wo sie gilt.
    fn spec_pane(&mut self, spec: &ChartSpec, continuous: bool) -> Result<Pane, String> {
        if marked_formula(&spec.symbol).is_some() {
            return self.formula_pane(spec, Some(spec.clone()));
        }
        let instrument = InstrumentSpec::parse(&spec.symbol, spec.exchange.as_deref());
        let extended_hours = self.settings.extended_hours;
        let live = Live::new(&spec.symbol, spec.bar_size, None)
            .with_request(instrument.clone(), None)
            .with_extended_hours(extended_hours)
            .with_continuous(continuous)
            .with_kept(Some(spec.clone()));
        let request = LiveRequest {
            spec: instrument,
            month: None,
            bar_size: spec.bar_size,
            extended_hours,
            continuous: live.continuous(),
        };
        self.live_pane(live, request)
    }

    /// Chart wie der in `pane`: dieselbe Anfrage, derselbe Monat; mit
    /// `continuous` die fortlaufende Reihe, wo sie gilt (neues Fenster mit
    /// demselben Chart). Neue Zellen im Raster zeigen den Kontrakt.
    fn copy_pane(&mut self, pane: PaneRequest, continuous: bool) -> Result<Pane, String> {
        let (spec, month, bar_size, kept, formula) = pane;
        if let Some(f) = formula {
            return self.formula_pane(&ChartSpec { bar_size, ..f }, kept);
        }
        let extended_hours = self.settings.extended_hours;
        let live = Live::new(&spec_symbol(&spec), bar_size, None)
            .with_request(spec.clone(), month.clone())
            .with_extended_hours(extended_hours)
            .with_continuous(continuous)
            .with_kept(kept);
        let request = LiveRequest {
            spec,
            month,
            bar_size,
            extended_hours,
            continuous: live.continuous(),
        };
        self.live_pane(live, request)
    }

    /// Raster des zuletzt angelegten Fensters aus `zuletzt.txt`, vor dem
    /// Öffnen. Fehlende Zellen wiederholen die erste; reicht die Grenze
    /// ([`MAX_CHARTS`]) nicht, bleibt das Fenster bei einem Chart. Zellen
    /// aus `fort=` starten gleich mit der fortlaufenden Reihe.
    pub fn restore_raster(&mut self, saved: &Saved) -> Result<(), String> {
        let Saved {
            grid,
            active,
            cells,
            same_size,
            sync_symbol,
            sync_crosshair,
            continuous_panes,
            ..
        } = saved;
        let (grid, active, same_size, sync_symbol, sync_crosshair) =
            (*grid, *active, *same_size, *sync_symbol, *sync_crosshair);
        let Some(i) = self.windows.len().checked_sub(1) else {
            return Ok(());
        };
        if grid == Grid::ONE || !self.windows[i].can_switch() {
            return Ok(());
        }
        let first = pane_request(&self.windows[i].panes[0]);
        // Eine Formel zählt je Ticker.
        let needed: usize = (1..grid.count())
            .map(|k| {
                cells
                    .get(k - 1)
                    .and_then(Option::as_ref)
                    .map_or_else(|| request_streams(&first), |c| spec_streams(&c.symbol))
            })
            .sum();
        if self.charts() + needed > MAX_CHARTS {
            log::warn!(
                "Höchstens {MAX_CHARTS} Charts: Raster {} nicht wiederhergestellt",
                grid.label()
            );
            return Ok(());
        }
        for k in 1..grid.count() {
            let cell = cells.get(k - 1).and_then(Option::as_ref);
            let continuous = continuous_panes.contains(&k);
            // Eine Formel steht für sich, auch bei `sym=alle`: Sie gilt nur
            // der Zelle, in die sie getippt wurde; ist die erste Zelle eine,
            // tragen die anderen ihr eigenes Symbol (Codex Formeln R1).
            let formula_cell = cell.is_some_and(|c| marked_formula(&c.symbol).is_some());
            let pane = if sync_symbol && !formula_cell && first.4.is_none() {
                // Mit `sym=alle` gilt das Symbol samt Monat der ersten Zelle:
                // Wurde das Fenster vor allen Snapshots geschlossen, können die
                // gespeicherten `kept`-Einträge noch voneinander abweichen.
                let bar_size = if same_size {
                    first.2
                } else {
                    cell.map_or(first.2, |c| c.bar_size)
                };
                let kept = first.3.as_ref().map(|c| ChartSpec {
                    bar_size,
                    ..c.clone()
                });
                self.copy_pane(
                    (first.0.clone(), first.1.clone(), bar_size, kept, None),
                    continuous,
                )?
            } else {
                match cell {
                    // Mit „alle“ gilt die Kerzengröße der ersten Zelle: Eine
                    // Zelle kann beim Schließen noch die alte bestätigt haben
                    // (Codex Raster R2).
                    Some(spec) if same_size => self.spec_pane(
                        &ChartSpec {
                            bar_size: first.2,
                            ..spec.clone()
                        },
                        continuous,
                    )?,
                    Some(spec) => self.spec_pane(spec, continuous)?,
                    None => self.copy_pane(first.clone(), continuous)?,
                }
            };
            self.windows[i].panes.push(pane);
        }
        let w = &mut self.windows[i];
        w.grid = grid;
        w.active = active.min(grid.count() - 1);
        w.same_size = same_size;
        w.sync_symbol = sync_symbol;
        w.synced_symbol_kept = sync_symbol
            .then(|| {
                w.panes[0]
                    .live
                    .as_ref()
                    .and_then(Live::kept)
                    .map(|k| (k.symbol.clone(), k.exchange.clone()))
            })
            .flatten();
        w.sync_crosshair = sync_crosshair;
        for p in &mut w.panes {
            p.raster = true;
        }
        Ok(())
    }

    /// Auswahl der Indikatoren je Zelle des zuletzt angelegten Fensters aus
    /// `zuletzt.txt`, nach [`App::restore_raster`]; Zellen ohne Angabe
    /// behalten den Standard.
    pub fn restore_indicators(&mut self, chosen: &[(usize, Vec<Indicator>)]) {
        let Some(w) = self.windows.last_mut() else {
            return;
        };
        for (k, list) in chosen {
            if let Some(p) = w.panes.get_mut(*k) {
                p.set_indicators(list);
            }
        }
    }

    /// Darstellung je Zelle des zuletzt angelegten Fensters aus
    /// `zuletzt.txt`, nach [`App::restore_raster`]; Zellen ohne Angabe
    /// behalten Kerzen.
    pub fn restore_chart_styles(&mut self, styles: &[(usize, ChartStyle)]) {
        let Some(w) = self.windows.last_mut() else {
            return;
        };
        for &(k, style) in styles {
            if let Some(p) = w.panes.get_mut(k) {
                p.set_chart_style(style);
            }
        }
    }

    /// Logarithmische Preisskala je Zelle aus `zuletzt.txt`, nach
    /// [`App::restore_raster`].
    pub fn restore_log_panes(&mut self, log_panes: &[usize]) {
        let Some(w) = self.windows.last_mut() else {
            return;
        };
        for &k in log_panes {
            if let Some(p) = w.panes.get_mut(k) {
                p.set_log_scale_initial(true);
            }
        }
    }

    /// Neues Raster für das Fenster `i`. Neue Zellen nehmen die nächsten
    /// Symbole der Watchlist nach dem der aktiven Zelle, die im Fenster
    /// noch fehlen, in deren Kerzengröße; reicht die Liste nicht, wiederholt
    /// sich der Chart der aktiven Zelle. Beim Schrumpfen fallen die hinteren
    /// Zellen weg.
    fn set_grid(&mut self, i: usize, grid: Grid) {
        let Some(w) = self.windows.get(i) else { return };
        if grid == w.grid || !w.can_switch() {
            return;
        }
        let (n, have) = (grid.count(), w.panes.len());
        if n > have {
            let active = w.current();
            let bar_size = active.bar_size().unwrap_or(BarSize::M5);
            let sync_symbol = w.sync_symbol;
            let shown: Vec<Item> = w.panes.iter().filter_map(Pane::current_item).collect();
            let items = if sync_symbol {
                Vec::new()
            } else {
                self.watchlist
                    .fill(active.current_item().as_ref(), &shown, n - have)
            };
            let copy = pane_request(active);
            // Eine Formel zählt je Ticker.
            let needed: usize = (0..n - have)
                .map(|k| {
                    items.get(k).map_or_else(
                        || request_streams(&copy),
                        |it| it.formula().map_or(1, |f| f.symbols().len()),
                    )
                })
                .sum();
            if self.charts() + needed > MAX_CHARTS {
                log::warn!(
                    "Höchstens {MAX_CHARTS} Charts: Raster {} geht nicht",
                    grid.label()
                );
                return;
            }
            for k in 0..n - have {
                let pane = match items.get(k) {
                    Some(item) => self.spec_pane(&item.chart_spec(bar_size), false),
                    None => self.copy_pane(copy.clone(), false),
                };
                match pane {
                    Ok(p) => self.windows[i].panes.push(p),
                    Err(e) => {
                        log::error!("{e}");
                        // Zurück auf die Zellen, die es schon gibt.
                        for mut p in self.windows[i].panes.drain(have..) {
                            close_pane(&mut p);
                        }
                        return;
                    }
                }
            }
        } else {
            for mut p in self.windows[i].panes.drain(n..) {
                self.alerts.clear_source(PriceSource::Chart(p.id));
                close_pane(&mut p);
            }
        }
        let w = &mut self.windows[i];
        log::info!("Fenster {}: Raster {}", w.id, grid.label());
        w.abort_drag(&mut self.drawings);
        w.grid = grid;
        if grid == Grid::ONE {
            w.sync_symbol = false;
            w.synced_symbol_kept = None;
            w.sync_crosshair = true;
        }
        w.active = w.active.min(n - 1);
        w.pressed = None;
        w.hover = None;
        w.left_from = None;
        w.layout_open = false;
        w.hover_layout = None;
        w.close_context_menu();
        w.hover_log = None;
        w.hover_jump = None;
        w.draft = None;
        w.hovered_drawing = None;
        w.measure = None;
        let active_key = w.current().drawing_key();
        if w.selected_drawing
            .as_ref()
            .is_some_and(|(k, _)| active_key.as_deref() != Some(k.as_str()))
        {
            w.selected_drawing = None;
        }
        w.list_reveal = true;
        for p in &mut w.panes {
            p.raster = grid != Grid::ONE;
            p.drawn_cross = None;
        }
        w.apply_min_size();
        w.make_room();
        w.rehit();
        w.show_title();
        w.want_frame();
        self.save();
        self.sync_prefetch(false);
        self.sync_chart_sources();
        self.sync_option_quotes();
        self.sync_weekend_quotes();
    }

    fn next_id(&mut self) -> u64 {
        let id = self.ids.get();
        self.ids.set(id + 1);
        id
    }

    /// Legt Worker an der gemeinsamen Verbindung an, mit neuer Nummer: für
    /// die Teile einer Formel und den Weg zurück zu einem Symbol. `None`
    /// ohne Verbindung und beim Mitschnitt.
    fn starter(&self) -> Option<Starter> {
        let hub = self.setup.as_ref().map(|s| s.hub.clone())?;
        if hub.is_exclusive() {
            return None;
        }
        let proxy = self.proxy.clone();
        let ids = self.ids.clone();
        Some(Rc::new(move |request: LiveRequest| {
            let id = ids.get();
            ids.set(id + 1);
            log::info!(
                "Chart {id}: {} {}",
                spec_symbol(&request.spec),
                request.bar_size.as_str()
            );
            let proxy = proxy.clone();
            let worker = Worker::start(hub.clone(), request, move |event| {
                proxy
                    .send_event(UserEvent::Live { chart: id, event })
                    .is_ok()
            })
            .map_err(|e| format!("Live-Thread nicht gestartet: {e}"))?;
            Ok((id, worker))
        }))
    }

    /// Speichert alle Live-Fenster nach `zuletzt.txt`, beendet ihre Worker
    /// ohne zu warten und speichert bei `--record` die Reihe. `Err`, wenn ein
    /// Speichern der Reihe scheiterte. Läuft einmal, am Ende der Schleife
    /// (`exiting`): Nach Befehl + Q oder beim Abmelden beendet macOS das
    /// Programm, ohne dass `run_app` zurückkehrt. Ein weiterer Aufruf gibt
    /// nur das Ergebnis.
    pub fn close_live(&mut self) -> Result<(), String> {
        if let Some(result) = &self.closed {
            return result.clone();
        }
        let result = self.finish_live();
        self.journal = None;
        self.closed = Some(result.clone());
        result
    }

    fn finish_live(&mut self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.mobile = mobile::Mobile::default();
        }
        self.save();
        if let Some(q) = self.quotes.as_mut() {
            q.close();
        }
        if let Some(p) = self.prefetch.as_mut() {
            p.close();
        }
        if let Some(b) = self.backfill.as_mut() {
            b.close();
        }
        if let Some(p) = self.positions.as_mut() {
            p.close();
        }
        if let Some(o) = self.option_quotes.as_mut() {
            o.close();
        }
        if let Some(s) = self.search.as_mut() {
            s.close();
        }
        if let Some(w) = self.weekend.as_mut() {
            w.close();
        }
        let mut result = Ok(());
        for p in self.windows.iter_mut().flat_map(|w| &mut w.panes) {
            if let Some(f) = p.formula.as_mut() {
                f.stop();
            }
            if let Some(live) = p.live.as_mut()
                && let Err(e) = live.close()
            {
                log::error!("{e}");
                result = result.and(Err(e));
            }
        }
        // Die Threads der Streams speichern beim Ende selbst; das Programm
        // wartet nicht auf sie, also hier (Codex Leistung R1).
        if let Some(setup) = &self.setup {
            setup.hub.flush();
        }
        result
    }

    /// Meldung, falls das Programm wegen eines Fehlers endete.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Die Fenster für `zuletzt.txt`, in der Reihenfolge des Öffnens.
    fn layout(&self) -> Option<Zuletzt> {
        let setup = self.setup.as_ref()?;
        let windows: Vec<Saved> = self.windows.iter().filter_map(ChartWindow::saved).collect();
        (!windows.is_empty()).then(|| Zuletzt {
            host: setup.host.clone(),
            port: setup.port,
            windows,
        })
    }

    fn save(&self) {
        if let Some(z) = self.layout() {
            z.save();
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, message: String) {
        log::error!("{message}");
        self.failure.get_or_insert(message);
        for w in &mut self.windows {
            w.gfx = None;
        }
        event_loop.exit();
    }

    /// Erzeugt Fenster und Grafik des Charts an der Stelle `i`.
    fn open(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        let w = &mut self.windows[i];
        match w.start(event_loop, &self.proxy, &mut self.gpu) {
            Ok(mut g) => {
                g.renderer
                    .set_palette(Palette::of_theme(self.settings.theme));
                g.want_frame();
                w.gfx = Some(g);
                w.track_frame();
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    /// Neues Fenster mit dem Chart des Fensters `i`, leicht versetzt.
    fn new_window(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        if self.windows.len() >= MAX_WINDOWS {
            log::warn!("Höchstens {MAX_WINDOWS} Fenster");
            return;
        }
        let source = &self.windows[i];
        if !source.can_switch() {
            return;
        }
        // Der Chart der aktiven Zelle, allein. Ohne geladenen Chart
        // (Tippfehler von der Kommandozeile) gilt das neue Fenster erst mit
        // seinem ersten Snapshot (Codex Mehrere Charts R1).
        let copy = pane_request(source.current());
        if self.charts() + request_streams(&copy) > MAX_CHARTS {
            log::warn!("Höchstens {MAX_CHARTS} Charts");
            return;
        }
        let continuous = source.current().continuous();
        let place = source.frame.map(|f| Frame {
            x: f.x + CASCADE,
            y: f.y + CASCADE,
            ..f
        });
        let list = source.list;
        let added = self.copy_pane(copy, continuous).map(|pane| {
            let mut w = ChartWindow::new(self.next_id(), pane, place);
            w.list = list;
            self.windows.push(w);
        });
        match added {
            Ok(()) => {
                self.open(event_loop, self.windows.len() - 1);
                self.save();
                self.sync_prefetch(false);
                self.sync_chart_sources();
                self.sync_option_quotes();
                self.sync_weekend_quotes();
            }
            Err(e) => log::error!("{e}"),
        }
    }

    /// Beendet das Programm (Strg + Q); alle Fenster bleiben in `zuletzt.txt`.
    fn quit(&mut self, event_loop: &ActiveEventLoop) {
        for w in &mut self.windows {
            w.abort_drag(&mut self.drawings);
            for p in &mut w.panes {
                p.halt();
            }
            w.gfx = None;
        }
        event_loop.exit();
    }

    /// Schließt das Fenster `i`. Das letzte beendet das Programm; es bleibt
    /// dabei in `zuletzt.txt`, gespeichert wird nach der Schleife.
    fn close_window(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        if self.windows[i].abort_drag(&mut self.drawings) {
            for w in &mut self.windows {
                w.want_frame();
            }
        }
        if self.windows.len() == 1 {
            // Nur anhalten; gespeichert wird nach der Schleife, damit das
            // Fenster sofort zugeht (Codex S5 R1).
            let w = &mut self.windows[i];
            for p in &mut w.panes {
                p.halt();
            }
            w.gfx = None;
            event_loop.exit();
            return;
        }
        let mut w = self.windows.remove(i);
        #[cfg(target_os = "macos")]
        self.mobile_panel_closed();
        w.gfx = None;
        for p in &mut w.panes {
            self.alerts.clear_source(PriceSource::Chart(p.id));
            close_pane(p);
        }
        log::info!("Fenster {} geschlossen", w.id);
        self.sync_market();
        for other in &mut self.windows {
            if other.dashboard.page.is_some() {
                other.want_frame();
            }
        }
        self.save();
        self.sync_prefetch(false);
        self.sync_chart_sources();
        self.sync_option_quotes();
        self.sync_weekend_quotes();
    }
}

/// Lage am Mac in logischen Punkten (ein Koordinatenraum für alle
/// Bildschirme), unter Windows in Pixeln des Desktops: Dort hat jeder
/// Bildschirm seine Skalierung, und winit rechnete eine logische Lage mit
/// der Skalierung des neuen Fensters um (Codex Mehrere Charts R1).
const LOGICAL_POSITION: bool = cfg!(target_os = "macos");

/// Lage und Größe, wie sie beim Öffnen wieder gesetzt werden: am Mac die
/// Lage der Innenfläche, unter Windows die des Rahmens (winit
/// `with_position`); die Größe der Innenfläche in logischen Punkten.
/// `None` bei Größe 0.
/// Offene Positionen und die Kennzahlen ihrer Optionen, zuletzt gemeldet.
#[derive(Debug, Default)]
pub(super) struct Portfolio {
    pub(super) holdings: Vec<Holding>,
    /// Je conId der Option.
    pub(super) greeks: HashMap<i64, OptionGreeks>,
}

/// Optionen der Positionen, für die der Kennzahlen-Thread Abos hält: nur
/// solche, deren Basiswert einer der offenen Charts `charts` zeigt
/// ([`belongs_to`]), in der Reihenfolge der Positionen. So belegen
/// Kennzahlen Kurszeilen nur für sichtbare Charts, nicht für das ganze
/// Depot. Bei `positions` aus (Schalter „Positionen“) keine: Die
/// Kennzahlen stehen nur an Linien, die dann fehlen.
fn option_list(
    holdings: &[Holding],
    charts: &[&kw_core::Instrument],
    positions: bool,
) -> Vec<OptionListed> {
    if !positions {
        return Vec::new();
    }
    holdings
        .iter()
        .filter(|h| charts.iter().any(|c| belongs_to(h, c)))
        .filter_map(OptionListed::of)
        .collect()
}

/// Kennzahlen aus dem Stand des Threads, je conId.
fn greeks_of(quotes: &[OptionQuote]) -> HashMap<i64, OptionGreeks> {
    quotes
        .iter()
        .map(|q| {
            (
                q.con_id,
                OptionGreeks {
                    con_id: q.con_id,
                    implied_vol: q.implied_vol,
                    delta: q.delta,
                    gamma: q.gamma,
                    theta: q.theta,
                    model_price: q.model_price,
                    underlying_price: q.underlying_price,
                    bid: q.bid,
                    ask: q.ask,
                    last: q.last,
                    delayed: q.delayed,
                    stale: q.stale,
                },
            )
        })
        .collect()
}

fn frame_of(window: &Window) -> Option<Frame> {
    let scale = window.scale_factor();
    let position = if LOGICAL_POSITION {
        window.inner_position().ok()?.to_logical::<f64>(scale)
    } else {
        let p = window.outer_position().ok()?;
        winit::dpi::LogicalPosition::new(f64::from(p.x), f64::from(p.y))
    };
    let size = window.inner_size().to_logical::<f64>(scale);
    (size.width > 0.0 && size.height > 0.0).then_some(Frame {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

/// `true`, wenn der obere Rand des Fensters auf einem der Bildschirme
/// liegt; sonst (Bildschirm abgesteckt) wählt das System die Lage.
fn on_screen(event_loop: &ActiveEventLoop, f: &Frame) -> bool {
    let (x, y) = (f.x + 40.0, f.y + 10.0);
    event_loop.available_monitors().any(|m| {
        let scale = if LOGICAL_POSITION {
            m.scale_factor()
        } else {
            1.0
        };
        let p = m.position().to_logical::<f64>(scale);
        let size = m.size().to_logical::<f64>(scale);
        (p.x..p.x + size.width).contains(&x) && (p.y..p.y + size.height).contains(&y)
    })
}

/// Anfrage eines Charts zum Kopieren: Instrument, Monat, Kerzengröße, der
/// Chart zum Speichern und bei einer Formel ihr Chart (dann gelten
/// Instrument und Monat nicht).
type PaneRequest = (
    InstrumentSpec,
    Option<String>,
    BarSize,
    Option<ChartSpec>,
    Option<ChartSpec>,
);

fn pane_request(p: &Pane) -> PaneRequest {
    if let Some(f) = p.formula.as_ref() {
        return (
            InstrumentSpec::parse(DEFAULT_SYMBOL, None),
            None,
            f.bar_size(),
            f.kept().cloned(),
            Some(f.chart_spec()),
        );
    }
    match p.live.as_ref() {
        Some(live) => {
            let (spec, month, bar_size) = live.request();
            (spec, month, bar_size, live.kept().cloned(), None)
        }
        None => (
            InstrumentSpec::parse(DEFAULT_SYMBOL, None),
            None,
            BarSize::M5,
            None,
            None,
        ),
    }
}

/// Reihen bei IB für einen Chart `symbol` ([`ChartSpec::symbol`]): eine je
/// Ticker einer Formel.
pub(super) fn spec_streams(symbol: &str) -> usize {
    marked_formula(symbol).map_or(1, |f| f.symbols().len())
}

/// Reihen bei IB für eine Kopie von `copy`.
fn request_streams(copy: &PaneRequest) -> usize {
    copy.4.as_ref().map_or(1, |f| spec_streams(&f.symbol))
}

/// Beendet den Worker eines Charts, ohne zu warten.
fn close_pane(p: &mut Pane) {
    if let Some(f) = p.formula.as_mut() {
        f.stop();
    }
    if let Some(live) = p.live.as_mut()
        && let Err(e) = live.close()
    {
        log::error!("{e}");
    }
}

/// Sammelt die Kerzenindex-Geometrien aller offenen Zellen zu `symbol`
/// (je Kerzengröße einmal, aktive Zellen zuerst), damit liniengekoppelte
/// Alarme exakt in ihrer Ursprungs-Kerzengröße ausgewertet werden.
/// Höchstens so viele Symbole bekommen nur wegen eines Alarms ein Kursabo
/// (zusätzlich zu den [`watchlist::MAX_ITEMS`] der Watchlist).
pub const MAX_ALERT_QUOTES: usize = 20;

/// [`App::quote_list`] ohne App: Watchlist zuerst, dann Alarm-Symbole ohne
/// eigene Zeile (Groß-/Kleinschreibung egal), höchstens
/// [`MAX_ALERT_QUOTES`]. Schlüssel, die keine Watchlist-Zeile werden
/// könnten, fallen weg.
fn quote_list_for(list: &Watchlist, alert_symbols: &[String]) -> Vec<Listed> {
    let mut out = list.listed();
    // Im Takt des Hintergrunds wie die Zeilen nur aus dem Depot: Sie sollen
    // Start und Wiederverbindung der Charts nicht bremsen (Codex Abschluss R1).
    let extra: Vec<Listed> = alert_symbols
        .iter()
        .filter(|k| !out.iter().any(|l| l.key.eq_ignore_ascii_case(k)))
        .filter_map(|k| Item::parse(k))
        .take(MAX_ALERT_QUOTES)
        .map(|i| Listed {
            key: i.key(),
            spec: i.spec(),
            background: true,
        })
        .collect();
    out.extend(extra);
    out
}

/// Führt `known` (schon gemeldete Nur-Alarm-Symbole ohne Echtzeitkurs) mit
/// dem Stand `rows` nach und gibt die neu betroffenen als `"KEY Grund"`
/// zurück. Ein Symbol fällt aus `known`, sobald es wieder frische
/// Echtzeitkurse hat; veraltete oder wartende Zeilen ändern nichts.
fn track_quote_problems(
    rows: &[QuoteRow],
    alert_only: &[String],
    known: &mut Vec<String>,
) -> Vec<String> {
    // Wer kein Nur-Alarm-Symbol mehr ist (etwa jetzt in der Watchlist),
    // fällt heraus und wird bei einem späteren Ausfall wieder gemeldet
    // (Codex Abschluss R3).
    known.retain(|k| alert_only.iter().any(|a| a.eq_ignore_ascii_case(k)));
    let mut fresh = Vec::new();
    for row in rows {
        if !alert_only.iter().any(|k| k.eq_ignore_ascii_case(&row.key)) {
            continue;
        }
        let problem = match row.status {
            QuoteStatus::Failed(reason) => Some(reason),
            QuoteStatus::Live if row.delayed && !row.stale => Some("nur verzögert"),
            QuoteStatus::Live if !row.stale => None,
            _ => continue,
        };
        let seen = known.iter().position(|k| k.eq_ignore_ascii_case(&row.key));
        match (problem, seen) {
            (Some(reason), None) => {
                known.push(row.key.clone());
                fresh.push(format!("{} {reason}", row.key));
            }
            (None, Some(i)) => {
                known.remove(i);
            }
            _ => {}
        }
    }
    fresh
}

/// Alarm-Symbole ohne Kursabo in `keys` (Schlüssel, die keine Zeile werden
/// könnten, zählen nicht).
fn uncovered_alert_symbols(keys: &[String], alert_symbols: &[String]) -> Vec<String> {
    alert_symbols
        .iter()
        .filter(|s| Item::parse(s).is_some())
        .filter(|s| !keys.iter().any(|k| k.eq_ignore_ascii_case(s)))
        .cloned()
        .collect()
}

fn geoms_for_symbol<'a>(windows: &'a [ChartWindow], symbol: &str) -> Vec<AlertGeom<'a>> {
    let mut out: Vec<AlertGeom<'a>> = Vec::new();
    for w in windows {
        let order = std::iter::once(w.active).chain((0..w.panes.len()).filter(|&k| k != w.active));
        for k in order {
            if let Some(p) = w.panes.get(k)
                && p.alert_key()
                    .is_some_and(|ak| ak.eq_ignore_ascii_case(symbol))
                && !p.chart.bars.is_empty()
            {
                let bar_seconds = p.bar_size_effective().seconds();
                if !out.iter().any(|g| g.bar_seconds == bar_seconds) {
                    out.push(p.alert_geom());
                }
            }
        }
    }
    out
}

fn tick_for_symbol(windows: &[ChartWindow], symbol: &str) -> Option<Tick> {
    windows
        .iter()
        .flat_map(|w| &w.panes)
        .find(|p| {
            p.alert_key()
                .is_some_and(|ak| ak.eq_ignore_ascii_case(symbol))
        })
        .and_then(Pane::tick)
}
