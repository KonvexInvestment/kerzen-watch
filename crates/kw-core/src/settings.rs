//! Einstellungen (Paket „Einstellungen“): was sie sind, wie sie in
//! `einstellungen.txt` stehen und das kleine Menü mitten im Fenster.
//!
//! ```text
//! ┌──────────────────────────┐
//! │ Einstellungen          × │ ← Titel, rechts schließen
//! ├──────────────────────────┤
//! │ Farben                   │
//! │   ● Standard             │ ← gewählt: hell
//! │   ○ Schwarz (OLED)       │
//! │ Esc schließt             │ ← gedimmt
//! └──────────────────────────┘
//! ```
//!
//! Geöffnet wird es mit Befehl + Komma bzw. Strg + Komma oder über
//! [`MENU_MARK`] rechts im Kopf der Watchlist. Die Wahl gilt sofort für
//! alle Fenster.

use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Zeichen für das Menü rechts im Kopf der Watchlist. Fira Mono hat kein
/// Zahnrad (`⚙`), wohl aber `≡` (in ihrer Zeichentabelle geprüft).
pub const MENU_MARK: &str = "≡";
/// Gewählte und nicht gewählte Möglichkeit.
const CHOSEN: &str = "●";
const OTHER: &str = "○";
const TITLE: &str = "Einstellungen";
const CLOSE: &str = "×";
const THEME_TITLE: &str = "Farben";
const WEEKEND_TITLE: &str = "Wochenendhandel";
const WEEKEND_ON: &str = "Ein (Hyperliquid)";
const WEEKEND_OFF: &str = "Aus";
const FOOTER: &str = "Esc schließt";
/// Schlüssel der Farben in `einstellungen.txt`.
const THEME_KEY: &str = "farben";
/// Schlüssel für den Wochenendhandel über Hyperliquid in `einstellungen.txt`.
const WEEKEND_KEY: &str = "wochenende";

/// Farben des Programms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Theme {
    /// Dunkelblaugrau wie bisher.
    #[default]
    Standard,
    /// Echtes Schwarz für OLED-Bildschirme.
    Black,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Standard, Theme::Black];

    /// Aufschrift im Menü.
    pub fn label(self) -> &'static str {
        match self {
            Theme::Standard => "Standard",
            Theme::Black => "Schwarz (OLED)",
        }
    }

    /// Wort in `einstellungen.txt`.
    pub fn word(self) -> &'static str {
        match self {
            Theme::Standard => "standard",
            Theme::Black => "schwarz",
        }
    }

    pub fn parse(word: &str) -> Option<Theme> {
        Theme::ALL
            .into_iter()
            .find(|t| t.word().eq_ignore_ascii_case(word.trim()))
    }
}

/// Alle Einstellungen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub theme: Theme,
    /// Wochenendhandel über Hyperliquid (HIP-3) einblenden.
    pub weekend: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: Theme::default(),
            weekend: true,
        }
    }
}

fn parse_bool_word(word: &str) -> Option<bool> {
    match word.trim().to_ascii_lowercase().as_str() {
        "an" | "ein" | "true" | "1" => Some(true),
        "aus" | "false" | "0" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// Liest `einstellungen.txt`: je Zeile `schlüssel=wert`, `#` beginnt
    /// einen Kommentar. Unbekannte Schlüssel und Werte gelten als nicht
    /// gesetzt, damit eine Datei einer neueren Fassung lesbar bleibt.
    pub fn parse(text: &str) -> Settings {
        let mut out = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                THEME_KEY => {
                    if let Some(theme) = Theme::parse(value) {
                        out.theme = theme;
                    }
                }
                WEEKEND_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.weekend = on;
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn to_text(&self) -> String {
        format!(
            "# kerzen-watch Einstellungen; das Programm schreibt diese Datei bei jeder Änderung neu.\n\
             # {THEME_KEY}: {}\n\
             {THEME_KEY}={}\n\
             # {WEEKEND_KEY}: an oder aus (Hyperliquid)\n\
             {WEEKEND_KEY}={}\n",
            Theme::ALL.map(Theme::word).join(" oder "),
            self.theme.word(),
            if self.weekend { "an" } else { "aus" }
        )
    }
}

/// Treffer im Menü.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsHit {
    Theme(Theme),
    Weekend(bool),
    Close,
}

/// Eine Zeile des Menüs: obere Kante, Einzug, Text, Stil und Treffer.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    top: i64,
    indent: i64,
    text: String,
    style: TextStyle,
    hit: Option<SettingsHit>,
}

