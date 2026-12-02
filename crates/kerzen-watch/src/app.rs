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
//! - Mehrere Charts: Jedes Fenster hat seinen Chart, seine Ansicht, seine
//!   Grafik und seinen Live-Worker ([`ChartWindow`]); die Worker teilen sich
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

use kw_core::decimal::MAX_DECIMALS;
use kw_core::holdings::{depot_targets, held_symbols, position_lines};
use kw_core::price_lines::{HIT_LOGICAL, line_at, snap};
use kw_core::view::Viewport;
use kw_core::{
    BarSize, ChartLayout, Decor, Holding, Input, LineKind, Navigator, PlotRect, PriceLine, Scene,
    SidebarLayout, TextMetrics, ToolbarLayout, chart_scene, crosshair, sidebar_scene,
    toolbar_scene,
};
use kw_ib::backfill::{Backfill, OlderBars, OlderRequest};
use kw_ib::hub::Hub;
use kw_ib::positions::PositionWorker;
use kw_ib::prefetch::Prefetcher;
use kw_ib::quotes::{QuoteRow, QuoteWorker};
use kw_ib::search::{SearchResult, SearchWorker};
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

use crate::chart::{Axes, Change, Chart};
use crate::entry::{Entry, Wish, choice_of};
use crate::frame::{Acquire, FramePolicy};
use crate::input;
use crate::lines::{Drag, ManualLines};
use crate::live::{Live, spec_symbol};
use crate::pace::{self, AutoPan};
use crate::timing;
use crate::watchlist::{self, GroupId, Item, Slot, Watchlist};
use crate::zuletzt::{Frame, MAX_WINDOWS, Saved, Zuletzt};

/// Ereignisse von außerhalb der Schleife.
#[derive(Debug)]
pub enum UserEvent {
    /// Das Grafikgerät ist verloren: das gemeinsame (`None`) oder das
    /// eigene des Fensters mit dem Chart `chart`.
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

/// Was das Fadenkreuz trifft: erste und letzte Kerze der Spalte, Zeile.
type CrossKey = Option<(usize, usize, i64)>;

/// Höchstens so viele Bilder folgen auf ein Bild ohne Text.
pub const TEXT_RETRIES: u32 = 3;

/// Ein Chart in seinem Fenster.
struct ChartWindow {
    /// Nummer des Charts für die Ereignisse seines Workers.
    id: u64,
    chart: Chart,
    axes: Axes,
    nav: Navigator,
    /// Fadenkreuz des zuletzt gezeigten Bildes; `None`, wenn unbekannt
    /// (noch kein Bild oder Text gescheitert).
    drawn_cross: Option<CrossKey>,
    /// Bilder ohne Text in Folge.
    text_failures: u32,
    gfx: Option<Gfx>,
    frames: u64,
    /// `--auto-pan`: Verschieben in jedem Bild für die Messung des Bildtakts.
    auto_pan: Option<AutoPan>,
    /// Live-Chart (Plan S5); `None` bei Testdatei und künstlicher Reihe.
    live: Option<Live>,
    /// Getipptes Symbol oder Kerzengröße.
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
    /// Die Maus steht auf der Leiste (Pfeil statt Fadenkreuz).
    over_list: bool,
    /// Die Maus steht auf der Leiste der Kerzengrößen.
    over_bar: bool,
    /// Erste gezeigte Zeile der Leiste (Blättern in langen Listen).
    list_first: usize,
    /// Beim nächsten Bild die Zeile des Charts in den sichtbaren Teil holen.
    list_reveal: bool,
    /// Angefangene Zeile beim Blättern mit dem Touchpad, physisch.
    list_scroll_px: f64,
    /// Eigene Linie, die gerade gezogen wird.
    drag_line: Option<Drag>,
    /// Nummer der eigenen Linie unter der Maus.
    hover_line: Option<usize>,
    /// Die Maus zeigt den Doppelpfeil einer eigenen Linie.
    over_line: bool,
}

impl ChartWindow {
    fn new(
        id: u64,
        chart: Chart,
        live: Option<Live>,
        place: Option<Frame>,
        metrics: TextMetrics,
    ) -> ChartWindow {
        let axes = Axes::new(&chart, metrics);
        ChartWindow {
            id,
            nav: Navigator::with_pointer(chart.min_tick, input::pointer()),
            axes,
            drawn_cross: None,
            text_failures: 0,
            chart,
            gfx: None,
            frames: 0,
            auto_pan: None,
            live,
            entry: Entry::default(),
            modifiers: ModifiersState::empty(),
            place,
            frame: place,
            list: true,
            mouse: None,
            over_list: false,
            over_bar: false,
            list_first: 0,
            list_reveal: true,
            list_scroll_px: 0.0,
            drag_line: None,
            hover_line: None,
            over_line: false,
        }
    }

