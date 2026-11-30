//! Offscreen-Ziel mit Rücklesen (Plan S2.2), für Pixeltests auf Metal und DX12.

use crate::gpu::GpuError;

/// Gelesenes Bild, Pixel zeilenweise von oben links, RGBA mit 8 Bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Image {
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * self.width + x) as usize]
    }
}

/// Prüft vor dem Anlegen, ob ein Ziel dieser Größe auf dem Gerät möglich
/// ist: Seitenlänge der Textur und Größe des Rücklesepuffers. Sonst bräche
/// wgpu mit einem Gerätefehler ab (Codex S3 R1).
pub fn check_size(limits: &wgpu::Limits, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!("{width} × {height} px: keine Fläche"));
    }
    let max = limits.max_texture_dimension_2d;
    if width > max || height > max {
        return Err(format!(
            "{width} × {height} px: größer, als das Gerät erlaubt (höchstens {max} px je Seite)"
        ));
    }
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let bytes = (u64::from(width) * 4).div_ceil(align) * align * u64::from(height);
    if bytes > limits.max_buffer_size {
        return Err(format!(
            "{width} × {height} px: Rücklesepuffer {bytes} Byte, das Gerät erlaubt höchstens {}",
            limits.max_buffer_size
        ));
    }
    Ok(())
}

/// Textur als Zeichenziel und Puffer zum Rücklesen.
pub struct Offscreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    width: u32,
    height: u32,
    padded_row: u32,
    format: wgpu::TextureFormat,
}

impl Offscreen {
    /// Ziel von `width × height` Pixeln. Unterstützt sind 4-Byte-Formate in
    /// RGBA- oder BGRA-Reihenfolge.
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Offscreen {
        assert!(
            width > 0 && height > 0,
            "Offscreen-Ziel braucht eine Fläche"
        );
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let padded_row = wgpu::util::align_to(width * 4, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("offscreen.readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Offscreen {
            texture,
            view,
            readback,
            width,
            height,
            padded_row,
            format,
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Kopiert die Textur nach dem Zeichnen in den Rücklesepuffer und liest
    /// sie aus. `encoder` enthält das Zeichnen; er wird hier abgeschickt.
    pub fn read(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
    ) -> Result<Image, GpuError> {
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        let index = queue.submit(Some(encoder.finish()));
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: Some(std::time::Duration::from_secs(10)),
            })
            .map_err(|e| GpuError::Device(format!("Warten auf das Bild: {e}")))?;
        rx.recv()
            .map_err(|_| GpuError::NotReady("Rücklesen"))?
            .map_err(|e| GpuError::Device(format!("Rücklesen: {e}")))?;
        let bgra = matches!(
            self.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut pixels = Vec::with_capacity((self.width * self.height) as usize);
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Device(format!("Rücklesen: {e}")))?;
            for row in data.chunks_exact(self.padded_row as usize) {
                for &[a, b, c, d] in row[..(self.width * 4) as usize].as_chunks::<4>().0 {
                    pixels.push(if bgra { [c, b, a, d] } else { [a, b, c, d] });
                }
            }
        }
        self.readback.unmap();
        Ok(Image {
            width: self.width,
            height: self.height,
            pixels,
        })
    }
}

#[cfg(test)]
mod size_tests {
    use super::check_size;

    #[test]
    fn sizes_beyond_the_limits_are_refused() {
        let limits = wgpu::Limits::default();
        assert!(check_size(&limits, 2880, 5120).is_ok());
        assert!(check_size(&limits, 4_294_967_295, 1).is_err());
        assert!(check_size(&limits, 0, 10).is_err());
        let max = limits.max_texture_dimension_2d;
        assert!(check_size(&limits, max, 1).is_ok());
        assert!(check_size(&limits, max + 1, 1).is_err());
        // Puffer zu groß bei erlaubter Seitenlänge
        let small = wgpu::Limits {
            max_buffer_size: 1 << 20,
            ..limits
        };
        assert!(check_size(&small, 1024, 1024).is_err());
    }
}
