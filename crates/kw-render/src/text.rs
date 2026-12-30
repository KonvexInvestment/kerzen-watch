//! Fira Mono für Chartwerte, Inter für die Bedienoberfläche. Beide
//! Schriften werden mitgeliefert, Systemschriften werden nicht geladen.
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
use kw_core::{Face, PlotRect, Scene, TextMetrics};

use crate::color::{Palette, Srgb8};

/// Schriftdatei, fest im Programm.
pub const FONT: &[u8] = include_bytes!("../assets/FiraMono-Medium.ttf");
/// Urheberrecht und SIL Open Font License 1.1 der Schrift; wird mit dem
/// Programm ausgeliefert (`kerzen-watch --lizenzen`).
pub const FONT_LICENSE: &str = include_str!("../assets/FiraMono-LICENSE");
const INTER: &[u8] = include_bytes!("../assets/InterVariable.ttf");
pub const INTER_LICENSE: &str = include_str!("../assets/Inter-LICENSE");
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
type Line<'a> = (Face, &'a str, f32, f32, Srgb8, PlotRect);

/// Schriftsystem, Atlas, Renderer und geformte Zeilen. Je Ebene der Szene
/// ([`Scene::passes`]) ein eigener Renderer, damit der Text einer Ebene
/// über den Flächen der Ebenen davor liegt; Atlas und Formen teilen sie.
pub struct TextLayer {
    font_system: FontSystem,
    swash: SwashCache,
    viewport: glyphon::Viewport,
    atlas: TextAtlas,
    renderers: Vec<TextRenderer>,
    shaped: HashMap<Face, HashMap<String, Buffer>>,
    /// Je Ebene: vorbereitet und mit Text.
    active: Vec<bool>,
}

/// Schriftsystem nur mit den mitgelieferten Schriften.
pub fn font_system() -> FontSystem {
    let mut db = glyphon::fontdb::Database::new();
    db.load_font_data(FONT.to_vec());
    db.set_monospace_family(FONT_FAMILY);
    db.load_font_data(INTER.to_vec());
    db.set_sans_serif_family("Inter Variable");
    FontSystem::new_with_locale_and_db("de-DE".to_string(), db)
}

/// Eine Zeile, geformt in logischen Pixeln.
fn shape(font_system: &mut FontSystem, text: &str) -> Buffer {
    shape_face(font_system, text, Face::Mono)
}

fn shape_face(font_system: &mut FontSystem, text: &str, face: Face) -> Buffer {
    shape_sized(font_system, text, face, None)
}

/// Umbruch nach den realen Breiten der mitgelieferten Schriften.
/// Auch lange Wörter und Umlaute werden an Glyphengrenzen getrennt.
pub fn wrap_lines(fonts: &mut FontSystem, text: &str, face: Face, width: f32) -> Vec<String> {
    let buf = shape_sized(fonts, text, face, Some(width.max(1.)));
    buf.layout_runs()
        .filter_map(|run| {
            let start = run.glyphs.iter().map(|g| g.start).min()?;
            let end = run.glyphs.iter().map(|g| g.end).max()?;
            let line = run.text.get(start..end)?.trim();
            (!line.is_empty()).then(|| line.to_owned())
        })
        .collect()
}