    /// Ein neues Bild.
    fn want_frame(&mut self) {
        if let Some(g) = self.gfx.as_mut() {
            g.want_frame();
        }
    }

    /// Schlüssel der eigenen Linien: das Symbol in der Schreibweise der
    /// Watchlist; ohne Wechsel (Testdatei, Mitschnitt) keiner.
    fn line_key(&self) -> Option<String> {
        let live = self.live.as_ref().filter(|l| l.can_switch())?;
        Some(Item::of(&live.chart_spec()).key())
    }

    /// Ansicht der Fläche bei der aktuellen Größe des Fensters.
    fn current_view(&mut self) -> Option<Viewport> {
        let chart_w = self.chart_width()?;
        let g = self.gfx.as_ref()?;
        let plot = plot_of(&self.axes, &g.window, chart_w)?;
        let scale = g.window.scale_factor();
        Some(self.nav.layout(&self.chart.bars, plot, scale))
    }

    /// Eigene Linie an der Maus, wenn sie in der Fläche steht.
    fn line_hit(&mut self, lines: &ManualLines) -> Option<usize> {
        let key = self.line_key()?;
        let (x, y) = self.mouse?;
        let view = self.current_view()?;
        if x >= f64::from(view.plot.x0) + f64::from(view.plot.width) {
            return None;
        }
        let scale = self.gfx.as_ref()?.window.scale_factor();
        line_at(lines.get(&key), &view, y, HIT_LOGICAL * scale)
    }

    /// Preislinien des Charts: Positionen ([`position_lines`]) und eigene
    /// Linien des Symbols.
    fn price_lines(&self, holdings: &[Holding], lines: &ManualLines) -> Vec<PriceLine> {
        let mut out = Vec::new();
        if let Some(instrument) = self.live.as_ref().and_then(Live::instrument) {
            let now = jiff::Timestamp::now();
            let today = match instrument.exchange_time_zone() {
                Some(tz) => now.to_zoned_datetime(tz).date(),
                None => now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date(),
            };
            let last = self.chart.bars.last().map(|b| b.close);
            let decimals = self.axes.tick.map_or(2, |t| t.decimals().min(MAX_DECIMALS));
            out = position_lines(instrument, holdings, last, today, decimals);
        }
        if let Some(key) = self.line_key() {
            out.extend(lines.get(&key).iter().map(|&price| PriceLine {
                price,
                kind: LineKind::Manual,
                text: String::new(),
                dashed: false,
            }));
        }
        out
    }

