//! Beweis 5: GPU-Pixeltest gegen Pixelmasken aus Handrechnungen, bei
//! Skalierung 1, 1,5 und 2, auf dem Backend des Systems (macOS: Metal,
//! Windows: DX12). Jede Maske steht mit Rechenweg im Kommentar; `.` ist
//! Hintergrund, `U` steigend, `D` fallend, `F` gleich.
//!
//! Läuft nur mit Grafikkarte. Fehlt ein Adapter, scheitert der Test, statt
//! übersprungen zu werden: der Beweis gilt nur mit echtem Rücklesen.

use std::sync::OnceLock;

use kw_core::geometry::{self, Scene};
use kw_core::{Bar, PlotRect, Viewport};
use kw_render::{
    ColoredRect, Headless, Image, Offscreen, Palette, RectRenderer, Renderer, Srgb8, TARGET_FORMAT,
};

fn gpu() -> &'static Headless {
    static GPU: OnceLock<Headless> = OnceLock::new();
    GPU.get_or_init(|| Headless::new().expect("Grafikadapter für den Pixeltest"))
}

fn render(width: u32, height: u32, scale: f64, scene: &Scene) -> Image {
    let g = gpu();
    let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
    r.prepare(&g.device, &g.queue, width, height, scale, scene)
        .expect("vorbereiten");
    let target = Offscreen::new(&g.device, width, height, TARGET_FORMAT);
    let mut encoder = g
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    r.render(&mut encoder, target.view()).expect("zeichnen");
    target
        .read(&g.device, &g.queue, encoder)
        .expect("rücklesen")
}

fn bar(open: f64, high: f64, low: f64, close: f64) -> Bar {
    Bar {
        time: 0,
        open,
        high,
        low,
        close,
        volume: 0.0,
    }
}

fn view(first: f64, spacing: f64, scale: f64, w: u32, h: u32, lo: f64, hi: f64) -> Viewport {
    let plot = PlotRect {
        x0: 0,
        y0: 0,
        width: w,
        height: h,
    };
    Viewport::with_left_edge(first, spacing, lo, hi, plot, scale)
}

fn colour(c: char) -> [u8; 4] {
    let p = Palette::default();
    match c {
        '.' => p.background.rgba(),
        'U' => p.up.rgba(),
        'D' => p.down.rgba(),
        'F' => p.flat.rgba(),
        _ => panic!("unbekanntes Maskenzeichen {c:?}"),
    }
}

/// Vergleicht Pixel für Pixel; bei Abweichung zeigt die Meldung das
/// gelesene Bild als Maske (`?` für Farben außerhalb der Palette).
fn assert_mask(image: &Image, mask: &[&str]) {
    assert_eq!(image.height as usize, mask.len(), "Zeilen");
    let p = Palette::default();
    let name = |px: [u8; 4]| match px {
        x if x == p.background.rgba() => '.',
        x if x == p.up.rgba() => 'U',
        x if x == p.down.rgba() => 'D',
        x if x == p.flat.rgba() => 'F',
        _ => '?',
    };
    let got: Vec<String> = (0..image.height)
        .map(|y| (0..image.width).map(|x| name(image.at(x, y))).collect())
        .collect();
    let mut first_bad = None;
    for (y, row) in mask.iter().enumerate() {
        assert_eq!(row.len(), image.width as usize, "Breite in Zeile {y}");
        for (x, c) in row.chars().enumerate() {
            let px = image.at(x as u32, y as u32);
            if px != colour(c) && first_bad.is_none() {
                first_bad = Some((x, y, c, px));
            }
        }
    }
    if let Some((x, y, c, px)) = first_bad {
        panic!(
            "Pixel ({x}, {y}): erwartet {c:?}, gelesen {px:?}\nerwartet:\n{}\ngelesen:\n{}",
            mask.join("\n"),
            got.join("\n")
        );
    }
}

