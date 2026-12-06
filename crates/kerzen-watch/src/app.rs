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

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::chart::MIN_WINDOW_LOGICAL;
use kw_core::holdings::{depot_targets, held_symbols};
use kw_core::price_lines::{HIT_LOGICAL, line_at, snap};
use kw_core::raster::{self, Grid};
use kw_core::sidebar::sidebar_width_logical;
use kw_core::toolbar::{RasterField, ToolbarHit};
use kw_core::weekend::{anchor_time_of, weekend_window};
use kw_core::{
    BarSize, Holding, Input, PlotRect, Pointer, Settings, SettingsHit, SettingsLayout,
    SidebarLayout, TextMetrics, Theme, ToolbarLayout, menu_mark_scene, settings_scene,
    sidebar_scene,
};
use kw_hl::worker::{ChartWatch, QuoteRef, QuoteWatch, WeekendEvent, WeekendWorker};
use kw_ib::backfill::{Backfill, OlderBars};
use kw_ib::hub::Hub;
use kw_ib::positions::PositionWorker;
use kw_ib::prefetch::Prefetcher;
use kw_ib::quotes::{QuoteRow, QuoteWorker};
use kw_ib::search::{SearchResult, SearchWorker};
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker};
use kw_render::gpu::{self, Configured};
use kw_render::{Palette, Renderer, TARGET_FORMAT};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::chart::Chart;
use crate::entry::{Entry, Wish, choice_of};
use crate::frame::{Acquire, FramePolicy};
use crate::input;
use crate::lines::{Drag, ManualLines};
use crate::live::{Live, spec_symbol};
use crate::pace::{self, AutoPan};
use crate::pane::{self, Extras, Pane};
use crate::timing;
use crate::watchlist::{self, GroupId, Item, Slot, Watchlist};
use crate::zuletzt::{ChartSpec, DEFAULT_SYMBOL, Frame, MAX_WINDOWS, Saved, Zuletzt};

/// Ereignisse von außerhalb der Schleife.
#[derive(Debug)]
pub enum UserEvent {
    /// Das Grafikgerät ist verloren: das gemeinsame (`None`) oder das
    /// eigene des Fensters mit der Nummer `chart`.
    DeviceLost { chart: Option<u64>, reason: String },
    /// Vom Worker des Live-Charts mit der Nummer `chart`.
    Live { chart: u64, event: LiveEvent },
    /// Stand der Kurse der Watchlist.
    Quotes(Vec<QuoteRow>),
    /// Ältere Kerzen für ein Fenster (Funktion „Schneller“).
    Older(OlderBars),
    /// Stand der offenen Positionen (Funktion „Optionen im Chart“).
    Holdings(Vec<Holding>),
    /// Treffer der Tickersuche (Paket 2).
    Search(SearchResult),
    /// Wochenenddaten aus Hyperliquid (Charts und Watchlist).
    Weekend(WeekendEvent),
    /// Vorlader hat eine IB-Cache-Reihe (`!= 1W`) für `con_id` gespeichert
    /// oder am Wochenende aufgefrischt.
    Prefetched(i64),
}

/// Änderung der Watchlist oder der eigenen Linien aus einem Fenster; sie
/// gilt für alle.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ListAction {
    Add(Item),
    Remove(Item),
    /// Gruppe aktiv machen, neu, falls es sie nicht gibt (`#Name`).
    Group(String),
    /// Klick auf eine Überschrift der Leiste.
    Toggle(GroupId),
    /// Tickersuche nach dem getippten Text; ändert die Watchlist nicht.
    Search(String),
    /// Eigene Linien geändert: speichern, alle Fenster neu zeichnen.
    Lines,
    /// Raster des Fensters ändern (Paket 3); braucht die App für neue
    /// Worker, die Grenze und die Watchlist.
    Raster(Grid),
    /// Feld „alle“ umgeschaltet: `zuletzt.txt` neu schreiben.
    SameSize,
    /// Farben im Menü der Einstellungen gewählt: gilt für alle Fenster.
    Theme(Theme),
    /// Wochenendhandel im Menü der Einstellungen umgeschaltet.
    Weekend(bool),
}

/// Versatz eines neuen Fensters gegen seine Vorlage, in logischen Punkten.
pub const CASCADE: f64 = 30.0;
/// Größe eines Fensters ohne gespeicherte Größe.
pub const DEFAULT_SIZE: (f64, f64) = (1200.0, 700.0);

/// Instanz, Adapter, Gerät und Warteschlange, geteilt von allen Fenstern,
/// deren Oberfläche der Adapter bedienen kann.
struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Vom Rückruf des Geräts gesetzt, sobald es verloren ist.
    lost: Arc<AtomicBool>,
}

impl Gpu {
    /// Adapter passend zu `surface`, Gerät und Rückrufe. `owner`: das
    /// Fenster, dem das Gerät allein gehört; `None` für das gemeinsame.
    fn new(
        instance: wgpu::Instance,
        surface: &wgpu::Surface<'_>,
        proxy: &EventLoopProxy<UserEvent>,
        owner: Option<u64>,
    ) -> Result<Gpu, String> {
        let adapter = gpu::adapter(&instance, Some(surface)).map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        log::info!("{}", gpu::describe_kind(&info));
        log::debug!("{}", gpu::describe(&info));
        if info.device_type == wgpu::DeviceType::Cpu {
            log::warn!("Software-Adapter: Bild und Tempo entsprechen nicht der Grafikkarte");
        }
        let (device, queue) = gpu::device(&adapter).map_err(|e| e.to_string())?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| {
            log::error!("Grafikfehler, Bild ausgelassen: {e}");
        }));
        let proxy = proxy.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let mark = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            mark.store(true, Ordering::SeqCst);
            let _ = proxy.send_event(UserEvent::DeviceLost {
                chart: owner,
                reason: format!("{reason:?} {message}"),
            });
        });
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
            lost,
        })
    }
}

/// Alles, was zum Fenster und zur GPU gehört.
struct Gfx {
    window: Arc<Window>,
    gpu: Rc<Gpu>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    renderer: Renderer,
    policy: FramePolicy,
}

impl Gfx {
    fn device_lost(&self) -> bool {
        self.gpu.lost.load(Ordering::SeqCst)
    }

    /// Geprüfte Konfiguration mit der aktuellen Größe; merkt sich das Ergebnis.
    fn configure(&mut self) -> bool {
        let result = gpu::configure_surface(&self.gpu.device, &self.surface, &self.config);
        if self.device_lost() {
            // Die Fehlerbereiche melden dann nichts; die Oberfläche gilt als
            // nicht konfiguriert, `redraw` beendet das Programm.
            self.configured = false;
            return false;
        }
        match result {
            Configured::Done => self.configured = true,
            Configured::Empty => self.configured = false,
            Configured::Failed(e) => {
                log::warn!("Oberfläche nicht konfiguriert, Bild ausgelassen: {e}");
                self.configured = false;
            }
        }
        self.configured
    }

