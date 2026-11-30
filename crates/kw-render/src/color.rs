//! Farben. Gespeichert wird sRGB mit 8 Bit je Kanal, wie es im Bild ankommen
//! soll. Das Ziel hat ein `*Srgb`-Format; der Shader schreibt deshalb lineare
//! Werte, und die Hardware kodiert beim Speichern zurück nach sRGB
//! (`wgpu-30.0.2/src/lib.rs:161-166`). Die Umrechnung nach linear rechnet die
//! CPU in `f64`, damit der Rückweg genau das Ausgangsbyte trifft.

use kw_core::Direction;

/// Farbe in sRGB, 8 Bit je Kanal, deckend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Srgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Srgb8 {
    pub const fn new(r: u8, g: u8, b: u8) -> Srgb8 {
        Srgb8 { r, g, b }
    }

    /// Lineare Werte für Shader und Löschfarbe, Alpha 1.
    pub fn linear(self) -> [f64; 4] {
        [
            srgb_to_linear(self.r),
            srgb_to_linear(self.g),
            srgb_to_linear(self.b),
            1.0,
        ]
    }

    pub fn rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, 255]
    }
}

/// sRGB-EOTF nach IEC 61966-2-1.
pub fn srgb_to_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Farben des Charts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Srgb8,
    pub up: Srgb8,
    pub down: Srgb8,
    pub flat: Srgb8,
    pub text: Srgb8,
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            background: Srgb8::new(0x13, 0x17, 0x22),
            up: Srgb8::new(0x26, 0xa6, 0x9a),
            down: Srgb8::new(0xef, 0x53, 0x50),
            flat: Srgb8::new(0xb2, 0xb5, 0xbe),
            text: Srgb8::new(0x9a, 0x9e, 0xa8),
        }
    }
}

impl Palette {
    /// Farbe für steigende, fallende und gleiche Kerzen.
    pub fn of(&self, direction: Direction) -> Srgb8 {
        match direction {
            Direction::Up => self.up,
            Direction::Down => self.down,
            Direction::Flat => self.flat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eotf_end_points_and_knee() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert_eq!(srgb_to_linear(255), 1.0);
        // 10/255 = 0,0392 liegt unter dem Knick 0,04045: linear 0,0392/12,92
        assert!((srgb_to_linear(10) - 10.0 / 255.0 / 12.92).abs() < 1e-15);
        // 128/255 → ((0,50196 + 0,055)/1,055)^2,4 = 0,21586
        assert!((srgb_to_linear(128) - 0.215_861).abs() < 1e-6);
    }

    #[test]
    fn directions_have_distinct_colours() {
        let p = Palette::default();
        let all = [p.background, p.up, p.down, p.flat];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(p.of(Direction::Up), p.up);
        assert_eq!(p.of(Direction::Down), p.down);
        assert_eq!(p.of(Direction::Flat), p.flat);
    }
}