/// Lage des Menüs mitten in einem Fenster, physische Pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    row_h: i64,
    pad_x: i64,
    pad_y: i64,
    /// Linker Rand und Breite des Schließfelds im Titel.
    close: (i64, i64),
    rows: Vec<Row>,
    scale: f64,
    metrics: TextMetrics,
}

impl SettingsLayout {
    /// Menü mit dem Stand `settings` mitten in einem Fenster von
    /// `width × height` physischen Pixeln; `None`, wenn es nicht ganz
    /// hineinpasst.
    pub fn new(
        width: u32,
        height: u32,
        scale: f64,
        metrics: TextMetrics,
        settings: &Settings,
    ) -> Option<SettingsLayout> {
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let row_h = i64::from(metrics.box_height(scale)) + 2 * pad_y;
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let indent = text_w("  ");
        let mut rows = vec![Row {
            top: 0,
            indent: 0,
            text: TITLE.to_owned(),
            style: TextStyle::Strong,
            hit: None,
        }];
        // Unter dem Titel eine Trennlinie mit etwas Luft.
        let mut top = row_h + pad_y;
        rows.push(Row {
            top,
            indent: 0,
            text: THEME_TITLE.to_owned(),
            style: TextStyle::Normal,
            hit: None,
        });
        for theme in Theme::ALL {
            top += row_h;
            let chosen = theme == settings.theme;
            rows.push(Row {
                top,
                indent,
                text: format!("{} {}", if chosen { CHOSEN } else { OTHER }, theme.label()),
                style: if chosen {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                },
                hit: Some(SettingsHit::Theme(theme)),
            });
        }
        top += row_h + pad_y;
        rows.push(Row {
            top,
            indent: 0,
            text: WEEKEND_TITLE.to_owned(),
            style: TextStyle::Normal,
            hit: None,
        });
        for (on, label) in [(true, WEEKEND_ON), (false, WEEKEND_OFF)] {
            top += row_h;
            let chosen = on == settings.weekend;
            rows.push(Row {
                top,
                indent,
                text: format!("{} {}", if chosen { CHOSEN } else { OTHER }, label),
                style: if chosen {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                },
                hit: Some(SettingsHit::Weekend(on)),
            });
        }
        top += row_h + pad_y;
        rows.push(Row {
            top,
            indent: 0,
            text: FOOTER.to_owned(),
            style: TextStyle::Normal,
            hit: None,
        });
        let inner = rows
            .iter()
            .map(|r| r.indent + text_w(&r.text))
            .max()
            .unwrap_or(0)
            .max(text_w(TITLE) + 2 * pad_x + text_w(CLOSE));
        let w = inner + 4 * pad_x;
        let h = top + row_h;
        let (width, height) = (i64::from(width), i64::from(height));
        if w > width || h > height {
            return None;
        }
        let close_w = text_w(CLOSE) + 2 * pad_x;
        Some(SettingsLayout {
            x0: (width - w) / 2,
            y0: (height - h) / 2,
            width: w,
            height: h,
            row_h,
            pad_x,
            pad_y,
            close: (w - close_w, close_w),
            rows,
            scale,
            metrics,
        })
    }

    /// `true`, wenn `(x, y)` (physisch im Fenster) im Menü liegt.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    /// Feld unter der Maus: eine Möglichkeit über die ganze Breite ihrer
    /// Zeile, das Schließfeld rechts im Titel; `None` sonst.
    pub fn hit(&self, x: f64, y: f64) -> Option<SettingsHit> {
        if !self.contains(x, y) {
            return None;
        }
        let (lx, ly) = (x - self.x0 as f64, y - self.y0 as f64);
        if ly < self.row_h as f64 && lx >= self.close.0 as f64 {
            return Some(SettingsHit::Close);
        }
        self.rows.iter().find_map(|r| {
            (r.top as f64..(r.top + self.row_h) as f64)
                .contains(&ly)
                .then_some(r.hit)
                .flatten()
        })
    }
}

