//! Breite kurzer Texte in der Bedienschrift. Der Kern formt keinen Text;
//! für rechtsbündige Überschriften und gekürzte Namen genügen die an der
//! mitgelieferten Inter gemessenen Vorschübe. `kw-render/tests/ui_width.rs`
//! vergleicht sie mit der geformten Zeile.
use crate::Face;

/// Vorschübe von Inter in Tausendsteln der Schriftgröße, Zeichen 32 bis 126.
#[rustfmt::skip]
const MEDIUM: [u16; 95] = [
    267, 304, 494, 639, 646, 993, 653, 313, 369, 369, 521, 667, 303, 462, 303, 370,
    646, 415, 616, 627, 656, 603, 630, 571, 629, 630, 303, 315, 667, 667, 667, 527,
    982, 709, 657, 733, 722, 603, 589, 748, 745, 272, 575, 688, 565, 913, 756, 767,
    642, 769, 648, 646, 653, 740, 709, 1003, 701, 696, 641, 369, 370, 369, 477, 463,
    337, 568, 618, 577, 618, 587, 379, 620, 602, 252, 252, 559, 252, 888, 602, 604,
    618, 618, 387, 539, 340, 602, 575, 829, 557, 575, 559, 440, 346, 440, 667,
];
#[rustfmt::skip]
const BOLD: [u16; 95] = [
    237, 338, 552, 649, 655, 1016, 672, 339, 377, 377, 559, 679, 334, 468, 334, 388,
    674, 431, 630, 646, 676, 622, 649, 582, 651, 649, 334, 343, 679, 679, 679, 560,
    1016, 747, 662, 740, 722, 607, 587, 750, 747, 281, 584, 719, 565, 932, 762, 771,
    648, 777, 657, 655, 667, 732, 747, 1038, 738, 731, 664, 377, 388, 377, 487, 476,
    365, 581, 630, 588, 630, 596, 398, 632, 623, 271, 271, 580, 271, 913, 623, 613,
    630, 630, 407, 560, 366, 623, 600, 850, 580, 602, 573, 469, 372, 469, 679,
];

/// Vorschub eines Zeichens als Anteil der Schriftgröße. Unbekannte Zeichen
/// zählen breit, damit ein Text eher zu früh gekürzt als abgeschnitten wird.
fn advance(c: char, bold: bool) -> f64 {
    let base = match c {
        'Ä' => 'A',
        'Ö' => 'O',
        'Ü' => 'U',
        'ä' => 'a',
        'ö' => 'o',
        'ü' => 'u',
        'ß' => '8',
        '·' => '.',
        '−' | '×' | '±' => '+',
        '–' => '-',
        c => c,
    };
    let table = if bold { &BOLD } else { &MEDIUM };
    let known = (base as usize)
        .checked_sub(32)
        .and_then(|i| table.get(i))
        .copied();
    f64::from(known.unwrap_or(match c {
        '…' => 1002,
        'Δ' => 743,
        'σ' => 658,
        '»' => 660,
        '↑' | '↓' => 880,
        _ => 1046,
    })) / 1000.0
}

/// Breite von `text` in logischen Pixeln; Gewichte wie in `kw-render`
/// (`text.rs`). [`Face::Mono`] misst [`crate::TextMetrics`].
pub fn ui_width(text: &str, face: Face) -> f64 {
    let sum = |bold| text.chars().map(|c| advance(c, bold)).sum::<f64>();
    let em = match face {
        Face::Title => sum(true),
        // Halbfett liegt zwischen den beiden Tabellen.
        Face::Caption | Face::Button => (sum(true) + sum(false)) / 2.0,
        Face::Body | Face::Tool | Face::Mono => sum(false),
    };
    em * font_size(face)
}

/// Schriftgröße in logischen Pixeln wie in `kw-render` (`text.rs`).
pub(crate) fn font_size(face: Face) -> f64 {
    match face {
        Face::Title => 15.0,
        Face::Mono | Face::Body | Face::Button => 13.0,
        Face::Caption => 11.5,
        Face::Tool => 10.5,
    }
}

/// Kürzt `text` mit `…` auf `room` logische Pixel.
pub fn ui_fitted(text: &str, face: Face, room: f64) -> String {
    crate::sidebar::shortened(text, room, |t| ui_width(t, face))
}

/// [`ui_width`] in physischen Pixeln, aufgerundet.
pub fn ui_width_px(text: &str, face: Face, scale: f64) -> i64 {
    (ui_width(text, face) * scale).ceil() as i64
}