    /// Ein neues Bild ist nötig: merken und anfordern.
    fn want_frame(&mut self) {
        self.policy.want_frame();
        self.window.request_redraw();
    }
}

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

/// Ein Fenster mit seinen Charts im Raster.
struct ChartWindow {
    /// Nummer des Fensters (eigene Grafik bei verlorenem Gerät).
    id: u64,
    /// Charts in Lesereihenfolge; immer so viele, wie das Raster Zellen
    /// hat.
    panes: Vec<Pane>,
    grid: Grid,
    /// Zelle, auf die Watchlist, Tastatur und Titel wirken.
    active: usize,
    /// Vorwahlen des Rasters in der Leiste der ersten Zelle offen.
    raster_open: bool,
    /// Feld „alle“: Eine Kerzengröße gilt für alle Zellen (Wunsch nach dem
    /// Live-Test).
    same_size: bool,
    /// Menü der Einstellungen offen ([`kw_core::settings`]).
    settings_open: bool,
    /// Zelle, in der die Maustaste gedrückt wurde: Bewegung, Rad und
    /// Loslassen gehen bis zum Loslassen dorthin.
    pressed: Option<usize>,
    /// Zelle, in der die Maus zuletzt stand.
    hover: Option<usize>,
    /// Zelle, die die Maus beim Verlassen des Fensters zuletzt hatte; nur
    /// sie bekommt den Wiedereintritt (sonst stünde unter Windows in jeder
    /// Zelle ein altes Fadenkreuz).
    left_from: Option<usize>,
    /// Zuletzt ans Fenster gegebene Mindestgröße.
    min_applied: Option<(f64, f64)>,
    /// Bilder ohne Text in Folge.
    text_failures: u32,
    gfx: Option<Gfx>,
    frames: u64,
    /// Getipptes Symbol, Kerzengröße oder Raster.
    entry: Entry,
    modifiers: ModifiersState,
    /// Lage beim Öffnen.
    place: Option<Frame>,
    /// Lage und Größe für `zuletzt.txt`, nachgeführt beim Bewegen und bei
    /// jeder Größenänderung.
    frame: Option<Frame>,
    /// Watchlist-Leiste eingeblendet.
    list: bool,
    /// Letzte Mausposition im Fenster, physisch; `None` draußen.
    mouse: Option<(f64, f64)>,
    /// Mausposition beim Verlassen des Fensters.
    left_at: Option<(f64, f64)>,
    /// Die Maus steht auf der Leiste (Pfeil statt Fadenkreuz).
    over_list: bool,
    /// Die Maus steht auf einer Leiste der Kerzengrößen.
    over_bar: bool,
    /// Erste gezeigte Zeile der Leiste (Blättern in langen Listen).
    list_first: usize,
    /// Beim nächsten Bild die Zeile des Charts in den sichtbaren Teil holen.
    list_reveal: bool,
    /// Angefangene Zeile beim Blättern mit dem Touchpad, physisch.
    list_scroll_px: f64,
    /// Die Maus zeigt den Doppelpfeil einer eigenen Linie.
    over_line: bool,
    /// Zählt jeden Symbol- oder Kerzengrößenwechsel einer Zelle (vermeidet
    /// Watch-Scans bei bloßer Mausbewegung oder Neuzeichnen).
    switch_seq: u64,
}

impl ChartWindow {
    fn new(id: u64, pane: Pane, place: Option<Frame>) -> ChartWindow {
        ChartWindow {
            id,
            panes: vec![pane],
            grid: Grid::ONE,
            active: 0,
            raster_open: false,
            same_size: false,
            settings_open: false,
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
            mouse: None,
            left_at: None,
            over_list: false,
            over_bar: false,
            list_first: 0,
            list_reveal: true,
            list_scroll_px: 0.0,
            over_line: false,
            switch_seq: 0,
        }
    }

    /// Ein neues Bild.
    fn want_frame(&mut self) {
        if let Some(g) = self.gfx.as_mut() {
            g.want_frame();
        }
    }

    /// Der Chart der aktiven Zelle.
    fn current(&self) -> &Pane {
        &self.panes[self.active]
    }

    /// Live-Charts, die wechseln können (kein Mitschnitt, keine Testdatei).
    fn can_switch(&self) -> bool {
        self.panes.first().is_some_and(Pane::can_switch)
    }

    fn scale(&self) -> Option<f64> {
        Some(self.gfx.as_ref()?.window.scale_factor())
    }

