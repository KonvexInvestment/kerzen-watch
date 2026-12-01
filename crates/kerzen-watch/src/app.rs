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
//! - Scheitert das Vorbereiten des Texts, gilt das Fadenkreuz als nicht
//!   gezeichnet, und es folgen höchstens [`TEXT_RETRIES`] weitere Bilder.
//! - Größe 0 × 0 wird übersprungen: keine Konfiguration, kein Bild.
//! - Jede Konfiguration läuft geprüft ([`gpu::configure_surface`]); eine
//!   Textur wird nur von einer erfolgreich konfigurierten Oberfläche geholt.
//! - Fehler des Geräts landen im Log statt im Abbruch
//!   (`on_uncaptured_error`, vor dem ersten Bild gesetzt). Ein verlorenes
//!   Gerät beendet das Programm mit klarer Meldung. wgpu meldet den Verlust
//!   nur über den Rückruf, nicht über die Fehlerbereiche der Konfiguration;
//!   der Rückruf setzt deshalb sofort eine Marke, die vor jedem Holen einer
//!   Textur geprüft wird.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kw_core::{ChartLayout, Decor, Input, Navigator, PlotRect, Scene, chart_scene, crosshair};
use kw_ib::hub::Hub;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker};
use kw_render::gpu::{self, Configured};
use kw_render::{Palette, Renderer, TARGET_FORMAT};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{Window, WindowId};

use crate::chart::{Axes, Chart};
use crate::entry::{Entry, Wish};
use crate::frame::{Acquire, FramePolicy};
use crate::input;
use crate::live::{Live, spec_symbol};
use crate::pace::{self, AutoPan};
use crate::zuletzt::{Frame, MAX_WINDOWS, Saved, Zuletzt};

/// Ereignisse von außerhalb der Schleife.
#[derive(Debug)]
pub enum UserEvent {
    /// Das Grafikgerät des Fensters mit dem Chart `chart` ist verloren.
    DeviceLost { chart: u64, reason: String },
    /// Vom Worker des Live-Charts mit der Nummer `chart`.
    Live { chart: u64, event: LiveEvent },
}

/// Versatz eines neuen Fensters gegen seine Vorlage, in logischen Punkten.
pub const CASCADE: f64 = 30.0;
/// Größe eines Fensters ohne gespeicherte Größe.
pub const DEFAULT_SIZE: (f64, f64) = (1200.0, 700.0);

/// Alles, was zum Fenster und zur GPU gehört.
struct Gfx {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    renderer: Renderer,
    policy: FramePolicy,
    /// Vom Rückruf des Geräts gesetzt, sobald es verloren ist.
    lost: Arc<AtomicBool>,
}