    /// Eigene Linien mit der Maus: Alt + Klick setzt eine Linie oder
    /// entfernt die getroffene, Drücken auf einer Linie beginnt das Ziehen,
    /// Loslassen beendet es. `Some`, wenn das Ereignis damit erledigt ist
    /// (der Chart verschiebt sich dann nicht); darin die Änderung für alle
    /// Fenster.
    fn line_input(
        &mut self,
        event: &WindowEvent,
        lines: &mut ManualLines,
    ) -> Option<Option<ListAction>> {
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let key = self.line_key()?;
                let (x, y) = self.mouse?;
                let view = self.current_view()?;
                let plot = view.plot;
                let inside = x < f64::from(plot.x0) + f64::from(plot.width)
                    && y < f64::from(plot.y0) + f64::from(plot.height);
                if !inside {
                    return None;
                }
                let scale = self.gfx.as_ref()?.window.scale_factor();
                let hit = line_at(lines.get(&key), &view, y, HIT_LOGICAL * scale);
                if self.modifiers.alt_key() {
                    let changed = match hit {
                        Some(i) => lines.remove(&key, i),
                        None => lines.add(&key, snap(view.y_to_price(y), self.chart.min_tick)),
                    };
                    self.hover_line = None;
                    if changed {
                        self.want_frame();
                    }
                    return Some(changed.then_some(ListAction::Lines));
                }
                let index = hit?;
                let start = *lines.get(&key).get(index)?;
                self.drag_line = Some(Drag { key, index, start });
                Some(None)
            }
            WindowEvent::CursorMoved { .. } => {
                // Das Fadenkreuz folgt der Maus weiter: nie erledigt.
                let d = self.drag_line.clone()?;
                let (_, y) = self.mouse?;
                let view = self.current_view()?;
                if lines.set(
                    &d.key,
                    d.index,
                    snap(view.y_to_price(y), self.chart.min_tick),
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
                let d = self.drag_line.take()?;
                let moved = lines
                    .get(&d.key)
                    .get(d.index)
                    .is_some_and(|p| *p != d.start);
                Some(moved.then_some(ListAction::Lines))
            }
            _ => None,
        }
    }

    /// Lage der Watchlist-Leiste; `None`, wenn sie fehlt: ausgeblendet,
    /// kein Wechsel möglich (Testdatei, Mitschnitt) oder das Fenster zu
    /// schmal, damit dem Chart seine Mindestbreite bleibt.
    fn sidebar(&self) -> Option<SidebarLayout> {
        if !self.list || !self.live.as_ref().is_some_and(Live::can_switch) {
            return None;
        }
        let window = &self.gfx.as_ref()?.window;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let l = SidebarLayout::new(size.width, size.height, scale, self.axes.metrics)?;
        (f64::from(l.chart_width()) / scale + 0.5 >= self.axes.min_window.0).then_some(l)
    }

    /// Leiste der Kerzengrößen oben links in der Fläche; `None` ohne
    /// Wechsel (Testdatei, Mitschnitt) oder wenn die Fläche zu klein ist.
    fn toolbar(&self) -> Option<ToolbarLayout> {
        if !self.live.as_ref().is_some_and(Live::can_switch) {
            return None;
        }
        let g = self.gfx.as_ref()?;
        let plot = plot_of(&self.axes, &g.window, self.chart_width()?)?;
        ToolbarLayout::new(
            plot.width,
            plot.height,
            g.window.scale_factor(),
            self.axes.metrics,
        )
    }

    /// Kerzengröße des Charts im Fenster.
    fn bar_size(&self) -> Option<BarSize> {
        self.live.as_ref().map(|l| l.request().2)
    }

    /// Breite des Charts neben der Leiste, physisch.
    fn chart_width(&self) -> Option<u32> {
        let g = self.gfx.as_ref()?;
        Some(
            self.sidebar()
                .map_or(g.window.inner_size().width, |l| l.chart_width()),
        )
    }

    /// Das Symbol des Fensters für die Watchlist; `None` bei festem
    /// Kontraktmonat (`--month`), denn die Liste zeigt den vorderen
    /// Kontrakt (Codex Watchlist R1).
    fn current_item(&self) -> Option<Item> {
        let live = self.live.as_ref()?;
        if live.request().1.is_some() {
            return None;
        }
        Item::parse(&Item::of(&live.chart_spec()).key())
    }