    /// Kleinste Größe in logischen Punkten, ab der jede Zelle ihre
    /// Mindestgröße hat: bei einem Chart die des Charts, im Raster je
    /// Spalte und Zeile die größte Mindestgröße einer Zelle.
    fn min_size(&self) -> (f64, f64) {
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

    /// Gibt eine neue Mindestgröße ans Fenster; ist es kleiner, wächst es
    /// mit.
    fn apply_min_size(&mut self) {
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
    fn make_room(&self) {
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
    fn show_title(&self) {
        if let Some(g) = self.gfx.as_ref() {
            g.window.set_title(&self.current().chart.title);
        }
    }

    /// Lage der Watchlist-Leiste; `None`, wenn sie fehlt: ausgeblendet,
    /// kein Wechsel möglich (Testdatei, Mitschnitt) oder das Fenster zu
    /// schmal, damit den Charts ihre Mindestbreite bleibt.
    fn sidebar(&self) -> Option<SidebarLayout> {
        if !self.list || !self.can_switch() {
            return None;
        }
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let l = SidebarLayout::new(size.width, size.height, scale, self.panes[0].axes.metrics)?;
        (f64::from(l.chart_width()) / scale + 0.5 >= self.min_size().0).then_some(l)
    }

    /// Fläche aller Charts neben der Leiste, physisch.
    fn area(&self) -> Option<PlotRect> {
        let size = self.gfx.as_ref()?.window.inner_size();
        let width = self
            .sidebar()
            .map_or(size.width, |l| l.chart_width().min(size.width));
        Some(PlotRect {
            x0: 0,
            y0: 0,
            width,
            height: size.height,
        })
    }

    /// Zellen der Charts, physisch, in Lesereihenfolge; leer, wenn das
    /// Fenster zu klein ist (etwa minimiert).
    fn cells(&self) -> Vec<PlotRect> {
        match (self.area(), self.scale()) {
            (Some(area), Some(scale)) => {
                raster::cells(area, self.grid, raster::separator_px(scale))
            }
            _ => Vec::new(),
        }
    }

    /// Feld des Rasters in der Leiste der ersten Zelle.
    fn raster_field(&self, i: usize) -> Option<RasterField> {
        (i == 0 && self.can_switch()).then_some(RasterField {
            grid: self.grid,
            open: self.raster_open,
            sync: self.same_size,
        })
    }

    /// Leiste der Kerzengrößen der Zelle `i`; in der ersten mit dem Feld
    /// des Rasters, wenn auch die geöffneten Vorwahlen passen (sie sind
    /// breiter), sonst ohne (Codex Raster R1). Kostet „alle“ die letzte
    /// Zeile, bleibt die Leiste ohne Rasterfeld.
    fn toolbar(&self, i: usize, cell: PlotRect, scale: f64) -> Option<ToolbarLayout> {
        let pane = self.panes.get(i)?;
        match self.raster_field(i) {
            Some(r)
                if pane
                    .toolbar(cell, scale, Some(RasterField { open: true, ..r }))
                    .is_some() =>
            {
                pane.toolbar(cell, scale, Some(r))
                    .or_else(|| pane.toolbar(cell, scale, None))
            }
            _ => pane.toolbar(cell, scale, None),
        }
    }

    /// Menü der Einstellungen mitten im Fenster; `None`, wenn es nicht
    /// passt oder es keine Grafik gibt.
    fn settings_layout(&self, settings: &Settings) -> Option<SettingsLayout> {
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        SettingsLayout::new(
            size.width,
            size.height,
            window.scale_factor(),
            self.panes[0].axes.metrics,
            settings,
        )
    }

    /// Menü der Einstellungen auf oder zu.
    fn toggle_settings(&mut self) {
        self.settings_open = !self.settings_open;
        self.want_frame();
    }

    /// Zelle unter der Maus mit ihrer Lage, außer über der Watchlist.
    fn under_mouse(&self, cells: &[PlotRect]) -> Option<(usize, PlotRect)> {
        let (x, y) = self.mouse?;
        if self.sidebar().is_some_and(|l| l.contains(x)) {
            return None;
        }
        let i = raster::cell_at(cells, x, y)?;
        Some((i, cells[i]))
    }

    /// Macht die Zelle `i` aktiv: Titel, Watchlist und Rahmen folgen.
    fn activate(&mut self, i: usize) {
        if i == self.active || i >= self.panes.len() {
            return;
        }
        self.active = i;
        self.list_reveal = true;
        self.show_title();
        self.want_frame();
    }

    /// Eigene Linie unter der Maus: Zelle und Nummer.
    fn line_hit(&mut self, lines: &ManualLines, cells: &[PlotRect]) -> Option<(usize, usize)> {
        let (i, cell) = self.under_mouse(cells)?;
        let scale = self.scale()?;
        let at = pane::local_point(self.mouse?, cell);
        let index = self.panes[i].line_hit(lines, at, cell, scale)?;
        Some((i, index))
    }

    /// Eigene Linien mit der Maus: Alt + Klick setzt eine Linie oder
    /// entfernt die getroffene, Drücken auf einer Linie beginnt das Ziehen,
    /// Loslassen beendet es. Gezogen wird in der Zelle, in der es begann.
    /// `Some`, wenn das Ereignis damit erledigt ist (der Chart verschiebt
    /// sich dann nicht); darin die Änderung für alle Fenster.
    fn line_input(
        &mut self,
        event: &WindowEvent,
        lines: &mut ManualLines,
        cells: &[PlotRect],
    ) -> Option<Option<ListAction>> {
        let scale = self.scale()?;
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (i, cell) = self.under_mouse(cells)?;
                let (x, y) = pane::local_point(self.mouse?, cell);
                let alt = self.modifiers.alt_key();
                let pane = &mut self.panes[i];
                let key = pane.line_key()?;
                let view = pane.view(cell, scale)?;
                let plot = view.plot;
                let inside = x < f64::from(plot.x0) + f64::from(plot.width)
                    && y < f64::from(plot.y0) + f64::from(plot.height);
                if !inside {
                    return None;
                }
                let hit = line_at(lines.get(&key), &view, y, HIT_LOGICAL * scale);
                if alt {
                    let changed = match hit {
                        Some(k) => lines.remove(&key, k),
                        None => lines.add(&key, snap(view.y_to_price(y), pane.chart.min_tick)),
                    };
                    pane.hover_line = None;
                    if changed {
                        self.want_frame();
                    }
                    return Some(changed.then_some(ListAction::Lines));
                }
                let index = hit?;
                let start = *lines.get(&key).get(index)?;
                pane.drag_line = Some(Drag { key, index, start });
                // Bewegung, Rad und Pinch bleiben bis zum Loslassen bei
                // dieser Zelle; der Chart verschiebt sich nicht, denn sein
                // Navigator bekommt kein Drücken (Codex Raster R1).
                self.pressed = Some(i);
                Some(None)
            }
            WindowEvent::CursorMoved { .. } => {
                // Das Fadenkreuz folgt der Maus weiter: nie erledigt.
                let i = self.panes.iter().position(|p| p.drag_line.is_some())?;
                let cell = *cells.get(i)?;
                let (_, y) = pane::local_point(self.mouse?, cell);
                let pane = &mut self.panes[i];
                let d = pane.drag_line.clone()?;
                let view = pane.view(cell, scale)?;
                if lines.set(
                    &d.key,
                    d.index,
                    snap(view.y_to_price(y), pane.chart.min_tick),
                ) {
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
                let d = self.panes.iter_mut().find_map(|p| p.drag_line.take())?;
                let moved = lines
                    .get(&d.key)
                    .get(d.index)
                    .is_some_and(|p| *p != d.start);
                Some(moved.then_some(ListAction::Lines))
            }
            _ => None,
        }
    }

    /// Blättert die Leiste um `rows` Zeilen (positiv: nach unten).
    fn scroll_list(&mut self, rows: i64, list: &Watchlist) {
        let Some(l) = self.sidebar() else { return };
        let n = list.slots().len();
        let first = i64::try_from(self.list_first).unwrap_or(0) + rows;
        let first = l.first_row(n, usize::try_from(first.max(0)).unwrap_or(0), None);
        if first != self.list_first {
            self.list_first = first;
            self.want_frame();
        }
    }

    fn is_window(&self, id: WindowId) -> bool {
        self.gfx.as_ref().is_some_and(|g| g.window.id() == id)
    }

    /// Lage und Größe aus dem Fenster; minimiert (Größe 0) bleibt die alte.
    fn track_frame(&mut self) {
        if let Some(f) = self.gfx.as_ref().and_then(|g| frame_of(&g.window)) {
            self.frame = Some(f);
        }
    }

    /// Fenster für `zuletzt.txt`; ohne Live-Chart keins. Ein Fenster mit
    /// einem Chart gilt erst mit seinem ersten Snapshot (Tippfehler von der
    /// Kommandozeile); im Raster zählen Zellen ohne Snapshot mit ihrer
    /// Anfrage, damit die anderen nicht verloren gehen (Codex Raster R1).
    fn saved(&self) -> Option<Saved> {
        let spec = |p: &Pane| {
            let live = p.live.as_ref()?;
            Some(live.kept().cloned().unwrap_or_else(|| live.chart_spec()))
        };
        let first = self.panes.first()?.live.as_ref()?;
        let chart = match first.kept() {
            Some(c) => c.clone(),
            None if self.grid != Grid::ONE
                && self
                    .panes
                    .iter()
                    .any(|p| p.live.as_ref().is_some_and(|l| l.kept().is_some())) =>
            {
                first.chart_spec()
            }
            None => return None,
        };
        let cells = self.panes[1..].iter().map(spec).collect();
        Some(Saved {
            list: self.list,
            chart,
            frame: self.frame,
            grid: self.grid,
            active: self.active,
            cells,
            same_size: self.same_size,
        })
    }

    /// Fadenkreuze aller Zellen gleich denen des letzten Bildes.
    fn crosses_drawn(&self, cells: &[PlotRect], scale: f64) -> bool {
        self.panes
            .iter()
            .zip(cells)
            .all(|(p, c)| Some(p.cross_key(*c, scale)) == p.drawn_cross)
    }

    /// Eingabe an die Zelle `i`, in deren Koordinaten. Ohne Zellen (Fenster
    /// minimiert) kommen Loslassen, Verlassen und Betreten trotzdem an,
    /// sonst zöge der Chart danach ohne gedrückte Taste (Codex Raster R1).
    fn send(&mut self, i: usize, input: Input, cells: &[PlotRect], scale: f64) -> bool {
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
    fn rehit(&mut self) {
        let cells = self.cells();
        let scale = self.scale().unwrap_or(1.0);
        for i in 0..self.panes.len() {
            self.send(i, Input::CursorLeft, &cells, scale);
        }
        self.hover = None;
        self.left_from = None;
        if let Some((x, y)) = self.mouse {
            let under = self.under_mouse(&cells).map(|(i, _)| i);
            self.route(Input::CursorMoved { x, y }, under, &cells, scale);
        }
    }

    /// Verteilt eine Eingabe auf die Zellen (Modulkopf von [`crate::pane`]):
    /// Bewegung, Rad und Pinch an die Zelle unter der Maus, beim Ziehen an
    /// die, in der es begann; verlässt die Maus eine Zelle, verliert diese
    /// ihr Fadenkreuz. `true`, wenn sich eine Ansicht änderte.
    fn route(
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
                    changed |= self.send(t, input, cells, scale);
                }
            }
        }
        changed
    }

