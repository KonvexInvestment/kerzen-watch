//! Instanz, Adapter und Gerät (Plan S2.2).
//!
//! Nur Metal und DX12 sind eingeschaltet. Der Adapter wird mit
//! `PowerPreference::HighPerformance` und, wenn es eine Oberfläche gibt,
//! passend zu ihr gewählt. Auf nativen Backends sind die Futures von wgpu
//! sofort fertig (`backend/wgpu_core.rs:882`, `:962`); [`block_on`] fragt sie
//! deshalb nur ab, ohne eigenen Executor.

use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// Fehler beim Aufbau der Grafik.
#[derive(Debug)]
pub enum GpuError {
    NoAdapter(String),
    Device(String),
    Surface(String),
    NotReady(&'static str),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter(e) => write!(f, "kein passender Grafikadapter: {e}"),
            GpuError::Device(e) => write!(f, "Grafikgerät nicht verfügbar: {e}"),
            GpuError::Surface(e) => write!(f, "Fensteroberfläche nicht verfügbar: {e}"),
            GpuError::NotReady(what) => write!(f, "{what} wurde nicht fertig"),
        }
    }
}

impl std::error::Error for GpuError {}

/// Backends, die kerzen-watch nutzt.
pub const BACKENDS: wgpu::Backends = wgpu::Backends::METAL.union(wgpu::Backends::DX12);

/// Neue Instanz mit Metal und DX12.
pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: BACKENDS,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

/// Adapter mit hoher Leistung, auf Wunsch passend zur Oberfläche.
pub fn adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, GpuError> {
    let options = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: surface,
        ..Default::default()
    };
    block_on(instance.request_adapter(&options), "Adaptersuche")?
        .map_err(|e| GpuError::NoAdapter(e.to_string()))
}

/// Gerät und Warteschlange mit den Grenzen des Adapters, damit große
/// Fenster (4K hochkant, mehrere Bildschirme) die Texturgröße der Hardware
/// nutzen statt der Standardgrenze von 8192 px.
pub fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), GpuError> {
    let desc = wgpu::DeviceDescriptor {
        label: Some("kerzen-watch"),
        required_limits: adapter.limits(),
        ..Default::default()
    };
    block_on(adapter.request_device(&desc), "Geräteanfrage")?
        .map_err(|e| GpuError::Device(e.to_string()))
}

/// Eine Zeile für das Log: Name, Backend und Art des Adapters.
/// Backend und Art des Adapters, ohne seinen Namen: für die Konsole des
/// Fensters (Codex S5 R3). Den Namen nennt [`describe`] im Bericht von
/// `--bench` und im Log mit `KW_LOG=debug`.
pub fn describe_kind(info: &wgpu::AdapterInfo) -> String {
    format!("Backend {:?}, Typ {:?}", info.backend, info.device_type)
}

pub fn describe(info: &wgpu::AdapterInfo) -> String {
    format!(
        "Adapter {:?}, Backend {:?}, Typ {:?}",
        info.name, info.backend, info.device_type
    )
}

/// Wartet auf ein Future, das auf nativen Backends sofort fertig ist.
/// Kommt es nicht binnen 5 s zurück, ist das ein Fehler statt eines Hängers.
pub fn block_on<F: Future>(fut: F, what: &'static str) -> Result<F::Output, GpuError> {
    wait(fut, what, Duration::from_secs(5))
}

fn wait<F: Future>(fut: F, what: &'static str, limit: Duration) -> Result<F::Output, GpuError> {
    let mut fut = pin!(fut);
    let mut cx = Context::from_waker(Waker::noop());
    let started = Instant::now();
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return Ok(v);
        }
        if started.elapsed() > limit {
            return Err(GpuError::NotReady(what));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Ergebnis einer geprüften Konfiguration der Oberfläche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Configured {
    /// Konfiguriert; Texturen dürfen geholt werden.
    Done,
    /// Breite oder Höhe 0 (etwa minimiert): nicht konfiguriert, kein Bild.
    Empty,
    /// Fehlgeschlagen; bis zur nächsten erfolgreichen Konfiguration keine Textur holen.
    Failed(String),
}

/// Konfiguriert die Oberfläche und fängt Fehler in Fehlerbereichen, statt
/// sie an den allgemeinen Handler zu geben. wgpu verbindet die Oberfläche
/// erst nach einer erfolgreichen Konfiguration mit dem Gerät; eine Textur
/// von einer nie erfolgreich konfigurierten Oberfläche führt in den
/// fatalen Pfad (`wgpu-30.0.2/src/backend/wgpu_core.rs:3975-3985`,
/// `:4034`). Deshalb gilt: nur nach `Done` Texturen holen.
pub fn configure_surface(
    device: &wgpu::Device,
    surface: &wgpu::Surface<'_>,
    config: &wgpu::SurfaceConfiguration,
) -> Configured {
    if config.width == 0 || config.height == 0 {
        return Configured::Empty;
    }
    let max = device.limits().max_texture_dimension_2d;
    if config.width > max || config.height > max {
        return Configured::Failed(format!(
            "Fläche {}×{} px größer als die Grenze {max} px",
            config.width, config.height
        ));
    }
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(device, config);
    // In umgekehrter Reihenfolge schließen.
    let errors = [
        block_on(validation.pop(), "Fehlerbereich"),
        block_on(memory.pop(), "Fehlerbereich"),
        block_on(internal.pop(), "Fehlerbereich"),
    ];
    for e in errors {
        match e {
            Ok(None) => {}
            Ok(Some(err)) => return Configured::Failed(err.to_string()),
            Err(err) => return Configured::Failed(err.to_string()),
        }
    }
    Configured::Done
}

/// Instanz, Adapter, Gerät und Warteschlange ohne Fenster, für Offscreen-Bilder.
pub struct Headless {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Headless {
    pub fn new() -> Result<Headless, GpuError> {
        let instance = instance();
        let adapter = adapter(&instance, None)?;
        let (device, queue) = device(&adapter)?;
        Ok(Headless {
            instance,
            adapter,
            device,
            queue,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_future_is_returned() {
        assert_eq!(block_on(async { 7 }, "Test").unwrap(), 7);
    }

    #[test]
    fn pending_future_times_out_instead_of_hanging() {
        let started = Instant::now();
        let r = wait(
            std::future::pending::<()>(),
            "Test",
            Duration::from_millis(30),
        );
        assert!(matches!(r, Err(GpuError::NotReady("Test"))));
        assert!(started.elapsed() >= Duration::from_millis(30));
    }
}
