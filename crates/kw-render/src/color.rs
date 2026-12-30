//! Farben. Gespeichert wird sRGB mit 8 Bit je Kanal, wie es im Bild ankommen
//! soll. Das Ziel hat ein `*Srgb`-Format; der Shader schreibt deshalb lineare
//! Werte, und die Hardware kodiert beim Speichern zurück nach sRGB
//! (`wgpu-30.0.2/src/lib.rs:161-166`). Die Umrechnung nach linear rechnet die
//! CPU in `f64`, damit der Rückweg genau das Ausgangsbyte trifft.

use kw_core::{Direction, DrawingColor, Ink, LineKind, TextStyle, Theme};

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
    /// Betonte Beschriftung und Text des Fadenkreuzes.
    pub text_strong: Srgb8,
    /// Trennlinien der Achsen.
    pub axis: Srgb8,
    /// Linien des Fadenkreuzes.
    pub crosshair: Srgb8,
    /// Hintergrund der Kästen des Fadenkreuzes.
    pub label_back: Srgb8,
    /// Dezenter Hintergrund der impliziten Wochenendkerzen (Hyperliquid).
    pub weekend_back: Srgb8,
    /// Dezenter Hintergrund der Vor- und Nachbörse (ETH) bei Aktien.
    pub extended_back: Srgb8,
    /// Dezente Gitterlinien an den Achsenteilungen.
    pub grid: Srgb8,
    /// Ruhiger Chrom-Hintergrund für Kopfleiste, Werkzeugleiste und Watchlist.
    pub panel_back: Srgb8,
    /// Dezente Hervorhebung beim Überfahren von Schaltflächen und Zeilen.
    pub hover_back: Srgb8,
    /// Hintergrund gewählter Schaltflächen, aktiver Reiter und Eingabefelder.
    pub active_cell: Srgb8,
    /// Grund schwebender Menüs, Dialoge und Hinweise ([`Ink::PopupBack`]).
    pub popup_back: Srgb8,
    /// Feine Kante um Menüs, Dialoge und Eingabefelder ([`Ink::Edge`]).
    pub edge: Srgb8,
    /// Akzentfarbe: Fokus, eingeschaltete Schalter und die eine
    /// Hauptaktion eines Dialogs. Auswahl zeigt [`Palette::active_cell`].
    pub accent: Srgb8,
    /// Zurückgenommener Text: Hinweise, Tastenkürzel, Gesperrtes.
    pub text_faint: Srgb8,
    /// Hinterlegte Kursänderung ([`Ink::Change`]), steigend und fallend.
    pub change_up: Srgb8,
    pub change_down: Srgb8,
    /// Preislinien: verkaufte Puts, verkaufte Calls, gekaufte Optionen,
    /// Einstand, eigene Linien.
    pub short_put: Srgb8,
    pub short_call: Srgb8,
    pub long_option: Srgb8,
    pub entry: Srgb8,
    pub manual: Srgb8,
    pub key_level: Srgb8,
    pub alert: Srgb8,
    /// Erwartete Bewegung bis zum Verfall und Verfallsmarke: ruhiges
    /// Violett, im schwarzen Thema etwas heller.
    pub expected_move: Srgb8,
    /// Indikatoren in der Reihenfolge ihrer Auswahl ([`Ink::Study`]).
    pub study: [Srgb8; kw_core::studies::STUDY_COLORS as usize],
    /// Linie und Fläche der Schlusskurse ([`Ink::SeriesLine`]): ruhiges Blau.
    pub series_line: Srgb8,
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            background: Srgb8::new(0x0e, 0x10, 0x14),
            up: Srgb8::new(0x33, 0xd3, 0xaa),
            down: Srgb8::new(0xff, 0x68, 0x7f),
            flat: Srgb8::new(0xb4, 0xbf, 0xd2),
            text: Srgb8::new(0xa3, 0xa9, 0xb4),
            text_strong: Srgb8::new(0xf1, 0xf3, 0xf6),
            text_faint: Srgb8::new(0x72, 0x79, 0x85),
            axis: Srgb8::new(0x26, 0x2a, 0x31),
            crosshair: Srgb8::new(0x84, 0x8b, 0x97),
            label_back: Srgb8::new(0x30, 0x35, 0x3e),
            weekend_back: Srgb8::new(0x13, 0x1a, 0x25),
            extended_back: Srgb8::new(0x12, 0x16, 0x1e),
            grid: Srgb8::new(0x1a, 0x1d, 0x23),
            panel_back: Srgb8::new(0x13, 0x16, 0x1b),
            popup_back: Srgb8::new(0x17, 0x1a, 0x20),
            edge: Srgb8::new(0x35, 0x3b, 0x45),
            hover_back: Srgb8::new(0x20, 0x24, 0x2b),
            active_cell: Srgb8::new(0x2b, 0x30, 0x39),
            accent: Srgb8::new(0x8b, 0xb1, 0xff),
            change_up: Srgb8::new(0x12, 0x2e, 0x29),
            change_down: Srgb8::new(0x38, 0x1e, 0x26),
            short_put: Srgb8::new(0xff, 0xb7, 0x4d),
            short_call: Srgb8::new(0xb3, 0x9d, 0xdb),
            long_option: Srgb8::new(0x81, 0xd4, 0xfa),
            entry: Srgb8::new(0xe0, 0xe0, 0xe0),
            manual: Srgb8::new(0x5c, 0x8d, 0xff),
            key_level: Srgb8::new(0x7e, 0x9b, 0xb8),
            alert: Srgb8::new(0xff, 0xd5, 0x4f),
            expected_move: Srgb8::new(0x8e, 0x7c, 0xc3),
            study: [
                Srgb8::new(0xff, 0x98, 0x00),
                Srgb8::new(0x29, 0x96, 0xf3),
                Srgb8::new(0xe0, 0x40, 0xfb),
                Srgb8::new(0x00, 0xbc, 0xd4),
                Srgb8::new(0xff, 0xeb, 0x3b),
                Srgb8::new(0x8b, 0xc3, 0x4a),
                Srgb8::new(0xf0, 0x62, 0x92),
                Srgb8::new(0xbd, 0xbd, 0xbd),
            ],
            series_line: Srgb8::new(0x5b, 0x9b, 0xd5),
        }
    }
}