/// Hängt das Menü an `scene` an, über allem, was dort schon steht. Texte
/// zeichnet die Grafik nach allen Flächen; was davon unter dem Menü läge,
/// fällt deshalb weg, sonst schiene es durch (Bildprüfung Einstellungen).
pub fn settings_scene(l: &SettingsLayout, scene: &mut Scene) {
    let (x0, y0) = (l.x0, l.y0);
    let (x1, y1) = (x0 + l.width, y0 + l.height);
    let box_h = i64::from(l.metrics.box_height(l.scale));
    let width_of = |t: &str| i64::from(l.metrics.box_width(t, l.scale));
    let under = |left: i64, top: i64, w: i64, h: i64| {
        left < x1 && left + w > x0 && top < y1 && top + h > y0
    };
    scene.labels.retain(|t| {
        !under(
            i64::from(t.left),
            i64::from(t.top),
            width_of(&t.text),
            box_h,
        )
    });
    scene.hints.retain(|h| {
        let rows = h.text.lines().count().max(1) as i64;
        let w = h.text.lines().map(width_of).max().unwrap_or(0);
        let (cx, cy) = (h.center_x.round() as i64, h.center_y.round() as i64);
        !under(cx - w / 2, cy - rows * box_h / 2, w, rows * box_h)
    });
    let clip = area(x0, y0, l.width, l.height);
    scene
        .overlays
        .extend(overlay(x0, y0, l.width, l.height, Ink::LabelBack));
    // Rahmen 1 px in der Farbe der Trennlinien.
    for (x, y, w, h) in [
        (x0, y0, l.width, 1),
        (x0, y0 + l.height - 1, l.width, 1),
        (x0, y0, 1, l.height),
        (x0 + l.width - 1, y0, 1, l.height),
        (x0, y0 + l.row_h + l.pad_y / 2, l.width, 1),
    ] {
        scene.overlays.extend(overlay(x, y, w, h, Ink::Axis));
    }
    let left = x0 + 2 * l.pad_x;
    for r in &l.rows {
        scene.labels.extend(label(
            &r.text,
            left + r.indent,
            y0 + r.top + l.pad_y,
            r.style,
            clip,
        ));
    }
    scene.labels.extend(label(
        CLOSE,
        x0 + l.close.0 + l.pad_x,
        y0 + l.pad_y,
        TextStyle::Strong,
        clip,
    ));
}

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

