//! Die Einstellungen aus der Benutzerdatei und das Menü in der Fenstermitte.
//! Die Auswahl gilt sofort für alle Fenster.
use crate::Face;
use crate::geometry::{Direction, DrawingColor, Ink, Scene, TextStyle};
use crate::indicator_menu::Favorites;
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::{UiBox, area, overlay, push_ui_line};
use crate::ui::{self, Control};

/// Zeichen für das Menü rechts im Kopf der Watchlist. Fira Mono hat kein
/// Zahnrad (`⚙`), wohl aber `≡` (in ihrer Zeichentabelle geprüft).
pub const MENU_MARK: &str = "≡";
const TITLE: &str = "Einstellungen";
const THEME_TITLE: &str = "Farben";
const CHART_TITLE: &str = "Chart";
const HOURS_TITLE: &str = "Handelszeiten";
const ALERTS_TITLE: &str = "Depot und Alarme";
// Diese Aufschriften gelten auch im Kontextmenü des Charts.
pub const GRID_LABEL: &str = "Gitterlinien";
pub const SESSION_BREAKS_LABEL: &str = "Handelstage trennen";
pub const KEY_LEVELS_LABEL: &str = "Hoch und Tief von Vortag und Nacht";
pub const EXTENDED_HOURS_LABEL: &str = "Vor- und Nachbörse";
const ETH_NOTE: &str = "US-Aktien, Kerzen von 1 Minute bis 4 Stunden";
const WEEKEND_LABEL: &str = "Wochenendkurse";
const WEEKEND_NOTE: &str = "Von Hyperliquid bei geschlossener Börse";
pub const POSITIONS_LABEL: &str = "Positionen im Chart";
const ALERT_SOUND_LABEL: &str = "Ton und Mitteilung bei Alarm";
#[cfg(target_os = "macos")]
const MOBILE_LABEL: &str = "Mobilgeräte verbinden …";
#[cfg(target_os = "macos")]
const MOBILE_NOTE: &str = "Charts auf iPhone, iPad, Watch und Apple TV";

/// Breite von [`ui::switch`], logisch.
const SWITCH_WIDTH: f64 = 28.0;
/// Karte einer Farbe, logisch: Radius, Innenrand, Höhe der Vorschau.
const CARD_RADIUS: f64 = 10.0;
const CARD_PAD: f64 = 6.0;
const PREVIEW_HEIGHT: f64 = 52.0;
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
            Theme::Black => "Schwarz",
        }
    }

    /// Kurze Erklärung unter der Aufschrift.
    fn note(self) -> &'static str {
        match self {
            Theme::Standard => "Dunkles Grau",
            Theme::Black => "Für OLED-Bildschirme",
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

/// Inhalt eines Felds im Menü.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Title,
    /// Überschrift einer Gruppe.
    Heading(&'static str),
    /// Beschriftung der beiden Farbfelder, wenn sie in einer Zeile stehen.
    Label(&'static str),
    Theme {
        theme: Theme,
        chosen: bool,
        preview: bool,
    },
    Switch {
        label: &'static str,
        note: Option<&'static str>,
        on: bool,
    },
    /// Eigener Eintrag unter einer Haarlinie, öffnet ein anderes Fenster.
    Entry {
        label: &'static str,
        note: Option<&'static str>,
    },
}

/// Ein Feld: Fläche relativ zum Menü, zugleich seine Klickfläche.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    rect: UiBox,
    part: Part,
    hit: Option<SettingsHit>,
}

/// Fassung des Menüs. Die erste aus [`FITS`], die ins Fenster passt, gilt.
struct Fit {
    /// Luft über und unter dem Text einer Zeile, logisch.
    pad: f64,
    /// Farbfelder mit Vorschau statt zweier Schaltflächen.
    preview: bool,
    notes: bool,
    headings: bool,
    columns: bool,
}

const FITS: [Fit; 8] = {
    const fn fit(pad: f64, preview: bool, notes: bool, headings: bool, columns: bool) -> Fit {
        Fit {
            pad,
            preview,
            notes,
            headings,
            columns,
        }
    }
    [
        fit(9.0, true, true, true, false),
        fit(8.0, true, false, true, false),
        fit(7.0, false, false, true, false),
        fit(4.0, false, false, true, false),
        fit(6.0, false, false, true, true),
        fit(2.0, false, false, true, true),
        fit(4.0, false, false, false, false),
        fit(1.0, false, false, false, false),
    ]
};

/// Zusätzlicher Eintrag unten: Aufschrift, Erklärung, Treffer.
type Extra = (&'static str, &'static str, SettingsHit);

/// Lage des Menüs mitten in einem Fenster, physische Pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    window: (i64, i64),
    settings: Settings,
    pad_x: i64,
    /// Schließfeld rechts im Titel.
    close: UiBox,
    items: Vec<Item>,
    scale: f64,
    metrics: TextMetrics,
}