    /// Taste im Live-Chart: tippen, Enter, Escape, Rücktaste; ohne
    /// laufende Eingabe auch ↑/↓, `+` und `-` für die Watchlist. Alles
    /// wirkt auf die aktive Zelle; Entf auf die eigene Linie unter der Maus.
    fn key(
        &mut self,
        event: &KeyEvent,
        list: &Watchlist,
        lines: &mut ManualLines,
    ) -> Option<ListAction> {
        // Bei offenem Menü der Einstellungen wirkt keine Taste auf Chart,
        // Linien oder Watchlist dahinter; Esc schließt es (Codex
        // Einstellungen R1).
        if self.settings_open {
            if event.state == ElementState::Pressed
                && event.logical_key == Key::Named(NamedKey::Escape)
            {
                self.toggle_settings();
            }
            return None;
        }
        if event.state != ElementState::Pressed || !self.can_switch() {
            return None;
        }
        let m = self.modifiers;
        // `#` liegt auf manchen Tastaturen hinter Option bzw. AltGr (unter
        // Windows Strg + Alt); als Zeichen gilt es trotzdem (Codex Paket 2
        // R1).
        let hash = event.text.as_deref() == Some("#");
        if m.super_key() || ((m.control_key() || m.alt_key()) && !hash) {
            return None;
        }
        // Entf oder Rücktaste entfernt die eigene Linie unter der Maus,
        // neu getroffen (nach Alt + Klick ist noch keine markiert, und ein
        // anderes Fenster kann die Linien geändert haben). Nicht während
        // eines Ziehens: Die gezogene Linie würde sonst die Nummer einer
        // anderen tragen (Codex Optionen R1).
        let cells = self.cells();
        if !self.entry.is_active()
            && self.panes.iter().all(|p| p.drag_line.is_none())
            && matches!(
                event.logical_key,
                Key::Named(NamedKey::Delete | NamedKey::Backspace)
            )
            && let Some((i, index)) = self.line_hit(lines, &cells)
            && let Some(key) = self.panes[i].line_key()
        {
            self.panes[i].hover_line = None;
            if lines.remove(&key, index) {
                self.want_frame();
                return Some(ListAction::Lines);
            }
            return None;
        }
        if !self.entry.is_active() {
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
                        self.want_frame();
                        return Some(ListAction::Group(name));
                    }
                    Some(Wish::Raster(grid)) => {
                        self.want_frame();
                        return Some(ListAction::Raster(grid));
                    }
                    Some(wish) => self.switch(wish),
                    None => {}
                }
                self.entry != was
            }
            Key::Named(NamedKey::Escape) => self.entry.cancel(),
            // ↓/↑ wählt in den Treffern der Suche.
            Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
                if self.entry.step(*named == NamedKey::ArrowDown) {
                    self.want_frame();
                }
                return None;
            }
            Key::Named(NamedKey::Backspace) => self.entry.backspace(),
            _ => event
                .text
                .as_deref()
                .is_some_and(|t| self.entry.type_text(t)),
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

    /// Ein neues Bild, falls die Leiste zu sehen ist (neue Kurse oder
    /// Liste).
    fn list_changed(&mut self) {
        if self.sidebar().is_some() {
            self.want_frame();
        }
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße in der aktiven Zelle;
    /// eine Kerzengröße mit „alle“ in jeder Zelle.
    fn switch(&mut self, wish: Wish) {
        match wish {
            Wish::BarSize(size) => self.switch_size(self.active, size),
            wish => self.switch_pane(self.active, wish),
        }
    }

    /// Kerzengröße `size` für die Zelle `i`, mit „alle“ für jede Zelle, die
    /// eine andere hat.
    fn switch_size(&mut self, i: usize, size: BarSize) {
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
    fn switch_pane(&mut self, i: usize, wish: Wish) {
        let Some(pane) = self.panes.get_mut(i) else {
            return;
        };
        if !pane.switch(wish) {
            return;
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
    fn live_event(&mut self, i: usize, event: LiveEvent) -> bool {
        let Some(pane) = self.panes.get_mut(i) else {
            return false;
        };
        let changed = pane.live_event(event);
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
    fn weekend_event(&mut self, i: usize, event: WeekendEvent) {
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
    fn clear_weekend(&mut self) {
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
    fn older(&mut self, i: usize, answer: OlderBars) {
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
    fn start(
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

    /// Zeichnet ein Bild; `Err` beendet das Programm.
    fn redraw(
        &mut self,
        list: &Watchlist,
        lines: &ManualLines,
        holdings: &[Holding],
        settings: Settings,
    ) -> Result<(), String> {
        let Some(scale) = self.scale() else {
            return Ok(());
        };
        let sidebar = self.sidebar();
        let area = self.area();
        let cells = self.cells();
        let menu = if self.settings_open {
            self.settings_layout(&settings)
        } else {
            None
        };
        let typed = self.entry.overlay_text();
        // Im Raster trägt jede Zelle ihren Namen, und die Texte der Linien
        // sind schlicht (Wunsch nach dem Live-Test).
        let several = cells.len() > 1;
        let extras: Vec<Extras> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let p = &self.panes[i];
                Extras {
                    toolbar: self.toolbar(i, *c, scale).zip(p.bar_size()),
                    // Die Eingabe steht in der aktiven Zelle.
                    status: typed
                        .clone()
                        .filter(|_| i == self.active)
                        .or_else(|| p.live.as_ref().and_then(Live::overlay_text)),
                    lines: {
                        let mut out = p.price_lines(holdings, lines);
                        if several {
                            kw_core::plain_lines(&mut out);
                        }
                        out
                    },
                    name: p
                        .live
                        .as_ref()
                        .filter(|_| several)
                        .map(|l| l.name().to_owned()),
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
                self.active,
                scale,
                &extras,
            );
            if let Some(l) = sidebar {
                let entries = list.entries(shown.as_ref());
                sidebar_scene(
                    &l,
                    watchlist::TITLE,
                    &entries,
                    list_first,
                    Some(watchlist::HINT),
                    &mut scene,
                );
                menu_mark_scene(&l, self.settings_open, &mut scene);
            }
            // Das Menü liegt über allem.
            if let Some(m) = menu.as_ref() {
                settings_scene(m, &mut scene);
            }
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
                    let moved = pane.nav.input(bars, Input::Pixels { x: step, y: 0.0 }) || {
                        auto.turn();
                        pane.nav.input(bars, Input::Pixels { x: -step, y: 0.0 })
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

    /// Ereignis dieses Fensters außer Schließen; `Err` beendet das
    /// Programm, `Some` ändert die Watchlist, die Linien oder das Raster.
    fn window_event(
        &mut self,
        event: WindowEvent,
        list: &Watchlist,
        lines: &mut ManualLines,
        holdings: &[Holding],
        settings: Settings,
    ) -> Result<Option<ListAction>, String> {
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Some((position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => self.left_at = self.mouse.take(),
            // Windows meldet beim Wiedereintritt auf denselben Pixel keine
            // Bewegung; die letzte Lage gilt dann weiter (Modulkopf von
            // `kw_core::nav`, Codex Raster R1).
            WindowEvent::CursorEntered { .. } if input::pointer() == Pointer::Physical => {
                self.mouse = self.left_at;
            }
            _ => {}
        }
        let scale = self.scale().unwrap_or(1.0);
        let cells = self.cells();
        let sidebar = self.sidebar();
        let on_list = match (sidebar, self.mouse) {
            (Some(l), Some((x, _))) => l.contains(x),
            _ => false,
        };
        let under = self.under_mouse(&cells);
        // Menü der Einstellungen: Ein Klick darin wählt, einer daneben
        // schließt es; Rad und Pinch darüber bewegen keinen Chart.
        let menu = if self.settings_open {
            self.settings_layout(&settings)
        } else {
            None
        };
        let on_menu = menu
            .as_ref()
            .zip(self.mouse)
            .is_some_and(|(m, (x, y))| m.contains(x, y));
        if let Some(m) = menu.as_ref() {
            match &event {
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    match self.mouse.and_then(|(x, y)| m.hit(x, y)) {
                        Some(SettingsHit::Theme(t)) => return Ok(Some(ListAction::Theme(t))),
                        Some(SettingsHit::Weekend(on)) => return Ok(Some(ListAction::Weekend(on))),
                        Some(SettingsHit::Close) => self.toggle_settings(),
                        None if !on_menu => self.toggle_settings(),
                        None => {}
                    }
                    return Ok(None);
                }
                WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. } if on_menu => {
                    return Ok(None);
                }
                _ => {}
            }
        }
        // Über dem Menü gibt es keine Zelle unter der Maus: kein Fadenkreuz
        // unter dem Menü; eine Zelle, in der ein Ziehen begann, bekommt
        // das Loslassen trotzdem ([`ChartWindow::route`], Codex
        // Einstellungen R1).
        let under = under.filter(|_| !on_menu);
        // Leiste der Kerzengrößen der Zelle unter der Maus, in deren
        // Koordinaten.
        let bar = under.and_then(|(i, cell)| {
            let t = self.toolbar(i, cell, scale)?;
            let (x, y) = pane::local_point(self.mouse?, cell);
            t.contains(x, y).then_some((i, t, x, y))
        });
        // Über dem Menü ein Pfeil wie über der Leiste.
        let on_bar = bar.is_some() || on_menu;
        let dragging = self.panes.iter().any(|p| p.drag_line.is_some());
        match &event {
            WindowEvent::CursorMoved { .. } if !dragging => {
                for p in &mut self.panes {
                    p.hover_line = None;
                }
                if !on_list
                    && !on_bar
                    && let Some((i, index)) = self.line_hit(lines, &cells)
                {
                    self.panes[i].hover_line = Some(index);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                for p in &mut self.panes {
                    p.hover_line = None;
                }
            }
            _ => {}
        }
        let on_line = dragging || self.panes.iter().any(|p| p.hover_line.is_some());
        if (on_list, on_bar, on_line) != (self.over_list, self.over_bar, self.over_line) {
            self.over_list = on_list;
            self.over_bar = on_bar;
            self.over_line = on_line;
            if let Some(g) = self.gfx.as_ref() {
                g.window.set_cursor(if on_list || on_bar {
                    CursorIcon::Default
                } else if on_line {
                    CursorIcon::NsResize
                } else {
                    CursorIcon::Crosshair
                });
            }
        }
        let press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        );
        // Ein Klick in eine Zelle macht sie aktiv.
        if press && let Some((i, _)) = under {
            self.activate(i);
        }
        // Klick auf die Leiste: Kerzengröße der Zelle, Vorwahlen auf oder
        // zu, Raster wählen. Er beginnt kein Ziehen; Rad und Pinch wirken
        // dort weiter auf den Chart.
        if press && let Some((i, t, x, y)) = bar {
            match t.hit(x, y) {
                Some(ToolbarHit::Size(size)) => self.switch_size(i, size),
                // „alle“ an: Jede Zelle nimmt die Kerzengröße dieser.
                Some(ToolbarHit::SyncToggle) => {
                    self.same_size = !self.same_size;
                    if self.same_size
                        && let Some(size) = self.panes[i].bar_size()
                    {
                        self.switch_size(i, size);
                    }
                    self.want_frame();
                    return Ok(Some(ListAction::SameSize));
                }
                Some(ToolbarHit::RasterToggle) => {
                    self.raster_open = !self.raster_open;
                    self.want_frame();
                }
                Some(ToolbarHit::Raster(grid)) => {
                    self.raster_open = false;
                    self.want_frame();
                    return Ok(Some(ListAction::Raster(grid)));
                }
                _ => {}
            }
            return Ok(None);
        }
        if on_list {
            match &event {
                // Klick auf eine Zeile wechselt den Chart der aktiven
                // Zelle; er beginnt kein Ziehen.
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    // Feld des Menüs rechts im Kopf.
                    if let (Some(l), Some((x, y))) = (sidebar, self.mouse)
                        && l.menu_at(x, y)
                    {
                        self.toggle_settings();
                        return Ok(None);
                    }
                    let slots = list.slots();
                    let slot = match (sidebar, self.mouse) {
                        (Some(l), Some((x, y))) => l
                            .row_at(x, y, slots.len(), self.list_first)
                            .and_then(|k| slots.get(k).copied()),
                        _ => None,
                    };
                    // Überschrift: Gruppe ein- oder ausklappen.
                    if let Some(Slot::Header(group)) = slot {
                        return Ok(Some(ListAction::Toggle(group)));
                    }
                    let item = slot.and_then(|s| list.item_at(s));
                    // Die Zeile des eigenen Charts lädt ihn nicht neu.
                    let current = self.current().current_item();
                    if let Some(item) = item.filter(|i| Some(*i) != current.as_ref()) {
                        self.switch(item.wish());
                    }
                    return Ok(None);
                }
                // Rad und Touchpad blättern die Leiste; den Chart bewegen
                // sie dort nicht, ebenso wenig Pinch.
                WindowEvent::MouseWheel { delta, .. } => {
                    let rows = match *delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => -(y.round() as i64),
                        winit::event::MouseScrollDelta::PixelDelta(p) => {
                            let row_h = sidebar.map_or(1, |l| l.row_h.max(1)) as f64;
                            self.list_scroll_px -= p.y;
                            let rows = (self.list_scroll_px / row_h).trunc();
                            self.list_scroll_px -= rows * row_h;
                            rows as i64
                        }
                    };
                    self.scroll_list(rows, list);
                    return Ok(None);
                }
                WindowEvent::PinchGesture { .. } => return Ok(None),
                _ => {}
            }
        }
        // Ein Ziehen endet auch, wenn die Maus über der Leiste losgelassen
        // wird.
        if (dragging || (!on_list && !on_bar))
            && let Some(action) = self.line_input(&event, lines, &cells)
        {
            // Nach dem Ziehen einer Linie wie nach jedem Ziehen: Zelle
            // freigeben, Fadenkreuz in die Zelle unter der Maus.
            if matches!(input::translate(&event), Some(Input::Release)) {
                self.route(Input::Release, under.map(|(i, _)| i), &cells, scale);
                self.want_frame();
            }
            return Ok(action);
        }
        if let Some(input) = input::translate(&event) {
            let changed = self.route(input, under.map(|(i, _)| i), &cells, scale);
            // Das Fadenkreuz folgt der Maus, auch ohne Änderung der Ansicht.
            let cross_moved = !self.crosses_drawn(&cells, scale);
            let Some(g) = self.gfx.as_mut() else {
                return Ok(None);
            };
            if changed || cross_moved {
                g.want_frame();
            } else if g.policy.external_event() {
                g.window.request_redraw();
            }
            return Ok(None);
        }
        match event {
            WindowEvent::RedrawRequested => self.redraw(list, lines, holdings, settings)?,
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => return Ok(self.key(&event, list, lines)),
            WindowEvent::Resized(size) => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                g.config.width = size.width;
                g.config.height = size.height;
                g.configure();
                g.policy.want_frame();
                if g.configured {
                    g.window.request_redraw();
                }
                self.track_frame();
            }
            WindowEvent::Moved(_) => self.track_frame(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                log::info!("Skalierung {scale_factor}");
                g.want_frame();
            }
            WindowEvent::Occluded(false) => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                g.want_frame();
            }
            _ => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(None);
                };
                if g.policy.external_event() {
                    g.window.request_redraw();
                }
            }
        }
        Ok(None)
    }
}

/// Gemeinsames aller Live-Fenster.
pub struct LiveSetup {
    /// Die eine TWS-Verbindung.
    pub hub: Arc<Hub>,
    /// Adresse der TWS für `zuletzt.txt`.
    pub host: String,
    pub port: u16,
}

/// Tastenkürzel für Fenster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    NewWindow,
    CloseWindow,
    /// Watchlist-Leiste ein- oder ausblenden.
    ToggleList,
    /// Menü der Einstellungen auf oder zu (Befehl bzw. Strg + Komma).
    Settings,
}

/// Befehl + N, W, L oder Komma am Mac, sonst Strg + N, W, L oder Komma;
/// ohne Wiederholung und ohne weitere Umschalttasten.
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
fn shortcut_for(key: &Key, pressed: bool, m: ModifiersState, mac: bool) -> Option<Shortcut> {
    let command = if mac {
        m.super_key() && !m.control_key()
    } else {
        m.control_key() && !m.super_key()
    };
    if !pressed || !command || m.alt_key() || m.shift_key() {
        return None;
    }
    match key {
        Key::Character(k) if k.eq_ignore_ascii_case("n") => Some(Shortcut::NewWindow),
        Key::Character(k) if k.eq_ignore_ascii_case("w") => Some(Shortcut::CloseWindow),
        Key::Character(k) if k.eq_ignore_ascii_case("l") => Some(Shortcut::ToggleList),
        Key::Character(k) if k == "," => Some(Shortcut::Settings),
        _ => None,
    }
}

/// Alle Fenster des Programms.
pub struct App {
    windows: Vec<ChartWindow>,
    proxy: EventLoopProxy<UserEvent>,
    /// Ohne: Testdatei oder künstliche Reihe, nur ein Fenster.
    setup: Option<LiveSetup>,
    failure: Option<String>,
    next_chart: u64,
    started: bool,
    /// Watchlist aller Fenster.
    watchlist: Watchlist,
    /// Thread der Kurse; ohne Live-Verbindung und bei `--record` keiner.
    quotes: Option<QuoteWorker>,
    /// Vorladen der Watchlist (Funktion „Schneller“), mit den Kursen.
    prefetch: Option<Prefetcher>,
    /// Ältere Kerzen beim Verschieben nach links (Funktion „Schneller“).
    backfill: Option<Backfill>,
    /// Zuletzt ans Vorladen gegebene Kerzengrößen der Fenster.
    prefetch_sizes: Vec<BarSize>,
    /// Gemeinsame Grafik, ab dem ersten Fenster.
    gpu: Option<Rc<Gpu>>,
    /// Textmaße, einmal gemessen.
    metrics: TextMetrics,
    /// Eigene Linien aller Fenster.
    lines: ManualLines,
    /// Einstellungen aller Fenster ([`crate::einstellungen`]).
    settings: Settings,
    /// Offene Positionen, zuletzt gemeldet.
    holdings: Vec<Holding>,
    /// Thread der Positionen; wie die Kurse nicht bei `--record`.
    positions: Option<PositionWorker>,
    /// Tickersuche (Paket 2); nicht beim Mitschnitt.
    search: Option<SearchWorker>,
    /// Wochenendhandel über Hyperliquid (HIP-3); nicht bei `--record`.
    weekend: Option<WeekendWorker>,
    /// Zuletzt an den Wochenend-Worker gemeldete Charts (vermeidet unnötige Nachrichten).
    weekend_charts: Vec<ChartWatch>,
    /// Zuletzt an den Wochenend-Worker gemeldete Watchlist-Referenzen.
    weekend_quotes: Vec<QuoteWatch>,
    /// Aktive Hyperliquid-Perps aus `allPerpMetas` für die gezielte
    /// Wochenend-Auffrischung von Watchlist und Depot im IB-Vorlader.
    weekend_active_coins: Vec<String>,
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> App {
        App {
            windows: Vec::new(),
            proxy,
            setup: None,
            failure: None,
            next_chart: 1,
            started: false,
            watchlist: Watchlist::default(),
            quotes: None,
            prefetch: None,
            prefetch_sizes: Vec::new(),
            backfill: None,
            gpu: None,
            metrics: kw_render::metrics(),
            lines: ManualLines::default(),
            settings: Settings::default(),
            holdings: Vec::new(),
            positions: None,
            search: None,
            weekend: None,
            weekend_charts: Vec::new(),
            weekend_quotes: Vec::new(),
            weekend_active_coins: Vec::new(),
        }
    }

    /// Eigene Linien aller Fenster.
    pub fn with_lines(mut self, lines: ManualLines) -> App {
        self.lines = lines;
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
            for w in &mut self.windows {
                w.clear_weekend();
                w.want_frame();
            }
        } else {
            self.sync_weekend_charts();
            self.sync_weekend_quotes();
            for w in &mut self.windows {
                w.want_frame();
            }
        }
        self.sync_weekend_prefetch();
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
        let worker = QuoteWorker::start(hub, self.watchlist.listed(), move |rows| {
            proxy.send_event(UserEvent::Quotes(rows)).is_ok()
        })
        .map_err(|e| format!("Kurs-Thread nicht gestartet: {e}"))?;
        self.quotes = Some(worker);
        if let Some(hub) = self.setup.as_ref().map(|s| s.hub.clone())
            && hub.has_cache()
        {
            let proxy = self.proxy.clone();
            match Prefetcher::start_with_notify(hub, move |con_id| {
                let _ = proxy.send_event(UserEvent::Prefetched(con_id));
            }) {
                Ok(p) => self.prefetch = Some(p),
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
        self.sync_weekend_charts();
        self.sync_weekend_quotes();
        Ok(())
    }

    /// Meldet dem Wochenend-Worker alle offenen Live-Charts, wenn sich der
    /// Stand geändert hat.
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
        if charts != self.weekend_charts {
            let contracts_changed = charts
                .iter()
                .map(|c| c.instrument.con_id)
                .ne(self.weekend_charts.iter().map(|c| c.instrument.con_id));
            worker.set_charts(charts.clone());
            self.weekend_charts = charts;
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
        let listed = self.watchlist.listed();
        let mut watches = Vec::with_capacity(listed.len());
        for l in listed {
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
            if let Some(r) = p.older_request() {
                b.request(r);
            }
        }
    }

    /// Charts in allen Fenstern.
    pub fn charts(&self) -> usize {
        self.windows.iter().map(|w| w.panes.len()).sum()
    }

    /// Fenster und Zelle des Charts mit der Nummer `id`.
    fn find_pane(&self, id: u64) -> Option<(usize, usize)> {
        self.windows.iter().enumerate().find_map(|(i, w)| {
            let k = w.panes.iter().position(|p| p.id == id)?;
            Some((i, k))
        })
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
        let listed = self.watchlist.listed();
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
            ListAction::Lines => {
                self.lines.save();
                for w in &mut self.windows {
                    w.want_frame();
                }
                return;
            }
            // Gilt einem Fenster oder allen ([`App::set_grid`],
            // [`App::save`], [`App::set_theme`], [`App::set_weekend`]).
            ListAction::Raster(_)
            | ListAction::SameSize
            | ListAction::Theme(_)
            | ListAction::Weekend(_) => return,
        };
        log::info!(
            "Watchlist: {action:?}{}",
            if changed { "" } else { " (ohne Änderung)" }
        );
        if !changed {
            return;
        }
        self.watchlist.save();
        if let Some(q) = self.quotes.as_ref() {
            q.set_list(self.watchlist.listed());
        }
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
        Ok(Pane::new(id, chart, Some(live), self.metrics))
    }

    /// Chart für `spec` (aus `zuletzt.txt` oder der Watchlist), vorderer
    /// Kontrakt.
    fn spec_pane(&mut self, spec: &ChartSpec) -> Result<Pane, String> {
        let instrument = InstrumentSpec::parse(&spec.symbol, spec.exchange.as_deref());
        let live = Live::new(&spec.symbol, spec.bar_size, None)
            .with_request(instrument.clone(), None)
            .with_kept(Some(spec.clone()));
        let request = LiveRequest {
            spec: instrument,
            month: None,
            bar_size: spec.bar_size,
        };
        self.live_pane(live, request)
    }

    /// Chart wie der in `pane`: dieselbe Anfrage, derselbe Monat.
    fn copy_pane(&mut self, pane: PaneRequest) -> Result<Pane, String> {
        let (spec, month, bar_size, kept) = pane;
        let live = Live::new(&spec_symbol(&spec), bar_size, None)
            .with_request(spec.clone(), month.clone())
            .with_kept(kept);
        let request = LiveRequest {
            spec,
            month,
            bar_size,
        };
        self.live_pane(live, request)
    }

    /// Raster des zuletzt angelegten Fensters aus `zuletzt.txt`, vor dem
    /// Öffnen. Fehlende Zellen wiederholen die erste; reicht die Grenze
    /// ([`MAX_CHARTS`]) nicht, bleibt das Fenster bei einem Chart.
    pub fn restore_raster(
        &mut self,
        grid: Grid,
        active: usize,
        cells: &[Option<ChartSpec>],
        same_size: bool,
    ) -> Result<(), String> {
        let Some(i) = self.windows.len().checked_sub(1) else {
            return Ok(());
        };
        if grid == Grid::ONE || !self.windows[i].can_switch() {
            return Ok(());
        }
        if self.charts() + grid.count() - 1 > MAX_CHARTS {
            log::warn!(
                "Höchstens {MAX_CHARTS} Charts: Raster {} nicht wiederhergestellt",
                grid.label()
            );
            return Ok(());
        }
        let first = pane_request(&self.windows[i].panes[0]);
        for k in 1..grid.count() {
            let pane = match cells.get(k - 1).and_then(Option::as_ref) {
                // Mit „alle“ gilt die Kerzengröße der ersten Zelle: Eine
                // Zelle kann beim Schließen noch die alte bestätigt haben
                // (Codex Raster R2).
                Some(spec) if same_size => self.spec_pane(&ChartSpec {
                    bar_size: first.2,
                    ..spec.clone()
                })?,
                Some(spec) => self.spec_pane(spec)?,
                None => self.copy_pane(first.clone())?,
            };
            self.windows[i].panes.push(pane);
        }
        let w = &mut self.windows[i];
        w.grid = grid;
        w.active = active.min(grid.count() - 1);
        w.same_size = same_size;
        for p in &mut w.panes {
            p.raster = true;
        }
        Ok(())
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
            if self.charts() + n - have > MAX_CHARTS {
                log::warn!(
                    "Höchstens {MAX_CHARTS} Charts: Raster {} geht nicht",
                    grid.label()
                );
                return;
            }
            let active = w.current();
            let bar_size = active.bar_size().unwrap_or(BarSize::M5);
            let shown: Vec<Item> = w.panes.iter().filter_map(Pane::current_item).collect();
            let items = self
                .watchlist
                .fill(active.current_item().as_ref(), &shown, n - have);
            let copy = pane_request(active);
            for k in 0..n - have {
                let pane = match items.get(k) {
                    Some(item) => self.spec_pane(&ChartSpec {
                        symbol: item.symbol.clone(),
                        exchange: item.exchange.clone(),
                        bar_size,
                    }),
                    None => self.copy_pane(copy.clone()),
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
                close_pane(&mut p);
            }
        }
        let w = &mut self.windows[i];
        log::info!("Fenster {}: Raster {}", w.id, grid.label());
        w.grid = grid;
        w.active = w.active.min(n - 1);
        w.pressed = None;
        w.hover = None;
        w.left_from = None;
        w.raster_open = false;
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
        self.sync_weekend_charts();
        self.sync_weekend_quotes();
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_chart;
        self.next_chart += 1;
        id
    }

    /// Speichert alle Live-Fenster nach `zuletzt.txt`, beendet ihre Worker
    /// ohne zu warten und speichert bei `--record` die Reihe; nach dem Ende
    /// der Schleife aufrufen. `Err`, wenn ein Speichern der Reihe scheiterte.
    pub fn close_live(&mut self) -> Result<(), String> {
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
        if let Some(s) = self.search.as_mut() {
            s.close();
        }
        if let Some(w) = self.weekend.as_mut() {
            w.close();
        }
        let mut result = Ok(());
        for p in self.windows.iter_mut().flat_map(|w| &mut w.panes) {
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
        if self.charts() >= MAX_CHARTS {
            log::warn!("Höchstens {MAX_CHARTS} Charts");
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
        let place = source.frame.map(|f| Frame {
            x: f.x + CASCADE,
            y: f.y + CASCADE,
            ..f
        });
        let list = source.list;
        let added = self.copy_pane(copy).map(|pane| {
            let mut w = ChartWindow::new(self.next_id(), pane, place);
            w.list = list;
            self.windows.push(w);
        });
        match added {
            Ok(()) => {
                self.open(event_loop, self.windows.len() - 1);
                self.save();
                self.sync_prefetch(false);
                self.sync_weekend_charts();
                self.sync_weekend_quotes();
            }
            Err(e) => log::error!("{e}"),
        }
    }

    /// Schließt das Fenster `i`. Das letzte beendet das Programm; es bleibt
    /// dabei in `zuletzt.txt`, gespeichert wird nach der Schleife.
    fn close_window(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        if self.windows.len() == 1 {
            // Nur anhalten; gespeichert wird nach der Schleife, damit das
            // Fenster sofort zugeht (Codex S5 R1).
            let w = &mut self.windows[i];
            for p in &mut w.panes {
                if let Some(live) = p.live.as_mut() {
                    live.stop();
                }
            }
            w.gfx = None;
            event_loop.exit();
            return;
        }
        let mut w = self.windows.remove(i);
        w.gfx = None;
        for p in &mut w.panes {
            close_pane(p);
        }
        log::info!("Fenster {} geschlossen", w.id);
        self.save();
        self.sync_prefetch(false);
        self.sync_weekend_charts();
        self.sync_weekend_quotes();
    }
}

/// sRGB-Format (bevorzugt [`TARGET_FORMAT`]), Vsync über `Fifo`, deckend.
fn surface_config(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    size: winit::dpi::PhysicalSize<u32>,
) -> Result<wgpu::SurfaceConfiguration, String> {
    let caps = surface.get_capabilities(adapter);
    let format = if caps.formats.contains(&TARGET_FORMAT) {
        TARGET_FORMAT
    } else {
        caps.formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .ok_or_else(|| format!("kein sRGB-Format für die Oberfläche: {:?}", caps.formats))?
    };
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        caps.alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    };
    Ok(wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: size.width,
        height: size.height,
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2,
        alpha_mode,
        view_formats: vec![],
    })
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

/// Anfrage eines Charts zum Kopieren: Instrument, Monat, Kerzengröße und
/// der Chart zum Speichern.
type PaneRequest = (InstrumentSpec, Option<String>, BarSize, Option<ChartSpec>);

fn pane_request(p: &Pane) -> PaneRequest {
    match p.live.as_ref() {
        Some(live) => {
            let (spec, month, bar_size) = live.request();
            (spec, month, bar_size, live.kept().cloned())
        }
        None => (
            InstrumentSpec::parse(DEFAULT_SYMBOL, None),
            None,
            BarSize::M5,
            None,
        ),
    }
}

/// Beendet den Worker eines Charts, ohne zu warten.
fn close_pane(p: &mut Pane) {
    if let Some(live) = p.live.as_mut()
        && let Err(e) = live.close()
    {
        log::error!("{e}");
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
                        if let Some(g) = w.gfx.as_mut() {
                            g.want_frame();
                        }
                        self.save();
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
            &mut self.lines,
            &self.holdings,
            self.settings,
        ) {
            Ok(Some(ListAction::Raster(grid))) => self.set_grid(i, grid),
            Ok(Some(ListAction::SameSize)) => self.save(),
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

#[cfg(test)]
mod tests {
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
        // der Buchstabe, nicht die Lage.
        assert_eq!(
            shortcut_for(&key("n"), true, ctrl, false),
            Some(Shortcut::NewWindow)
        );
        assert_eq!(shortcut_for(&key("z"), true, ctrl, false), None);
        assert_eq!(shortcut_for(&key("n"), true, cmd, false), None);
        assert_eq!(shortcut_for(&key("n"), true, cmd | ctrl, false), None);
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
}
