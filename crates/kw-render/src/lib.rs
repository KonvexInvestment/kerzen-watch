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
pub mod vector;

pub use color::{Palette, Srgb8};
pub use gpu::{Configured, GpuError, Headless};
pub use offscreen::{Image, Offscreen};
pub use rects::{ColoredRect, RectRenderer};
pub use text::{TextError, TextLayer, metrics};
pub use vector::VectorRenderer;

use kw_core::Scene;

/// Format aller Ziele: das bevorzugte Format der Oberflächen von Metal und
/// DX12 (`wgpu-core-30.0.2/src/device/global.rs:56`). Das Offscreen-Ziel der
/// Pixeltests nutzt dasselbe Format wie das Fenster.
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// Rechtecke, Vektoren und Text eines Charts für ein Zielformat.
pub struct Renderer {
    rects: RectRenderer,
    vector: VectorRenderer,
    text: TextLayer,
    palette: Palette,
    /// Je Ebene der Szene ([`kw_core::Scene::passes`]) ihre Ausschnitte in
    /// den Puffern.
    passes: Vec<PassRanges>,
}

/// Ausschnitte einer Ebene in den Puffern von Rechtecken, Füllungen und
/// Linien.
#[derive(Debug, Clone, Default)]
struct PassRanges {
    underlays: std::ops::Range<u32>,
    candles: std::ops::Range<u32>,
    overlays: std::ops::Range<u32>,
    fills: std::ops::Range<u32>,
    chart_strokes: std::ops::Range<u32>,
    ui_strokes: std::ops::Range<u32>,
}

/// Bereich `start..start + len`, an `u32` gekappt.
fn span(start: &mut u32, len: usize) -> std::ops::Range<u32> {
    let s = *start;
    *start = s.saturating_add(u32::try_from(len).unwrap_or(u32::MAX));
    s..*start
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
            vector: VectorRenderer::new(device, format),
            text: TextLayer::new(device, queue, format),
            palette,
            passes: Vec::new(),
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
            radius: o.radius,
            x: o.x,
            y: o.y,
            w: o.w,
            h: o.h,
            color: palette.ink(o.ink),
        };
        let passes = scene.passes();
        // Je Ebene in den Puffern: Unterlagen, Kerzen, Zusätze bzw.
        // Chart-Linien, UI-Symbole; beim Zeichnen liegen Füllungen zwischen
        // Unterlagen und Kerzen.
        let mut rects: Vec<ColoredRect> = Vec::new();
        let (mut r, mut f, mut st) = (0u32, 0u32, 0u32);
        self.passes.clear();
        for p in &passes {
            let underlays = span(&mut r, p.underlays.len());
            rects.extend(p.underlays.iter().map(ink));
            let candles = span(&mut r, p.rects.len());
            rects.extend(p.rects.iter().map(|c| ColoredRect {
                radius: 0,
                x: c.x,
                y: c.y,
                w: c.w,
                h: c.h,
                color: palette.of(c.direction),
            }));
            let overlays = span(&mut r, p.overlays.len());
            rects.extend(p.overlays.iter().map(ink));
            // Gleiche Reihenfolge wie in `VectorRenderer::prepare`.
            let fill_range = span(&mut f, p.fills.len());
            let chart_strokes = span(&mut st, p.strokes.len());
            let ui_strokes = span(&mut st, p.ui_strokes.len());
            self.passes.push(PassRanges {
                underlays,
                candles,
                overlays,
                fills: fill_range,
                chart_strokes,
                ui_strokes,
            });
        }
        self.rects
            .prepare_colored(device, queue, width, height, &rects);
        self.vector
            .prepare(device, queue, width, height, &passes, palette);
        self.text
            .prepare(device, queue, width, height, scale, &passes, palette)
    }

    /// Ein Pass: Hintergrund löschen, dann je Ebene Unterlagen, Füllungen,
    /// Kerzen, Zeichnungslinien, Zusatzrechtecke, UI-Vektoren und Text; jede
    /// Ebene liegt ganz über der davor.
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
        for (i, p) in self.passes.iter().enumerate() {
            self.rects.draw_range(&mut pass, p.underlays.clone());
            self.vector.draw_fills(&mut pass, p.fills.clone());
            self.rects.draw_range(&mut pass, p.candles.clone());
            self.vector.draw_strokes(&mut pass, p.chart_strokes.clone());
            self.rects.draw_range(&mut pass, p.overlays.clone());
            self.vector.draw_strokes(&mut pass, p.ui_strokes.clone());
            self.text.draw(i, &mut pass)?;
        }
        Ok(())
    }

    /// Nach jedem gezeigten Bild.
    pub fn after_frame(&mut self) {
        self.text.trim();
    }
}
