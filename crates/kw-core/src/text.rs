//! Textmaße für Achsen und Fadenkreuz (Plan S4).
//!
//! Die mitgelieferte Schrift hat gleich breite Zeichen; ein Text ist also
//! so breit wie seine Zeichenzahl mal die Vorschubbreite. Beide Maße misst
//! `kw-render` an der Schrift selbst und prüft dort, dass jedes Zeichen,
//! das Achsen und Fadenkreuz schreiben können, genau diese Breite hat. Der
//! Kern rechnet nur mit den Zahlen und bleibt ohne Schriftsystem testbar.

/// Maße in logischen Pixeln.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextMetrics {
    /// Vorschub je Zeichen.
    pub advance: f64,
    /// Zeilenhöhe.
    pub line_height: f64,
}

impl TextMetrics {
    /// Breite eines Texts in physischen Pixeln (gebrochen).
    pub fn width(&self, text: &str, scale: f64) -> f64 {
        text.chars().count() as f64 * self.advance * scale
    }

    /// Breite eines Texts in ganzen physischen Pixeln, aufgerundet.
    pub fn box_width(&self, text: &str, scale: f64) -> u32 {
        to_px(self.width(text, scale))
    }

    /// Höhe einer Zeile in ganzen physischen Pixeln, aufgerundet, mindestens 1.
    pub fn box_height(&self, scale: f64) -> u32 {
        to_px(self.line_height * scale).max(1)
    }
}

/// Aufgerundet auf ganze Pixel, nicht endliche oder negative Werte ergeben 0,
/// zu große `u32::MAX`.
fn to_px(v: f64) -> u32 {
    let v = v.ceil();
    if v.is_finite() && v > 0.0 {
        v.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_characters() {
        let m = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        assert_eq!(m.width("10:00", 1.0), 39.0);
        // Umlaut und Gedankenstrich zählen je ein Zeichen.
        assert_eq!(m.width("Mär", 2.0), 3.0 * 7.8 * 2.0);
        assert_eq!(m.width("–", 1.0), 7.8);
        assert_eq!(m.box_width("10:00", 1.5), 59); // 58,5 aufgerundet
        assert_eq!(m.box_height(1.5), 24);
        assert_eq!(m.box_height(0.0), 1);
    }
}