#[test]
fn backend_is_the_native_one_on_real_hardware() {
    let info = gpu().adapter.get_info();
    // WARP und andere Software-Rasterer melden sich als `Cpu`
    // (`wgpu-hal-30.0.2/src/dx12/adapter.rs:196`); der Beweis gilt nur mit Grafikkarte.
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu, "Software-Adapter");
    let backend = info.backend;
    if cfg!(target_os = "macos") {
        assert_eq!(backend, wgpu::Backend::Metal);
    } else if cfg!(windows) {
        assert_eq!(backend, wgpu::Backend::Dx12);
    }
}

#[test]
fn scale_1_spacing_8() {
    // Skalierung 1: s = 8 logische px · 1 = 8, Körperbreite 5 (6,4 → 5), halbe Breite 2.
    // Plot 16 × 10, Preis 0 unten, 10 oben: y(p) = 10 − p, Zeile r(p) = ⌊10 − p⌋.
    // Kerze 0 (O 3 H 9 L 1 C 6, steigend): Mitte x = ⌊0,5 · 8⌋ = 4.
    //   Docht Spalte 4, Zeilen r(9) = 1 bis r(1) = 9.
    //   Körper Spalten 2–6, Zeilen r(6) = 4 bis r(3) = 7.
    // Kerze 1 (O 7 H 8,5 L 4,5 C 5, fallend): Mitte x = ⌊1,5 · 8⌋ = 12.
    //   Docht Zeilen r(8,5) = ⌊1,5⌋ = 1 bis r(4,5) = ⌊5,5⌋ = 5.
    //   Körper Spalten 10–14, Zeilen r(7) = 3 bis r(5) = 5.
    let bars = [bar(3.0, 9.0, 1.0, 6.0), bar(7.0, 8.5, 4.5, 5.0)];
    let v = view(0.0, 8.0, 1.0, 16, 10, 0.0, 10.0);
    let image = render(16, 10, 1.0, &geometry::scene(&bars, &v));
    assert_mask(
        &image,
        &[
            "................",
            "....U.......D...",
            "....U.......D...",
            "....U.....DDDDD.",
            "..UUUUU...DDDDD.",
            "..UUUUU...DDDDD.",
            "..UUUUU.........",
            "..UUUUU.........",
            "....U...........",
            "....U...........",
        ],
    );
}

#[test]
fn scale_1_5_spacing_12_with_clipped_body_and_flat_bar() {
    // Skalierung 1,5: s = 8 · 1,5 = 12, Körperbreite 9 (9,6 → 9), halbe Breite 4.
    // first = 0,25, Plot 24 × 8, Preis 0 bis 8: r(p) = ⌊8 − p⌋.
    // Kerze 0 (O 2 H 7,5 L 0,5 C 4, steigend): Mitte x = ⌊(0,5 − 0,25) · 12⌋ = 3.
    //   Docht Zeilen r(7,5) = 0 bis r(0,5) = 7.
    //   Körper Spalten −1–7, am linken Rand auf 0–7 geschnitten, Zeilen r(4) = 4 bis r(2) = 6.
    // Kerze 1 (O = C = 5, H 6, L 3, gleich): Mitte x = ⌊1,25 · 12⌋ = 15.
    //   Docht Zeilen r(6) = 2 bis r(3) = 5; Körper Spalten 11–19, eine Zeile r(5) = 3.
    // Kerze 2 (O 1 H 2 L 1 C 2, steigend): Mitte bei ⌊2,25 · 12⌋ = 27 ≥ 24, Docht fehlt;
    //   Körper Spalten 23–31 schneidet die Fläche in Spalte 23, Zeilen r(2) = 6 bis r(1) = 7.
    let bars = [
        bar(2.0, 7.5, 0.5, 4.0),
        bar(5.0, 6.0, 3.0, 5.0),
        bar(1.0, 2.0, 1.0, 2.0),
    ];
    let v = view(0.25, 12.0, 1.5, 24, 8, 0.0, 8.0);
    let image = render(24, 8, 1.5, &geometry::scene(&bars, &v));
    assert_mask(
        &image,
        &[
            "...U....................",
            "...U....................",
            "...U...........F........",
            "...U.......FFFFFFFFF....",
            "UUUUUUUU.......F........",
            "UUUUUUUU.......F........",
            "UUUUUUUU...............U",
            "...U...................U",
        ],
    );
}

