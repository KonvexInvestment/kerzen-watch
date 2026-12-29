//! Einheitliche Kopfleiste oben über das ganze Fenster. Links steht, was der
//! Chart zeigt: Symbol, Kerzengröße (im Raster mit „Für alle Charts“) und
//! Vor- und Nachbörse. Rechts steht, wie er es zeigt: Darstellung,
//! Indikatoren und Raster, dann Watchlist und Einstellungen.
//!
//! ```text
//! ┌────────────────────────────────────────────────────────────────────────────┐
//! │ [⌕ SPY]  1m 5m … 1W │ Vor- und Nachbörse    Kerzen ⌄  Indikatoren  2×2 ⌄ │ ▤ ≡ │
//! └────────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Nur das Suchfeld hat im Ruhezustand einen Rahmen. Gewähltes und Offenes
//! trägt überall dieselbe graue Fläche ([`Control::Selected`]). Wird das
//! Fenster schmaler, weichen erst Beschriftungen, dann Felder ([`STAGES`]).
//!
//! Ergänzend enthält dieses Modul zwei aufklappbare Menüs direkt unter der
//! Kopfleiste:
//! - [`LayoutPopoverLayout`]: grafische Raster-Vorwahlen (`1×1`, `2×1`, `1×2`,
//!   `2×2`, `3×2`, `3×3`, `4×3`, `4×4`) mit Mini-Raster-Symbolen.
//! - [`SearchDropdownLayout`]: Suchergebnisse direkt unter dem Symbolfeld,
//!   klickbar mit Maus und wählbar per ↑/↓ + Enter.

use std::borrow::Cow;

use crate::bar::BarSize;
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::chart_style::ChartStyle;
use crate::geometry::{DrawingColor, Face, Ink, Label, Overlay, Scene, Stroke, TextStyle};
use crate::indicator_menu::INDICATORS_LABEL;
use crate::nav::normalize_scale;
use crate::raster::Grid;
use crate::text::TextMetrics;
use crate::toolbar::SYNC_LABEL;
use crate::ui::{self, Control};
use crate::view::PlotRect;

/// Vertikaler Innenabstand der Kopfleiste in logischen Pixeln (44 px bei 16 px
/// Zeilenhöhe, dazu die Haarlinie).
const BAR_PAD_Y_LOGICAL: f64 = 14.0;
/// Abstand der Schaltflächen vom Rand der Leiste, logisch.
const BUTTON_MARGIN_LOGICAL: f64 = 6.0;
/// Abstand eines Menüs von seiner Schaltfläche, logisch: knapp unter der
/// Haarlinie der Leiste.
pub(crate) const POPOVER_GAP_LOGICAL: f64 = 10.0;
/// Mindestbreite des Symbolfelds in Zeichen; „Symbol suchen“ passt hinein.
const SYMBOL_MIN_CHARS: usize = 12;
/// Dasselbe in engen Leisten: Der Platz gehört dort den Kerzengrößen.
const SYMBOL_TIGHT_CHARS: usize = 8;
/// Höchstbreite des Symbolfelds in Zeichen: Ein längerer Name (etwa eine
/// Formel) endet mit `…`. Die Breite folgt nur dem Namen des Charts, nicht
/// dem getippten Text, damit die Kerzengrößen daneben beim Klick ins Feld
/// und beim Tippen nicht springen (Bildprüfung Formeln).
const SYMBOL_MAX_CHARS: usize = 18;
/// Breite des Symbolfelds in Zeichen, bis zu der es zugunsten der aktiven
/// Kerzengröße schrumpft.
const SYMBOL_SHORT_CHARS: usize = 5;

/// Layout-Vorwahlen im grafischen Popover (inkl. `1×2` für gestapelte Charts).
pub const LAYOUT_PRESETS: [Grid; 8] = [
    Grid { cols: 1, rows: 1 },
    Grid { cols: 2, rows: 1 },
    Grid { cols: 1, rows: 2 },
    Grid { cols: 2, rows: 2 },
    Grid { cols: 3, rows: 2 },
    Grid { cols: 3, rows: 3 },
    Grid { cols: 4, rows: 3 },
    Grid { cols: 4, rows: 4 },
];

/// Rechteck `(x, y, w, h)` in physischen Pixeln für Verankerungen und Tooltips.
pub type UiBox = (i64, i64, i64, i64);

/// Bedienhinweis unter den Treffern der Suche.
pub const SEARCH_KEYS: &str = "↑ ↓ wählen, Enter öffnet, Esc schließt";
/// Hilfe im leeren Suchfeld: je Zeile ein Beispiel und, nach zwei
/// Leerzeichen, was es bewirkt.
pub const SEARCH_HELP: &str = "SPY  Symbol oder Firmenname\n\
     5 oder 1h  Kerzengröße\n\
     2x2  Raster\n\
     SPY/QQQ  Formel\n\
     /sma 50  Indikator\n\
     #Ideen  Gruppe der Watchlist";

/// Kurze Aufschrift des Schalters für Vor- und Nachbörse in schmalen
/// Fenstern.
pub const ETH_LABEL: &str = "ETH";
/// Kurze Aufschrift des Schalters der fortlaufenden Futures-Reihe; an der
/// Stelle von [`ETH_LABEL`].
pub const CONTINUOUS_LABEL: &str = "fortl.";

/// Synchronisations-Schalter im Layout-Popover für Raster mit mehreren Zellen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridSync {
    /// Gleiche Kerzengröße für alle Zellen (`alle`).
    pub size: bool,
    /// Gleiches Symbol für alle Zellen (Multi-Timeframe).
    pub symbol: bool,
    /// Zeitbasiertes Fadenkreuz über alle Zellen.
    pub crosshair: bool,
}

/// Treffer in der Kopfleiste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TopBarHit {
    SymbolSearch,
    BarSize(BarSize),
    /// Vor- und Nachbörse (ETH) bei US-Aktien/ETFs (1m–4h) umschalten.
    ExtendedHours,
    /// Fortlaufende Reihe der Futures-Wurzel der aktiven Zelle umschalten
    /// ([`TopBarState::continuous`]); an der Stelle von ETH.
    Continuous,
    LayoutToggle,
    SyncToggle,
    ToggleList,
    Settings,
    /// Menü „Indikatoren“ ([`crate::indicator_menu`]).
    Indicators,
    /// Menü der Darstellung ([`crate::chart_style_menu`]).
    ChartStyle,
}

/// Zustand der Kopfleiste für Layout und Zeichnen.
#[derive(Debug, Clone)]
pub struct TopBarState<'a> {
    /// Name des aktiven Symbols (z. B. `SPY`, `ESZ6`).
    pub symbol: &'a str,
    /// Laufender Suchtext, wenn das Symbolfeld aktiv ist (`Some("")` = per
    /// Klick geöffnet, noch leer).
    pub search_text: Option<&'a str>,
    pub search_invalid: bool,
    pub bar_size: Option<BarSize>,
    pub grid: Grid,
    pub layout_open: bool,
    pub same_size: bool,
    pub list_open: bool,
    pub settings_open: bool,
    /// Menü „Indikatoren“ offen.
    pub indicators_open: bool,
    /// Vor- und Nachbörse (ETH) für Aktien/ETFs aktiv.
    pub extended_hours: bool,
    /// Schalter „fortl.“ der aktiven Zelle: `Some(an)` bei einem Chart einer
    /// Futures-Wurzel ohne Monat (nicht `#conId`, nicht mit `--record`);
    /// er steht dann statt ETH in der Leiste. `None`: kein Schalter.
    pub continuous: Option<bool>,
    /// Live-Fenster mit Wechselmöglichkeit (`false` bei Testdatei/künstlich).
    pub can_switch: bool,
    /// Darstellung der aktiven Zelle; ihr Name steht auf dem Feld.
    pub chart_style: ChartStyle,
    /// Menü der Darstellung offen.
    pub chart_style_open: bool,
}

/// Wie viel ein Feld der Leiste zeigt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    /// Volle Beschriftung, wo vorhanden mit Symbol davor.
    Text,
    /// Nur das Symbol oder die kurze Aufschrift.
    Short,
    Off,
}

/// Eine Stufe der Leiste von voll bis knapp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stage {
    /// Engere Abstände; das Symbolfeld darf auf [`SYMBOL_SHORT_CHARS`]
    /// schrumpfen.
    compact: bool,
    /// Alle Kerzengrößen passen; sonst mindestens die aktive.
    all_sizes: bool,
    sync: Show,
    /// Vor- und Nachbörse oder die fortlaufende Reihe.
    session: Show,
    style: Show,
    indicators: Show,
    grid: Show,
    list: Show,
}

/// Es gilt die erste Stufe, die ins Fenster passt. Erst weichen
/// Beschriftungen, dann Kerzengrößen, dann ganze Felder: Vor- und Nachbörse,
/// die Darstellung und zuletzt „Für alle Charts“ (steht auch im
/// Raster-Menü).
const STAGES: [Stage; 12] = {
    use Show::{Off, Short, Text};
    const fn stage(compact: bool, all_sizes: bool, show: [Show; 6]) -> Stage {
        let [sync, session, style, indicators, grid, list] = show;
        Stage {
            compact,
            all_sizes,
            sync,
            session,
            style,
            indicators,
            grid,
            list,
        }
    }
    [
        stage(false, true, [Text, Text, Text, Text, Text, Text]),
        stage(false, true, [Text, Text, Text, Text, Text, Short]),
        stage(false, true, [Short, Text, Text, Text, Text, Short]),
        stage(false, true, [Short, Short, Text, Text, Text, Short]),
        stage(false, true, [Short, Short, Short, Text, Text, Short]),
        stage(true, true, [Short, Short, Short, Text, Text, Short]),
        stage(true, true, [Short, Short, Short, Short, Text, Short]),
        stage(true, false, [Short, Short, Short, Short, Text, Short]),
        stage(true, false, [Short, Short, Short, Short, Short, Short]),
        stage(true, false, [Short, Off, Short, Short, Short, Short]),
        stage(true, false, [Short, Off, Off, Short, Short, Short]),
        stage(true, false, [Off, Off, Off, Short, Short, Short]),
    ]
};

/// Inhalt eines Felds: Symbol, Text und Pfeil in fester Folge.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Content {
    icon: bool,
    text: Cow<'static, str>,
    /// Pfeil eines Menüs, das unter dem Feld aufklappt.
    arrow: bool,
}

const ICON_LOGICAL: f64 = 16.0;
const ICON_GAP_LOGICAL: f64 = 7.0;
const ARROW_LOGICAL: f64 = 8.0;
const ARROW_GAP_LOGICAL: f64 = 6.0;

impl Content {
    fn text_only(text: &'static str) -> Content {
        Content {
            icon: false,
            text: text.into(),
            arrow: false,
        }
    }

    /// Breite in physischen Pixeln ohne Innenabstand.
    fn width(&self, metrics: TextMetrics, scale: f64) -> i64 {
        let px = |n: f64| (n * scale).round() as i64;
        let mut w = 0;
        if self.icon {
            w += px(ICON_LOGICAL);
        }
        if !self.text.is_empty() {
            w += if self.icon { px(ICON_GAP_LOGICAL) } else { 0 };
            w += ui_width(&self.text, Face::Button, metrics, scale);
        }
        if self.arrow {
            w += px(ARROW_GAP_LOGICAL) + px(ARROW_LOGICAL);
        }
        w
    }
}