impl Palette {
    /// Farben zu einer Einstellung ([`Theme`]).
    pub fn of_theme(theme: Theme) -> Palette {
        match theme {
            Theme::Standard => Palette::default(),
            Theme::Black => Palette::black(),
        }
    }

    /// Echtes Schwarz für OLED-Bildschirme: Chart, Leisten, Menüs und
    /// Dialoge liegen alle auf `#000000`; Bereiche trennt nur eine feine
    /// Kante. Grautöne ohne Farbstich bleiben Auswahl, Hover und Kästen
    /// vorbehalten. Kerzen und Linien sind wie im Standard, nur die
    /// erwartete Bewegung ist etwas heller, damit das ruhige Violett auf
    /// Schwarz nicht versinkt.
    pub fn black() -> Palette {
        const BLACK: Srgb8 = Srgb8::new(0x00, 0x00, 0x00);
        Palette {
            background: BLACK,
            panel_back: BLACK,
            popup_back: BLACK,
            text: Srgb8::new(0x9a, 0xa0, 0xa9),
            text_strong: Srgb8::new(0xf5, 0xf6, 0xf8),
            text_faint: Srgb8::new(0x6b, 0x70, 0x79),
            axis: Srgb8::new(0x1f, 0x21, 0x26),
            edge: Srgb8::new(0x34, 0x37, 0x3d),
            crosshair: Srgb8::new(0x7f, 0x85, 0x8f),
            label_back: Srgb8::new(0x26, 0x29, 0x2e),
            weekend_back: Srgb8::new(0x0a, 0x0e, 0x15),
            extended_back: Srgb8::new(0x08, 0x0a, 0x0e),
            grid: Srgb8::new(0x12, 0x13, 0x16),
            hover_back: Srgb8::new(0x16, 0x18, 0x1b),
            active_cell: Srgb8::new(0x24, 0x27, 0x2c),
            change_up: Srgb8::new(0x08, 0x24, 0x1d),
            change_down: Srgb8::new(0x2e, 0x13, 0x19),
            expected_move: Srgb8::new(0xa3, 0x93, 0xd6),
            ..Palette::default()
        }
    }

    /// Farbe für steigende, fallende und gleiche Kerzen.
    pub fn of(&self, direction: Direction) -> Srgb8 {
        match direction {
            Direction::Up => self.up,
            Direction::Down => self.down,
            Direction::Flat => self.flat,
        }
    }