fn label(text: &str, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
        text: text.to_owned(),
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 15.0,
    };

    #[test]
    fn the_file_keeps_the_theme_and_ignores_the_unknown() {
        let black = Settings {
            theme: Theme::Black,
            weekend: false,
        };
        assert_eq!(Settings::parse(&black.to_text()), black);
        assert!(black.to_text().contains("\nfarben=schwarz\n"));
        assert!(black.to_text().contains("\nwochenende=aus\n"));
        assert_eq!(Settings::parse(""), Settings::default());
        assert_eq!(Settings::default().theme, Theme::Standard);
        assert!(Settings::default().weekend);
        let odd = Settings::parse(
            "# farben=schwarz\nfarben = SCHWARZ \nneu=1\nfarben=lila\nwochenende=aus\nwochenende=vielleicht\n",
        );
        assert_eq!(odd.theme, Theme::Black, "lila ist keine Farbe");
        assert!(!odd.weekend);
    }

    #[test]
    fn the_menu_is_centred_and_its_rows_are_hits() {
        let s = Settings::default();
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &s).unwrap();
        assert_eq!(l.x0, (1200 - l.width) / 2);
        assert_eq!(l.y0, (700 - l.height) / 2);
        let mut scene = Scene::default();
        settings_scene(&l, &mut scene);
        let texts: Vec<(&str, TextStyle)> = scene
            .labels
            .iter()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        assert_eq!(
            texts,
            [
                ("Einstellungen", TextStyle::Strong),
                ("Farben", TextStyle::Normal),
                ("● Standard", TextStyle::Crosshair),
                ("○ Schwarz (OLED)", TextStyle::Normal),
                ("Wochenendhandel", TextStyle::Normal),
                ("● Ein (Hyperliquid)", TextStyle::Crosshair),
                ("○ Aus", TextStyle::Normal),
                ("Esc schließt", TextStyle::Normal),
                ("×", TextStyle::Strong),
            ]
        );
        // Jede Zeile trifft über die ganze Breite.
        for (label, want) in scene.labels.iter().zip([
            None,
            None,
            Some(SettingsHit::Theme(Theme::Standard)),
            Some(SettingsHit::Theme(Theme::Black)),
            None,
            Some(SettingsHit::Weekend(true)),
            Some(SettingsHit::Weekend(false)),
            None,
            Some(SettingsHit::Close),
        ]) {
            let y = f64::from(label.top) + 1.0;
            let x = f64::from(label.left) + 1.0;
            assert_eq!(l.hit(x, y), want, "{}", label.text);
        }
        let row = scene.labels[3].top as f64 + 1.0;
        assert_eq!(
            l.hit(l.x0 as f64 + 0.5, row),
            Some(SettingsHit::Theme(Theme::Black))
        );
        assert_eq!(l.hit(l.x0 as f64 - 0.5, row), None, "außerhalb");
        assert!(!l.contains((l.x0 + l.width) as f64, row));
        // Alles bleibt im Menü.
        for t in &scene.labels {
            let right = i64::from(t.left) + i64::from(METRICS.box_width(&t.text, 1.0));
            assert!(
                right <= l.x0 + l.width && i64::from(t.left) >= l.x0,
                "{t:?}"
            );
        }
        // Gewählt ist, was die Einstellung sagt.
        let black = SettingsLayout::new(
            1200,
            700,
            2.0,
            METRICS,
            &Settings {
                theme: Theme::Black,
                weekend: false,
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        settings_scene(&black, &mut scene);
        assert!(
            scene
                .labels
                .iter()
                .any(|t| t.text == "● Schwarz (OLED)" && t.style == TextStyle::Crosshair)
        );
        assert!(
            scene
                .labels
                .iter()
                .any(|t| t.text == "● Aus" && t.style == TextStyle::Crosshair)
        );
    }

    #[test]
    fn text_under_the_menu_is_gone_and_the_rest_stays() {
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &Settings::default()).unwrap();
        let text = |left: i64, top: i64| Label {
            text: "04:00".into(),
            left: left as i32,
            top: top as i32,
            style: TextStyle::Normal,
            clip: area(0, 0, 1200, 700),
        };
        let mut scene = Scene::default();
        // Ganz darunter, halb darunter, knapp links daneben.
        scene.labels.push(text(l.x0 + 10, l.y0 + 10));
        scene.labels.push(text(l.x0 - 20, l.y0 + 10));
        scene.labels.push(text(l.x0 - 35, l.y0 + 10));
        scene.hints.push(crate::geometry::Hint {
            text: "lädt".into(),
            center_x: (l.x0 + l.width / 2) as f64,
            center_y: (l.y0 + l.height / 2) as f64,
            clip: area(0, 0, 1200, 700),
        });
        settings_scene(&l, &mut scene);
        let left: Vec<i32> = scene
            .labels
            .iter()
            .filter(|t| t.text == "04:00")
            .map(|t| t.left)
            .collect();
        assert_eq!(left, [(l.x0 - 35) as i32]);
        assert!(scene.hints.is_empty());
    }

    #[test]
    fn a_window_too_small_has_no_menu() {
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &Settings::default()).unwrap();
        let (w, h) = (l.width as u32, l.height as u32);
        let s = Settings::default();
        assert!(SettingsLayout::new(w, h, 1.0, METRICS, &s).is_some());
        assert!(SettingsLayout::new(w - 1, h, 1.0, METRICS, &s).is_none());
        assert!(SettingsLayout::new(w, h - 1, 1.0, METRICS, &s).is_none());
        // Das kleinste Fenster (360 × 240 logisch) hat es.
        assert!(SettingsLayout::new(360, 240, 1.0, METRICS, &s).is_some());
    }
}
