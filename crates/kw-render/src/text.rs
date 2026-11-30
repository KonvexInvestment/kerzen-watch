//! Text über glyphon mit der mitgelieferten Schrift Fira Mono (SIL Open Font
//! License 1.1, `assets/FiraMono-LICENSE`). Fira Mono hat gleich breite
//! Ziffern und sieht auf macOS und Windows gleich aus, weil keine
//! Systemschrift geladen wird.
//!
//! In S2 zeigt die Schicht nur den Hinweis aus [`kw_core::Scene`]; S4 nutzt
//! sie für Achsen und Fadenkreuz.

use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer,
};
use kw_core::Hint;

use crate::color::Srgb8;

/// Schriftdatei, fest im Programm.
pub const FONT: &[u8] = include_bytes!("../assets/FiraMono-Medium.ttf");
/// Urheberrecht und SIL Open Font License 1.1 der Schrift; wird mit dem
/// Programm ausgeliefert (`kerzen-watch --lizenzen`).
pub const FONT_LICENSE: &str = include_str!("../assets/FiraMono-LICENSE");
/// Familienname in der Schriftdatei.
pub const FONT_FAMILY: &str = "Fira Mono";
/// Schriftgröße und Zeilenhöhe in logischen Pixeln.
pub const FONT_SIZE: f32 = 13.0;
pub const LINE_HEIGHT: f32 = 16.0;

/// Fehler beim Vorbereiten oder Zeichnen von Text.
#[derive(Debug)]
pub struct TextError(pub String);

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text: {}", self.0)
    }
}

impl std::error::Error for TextError {}

/// Schriftsystem, Atlas und Renderer für einzelne Textzeilen.
pub struct TextLayer {
    font_system: FontSystem,
    swash: SwashCache,
    viewport: glyphon::Viewport,
    atlas: TextAtlas,
    renderer: TextRenderer,
    buffer: Buffer,
    shown: Option<(&'static str, f32)>,
    active: bool,
}

/// Schriftsystem nur mit der mitgelieferten Schrift.
pub fn font_system() -> FontSystem {
    let mut db = glyphon::fontdb::Database::new();
    db.load_font_data(FONT.to_vec());
    db.set_monospace_family(FONT_FAMILY);
    db.set_sans_serif_family(FONT_FAMILY);
    FontSystem::new_with_locale_and_db("de-DE".to_string(), db)
}

impl TextLayer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> TextLayer {
        let mut font_system = font_system();
        let cache = Cache::new(device);
        let viewport = glyphon::Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);
        let buffer = Buffer::new(&mut font_system, Metrics::new(FONT_SIZE, LINE_HEIGHT));
        TextLayer {
            font_system,
            swash: SwashCache::new(),
            viewport,
            atlas,
            renderer,
            buffer,
            shown: None,
            active: false,
        }
    }

    /// Bereitet den Hinweis vor (oder nichts, wenn `hint` fehlt).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        scale: f64,
        hint: Option<&Hint>,
        color: Srgb8,
    ) -> Result<(), TextError> {
        // Erst nach einem erfolgreichen `prepare` wieder zeichnen: scheitert
        // es (etwa Atlas voll), kann glyphon schon Teile der neuen Lage
        // gesammelt haben, während der Puffer noch die alte enthält.
        self.active = false;
        let Some(hint) = hint else {
            return Ok(());
        };
        let scale = scale as f32;
        if self.shown != Some((hint.text, scale)) {
            self.buffer.set_size(None, None);
            self.buffer.set_text(
                hint.text,
                &Attrs::new().family(Family::Name(FONT_FAMILY)),
                Shaping::Advanced,
                None,
            );
            self.buffer.shape_until_scroll(&mut self.font_system, false);
            self.shown = Some((hint.text, scale));
        }
        let (w, h) = self.buffer.layout_runs().fold((0f32, 0f32), |(w, h), run| {
            (w.max(run.line_w), h.max(run.line_top + run.line_height))
        });
        let left = (hint.center_x as f32 - w * scale / 2.0).round();
        let top = (hint.center_y as f32 - h * scale / 2.0).round();
        self.viewport.update(queue, Resolution { width, height });
        let area = TextArea {
            buffer: &self.buffer,
            left,
            top,
            scale,
            bounds: TextBounds {
                left: 0,
                top: 0,
                right: i32::try_from(width).unwrap_or(i32::MAX),
                bottom: i32::try_from(height).unwrap_or(i32::MAX),
            },
            default_color: Color::rgb(color.r, color.g, color.b),
            custom_glyphs: &[],
        };
        self.renderer
            .prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [area],
                &mut self.swash,
            )
            .map_err(|e| TextError(e.to_string()))?;
        self.active = true;
        Ok(())
    }

    /// Zeichnet den vorbereiteten Text in den laufenden Pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> Result<(), TextError> {
        if !self.active {
            return Ok(());
        }
        self.renderer
            .render(&self.atlas, &self.viewport, pass)
            .map_err(|e| TextError(e.to_string()))
    }

    /// Nach jedem Bild aufrufen: gibt unbenutzte Glyphen im Atlas frei.
    pub fn trim(&mut self) {
        self.atlas.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_is_the_only_font_and_has_equal_digit_widths() {
        let mut fs = font_system();
        assert_eq!(fs.db().len(), 1);
        let face = fs.db().faces().next().unwrap();
        assert!(
            face.families.iter().any(|(name, _)| name == FONT_FAMILY),
            "{:?}",
            face.families
        );
        assert!(face.monospaced);
        // Ziffern gleich breit: jede Zeile aus zehn gleichen Ziffern ist gleich lang.
        let mut widths = Vec::new();
        for d in '0'..='9' {
            let mut b = Buffer::new(&mut fs, Metrics::new(FONT_SIZE, LINE_HEIGHT));
            b.set_size(None, None);
            b.set_text(
                &d.to_string().repeat(10),
                &Attrs::new().family(Family::Name(FONT_FAMILY)),
                Shaping::Advanced,
                None,
            );
            b.shape_until_scroll(&mut fs, false);
            widths.push(b.layout_runs().map(|r| r.line_w).fold(0f32, f32::max));
        }
        assert!(widths[0] > 0.0);
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
    }
}