    /// Farbe eines Zusatzrechtecks.
    pub fn ink(&self, ink: Ink) -> Srgb8 {
        match ink {
            Ink::Axis => self.axis,
            Ink::Crosshair => self.crosshair,
            Ink::LabelBack => self.label_back,
            Ink::WeekendBack => self.weekend_back,
            Ink::ExtendedBack => self.extended_back,
            Ink::Grid => self.grid,
            Ink::LastPrice(direction) => self.of(direction),
            Ink::PanelBack => self.panel_back,
            Ink::PopupBack => self.popup_back,
            Ink::Edge => self.edge,
            Ink::Icon => self.text,
            Ink::Change(Direction::Up) => self.change_up,
            Ink::Change(Direction::Down) => self.change_down,
            Ink::Change(Direction::Flat) => self.hover_back,
            Ink::HoverBack => self.hover_back,
            Ink::ActiveCell => self.active_cell,
            Ink::Accent => self.accent,
            Ink::Background => self.background,
            Ink::Drawing(color) => self.drawing(color),
            Ink::Line(kind) => self.line(kind),
            Ink::Study(n) => self.study_color(n),
            Ink::Volume(direction) => self.of(direction),
            Ink::SeriesLine => self.series_line,
        }
    }

    /// Farbe des Indikators Nummer `n` (von vorn nach der letzten Farbe).
    pub fn study_color(&self, n: u8) -> Srgb8 {
        self.study[usize::from(n) % self.study.len()]
    }

    /// Farbe einer Zeichnung.
    pub fn drawing(&self, color: DrawingColor) -> Srgb8 {
        match color {
            DrawingColor::Blue => self.manual,
            DrawingColor::Amber => self.short_put,
            DrawingColor::Teal => self.up,
            DrawingColor::Red => self.down,
            DrawingColor::Violet => self.short_call,
            DrawingColor::Gray => self.text_strong,
        }
    }

    /// Farbe einer Preislinie.
    pub fn line(&self, kind: LineKind) -> Srgb8 {
        match kind {
            LineKind::ShortPut => self.short_put,
            LineKind::ShortCall => self.short_call,
            LineKind::LongOption => self.long_option,
            LineKind::Entry => self.entry,
            LineKind::Manual => self.manual,
            LineKind::KeyLevel => self.key_level,
            LineKind::Alert => self.alert,
            LineKind::ExpectedMove => self.expected_move,
        }
    }