#[test]
fn scale_2_spacing_16_with_fractional_prices() {
    // Skalierung 2: s = 8 · 2 = 16, Körperbreite 11 (12,8 → 11), halbe Breite 5.
    // Plot 32 × 12, Preis 100 bis 106: y(p) = (106 − p) / 6 · 12 = 2 · (106 − p).
    // Kerze 0 (O 101,2 H 105,6 L 100,3 C 104,1, steigend): Mitte x = 8, Körper Spalten 3–13.
    //   Docht: y(105,6) = 0,8 → Zeile 0; y(100,3) = 11,4 → Zeile 11.
    //   Körper: y(104,1) = 3,8 → 3; y(101,2) = 9,6 → 9.
    // Kerze 1 (O 103,1 H 103,6 L 102,2 C 102,6, fallend): Mitte x = 24, Körper Spalten 19–29.
    //   Docht: y(103,6) = 4,8 → 4; y(102,2) = 7,6 → 7.
    //   Körper: y(103,1) = 5,8 → 5; y(102,6) = 6,8 → 6.
    let bars = [
        bar(101.2, 105.6, 100.3, 104.1),
        bar(103.1, 103.6, 102.2, 102.6),
    ];
    let v = view(0.0, 16.0, 2.0, 32, 12, 100.0, 106.0);
    let image = render(32, 12, 2.0, &geometry::scene(&bars, &v));
    assert_mask(
        &image,
        &[
            "........U.......................",
            "........U.......................",
            "........U.......................",
            "...UUUUUUUUUUU..................",
            "...UUUUUUUUUUU..........D.......",
            "...UUUUUUUUUUU.....DDDDDDDDDDD..",
            "...UUUUUUUUUUU.....DDDDDDDDDDD..",
            "...UUUUUUUUUUU..........D.......",
            "...UUUUUUUUUUU..................",
            "...UUUUUUUUUUU..................",
            "........U.......................",
            "........U.......................",
        ],
    );
}

#[test]
fn below_one_pixel_per_bar_columns_are_aggregated() {
    // s = 0,5: zwei Kerzen je Spalte, Plot 2 × 10, Preis 0 bis 10: r(p) = ⌊10 − p⌋.
    // Spalte 0 aus Kerzen 0, 1: O 5 (erste), C 4 (letzte), H 9, L 3 → fallend.
    //   Docht Zeilen r(9) = 1 bis r(3) = 7; Körper r(5) = 5 bis r(4) = 6.
    // Spalte 1 aus Kerzen 2, 3: O 4, C 6, H 8,5, L 2,5 → steigend.
    //   Docht Zeilen r(8,5) = 1 bis r(2,5) = 7; Körper r(6) = 4 bis r(4) = 6.
    // Docht und Körper haben dieselbe Farbe, die Spalte ist also durchgehend.
    let bars = [
        bar(5.0, 9.0, 4.0, 6.0),
        bar(6.0, 7.0, 3.0, 4.0),
        bar(4.0, 8.5, 3.5, 5.0),
        bar(5.0, 6.5, 2.5, 6.0),
    ];
    let v = view(0.0, 0.5, 1.0, 2, 10, 0.0, 10.0);
    let image = render(2, 10, 1.0, &geometry::scene(&bars, &v));
    assert_mask(
        &image,
        &["..", "DU", "DU", "DU", "DU", "DU", "DU", "DU", "..", ".."],
    );
}

/// Zeichnet die Rechtecke in der Reihenfolge der Liste auf der CPU.
fn cpu_raster(width: u32, height: u32, rects: &[kw_core::Rect]) -> Vec<[u8; 4]> {
    let p = Palette::default();
    let mut px = vec![p.background.rgba(); (width * height) as usize];
    for r in rects {
        for y in r.y..r.y + r.h as i32 {
            for x in r.x..r.x + r.w as i32 {
                if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                    px[(y as u32 * width + x as u32) as usize] = p.of(r.direction).rgba();
                }
            }
        }
    }
    px
}

