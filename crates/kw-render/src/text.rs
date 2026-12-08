//! Text über glyphon mit der mitgelieferten Schrift Fira Mono (SIL Open Font
//! License 1.1, `assets/FiraMono-LICENSE`). Fira Mono hat gleich breite
//! Zeichen und sieht auf macOS und Windows gleich aus, weil keine
//! Systemschrift geladen wird.
//!
//! Gezeichnet werden die Hinweise und alle Textzeilen einer
//! [`kw_core::Scene`] (Achsen, Fadenkreuz). Geformte Zeilen bleiben über
//! Bilder hinweg im Speicher; geformt wird nur ein Text, der neu ist.
//! [`metrics`] misst Vorschub und Zeilenhöhe an der Schrift; der Kern
//! rechnet damit die Kästen ohne Überlappung.

use std::collections::HashMap;

use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer,
};
use kw_core::{PlotRect, Scene, TextMetrics};

use crate::color::{Palette, Srgb8};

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

/// Über so vielen geformten Zeilen wird auf die des letzten Bildes gekürzt.
const CACHE_LIMIT: usize = 2048;

/// Fehler beim Vorbereiten oder Zeichnen von Text.
#[derive(Debug)]
pub struct TextError(pub String);

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text: {}", self.0)
    }
}

impl std::error::Error for TextError {}

/// Eine vorbereitete Zeile: Text, links, oben, Farbe, Ausschnitt.
type Line<'a> = (&'a str, f32, f32, Srgb8, PlotRect);

/// Schriftsystem, Atlas, Renderer und geformte Zeilen. Je Ebene der Szene
/// ([`Scene::passes`]) ein eigener Renderer, damit der Text einer Ebene
/// über den Flächen der Ebenen davor liegt; Atlas und Formen teilen sie.
pub struct TextLayer {
    font_system: FontSystem,
    swash: SwashCache,
    viewport: glyphon::Viewport,
    atlas: TextAtlas,
    renderers: Vec<TextRenderer>,
    shaped: HashMap<String, Buffer>,
    /// Je Ebene: vorbereitet und mit Text.
    active: Vec<bool>,
}

/// Schriftsystem nur mit der mitgelieferten Schrift.
pub fn font_system() -> FontSystem {
    let mut db = glyphon::fontdb::Database::new();
    db.load_font_data(FONT.to_vec());
    db.set_monospace_family(FONT_FAMILY);
    db.set_sans_serif_family(FONT_FAMILY);
    FontSystem::new_with_locale_and_db("de-DE".to_string(), db)
}

/// Eine Zeile, geformt in logischen Pixeln.
fn shape(font_system: &mut FontSystem, text: &str) -> Buffer {
    let mut b = Buffer::new(font_system, Metrics::new(FONT_SIZE, LINE_HEIGHT));
    b.set_size(None, None);
    b.set_text(
        text,
        &Attrs::new().family(Family::Name(FONT_FAMILY)),
        Shaping::Advanced,
        None,
    );
    b.shape_until_scroll(font_system, false);
    b
}

/// Breite und Höhe einer geformten Zeile in logischen Pixeln.
fn extent(b: &Buffer) -> (f32, f32) {
    b.layout_runs().fold((0f32, 0f32), |(w, h), run| {
        (w.max(run.line_w), h.max(run.line_top + run.line_height))
    })
}

/// Vorschub und Zeilenhöhe der Schrift in logischen Pixeln, gemessen an
/// zehn Ziffern.
pub fn metrics() -> TextMetrics {
    let mut fs = font_system();
    let (w, _) = extent(&shape(&mut fs, "0000000000"));
    TextMetrics {
        advance: f64::from(w) / 10.0,
        line_height: f64::from(LINE_HEIGHT),
    }
}

fn color(c: Srgb8) -> Color {
    Color::rgb(c.r, c.g, c.b)
}

fn bounds(clip: PlotRect) -> TextBounds {
    let end = |origin: i32, len: u32| {
        i32::try_from(i64::from(origin) + i64::from(len)).unwrap_or(i32::MAX)
    };
    TextBounds {
        left: clip.x0,
        top: clip.y0,
        right: end(clip.x0, clip.width),
        bottom: end(clip.y0, clip.height),
    }
}

