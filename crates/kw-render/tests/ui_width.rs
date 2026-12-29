//! `kw_core::chart::ui_width` rechnet Breiten von Inter ohne Schriftsystem.
//! Hier gegen die mitgelieferte Schrift geprüft.

use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
use kw_core::chart::ui_width;
use kw_core::geometry::Face;

fn shaped(fonts: &mut FontSystem, text: &str, size: f32, weight: Weight) -> f64 {
    let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.2));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fonts, false);
    let width = buffer.layout_runs().fold(0.0, |w: f32, r| w.max(r.line_w));
    f64::from(width)
}

#[test]
fn the_width_table_matches_the_bundled_font() {
    let mut fonts = kw_render::text::font_system();
    // Größen und Gewichte wie in `text.rs`.
    let faces = [
        (Face::Title, 15.0, Weight::BOLD),
        (Face::Body, 13.0, Weight::MEDIUM),
        (Face::Caption, 11.5, Weight::SEMIBOLD),
    ];
    let texts = [
        "SPY",
        "ESZ6 fortl.",
        "(AAPL+MSFT)/2",
        "Vor- und Nachbörse",
        "Volumenprofil 24",
        "TWS getrennt, neuer Versuch in 15 s",
        "Kurse verzögert",
        "Lädt …",
        "Vortag Hoch/Schluss",
        "Δ -0.23",
        "1.3σ",
        "GuV +412",
        "Verfall 18.12.",
    ];
    for (face, size, weight) in faces {
        for text in texts {
            for scale in [1.0, 2.0] {
                let real = shaped(&mut fonts, text, size * scale as f32, weight);
                let rechnung = ui_width(text, face, scale);
                assert!(
                    rechnung >= real - 0.5 * scale && rechnung <= real * 1.04 + 1.0,
                    "{face:?} {text}: {rechnung} statt {real}"
                );
            }
        }
    }
}