impl Gfx {
    fn device_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    /// Geprüfte Konfiguration mit der aktuellen Größe; merkt sich das Ergebnis.
    fn configure(&mut self) -> bool {
        let result = gpu::configure_surface(&self.device, &self.surface, &self.config);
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
}

impl ChartWindow {
    fn new(id: u64, chart: Chart, live: Option<Live>, place: Option<Frame>) -> ChartWindow {
        let axes = Axes::new(&chart, kw_render::metrics());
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
    /// `FontSystem` je Update). Nur wenn sich die Mindestgröße ändert, geht
    /// sie ans Fenster; ist es dann kleiner, wächst es mit.
    fn data_changed(&mut self) {
        let before = self.axes.min_window;
        self.axes = Axes::new(&self.chart, self.axes.metrics);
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

    /// Taste im Live-Chart: tippen, Enter, Escape, Rücktaste.
    fn key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed || !self.live.as_ref().is_some_and(Live::can_switch)
        {
            return;
        }
        let m = self.modifiers;
        if m.super_key() || m.control_key() || m.alt_key() {
            return;
        }
        let changed = match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                let was = self.entry.clone();
                if let Some(wish) = self.entry.submit() {
                    self.switch(wish);
                }
                self.entry != was
            }
            Key::Named(NamedKey::Escape) => self.entry.cancel(),
            Key::Named(NamedKey::Backspace) => self.entry.backspace(),
            _ => event
                .text
                .as_deref()
                .is_some_and(|t| self.entry.type_text(t)),
        };
        if changed && let Some(g) = self.gfx.as_mut() {
            g.want_frame();
        }
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße; die Maus bleibt, wo
    /// sie ist.
    fn switch(&mut self, wish: Wish) {
        let Some(chart) = self.live.as_mut().and_then(|l| l.switch(wish)) else {
            return;
        };
        let cursor = self.nav.cursor();
        self.chart = chart;
        self.nav = Navigator::with_pointer(self.chart.min_tick, input::pointer());
        if let Some((x, y)) = cursor {
            self.nav
                .input(&self.chart.bars, Input::CursorMoved { x, y });
        }
        self.drawn_cross = None;
        self.data_changed();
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
        if applied.data {
            self.data_changed();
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

    fn start(
        &self,
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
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
        let instance = gpu::instance();
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("Oberfläche nicht erzeugt: {e}"))?;
        let adapter = gpu::adapter(&instance, Some(&surface)).map_err(|e| e.to_string())?;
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
        let chart = self.id;
        device.set_device_lost_callback(move |reason, message| {
            mark.store(true, Ordering::SeqCst);
            let _ = proxy.send_event(UserEvent::DeviceLost {
                chart,
                reason: format!("{reason:?} {message}"),
            });
        });
        let config = surface_config(&surface, &adapter, window.inner_size())?;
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
        let renderer = Renderer::new(&device, &queue, config.format, Palette::default());
        let mut g = Gfx {
            window,
            instance,
            surface,
            device,
            queue,
            config,
            configured: false,
            renderer,
            policy: FramePolicy::default(),
            lost,
        };
        g.configure();
        Ok(g)
    }

    /// Zeichnet ein Bild; `Err` beendet das Programm.
    fn redraw(&mut self) -> Result<(), String> {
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
            let layout = self.axes.layout(g.config.width, g.config.height, scale);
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
                    ..self.axes.decor()
                };
                (
                    chart_scene(&self.chart.bars, &view, &layout, decor, cursor),
                    crosshair::cross_key(&self.chart.bars, &view, cursor),
                )
            } else {
                (Scene::default(), None)
            };
            let mut retry = false;
            match g.renderer.prepare(
                &g.device,
                &g.queue,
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
            let mut encoder = g
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("bild"),
                });
            if let Err(e) = g.renderer.render(&mut encoder, &target) {
                log::error!("{e}");
            }
            g.queue.submit(Some(encoder.finish()));
            g.window.pre_present_notify();
            g.queue.present(frame);
            g.renderer.after_frame();
            g.policy.presented(reaction.request_redraw);
            self.frames += 1;
            log::debug!("Bild {} gezeigt", self.frames);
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
            match g.instance.create_surface(g.window.clone()) {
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

    /// Ereignis dieses Fensters außer Schließen; `Err` beendet das Programm.
    fn window_event(&mut self, event: WindowEvent) -> Result<(), String> {
        if let Some(input) = input::translate(&event) {
            // Erst die Ansicht auf die aktuelle Fenstergröße und Skalierung
            // bringen: Die Eingabe soll auf die Fläche wirken, die der
            // Nutzer gerade sieht, nicht auf die des letzten Bildes. Bei
            // Größe 0 (etwa minimiert) bleibt die Ansicht stehen; nur
            // Loslassen und Verlassen wirken.
            if let Some(g) = self.gfx.as_ref() {
                match plot_of(&self.axes, &g.window) {
                    Some(plot) => {
                        self.nav
                            .layout(&self.chart.bars, plot, g.window.scale_factor());
                    }
                    None if !matches!(
                        input,
                        Input::Release | Input::CursorLeft | Input::CursorEntered
                    ) =>
                    {
                        return Ok(());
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
                return Ok(());
            };
            if changed || cross_moved {
                g.want_frame();
            } else if g.policy.external_event() {
                g.window.request_redraw();
            }
            return Ok(());
        }
        match event {
            WindowEvent::RedrawRequested => return self.redraw(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.key(&event),
            WindowEvent::Resized(size) => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(());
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
                    return Ok(());
                };
                log::info!("Skalierung {scale_factor}");
                g.want_frame();
            }
            WindowEvent::Occluded(false) => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(());
                };
                g.want_frame();
            }
            _ => {
                let Some(g) = self.gfx.as_mut() else {
                    return Ok(());
                };
                if g.policy.external_event() {
                    g.window.request_redraw();
                }
            }
        }
        Ok(())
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
}

/// Befehl + N oder W am Mac, sonst Strg + N oder W; ohne Wiederholung und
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
        let mut w = ChartWindow::new(id, chart, None, None);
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
        self.windows
            .push(ChartWindow::new(id, chart, Some(live), place));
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
        let mut result = Ok(());
        for w in &mut self.windows {
            if let Some(live) = w.live.as_mut()
                && let Err(e) = live.close()
            {
                log::error!("{e}");
                result = result.and(Err(e));
            }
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
        match w.start(event_loop, &self.proxy) {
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
        match self.add_live(new, request, place) {
            Ok(()) => {
                self.open(event_loop, self.windows.len() - 1);
                self.save();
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
    }
}

/// `true`, wenn das Fenster mindestens die Mindestgröße hat; ein halbes
/// logisches Pixel Spiel deckt die Rundung der physischen Größe.
fn at_least_min(axes: &Axes, window: &Window) -> bool {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let (min_w, min_h) = axes.min_window;
    size.width + 0.5 >= min_w && size.height + 0.5 >= min_h
}

/// Aufteilung in der aktuellen Größe des Fensters.
fn layout_of(axes: &Axes, window: &Window) -> ChartLayout {
    let size = window.inner_size();
    axes.layout(size.width, size.height, window.scale_factor())
}

/// Fläche der Kerzen in der aktuellen Größe des Fensters; `None`, wenn sie
/// leer ist (etwa minimiert oder kleiner als die Achsen), dann bleibt die
/// Ansicht unverändert.
fn plot_of(axes: &Axes, window: &Window) -> Option<PlotRect> {
    let plot = layout_of(axes, window).plot;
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
                // Nur, wenn das Fenster noch zeichnet; ein schon
                // geschlossenes beendet die anderen nicht (Codex Mehrere
                // Charts R1).
                if self
                    .windows
                    .iter()
                    .any(|w| w.id == chart && w.gfx.is_some())
                {
                    self.fail(
                        event_loop,
                        format!("Grafikgerät verloren ({reason}), Programm endet"),
                    );
                }
            }
            UserEvent::Live { chart, event } => {
                let kept = self
                    .windows
                    .iter_mut()
                    .find(|w| w.id == chart)
                    .is_some_and(|w| w.live_event(event));
                if kept {
                    self.save();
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
                None => {}
            },
            _ => {}
        }
        if let Err(message) = self.windows[i].window_event(event) {
            self.fail(event_loop, message);
        }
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

    #[test]
    fn only_live_windows_are_saved_with_their_frame() {
        let frame = Frame {
            x: 10.0,
            y: 20.0,
            width: 800.0,
            height: 500.0,
        };
        let plain = ChartWindow::new(1, Chart::synthetic(), None, Some(frame));
        assert_eq!(plain.saved(), None);
        let chart = ChartSpec {
            symbol: "VX".into(),
            exchange: None,
            bar_size: BarSize::M5,
        };
        let live = Live::new("VX", BarSize::M5, None);
        let unknown = ChartWindow::new(2, live.empty_chart(), Some(live), Some(frame));
        assert_eq!(
            unknown.saved(),
            None,
            "von der Kommandozeile, noch kein Snapshot"
        );
        let live = Live::new("VX", BarSize::M5, None).with_kept(Some(chart.clone()));
        let w = ChartWindow::new(3, live.empty_chart(), Some(live), Some(frame));
        assert_eq!(
            w.saved(),
            Some(Saved {
                chart,
                frame: Some(frame)
            })
        );
    }
}