impl Stage {
    fn content(&self, hit: TopBarHit, state: &TopBarState<'_>) -> Content {
        let pick = |show: Show, long: &'static str, short: &'static str| {
            if show == Show::Text { long } else { short }
        };
        let menu = |show: Show, text: Cow<'static, str>, arrow: bool| Content {
            icon: true,
            text: if show == Show::Text { text } else { "".into() },
            arrow: arrow && show == Show::Text,
        };
        match hit {
            TopBarHit::SymbolSearch => Content::text_only(""),
            TopBarHit::BarSize(size) => Content::text_only(size.label()),
            TopBarHit::SyncToggle => {
                Content::text_only(pick(self.sync, "Für alle Charts", SYNC_LABEL))
            }
            TopBarHit::ExtendedHours => {
                Content::text_only(pick(self.session, "Vor- und Nachbörse", ETH_LABEL))
            }
            TopBarHit::Continuous => {
                Content::text_only(pick(self.session, "Fortlaufend", CONTINUOUS_LABEL))
            }
            TopBarHit::ChartStyle => menu(self.style, state.chart_style.label().into(), true),
            // Öffnet die Bibliothek mitten im Fenster, daher ohne Pfeil.
            TopBarHit::Indicators => menu(self.indicators, INDICATORS_LABEL.into(), false),
            TopBarHit::LayoutToggle => menu(self.grid, state.grid.label().into(), true),
            TopBarHit::ToggleList => menu(self.list, "Watchlist".into(), false),
            TopBarHit::Settings => menu(Show::Short, "".into(), false),
        }
    }
}

/// Breite eines Texts in der Schrift der Oberfläche, in physischen Pixeln.
///
/// Inter ist proportional; damit Symbol, Text und Pfeil gleiche Abstände
/// haben und Spalten zu ihrem Inhalt passen, rechnet der Kern mit den
/// Vorschüben der mitgelieferten Schrift (Hundertstel Geviert, halbfett).
/// Unterschneidung bleibt außen vor; das Ergebnis liegt dadurch höchstens
/// wenige Prozent über der geformten Breite.
pub(crate) fn ui_width(text: &str, face: Face, metrics: TextMetrics, scale: f64) -> i64 {
    let size = match face {
        Face::Mono => return i64::from(metrics.box_width(text, scale)),
        // Fett läuft etwas breiter.
        Face::Title => 15.0 * 1.02,
        Face::Body | Face::Button => 13.0,
        Face::Caption => 11.5,
        Face::Tool => 10.5,
    };
    let hundredths: u32 = text.chars().map(advance).sum();
    (f64::from(hundredths) / 100.0 * size * scale).ceil() as i64
}

fn advance(c: char) -> u32 {
    match c {
        ' ' => 25,
        'i' | 'j' | 'l' => 26,
        'I' => 28,
        '!' | '\'' | ',' | '.' | ':' | ';' | '·' => 33,
        'f' | 't' | '|' => 36,
        '(' | ')' | '/' | '[' | ']' => 38,
        'r' | '1' => 42,
        '-' | '_' | '–' => 50,
        '"' | '*' | '?' | 's' => 55,
        'a' | 'c' | 'k' | 'x' | 'z' | 'ä' | 'L' | 'J' => 58,
        'e' | 'v' | 'y' | 'é' | 'F' | '7' => 59,
        'h' | 'n' | 'o' | 'u' | 'ö' | 'ü' | 'E' | '5' => 61,
        'b' | 'd' | 'g' | 'p' | 'q' | '2' => 63,
        'ß' | '#' | '3' | '6' | '8' | '9' => 64,
        '$' | 'B' | 'P' | 'R' | 'S' | 'T' | 'Z' | '&' | '0' => 66,
        '4' | '+' | '=' | '<' | '>' | '×' | '±' => 67,
        'D' | 'K' | 'X' | 'Y' => 72,
        'A' | 'C' | 'G' | 'H' | 'U' | 'V' | 'Ä' | 'Ü' => 75,
        'N' | 'O' | 'Q' | 'Ö' => 77,
        'w' => 84,
        '↑' | '↓' => 88,
        'm' => 90,
        'M' => 92,
        '%' | '@' | '…' | '⌘' => 100,
        'W' => 104,
        _ => 70,
    }
}

/// Lage der Kopfleiste in physischen Pixeln.
#[derive(Debug, Clone, PartialEq)]
pub struct TopBarLayout {
    pub width: i64,
    pub height: i64,
    pub scale: f64,
    metrics: TextMetrics,
    pad_x: i64,
    stage: Stage,
    /// Rechteck des Symbol-/Suchfelds `(x, y, w, h)` für die Verankerung der
    /// Suchliste darunter.
    pub symbol_box: (i64, i64, i64, i64),
    /// Rechteck des Layout-Schalters `(x, y, w, h)` für das Layout-Popover.
    pub layout_box: Option<(i64, i64, i64, i64)>,
    /// Rechteck des Felds „Indikatoren“ für dessen Menü.
    pub indicators_box: Option<UiBox>,
    /// Rechteck des Felds der Darstellung für dessen Menü.
    pub chart_style_box: Option<UiBox>,
    /// Das Feld der Darstellung ist schmal und zeigt nur ihr Symbol.
    pub chart_style_short: bool,
    /// Alle klickbaren Felder `(x, y, w, h, hit)`.
    fields: Vec<(i64, i64, i64, i64, TopBarHit)>,
    /// x-Koordinaten der senkrechten Trennstriche.
    dividers: Vec<i64>,
}

/// Höhe der Kopfleiste in logischen Pixeln.
pub fn topbar_height_logical(metrics: TextMetrics) -> f64 {
    metrics.line_height + 2.0 * BAR_PAD_Y_LOGICAL + 1.0
}

/// Breiten und Abstände einer Stufe in physischen Pixeln.
struct Measure<'a> {
    stage: Stage,
    state: &'a TopBarState<'a>,
    metrics: TextMetrics,
    scale: f64,
}

impl Measure<'_> {
    fn px(&self, n: f64) -> i64 {
        (n * self.scale).round() as i64
    }

    /// Abstand zwischen Feldern einer Gruppe.
    fn gap(&self) -> i64 {
        self.px(2.0).max(1)
    }

    /// Abstand zwischen Gruppen; ein Trennstrich steht in der Mitte.
    fn group_gap(&self) -> i64 {
        self.px(if self.stage.compact { 8.0 } else { 16.0 }).max(4)
    }

    fn field(&self, hit: TopBarHit) -> i64 {
        let content = self.stage.content(hit, self.state);
        if content.icon && content.text.is_empty() {
            return self
                .px(if self.stage.compact { 30.0 } else { 34.0 })
                .max(20);
        }
        let pad = match (hit, self.stage.compact) {
            (_, true) => 6.0,
            (TopBarHit::BarSize(_), false) => 9.0,
            _ => 10.0,
        };
        content.width(self.metrics, self.scale) + 2 * self.px(pad)
    }

    /// Breite der Darstellung mit dem längsten Namen: Danach richtet sich
    /// die Stufe, damit die Leiste beim Wechsel der Darstellung nicht springt.
    fn widest_style(&self) -> i64 {
        ChartStyle::ALL
            .into_iter()
            .map(|chart_style| {
                Measure {
                    state: &TopBarState {
                        chart_style,
                        ..self.state.clone()
                    },
                    ..*self
                }
                .field(TopBarHit::ChartStyle)
            })
            .max()
            .unwrap_or(0)
    }

    fn sizes(&self) -> i64 {
        let all = BarSize::ALL
            .iter()
            .map(|&s| self.field(TopBarHit::BarSize(s)) + self.gap())
            .sum::<i64>()
            - self.gap();
        match self.state.bar_size {
            Some(size) if !self.stage.all_sizes || !self.state.can_switch => {
                self.field(TopBarHit::BarSize(size))
            }
            None if !self.stage.all_sizes || !self.state.can_switch => 0,
            _ => all,
        }
    }

    fn session_hit(&self) -> TopBarHit {
        match self.state.continuous {
            Some(_) => TopBarHit::Continuous,
            None => TopBarHit::ExtendedHours,
        }
    }

    fn has_sync(&self) -> bool {
        self.state.can_switch && self.state.grid.count() > 1 && self.stage.sync != Show::Off
    }

    fn has_session(&self) -> bool {
        self.state.can_switch && self.stage.session != Show::Off
    }

    /// Platz für „Für alle Charts“ und Vor- und Nachbörse hinter den
    /// Kerzengrößen, mit den Abständen davor.
    fn extras(&self) -> i64 {
        let mut w = 0;
        if self.has_sync() {
            w += self.gap() + self.field(TopBarHit::SyncToggle);
        }
        if self.has_session() {
            w += self.group_gap() + self.field(self.session_hit());
        }
        w
    }

    /// Breite der rechten Gruppe samt Abstand zur linken.
    fn right(&self) -> i64 {
        let mut w = self.field(TopBarHit::Settings);
        if self.state.can_switch {
            w += self.gap() + self.field(TopBarHit::ToggleList);
            w += self.group_gap() + self.field(TopBarHit::LayoutToggle) + self.gap();
        } else {
            w += self.group_gap();
        }
        w += self.field(TopBarHit::Indicators);
        if self.stage.style != Show::Off {
            w += self.gap() + self.widest_style();
        }
        w + self.group_gap()
    }
}

