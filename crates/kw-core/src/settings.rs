//! Die Einstellungen aus der Benutzerdatei und das Menü in der Fenstermitte.
//! Die Auswahl gilt sofort für alle Fenster.
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Ink, Scene, TextStyle};
use crate::indicator_menu::Favorites;
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::overlay;
use crate::{Face, ui};
#[cfg(test)]
use crate::{Label, topbar::area};

/// Zeichen für das Menü rechts im Kopf der Watchlist. Fira Mono hat kein
/// Zahnrad (`⚙`), wohl aber `≡` (in ihrer Zeichentabelle geprüft).
pub const MENU_MARK: &str = "≡";
const TITLE: &str = "Einstellungen";
const CLOSE: &str = "×";
const THEME_TITLE: &str = "Farben";
const OPTIONS_TITLE: &str = "Anzeige & Handel";
const WEEKEND_LABEL: &str = "Wochenendhandel (Hyperliquid)";
const ETH_LABEL: &str = "Vor-/Nachbörse Aktien (ETH)";
const GRID_LABEL: &str = "Gitterlinien";
const SESSION_BREAKS_LABEL: &str = "Sitzungsgrenzen";
const KEY_LEVELS_LABEL: &str = "Levels: Vortag, Vorbörse, Nacht";
/// Aufschrift des Schalters für Positionen (Menü und Kontextmenü).
pub const POSITIONS_LABEL: &str = "Positionen";
const ALERT_SOUND_LABEL: &str = "Alarm-Ton & Mitteilung";
const FOOTER: &str = "Esc schließt";
/// Schlüssel der Farben in `einstellungen.txt`.
const THEME_KEY: &str = "farben";
/// Schlüssel für den Wochenendhandel über Hyperliquid in `einstellungen.txt`.
const WEEKEND_KEY: &str = "wochenende";
/// Schlüssel für Vor-/Nachbörse (ETH) bei Aktien/ETFs in `einstellungen.txt`.
const ETH_KEY: &str = "eth";
/// Schlüssel für dezente Rasterlinien im Chart in `einstellungen.txt`.
const GRID_KEY: &str = "gitter";
/// Schlüssel für Sitzungsgrenzen im Intraday-Chart in `einstellungen.txt`.
const SESSION_BREAKS_KEY: &str = "sitzungen";
/// Schlüssel für automatische Vortages-/Overnight-Levels in `einstellungen.txt`.
const KEY_LEVELS_KEY: &str = "levels";
/// Schlüssel für Positionslinien und Options-Teile im Chart in `einstellungen.txt`.
const POSITIONS_KEY: &str = "positionen";
/// Schlüssel für Desktop-Benachrichtigung & Ton bei Preis-Alarmen.
const ALERT_SOUND_KEY: &str = "alarm_ton";
const FAVORITES_KEY: &str = "indikator_favoriten";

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
    /// Vor- und Nachbörse (Extended Trading Hours) bei US-Aktien/ETFs (1m–4h).
    pub extended_hours: bool,
    /// Dezente Rasterlinien an Preis- und Zeitachse im Chart.
    pub grid: bool,
    /// Dezente senkrechte Sitzungsgrenzen (Session-Breaks) im Intraday-Chart.
    pub session_breaks: bool,
    /// Automatische Schlüssel-Niveaus (PDH/PDL/PDC, PMH/PML, ONH/ONL).
    pub key_levels: bool,
    /// Offene Positionen im Chart: Positionslinien, Kennzahlen der Optionen,
    /// erwartete Bewegung (±1σ), Verfallsmarken und Auszahlungsprofil. Aus
    /// lässt eigene Linien, Zeichnungen, Alarme, Levels und die Gruppe
    /// „Depot“ unberührt.
    pub positions: bool,
    /// Desktop-Benachrichtigung und Ton beim Auslösen eines Preis-Alarms.
    pub alert_sound: bool,
    /// Favorisierte Indikatorarten für alle Fenster.
    pub indicator_favorites: Favorites,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: Theme::default(),
            weekend: true,
            extended_hours: false,
            grid: true,
            session_breaks: false,
            key_levels: false,
            positions: true,
            alert_sound: true,
            indicator_favorites: Favorites::default(),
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
                ETH_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.extended_hours = on;
                    }
                }
                GRID_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.grid = on;
                    }
                }
                SESSION_BREAKS_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.session_breaks = on;
                    }
                }
                KEY_LEVELS_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.key_levels = on;
                    }
                }
                POSITIONS_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.positions = on;
                    }
                }
                FAVORITES_KEY => out.indicator_favorites = Favorites::parse(value),
                ALERT_SOUND_KEY => {
                    if let Some(on) = parse_bool_word(value) {
                        out.alert_sound = on;
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn to_text(&self) -> String {
        let on_off = |b: bool| if b { "an" } else { "aus" };
        format!(
            "# kerzen-watch Einstellungen; das Programm schreibt diese Datei bei jeder Änderung neu.\n\
             # {THEME_KEY}: {}\n\
             {THEME_KEY}={}\n\
             # {WEEKEND_KEY}: an oder aus (Hyperliquid)\n\
             {WEEKEND_KEY}={}\n\
             # {ETH_KEY}: an oder aus (Vor-/Nachbörse bei Aktien/ETFs)\n\
             {ETH_KEY}={}\n\
             # {GRID_KEY}: an oder aus (Rasterlinien im Chart)\n\
             {GRID_KEY}={}\n\
             # {SESSION_BREAKS_KEY}: an oder aus (Sitzungsgrenzen im Intraday-Chart)\n\
             {SESSION_BREAKS_KEY}={}\n\
             # {KEY_LEVELS_KEY}: an oder aus (Vortages- und Overnight-Levels)\n\
             {KEY_LEVELS_KEY}={}\n\
             # {POSITIONS_KEY}: an oder aus (Positionslinien und Optionen im Chart)\n\
             {POSITIONS_KEY}={}\n\
             # {ALERT_SOUND_KEY}: an oder aus (Benachrichtigung und Ton bei Alarmen)\n\
             {ALERT_SOUND_KEY}={}\n\
             # {FAVORITES_KEY}: Kürzel aus der Indikatorenbibliothek, mit Komma getrennt\n\
             {FAVORITES_KEY}={}\n",
            Theme::ALL.map(Theme::word).join(" oder "),
            self.theme.word(),
            on_off(self.weekend),
            on_off(self.extended_hours),
            on_off(self.grid),
            on_off(self.session_breaks),
            on_off(self.key_levels),
            on_off(self.positions),
            on_off(self.alert_sound),
            self.indicator_favorites.text(),
        )
    }
}

/// Treffer im Menü.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsHit {
    #[cfg(target_os = "macos")]
    Mobile,
    Theme(Theme),
    Weekend(bool),
    ExtendedHours(bool),
    Grid(bool),
    SessionBreaks(bool),
    KeyLevels(bool),
    Positions(bool),
    AlertSound(bool),
    Close,
}

