//! Die Breitentabelle des Kerns ([`kw_core::ui_text_width`]) gegen den
//! echten Satz in Inter.

use glyphon::{Attrs, Buffer, Family, Metrics, Shaping, Weight};
use kw_core::{Face, ui_text_width};

#[test]
fn the_width_table_matches_the_font() {
    let mut fonts = kw_render::text::font_system();
    // Größen und Stärken wie in `text.rs`.
    for (face, size, weight) in [
        (Face::Title, 15.0, Weight::BOLD),
        (Face::Body, 13.0, Weight::MEDIUM),
        (Face::Button, 13.0, Weight::SEMIBOLD),
        (Face::Caption, 11.5, Weight::SEMIBOLD),
        (Face::Tool, 10.5, Weight::MEDIUM),
    ] {
        for text in [
            "Horizontale Linie bei 112'16.5",
            "Hoch und Tief von Vortag und Nacht",
            "Vor- und Nachbörse",
            "Zeichnungen ausblenden",
            "Kein IB-Echtzeitkurs für Alarm",
            "Ziel 506.25 – Ausbruch über Widerstand",
            "Alt+A",
            "Befehl/Strg+L",
            "SPY",
            "~29,184.75",
            "GRÖSSE ÄÖÜ äöüß … · % & /",
            "0123456789",
        ] {
            let mut buffer = Buffer::new(&mut fonts, Metrics::new(size, 16.0));
            buffer.set_size(None, None);
            let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts, false);
            let real = buffer
                .layout_runs()
                .map(|run| f64::from(run.line_w))
                .fold(0.0, f64::max);
            for scale in [1.0, 1.5, 2.0] {
                let table = ui_text_width(text, face, scale) as f64;
                let (low, high) = (real * scale * 0.985 - 1.0, real * scale * 1.06 + 1.5);
                assert!(
                    (low..=high).contains(&table),
                    "{text} in {face:?} bei {scale}: {table}, gesetzt {}",
                    real * scale
                );
            }
        }
    }
}
