//! Die Vorschübe in `kw_core::ui::ui_width` gehören zur mitgelieferten
//! Schrift. Größen und Gewichte wie in `kw_render::text`.
use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
use kw_core::{Face, ui::ui_width};

fn shaped(fs: &mut FontSystem, text: &str, size: f32, weight: Weight) -> f64 {
    let mut b = Buffer::new(fs, Metrics::new(size, 16.0));
    b.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    b.set_text(text, &attrs, Shaping::Advanced, None);
    b.shape_until_scroll(fs, false);
    f64::from(b.layout_runs().fold(0f32, |w, run| w.max(run.line_w)))
}

#[test]
fn the_estimated_width_follows_the_shipped_font() {
    let mut fs = kw_render::text::font_system();
    for (face, size, weight) in [
        (Face::Title, 15.0, Weight::BOLD),
        (Face::Body, 13.0, Weight::MEDIUM),
        (Face::Button, 13.0, Weight::SEMIBOLD),
        (Face::Caption, 11.5, Weight::SEMIBOLD),
        (Face::Tool, 10.5, Weight::MEDIUM),
    ] {
        for text in [
            "Watchlist",
            "+ Aufnehmen",
            "Zurücksetzen",
            "52W-Hoch",
            "GOOGL",
            "BRK.B@NYSE",
            "(AAPL+MSFT)/2",
            "steigt über",
            "Größe wählen …",
            "Horizontale Linie bei 112'16.5",
            "Hoch und Tief von Vortag und Nacht",
            "Kein IB-Echtzeitkurs für Alarm",
            "Ziel 506.25 – Ausbruch über Widerstand",
            "Befehl/Strg+L",
            "GRÖSSE ÄÖÜ äöüß … · % & /",
            "↑ ↓ wählen, Enter öffnet",
            "0123456789",
            "ESZ6 fortl.",
            "TWS getrennt, neuer Versuch in 15 s",
            "Vortag Hoch/Schluss",
            "Δ -0.23",
            "1.3σ",
            "Verfall 18.12.",
        ] {
            let (estimate, real) = (ui_width(text, face), shaped(&mut fs, text, size, weight));
            // Höchstens einen halben Pixel zu schmal, sonst liefe ein Text
            // in seinen Nachbarn; etwas zu breit schadet nicht.
            assert!(estimate >= real - 0.5, "{text} {face:?}: {estimate} {real}");
            assert!(
                estimate <= real * 1.05 + 1.0,
                "{text} {face:?}: {estimate} {real}"
            );
        }
    }
}