    /// Blättert die Leiste um `rows` Zeilen (positiv: nach unten).
    fn scroll_list(&mut self, rows: i64, list: &Watchlist) {
        let Some(l) = self.sidebar() else { return };
        let n = list.slots().len();
        let first = i64::try_from(self.list_first).unwrap_or(0) + rows;
        let first = l.first_row(n, usize::try_from(first.max(0)).unwrap_or(0), None);
        if first != self.list_first {
            self.list_first = first;
            if let Some(g) = self.gfx.as_mut() {
                g.want_frame();
            }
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

    /// Fenster für `zuletzt.txt`; ohne Live-Chart keins.
    fn saved(&self) -> Option<Saved> {
        Some(Saved {
            list: self.list,
            chart: self.live.as_ref()?.kept()?.clone(),
            frame: self.frame,
        })
    }

    /// Fadenkreuz der aktuellen Ansicht an der aktuellen Mausposition.
    fn cross_key(&self) -> CrossKey {
        let view = self.nav.view()?;
        crosshair::cross_key(&self.chart.bars, view, self.cursor())
    }

    /// Mausposition für das Fadenkreuz; `None` unter der Mindestgröße.
    fn cursor(&self) -> Option<(f64, f64)> {
        let g = self.gfx.as_ref()?;
        if at_least_min(&self.axes, &g.window) {
            self.nav.cursor()
        } else {
            None
        }
    }

    /// Achsen nach neuen Daten, Tick oder Zeitzone; die Mindestgröße folgt.
    /// Die Schriftmaße bleiben (Codex und Gemini S5 R1: kein neues
    /// `FontSystem` je Update). Ein Update der laufenden Kerze oder eine
    /// neue am Ende rechnet nur diese nach ([`Axes::update`]). Nur wenn
    /// sich die Mindestgröße ändert, geht sie ans Fenster; ist es dann
    /// kleiner, wächst es mit.
    fn data_changed(&mut self, change: Change) {
        let before = self.axes.min_window;
        self.axes.update(&self.chart, change);
        let Some(g) = self.gfx.as_ref() else { return };
        let (min_w, min_h) = self.axes.min_window;
        if (min_w, min_h) == before {
            return;
        }
        g.window
            .set_min_inner_size(Some(LogicalSize::new(min_w, min_h)));
        if !at_least_min(&self.axes, &g.window) {
            let size = g
                .window
                .inner_size()
                .to_logical::<f64>(g.window.scale_factor());
            if size.width > 0.0 && size.height > 0.0 {
                let _ = g.window.request_inner_size(LogicalSize::new(
                    size.width.max(min_w),
                    size.height.max(min_h),
                ));
            }
        }
    }

    /// Taste im Live-Chart: tippen, Enter, Escape, Rücktaste; ohne
    /// laufende Eingabe auch ↑/↓, `+` und `-` für die Watchlist.
    fn key(
        &mut self,
        event: &KeyEvent,
        list: &Watchlist,
        lines: &mut ManualLines,
    ) -> Option<ListAction> {
        if event.state != ElementState::Pressed || !self.live.as_ref().is_some_and(Live::can_switch)
        {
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
        if !self.entry.is_active()
            && self.drag_line.is_none()
            && matches!(
                event.logical_key,
                Key::Named(NamedKey::Delete | NamedKey::Backspace)
            )
            && let Some(key) = self.line_key()
            && let Some(index) = self.line_hit(lines)
        {
            self.hover_line = None;
            if lines.remove(&key, index) {
                self.want_frame();
                return Some(ListAction::Lines);
            }
            return None;
        }
        if !self.entry.is_active() {
            let current = self.current_item();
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
                // Eigene Linie unter der Maus entfernen.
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
        if self.sidebar().is_some()
            && let Some(g) = self.gfx.as_mut()
        {
            g.want_frame();
        }
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße; die Maus bleibt, wo
    /// sie ist.
    fn switch(&mut self, wish: Wish) {
        let Some(chart) = self.live.as_mut().and_then(|l| l.switch(wish)) else {
            return;
        };
        self.list_reveal = true;
        self.drag_line = None;
        self.hover_line = None;
        let cursor = self.nav.cursor();
        self.chart = chart;
        self.nav = Navigator::with_pointer(self.chart.min_tick, input::pointer());
        if let Some((x, y)) = cursor {
            self.nav
                .input(&self.chart.bars, Input::CursorMoved { x, y });
        }
        self.drawn_cross = None;
        self.data_changed(Change::Full);
        if let Some(g) = self.gfx.as_mut() {
            g.window.set_title(&self.chart.title);
            g.want_frame();
        }
    }

    /// `true`, wenn der Chart zum Speichern neu ist.
    fn live_event(&mut self, event: LiveEvent) -> bool {
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        let applied = live.apply(event, &mut self.chart, &mut self.nav);
        if let Some(change) = applied.data {
            self.data_changed(change);
        }
        if let Some(g) = self.gfx.as_mut() {
            if applied.title {
                g.window.set_title(&self.chart.title);
            }
            if applied.frame {
                g.want_frame();
            }
        }
        applied.kept
    }

    /// Anfrage nach älteren Kerzen, wenn die Ansicht nah am Anfang ist.
    fn older_request(&mut self) -> Option<OlderRequest> {
        let near = self.nav.near_start(&self.chart.bars);
        self.live.as_mut()?.older_request(self.id, near)
    }

    /// Ältere Kerzen in den Chart.
    fn older(&mut self, answer: OlderBars) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let applied = live.older(answer, &mut self.chart, &mut self.nav);
        if let Some(change) = applied.data {
            self.data_changed(change);
        }
        if applied.frame
            && let Some(g) = self.gfx.as_mut()
        {
            g.want_frame();
        }
    }

    /// Fenster und Grafik; das gemeinsame Gerät `shared` entsteht mit dem
    /// ersten Fenster.
    fn start(
        &self,
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        shared: &mut Option<Rc<Gpu>>,
    ) -> Result<Gfx, String> {
        let (min_w, min_h) = self.axes.min_window;
        let (width, height) = self.place.map_or(DEFAULT_SIZE, |f| (f.width, f.height));
        let mut attrs = Window::default_attributes()
            .with_title(self.chart.title.clone())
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
                    "Chart {}: Oberfläche passt nicht zum gemeinsamen Adapter, eigene Grafik",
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
    ) -> Result<(), String> {
        let price_lines = self.price_lines(holdings, lines);
        let sidebar = self.sidebar();
        let toolbar = self.toolbar().zip(self.bar_size());
        let shown = self.current_item();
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
            let scale = g.window.scale_factor();
            let chart_w = sidebar.map_or(g.config.width, |l| l.chart_width().min(g.config.width));
            let layout = self.axes.layout(chart_w, g.config.height, scale);
            // Leere Fläche: Ansicht nicht an eine Fläche der Breite 0
            // anpassen, sonst stünde sie danach woanders (Codex S4 R1).
            let (scene, cross) = if layout.plot.is_drawable() {
                let view = self.nav.layout(&self.chart.bars, layout.plot, scale);
                let cursor = if at_least_min(&self.axes, &g.window) {
                    self.nav.cursor()
                } else {
                    None
                };
                let status = self
                    .entry
                    .overlay_text()
                    .or_else(|| self.live.as_ref().and_then(Live::overlay_text));
                let decor = Decor {
                    status: status.as_deref(),
                    gaps: self.live.as_ref().map_or(&[], |l| l.gaps()),
                    top: toolbar.map_or(0, |(t, _)| t.height),
                    lines: &price_lines,
                    ..self.axes.decor()
                };
                (
                    chart_scene(&self.chart.bars, &view, &layout, decor, cursor),
                    crosshair::cross_key(&self.chart.bars, &view, cursor),
                )
            } else {
                (Scene::default(), None)
            };
            let mut scene = scene;
            if let Some((t, size)) = toolbar.filter(|_| layout.plot.is_drawable()) {
                toolbar_scene(&t, size, &mut scene);
            }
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
                    self.drawn_cross = Some(cross);
                    self.text_failures = 0;
                }
                Err(e) => {
                    log::error!("{e}");
                    self.drawn_cross = None;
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
                    "Chart {}: erstes Bild nach {} seit Programmstart",
                    self.id,
                    timing::ms(timing::start().elapsed())
                );
            }
            if let Some(live) = self.live.as_mut() {
                live.frame_drawn(!self.chart.bars.is_empty());
            }
            if retry {
                g.want_frame();
            }
            if let Some(auto) = self.auto_pan.as_mut() {
                let mut stuck = false;
                if auto.presented(Instant::now()) {
                    // Dauerndes Verschieben; an einer Grenze dreht die Richtung.
                    let step = pace::STEP_LOGICAL * scale * auto.direction();
                    let bars = &self.chart.bars;
                    let moved = self.nav.input(bars, Input::Pixels { x: step, y: 0.0 }) || {
                        auto.turn();
                        self.nav.input(bars, Input::Pixels { x: -step, y: 0.0 })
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
                    self.auto_pan = None;
                } else if let Some(auto) = self.auto_pan.as_ref().filter(|a| a.is_finished()) {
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
                    self.auto_pan = None;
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
    /// Programm, `Some` ändert die Watchlist.
    fn window_event(
        &mut self,
        event: WindowEvent,
        list: &Watchlist,
        lines: &mut ManualLines,
        holdings: &[Holding],
    ) -> Result<Option<ListAction>, String> {
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Some((position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => self.mouse = None,
            _ => {}
        }
        let sidebar = self.sidebar();
        let on_list = match (sidebar, self.mouse) {
            (Some(l), Some((x, _))) => l.contains(x),
            _ => false,
        };
        let toolbar = self.toolbar();
        let on_bar = match (toolbar, self.mouse) {
            (Some(t), Some((x, y))) => t.contains(x, y),
            _ => false,
        };
        match &event {
            WindowEvent::CursorMoved { .. } if self.drag_line.is_none() => {
                self.hover_line = if on_list || on_bar {
                    None
                } else {
                    self.line_hit(lines)
                };
            }
            WindowEvent::CursorLeft { .. } => self.hover_line = None,
            _ => {}
        }
        let on_line = self.hover_line.is_some() || self.drag_line.is_some();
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
        // Klick auf eine Kerzengröße wechselt sie; er beginnt kein Ziehen.
        // Rad und Pinch wirken dort weiter auf den Chart.
        if on_bar
            && let WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } = &event
        {
            let size = match (toolbar, self.mouse) {
                (Some(t), Some((x, y))) => t.size_at(x, y),
                _ => None,
            };
            if let Some(size) = size.filter(|s| Some(*s) != self.bar_size()) {
                self.switch(Wish::BarSize(size));
            }
            return Ok(None);
        }
        if on_list {
            match &event {
                // Klick auf eine Zeile wechselt den Chart; er beginnt kein
                // Ziehen.
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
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
                    if let Some(item) = item.filter(|i| Some(*i) != self.current_item().as_ref()) {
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
        if (self.drag_line.is_some() || (!on_list && !on_bar))
            && let Some(action) = self.line_input(&event, lines)
        {
            return Ok(action);
        }
        if let Some(input) = input::translate(&event) {
            // Erst die Ansicht auf die aktuelle Fenstergröße und Skalierung
            // bringen: Die Eingabe soll auf die Fläche wirken, die der
            // Nutzer gerade sieht, nicht auf die des letzten Bildes. Bei
            // Größe 0 (etwa minimiert) bleibt die Ansicht stehen; nur
            // Loslassen und Verlassen wirken.
            let chart_w = self.chart_width();
            if let (Some(g), Some(chart_w)) = (self.gfx.as_ref(), chart_w) {
                match plot_of(&self.axes, &g.window, chart_w) {
                    Some(plot) => {
                        self.nav
                            .layout(&self.chart.bars, plot, g.window.scale_factor());
                    }
                    None if !matches!(
                        input,
                        Input::Release | Input::CursorLeft | Input::CursorEntered
                    ) =>
                    {
                        return Ok(None);
                    }
                    None => {}
                }
            }
            let changed = self.nav.input(&self.chart.bars, input);
            // Endet ein Ziehen außerhalb des Fensters, gilt die Maus als
            // draußen, auch wenn das System beim Ziehen kein Verlassen
            // gemeldet hat; sonst stünde das Fadenkreuz nach einem
            // Vergrößern an der alten Stelle (Codex S4 R3).
            if matches!(input, Input::Release)
                && let (Some((x, y)), Some(g)) = (self.nav.cursor(), self.gfx.as_ref())
            {
                let size = g.window.inner_size();
                let inside = (0.0..f64::from(size.width)).contains(&x)
                    && (0.0..f64::from(size.height)).contains(&y);
                if !inside {
                    self.nav.input(&self.chart.bars, Input::CursorLeft);
                }
            }
            // Das Fadenkreuz folgt der Maus, auch ohne Änderung der Ansicht.
            let cross_moved = Some(self.cross_key()) != self.drawn_cross;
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
            WindowEvent::RedrawRequested => self.redraw(list, lines, holdings)?,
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
}

/// Befehl + N, W oder L am Mac, sonst Strg + N, W oder L; ohne Wiederholung und
/// ohne weitere Umschalttasten.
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
    /// Offene Positionen, zuletzt gemeldet.
    holdings: Vec<Holding>,
    /// Thread der Positionen; wie die Kurse nicht bei `--record`.
    positions: Option<PositionWorker>,
    /// Tickersuche (Paket 2); nicht beim Mitschnitt.
    search: Option<SearchWorker>,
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
            holdings: Vec::new(),
            positions: None,
            search: None,
        }
    }

    /// Eigene Linien aller Fenster.
    pub fn with_lines(mut self, lines: ManualLines) -> App {
        self.lines = lines;
        self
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
            match Prefetcher::start(hub) {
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
        Ok(())
    }

    /// Fragt für das Fenster `i` ältere Kerzen an, wenn es sie braucht.
    fn ask_older(&mut self, i: usize) {
        let Some(b) = self.backfill.as_ref() else {
            return;
        };
        if let Some(r) = self.windows.get_mut(i).and_then(ChartWindow::older_request) {
            b.request(r);
        }
    }

    /// Gibt dem Vorladen Watchlist und Kerzengrößen der offenen Fenster,
    /// wenn sich etwas geändert hat (`list`: die Watchlist).
    fn sync_prefetch(&mut self, list: bool) {
        let Some(p) = self.prefetch.as_ref() else {
            return;
        };
        let mut sizes: Vec<BarSize> = Vec::new();
        for w in &self.windows {
            if let Some(b) = w.bar_size()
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
        let mut w = ChartWindow::new(id, chart, None, None, self.metrics);
        w.auto_pan = auto_pan.map(AutoPan::new);
        self.windows.push(w);
    }

    /// Live-Fenster: startet den Worker an der gemeinsamen Verbindung; das
    /// Fenster selbst entsteht mit `Resumed` bzw. sofort, wenn die Schleife
    /// schon läuft.
    pub fn add_live(
        &mut self,
        mut live: Live,
        request: LiveRequest,
        place: Option<Frame>,
        list: bool,
    ) -> Result<(), String> {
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
        let mut w = ChartWindow::new(id, chart, Some(live), place, self.metrics);
        w.list = list;
        self.windows.push(w);
        Ok(())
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
        let mut result = Ok(());
        for w in &mut self.windows {
            if let Some(live) = w.live.as_mut()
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
        let Some(live) = source.live.as_ref().filter(|l| l.can_switch()) else {
            return;
        };
        let (spec, month, bar_size) = live.request();
        // Ohne geladenen Chart (Tippfehler von der Kommandozeile) gilt das
        // neue Fenster erst mit seinem ersten Snapshot (Codex Mehrere
        // Charts R1).
        let kept = live.kept().cloned();
        let place = source.frame.map(|f| Frame {
            x: f.x + CASCADE,
            y: f.y + CASCADE,
            ..f
        });
        let new = Live::new(&spec_symbol(&spec), bar_size, None)
            .with_request(spec.clone(), month.clone())
            .with_kept(kept);
        let request = LiveRequest {
            spec,
            month,
            bar_size,
        };
        match self.add_live(new, request, place, source.list) {
            Ok(()) => {
                self.open(event_loop, self.windows.len() - 1);
                self.save();
                self.sync_prefetch(false);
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
            if let Some(live) = w.live.as_mut() {
                live.stop();
            }
            w.gfx = None;
            event_loop.exit();
            return;
        }
        let mut w = self.windows.remove(i);
        w.gfx = None;
        if let Some(live) = w.live.as_mut()
            && let Err(e) = live.close()
        {
            log::error!("{e}");
        }
        log::info!("Chart {} geschlossen", w.id);
        self.save();
        self.sync_prefetch(false);
    }
}

/// `true`, wenn das Fenster mindestens die Mindestgröße hat; ein halbes
/// logisches Pixel Spiel deckt die Rundung der physischen Größe.
fn at_least_min(axes: &Axes, window: &Window) -> bool {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let (min_w, min_h) = axes.min_window;
    size.width + 0.5 >= min_w && size.height + 0.5 >= min_h
}

/// Aufteilung in der aktuellen Höhe des Fensters und der Breite
/// `chart_w` neben der Watchlist.
fn layout_of(axes: &Axes, window: &Window, chart_w: u32) -> ChartLayout {
    let size = window.inner_size();
    axes.layout(chart_w, size.height, window.scale_factor())
}

/// Fläche der Kerzen in der aktuellen Größe des Fensters; `None`, wenn sie
/// leer ist (etwa minimiert oder kleiner als die Achsen), dann bleibt die
/// Ansicht unverändert.
fn plot_of(axes: &Axes, window: &Window, chart_w: u32) -> Option<PlotRect> {
    let plot = layout_of(axes, window, chart_w).plot;
    plot.is_drawable().then_some(plot)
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
                let Some(i) = self.windows.iter().position(|w| w.id == chart) else {
                    return;
                };
                if self.windows[i].live_event(event) {
                    self.save();
                }
                self.ask_older(i);
            }
            UserEvent::Older(answer) => {
                let Some(i) = self.windows.iter().position(|w| w.id == answer.chart) else {
                    return;
                };
                self.windows[i].older(answer);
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
                if let Some(live) = w.live.as_mut() {
                    live.stop();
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
                Some(Shortcut::ToggleList) => {
                    let w = &mut self.windows[i];
                    // Nicht beim Mitschnitt: Dort gibt es keine Leiste, und
                    // der nächste normale Start soll sie zeigen.
                    if w.live.as_ref().is_some_and(Live::can_switch) {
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
        match self.windows[i].window_event(event, &self.watchlist, &mut self.lines, &self.holdings)
        {
            Ok(Some(action)) => self.list_action(action),
            Ok(None) => {}
            Err(message) => self.fail(event_loop, message),
        }
        // Ein Wechsel der Kerzengröße ändert, was vorgeladen wird.
        self.sync_prefetch(false);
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
        let plain = ChartWindow::new(1, Chart::synthetic(), None, Some(frame), METRICS);
        assert_eq!(plain.saved(), None);
        let chart = ChartSpec {
            symbol: "VX".into(),
            exchange: None,
            bar_size: BarSize::M5,
        };
        let live = Live::new("VX", BarSize::M5, None);
        let unknown = ChartWindow::new(2, live.empty_chart(), Some(live), Some(frame), METRICS);
        assert_eq!(
            unknown.saved(),
            None,
            "von der Kommandozeile, noch kein Snapshot"
        );
        let live = Live::new("VX", BarSize::M5, None).with_kept(Some(chart.clone()));
        let w = ChartWindow::new(3, live.empty_chart(), Some(live), Some(frame), METRICS);
        assert_eq!(
            w.saved(),
            Some(Saved {
                list: true,
                chart,
                frame: Some(frame)
            })
        );
    }
}