#[test]
fn gpu_matches_the_rectangles_exactly_on_a_busy_scene() {
    // Prüft nur den GPU-Weg: Viele Kerzen bei allen Bereichen von s, mit
    // gebrochenem Start und Preisen am Rand; das GPU-Bild ist genau das Bild
    // der Rechtecke, ohne ein einziges Zwischenpixel. Ob die Rechtecke
    // selbst stimmen, prüfen die Handmasken oben und die Tests in kw-core.
    let bars: Vec<Bar> = (0..3000)
        .map(|i| {
            let f = f64::from(i);
            let base = 100.0 + (f * 0.37).sin() * 20.0 + (f * 0.011).cos() * 30.0;
            let open = base + (f * 1.7).sin() * 3.0;
            let close = base + (f * 2.3).cos() * 3.0;
            let high = open.max(close) + (f * 0.9).sin().abs() * 4.0;
            let low = open.min(close) - (f * 1.3).cos().abs() * 4.0;
            bar(open, high, low, close)
        })
        .collect();
    let (w, h) = (301, 157);
    for (scale, spacing, first) in [
        (1.0, 0.37, 12.3),
        (1.0, 1.0, 40.0),
        (1.5, 1.6, 7.7),
        (1.5, 2.0, 3.25),
        (2.0, 3.75, 0.6),
        (2.0, 4.0, 1.1),
        (1.5, 12.0, 2.9),
        (2.0, 16.0, -3.4),
        (1.0, 24.5, 1.7),
    ] {
        let v = view(first, spacing, scale, w, h, 60.0, 140.0);
        let scene = geometry::scene(&bars, &v);
        let image = render(w, h, scale, &scene);
        let want = cpu_raster(w, h, &scene.rects);
        let bad = image.pixels.iter().zip(&want).position(|(a, b)| a != b);
        if let Some(i) = bad {
            panic!(
                "s = {spacing}, Skalierung {scale}: Pixel ({}, {}) gelesen {:?}, erwartet {:?}",
                i as u32 % w,
                i as u32 / w,
                image.pixels[i],
                want[i]
            );
        }
    }
}

#[test]
fn empty_series_shows_only_the_hint_in_the_middle() {
    let (w, h) = (400, 200);
    let v = view(0.0, 8.0, 1.0, w, h, 0.0, 1.0);
    let scene = geometry::scene(&[], &v);
    assert!(scene.rects.is_empty() && scene.hints.len() == 1);
    let image = render(w, h, 1.0, &scene);
    let bg = Palette::default().background.rgba();
    let marked: Vec<(u32, u32)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| image.at(x, y) != bg)
        .collect();
    assert!(!marked.is_empty(), "kein Text gezeichnet");
    // Der Text liegt in einem Band um die Mitte (200, 100).
    for &(x, y) in &marked {
        assert!(
            (100..300).contains(&x) && (88..112).contains(&y),
            "Pixel ({x}, {y})"
        );
    }
    let (min_x, max_x) = marked
        .iter()
        .fold((u32::MAX, 0), |(a, b), &(x, _)| (a.min(x), b.max(x)));
    let centre = f64::from(min_x + max_x) / 2.0;
    assert!((centre - 200.0).abs() <= 2.0, "Mitte {centre}");
}

/// Jeder Bytewert in jedem Kanal, einmal über den Rechteckweg und einmal über
/// die Löschfarbe: das gelesene Byte ist genau das gewünschte.
fn level(i: u32) -> Srgb8 {
    // 7 ist teilerfremd zu 256, also läuft auch Blau einmal durch alle Werte.
    Srgb8::new(i as u8, (255 - i) as u8, (i * 7 % 256) as u8)
}

#[test]
fn every_byte_survives_the_rectangle_path() {
    let g = gpu();
    let mut rects = RectRenderer::new(&g.device, TARGET_FORMAT);
    let items: Vec<ColoredRect> = (0..256)
        .map(|i| ColoredRect {
            radius: 0,
            x: i as i32,
            y: 0,
            w: 1,
            h: 1,
            color: level(i),
        })
        .collect();
    rects.prepare_colored(&g.device, &g.queue, 256, 1, &items);
    let target = Offscreen::new(&g.device, 256, 1, TARGET_FORMAT);
    let mut encoder = g
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rects.draw(&mut pass);
    }
    let image = target
        .read(&g.device, &g.queue, encoder)
        .expect("rücklesen");
    for i in 0..256 {
        assert_eq!(image.at(i, 0), level(i).rgba(), "Stufe {i}");
    }
}

