//! Grafik: gemeinsames Gerät ([`Gpu`]), Oberfläche und Renderer je
//! Fenster ([`Gfx`]) und die Konfiguration der Oberfläche.

use super::*;

/// Instanz, Adapter, Gerät und Warteschlange, geteilt von allen Fenstern,
/// deren Oberfläche der Adapter bedienen kann.
pub(super) struct Gpu {
    pub(super) instance: wgpu::Instance,
    pub(super) adapter: wgpu::Adapter,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    /// Vom Rückruf des Geräts gesetzt, sobald es verloren ist.
    pub(super) lost: Arc<AtomicBool>,
}

impl Gpu {
    /// Adapter passend zu `surface`, Gerät und Rückrufe. `owner`: das
    /// Fenster, dem das Gerät allein gehört; `None` für das gemeinsame.
    pub(super) fn new(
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
pub(super) struct Gfx {
    pub(super) window: Arc<Window>,
    pub(super) gpu: Rc<Gpu>,
    pub(super) surface: wgpu::Surface<'static>,
    pub(super) config: wgpu::SurfaceConfiguration,
    pub(super) configured: bool,
    pub(super) renderer: Renderer,
    pub(super) policy: FramePolicy,
}

impl Gfx {
    pub(super) fn device_lost(&self) -> bool {
        self.gpu.lost.load(Ordering::SeqCst)
    }

    /// Geprüfte Konfiguration mit der aktuellen Größe; merkt sich das Ergebnis.
    pub(super) fn configure(&mut self) -> bool {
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
    pub(super) fn want_frame(&mut self) {
        self.policy.want_frame();
        self.window.request_redraw();
    }
}

/// sRGB-Format (bevorzugt [`TARGET_FORMAT`]), Vsync über `Fifo`, deckend.
pub(super) fn surface_config(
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