/// Eine Zeile des Menüs: Lage, Platz für Schalter, Trefferbreite, Text, Stil und Treffer.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    top: i64,
    col_x: i64,
    col_w: i64,
    reserve: i64,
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
    /// Im normalen Live-Fenster auf dem Mac öffnet die Fußzeile die Kopplung.
    #[cfg(target_os = "macos")]
    pub fn enable_mobile(&mut self) {
        if let Some(row) = self.rows.last_mut().filter(|r| r.text == FOOTER) {
            row.text = "Mobilgeräte verbinden …".to_owned();
            row.hit = Some(SettingsHit::Mobile);
            row.style = TextStyle::Accent;
        }
    }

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
        let normal_pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let compact_pad_y = (2.0 * scale).round().max(1.0) as i64;
        let tight_pad_y = (1.0 * scale).round().max(1.0) as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let reserve = (40.0 * scale).round() as i64;
        let (width, height) = (i64::from(width), i64::from(height));

        let options = [
            (
                settings.weekend,
                WEEKEND_LABEL,
                SettingsHit::Weekend(!settings.weekend),
            ),
            (
                settings.extended_hours,
                ETH_LABEL,
                SettingsHit::ExtendedHours(!settings.extended_hours),
            ),
            (settings.grid, GRID_LABEL, SettingsHit::Grid(!settings.grid)),
            (
                settings.session_breaks,
                SESSION_BREAKS_LABEL,
                SettingsHit::SessionBreaks(!settings.session_breaks),
            ),
            (
                settings.key_levels,
                KEY_LEVELS_LABEL,
                SettingsHit::KeyLevels(!settings.key_levels),
            ),
            (
                settings.positions,
                POSITIONS_LABEL,
                SettingsHit::Positions(!settings.positions),
            ),
            (
                settings.alert_sound,
                ALERT_SOUND_LABEL,
                SettingsHit::AlertSound(!settings.alert_sound),
            ),
        ];

        // 1) Einspaltige Varianten (normal → kompakt → ultrakompakt ohne
        //    Abschnittsüberschriften/Fußzeile); dazwischen 2-spaltige Variante
        //    (Farben links, Optionen rechts) für breite, aber niedrige Raster.
        let attempts = [
            ((10.0 * scale).round() as i64, false, true, true),
            ((7.0 * scale).round() as i64, false, true, true),
            (normal_pad_y, false, true, true),
            (compact_pad_y, false, true, true),
            (compact_pad_y, true, true, true),
            (tight_pad_y, true, true, false),
            (tight_pad_y, false, false, false),
        ];
        for (pad_y, two_cols, with_headers, with_footer) in attempts {
            let row_h = box_h + 2 * pad_y;
            let mut rows = vec![Row {
                top: 0,
                col_x: 0,
                col_w: 0,
                reserve: 0,
                text: TITLE.to_owned(),
                style: TextStyle::Strong,
                hit: None,
            }];
            let (w, h) = if two_cols {
                let col_gap = 3 * pad_x;
                let mut left_rows = Vec::new();
                let mut right_rows = Vec::new();
                let mut top_l = row_h + pad_y;
                if with_headers {
                    left_rows.push(Row {
                        top: top_l,
                        col_x: 0,
                        col_w: 0,
                        reserve: 0,
                        text: THEME_TITLE.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    top_l += row_h;
                }
                for theme in Theme::ALL {
                    let chosen = theme == settings.theme;
                    left_rows.push(Row {
                        top: top_l,
                        col_x: 0,
                        col_w: 0,
                        reserve,
                        text: theme.label().to_owned(),
                        style: if chosen {
                            TextStyle::Crosshair
                        } else {
                            TextStyle::Normal
                        },
                        hit: Some(SettingsHit::Theme(theme)),
                    });
                    top_l += row_h;
                }
                let mut top_r = row_h + pad_y;
                if with_headers {
                    right_rows.push(Row {
                        top: top_r,
                        col_x: 0,
                        col_w: 0,
                        reserve: 0,
                        text: OPTIONS_TITLE.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    top_r += row_h;
                }
                for (on, label, hit) in options {
                    right_rows.push(Row {
                        top: top_r,
                        col_x: 0,
                        col_w: 0,
                        reserve,
                        text: label.to_owned(),
                        style: if on {
                            TextStyle::Crosshair
                        } else {
                            TextStyle::Normal
                        },
                        hit: Some(hit),
                    });
                    top_r += row_h;
                }
                let left_w = left_rows
                    .iter()
                    .map(|r| r.reserve + text_w(&r.text))
                    .max()
                    .unwrap_or(0);
                let right_w = right_rows
                    .iter()
                    .map(|r| r.reserve + text_w(&r.text))
                    .max()
                    .unwrap_or(0);
                let inner = (left_w + col_gap + right_w)
                    .max(text_w(TITLE) + 2 * pad_x + text_w(CLOSE))
                    .max(if with_footer { text_w(FOOTER) } else { 0 });
                let w = inner + 4 * pad_x;
                let left_hit_w = 2 * pad_x + left_w + col_gap / 2;
                for r in &mut left_rows {
                    r.col_x = 0;
                    r.col_w = left_hit_w;
                }
                for r in &mut right_rows {
                    r.col_x = left_w + col_gap;
                    r.col_w = w - left_hit_w;
                }
                rows.extend(left_rows);
                rows.extend(right_rows);
                let mut bottom = top_l.max(top_r);
                if with_footer {
                    bottom += pad_y;
                    rows.push(Row {
                        top: bottom,
                        col_x: 0,
                        col_w: w,
                        reserve: 0,
                        text: FOOTER.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    bottom += row_h;
                }
                rows[0].col_w = w;
                (w, bottom)
            } else {
                let mut top = row_h + pad_y;
                if with_headers {
                    rows.push(Row {
                        top,
                        col_x: 0,
                        col_w: 0,
                        reserve: 0,
                        text: THEME_TITLE.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    top += row_h;
                }
                for theme in Theme::ALL {
                    let chosen = theme == settings.theme;
                    rows.push(Row {
                        top,
                        col_x: 0,
                        col_w: 0,
                        reserve,
                        text: theme.label().to_owned(),
                        style: if chosen {
                            TextStyle::Crosshair
                        } else {
                            TextStyle::Normal
                        },
                        hit: Some(SettingsHit::Theme(theme)),
                    });
                    top += row_h;
                }
                if with_headers {
                    top += pad_y;
                    rows.push(Row {
                        top,
                        col_x: 0,
                        col_w: 0,
                        reserve: 0,
                        text: OPTIONS_TITLE.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    top += row_h;
                }
                for (on, label, hit) in options {
                    rows.push(Row {
                        top,
                        col_x: 0,
                        col_w: 0,
                        reserve,
                        text: label.to_owned(),
                        style: if on {
                            TextStyle::Crosshair
                        } else {
                            TextStyle::Normal
                        },
                        hit: Some(hit),
                    });
                    top += row_h;
                }
                if with_footer {
                    top += pad_y;
                    rows.push(Row {
                        top,
                        col_x: 0,
                        col_w: 0,
                        reserve: 0,
                        text: FOOTER.to_owned(),
                        style: TextStyle::Normal,
                        hit: None,
                    });
                    top += row_h;
                }
                let inner = rows
                    .iter()
                    .map(|r| r.reserve + text_w(&r.text))
                    .max()
                    .unwrap_or(0)
                    .max(text_w(TITLE) + 2 * pad_x + text_w(CLOSE));
                let w = inner + 4 * pad_x;
                for r in &mut rows {
                    r.col_w = w;
                }
                (w, top)
            };
            if w <= width && h <= height {
                let close_w = text_w(CLOSE) + 2 * pad_x;
                return Some(SettingsLayout {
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
                });
            }
        }
        None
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
            let hit_x = if r.col_x == 0 {
                (0.0..r.col_w as f64).contains(&lx)
            } else {
                let start = (self.width - r.col_w) as f64;
                (start..self.width as f64).contains(&lx)
            };
            (hit_x && (r.top as f64..(r.top + self.row_h) as f64).contains(&ly))
                .then_some(r.hit)
                .flatten()
        })
    }
}

/// Ohne Mauszeiger, etwa für die Bildprüfungen.
pub fn settings_scene(l: &SettingsLayout, scene: &mut Scene) {
    settings_scene_hover(l, None, scene);
}

pub fn settings_scene_hover(l: &SettingsLayout, hover: Option<SettingsHit>, scene: &mut Scene) {
    let scene = scene.layer();
    let (x, y, w, h) = (l.x0, l.y0, l.width, l.height);
    let s = l.scale;
    let sep = s.round().max(1.0) as i64;
    let line = i64::from(l.metrics.box_height(s));
    ui::popup(scene, (x, y, w, h), s);
    scene.overlays.extend(overlay(
        x + l.pad_x,
        y + l.row_h + l.pad_y / 2,
        w - 2 * l.pad_x,
        sep,
        Ink::Axis,
    ));
    for r in &l.rows {
        let start = if r.col_x == 0 { x } else { x + w - r.col_w };
        let rect = (start, y + r.top, r.col_w, l.row_h);
        let inner = ui::inset(rect, 2 * l.pad_x, 0);
        let theme = matches!(r.hit, Some(SettingsHit::Theme(_)));
        let selected = r.style == TextStyle::Crosshair;
        if r.hit.is_some() && (hover == r.hit || theme && selected) {
            ui::surface(
                scene,
                ui::inset(rect, l.pad_x, sep),
                s,
                7.0,
                if selected && theme {
                    Ink::ActiveCell
                } else {
                    Ink::HoverBack
                },
            );
        }
        let face = if r.top == 0 {
            Face::Title
        } else if r.hit.is_some() {
            Face::Body
        } else {
            Face::Caption
        };
        let (left, top, width, height) = inner;
        ui::text(
            scene,
            (left, top, width - r.reserve, height),
            line,
            &r.text,
            face,
            r.style,
        );
        if theme {
            let d = (14.0 * s).round() as i64;
            let radio = (left + width - d, top + (height - d) / 2, d, d);
            ui::outlined(
                scene,
                radio,
                s,
                7.0,
                Ink::Background,
                if selected { Ink::Accent } else { Ink::Icon },
            );
            if selected {
                let pad = (3.0 * s).round() as i64;
                ui::surface(scene, ui::inset(radio, pad, pad), s, 5.0, Ink::Accent);
            }
        } else if r.hit.is_some() && r.reserve > 0 {
            ui::switch(scene, inner, s, selected);
        }
    }
    let close = (x + l.close.0, y, l.close.1, l.row_h);
    if hover == Some(SettingsHit::Close) {
        ui::surface(scene, ui::inset(close, sep, sep), s, 8.0, Ink::HoverBack);
    }
    ui::text(scene, close, line, CLOSE, Face::Button, TextStyle::Strong);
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
            extended_hours: true,
            grid: false,
            session_breaks: true,
            key_levels: true,
            positions: false,
            alert_sound: false,
            indicator_favorites: Favorites::parse("sma,st,macd"),
        };
        assert_eq!(Settings::parse(&black.to_text()), black);
        assert!(black.to_text().contains("\nfarben=schwarz\n"));
        assert!(black.to_text().contains("\nwochenende=aus\n"));
        assert!(black.to_text().contains("\neth=an\n"));
        assert!(black.to_text().contains("\ngitter=aus\n"));
        assert!(black.to_text().contains("\nsitzungen=an\n"));
        assert!(black.to_text().contains("\nlevels=an\n"));
        assert!(black.to_text().contains("\npositionen=aus\n"));
        assert!(black.to_text().contains("\nalarm_ton=aus\n"));
        assert_eq!(Settings::parse(""), Settings::default());
        assert_eq!(Settings::default().theme, Theme::Standard);
        assert!(Settings::default().weekend);
        assert!(!Settings::default().extended_hours);
        assert!(Settings::default().grid);
        assert!(!Settings::default().session_breaks);
        assert!(!Settings::default().key_levels);
        assert!(Settings::default().positions);
        assert!(Settings::default().alert_sound);
        let odd = Settings::parse(
            "# farben=schwarz\nfarben = SCHWARZ \nneu=1\nfarben=lila\nwochenende=aus\nwochenende=vielleicht\neth=an\ngitter=aus\nsitzungen=an\nlevels=an\npositionen=AUS\npositionen=vielleicht\nalarm_ton=aus\n",
        );
        assert_eq!(odd.theme, Theme::Black, "lila ist keine Farbe");
        assert!(!odd.weekend);
        assert!(odd.extended_hours);
        assert!(!odd.grid);
        assert!(odd.session_breaks);
        assert!(odd.key_levels);
        assert!(!odd.positions);
        assert!(!odd.alert_sound);
    }

    #[test]
    fn positions_stay_on_in_an_old_file_and_switch_off_by_word() {
        // Eine Datei aus der Zeit vor dem Schalter hat keine Zeile
        // `positionen=`: Die Positionen bleiben an, alles andere wie dort.
        let old = "# kerzen-watch Einstellungen\nfarben=schwarz\nwochenende=an\neth=aus\ngitter=an\nsitzungen=aus\nlevels=an\nalarm_ton=an\n";
        let read = Settings::parse(old);
        assert!(read.positions);
        assert_eq!(read.theme, Theme::Black);
        assert!(read.key_levels);
        assert!(!Settings::parse("positionen=aus\n").positions);
        assert!(Settings::parse("positionen=an\n").positions);
        // Wieder geschrieben, steht die Zeile da.
        let text = read.to_text();
        assert!(text.contains("\npositionen=an\n"), "{text}");
        assert_eq!(Settings::parse(&text), read);
        let off = Settings {
            positions: false,
            ..read
        };
        assert!(off.to_text().contains("\npositionen=aus\n"));
        assert_eq!(Settings::parse(&off.to_text()), off);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn live_mac_can_open_pairing_from_the_settings_footer() {
        for scale in [1.0, 1.25, 2.0] {
            let mut menu =
                SettingsLayout::new(1800, 1500, scale, METRICS, &Settings::default()).unwrap();
            menu.enable_mobile();
            let mut scene = Scene::default();
            settings_scene(&menu, &mut scene);
            let entry = scene
                .all_labels()
                .find(|label| label.text == "Mobilgeräte verbinden …")
                .unwrap();
            assert_eq!(
                menu.hit(f64::from(entry.left) + 1., f64::from(entry.top) + 1.),
                Some(SettingsHit::Mobile)
            );
        }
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
            .all_labels()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        assert_eq!(
            texts,
            [
                ("Einstellungen", TextStyle::Strong),
                ("Farben", TextStyle::Normal),
                ("Standard", TextStyle::Crosshair),
                ("Schwarz (OLED)", TextStyle::Normal),
                ("Anzeige & Handel", TextStyle::Normal),
                ("Wochenendhandel (Hyperliquid)", TextStyle::Crosshair),
                ("Vor-/Nachbörse Aktien (ETH)", TextStyle::Normal),
                ("Gitterlinien", TextStyle::Crosshair),
                ("Sitzungsgrenzen", TextStyle::Normal),
                ("Levels: Vortag, Vorbörse, Nacht", TextStyle::Normal),
                ("Positionen", TextStyle::Crosshair),
                ("Alarm-Ton & Mitteilung", TextStyle::Crosshair),
                ("Esc schließt", TextStyle::Normal),
                ("×", TextStyle::Strong),
            ]
        );
        // Jede Zeile trifft über die ganze Breite.
        for (label, want) in scene.all_labels().zip([
            None,
            None,
            Some(SettingsHit::Theme(Theme::Standard)),
            Some(SettingsHit::Theme(Theme::Black)),
            None,
            Some(SettingsHit::Weekend(false)),
            Some(SettingsHit::ExtendedHours(true)),
            Some(SettingsHit::Grid(false)),
            Some(SettingsHit::SessionBreaks(true)),
            Some(SettingsHit::KeyLevels(true)),
            Some(SettingsHit::Positions(false)),
            Some(SettingsHit::AlertSound(false)),
            None,
            Some(SettingsHit::Close),
        ]) {
            let y = f64::from(label.top) + 1.0;
            let x = f64::from(label.left) + 1.0;
            assert_eq!(l.hit(x, y), want, "{}", label.text);
        }
        let row = scene.layers[0].labels[3].top as f64 + 1.0;
        assert_eq!(
            l.hit(l.x0 as f64 + 0.5, row),
            Some(SettingsHit::Theme(Theme::Black))
        );
        assert_eq!(l.hit(l.x0 as f64 - 0.5, row), None, "außerhalb");
        assert!(!l.contains((l.x0 + l.width) as f64, row));
        // Alles bleibt im Menü.
        for t in scene.all_labels() {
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
                extended_hours: true,
                grid: false,
                session_breaks: true,
                key_levels: true,
                positions: false,
                alert_sound: false,
                ..Settings::default()
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        settings_scene(&black, &mut scene);
        assert!(
            scene
                .all_labels()
                .any(|t| t.text == "Schwarz (OLED)" && t.style == TextStyle::Crosshair)
        );
        assert!(
            scene
                .all_labels()
                .any(|t| t.text == "Wochenendhandel (Hyperliquid)" && t.style == TextStyle::Normal)
        );
        assert!(
            scene
                .all_labels()
                .any(|t| t.text == "Vor-/Nachbörse Aktien (ETH)"
                    && t.style == TextStyle::Crosshair)
        );
        assert!(
            scene
                .all_labels()
                .any(|t| t.text == "Gitterlinien" && t.style == TextStyle::Normal)
        );
        // Positionen aus: Zeile leer, ein Klick schaltet sie wieder an.
        let off = scene
            .all_labels()
            .find(|t| t.text == "Positionen")
            .expect("Zeile Positionen");
        assert_eq!(off.style, TextStyle::Normal);
        assert_eq!(
            black.hit(f64::from(off.left) + 1.0, f64::from(off.top) + 1.0),
            Some(SettingsHit::Positions(true))
        );
    }

    #[test]
    fn text_under_the_menu_is_covered_and_the_rest_stays() {
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &Settings::default()).unwrap();
        let text = |left: i64, top: i64| Label {
            face: Default::default(),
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
        // Das Menü liegt als eigene Ebene darüber: Text darunter bleibt in
        // der Szene, wird aber ganz vom Menü verdeckt (es zeichnet seine
        // Flächen nach allem Text davor).
        assert_eq!(scene.layers.len(), 1);
        let covered: Vec<bool> = scene
            .labels
            .iter()
            .filter(|t| t.text == "04:00")
            .map(|t| {
                scene.layer_covers(
                    t.left,
                    t.top,
                    METRICS.box_width(&t.text, 1.0),
                    METRICS.box_height(1.0),
                )
            })
            .collect();
        assert_eq!(covered, [true, false, false]);
        assert!(scene.layers[0].labels.iter().all(|t| t.text != "04:00"));
        let h = &scene.hints[0];
        assert!(scene.layer_covers(h.center_x as i32, h.center_y as i32, 1, 1));
    }

    #[test]
    fn a_window_too_small_has_no_menu() {
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &Settings::default()).unwrap();
        let (w, h) = (l.width as u32, l.height as u32);
        let s = Settings::default();
        assert!(SettingsLayout::new(w, h, 1.0, METRICS, &s).is_some());
        assert!(SettingsLayout::new(w - 1, h, 1.0, METRICS, &s).is_none());
        // Zu niedrig selbst für die kompakte Variante → kein Menü.
        assert!(SettingsLayout::new(w, 80, 1.0, METRICS, &s).is_none());
        // Das kleinste Fenster (360 × 240 logisch) und niedrige einzeilige
        // Raster (z. B. 210 px und 193 px bei 16-px-Schrift) zeigen das Menü
        // vollständig bedienbar.
        assert!(SettingsLayout::new(360, 240, 1.0, METRICS, &s).is_some());
        let tall_font = TextMetrics {
            advance: 7.0,
            line_height: 16.0,
        };
        for h_short in [210, 193] {
            let m = SettingsLayout::new(360, h_short, 1.0, tall_font, &s)
                .expect("Einstellungen müssen in niedrigen Rastern kompakt passen");
            assert!(m.height <= i64::from(h_short));
            assert!(
                m.rows
                    .iter()
                    .any(|r| r.hit == Some(SettingsHit::ExtendedHours(true)))
            );
            assert!(
                m.rows
                    .iter()
                    .any(|r| r.hit == Some(SettingsHit::Grid(false)))
            );
            assert!(
                m.rows
                    .iter()
                    .any(|r| r.hit == Some(SettingsHit::Positions(false)))
            );
        }
    }
}
