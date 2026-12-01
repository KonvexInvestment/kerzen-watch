//! Zeichenschicht von kerzen-watch (Plan S2.2).
//!
//! Die CPU rechnet in `kw-core` Rechtecke mit ganzzahligen Kanten in
//! physischen Pixeln; hier werden sie als Instanzen gezeichnet. Dazu kommen
//! Text (glyphon, mitgelieferte Schrift) und ein Offscreen-Ziel mit
//! Rücklesen für Pixeltests.

pub mod color;
pub mod gpu;
pub mod offscreen;
pub mod rects;
pub mod text;

pub use color::{Palette, Srgb8};
pub use gpu::{Configured, GpuError, Headless};
pub use offscreen::{Image, Offscreen};
pub use rects::{ColoredRect, RectRenderer};
pub use text::{TextError, TextLayer, metrics};

use kw_core::Scene;

/// Format aller Ziele: das bevorzugte Format der Oberflächen von Metal und
/// DX12 (`wgpu-core-30.0.2/src/device/global.rs:56`). Das Offscreen-Ziel der
/// Pixeltests nutzt dasselbe Format wie das Fenster.
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// Rechtecke und Text eines Charts für ein Zielformat.
pub struct Renderer {
    rects: RectRenderer,
    text: TextLayer,
    palette: Palette,
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        palette: Palette,
    ) -> Renderer {
        Renderer {
            rects: RectRenderer::new(device, format),
            text: TextLayer::new(device, queue, format),
            palette,
        }
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    /// Lädt eine Szene für ein Ziel von `width × height` physischen Pixeln.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        scale: f64,
        scene: &Scene,
    ) -> Result<(), TextError> {
        let palette = &self.palette;
        let ink = |o: &kw_core::Overlay| ColoredRect {
            x: o.x,
            y: o.y,
            w: o.w,
            h: o.h,
            color: palette.ink(o.ink),
        };
        // Reihenfolge ist Zeichenreihenfolge: Unterlagen, Kerzen, Zusätze.
        let rects: Vec<ColoredRect> = scene
            .underlays
            .iter()
            .map(ink)
            .chain(scene.rects.iter().map(|r| ColoredRect {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                color: palette.of(r.direction),
            }))
            .chain(scene.overlays.iter().map(ink))
            .collect();
        self.rects
            .prepare_colored(device, queue, width, height, &rects);
        self.text
            .prepare(device, queue, width, height, scale, scene, palette)
    }

    /// Ein Pass: Hintergrund löschen, Kerzen und Zusatzrechtecke, dann Text.
    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) -> Result<(), TextError> {
        let bg = self.palette.background.linear();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("chart"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: bg[0],
                        g: bg[1],
                        b: bg[2],
                        a: bg[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.rects.draw(&mut pass);
        self.text.draw(&mut pass)
    }

    /// Nach jedem gezeigten Bild.
    pub fn after_frame(&mut self) {
        self.text.trim();
    }
}
