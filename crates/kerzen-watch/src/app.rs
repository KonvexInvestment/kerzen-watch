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
use kw_render::gpu::{self, Configured};
use kw_render::{Palette, Renderer, TARGET_FORMAT};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use crate::chart::{Axes, Chart};
use crate::entry::{Entry, Wish};
use crate::frame::{Acquire, FramePolicy};
use crate::input;
use crate::live::Live;
use crate::pace::{self, AutoPan};

/// Ereignisse von außerhalb der Schleife.
#[derive(Debug)]
pub enum UserEvent {
    DeviceLost(String),
    /// Vom Worker des Live-Charts.
    Live(kw_ib::worker::LiveEvent),
}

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

pub struct App {
    chart: Chart,
    axes: Axes,
    nav: Navigator,
    /// Fadenkreuz des zuletzt gezeigten Bildes; `None`, wenn unbekannt
    /// (noch kein Bild oder Text gescheitert).
    drawn_cross: Option<CrossKey>,
    /// Bilder ohne Text in Folge.
    text_failures: u32,
    proxy: EventLoopProxy<UserEvent>,
    gfx: Option<Gfx>,
    failure: Option<String>,
    frames: u64,
    /// `--auto-pan`: Verschieben in jedem Bild für die Messung des Bildtakts.
    auto_pan: Option<AutoPan>,
    /// Live-Chart (Plan S5); `None` bei Testdatei und künstlicher Reihe.
    live: Option<Live>,
    /// Getipptes Symbol oder Kerzengröße.
    entry: Entry,
    modifiers: ModifiersState,
}

impl App {
    pub fn new(chart: Chart, proxy: EventLoopProxy<UserEvent>) -> App {
        let axes = Axes::new(&chart, kw_render::metrics());
        App {
            nav: Navigator::with_pointer(chart.min_tick, input::pointer()),
            axes,
            drawn_cross: None,
            text_failures: 0,
            chart,
            proxy,
            gfx: None,
            failure: None,
            frames: 0,
            auto_pan: None,
            live: None,
            entry: Entry::default(),
            modifiers: ModifiersState::empty(),
        }
    }

    /// Live-Chart: Der Worker liefert Kerzen und Zustand.
    pub fn with_live(mut self, live: Live) -> App {
        self.live = Some(live);
        self
    }

    /// Beendet den Live-Worker ohne zu warten und speichert bei `--record`
    /// die Reihe; nach dem Ende der Schleife aufrufen. `Err`, wenn das
    /// Speichern scheiterte.
    pub fn close_live(&mut self) -> Result<(), String> {
        self.live.as_mut().map_or(Ok(()), Live::close)
    }

    /// Verschiebt nach dem ersten Bild `duration` lang in jedem Bild (Beweis 7).
    pub fn with_auto_pan(mut self, duration: Duration) -> App {
        self.auto_pan = Some(AutoPan::new(duration));
        self
    }

    /// Meldung, falls das Programm wegen eines Fehlers endete.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, message: String) {
        log::error!("{message}");
        self.failure.get_or_insert(message);
        self.gfx = None;
        event_loop.exit();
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

    fn live_event(&mut self, event: kw_ib::worker::LiveEvent) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let applied = live.apply(event, &mut self.chart, &mut self.nav);
        if applied.data {
            self.data_changed();
        }
        let Some(g) = self.gfx.as_mut() else { return };
        if applied.title {
            g.window.set_title(&self.chart.title);
        }
        if applied.frame {
            g.want_frame();
        }
    }

    fn start(&self, event_loop: &ActiveEventLoop) -> Result<Gfx, String> {
        let (min_w, min_h) = self.axes.min_window;
        let attrs = Window::default_attributes()
            .with_title(self.chart.title.clone())
            .with_inner_size(LogicalSize::new(1200.0f64.max(min_w), 700.0f64.max(min_h)))
            .with_min_inner_size(LogicalSize::new(min_w, min_h));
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
        let proxy = self.proxy.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let mark = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            mark.store(true, Ordering::SeqCst);
            let _ = proxy.send_event(UserEvent::DeviceLost(format!("{reason:?} {message}")));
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

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(g) = self.gfx.as_mut() else { return };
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
            self.fail(
                event_loop,
                "Grafikgerät verloren, Programm endet".to_string(),
            );
            return;
        }
        if !ready {
            // Größe 0 oder Konfiguration gescheitert: kein Bild, keine
            // Selbstanforderung. Das nächste Ereignis versucht es erneut.
            return;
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
                    let message = format!("Oberfläche nicht wiederherstellbar: {e}");
                    self.fail(event_loop, message);
                    return;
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

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() || self.failure.is_some() {
            return;
        }
        match self.start(event_loop) {
            Ok(mut g) => {
                g.want_frame();
                self.gfx = Some(g);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::DeviceLost(reason) => {
                if self.gfx.is_some() {
                    self.fail(
                        event_loop,
                        format!("Grafikgerät verloren ({reason}), Programm endet"),
                    );
                }
            }
            UserEvent::Live(e) => self.live_event(e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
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
                        return;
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
            let Some(g) = self.gfx.as_mut() else { return };
            if changed || cross_moved {
                g.want_frame();
            } else if g.policy.external_event() {
                g.window.request_redraw();
            }
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                // Nur anhalten; gespeichert wird nach der Schleife, damit das
                // Fenster sofort zugeht (Codex S5 R1).
                if let Some(live) = self.live.as_mut() {
                    live.stop();
                }
                self.gfx = None;
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.key(&event),
            WindowEvent::Resized(size) => {
                let Some(g) = self.gfx.as_mut() else { return };
                g.config.width = size.width;
                g.config.height = size.height;
                g.configure();
                g.policy.want_frame();
                if g.configured {
                    g.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let Some(g) = self.gfx.as_mut() else { return };
                log::info!("Skalierung {scale_factor}");
                g.want_frame();
            }
            WindowEvent::Occluded(false) => {
                let Some(g) = self.gfx.as_mut() else { return };
                g.want_frame();
            }
            _ => {
                let Some(g) = self.gfx.as_mut() else { return };
                if g.policy.external_event() {
                    g.window.request_redraw();
                }
            }
        }
    }
}
