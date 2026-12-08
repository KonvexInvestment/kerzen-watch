//! Instanz-Pipelines für halbtransparente Flächen ([`kw_core::Fill`]) und
//! kantengeglättete Linien ([`kw_core::Stroke`]) in physischen Pixeln.
//!
//! Beide Pipelines nutzen `ALPHA_BLENDING` und schneiden im Fragment-Shader
//! exakt am Clip-Rechteck ab, sodass schräge Trendlinien, Kanäle und
//! UI-Symbole nie in benachbarte Zellen oder Achsen ragen.

use std::ops::Range;

use kw_core::{Fill, PlotRect, Scene, Stroke};

use crate::color::Palette;

/// Bytes je Instanz (4 × `vec4<f32>`), für Füllungen und Linien gleich.
pub const INSTANCE_SIZE: u64 = 64;
const UNIFORM_SIZE: u64 = 16;

const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
    2 => Float32x4,
    3 => Float32x4
];

/// Renderer für halbtransparente Vierecke und kantengeglättete Linien.
pub struct VectorRenderer {
    fill_pipeline: wgpu::RenderPipeline,
    stroke_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    fill_instances: wgpu::Buffer,
    fill_capacity: u64,
    fill_count: u32,
    stroke_instances: wgpu::Buffer,
    stroke_capacity: u64,
    stroke_count: u32,
}

impl VectorRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> VectorRenderer {
        let fill_shader = device.create_shader_module(wgpu::include_wgsl!("fills.wgsl"));
        let stroke_shader = device.create_shader_module(wgpu::include_wgsl!("strokes.wgsl"));
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vector.screen"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vector"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let make_pipeline = |label, module: &wgpu::ShaderModule| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_SIZE,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &ATTRS,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let fill_pipeline = make_pipeline("vector.fills", &fill_shader);
        let stroke_pipeline = make_pipeline("vector.strokes", &stroke_shader);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vector.screen"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vector.screen"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let cap = 256;
        let fill_instances = instance_buffer(device, "vector.fills", cap);
        let stroke_instances = instance_buffer(device, "vector.strokes", cap);
        VectorRenderer {
            fill_pipeline,
            stroke_pipeline,
            uniform,
            bind_group,
            fill_instances,
            fill_capacity: cap,
            fill_count: 0,
            stroke_instances,
            stroke_capacity: cap,
            stroke_count: 0,
        }
    }

    /// Lädt Füllungen und Linien aller Ebenen ([`Scene::passes`]) für ein
    /// Ziel von `width × height` physischen Pixeln, direkt aus der Szene
    /// ohne Kopie. Reihenfolge in den Puffern: Füllungen Ebene für Ebene;
    /// Linien je Ebene erst die Chart-Linien, dann die UI-Symbole.
    /// Gezeichnet wird in Ausschnitten ([`Self::draw_fills`],
    /// [`Self::draw_strokes`]), die der Aufrufer in derselben Reihenfolge
    /// zählt.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        passes: &[&Scene],
        palette: &Palette,
    ) {
        let fills = || passes.iter().flat_map(|p| p.fills.iter());
        let strokes = || {
            passes
                .iter()
                .flat_map(|p| p.strokes.iter().chain(p.ui_strokes.iter()))
        };
        let total_fills: usize = passes.iter().map(|p| p.fills.len()).sum();
        let total_strokes: usize = passes
            .iter()
            .map(|p| p.strokes.len() + p.ui_strokes.len())
            .sum();
        self.fill_count = u32::try_from(total_fills).unwrap_or(u32::MAX);
        self.stroke_count = u32::try_from(total_strokes).unwrap_or(u32::MAX);
        if self.fill_count == 0 && self.stroke_count == 0 {
            return;
        }
        let mut screen = Vec::with_capacity(UNIFORM_SIZE as usize);
        for v in [width as f32, height as f32, 0.0, 0.0] {
            screen.extend_from_slice(&v.to_ne_bytes());
        }
        queue.write_buffer(&self.uniform, 0, &screen);

        let needed_fills = total_fills as u64;
        if needed_fills > self.fill_capacity {
            self.fill_capacity = needed_fills.next_power_of_two();
            self.fill_instances = instance_buffer(device, "vector.fills", self.fill_capacity);
        }
        if total_fills > 0 {
            let bytes = encode_fills_counted(fills(), total_fills, palette);
            queue.write_buffer(&self.fill_instances, 0, &bytes);
        }

        let needed_strokes = total_strokes as u64;
        if needed_strokes > self.stroke_capacity {
            self.stroke_capacity = needed_strokes.next_power_of_two();
            self.stroke_instances = instance_buffer(device, "vector.strokes", self.stroke_capacity);
        }
        if total_strokes > 0 {
            let bytes = encode_strokes_counted(strokes(), total_strokes, palette);
            queue.write_buffer(&self.stroke_instances, 0, &bytes);
        }
    }

    /// Zeichnet einen Ausschnitt der vorbereiteten Füllungen (die einer
    /// Ebene).
    pub fn draw_fills(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<u32>) {
        let start = range.start.min(self.fill_count);
        let end = range.end.min(self.fill_count);
        if start >= end {
            return;
        }
        pass.set_pipeline(&self.fill_pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(
            0,
            self.fill_instances
                .slice(..u64::from(self.fill_count) * INSTANCE_SIZE),
        );
        pass.draw(0..4, start..end);
    }

    /// Zeichnet einen Ausschnitt der vorbereiteten Linien (etwa die
    /// Chart-Linien oder die UI-Symbole einer Ebene).
    pub fn draw_strokes(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<u32>) {
        let start = range.start.min(self.stroke_count);
        let end = range.end.min(self.stroke_count);
        if start >= end {
            return;
        }
        pass.set_pipeline(&self.stroke_pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(
            0,
            self.stroke_instances
                .slice(..u64::from(self.stroke_count) * INSTANCE_SIZE),
        );
        pass.draw(0..4, start..end);
    }
}

fn instance_buffer(device: &wgpu::Device, label: &str, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: capacity * INSTANCE_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn clip_vec(clip: PlotRect) -> [f32; 4] {
    let x0 = clip.x0 as f32;
    let y0 = clip.y0 as f32;
    let x1 = (i64::from(clip.x0) + i64::from(clip.width)) as f32;
    let y1 = (i64::from(clip.y0) + i64::from(clip.height)) as f32;
    [x0, y0, x1, y1]
}

fn push_f32s(out: &mut Vec<u8>, values: [f32; 16]) {
    for v in values {
        out.extend_from_slice(&v.to_ne_bytes());
    }
}

/// Instanzdaten für [`Fill`].
pub fn encode_fills<'a>(fills: impl IntoIterator<Item = &'a Fill>, palette: &Palette) -> Vec<u8> {
    let iter = fills.into_iter();
    let (hint, _) = iter.size_hint();
    encode_fills_counted(iter, hint, palette)
}

/// Wie [`encode_fills`], mit der Zahl der Füllungen für die Reserve (die
/// Iteratoren über Ebenen kennen sie nicht).
fn encode_fills_counted<'a>(
    fills: impl Iterator<Item = &'a Fill>,
    count: usize,
    palette: &Palette,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * INSTANCE_SIZE as usize);
    for f in fills {
        let c = palette.ink(f.ink).linear();
        let a = f32::from(f.alpha) / 255.0;
        let clip = clip_vec(f.clip);
        push_f32s(
            &mut out,
            [
                f.points[0].0,
                f.points[0].1,
                f.points[1].0,
                f.points[1].1,
                f.points[2].0,
                f.points[2].1,
                f.points[3].0,
                f.points[3].1,
                c[0] as f32,
                c[1] as f32,
                c[2] as f32,
                a,
                clip[0],
                clip[1],
                clip[2],
                clip[3],
            ],
        );
    }
    out
}