    /// Farbe einer Textzeile.
    pub fn text_of(&self, style: TextStyle) -> Srgb8 {
        match style {
            TextStyle::Normal => self.text,
            TextStyle::Faint => self.text_faint,
            TextStyle::Strong | TextStyle::Crosshair => self.text_strong,
            TextStyle::Up => self.up,
            TextStyle::Down => self.down,
            TextStyle::Line(kind) => self.line(kind),
            TextStyle::OnLine => self.background,
            TextStyle::Drawing(color) => self.drawing(color),
            TextStyle::Accent => self.accent,
            TextStyle::Study(n) => self.study_color(n),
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
    fn text_is_readable_on_every_ground() {
        // Kontrast nach WCAG 2: Text 4,5:1, zurückgenommener Text 3:1.
        let luminance = |c: Srgb8| {
            let [r, g, b, _] = c.linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let contrast = |a: Srgb8, b: Srgb8| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for theme in Theme::ALL {
            let p = Palette::of_theme(theme);
            for ground in [
                p.background,
                p.panel_back,
                p.popup_back,
                p.hover_back,
                p.active_cell,
            ] {
                for text in [p.text, p.text_strong, p.up, p.down, p.accent] {
                    assert!(contrast(text, ground) >= 4.5, "{theme:?} {text:?}");
                }
            }
            for ground in [p.background, p.panel_back, p.popup_back, p.hover_back] {
                assert!(contrast(p.text_faint, ground) >= 3.0, "{theme:?}");
            }
        }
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

    #[test]
    fn black_is_black_and_only_the_ground_changes() {
        let p = Palette::of_theme(Theme::Black);
        assert_eq!(p.background.rgba(), [0, 0, 0, 255]);
        assert_eq!(p.background.linear(), [0.0, 0.0, 0.0, 1.0]);
        let s = Palette::of_theme(Theme::Standard);
        assert_eq!(s, Palette::default());
        assert_eq!((p.up, p.down, p.accent), (s.up, s.down, s.accent));
        assert_ne!(p.label_back, p.axis);
        // Auch Leisten, Menüs und Dialoge sind echtes Schwarz.
        for ink in [Ink::Background, Ink::PanelBack, Ink::PopupBack] {
            assert_eq!(p.ink(ink).rgba(), [0, 0, 0, 255], "{ink:?}");
        }
        // Die verbleibenden Grautöne haben keinen sichtbaren Farbstich.
        for ink in [Ink::Axis, Ink::Edge, Ink::HoverBack, Ink::ActiveCell] {
            let c = p.ink(ink);
            let spread = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
            assert!(spread <= 10, "{ink:?}");
        }
    }

    #[test]
    fn the_expected_move_is_a_calm_violet_lighter_on_black() {
        let s = Palette::of_theme(Theme::Standard);
        let b = Palette::of_theme(Theme::Black);
        let line = Ink::Line(LineKind::ExpectedMove);
        assert_eq!(s.ink(line), Srgb8::new(0x8e, 0x7c, 0xc3));
        assert_eq!(b.ink(line), Srgb8::new(0xa3, 0x93, 0xd6));
        assert_eq!(
            s.text_of(TextStyle::Line(LineKind::ExpectedMove)),
            s.expected_move
        );
        // Heller auf Schwarz: jeder Kanal größer.
        let (a, c) = (s.expected_move, b.expected_move);
        assert!(c.r > a.r && c.g > a.g && c.b > a.b);
        // Violett: Blau vor Rot vor Grün; anders als der verkaufte Call.
        for p in [s, b] {
            let v = p.expected_move;
            assert!(v.b > v.r && v.r > v.g);
            assert_ne!(v, p.short_call);
        }
    }

    #[test]
    fn decorations_never_share_a_colour_with_candles() {
        // Beweis 6 zählt die Farben der Fläche; Achsen und Fadenkreuz
        // müssen davon unterscheidbar bleiben; in beiden Farben.
        for p in Theme::ALL.map(Palette::of_theme) {
            decorations_differ(p);
        }
    }

    fn decorations_differ(p: Palette) {
        let candles = [p.background, p.up, p.down, p.flat];
        for ink in [
            Ink::Axis,
            Ink::Crosshair,
            Ink::LabelBack,
            Ink::WeekendBack,
            Ink::ExtendedBack,
            Ink::Grid,
        ] {
            assert!(!candles.contains(&p.ink(ink)), "{ink:?}");
        }
        // Preislinien: unterscheidbar von Kerzen, Achsen und voneinander.
        let mut seen = vec![
            p.background,
            p.up,
            p.down,
            p.flat,
            p.axis,
            p.crosshair,
            p.label_back,
            p.weekend_back,
            p.extended_back,
            p.grid,
        ];
        for kind in LineKind::ALL {
            let c = p.ink(Ink::Line(kind));
            assert!(!seen.contains(&c), "{kind:?}");
            assert_eq!(p.text_of(TextStyle::Line(kind)), c);
            seen.push(c);
        }
        for style in [TextStyle::Normal, TextStyle::Strong, TextStyle::Crosshair] {
            assert!(!candles.contains(&p.text_of(style)), "{style:?}");
        }
        // Hover, Auswahl, Kante und Akzent heben sich von jedem Grund und
        // voneinander ab. Im Schwarz sind Chart und Leisten derselbe Grund.
        assert!(!candles[1..].contains(&p.panel_back));
        let chrome = [p.panel_back, p.hover_back, p.active_cell, p.edge, p.accent];
        assert!(!chrome[1..].contains(&p.background));
        assert!(!chrome[1..].contains(&p.popup_back));
        for (i, a) in chrome.iter().enumerate() {
            for b in &chrome[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // Die Schlusskurslinie hebt sich von Kerzen, Achsen, Fadenkreuz,
        // Akzent und eigenen Linien ab.
        for other in [
            p.background,
            p.up,
            p.down,
            p.flat,
            p.axis,
            p.crosshair,
            p.grid,
            p.accent,
            p.manual,
        ] {
            assert_ne!(p.ink(Ink::SeriesLine), other);
        }
        // Jede Zeichenfarbe hat einen eigenen Ton.
        let mut draw_seen = Vec::new();
        for c in DrawingColor::ALL {
            let rgb = p.drawing(c);
            assert!(!draw_seen.contains(&rgb), "{c:?}");
            draw_seen.push(rgb);
        }
    }
}