#[test]
fn every_byte_survives_the_clear_path() {
    let g = gpu();
    let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
    for i in 0..256 {
        r.set_palette(Palette {
            background: level(i),
            ..Palette::default()
        });
        r.prepare(&g.device, &g.queue, 1, 1, 1.0, &Scene::default())
            .expect("vorbereiten");
        let target = Offscreen::new(&g.device, 1, 1, TARGET_FORMAT);
        let mut encoder = g
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        r.render(&mut encoder, target.view()).expect("zeichnen");
        let image = target
            .read(&g.device, &g.queue, encoder)
            .expect("rücklesen");
        assert_eq!(image.at(0, 0), level(i).rgba(), "Stufe {i}");
    }
}

/// Eine Ebene ([`Scene::layer`]) liegt ganz über der Szene, auch über ihrem
/// Text: Unter einem deckenden Menükasten bleibt kein Pixel des Textes,
/// daneben ist der Text da; der Text der Ebene liegt auf ihrem Kasten.
#[test]
fn a_layer_covers_text_below_and_shows_its_own() {
    use kw_core::{Ink, Label, Overlay, TextStyle};
    let (w, h) = (200, 60);
    let clip = PlotRect {
        x0: 0,
        y0: 0,
        width: w,
        height: h,
    };
    let label = |text: &str, left: i32| Label {
        face: Default::default(),
        text: text.into(),
        left,
        top: 20,
        style: TextStyle::Normal,
        clip,
    };
    let mut scene = Scene::default();
    // Text links (frei) und rechts (unter dem Kasten).
    scene.labels.push(label("WWWW", 4));
    scene.labels.push(label("WWWW", 120));
    let layer = scene.layer();
    layer.overlays.push(Overlay {
        radius: 0,
        x: 110,
        y: 10,
        w: 90,
        h: 40,
        ink: Ink::PanelBack,
    });
    let image = render(w, h, 1.0, &scene);
    let p = Palette::default();
    let (bg, panel) = (p.background.rgba(), p.panel_back.rgba());
    let left_text = (0..60)
        .flat_map(|x| (10..50).map(move |y| (x, y)))
        .filter(|&(x, y)| image.at(x, y) != bg)
        .count();
    assert!(left_text > 0, "freier Text fehlt");
    for x in 110..200 {
        for y in 10..50 {
            assert_eq!(image.at(x, y), panel, "Pixel ({x}, {y}) unter dem Kasten");
        }
    }

    // Text der Ebene liegt über ihrem Kasten, und im selben Bild bleibt der
    // freie Text der Grundebene genau gleich: beide Textebenen werden
    // gezeichnet, nicht nur die letzte.
    let mut with_text = scene.clone();
    with_text.layers[0].labels.push(label("MENU", 125));
    let both = render(w, h, 1.0, &with_text);
    let on_panel = (110..200)
        .flat_map(|x| (10..50).map(move |y| (x, y)))
        .filter(|&(x, y)| both.at(x, y) != panel)
        .count();
    assert!(on_panel > 0, "Text der Ebene fehlt");
    for x in 0..110 {
        for y in 0..h {
            assert_eq!(
                both.at(x, y),
                image.at(x, y),
                "Pixel ({x}, {y}) der Grundebene"
            );
        }
    }
}

#[test]
fn rounded_controls_have_smooth_corners_and_opaque_centres() {
    let palette = Palette::default();
    let mut scene = Scene::default();
    scene.overlays.push(kw_core::Overlay {
        x: 0,
        y: 0,
        w: 32,
        h: 24,
        radius: 8,
        ink: kw_core::Ink::Accent,
    });
    let image = render(32, 24, 1.0, &scene);
    assert_eq!(image.at(0, 0), palette.background.rgba());
    assert_eq!(image.at(16, 0), palette.accent.rgba());
    assert_eq!(image.at(16, 12), palette.accent.rgba());
    assert!((0..8).any(|x| {
        let c = image.at(x, 0);
        c != palette.accent.rgba() && c != palette.background.rgba() && c[3] == 255
    }));
}