impl SettingsLayout {
    /// Im normalen Live-Fenster auf dem Mac öffnet ein eigener Eintrag die
    /// Kopplung. Passt er nicht mehr ins Fenster, bleibt das Menü ohne ihn.
    #[cfg(target_os = "macos")]
    pub fn enable_mobile(&mut self) {
        let extra = (MOBILE_LABEL, MOBILE_NOTE, SettingsHit::Mobile);
        if let Some(l) = Self::fitting(
            self.window,
            self.scale,
            self.metrics,
            &self.settings,
            Some(extra),
        ) {
            *self = l;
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
        let window = (i64::from(width), i64::from(height));
        Self::fitting(window, normalize_scale(scale), metrics, settings, None)
    }

    fn fitting(
        window: (i64, i64),
        scale: f64,
        metrics: TextMetrics,
        settings: &Settings,
        extra: Option<Extra>,
    ) -> Option<SettingsLayout> {
        FITS.iter()
            .map(|fit| Self::arrange(window, scale, metrics, settings, extra, fit))
            .find(|l| l.width <= window.0 && l.height <= window.1)
    }

    fn arrange(
        window: (i64, i64),
        scale: f64,
        metrics: TextMetrics,
        settings: &Settings,
        extra: Option<Extra>,
        fit: &Fit,
    ) -> SettingsLayout {
        let px = |v: f64| (v * scale).round() as i64;
        let line = i64::from(metrics.box_height(scale));
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let roomy = fit.preview;
        let row = line + 2 * px(fit.pad).max(1);
        let pad_x = px(if roomy { 20.0 } else { 12.0 });
        let gap = px(if roomy { 12.0 } else { fit.pad });
        let noted = |note: Option<&'static str>| note.filter(|_| fit.notes);

        let s = settings;
        let chart = [
            (GRID_LABEL, None, s.grid, SettingsHit::Grid(!s.grid)),
            (
                SESSION_BREAKS_LABEL,
                None,
                s.session_breaks,
                SettingsHit::SessionBreaks(!s.session_breaks),
            ),
            (
                KEY_LEVELS_LABEL,
                None,
                s.key_levels,
                SettingsHit::KeyLevels(!s.key_levels),
            ),
        ];
        let hours = [
            (
                EXTENDED_HOURS_LABEL,
                Some(ETH_NOTE),
                s.extended_hours,
                SettingsHit::ExtendedHours(!s.extended_hours),
            ),
            (
                WEEKEND_LABEL,
                Some(WEEKEND_NOTE),
                s.weekend,
                SettingsHit::Weekend(!s.weekend),
            ),
        ];
        let alerts = [
            (
                POSITIONS_LABEL,
                None,
                s.positions,
                SettingsHit::Positions(!s.positions),
            ),
            (
                ALERT_SOUND_LABEL,
                None,
                s.alert_sound,
                SettingsHit::AlertSound(!s.alert_sound),
            ),
        ];
        let groups: [(&'static str, &[_]); 3] = [
            (CHART_TITLE, &chart),
            (HOURS_TITLE, &hours),
            (ALERTS_TITLE, &alerts),
        ];

        let labels = groups.iter().flat_map(|g| g.1).map(|r| text_w(r.0));
        let inner = (labels.max().unwrap_or(0) + px(SWITCH_WIDTH + 12.0)).max(if roomy {
            px(360.0)
        } else {
            0
        });
        let middle = if fit.columns { px(28.0) } else { 0 };
        let width = 2 * pad_x + inner + if fit.columns { middle + inner } else { 0 };
        // Klickfläche einer Spalte: bis zum Rand bzw. bis zur Mitte.
        let column = |right: bool| match (fit.columns, right) {
            (false, _) => (0, width),
            (true, false) => (0, width / 2),
            (true, true) => (width / 2, width - width / 2),
        };

        let title_h = if roomy { px(52.0) } else { row + gap };
        let mut items = vec![Item {
            rect: (0, 0, width, title_h),
            part: Part::Title,
            hit: None,
        }];
        let mut y = title_h;

        // Farben
        let themes = |items: &mut Vec<Item>, rects: [UiBox; 2]| {
            for (theme, rect) in Theme::ALL.into_iter().zip(rects) {
                items.push(Item {
                    rect,
                    part: Part::Theme {
                        theme,
                        chosen: theme == s.theme,
                        preview: fit.preview,
                    },
                    hit: Some(SettingsHit::Theme(theme)),
                });
            }
        };
        if fit.preview {
            let head = line + px(8.0);
            items.push(Item {
                rect: (0, y, width, head),
                part: Part::Heading(THEME_TITLE),
                hit: None,
            });
            y += head;
            let between = px(8.0);
            // Die Karten ragen um ihren Innenrand über die Textkante, damit
            // Vorschau und Beschriftungen in einer Flucht stehen.
            let left = pad_x - px(CARD_PAD);
            let w = (width - 2 * left - between) / 2;
            let h =
                px(PREVIEW_HEIGHT + 2.0 * CARD_PAD + 4.0) + if fit.notes { 2 } else { 1 } * line;
            themes(&mut items, [(left, y, w, h), (width - left - w, y, w, h)]);
            y += h + gap;
        } else {
            let (x, w) = column(false);
            items.push(Item {
                rect: (x, y, w, row),
                part: Part::Label(THEME_TITLE),
                hit: None,
            });
            let field = |theme: Theme| text_w(theme.label()) + px(14.0);
            let [a, b] = Theme::ALL.map(field);
            let end = pad_x + inner;
            let between = px(4.0);
            themes(
                &mut items,
                [(end - b - between - a, y, a, row), (end - b, y, b, row)],
            );
            y += row + if fit.headings { gap } else { 0 };
        }

        // Gruppen, in zwei Spalten ab der zweiten rechts oben weiter.
        let mut bottom = y;
        for (i, (heading, rows)) in groups.into_iter().enumerate() {
            let right = fit.columns && i > 0;
            if right && i == 1 {
                y = title_h;
            }
            let (x, w) = column(right);
            if fit.headings {
                let head = line + px(if roomy { 8.0 } else { fit.pad });
                items.push(Item {
                    rect: (x, y, w, head),
                    part: Part::Heading(heading),
                    hit: None,
                });
                y += head;
            }
            for &(label, note, on, hit) in rows {
                let note = noted(note);
                let h = row + if note.is_some() { line } else { 0 };
                items.push(Item {
                    rect: (x, y, w, h),
                    part: Part::Switch { label, note, on },
                    hit: Some(hit),
                });
                y += h;
            }
            if fit.headings {
                y += gap;
            }
            bottom = bottom.max(y);
        }
        let mut y = bottom;
        if let Some((label, note, hit)) = extra {
            let note = noted(Some(note));
            let edge = px(if roomy { 8.0 } else { 1.0 }).max(1);
            let h = row + if note.is_some() { line } else { 0 };
            items.push(Item {
                rect: (0, y, width, h + 2 * edge),
                part: Part::Entry { label, note },
                hit: Some(hit),
            });
            y += h + 2 * edge;
        } else {
            y += if fit.headings { px(4.0) } else { px(2.0) };
        }

        let close = title_h.min(px(44.0));
        SettingsLayout {
            x0: (window.0 - width) / 2,
            y0: (window.1 - y) / 2,
            width,
            height: y,
            window,
            settings: *settings,
            pad_x,
            close: (width - close - px(2.0), (title_h - close) / 2, close, close),
            items,
            scale,
            metrics,
        }
    }

    /// `true`, wenn `(x, y)` (physisch im Fenster) im Menü liegt.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        inside((self.x0, self.y0, self.width, self.height), x, y)
    }

    /// Feld unter der Maus: ein Schalter über die ganze Breite seiner
    /// Zeile, eine Farbe über ihre Karte, das Schließfeld rechts im Titel;
    /// `None` sonst.
    pub fn hit(&self, x: f64, y: f64) -> Option<SettingsHit> {
        if inside(self.at(self.close), x, y) {
            return Some(SettingsHit::Close);
        }
        self.items
            .iter()
            .filter(|item| item.hit.is_some())
            .find(|item| inside(self.at(item.rect), x, y))
            .and_then(|item| item.hit)
    }

    /// Fläche im Fenster zu einer Fläche im Menü.
    fn at(&self, (x, y, w, h): UiBox) -> UiBox {
        (self.x0 + x, self.y0 + y, w, h)
    }
}

fn inside((x, y, w, h): UiBox, mx: f64, my: f64) -> bool {
    (x as f64..(x + w) as f64).contains(&mx) && (y as f64..(y + h) as f64).contains(&my)
}

/// Ohne Mauszeiger, etwa für die Bildprüfungen.
pub fn settings_scene(l: &SettingsLayout, scene: &mut Scene) {
    settings_scene_hover(l, None, scene);
}

pub fn settings_scene_hover(l: &SettingsLayout, hover: Option<SettingsHit>, scene: &mut Scene) {
    let scene = scene.layer();
    let s = l.scale;
    let px = |v: f64| (v * s).round() as i64;
    let line = i64::from(l.metrics.box_height(s));
    ui::popup(scene, (l.x0, l.y0, l.width, l.height), s);
    // Aufschrift und darunter die Erklärung, zusammen mittig in der Zeile.
    let lines = |scene: &mut Scene, (x, y, w, h): UiBox, label: &str, note: Option<&str>| {
        let first = if note.is_some() { h - line } else { h };
        ui::text(
            scene,
            (x, y, w, first),
            line,
            label,
            Face::Body,
            TextStyle::Strong,
        );
        if let Some(note) = note {
            let top = y + (first + line) / 2;
            ui::text(
                scene,
                (x, top, w, line),
                line,
                note,
                Face::Caption,
                TextStyle::Faint,
            );
        }
    };
    for item in &l.items {
        let rect = l.at(item.rect);
        let inner = ui::inset(rect, l.pad_x, 0);
        let hovered = item.hit.is_some() && hover == item.hit;
        match item.part {
            Part::Title => ui::text(scene, inner, line, TITLE, Face::Title, TextStyle::Strong),
            Part::Heading(text) => {
                ui::text(scene, inner, line, text, Face::Caption, TextStyle::Normal);
            }
            Part::Label(text) => {
                ui::text(scene, inner, line, text, Face::Body, TextStyle::Strong);
            }
            Part::Theme {
                theme,
                chosen,
                preview,
            } => {
                let control = Control::choice(chosen);
                if preview {
                    theme_card(scene, rect, s, line, theme, control, hovered);
                } else {
                    let field = ui::inset(rect, 0, px(1.0));
                    ui::button(scene, field, line, s, theme.label(), control, hovered);
                }
            }
            Part::Switch { label, note, on } => {
                if hovered {
                    row_back(scene, rect, l.pad_x, s);
                }
                let (x, y, w, h) = inner;
                lines(scene, (x, y, w - px(SWITCH_WIDTH + 8.0), h), label, note);
                ui::switch(scene, inner, s, on);
            }
            Part::Entry { label, note } => {
                let (x, y, w, _) = rect;
                let sep = px(1.0).max(1);
                ui::surface(scene, (x + sep, y, w - 2 * sep, sep), s, 0.0, Ink::Axis);
                if hovered {
                    row_back(scene, ui::inset(rect, 0, sep), l.pad_x, s);
                }
                let (x, y, w, h) = inner;
                lines(scene, (x, y, w - px(16.0), h), label, note);
                let (cx, cy) = ((x + w) as f64 - 6.0 * s, y as f64 + h as f64 / 2.0);
                let points = [(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)];
                strokes(scene, inner, (cx, cy), s, &points, ink_of(hovered));
            }
        }
    }
    let close = l.at(l.close);
    let on_close = hover == Some(SettingsHit::Close);
    if on_close {
        let m = (close.2 - px(28.0).min(close.2)) / 2;
        ui::surface(
            scene,
            ui::inset(close, m, m),
            s,
            ui::CONTROL_RADIUS,
            Ink::HoverBack,
        );
    }
    let center = (
        close.0 as f64 + close.2 as f64 / 2.0,
        close.1 as f64 + close.3 as f64 / 2.0,
    );
    for line in [[(-4.5, -4.5), (4.5, 4.5)], [(-4.5, 4.5), (4.5, -4.5)]] {
        strokes(scene, close, center, s, &line, ink_of(on_close));
    }
}

/// Symbole in Textfarbe, unter der Maus hell.
fn ink_of(hover: bool) -> Ink {
    if hover {
        Ink::Drawing(DrawingColor::Gray)
    } else {
        Ink::Icon
    }
}

fn row_back(scene: &mut Scene, rect: UiBox, pad_x: i64, scale: f64) {
    ui::surface(
        scene,
        ui::inset(rect, pad_x / 2, 0),
        scale,
        ui::ROW_RADIUS,
        Ink::HoverBack,
    );
}

/// Linienzug in logischen Pixeln um `center`.
fn strokes(
    scene: &mut Scene,
    (x, y, w, h): UiBox,
    center: (f64, f64),
    scale: f64,
    points: &[(f64, f64)],
    ink: Ink,
) {
    let at = |(dx, dy): (f64, f64)| (center.0 + dx * scale, center.1 + dy * scale);
    for pair in points.windows(2) {
        let ((a, b), (c, d)) = (at(pair[0]), at(pair[1]));
        let width = (1.6 * scale).max(1.0) as f32;
        push_ui_line(scene, a, b, c, d, width, ink, area(x, y, w, h));
    }
}

/// Karte einer Farbe: kleiner Chart auf ihrem Grund, darunter der Name.
/// Beide Farben sind gleichzeitig zu sehen, deshalb steht für „Standard“
/// die nächsthellere Fläche der laufenden Farben.
fn theme_card(
    scene: &mut Scene,
    card: UiBox,
    scale: f64,
    line: i64,
    theme: Theme,
    control: Control,
    hover: bool,
) {
    let px = |v: f64| (v * scale).round() as i64;
    if let Some(ink) = control.back(hover) {
        ui::surface(scene, card, scale, CARD_RADIUS, ink);
    }
    let (x, y, w, _) = ui::inset(card, px(CARD_PAD), px(CARD_PAD));
    let ground = match theme {
        Theme::Standard => Ink::HoverBack,
        Theme::Black => Ink::Background,
    };
    let picture = (x, y, w, px(PREVIEW_HEIGHT));
    ui::outlined(
        scene,
        picture,
        scale,
        CARD_RADIUS - CARD_PAD / 2.0,
        ground,
        Ink::Edge,
    );
    // Erfundene Kerzen: Eröffnung, Schluss, Hoch, Tief von 0 (unten) bis 1.
    const BARS: [(f64, f64, f64, f64); 11] = [
        (0.20, 0.34, 0.42, 0.12),
        (0.34, 0.26, 0.40, 0.18),
        (0.26, 0.46, 0.54, 0.22),
        (0.46, 0.60, 0.66, 0.40),
        (0.60, 0.48, 0.68, 0.42),
        (0.48, 0.38, 0.54, 0.28),
        (0.38, 0.56, 0.62, 0.34),
        (0.56, 0.74, 0.82, 0.52),
        (0.74, 0.64, 0.80, 0.56),
        (0.64, 0.82, 0.90, 0.60),
        (0.82, 0.90, 0.98, 0.74),
    ];
    let (_, _, _, h) = picture;
    let top = |v: f64| y + px(6.0) + ((h - px(12.0)) as f64 * (1.0 - v)).round() as i64;
    let wick = px(1.0).max(1);
    let body = 2 * px(3.0) + wick;
    let step = (w - px(24.0)) / BARS.len() as i64;
    let first = x + (w - step * (BARS.len() as i64 - 1) - wick) / 2;
    for (i, (open, close, high, low)) in BARS.into_iter().enumerate() {
        let left = first + i as i64 * step;
        let ink = Ink::LastPrice(if close >= open {
            Direction::Up
        } else {
            Direction::Down
        });
        let (upper, lower) = (top(open.max(close)), top(open.min(close)));
        for (x, y, w, h) in [
            (left, top(high), wick, top(low) - top(high)),
            (left - (body - wick) / 2, upper, body, lower - upper),
        ] {
            scene.overlays.extend(overlay(x, y, w, h.max(wick), ink));
        }
    }
    let text = (x, y + h + px(5.0), w, line);
    ui::text(
        scene,
        text,
        line,
        theme.label(),
        Face::Body,
        control.style(hover),
    );
    // Ohne Platz für Erklärungen endet die Karte nach dem Namen.
    if card.3 >= px(PREVIEW_HEIGHT + 2.0 * CARD_PAD) + 2 * line {
        let (x, y, w, h) = text;
        let style = if control == Control::Selected {
            TextStyle::Normal
        } else {
            TextStyle::Faint
        };
        ui::text(
            scene,
            (x, y + line, w, h),
            line,
            theme.note(),
            Face::Caption,
            style,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Label;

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

    /// Aufschrift, Stand und Treffer aller Schalter.
    fn switches(l: &SettingsLayout) -> Vec<(&'static str, bool, SettingsHit)> {
        l.items
            .iter()
            .filter_map(|item| match item.part {
                Part::Switch { label, on, .. } => Some((label, on, item.hit?)),
                _ => None,
            })
            .collect()
    }

    /// Alle Felder liegen im Menü und im Fenster, keine zwei übereinander.
    fn check_layout(l: &SettingsLayout, (w, h): (u32, u32)) {
        assert!(l.x0 >= 0 && l.x0 + l.width <= i64::from(w));
        assert!(l.y0 >= 0 && l.y0 + l.height <= i64::from(h));
        let hits: Vec<_> = l.items.iter().filter(|i| i.hit.is_some()).collect();
        for (i, item) in hits.iter().enumerate() {
            let (x, y, w, h) = l.at(item.rect);
            assert!(w > 0 && h > 0 && x >= l.x0 && y >= l.y0, "{item:?}");
            assert!(
                x + w <= l.x0 + l.width && y + h <= l.y0 + l.height,
                "{item:?}"
            );
            for (mx, my) in [(x, y), (x + w - 1, y + h - 1), (x + w / 2, y + h / 2)] {
                assert_eq!(l.hit(mx as f64, my as f64), item.hit, "{item:?}");
            }
            for other in &hits[i + 1..] {
                let (ox, oy, ow, oh) = l.at(other.rect);
                assert!(
                    x + w <= ox || ox + ow <= x || y + h <= oy || oy + oh <= y,
                    "{item:?} über {other:?}"
                );
            }
        }
        // Texte enden vor ihrem Schalter bzw. vor der Kante des Menüs.
        let mut scene = Scene::default();
        settings_scene(l, &mut scene);
        for t in scene.all_labels() {
            let right = i64::from(t.left) + i64::from(l.metrics.box_width(&t.text, l.scale));
            assert!(
                i64::from(t.left) >= l.x0
                    && right <= l.x0 + l.width
                    && (t.face != Face::Body
                        || right <= i64::from(t.clip.x0) + i64::from(t.clip.width)),
                "{t:?}"
            );
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn live_mac_can_open_pairing_from_its_own_entry() {
        for (w, h, scale) in [
            (1800, 1500, 1.0),
            (1800, 1500, 1.25),
            (1800, 1500, 2.0),
            (720, 480, 2.0),
            (360, 240, 1.0),
        ] {
            let mut menu = SettingsLayout::new(w, h, scale, METRICS, &Settings::default()).unwrap();
            assert!(
                menu.items
                    .iter()
                    .all(|i| i.hit != Some(SettingsHit::Mobile))
            );
            menu.enable_mobile();
            check_layout(&menu, (w, h));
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
        check_layout(&l, (1200, 700));
        let mut scene = Scene::default();
        settings_scene(&l, &mut scene);
        let want = [
            ("Einstellungen", None),
            ("Farben", None),
            ("Standard", Some(SettingsHit::Theme(Theme::Standard))),
            ("Dunkles Grau", Some(SettingsHit::Theme(Theme::Standard))),
            ("Schwarz", Some(SettingsHit::Theme(Theme::Black))),
            (
                "Für OLED-Bildschirme",
                Some(SettingsHit::Theme(Theme::Black)),
            ),
            ("Chart", None),
            ("Gitterlinien", Some(SettingsHit::Grid(false))),
            (
                "Handelstage trennen",
                Some(SettingsHit::SessionBreaks(true)),
            ),
            (
                "Hoch und Tief von Vortag und Nacht",
                Some(SettingsHit::KeyLevels(true)),
            ),
            ("Handelszeiten", None),
            ("Vor- und Nachbörse", Some(SettingsHit::ExtendedHours(true))),
            (ETH_NOTE, Some(SettingsHit::ExtendedHours(true))),
            ("Wochenendkurse", Some(SettingsHit::Weekend(false))),
            (WEEKEND_NOTE, Some(SettingsHit::Weekend(false))),
            ("Depot und Alarme", None),
            ("Positionen im Chart", Some(SettingsHit::Positions(false))),
            (
                "Ton und Mitteilung bei Alarm",
                Some(SettingsHit::AlertSound(false)),
            ),
        ];
        let texts: Vec<&str> = scene.all_labels().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, want.map(|(text, _)| text));
        for (label, (_, want)) in scene.all_labels().zip(want) {
            let y = f64::from(label.top) + 1.0;
            let x = f64::from(label.left) + 1.0;
            assert_eq!(l.hit(x, y), want, "{}", label.text);
        }
        // Ein Schalter trifft über die ganze Breite.
        let row = f64::from(
            scene
                .all_labels()
                .find(|t| t.text == "Gitterlinien")
                .unwrap()
                .top,
        ) + 1.0;
        for x in [l.x0 as f64 + 0.5, (l.x0 + l.width) as f64 - 0.5] {
            assert_eq!(l.hit(x, row), Some(SettingsHit::Grid(false)));
        }
        assert_eq!(l.hit(l.x0 as f64 - 0.5, row), None, "außerhalb");
        assert!(!l.contains((l.x0 + l.width) as f64, row));
        // Das Schließfeld liegt rechts oben.
        assert_eq!(
            l.hit((l.x0 + l.width - 20) as f64, l.y0 as f64 + 20.0),
            Some(SettingsHit::Close)
        );
    }

    #[test]
    fn every_size_shows_the_state_of_each_setting() {
        let black = Settings {
            theme: Theme::Black,
            weekend: false,
            extended_hours: true,
            grid: false,
            session_breaks: true,
            key_levels: true,
            positions: false,
            alert_sound: false,
            ..Settings::default()
        };
        for (w, h, scale) in [
            (1200, 760, 1.0),
            (2400, 1400, 2.0),
            (1200, 560, 1.0),
            (900, 400, 1.0),
            (760, 260, 1.0),
            (540, 360, 1.5),
            (360, 240, 1.0),
        ] {
            let l = SettingsLayout::new(w, h, scale, METRICS, &black).unwrap();
            check_layout(&l, (w, h));
            // Ein Klick schaltet um; ein ausgeschalteter Schalter ist wieder
            // einschaltbar.
            assert_eq!(
                switches(&l),
                [
                    (GRID_LABEL, false, SettingsHit::Grid(true)),
                    (
                        SESSION_BREAKS_LABEL,
                        true,
                        SettingsHit::SessionBreaks(false)
                    ),
                    (KEY_LEVELS_LABEL, true, SettingsHit::KeyLevels(false)),
                    (
                        EXTENDED_HOURS_LABEL,
                        true,
                        SettingsHit::ExtendedHours(false)
                    ),
                    (WEEKEND_LABEL, false, SettingsHit::Weekend(true)),
                    (POSITIONS_LABEL, false, SettingsHit::Positions(true)),
                    (ALERT_SOUND_LABEL, false, SettingsHit::AlertSound(true)),
                ]
            );
            let themes: Vec<(Theme, bool)> = l
                .items
                .iter()
                .filter_map(|i| match i.part {
                    Part::Theme { theme, chosen, .. } => Some((theme, chosen)),
                    _ => None,
                })
                .collect();
            assert_eq!(themes, [(Theme::Standard, false), (Theme::Black, true)]);
            // Genau die gewählte Farbe und nichts sonst trägt die Auswahl.
            let mut scene = Scene::default();
            settings_scene(&l, &mut scene);
            let picked = |ink: Ink| {
                scene.layers[0]
                    .overlays
                    .iter()
                    .filter(|o| o.ink == ink)
                    .count()
            };
            assert_eq!(picked(Ink::ActiveCell), 1);
            assert_eq!(picked(Ink::Accent), 3, "drei Schalter an");
        }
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
        let s = Settings::default();
        let l = SettingsLayout::new(1200, 700, 1.0, METRICS, &s).unwrap();
        let (w, h) = (l.width as u32, l.height as u32);
        assert_eq!(
            SettingsLayout::new(w, h, 1.0, METRICS, &s).unwrap().height,
            l.height
        );
        // Knapper wird das Menü kleiner statt abgeschnitten.
        for (w, h) in [(w - 1, h), (w, h - 1)] {
            let less = SettingsLayout::new(w, h, 1.0, METRICS, &s).unwrap();
            assert!(less.height < l.height);
            check_layout(&less, (w, h));
        }
        assert!(SettingsLayout::new(280, 700, 1.0, METRICS, &s).is_none());
        // Zu niedrig selbst für die knappste Fassung → kein Menü.
        assert!(SettingsLayout::new(w, 80, 1.0, METRICS, &s).is_none());
        // Das kleinste Fenster (360 × 240 logisch) und niedrige einzeilige
        // Raster (z. B. 210 px und 193 px bei 16-px-Schrift) zeigen das Menü
        // vollständig bedienbar.
        assert!(SettingsLayout::new(360, 240, 1.0, METRICS, &s).is_some());
        let tall_font = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        for h_short in [210, 193] {
            let m = SettingsLayout::new(360, h_short, 1.0, tall_font, &s)
                .expect("Einstellungen müssen in niedrigen Rastern kompakt passen");
            check_layout(&m, (360, h_short));
            assert_eq!(switches(&m).len(), 7);
        }
    }
}