impl TextLayer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> TextLayer {
        let font_system = font_system();
        let cache = Cache::new(device);
        let viewport = glyphon::Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);
        TextLayer {
            font_system,
            swash: SwashCache::new(),
            viewport,
            atlas,
            renderers: vec![renderer],
            shaped: HashMap::new(),
            active: Vec::new(),
        }
    }

    /// Bereitet die Hinweise und die Textzeilen jeder Ebene vor
    /// (`passes`, wie [`Scene::passes`] sie liefert).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        scale: f64,
        passes: &[&Scene],
        palette: &Palette,
    ) -> Result<(), TextError> {
        // Erst nach einem erfolgreichen `prepare` wieder zeichnen: scheitert
        // es (etwa Atlas voll), kann glyphon schon Teile der neuen Lage
        // gesammelt haben, während die Zeilen noch die alten sind.
        self.active.clear();
        let scale = scale as f32;
        let mut per_pass: Vec<Vec<Line<'_>>> = Vec::new();
        for scene in passes {
            let mut lines = Vec::new();
            for hint in &scene.hints {
                let b = self
                    .shaped
                    .entry(hint.text.clone())
                    .or_insert_with(|| shape(&mut self.font_system, &hint.text));
                let (w, h) = extent(b);
                let left = (hint.center_x as f32 - w * scale / 2.0).round();
                let top = (hint.center_y as f32 - h * scale / 2.0).round();
                lines.push((hint.text.as_str(), left, top, palette.text, hint.clip));
            }
            for l in &scene.labels {
                if !self.shaped.contains_key(&l.text) {
                    let b = shape(&mut self.font_system, &l.text);
                    self.shaped.insert(l.text.clone(), b);
                }
                lines.push((
                    l.text.as_str(),
                    l.left as f32,
                    l.top as f32,
                    palette.text_of(l.style),
                    l.clip,
                ));
            }
            per_pass.push(lines);
        }
        while self.renderers.len() < per_pass.len() {
            self.renderers.push(TextRenderer::new(
                &mut self.atlas,
                device,
                wgpu::MultisampleState::default(),
                None,
            ));
        }
        if per_pass.iter().any(|l| !l.is_empty()) {
            self.viewport.update(queue, Resolution { width, height });
        }
        let mut result = Ok(());
        let mut active = Vec::with_capacity(per_pass.len());
        for (renderer, lines) in self.renderers.iter_mut().zip(&per_pass) {
            if lines.is_empty() || result.is_err() {
                active.push(false);
                continue;
            }
            let shaped = &self.shaped;
            let areas = lines.iter().map(|(text, left, top, c, clip)| TextArea {
                buffer: &shaped[*text],
                left: *left,
                top: *top,
                scale,
                bounds: bounds(*clip),
                default_color: color(*c),
                custom_glyphs: &[],
            });
            match renderer.prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                areas,
                &mut self.swash,
            ) {
                Ok(()) => active.push(true),
                Err(e) => {
                    active.push(false);
                    result = Err(TextError(e.to_string()));
                }
            }
        }
        // Auch nach einem Fehler kürzen, sonst wüchse der Speicher bei
        // wiederholten Fehlern mit wechselnden Texten (Codex S4 R1).
        if self.shaped.len() > CACHE_LIMIT {
            let used: std::collections::HashSet<&str> =
                per_pass.iter().flatten().map(|l| l.0).collect();
            let keep: HashMap<String, Buffer> = self
                .shaped
                .drain()
                .filter(|(k, _)| used.contains(k.as_str()))
                .collect();
            self.shaped = keep;
        }
        result?;
        self.active = active;
        Ok(())
    }

    /// Zeichnet den vorbereiteten Text der Ebene `index` in den laufenden
    /// Pass.
    pub fn draw(&self, index: usize, pass: &mut wgpu::RenderPass<'_>) -> Result<(), TextError> {
        if !self.active.get(index).copied().unwrap_or(false) {
            return Ok(());
        }
        self.renderers[index]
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

    /// Jedes Zeichen, das Achsen, Fadenkreuz und Hinweis schreiben können:
    /// Ziffern, Zeichen der Zahlen und Zeiten, Wochentage, Monate, O H L C,
    /// Zonenkürzel (Großbuchstaben, `+`), Gedankenstrich, Hinweistext und
    /// das Malzeichen der Raster (`2×2`, [`kw_core::Grid::label`]) sowie
    /// die Zeichen der Optionslinien (`Δ 0.45`, `±1σ`, `−1σ`).
    const ALPHABET: &str = "0123456789.-:+– ABCDEFGHIJKLMNOPQRSTUVWXYZ\
        abcdefghijklmnopqrstuvwxyzäöüÄÖÜß()/%_,·●○×»◆▲▼σΔ±− \
        MoDiMiDoFrSaSo JanFebMärAprMaiJunJulAugSepOktNovDez Keine Kerzen";

    #[test]
    fn every_character_has_its_own_glyph() {
        // Fehlt ein Zeichen in der Schrift, setzt die Formung Glyphe 0
        // (`.notdef`, ein leerer Kasten) ein; in einer Schrift mit gleich
        // breiten Zeichen fiele das an der Breite nicht auf.
        let mut fs = font_system();
        for c in ALPHABET.chars().filter(|c| *c != ' ') {
            let b = shape(&mut fs, &c.to_string());
            let ids: Vec<u16> = b
                .layout_runs()
                .flat_map(|run| run.glyphs.iter().map(|g| g.glyph_id))
                .collect();
            assert_eq!(ids.len(), 1, "{c:?}: {ids:?}");
            assert_ne!(ids[0], 0, "{c:?} fehlt in der Schrift");
        }
        // Gegenprobe: ein Zeichen, das Fira Mono nicht hat (CJK).
        let b = shape(&mut fs, "漢");
        let ids: Vec<u16> = b
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.glyph_id))
            .collect();
        assert_eq!(ids, [0]);
    }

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
            let (w, _) = extent(&shape(&mut fs, &d.to_string().repeat(10)));
            widths.push(w);
        }
        assert!(widths[0] > 0.0);
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
    }

    #[test]
    fn every_axis_character_has_the_measured_advance() {
        // Der Kern rechnet Breiten als Zeichenzahl mal Vorschub; das gilt
        // nur, wenn jedes vorkommende Zeichen genau so breit ist.
        let m = metrics();
        assert!((7.0..9.0).contains(&m.advance), "{m:?}");
        let mut fs = font_system();
        for c in ALPHABET.chars().filter(|c| *c != ' ') {
            let (w, _) = extent(&shape(&mut fs, &c.to_string()));
            assert!(
                (f64::from(w) - m.advance).abs() < 1e-3,
                "{c:?}: {w} statt {}",
                m.advance
            );
        }
        for text in [
            "O 4500.25  H 4501.00  L 4499.75  C 4500.50",
            "Mo 30.11.26 14:35 – 15:20 CST",
            "Mär",
            "2027",
        ] {
            let (w, h) = extent(&shape(&mut fs, text));
            let want = m.width(text, 1.0);
            assert!(
                (f64::from(w) - want).abs() < 1e-2,
                "{text}: {w} statt {want}"
            );
            assert_eq!(f64::from(h), m.line_height);
        }
    }
}