impl TopBarLayout {
    /// Baut die Kopfleiste über die volle Fensterbreite; `None`, wenn das
    /// Fenster zu niedrig ist.
    pub fn new(
        width: u32,
        height: u32,
        scale: f64,
        metrics: TextMetrics,
        state: &TopBarState<'_>,
    ) -> Option<TopBarLayout> {
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (BAR_PAD_Y_LOGICAL * scale).round() as i64;
        let sep = scale.round().max(1.0) as i64;
        let bar_h = i64::from(metrics.box_height(scale)) + 2 * pad_y + sep;
        let (ww, wh) = (i64::from(width), i64::from(height));
        if ww <= 0 || wh < bar_h * 2 {
            return None;
        }
        let btn_y = (BUTTON_MARGIN_LOGICAL * scale).round().max(2.0) as i64;
        let btn_h = (bar_h - sep - 2 * btn_y).max(1);

        // Breite des Symbolfelds bei `n` Zeichen.
        let symbol_w = |stage: &Stage, n: usize| {
            let chars = (n as f64 * metrics.advance * scale).ceil() as i64;
            2 * pad_x + search_icon_w(stage, scale) + chars
        };
        let measure = |stage: Stage| Measure {
            stage,
            state,
            metrics,
            scale,
        };
        // Die Wahl hängt weder vom getippten Text noch vom Namen des Charts
        // ab, damit die Leiste beim Tippen und beim Wechsel nicht springt.
        let fits = |stage: &Stage| {
            let m = measure(*stage);
            let chars = if stage.compact {
                SYMBOL_SHORT_CHARS
            } else {
                SYMBOL_MIN_CHARS
            };
            let left = pad_x + symbol_w(stage, chars) + m.group_gap() + m.sizes() + m.extras();
            left + m.right() + pad_x <= ww
        };
        let stage = STAGES
            .into_iter()
            .find(fits)
            .unwrap_or(STAGES[STAGES.len() - 1]);
        let m = measure(stage);
        let (gap, group_gap) = (m.gap(), m.group_gap());

        let mut fields = Vec::with_capacity(16);
        let mut dividers = Vec::with_capacity(2);

        // --- Rechte Gruppe (von rechts nach links verankert) ---
        let mut right_edge = ww - pad_x;
        let mut place = |hit: TopBarHit, right: &mut i64| -> Option<UiBox> {
            let w = m.field(hit);
            let x = *right - w;
            (x > pad_x).then(|| {
                fields.push((x, btn_y, w, btn_h, hit));
                *right = x - gap;
                (x, btn_y, w, btn_h)
            })
        };
        // Einstellungen (immer da).
        place(TopBarHit::Settings, &mut right_edge);
        let mut layout_box = None;
        if state.can_switch {
            if place(TopBarHit::ToggleList, &mut right_edge).is_some() {
                right_edge += gap - group_gap;
                dividers.push(right_edge + group_gap / 2);
            }
            layout_box = place(TopBarHit::LayoutToggle, &mut right_edge);
        } else {
            right_edge += gap - group_gap;
        }
        // Indikatoren (auch bei Testdatei und künstlicher Reihe), links
        // daneben die Darstellung.
        let indicators_box = place(TopBarHit::Indicators, &mut right_edge);
        let mut chart_style_box = None;
        if stage.style != Show::Off && indicators_box.is_some() {
            let slot = right_edge - m.widest_style();
            chart_style_box = place(TopBarHit::ChartStyle, &mut right_edge);
            if chart_style_box.is_some() {
                right_edge = slot - gap;
            }
        }
        right_edge += gap - group_gap;

        // --- Linke Gruppe (Symbolfeld, dann Kerzengrößen) ---
        // Das Feld schrumpft bis auf `SYMBOL_SHORT_CHARS`, damit die aktive
        // Kerzengröße daneben passt; längere Texte werden gekürzt.
        let mut left = pad_x;
        let room = (right_edge - left).max(0);
        let min_chars = if stage.compact {
            SYMBOL_TIGHT_CHARS
        } else {
            SYMBOL_MIN_CHARS
        };
        let chars = state
            .symbol
            .chars()
            .count()
            .clamp(min_chars, SYMBOL_MAX_CHARS);
        let extras = m.extras();
        let sym_w = symbol_w(&stage, chars)
            .min((room - group_gap - m.sizes() - extras).max(symbol_w(&stage, SYMBOL_SHORT_CHARS)))
            .min(room);
        let symbol_box = (left, btn_y, sym_w, btn_h);
        if sym_w > 0 && state.can_switch {
            fields.push((left, btn_y, sym_w, btn_h, TopBarHit::SymbolSearch));
        }
        left += sym_w + group_gap;

        if state.can_switch {
            // Passen nicht alle Größen, bleibt die aktive immer sichtbar:
            // Für sie wird Platz freigehalten, bis sie steht; Größen davor,
            // die nur ohne diesen Platz passten, fallen weg.
            let active = state.bar_size;
            let field_w = |size: BarSize| m.field(TopBarHit::BarSize(size));
            // Ohne Platz für die Schalter dahinter fehlen sie.
            let extras = if left + active.map_or(0, field_w) + extras <= right_edge {
                extras
            } else {
                0
            };
            let limit = right_edge - extras;
            let mut placed = false;
            let mut active_placed = false;
            for &size in &BarSize::ALL {
                let fw = field_w(size);
                let is_active = Some(size) == active;
                let reserve = match active {
                    Some(a) if !active_placed && !is_active => field_w(a) + gap,
                    _ => 0,
                };
                if left + fw + reserve > limit {
                    if is_active || active_placed || active.is_none() {
                        break;
                    }
                    continue;
                }
                fields.push((left, btn_y, fw, btn_h, TopBarHit::BarSize(size)));
                left += fw + gap;
                placed = true;
                active_placed |= is_active;
            }
            if placed && extras > 0 {
                if m.has_sync() {
                    let w = m.field(TopBarHit::SyncToggle);
                    fields.push((left, btn_y, w, btn_h, TopBarHit::SyncToggle));
                    left += w + gap;
                }
                if m.has_session() {
                    left += group_gap - gap;
                    dividers.push(left - group_gap / 2);
                    let hit = m.session_hit();
                    fields.push((left, btn_y, m.field(hit), btn_h, hit));
                }
            }
        } else if let Some(size) = state.bar_size {
            let hit = TopBarHit::BarSize(size);
            let fw = m.field(hit);
            if left + fw <= right_edge {
                fields.push((left, btn_y, fw, btn_h, hit));
            }
        }

        Some(TopBarLayout {
            width: ww,
            height: bar_h,
            scale,
            metrics,
            pad_x,
            stage,
            symbol_box,
            layout_box,
            indicators_box,
            chart_style_box,
            chart_style_short: chart_style_box.is_some() && stage.style == Show::Short,
            fields,
            dividers,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (0.0..self.width as f64).contains(&x) && (0.0..self.height as f64).contains(&y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<TopBarHit> {
        self.fields
            .iter()
            .find(|&&(fx, fy, fw, fh, _)| {
                (fx as f64..(fx + fw) as f64).contains(&x)
                    && (fy as f64..(fy + fh) as f64).contains(&y)
            })
            .map(|&(.., hit)| hit)
    }

    /// Rechteck `(x, y, w, h)` und Tooltip-Text für ein Schaltfeld.
    pub fn tooltip_at(
        &self,
        x: f64,
        y: f64,
        state: &TopBarState<'_>,
    ) -> Option<(UiBox, &'static str)> {
        let &(fx, fy, fw, fh, hit) = self.fields.iter().find(|&&(fx, fy, fw, fh, _)| {
            (fx as f64..(fx + fw) as f64).contains(&x) && (fy as f64..(fy + fh) as f64).contains(&y)
        })?;
        let mac = cfg!(target_os = "macos");
        let text = match hit {
            TopBarHit::SymbolSearch => "Symbol suchen oder einfach tippen",
            TopBarHit::BarSize(size) if state.can_switch => match size {
                BarSize::M1 => "1 Minute pro Kerze",
                BarSize::M5 => "5 Minuten pro Kerze",
                BarSize::M15 => "15 Minuten pro Kerze",
                BarSize::M30 => "30 Minuten pro Kerze",
                BarSize::H1 => "1 Stunde pro Kerze",
                BarSize::H4 => "4 Stunden pro Kerze",
                BarSize::D1 => "1 Tag pro Kerze",
                BarSize::W1 => "1 Woche pro Kerze",
            },
            TopBarHit::BarSize(_) => return None,
            TopBarHit::ExtendedHours => {
                if state.extended_hours {
                    "Vor- und Nachbörse (ETH) bei US-Aktien ausblenden"
                } else {
                    "Vor- und Nachbörse (ETH) bei US-Aktien zeigen"
                }
            }
            TopBarHit::Continuous => {
                if state.continuous == Some(true) {
                    "Fortlaufende Reihe: Klick zeigt nur den aktuellen Kontrakt"
                } else {
                    "Nur der aktuelle Kontrakt: Klick zeigt die fortlaufende Reihe"
                }
            }
            TopBarHit::LayoutToggle => "Raster: mehrere Charts im Fenster",
            TopBarHit::SyncToggle => {
                if state.same_size {
                    "Kerzengröße gilt für alle Charts im Fenster"
                } else {
                    "Kerzengröße nur für den aktiven Chart: Klick gilt für alle"
                }
            }
            TopBarHit::ToggleList => match (state.list_open, mac) {
                (true, true) => "Watchlist ausblenden (Befehl + L)",
                (true, false) => "Watchlist ausblenden (Strg + L)",
                (false, true) => "Watchlist einblenden (Befehl + L)",
                (false, false) => "Watchlist einblenden (Strg + L)",
            },
            TopBarHit::Settings if mac => "Einstellungen (Befehl + Komma)",
            TopBarHit::Settings => "Einstellungen (Strg + Komma)",
            TopBarHit::Indicators if mac => "Indikatorenbibliothek (Befehl + I)",
            TopBarHit::Indicators => "Indikatorenbibliothek (Strg + I)",
            TopBarHit::ChartStyle => match state.chart_style {
                ChartStyle::Candles => "Darstellung: Kerzen",
                ChartStyle::Bars => "Darstellung: Balken",
                ChartStyle::Line => "Darstellung: Linie",
                ChartStyle::Area => "Darstellung: Fläche",
                ChartStyle::HeikinAshi => "Darstellung: Heikin-Ashi",
            },
        };
        Some(((fx, fy, fw, fh), text))
    }
}

/// Ende von `text`, das in `room` physische Pixel passt: ganz, wenn es
/// passt, sonst `…` und so viele Zeichen vom Ende wie möglich; ohne Platz
/// für `…` nur das letzte Zeichen.
fn tail_fit(text: &str, room: i64, metrics: TextMetrics, scale: f64) -> String {
    let fits = |t: &str| i64::from(metrics.box_width(t, scale)) <= room;
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len())
        .map(|skip| {
            std::iter::once('…')
                .chain(chars[skip..].iter().copied())
                .collect::<String>()
        })
        .find(|t| fits(t))
        .unwrap_or_else(|| chars.last().map(char::to_string).unwrap_or_default())
}

pub(crate) fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        radius: 0,
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

pub(crate) fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

pub(crate) fn label(
    text: &str,
    left: i64,
    top: i64,
    style: TextStyle,
    clip: PlotRect,
) -> Option<Label> {
    (!text.is_empty()).then_some(())?;
    Some(Label {
        face: Default::default(),
        text: text.to_owned(),
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn push_ui_line(
    scene: &mut Scene,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    width: f32,
    ink: Ink,
    clip: PlotRect,
) {
    scene.ui_strokes.push(Stroke {
        x0: x0 as f32,
        y0: y0 as f32,
        x1: x1 as f32,
        y1: y1 as f32,
        width,
        dash: 0.0,
        gap: 0.0,
        ink,
        alpha: 255,
        clip,
    });
}

/// Platz der Lupe im Symbolfeld, physisch.
fn search_icon_w(stage: &Stage, scale: f64) -> i64 {
    (if stage.compact { 20.0 } else { 22.0 } * scale).round() as i64
}

/// Zeichnet die Kopfleiste in dieselben Felder, gegen die auch die Maus prüft.
pub fn topbar_scene(
    l: &TopBarLayout,
    state: &TopBarState<'_>,
    hover: Option<TopBarHit>,
    scene: &mut Scene,
) {
    let s = l.scale;
    let px = |n: f64| (n * s).round() as i64;
    let sep = px(1.0).max(1);
    let line = i64::from(l.metrics.box_height(s));
    scene
        .overlays
        .extend(overlay(0, 0, l.width, l.height, Ink::PanelBack));
    scene
        .overlays
        .extend(overlay(0, l.height - sep, l.width, sep, Ink::Axis));
    for &dx in &l.dividers {
        let h = px(16.0);
        scene
            .overlays
            .extend(overlay(dx, (l.height - sep - h) / 2, sep, h, Ink::Edge));
    }
    symbol_field(l, state, hover, scene);

    for &(x, y, w, h, hit) in &l.fields {
        let selected = match hit {
            TopBarHit::SymbolSearch => continue,
            TopBarHit::BarSize(size) => state.bar_size == Some(size),
            TopBarHit::Continuous => state.continuous == Some(true),
            TopBarHit::ExtendedHours => state.extended_hours,
            TopBarHit::SyncToggle => state.same_size,
            TopBarHit::Indicators => state.indicators_open,
            TopBarHit::ChartStyle => state.chart_style_open,
            TopBarHit::LayoutToggle => state.layout_open,
            TopBarHit::ToggleList => state.list_open,
            TopBarHit::Settings => state.settings_open,
        };
        let hovered = hover == Some(hit);
        let control = Control::choice(selected);
        if let Some(back) = control.back(hovered) {
            ui::surface(scene, (x, y, w, h), s, ui::CONTROL_RADIUS, back);
        }
        let ink = if selected || hovered {
            ICON_STRONG
        } else {
            Ink::Icon
        };
        let clip = area(x, y, w, h);
        let content = l.stage.content(hit, state);
        let mut cx = x + (w - content.width(l.metrics, s)) / 2;
        let cy = (y + h / 2) as f64;
        if content.icon {
            let at = (cx as f64 + ICON_LOGICAL * 0.5 * s, cy);
            field_icon(scene, hit, state, at, s, ink, clip);
            cx += px(ICON_LOGICAL + ICON_GAP_LOGICAL);
        }
        if !content.text.is_empty() {
            let text_w = ui_width(&content.text, Face::Button, l.metrics, s);
            // Ein Pixel Luft je Seite: Der Text steht mittig darin.
            ui::text(
                scene,
                (cx - 1, y, text_w + 2, h),
                line,
                &content.text,
                Face::Button,
                control.style(hovered),
            );
            cx += text_w;
        }
        if content.arrow {
            let mid = (cx + px(ARROW_GAP_LOGICAL)) as f64 + ARROW_LOGICAL * 0.5 * s;
            let sign = if selected { -1.0 } else { 1.0 };
            for dx in [-3.0, 3.0] {
                push_ui_line(
                    scene,
                    mid + dx * s,
                    cy - sign * 1.0 * s,
                    mid,
                    cy + sign * 2.0 * s,
                    (1.4 * s) as f32,
                    ink,
                    clip,
                );
            }
        }
    }
}

/// Helle Symbole: gewählt oder überfahren.
const ICON_STRONG: Ink = Ink::Drawing(DrawingColor::Gray);

/// Symbolfeld: im Ruhezustand der Name des Charts, sonst der getippte Text.
fn symbol_field(
    l: &TopBarLayout,
    state: &TopBarState<'_>,
    hover: Option<TopBarHit>,
    scene: &mut Scene,
) {
    let s = l.scale;
    let px = |n: f64| (n * s).round() as i64;
    let line = i64::from(l.metrics.box_height(s));
    let (x, y, w, h) = l.symbol_box;
    if w <= 0 {
        return;
    }
    let focused = state.search_text.is_some();
    let mut tx = x + l.pad_x;
    if state.can_switch {
        let edge = match (focused, state.search_invalid, hover) {
            (true, true, _) => Ink::Drawing(DrawingColor::Red),
            (true, ..) => Ink::Accent,
            (_, _, Some(TopBarHit::SymbolSearch)) => Ink::Crosshair,
            _ => Ink::Edge,
        };
        ui::outlined(
            scene,
            l.symbol_box,
            s,
            ui::CONTROL_RADIUS,
            Ink::Background,
            edge,
        );
        let clip = area(x, y, w, h);
        let cx = (tx + px(6.0)) as f64;
        let cy = (y + h / 2) as f64 - 1.0 * s;
        ui::ring(scene, (cx, cy), 4.5 * s, 1.4 * s, Ink::Icon, clip);
        push_ui_line(
            scene,
            cx + 3.4 * s,
            cy + 3.4 * s,
            cx + 6.8 * s,
            cy + 6.8 * s,
            (1.5 * s) as f32,
            Ink::Icon,
            clip,
        );
        tx += search_icon_w(&l.stage, s);
    }
    let room = x + w - l.pad_x / 2 - tx;
    let fits = |text: &str, face: Face| ui_width(text, face, l.metrics, s) <= room;
    let (display, face, style) = match state.search_text {
        Some("") => {
            let long = "Symbol suchen";
            let text = if fits(long, Face::Body) {
                long
            } else {
                "Suche"
            };
            (text.to_owned(), Face::Body, TextStyle::Faint)
        }
        Some(t) => (
            tail_fit(&format!("{t}_"), room, l.metrics, s),
            Face::Mono,
            if state.search_invalid {
                TextStyle::Down
            } else {
                TextStyle::Crosshair
            },
        ),
        None if fits(state.symbol, Face::Title) => {
            (state.symbol.to_owned(), Face::Title, TextStyle::Strong)
        }
        None => (
            crate::sidebar::shortened(state.symbol, room, |t| i64::from(l.metrics.box_width(t, s))),
            Face::Mono,
            TextStyle::Strong,
        ),
    };
    ui::text(scene, (tx, y, room, h), line, &display, face, style);
}

/// Symbol eines Felds, 16 logische Pixel breit um `at`.
fn field_icon(
    scene: &mut Scene,
    hit: TopBarHit,
    state: &TopBarState<'_>,
    at: (f64, f64),
    s: f64,
    ink: Ink,
    clip: PlotRect,
) {
    let mut stroke = |a: f64, b: f64, c: f64, d: f64, weight: f64| {
        push_ui_line(
            scene,
            at.0 + a * s,
            at.1 + b * s,
            at.0 + c * s,
            at.1 + d * s,
            (weight * s).max(1.0) as f32,
            ink,
            clip,
        )
    };
    match hit {
        TopBarHit::Settings => {
            for (dy, knob) in [(-5.0, -3.0), (0.0, 3.0), (5.0, -2.0)] {
                stroke(-7.0, dy, 7.0, dy, 1.4);
                stroke(knob, dy, knob, dy, 4.6);
            }
        }
        TopBarHit::ToggleList => {
            for dy in [-5.0, 0.0, 5.0] {
                stroke(-6.5, dy, -6.5, dy, 2.4);
                stroke(-2.5, dy, 7.0, dy, 1.4);
            }
        }
        TopBarHit::LayoutToggle => draw_mini_grid(
            scene,
            at.0 - 7.5 * s,
            at.1 - 6.0 * s,
            15.0 * s,
            12.0 * s,
            state.grid,
            ink,
            s,
            clip,
        ),
        TopBarHit::ChartStyle => style_icon(scene, state.chart_style, at, s, ink, clip),
        TopBarHit::Indicators => {
            for (dx, dy) in [(-6.0, 3.5), (-2.0, 0.5), (2.0, 2.5), (6.0, -2.5)] {
                stroke(dx, dy, dx, 6.5, 1.6);
            }
            stroke(-7.0, -1.5, -2.5, -5.0, 1.4);
            stroke(-2.5, -5.0, 1.5, -3.0, 1.4);
            stroke(1.5, -3.0, 7.0, -7.0, 1.4);
        }
        _ => {}
    }
}

/// Symbol einer Darstellung, 16 logische Pixel breit um `at`; auch in ihrem
/// Menü ([`crate::chart_style_menu`]).
pub(crate) fn style_icon(
    scene: &mut Scene,
    style: ChartStyle,
    at: (f64, f64),
    s: f64,
    ink: Ink,
    clip: PlotRect,
) {
    let mut stroke = |a: f64, b: f64, c: f64, d: f64, weight: f64| {
        push_ui_line(
            scene,
            at.0 + a * s,
            at.1 + b * s,
            at.0 + c * s,
            at.1 + d * s,
            (weight * s).max(1.0) as f32,
            ink,
            clip,
        )
    };
    match style {
        ChartStyle::Candles => {
            for (dx, top, bottom) in [(-4.2, -1.0, 3.5), (4.2, -3.5, 1.0)] {
                stroke(dx, top - 4.0, dx, bottom + 4.0, 1.4);
                stroke(dx, top, dx, bottom, 5.0);
            }
        }
        ChartStyle::Bars => {
            for (dx, open, close) in [(-3.8, 3.5, -2.0), (3.8, -3.5, 2.0)] {
                stroke(dx, -6.5, dx, 6.5, 1.5);
                stroke(dx - 3.2, open, dx, open, 1.5);
                stroke(dx, close, dx + 3.2, close, 1.5);
            }
        }
        ChartStyle::Line | ChartStyle::Area => {
            let area = style == ChartStyle::Area;
            let up = if area { -1.5 } else { 0.0 };
            for p in [(-7.0, 4.0), (-2.5, -1.5), (1.5, 1.0), (7.0, -5.0)].windows(2) {
                stroke(p[0].0, p[0].1 + up, p[1].0, p[1].1 + up, 1.5);
            }
            if area {
                stroke(-7.0, 2.5, -7.0, 6.5, 1.1);
                stroke(-7.0, 6.5, 7.0, 6.5, 1.1);
                stroke(7.0, 6.5, 7.0, -6.5, 1.1);
            }
        }
        // Treppe aus Kerzen mit Docht nur in Laufrichtung.
        ChartStyle::HeikinAshi => {
            for (dx, top, bottom) in [(-5.4, 1.5, 4.5), (0.0, -1.0, 2.5), (5.4, -3.5, 0.0)] {
                stroke(dx, top - 3.5, dx, top, 1.2);
                stroke(dx, top, dx, bottom, 3.6);
            }
        }
    }
}

/// Zeichnet ein kleines grafisches Raster-Vorschausymbol (`cols × rows`).
#[allow(clippy::too_many_arguments)]
fn draw_mini_grid(
    scene: &mut Scene,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    grid: Grid,
    ink: Ink,
    scale: f64,
    clip: PlotRect,
) {
    let sw = (1.2 * scale).max(1.0) as f32;
    push_ui_line(scene, x, y, x + w, y, sw, ink, clip);
    push_ui_line(scene, x + w, y, x + w, y + h, sw, ink, clip);
    push_ui_line(scene, x + w, y + h, x, y + h, sw, ink, clip);
    push_ui_line(scene, x, y + h, x, y, sw, ink, clip);
    for c in 1..grid.cols {
        let vx = x + w * f64::from(c) / f64::from(grid.cols);
        push_ui_line(scene, vx, y, vx, y + h, sw, ink, clip);
    }
    for r in 1..grid.rows {
        let hy = y + h * f64::from(r) / f64::from(grid.rows);
        push_ui_line(scene, x, hy, x + w, hy, sw, ink, clip);
    }
}

/// Treffer im grafischen Layout-Popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutPopoverHit {
    Grid(Grid),
    SyncToggle,
    SyncSymbol,
    SyncCrosshair,
}

/// Abstand einer Zeile vom Rand des Raster-Menüs, logisch.
const ROW_INSET_LOGICAL: f64 = 4.0;

/// Aufklappbares Layout-Menü unter dem Layout-Schalter der Kopfleiste.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutPopoverLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    pad: i64,
    header_h: i64,
    /// Haarlinie zwischen Vorwahlen und Schaltern.
    divider: Option<i64>,
    scale: f64,
    metrics: TextMetrics,
    /// `(x, y, w, h, hit)` in Fensterkoordinaten.
    items: Vec<(i64, i64, i64, i64, LayoutPopoverHit)>,
}

impl LayoutPopoverLayout {
    pub fn new(
        anchor: (i64, i64, i64, i64),
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        show_sync: bool,
    ) -> Option<LayoutPopoverLayout> {
        /// Maße einer Variante, logisch; Höhen ohne Text.
        struct Variant {
            pad: f64,
            gap: f64,
            pad_y: f64,
            cols: i64,
            card_w: f64,
            card_h: f64,
        }
        let scale = normalize_scale(scale);
        let px = |n: f64| (n * scale).round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let sep = scale.round().max(1.0) as i64;
        let presets = LAYOUT_PRESETS.len() as i64;
        // Reguläres 4×2-Popover; in sehr niedrigen einzeiligen Rastern (z. B.
        // 2×1 bei 193 px Höhe) schaltet das Popover auf kompakte Abstände bzw.
        // einzeilige Kartenreihe um, damit alle Presets und Sync-Schalter
        // erreichbar bleiben.
        let variants = [
            Variant {
                pad: 12.0,
                gap: 4.0,
                pad_y: 8.0,
                cols: 4,
                card_w: 62.0,
                card_h: 42.0,
            },
            Variant {
                pad: 6.0,
                gap: 4.0,
                pad_y: 2.0,
                cols: 4,
                card_w: 62.0,
                card_h: 20.0,
            },
            Variant {
                pad: 6.0,
                gap: 4.0,
                pad_y: 2.0,
                cols: presets,
                card_w: 48.0,
                card_h: 18.0,
            },
        ];
        let size = |v: &Variant| {
            let rows = (presets + v.cols - 1) / v.cols;
            let grid_w = v.cols * px(v.card_w) + (v.cols - 1) * px(v.gap);
            let grid_h = rows * (box_h + px(v.card_h)) + (rows - 1) * px(v.gap);
            let head = box_h + 2 * px(v.pad_y);
            let sync_h = if show_sync {
                2 * px(v.gap) + sep + 3 * (box_h + 2 * px(v.pad_y))
            } else {
                0
            };
            (
                grid_h,
                grid_w + 2 * px(v.pad),
                head + grid_h + sync_h + px(v.pad),
            )
        };
        let v = variants.iter().find(|v| {
            let (_, w, h) = size(v);
            w <= ww && h <= wh
        })?;
        let (grid_h, w, h) = size(v);
        let (pad, gap, header_h) = (px(v.pad), px(v.gap), box_h + 2 * px(v.pad_y));
        let (card_w, card_h) = (px(v.card_w), box_h + px(v.card_h));
        let (ax, ay, aw, ah) = anchor;
        let margin = px(4.0);
        let mx = margin.min((ww - w).max(0) / 2);
        let my = margin.min((wh - h).max(0) / 2);
        let x0 = (ax + aw - w).clamp(mx, ww - w - mx);
        let y0 = (ay + ah + px(POPOVER_GAP_LOGICAL)).clamp(my, wh - h - my);

        let mut items = Vec::with_capacity(LAYOUT_PRESETS.len() + 3);
        let grid_top = y0 + header_h;
        for (i, &g) in LAYOUT_PRESETS.iter().enumerate() {
            let col = i as i64 % v.cols;
            let row = i as i64 / v.cols;
            let cx = x0 + pad + col * (card_w + gap);
            let cy = grid_top + row * (card_h + gap);
            items.push((cx, cy, card_w, card_h, LayoutPopoverHit::Grid(g)));
        }
        let divider = show_sync.then_some(grid_top + grid_h + gap);
        if let Some(line) = divider {
            // Bis nahe an den Rand des Menüs, wie die Zeilen anderer Menüs.
            let inner = px(ROW_INSET_LOGICAL);
            let top = line + sep + gap;
            for (k, hit) in [
                LayoutPopoverHit::SyncToggle,
                LayoutPopoverHit::SyncSymbol,
                LayoutPopoverHit::SyncCrosshair,
            ]
            .into_iter()
            .enumerate()
            {
                let y = top + k as i64 * header_h;
                items.push((x0 + inner, y, w - 2 * inner, header_h, hit));
            }
        }

        Some(LayoutPopoverLayout {
            x0,
            y0,
            width: w,
            height: h,
            pad,
            header_h,
            divider,
            scale,
            metrics,
            items,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<LayoutPopoverHit> {
        self.items
            .iter()
            .find(|&&(ix, iy, iw, ih, _)| {
                (ix as f64..(ix + iw) as f64).contains(&x)
                    && (iy as f64..(iy + ih) as f64).contains(&y)
            })
            .map(|&(.., hit)| hit)
    }
}

/// Zeichnet das Layout-Popover über den Chart.
pub fn layout_popover_scene(
    l: &LayoutPopoverLayout,
    current: Grid,
    sync: GridSync,
    hover: Option<LayoutPopoverHit>,
    scene: &mut Scene,
) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let sep = l.scale.round().max(1.0) as i64;
    let px = |n: f64| (n * l.scale).round() as i64;
    let box_h = i64::from(l.metrics.box_height(l.scale));

    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);
    if let Some(y) = l.divider {
        scene.overlays.extend(overlay(
            l.x0 + l.pad,
            y,
            l.width - 2 * l.pad,
            sep,
            Ink::Axis,
        ));
    }
    ui::text(
        scene,
        (l.x0 + l.pad, l.y0, l.width - 2 * l.pad, l.header_h),
        box_h,
        "Raster",
        Face::Caption,
        TextStyle::Normal,
    );

    for &(ix, iy, iw, ih, hit) in &l.items {
        let rect = (ix, iy, iw, ih);
        let is_hover = hover == Some(hit);
        let (on, caption) = match hit {
            LayoutPopoverHit::Grid(g) => {
                let control = Control::choice(g == current);
                if let Some(back) = control.back(is_hover) {
                    ui::surface(scene, rect, l.scale, ui::CONTROL_RADIUS, back);
                }
                // Symbol und Name als Block in der Mitte der Karte.
                let icon_h = ((ih - box_h) as f64 - 4.0 * l.scale).clamp(0.0, 16.0 * l.scale);
                let icon_w = icon_h * 1.5;
                let gap = (((ih - box_h) as f64 - icon_h) / 3.0).min(6.0 * l.scale);
                let top = iy as f64 + ((ih - box_h) as f64 - icon_h - gap) * 0.5;
                let ink = if g == current || is_hover {
                    ICON_STRONG
                } else {
                    Ink::Icon
                };
                draw_mini_grid(
                    scene,
                    ix as f64 + (iw as f64 - icon_w) * 0.5,
                    top,
                    icon_w,
                    icon_h,
                    g,
                    ink,
                    l.scale,
                    area(ix, iy, iw, ih),
                );
                let label_y = (top + icon_h + gap).round() as i64;
                ui::text(
                    scene,
                    (ix, label_y, iw, box_h),
                    box_h,
                    &g.label(),
                    Face::Button,
                    control.style(is_hover),
                );
                continue;
            }
            LayoutPopoverHit::SyncToggle => (sync.size, "Gleiche Kerzengröße"),
            LayoutPopoverHit::SyncSymbol => (sync.symbol, "Gleiches Symbol"),
            LayoutPopoverHit::SyncCrosshair => (sync.crosshair, "Gemeinsames Fadenkreuz"),
        };
        if is_hover {
            ui::surface(scene, rect, l.scale, ui::ROW_RADIUS, Ink::HoverBack);
        }
        let inner = ui::inset(rect, l.pad - px(ROW_INSET_LOGICAL), 0);
        ui::switch(scene, inner, l.scale, on);
        ui::text(scene, inner, box_h, caption, Face::Body, TextStyle::Strong);
    }
}

/// Spalten einer Trefferzeile, getrennt durch zwei oder mehr Leerzeichen:
/// Symbol, Art mit Börse und Name.
fn choice_columns(text: &str) -> (&str, &str, String) {
    let mut parts = text.split("  ").map(str::trim).filter(|p| !p.is_empty());
    let symbol = parts.next().unwrap_or_default();
    let kind = parts.next().unwrap_or_default();
    (symbol, kind, parts.collect::<Vec<_>>().join(" "))
}

/// Aufklappbare Suchliste direkt unter dem Symbolfeld der Kopfleiste. Mit
/// Treffern steht der Hinweis als Fußzeile darunter, sonst allein, je Zeile
/// (`\n`) eine Zeile.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDropdownLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    row_h: i64,
    pad_x: i64,
    /// Beginn der zweiten Spalte ab `x0`: Name bzw. Erklärung.
    second_x: i64,
    /// Breite der Spalte mit Art und Börse am rechten Rand.
    kind_w: i64,
    /// Oberkante der Fußzeile.
    foot: Option<i64>,
    /// Höhe der Fußzeile und einer Hinweiszeile.
    note_h: i64,
    /// Anzahl der Hinweiszeilen ohne Treffer.
    notes: usize,
    scale: f64,
    metrics: TextMetrics,
    /// Klickbare Trefferzeilen `(y_top, choice_index)`.
    rows: Vec<(i64, usize)>,
}

impl SearchDropdownLayout {
    /// Baut die Suchliste unter `symbol_box`. `choice_texts` sind die
    /// klickbaren Treffer mit Spalten wie `AAPL  Aktie · NASDAQ  APPLE INC`,
    /// getrennt durch zwei Leerzeichen; ohne Treffer steht nur `header_text`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        symbol_box: (i64, i64, i64, i64),
        bar_bottom: i64,
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        header_text: &str,
        choice_texts: &[&str],
    ) -> Option<SearchDropdownLayout> {
        let scale = normalize_scale(scale);
        let px = |n: f64| (n * scale).round() as i64;
        let roomy = f64::from(win_h) >= 450.0 * scale;
        let box_h = i64::from(metrics.box_height(scale));
        let row_h = box_h + 2 * px(if roomy { 8.0 } else { PAD_Y_LOGICAL });
        let note_h = box_h + 2 * px(if roomy { 6.0 } else { PAD_Y_LOGICAL });
        // Rand des Menüs 4 px, darin 8 px bis zum Text.
        let (inner, pad_x) = (px(4.0), px(12.0));
        let text_w = |t: &str, face: Face| ui_width(t, face, metrics, scale);
        let widest = |w: &mut dyn Iterator<Item = i64>| w.max().unwrap_or(0);

        let (first, rest, kind_w) = if choice_texts.is_empty() {
            let split = || header_text.lines().map(help_columns);
            let first = split().filter_map(|(a, _)| a);
            (
                widest(&mut first.map(|t| text_w(t, Face::Body))),
                widest(&mut split().map(|(_, b)| text_w(b, Face::Body))),
                0,
            )
        } else {
            let all = || choice_texts.iter().map(|&t| choice_columns(t));
            let kind = widest(&mut all().map(|c| text_w(c.1, Face::Caption)));
            let name = widest(&mut all().map(|c| text_w(&c.2, Face::Body)));
            let name = if name > 0 { name + px(24.0) } else { 0 };
            (
                widest(&mut all().map(|c| text_w(c.0, Face::Title))),
                name + kind,
                kind,
            )
        };
        let second_x = pad_x + if first > 0 { first + px(16.0) } else { 0 };
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let margin = px(4.0);
        let foot_w = match choice_texts {
            [] => 0,
            _ => text_w(header_text, Face::Caption) + 2 * pad_x,
        };
        let w = symbol_box
            .2
            .max(second_x + rest + pad_x)
            .max(foot_w)
            .min((ww - 2 * margin).max(0));
        let y0 = bar_bottom + margin;
        if w <= 2 * pad_x || y0 >= wh {
            return None;
        }
        let mx = margin.min((ww - w).max(0) / 2);
        let x0 = symbol_box.0.clamp(mx, ww - w - mx);
        let sep = scale.round().max(1.0) as i64;
        let avail = wh - y0 - margin - 2 * inner;

        let mut rows = Vec::new();
        let (mut notes, mut foot) = (0, None);
        let body = if choice_texts.is_empty() {
            notes = header_text
                .lines()
                .count()
                .min((avail / note_h).max(0) as usize);
            notes as i64 * note_h
        } else {
            let shown = choice_texts.len().min((avail / row_h).max(0) as usize);
            rows.extend((0..shown).map(|i| (y0 + inner + i as i64 * row_h, i)));
            shown as i64 * row_h
        };
        if body <= 0 {
            return None;
        }
        let mut h = body + 2 * inner;
        // Die Fußzeile nimmt keinem Treffer den Platz.
        if !rows.is_empty() && !header_text.is_empty() && body + sep + note_h <= avail {
            foot = Some(y0 + inner + body + inner);
            h += sep + note_h;
        }
        Some(SearchDropdownLayout {
            x0,
            y0,
            width: w,
            height: h,
            row_h,
            pad_x,
            second_x,
            kind_w,
            foot,
            note_h,
            notes,
            scale,
            metrics,
            rows,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    /// Nummer des getroffenen Suchergebnisses.
    pub fn choice_at(&self, x: f64, y: f64) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        self.rows
            .iter()
            .find(|&&(ry, _)| (ry as f64..(ry + self.row_h) as f64).contains(&y))
            .map(|&(_, idx)| idx)
    }
}

/// Eine Hinweiszeile: Beispiel und Erklärung oder nur ein Satz.
fn help_columns(line: &str) -> (Option<&str>, &str) {
    match line.split_once("  ") {
        Some((example, meaning)) => (Some(example.trim()), meaning.trim()),
        None => (None, line.trim()),
    }
}

/// Zeichnet die Suchliste unter dem Symbolfeld.
#[allow(clippy::too_many_arguments)]
pub fn search_dropdown_scene(
    l: &SearchDropdownLayout,
    header_text: &str,
    header_error: bool,
    choice_texts: &[&str],
    selected: Option<usize>,
    hover: Option<usize>,
    scene: &mut Scene,
) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let sep = l.scale.round().max(1.0) as i64;
    let px = |n: f64| (n * l.scale).round() as i64;
    let box_h = i64::from(l.metrics.box_height(l.scale));
    let text_w = |t: &str, face: Face| ui_width(t, face, l.metrics, l.scale);
    let right = l.x0 + l.width - l.pad_x;
    let text = |scene: &mut Scene, (x, y, w, h): UiBox, value: &str, face, style| {
        let value = crate::sidebar::shortened(value, w, |t| text_w(t, face));
        ui::text(scene, (x, y, w, h), box_h, &value, face, style);
    };
    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);

    let tone = |calm| if header_error { TextStyle::Down } else { calm };
    for (i, line) in header_text.lines().take(l.notes).enumerate() {
        let y = l.y0 + px(4.0) + i as i64 * l.note_h;
        let (example, meaning) = help_columns(line);
        let mut x = l.x0 + l.pad_x;
        if let Some(example) = example {
            let rect = (x, y, l.second_x - l.pad_x, l.note_h);
            text(scene, rect, example, Face::Body, TextStyle::Strong);
            x = l.x0 + l.second_x;
        }
        let rect = (x, y, right - x, l.note_h);
        text(scene, rect, meaning, Face::Body, tone(TextStyle::Normal));
    }
    if let Some(y) = l.foot {
        scene
            .overlays
            .extend(overlay(l.x0 + sep, y, l.width - 2 * sep, sep, Ink::Axis));
        let rect = (l.x0 + l.pad_x, y + sep, l.width - 2 * l.pad_x, l.note_h);
        text(
            scene,
            rect,
            header_text,
            Face::Caption,
            tone(TextStyle::Faint),
        );
    }

    for &(ry, idx) in &l.rows {
        let Some(&choice) = choice_texts.get(idx) else {
            continue;
        };
        let is_sel = selected == Some(idx);
        ui::menu_row(
            scene,
            (l.x0, ry, l.width, l.row_h),
            l.scale,
            is_sel,
            hover == Some(idx),
        );
        let (symbol, kind, name) = choice_columns(choice);
        let left = l.x0 + l.pad_x;
        let symbol_w = (l.second_x - l.pad_x).min(right - left);
        text(
            scene,
            (left, ry, symbol_w, l.row_h),
            symbol,
            Face::Title,
            TextStyle::Strong,
        );
        let name_x = l.x0 + l.second_x;
        // Art und Börse behalten ihre Spalte; der Name weicht ihnen.
        let kind_w = l.kind_w.min((right - name_x).max(0));
        text(
            scene,
            (right - kind_w, ry, kind_w, l.row_h),
            kind,
            Face::Caption,
            // Auf der grauen Auswahl ist zurückgenommener Text zu schwach.
            if is_sel {
                TextStyle::Normal
            } else {
                TextStyle::Faint
            },
        );
        let name_w = right - kind_w - px(16.0) - name_x;
        if name_w >= px(24.0) {
            let rect = (name_x, ry, name_w, l.row_h);
            text(scene, rect, &name, Face::Body, TextStyle::Normal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn state(grid: Grid) -> TopBarState<'static> {
        TopBarState {
            symbol: "SPY",
            search_text: None,
            search_invalid: false,
            bar_size: Some(BarSize::M5),
            grid,
            layout_open: false,
            same_size: false,
            list_open: true,
            settings_open: false,
            can_switch: true,
            indicators_open: false,
            extended_hours: false,
            chart_style: ChartStyle::Line,
            chart_style_open: false,
            continuous: None,
        }
    }

    #[test]
    fn topbar_places_symbol_sizes_layout_list_and_settings() {
        let st = state(Grid::new(2, 2).unwrap());
        let l = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
        assert_eq!(l.width, 1200);
        assert!(l.height >= 30);
        assert_eq!(
            l.hit(l.symbol_box.0 as f64 + 5.0, l.symbol_box.1 as f64 + 5.0),
            Some(TopBarHit::SymbolSearch)
        );
        let lb = l.layout_box.unwrap();
        assert_eq!(
            l.hit(lb.0 as f64 + 5.0, lb.1 as f64 + 5.0),
            Some(TopBarHit::LayoutToggle)
        );
        // Einstellungen ganz rechts.
        assert_eq!(
            l.hit(1200.0 - 16.0, l.height as f64 * 0.5),
            Some(TopBarHit::Settings)
        );
        // Alle Kerzengrößen vorhanden.
        let sizes: Vec<BarSize> = l
            .fields
            .iter()
            .filter_map(|f| match f.4 {
                TopBarHit::BarSize(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, BarSize::ALL);

        let mut scene = Scene::default();
        topbar_scene(&l, &st, Some(TopBarHit::BarSize(BarSize::H1)), &mut scene);
        assert!(scene.labels.iter().any(|lab| lab.text == "SPY"));
        assert!(scene.labels.iter().any(|lab| lab.text == "2×2"));
        assert!(!scene.ui_strokes.is_empty());
    }

    #[test]
    fn desktop_intervals_and_labels_fit_at_fractional_scales() {
        for scale in [1.0, 1.15, 1.25, 1.5, 2.0] {
            for width in [990, 1040, 1200, 1310, 1440, 1600] {
                for grid in [Grid::ONE, Grid::new(2, 2).unwrap()] {
                    let st = TopBarState {
                        continuous: Some(false),
                        ..state(grid)
                    };
                    let l = TopBarLayout::new(
                        (f64::from(width) * scale).round() as u32,
                        1200,
                        scale,
                        METRICS,
                        &st,
                    )
                    .unwrap();
                    let sizes = l
                        .fields
                        .iter()
                        .filter(|f| matches!(f.4, TopBarHit::BarSize(_)))
                        .count();
                    assert_eq!(sizes, 8, "{width}, {scale}, {grid:?}");
                    for &(x, y, w, h, hit) in &l.fields {
                        assert_eq!(l.hit((x + w / 2) as f64, (y + h / 2) as f64), Some(hit));
                    }
                }
            }
        }
    }

    #[test]
    fn a_narrow_bar_keeps_the_active_size_visible() {
        use crate::chart::{MIN_CELL_LOGICAL, MIN_WINDOW_LOGICAL};
        use crate::toolrail::RAIL_WIDTH_LOGICAL;
        // Trennfuge zwischen Zellen im Fenster (`SEP_LOGICAL` der App).
        const SEP_LOGICAL: f64 = 2.0;
        let sizes = |l: &TopBarLayout| -> Vec<BarSize> {
            l.fields
                .iter()
                .filter_map(|f| match f.4 {
                    TopBarHit::BarSize(s) => Some(s),
                    _ => None,
                })
                .collect()
        };
        // Kleinste Fensterbreite in logischen px wie in der App: Charts
        // nebeneinander (mindestens ein ganzes Fenster), dazu die
        // Werkzeugleiste links; gestapelt 1×N also 360 + 38 = 398.
        let min_width = |g: Grid| {
            let cols = f64::from(g.cols);
            let charts = cols * MIN_CELL_LOGICAL.0 + (cols - 1.0) * SEP_LOGICAL;
            charts.max(MIN_WINDOW_LOGICAL.0) + RAIL_WIDTH_LOGICAL
        };
        assert_eq!(min_width(Grid::new(1, 2).unwrap()), 398.0);
        let grids = [
            Grid::ONE,
            Grid::new(1, 2).unwrap(),
            Grid::new(1, 4).unwrap(),
            Grid::new(2, 1).unwrap(),
            Grid::new(2, 2).unwrap(),
        ];
        let cases = BarSize::ALL.into_iter().flat_map(|a| {
            grids.into_iter().flat_map(move |g| {
                [1.0, 2.0]
                    .into_iter()
                    .flat_map(move |s| [true, false].map(move |live| (a, g, s, live)))
            })
        });
        for (active, grid, scale, live) in cases {
            let st = TopBarState {
                bar_size: Some(active),
                symbol: "BRK B",
                can_switch: live,
                ..state(grid)
            };
            let min = min_width(grid);
            // Von breit bis so schmal, dass gar keine Größe mehr passt
            // (logische Breite).
            for lw in (240u32..=1200).step_by(2) {
                let w = (f64::from(lw) * scale).ceil() as u32;
                let Some(l) = TopBarLayout::new(w, 1400, scale, METRICS, &st) else {
                    continue;
                };
                let shown = sizes(&l);
                let at = format!("{lw} {scale} {grid:?} {active:?} live={live} {shown:?}");
                // In der Reihenfolge der Leiste; die aktive ist dabei, sobald
                // überhaupt eine Größe steht, und ab der kleinsten
                // Fensterbreite immer, ebenso das Symbolfeld.
                let rank = |b: &BarSize| BarSize::ALL.iter().position(|x| x == b);
                assert!(shown.windows(2).all(|p| rank(&p[0]) < rank(&p[1])), "{at}");
                if !shown.is_empty() || f64::from(lw) >= min {
                    assert!(shown.contains(&active), "{at}");
                }
                if f64::from(lw) >= min {
                    assert!(l.symbol_box.2 > 0, "{at}");
                    assert!(l.indicators_box.is_some(), "{at}");
                }
                // Ab 500 logischen px auch die Darstellung, mindestens als
                // Kürzel.
                if lw >= 500 {
                    assert!(l.chart_style_box.is_some(), "{at}");
                }
                // Nichts überlappt, auch nicht das Symbolfeld.
                let mut boxes: Vec<(i64, i64)> = l.fields.iter().map(|f| (f.0, f.2)).collect();
                if !live {
                    boxes.push((l.symbol_box.0, l.symbol_box.2));
                }
                for (i, a) in boxes.iter().enumerate() {
                    for b in &boxes[i + 1..] {
                        assert!(a.0 + a.1 <= b.0 || b.0 + b.1 <= a.0, "{at} {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_smallest_stacked_window_keeps_every_field_and_drops_labels() {
        // Gestapeltes 1×2-Live-Raster in der kleinsten Fensterbreite
        // (398 logische px), 5m aktiv: Die Beschriftungen weichen, aber jedes
        // Feld bleibt erreichbar. Noch schmaler geht zuerst ETH.
        let st = TopBarState {
            bar_size: Some(BarSize::M5),
            ..state(Grid::new(1, 2).unwrap())
        };
        for scale in [1.0, 2.0] {
            let w = (398.0 * scale) as u32;
            let l = TopBarLayout::new(w, 1400, scale, METRICS, &st).unwrap();
            let hits: Vec<TopBarHit> = l.fields.iter().map(|f| f.4).collect();
            for hit in [
                TopBarHit::SymbolSearch,
                TopBarHit::BarSize(BarSize::M5),
                TopBarHit::SyncToggle,
                TopBarHit::ExtendedHours,
                TopBarHit::ChartStyle,
                TopBarHit::Indicators,
                TopBarHit::LayoutToggle,
                TopBarHit::ToggleList,
                TopBarHit::Settings,
            ] {
                assert!(hits.contains(&hit), "{hit:?} fehlt in {hits:?}");
            }
            let less = TopBarLayout::new((370.0 * scale) as u32, 1400, scale, METRICS, &st);
            let hits: Vec<TopBarHit> = less.unwrap().fields.iter().map(|f| f.4).collect();
            assert!(!hits.contains(&TopBarHit::ExtendedHours), "{hits:?}");
            assert!(hits.contains(&TopBarHit::BarSize(BarSize::M5)));
            assert!(hits.contains(&TopBarHit::ChartStyle));
            assert!(l.chart_style_short);
            assert_eq!(l.stage.grid, Show::Short);
            let mut scene = Scene::default();
            topbar_scene(&l, &st, None, &mut scene);
            assert!(!scene.labels.iter().any(|t| t.text == "1×2"));
            // Breit: alles mit Text.
            let wide =
                TopBarLayout::new((1200.0 * scale) as u32, 1400, scale, METRICS, &st).unwrap();
            assert_eq!(wide.stage.grid, Show::Text);
            let mut scene = Scene::default();
            topbar_scene(&wide, &st, None, &mut scene);
            assert!(scene.labels.iter().any(|t| t.text == "1×2"));
        }
    }

    #[test]
    fn the_continuous_switch_takes_the_place_of_eth_and_yields_like_it() {
        // Futures-Wurzel: „fortl.“ statt ETH, an derselben Stelle vor der
        // Darstellung; aktiv mit grauer Fläche, im knappen Fenster weicht es
        // wie ETH vor der aktiven Kerzengröße.
        let eth = TopBarState {
            bar_size: Some(BarSize::M5),
            ..state(Grid::ONE)
        };
        for (on, scale) in [(false, 1.0), (true, 1.0), (true, 2.0)] {
            let fut = TopBarState {
                continuous: Some(on),
                ..eth.clone()
            };
            let w = (1200.0 * scale) as u32;
            let a = TopBarLayout::new(w, 1400, scale, METRICS, &eth).unwrap();
            let b = TopBarLayout::new(w, 1400, scale, METRICS, &fut).unwrap();
            let hits: Vec<TopBarHit> = b.fields.iter().map(|f| f.4).collect();
            assert!(hits.contains(&TopBarHit::Continuous), "{hits:?}");
            assert!(!hits.contains(&TopBarHit::ExtendedHours));
            let place = |l: &TopBarLayout, hit| l.fields.iter().find(|f| f.4 == hit).map(|f| f.0);
            let field = b
                .fields
                .iter()
                .find(|f| f.4 == TopBarHit::Continuous)
                .unwrap();
            let style = b.chart_style_box.unwrap();
            assert!(field.0 + field.2 <= style.0, "vor der Darstellung");
            // Der Rest der Leiste bleibt, wo er mit ETH stand.
            assert_eq!(
                place(&a, TopBarHit::Indicators),
                place(&b, TopBarHit::Indicators)
            );
            let (x, y) = (
                (field.0 + field.2 / 2) as f64,
                (field.1 + field.3 / 2) as f64,
            );
            assert_eq!(b.hit(x, y), Some(TopBarHit::Continuous));
            let (_, tip) = b.tooltip_at(x, y, &fut).unwrap();
            assert!(tip.starts_with(if on { "Fortlaufende" } else { "Nur der" }));
            let mut scene = Scene::default();
            topbar_scene(&b, &fut, None, &mut scene);
            let text = scene
                .labels
                .iter()
                .find(|t| t.text == "Fortlaufend")
                .unwrap();
            assert_eq!(
                text.style,
                if on {
                    TextStyle::Strong
                } else {
                    TextStyle::Normal
                }
            );
            assert!(
                !scene
                    .labels
                    .iter()
                    .any(|t| matches!(t.text.as_str(), ETH_LABEL | "Vor- und Nachbörse"))
            );
            let medium =
                TopBarLayout::new((1000.0 * scale) as u32, 1400, scale, METRICS, &fut).unwrap();
            let mut compact = Scene::default();
            topbar_scene(&medium, &fut, None, &mut compact);
            assert!(compact.labels.iter().any(|l| l.text == CONTINUOUS_LABEL));
            // Knapp: wie ETH weg, die aktive Kerzengröße bleibt.
            let narrow = (330.0 * scale) as u32;
            let l = TopBarLayout::new(narrow, 1400, scale, METRICS, &fut).unwrap();
            let hits: Vec<TopBarHit> = l.fields.iter().map(|f| f.4).collect();
            assert!(!hits.contains(&TopBarHit::Continuous), "{hits:?}");
            assert!(hits.contains(&TopBarHit::BarSize(BarSize::M5)));
        }
        // Ohne Wechsel (Testdatei) kein Schalter.
        let fixed = TopBarState {
            continuous: Some(true),
            can_switch: false,
            ..eth
        };
        let l = TopBarLayout::new(1200, 1400, 1.0, METRICS, &fixed).unwrap();
        assert!(!l.fields.iter().any(|f| f.4 == TopBarHit::Continuous));
    }

    #[test]
    fn typing_scrolls_the_field_to_the_end() {
        // Live-Fenster 500 logische px, 1×2, 5m: Das Feld fasst nur einen
        // Teil von `/macd 12 26 9`; sichtbar bleiben das Ende und der
        // Cursor, der Anfang fällt mit `…` weg.
        for (lw, scale) in [(500.0, 1.0), (500.0, 2.0), (398.0, 1.0)] {
            for (typed, whole) in [("/macd 12 26 9", false), ("SPY", true)] {
                let st = TopBarState {
                    bar_size: Some(BarSize::M5),
                    search_text: Some(typed),
                    ..state(Grid::new(1, 2).unwrap())
                };
                let l = TopBarLayout::new((lw * scale) as u32, 1400, scale, METRICS, &st).unwrap();
                let mut scene = Scene::default();
                topbar_scene(&l, &st, None, &mut scene);
                let field = scene
                    .labels
                    .iter()
                    .find(|t| t.style == TextStyle::Crosshair && t.text.ends_with('_'))
                    .expect("Eingabe im Feld");
                let right = i64::from(field.clip.x0) + i64::from(field.clip.width);
                let text_w = i64::from(METRICS.box_width(&field.text, l.scale));
                assert!(
                    i64::from(field.left) + text_w <= right,
                    "{lw} {scale} {}",
                    field.text
                );
                if whole {
                    assert_eq!(field.text, "SPY_");
                } else {
                    assert!(field.text.starts_with('…'), "{}", field.text);
                    assert!(field.text.ends_with(" 9_"), "{}", field.text);
                    assert!(field.text.chars().count() > 4, "{}", field.text);
                }
            }
        }
        // Ohne Platz für `…` bleibt der Cursor.
        assert_eq!(tail_fit("abc_", 8, METRICS, 1.0), "_");
        assert_eq!(tail_fit("abc_", 32, METRICS, 1.0), "abc_");
        assert_eq!(tail_fit("abcdef_", 32, METRICS, 1.0), "…ef_");
    }

    /// Felder der Kerzengrößen mit linkem Rand.
    fn size_fields(l: &TopBarLayout) -> Vec<(i64, BarSize)> {
        l.fields
            .iter()
            .filter_map(|f| match f.4 {
                TopBarHit::BarSize(s) => Some((f.0, s)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_long_formula_keeps_the_sizes_in_place_at_rest_and_while_typing() {
        // Bildprüfung Formeln: Das Feld wuchs mit dem Namen, verdrängte die
        // Kerzengrößen bis auf `1m` und `5m` und sprang beim Klick ins Feld
        // (leere Eingabe) und beim Tippen. Jetzt höchstens
        // `SYMBOL_MAX_CHARS` Zeichen, in Ruhe und beim Tippen gleich breit;
        // wird es enger, weicht das Feld bis `SYMBOL_MIN_CHARS`.
        let formula = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0.1234+1000.5";
        for (lw, scale) in [(900.0, 1.0), (900.0, 2.0), (1300.0, 1.0), (1300.0, 2.0)] {
            let w = (lw * scale) as u32;
            let rest = TopBarState {
                symbol: formula,
                ..state(Grid::ONE)
            };
            let l = TopBarLayout::new(w, 1400, scale, METRICS, &rest).unwrap();
            let chars_w = |n: usize| (n as f64 * METRICS.advance * scale).ceil() as i64;
            let field = |n| 2 * l.pad_x + search_icon_w(&l.stage, scale) + chars_w(n);
            if lw > 1000.0 {
                assert_eq!(l.symbol_box.2, field(SYMBOL_MAX_CHARS), "{scale}");
            } else {
                let range = field(SYMBOL_MIN_CHARS)..=field(SYMBOL_MAX_CHARS);
                assert!(range.contains(&l.symbol_box.2), "{scale}");
            }
            let sizes = size_fields(&l);
            let shown: Vec<BarSize> = sizes.iter().map(|s| s.1).collect();
            assert_eq!(shown, BarSize::ALL, "{scale}");
            for typed in [
                "",
                "S",
                "SPY",
                "SEHR LANGER SUCHTEXT MIT VIELEN ZEICHEN",
                formula,
            ] {
                let typing = TopBarState {
                    search_text: Some(typed),
                    ..rest.clone()
                };
                let t = TopBarLayout::new(w, 1400, scale, METRICS, &typing).unwrap();
                assert_eq!(t.symbol_box, l.symbol_box, "{scale} {typed:?}");
                assert_eq!(size_fields(&t), sizes, "{scale} {typed:?}");
            }
        }
    }

    #[test]
    fn a_normal_symbol_keeps_its_field_while_typing() {
        // Bis `SYMBOL_MIN_CHARS` Zeichen ist das Feld gleich breit; auch ein
        // langer getippter Text verschiebt nichts.
        for scale in [1.0, 2.0] {
            let w = (1200.0 * scale) as u32;
            for symbol in ["SPY", "BRK B", "ESZ6@CME", "ABCDEFGHIJ"] {
                let rest = TopBarState {
                    symbol,
                    ..state(Grid::new(2, 2).unwrap())
                };
                let l = TopBarLayout::new(w, 1400, scale, METRICS, &rest).unwrap();
                let chars_w = |n: usize| (n as f64 * METRICS.advance * scale).ceil() as i64;
                let field =
                    2 * l.pad_x + search_icon_w(&l.stage, scale) + chars_w(SYMBOL_MIN_CHARS);
                assert_eq!(l.symbol_box.2, field, "{scale} {symbol}");
                let mut scene = Scene::default();
                topbar_scene(&l, &rest, None, &mut scene);
                assert!(scene.labels.iter().any(|t| t.text == symbol), "{symbol}");
                let typing = TopBarState {
                    search_text: Some("/macd 12 26 9 und noch mehr"),
                    ..rest.clone()
                };
                let t = TopBarLayout::new(w, 1400, scale, METRICS, &typing).unwrap();
                assert_eq!(t.symbol_box, l.symbol_box, "{scale} {symbol}");
                assert_eq!(size_fields(&t), size_fields(&l), "{scale} {symbol}");
            }
        }
    }

    #[test]
    fn a_long_symbol_at_rest_ends_with_an_ellipsis() {
        // Bildprüfung Formeln: In Ruhe stand der Name abgeschnitten mitten
        // im Zeichen. Jetzt vorn behalten und hinten `…`, ganz im Feld.
        let formula = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0.1234+1000.5";
        for (lw, scale) in [(900.0, 1.0), (900.0, 2.0), (398.0, 1.0)] {
            let st = TopBarState {
                symbol: formula,
                ..state(Grid::new(1, 2).unwrap())
            };
            let l = TopBarLayout::new((lw * scale) as u32, 1400, scale, METRICS, &st).unwrap();
            let mut scene = Scene::default();
            topbar_scene(&l, &st, None, &mut scene);
            let name = scene
                .labels
                .iter()
                .find(|t| t.style == TextStyle::Strong && t.text.starts_with('('))
                .expect("Name im Feld");
            assert!(formula.starts_with(name.text.trim_end_matches('…')));
            assert!(name.text.ends_with('…'), "{lw} {scale}: {}", name.text);
            let right = i64::from(name.clip.x0) + i64::from(name.clip.width);
            let text_w = i64::from(METRICS.box_width(&name.text, scale));
            assert!(i64::from(name.left) + text_w <= right, "{lw} {scale}");
            // Ein Zeichen mehr passte nicht mehr.
            let one_more: String = formula
                .chars()
                .take(name.text.chars().count())
                .chain(['…'])
                .collect();
            let more_w = i64::from(METRICS.box_width(&one_more, scale));
            assert!(i64::from(name.left) + more_w > right, "{lw} {scale}");
        }
    }

    #[test]
    fn a_narrow_bar_shows_the_style_as_its_own_icon() {
        for scale in [1.0, 2.0] {
            let mut icons: Vec<Vec<Stroke>> = Vec::new();
            for style in ChartStyle::ALL {
                let mut st = state(Grid::ONE);
                st.chart_style = style;
                let wide =
                    TopBarLayout::new((1200.0 * scale) as u32, 1400, scale, METRICS, &st).unwrap();
                assert!(!wide.chart_style_short);
                let w = (500.0 * scale) as u32;
                let narrow = TopBarLayout::new(w, 1400, scale, METRICS, &st).unwrap();
                assert!(narrow.chart_style_short);
                let (nx, _, nw, _) = narrow.chart_style_box.unwrap();
                assert!(nw < wide.chart_style_box.unwrap().2);
                let mut scene = Scene::default();
                topbar_scene(&narrow, &st, None, &mut scene);
                // Kein Kürzel; das Symbol liegt im Feld und ist je Art ein
                // eigenes, der Tooltip nennt den Namen.
                assert!(!scene.labels.iter().any(|t| t.text == style.label()));
                assert!(!scene.labels.iter().any(|t| t.text == style.short_label()));
                let icon: Vec<Stroke> = scene
                    .ui_strokes
                    .into_iter()
                    .filter(|k| i64::from(k.clip.x0) == nx)
                    .collect();
                assert!(!icon.is_empty() && !icons.contains(&icon), "{style:?}");
                assert!(
                    icon.iter()
                        .all(|k| k.x0 >= nx as f32 && k.x1.max(k.x0) <= (nx + nw) as f32)
                );
                icons.push(icon);
                let tip = narrow.tooltip_at((nx + 2) as f64, 20.0 * scale, &st);
                assert!(tip.unwrap().1.ends_with(style.label()));
                // Tippen verschiebt das Feld nicht.
                let typing = TopBarState {
                    search_text: Some("SEHR LANGER SUCHTEXT"),
                    ..st.clone()
                };
                let t = TopBarLayout::new(w, 1400, scale, METRICS, &typing).unwrap();
                assert_eq!(t.chart_style_box, narrow.chart_style_box);
            }
        }
    }

    #[test]
    fn the_chart_style_field_sits_left_of_indicators_and_names_the_style() {
        let mut st = state(Grid::ONE);
        let l = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
        let (cx, cy, cw, ch) = l.chart_style_box.unwrap();
        let (ix, ..) = l.indicators_box.unwrap();
        assert!(cx + cw < ix, "links neben „Indikatoren“");
        assert_eq!(
            l.hit((cx + cw / 2) as f64, (cy + ch / 2) as f64),
            Some(TopBarHit::ChartStyle)
        );
        for style in ChartStyle::ALL {
            st.chart_style = style;
            let other = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
            // Das Feld ist so breit wie sein Name; alle anderen Felder
            // bleiben beim Wechsel stehen.
            let (ox, _, ow, _) = other.chart_style_box.unwrap();
            assert_eq!(ox + ow, cx + cw);
            assert_eq!(
                ow,
                20 + 16 + 7 + ui_width(style.label(), Face::Button, METRICS, 1.0) + 6 + 8
            );
            let rest = |l: &TopBarLayout| -> Vec<_> {
                let mut f = l.fields.clone();
                f.retain(|f| f.4 != TopBarHit::ChartStyle);
                f
            };
            assert_eq!(rest(&other), rest(&l));
            let mut scene = Scene::default();
            topbar_scene(&other, &st, None, &mut scene);
            assert!(scene.labels.iter().any(|t| t.text == style.label()));
        }
        let tip = l.tooltip_at((cx + 2) as f64, (cy + 2) as f64, &st);
        assert!(tip.is_some_and(|(_, t)| t.contains("Heikin-Ashi")));
        // Ohne Platz für „Indikatoren“ fehlt auch die Darstellung.
        let tiny = TopBarLayout::new(120, 240, 1.0, METRICS, &st).unwrap();
        assert!(tiny.chart_style_box.is_none());
    }

    #[test]
    fn everything_active_shares_one_grey_surface() {
        // Auswahl, eingeschaltete Ansicht und offenes Menü sehen gleich aus;
        // der Akzent bleibt dem Fokus im Suchfeld.
        let on = TopBarState {
            layout_open: true,
            same_size: true,
            settings_open: true,
            indicators_open: true,
            extended_hours: true,
            chart_style_open: true,
            ..state(Grid::new(2, 2).unwrap())
        };
        for lw in [1600, 1200, 900, 700] {
            let l = TopBarLayout::new(lw, 700, 1.0, METRICS, &on).unwrap();
            let mut scene = Scene::default();
            topbar_scene(&l, &on, Some(TopBarHit::Settings), &mut scene);
            assert!(!scene.overlays.iter().any(|o| o.ink == Ink::Accent));
            for &(x, y, w, h, hit) in &l.fields {
                let want = match hit {
                    TopBarHit::SymbolSearch => continue,
                    TopBarHit::BarSize(size) => size == BarSize::M5,
                    _ => true,
                };
                let backs: Vec<Ink> = scene
                    .overlays
                    .iter()
                    .filter(|o| {
                        (
                            i64::from(o.x),
                            i64::from(o.y),
                            i64::from(o.w),
                            i64::from(o.h),
                        ) == (x, y, w, h)
                    })
                    .map(|o| o.ink)
                    .collect();
                let expected = if want { vec![Ink::ActiveCell] } else { vec![] };
                assert_eq!(backs, expected, "{lw} {hit:?}");
            }
            let typing = TopBarState {
                search_text: Some(""),
                ..on.clone()
            };
            let mut scene = Scene::default();
            topbar_scene(&l, &typing, None, &mut scene);
            let accents = scene.overlays.iter().filter(|o| o.ink == Ink::Accent);
            assert_eq!(accents.count(), 1, "nur der Fokus im Suchfeld");
        }
    }

    #[test]
    fn narrow_window_never_overlaps_left_and_right_topbar_groups() {
        let st = state(Grid::ONE);
        let l = TopBarLayout::new(360, 240, 1.0, METRICS, &st).unwrap();
        for (i, a) in l.fields.iter().enumerate() {
            for b in &l.fields[i + 1..] {
                let separated = a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0;
                assert!(separated, "Überlappung: {a:?} und {b:?}");
            }
        }
    }

    #[test]
    fn layout_popover_hits_all_presets_and_sync_toggle() {
        let st = state(Grid::new(2, 2).unwrap());
        let top = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
        let pop = LayoutPopoverLayout::new(top.layout_box.unwrap(), 1200, 700, 1.0, METRICS, true)
            .unwrap();
        assert_eq!(pop.items.len(), LAYOUT_PRESETS.len() + 3);
        for &(ix, iy, _, _, want) in &pop.items {
            assert_eq!(pop.hit(ix as f64 + 4.0, iy as f64 + 4.0), Some(want));
        }
        let mut scene = Scene::default();
        layout_popover_scene(
            &pop,
            st.grid,
            GridSync {
                size: true,
                symbol: false,
                crosshair: true,
            },
            Some(LayoutPopoverHit::SyncToggle),
            &mut scene,
        );
        assert!(scene.all_labels().any(|t| t.text == "Gleiche Kerzengröße"));
        assert!(scene.all_labels().any(|t| t.text == "Gleiches Symbol"));
        assert!(
            scene
                .all_labels()
                .any(|t| t.text == "Gemeinsames Fadenkreuz")
        );

        // Auch in einem niedrigen einzeiligen 2×1-Fenster (193 px Höhe) bleiben
        // alle Presets und alle drei Sync-Schalter erreichbar.
        let short_metrics = TextMetrics {
            advance: 7.0,
            line_height: 16.0,
        };
        let top_short = TopBarLayout::new(520, 193, 1.0, short_metrics, &st).unwrap();
        let pop_short = LayoutPopoverLayout::new(
            top_short.layout_box.unwrap(),
            520,
            193,
            1.0,
            short_metrics,
            true,
        )
        .expect("Layout-Popover muss bei 193 px Höhe kompakt passen");
        assert!(pop_short.height <= 193);
        assert_eq!(pop_short.items.len(), LAYOUT_PRESETS.len() + 3);
        for &(ix, iy, _, _, want) in &pop_short.items {
            assert_eq!(pop_short.hit(ix as f64 + 4.0, iy as f64 + 4.0), Some(want));
        }
    }

    #[test]
    fn search_dropdown_is_clickable_and_stays_within_window() {
        let st = state(Grid::ONE);
        let top = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
        let choices = [
            "AAPL  Aktie · NASDAQ  APPLE INC",
            "AAP  Aktie · NYSE  ADVANCE AUTO PARTS INC",
            "AAPX  Index",
        ];
        let build = |w, h| {
            let (bar, m) = (top.height, METRICS);
            SearchDropdownLayout::new(top.symbol_box, bar, w, h, 1.0, m, SEARCH_KEYS, &choices)
        };
        let dd = build(1200, 700).unwrap();
        for (k, &(y, _)) in dd.rows.iter().enumerate() {
            assert_eq!(dd.choice_at(dd.x0 as f64 + 10.0, y as f64 + 4.0), Some(k));
        }
        assert_eq!(dd.choice_at(dd.x0 as f64 + 10.0, dd.y0 as f64 + 2.0), None);
        let foot = dd.foot.expect("Hinweis unter den Treffern");
        assert_eq!(dd.choice_at(dd.x0 as f64 + 10.0, foot as f64 + 4.0), None);
        let draw = |l: &SearchDropdownLayout, header: &str, error, choices: &[&str]| {
            let mut scene = Scene::default();
            search_dropdown_scene(l, header, error, choices, Some(0), Some(1), &mut scene);
            scene.layers[0].labels.clone()
        };
        let labels = draw(&dd, SEARCH_KEYS, false, &choices);
        // Fußzeile, zwei Zeilen mit drei Spalten und eine ohne Name.
        assert_eq!(labels.len(), 1 + 2 * 3 + 2);
        let find = |text: &str| labels.iter().find(|t| t.text == text).expect("Spalte");
        let right = |t: &Label| i64::from(t.clip.x0) + i64::from(t.clip.width);
        let (symbol, kind) = (find("AAPL"), find("Aktie · NASDAQ"));
        assert_eq!(
            (symbol.face, symbol.style),
            (Face::Title, TextStyle::Strong)
        );
        assert_eq!(kind.left, find("Aktie · NYSE").left, "gleiche Spalte");
        assert_eq!(find("Aktie · NYSE").style, TextStyle::Faint);
        assert_eq!(find(SEARCH_KEYS).style, TextStyle::Faint);
        let name = find("ADVANCE AUTO PARTS INC");
        assert!(right(name) < i64::from(find("Aktie · NYSE").clip.x0));

        // Schmal: Der Name weicht mit `…`, Art und Börse bleiben ganz.
        let narrow = build(330, 700).unwrap();
        assert!(narrow.x0 >= 0 && narrow.x0 + narrow.width <= 330);
        let labels = draw(&narrow, SEARCH_KEYS, false, &choices);
        assert!(labels.iter().any(|t| t.text == "Aktie · NYSE"));
        assert!(
            labels
                .iter()
                .any(|t| t.text.starts_with("ADV") && t.text.ends_with('…'))
        );
        // Niedrig: erst fehlt die Fußzeile, dann fehlen Treffer.
        let low = (100..400)
            .filter_map(|h| build(1200, h))
            .find(|l| l.rows.len() == choices.len())
            .unwrap();
        assert_eq!(low.foot, None);

        // Ohne Treffer steht der Hinweis allein, die Hilfe zeilenweise.
        for (header, error, lines) in [("Ungültige Eingabe", true, 1), (SEARCH_HELP, false, 6 * 2)]
        {
            let l = SearchDropdownLayout::new(
                top.symbol_box,
                top.height,
                1200,
                700,
                1.0,
                METRICS,
                header,
                &[],
            )
            .unwrap();
            assert!(l.rows.is_empty() && l.foot.is_none());
            let labels = draw(&l, header, error, &[]);
            assert_eq!(labels.len(), lines);
            assert_eq!(labels[0].style == TextStyle::Down, error);
        }
    }
}
