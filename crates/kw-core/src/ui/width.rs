//! Breite kurzer Texte in der Bedienschrift. Der Kern formt keinen Text;
//! für rechtsbündige Überschriften und gekürzte Namen genügen die an der
//! mitgelieferten Inter gemessenen Vorschübe. `kw-render/tests/ui_width.rs`
//! vergleicht sie mit der geformten Zeile.
use crate::Face;

/// Vorschub der Zeichen `' '..='~'` in Tausendstel der Schriftgröße
/// (Inter, halbfett).
#[rustfmt::skip]
const ADVANCE: [u16; 95] = [
    252, 321, 523, 644, 650, 1004, 663, 326, 373, 373, 540, 673, 319, 465, 319, 379,
    660, 423, 623, 636, 666, 612, 640, 595, 640, 640, 319, 329, 673, 673, 673, 543,
    999, 741, 659, 737, 722, 605, 588, 749, 746, 277, 580, 703, 565, 922, 759, 769,
    645, 773, 652, 650, 660, 736, 741, 1041, 720, 713, 652, 373, 379, 373, 481, 469,
    351, 574, 624, 583, 624, 591, 350, 625, 612, 262, 262, 569, 262, 900, 612, 609,
    624, 624, 406, 549, 347, 612, 587, 839, 569, 588, 566, 455, 359, 455, 673,
];

fn advance(c: char) -> u16 {
    if let Some(&w) = u32::from(c)
        .checked_sub(32)
        .and_then(|i| ADVANCE.get(i as usize))
    {
        return w;
    }
    match c {
        'ä' => 574,
        'ö' => 609,
        'ü' => 612,
        'Ä' => 741,
        'Ö' => 769,
        'Ü' => 736,
        'ß' => 644,
        '·' => 319,
        '–' => 500,
        '…' => 956,
        '×' | '−' => 673,
        '↑' | '↓' => 880,
        // Unbekanntes eher zu breit als zu schmal.
        _ => 1048,
    }
}

/// Breite von `text` in logischen Pixeln; Größen wie in `kw-render`.
/// [`Face::Mono`] misst [`crate::TextMetrics`].
pub fn ui_width(text: &str, face: Face) -> f64 {
    let size = match face {
        // Der Titel ist fett und läuft etwas breiter.
        Face::Title => 15.0 * 1.02,
        Face::Caption => 11.5,
        Face::Tool => 10.5,
        Face::Body | Face::Button | Face::Mono => 13.0,
    };
    let sum: u32 = text.chars().map(|c| u32::from(advance(c))).sum();
    f64::from(sum) * size / 1000.0
}

/// Kürzt `text` mit `…` auf `room` logische Pixel.
pub fn ui_fitted(text: &str, face: Face, room: f64) -> String {
    crate::sidebar::shortened(text, room, |t| ui_width(t, face))
}

/// [`ui_width`] in physischen Pixeln, aufgerundet.
pub fn ui_width_px(text: &str, face: Face, scale: f64) -> i64 {
    (ui_width(text, face) * scale).ceil() as i64
}