/// Instanzdaten für [`Stroke`].
pub fn encode_strokes<'a>(
    strokes: impl IntoIterator<Item = &'a Stroke>,
    palette: &Palette,
) -> Vec<u8> {
    let iter = strokes.into_iter();
    let (hint, _) = iter.size_hint();
    encode_strokes_counted(iter, hint, palette)
}

/// Wie [`encode_strokes`], mit der Zahl der Linien für die Reserve.
fn encode_strokes_counted<'a>(
    strokes: impl Iterator<Item = &'a Stroke>,
    count: usize,
    palette: &Palette,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * INSTANCE_SIZE as usize);
    for s in strokes {
        let c = palette.ink(s.ink).linear();
        let a = f32::from(s.alpha) / 255.0;
        let clip = clip_vec(s.clip);
        push_f32s(
            &mut out,
            [
                s.x0,
                s.y0,
                s.x1,
                s.y1,
                s.width,
                s.dash,
                s.gap,
                0.0,
                c[0] as f32,
                c[1] as f32,
                c[2] as f32,
                a,
                clip[0],
                clip[1],
                clip[2],
                clip[3],
            ],
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{DrawingColor, Ink};

    #[test]
    fn fill_and_stroke_instance_layouts_match_64_bytes() {
        let clip = PlotRect {
            x0: 10,
            y0: 20,
            width: 300,
            height: 200,
        };
        let fill = Fill {
            points: [(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)],
            ink: Ink::Drawing(DrawingColor::Blue),
            alpha: 51,
            clip,
        };
        let p = Palette::default();
        let fb = encode_fills(&[fill], &p);
        assert_eq!(fb.len() as u64, INSTANCE_SIZE);
        let stroke = Stroke {
            x0: 1.0,
            y0: 2.0,
            x1: 30.0,
            y1: 40.0,
            width: 2.0,
            dash: 6.0,
            gap: 4.0,
            ink: Ink::Accent,
            alpha: 255,
            clip,
        };
        let sb = encode_strokes([&stroke], &p);
        assert_eq!(sb.len() as u64, INSTANCE_SIZE);
        let floats: Vec<f32> = sb
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_ne_bytes(*c))
            .collect();
        assert_eq!(&floats[..8], &[1.0, 2.0, 30.0, 40.0, 2.0, 6.0, 4.0, 0.0]);
        assert_eq!(&floats[12..16], &[10.0, 20.0, 310.0, 220.0]);
    }
}
