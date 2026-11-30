//! Bilder ohne Fenster zum Ansehen (nur Test, von Hand gestartet):
//! `cargo test -p kerzen-watch -- --ignored snapshot` zeichnet jede Datei
//! unter `fixtures/real/` offscreen wie im Fenster, mit und ohne
//! Fadenkreuz, und legt PPM-Bilder unter `captures/s4/` ab. Beide Ordner
//! sind lokal und ignoriert; es öffnet sich kein Fenster. Größen: Mac,
//! Windows und die Mindestgröße bei 1,5 („schmal“, ganz herausgezoomt, das
//! Fadenkreuz zeigt einen Zeitraum).

use std::io::Write;
use std::path::Path;

use kw_core::{Input, Navigator, chart_scene};
use kw_render::{Headless, Offscreen, Palette, Renderer, TARGET_FORMAT};

use crate::chart::{Axes, Chart};

fn write_ppm(path: &Path, image: &kw_render::Image) {
    let mut out = Vec::with_capacity(image.pixels.len() * 3 + 32);
    write!(out, "P6\n{} {}\n255\n", image.width, image.height).unwrap();
    for p in &image.pixels {
        out.extend_from_slice(&p[..3]);
    }
    std::fs::write(path, out).unwrap();
}

#[test]
#[ignore = "von Hand: legt Bilder unter captures/s4/ ab"]
fn snapshot() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("captures/s4");
    std::fs::create_dir_all(&out).unwrap();
    let g = Headless::new().expect("Grafikadapter");
    let mut files: Vec<_> = std::fs::read_dir(root.join("fixtures/real"))
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default();
    files.sort();
    for path in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
    {
        let chart = Chart::load(path).unwrap();
        let axes = Axes::new(&chart, kw_render::metrics());
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let (min_w, min_h) = axes.min_window;
        let narrow = ((min_w * 1.5).ceil() as u32, (min_h * 1.5).ceil() as u32);
        for (w, h, scale, tag) in [
            (2400u32, 1400u32, 2.0f64, "mac"),
            (1800, 1050, 1.5, "win"),
            (narrow.0, narrow.1, 1.5, "schmal"),
        ] {
            let layout = axes.layout(w, h, scale);
            let mut nav = Navigator::new(chart.min_tick);
            nav.layout(&chart.bars, layout.plot, scale);
            if tag == "schmal" {
                for _ in 0..8 {
                    nav.input(&chart.bars, Input::Pinch(-1.0));
                }
            }
            let view = nav.layout(&chart.bars, layout.plot, scale);
            let cursor = (
                f64::from(layout.plot.width) * 0.6,
                f64::from(layout.plot.height) * 0.4,
            );
            for (name, cur) in [("leer", None), ("kreuz", Some(cursor))] {
                let scene = chart_scene(&chart.bars, &view, &layout, axes.decor(), cur);
                let mut r = Renderer::new(&g.device, &g.queue, TARGET_FORMAT, Palette::default());
                r.prepare(&g.device, &g.queue, w, h, scale, &scene).unwrap();
                let target = Offscreen::new(&g.device, w, h, TARGET_FORMAT);
                let mut encoder = g
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                r.render(&mut encoder, target.view()).unwrap();
                let image = target.read(&g.device, &g.queue, encoder).unwrap();
                write_ppm(&out.join(format!("{stem}-{tag}-{name}.ppm")), &image);
            }
        }
    }
}