fn shape_sized(font_system: &mut FontSystem, text: &str, face: Face, width: Option<f32>) -> Buffer {
    use glyphon::Weight;
    let (size, weight) = match face {
        Face::Mono => (FONT_SIZE, Weight::MEDIUM),
        Face::Title => (15.0, Weight::BOLD),
        Face::Body => (13.0, Weight::MEDIUM),
        Face::Button => (13.0, Weight::SEMIBOLD),
        Face::Caption => (11.5, Weight::SEMIBOLD),
        Face::Tool => (10.5, Weight::MEDIUM),
    };
    let family = if face == Face::Mono {
        Family::Name(FONT_FAMILY)
    } else {
        Family::SansSerif
    };
    let mut b = Buffer::new(font_system, Metrics::new(size, LINE_HEIGHT));
    b.set_size(width, None);
    b.set_text(
        text,
        &Attrs::new().family(family).weight(weight),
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
                    .entry(Face::Mono)
                    .or_default()
                    .entry(hint.text.clone())
                    .or_insert_with(|| shape(&mut self.font_system, &hint.text));
                let (w, h) = extent(b);
                let left = (hint.center_x as f32 - w * scale / 2.0).round();
                let top = (hint.center_y as f32 - h * scale / 2.0).round();
                lines.push((
                    Face::Mono,
                    hint.text.as_str(),
                    left,
                    top,
                    palette.text,
                    hint.clip,
                ));
            }
            for l in &scene.labels {
                let cache = self.shaped.entry(l.face).or_default();
                if !cache.contains_key(&l.text) {
                    let b = shape_face(&mut self.font_system, &l.text, l.face);
                    cache.insert(l.text.clone(), b);
                }
                // Für proportional gesetzte Schaltflächen zählt die wirklich
                // geformte Breite, auch bei unterschiedlicher Skalierung.
                let left = if matches!(l.face, Face::Button | Face::Tool) {
                    let w = extent(&cache[&l.text]).0 * scale;
                    l.clip.x0 as f32 + ((l.clip.width as f32 - w) * 0.5).max(0.0).round()
                } else {
                    l.left as f32
                };
                lines.push((
                    l.face,
                    l.text.as_str(),
                    left,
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
            let areas = lines
                .iter()
                .map(|(face, text, left, top, c, clip)| TextArea {
                    buffer: &shaped[face][*text],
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
        if self.shaped.values().map(HashMap::len).sum::<usize>() > CACHE_LIMIT {
            let used: std::collections::HashSet<_> =
                per_pass.iter().flatten().map(|l| (l.0, l.1)).collect();
            for (&face, cache) in &mut self.shaped {
                cache.retain(|text, _| used.contains(&(face, text.as_str())));
            }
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
    fn wrap_lines_preserves_words_umlauts_and_long_runs() {
        let mut fs = font_system();
        let text = "Überprüfen der Bären und Bullen. LangfristigeLiefervereinbarungen";
        let lines = wrap_lines(&mut fs, text, Face::Body, 100.);
        assert!(lines.len() > 3);
        assert_eq!(lines.join("").replace(' ', ""), text.replace(' ', ""));
        for line in lines {
            assert!(
                extent(&shape_face(&mut fs, &line, Face::Body)).0 < 101.,
                "{line}"
            );
        }
    }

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
    fn both_fonts_are_bundled_and_chart_digits_have_equal_widths() {
        let mut fs = font_system();
        assert_eq!(fs.db().len(), 2);
        let inter = fs.db().faces().find(|f| !f.monospaced).unwrap().id;
        let ui = shape_face(&mut fs, "Größe", Face::Button);
        assert!(
            ui.layout_runs()
                .flat_map(|run| run.glyphs)
                .all(|g| g.font_id == inter && g.glyph_id != 0)
        );
        let face = fs.db().faces().find(|f| f.monospaced).unwrap();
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
    fn proportional_buttons_fit_their_clips() {
        use kw_core::{
            BarSize, ChartStyle, Grid, RailState, ToolRailLayout, TopBarLayout, TopBarState,
            toolrail_scene, topbar_scene,
        };
        let mut fs = font_system();
        let metrics = metrics();
        let state = TopBarState {
            symbol: "DEMO",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M15),
            grid: Grid::new(2, 2).unwrap(),
            layout_open: false,
            same_size: false,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            extended_hours: false,
            chart_style: ChartStyle::HeikinAshi,
            chart_style_open: false,
            continuous: None,
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for width in [460, 750, 990, 1040, 1200, 1440, 1600] {
                let w = (f64::from(width) * scale).round() as u32;
                let h = (800.0 * scale).round() as u32;
                let bar = TopBarLayout::new(w, h, scale, metrics, &state).unwrap();
                let rail = ToolRailLayout::new(w, h, bar.height, scale).unwrap();
                let mut scene = Scene::default();
                topbar_scene(&bar, &state, None, &mut scene);
                toolrail_scene(&rail, RailState::default(), None, &mut scene);
                for label in &scene.labels {
                    if matches!(label.face, Face::Button | Face::Tool) {
                        let shaped = shape_face(&mut fs, &label.text, label.face);
                        let needed = (extent(&shaped).0 * scale as f32).round() as u32;
                        assert!(
                            needed <= label.clip.width,
                            "{} at {width} × {scale}: {needed} > {}",
                            label.text,
                            label.clip.width
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn indicator_library_labels_fit_at_each_layout_breakpoint() {
        use kw_core::indicator_menu::{Editor, Filter, Library};
        use kw_core::{Indicator, IndicatorMenuLayout, indicator_menu_scene};
        use std::collections::BTreeMap;

        let mut fs = font_system();
        let m = metrics();
        let mut widths = HashMap::new();
        let mut overflow = BTreeMap::new();
        for (lw, lh) in [
            (340, 228),
            (360, 240),
            (430, 450),
            (460, 450),
            (494, 800),
            (506, 800),
            (582, 530),
            (600, 700),
            (760, 500),
            (820, 720),
            (1200, 800),
        ] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let w = (f64::from(lw) * scale).round() as u32;
                let h = (f64::from(lh) * scale).round() as u32;
                let mut check = |lib: &Library, chosen: &[Indicator]| {
                    let menu = IndicatorMenuLayout::new(w, h, scale, m, chosen, lib).unwrap();
                    let mut scene = Scene::default();
                    indicator_menu_scene(&menu, None, &mut scene);
                    for l in scene.all_labels() {
                        let width = widths.entry((l.face, l.text.clone())).or_insert_with(|| {
                            let b = shape_face(&mut fs, &l.text, l.face);
                            assert!(
                                b.layout_runs()
                                    .flat_map(|run| run.glyphs)
                                    .all(|g| g.glyph_id != 0),
                                "Fehlendes Zeichen in {}",
                                l.text
                            );
                            extent(&b).0
                        });
                        let needed = (*width * scale as f32).round() as u32;
                        if needed > l.clip.width {
                            overflow.entry(l.text.clone()).or_insert((
                                lw,
                                scale,
                                needed,
                                l.clip.width,
                            ));
                        }
                    }
                    menu.capacity
                };
                let mut lib = Library::default();
                let chosen = [Indicator::Sma(50), Indicator::Sma(200)];
                while lib.first < Indicator::MENU.len() {
                    lib.first += check(&lib, &chosen);
                }
                lib.filter = Filter::Favorites;
                check(&lib, &chosen);
                lib.input(&"w".repeat(64), &chosen);
                check(&lib, &chosen);
                for study in Indicator::MENU {
                    if let Some(editor) = Editor::new(study) {
                        let mut lib = Library {
                            editor: Some(editor),
                            ..Library::default()
                        };
                        check(&lib, &[study]);
                        lib.input("10010000", &[study]);
                        check(&lib, &[study]);
                    }
                }
            }
        }
        assert!(overflow.is_empty(), "{overflow:#?}");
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
