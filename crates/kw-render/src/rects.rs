//! Instanz-Pipeline für achsparallele Rechtecke (Plan S2.2).
//!
//! Jedes [`kw_core::Rect`] wird eine Instanz aus vier Ecken
//! (Dreiecksstreifen). Kanten liegen auf ganzen Pixeln; mit Pixelmitten bei
//! `x + 0,5` deckt ein Rechteck `[x0, x1) × [y0, y1)` genau diese Pixel ab.
//! Ohne Multisampling und mit flacher Farbe entstehen an den Kanten keine
//! Zwischenfarben.

use kw_core::Rect;

use crate::color::{Palette, Srgb8};

/// Bytes je Instanz: Rechteck `vec4<f32>` und Farbe `vec4<f32>`, dazu Radius.
pub const INSTANCE_SIZE: u64 = 36;
const UNIFORM_SIZE: u64 = 16;

const ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32];

/// Pipeline, Puffer und Zahl der vorbereiteten Instanzen.
pub struct RectRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    capacity: u64,
    count: u32,
}

impl RectRenderer {
    /// Pipeline für Ziele im Format `format`.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> RectRenderer {
        let shader = device.create_shader_module(wgpu::include_wgsl!("rects.wgsl"));
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rects.screen"),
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
            label: Some("rects"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rects"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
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
                module: &shader,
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
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rects.screen"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rects.screen"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let capacity = 1024;
        let instances = instance_buffer(device, capacity);
        RectRenderer {
            pipeline,
            uniform,
            bind_group,
            instances,
            capacity,
            count: 0,
        }
    }

    /// Lädt die Rechtecke für ein Ziel von `width × height` physischen Pixeln.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rects: &[Rect],
        palette: &Palette,
    ) {
        let items: Vec<ColoredRect> = rects
            .iter()
            .map(|r| ColoredRect {
                radius: 0,
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                color: palette.of(r.direction),
            })
            .collect();
        self.prepare_colored(device, queue, width, height, &items);
    }

    /// Wie [`Self::prepare`], mit einer eigenen Farbe je Rechteck.
    pub fn prepare_colored(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rects: &[ColoredRect],
    ) {
        let mut screen = Vec::with_capacity(UNIFORM_SIZE as usize);
        for v in [width as f32, height as f32, 0.0, 0.0] {
            screen.extend_from_slice(&v.to_ne_bytes());
        }
        queue.write_buffer(&self.uniform, 0, &screen);

        let needed = rects.len() as u64;
        if needed > self.capacity {
            self.capacity = needed.next_power_of_two();
            self.instances = instance_buffer(device, self.capacity);
        }
        if !rects.is_empty() {
            queue.write_buffer(&self.instances, 0, &encode(rects));
        }
        self.count = u32::try_from(rects.len()).unwrap_or(u32::MAX);
    }

    /// Zeichnet alle vorbereiteten Rechtecke in den laufenden Pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(pass, 0..self.count);
    }

    /// Zeichnet einen Ausschnitt der vorbereiteten Rechtecke.
    pub fn draw_range(&self, pass: &mut wgpu::RenderPass<'_>, range: std::ops::Range<u32>) {
        let start = range.start.min(self.count);
        let end = range.end.min(self.count);
        if start >= end {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(
            0,
            self.instances
                .slice(..u64::from(self.count) * INSTANCE_SIZE),
        );
        pass.draw(0..4, start..end);
    }
}

fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rects.instances"),
        size: capacity * INSTANCE_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Rechteck in physischen Pixeln mit Farbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColoredRect {
    pub radius: u16,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub color: Srgb8,
}

/// Instanzdaten: `x, y, w, h` und die lineare Farbe.
pub fn encode(rects: &[ColoredRect]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rects.len() * INSTANCE_SIZE as usize);
    for r in rects {
        let c = r.color.linear();
        let values = [
            r.x as f32,
            r.y as f32,
            r.w as f32,
            r.h as f32,
            c[0] as f32,
            c[1] as f32,
            c[2] as f32,
            c[3] as f32,
            f32::from(r.radius),
        ];
        for v in values {
            out.extend_from_slice(&v.to_ne_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{Direction, Part};

    #[test]
    fn instance_layout_is_rect_then_colour() {
        let r = Rect {
            x: 3,
            y: 20,
            w: 5,
            h: 11,
            direction: Direction::Up,
            part: Part::Body,
        };
        let p = Palette::default();
        let item = ColoredRect {
            radius: 0,
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            color: p.of(r.direction),
        };
        let bytes = encode(&[item]);
        assert_eq!(bytes.len() as u64, INSTANCE_SIZE);
        let f: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_ne_bytes(*c))
            .collect();
        assert_eq!(&f[..4], &[3.0, 20.0, 5.0, 11.0]);
        let up = p.up.linear();
        assert_eq!(f[4], up[0] as f32);
        assert_eq!(f[7], 1.0);
    }
}
