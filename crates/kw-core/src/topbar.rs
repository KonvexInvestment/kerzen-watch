//! Einheitliche Kopfleiste oben über das ganze Fenster:
//! Symbol-Auswahl/Suche, Kerzengrößen, Darstellung der Reihe (Kerzen,
//! Balken, …), Indikatoren, Layout-Wahl (`1×1` … `4×4`),
//! Zeitraum-Synchronisation (`alle`), Watchlist-Schalter und Einstellungen.
//!
//! ```text
//! ┌────────────────────────────────────────────────────────────────────────────────┐
//! │ [🔍 SPY ] │ 1m 5m … 1W │  ETH [Kerzen] [Indikatoren] [⊞ 2×2] [alle] │ [▤] [≡] │
//! └────────────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Ergänzend enthält dieses Modul zwei aufklappbare Menüs direkt unter der
//! Kopfleiste:
//! - [`LayoutPopoverLayout`]: grafische Raster-Vorwahlen (`1×1`, `2×1`, `1×2`,
//!   `2×2`, `3×2`, `3×3`, `4×3`, `4×4`) mit Mini-Raster-Symbolen.
//! - [`SearchDropdownLayout`]: Suchergebnisse direkt unter dem Symbolfeld,
//!   klickbar mit Maus und wählbar per ↑/↓ + Enter.

use crate::bar::BarSize;
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::chart_style::ChartStyle;
use crate::geometry::{DrawingColor, Ink, Label, Overlay, Scene, Stroke, TextStyle};
use crate::indicator_menu::INDICATORS_LABEL;
use crate::nav::normalize_scale;
use crate::raster::Grid;
use crate::text::TextMetrics;
use crate::toolbar::SYNC_LABEL;
use crate::view::PlotRect;

/// Vertikaler Innenabstand der Kopfleiste in logischen Pixeln (ergibt ca. 32 px
/// Gesamthöhe bei 16 px Zeilenhöhe).
const BAR_PAD_Y_LOGICAL: f64 = 8.0;
/// Mindestbreite des Symbolfelds in Zeichen (inkl. Suchsymbol).
const SYMBOL_MIN_CHARS: usize = 10;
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

/// Aufschrift für den Vor-/Nachbörse-Schalter in der Kopfleiste.
pub const ETH_LABEL: &str = "ETH";
/// Aufschrift für den Schalter der fortlaufenden Futures-Reihe; an der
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

/// Lage der Kopfleiste in physischen Pixeln.
#[derive(Debug, Clone, PartialEq)]
pub struct TopBarLayout {
    pub width: i64,
    pub height: i64,
    pub scale: f64,
    metrics: TextMetrics,
    pad_x: i64,
    pad_y: i64,
    /// Rechteck des Symbol-/Suchfelds `(x, y, w, h)` für die Verankerung der
    /// Suchliste darunter.
    pub symbol_box: (i64, i64, i64, i64),
    /// Rechteck des Layout-Schalters `(x, y, w, h)` für das Layout-Popover.
    pub layout_box: Option<(i64, i64, i64, i64)>,
    /// Der Layout-Schalter zeigt neben dem Icon das Raster (`2×2`); in
    /// knappen Leisten nur das Icon.
    layout_text: bool,
    /// Rechteck des Felds „Indikatoren“ für dessen Menü.
    pub indicators_box: Option<UiBox>,
    /// Rechteck des Felds der Darstellung für dessen Menü.
    pub chart_style_box: Option<UiBox>,
    /// Das Feld der Darstellung ist schmal und zeigt das Kürzel
    /// ([`ChartStyle::short_label`]).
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
        let inner_h = bar_h - sep;
        let btn_pad_y = (4.0 * scale).round().max(2.0) as i64;
        let btn_y = btn_pad_y;
        let btn_h = (inner_h - 2 * btn_pad_y).max(1);
        let gap = (4.0 * scale).round().max(2.0) as i64;
        let div_gap = (8.0 * scale).round().max(4.0) as i64;
        let icon_btn_w = (30.0 * scale).round().max(20.0) as i64;
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));

        let mut fields = Vec::with_capacity(14);
        let mut dividers = Vec::with_capacity(4);

        // Platz der linken Gruppe: Symbolfeld und aktive Kerzengröße gehen
        // den verzichtbaren Feldern rechts vor. `need(sym)` ist das rechte
        // Ende der linken Gruppe bei einem Symbolfeld der Breite `sym`.
        let size_w = |size: BarSize| text_w(size.label()) + (12.0 * scale).round() as i64;
        let search_icon_w = (18.0 * scale).round() as i64;
        let chars_w = |n: usize| (n as f64 * metrics.advance * scale).ceil() as i64;
        let sym_base = pad_x + search_icon_w + chars_w(SYMBOL_MIN_CHARS) + pad_x;
        let sym_short = pad_x + search_icon_w + chars_w(SYMBOL_SHORT_CHARS) + pad_x;
        let tail = state.bar_size.map_or(0, |s| div_gap + size_w(s));
        let need = |sym: i64| pad_x + sym + tail;

        // Breiten der Felder rechts.
        let icon_space = (18.0 * scale).round() as i64;
        let grid_label = state.grid.label();
        let layout_full = pad_x + icon_space + text_w(&grid_label) + pad_x;
        let layout_icon = pad_x + icon_space + pad_x;
        let has_sync = state.can_switch && state.grid.count() > 1;
        let sync_w = text_w(SYNC_LABEL) + 2 * pad_x;
        let iw = text_w(INDICATORS_LABEL) + 2 * pad_x;
        // Das Feld der Darstellung ist so breit wie der längste Name, damit
        // die Leiste beim Wechsel nicht springt, oder zeigt nur das Kürzel.
        let widest = |f: fn(ChartStyle) -> &'static str| {
            ChartStyle::ALL
                .iter()
                .map(|&s| text_w(f(s)))
                .max()
                .unwrap_or(0)
                + 2 * pad_x
        };
        let (full_w, short_w) = (widest(ChartStyle::label), widest(ChartStyle::short_label));
        // ETH oder „fortl.“ an derselben Stelle; beide schließen sich aus.
        let (eth_hit, eth_text) = match state.continuous {
            Some(_) => (TopBarHit::Continuous, CONTINUOUS_LABEL),
            None => (TopBarHit::ExtendedHours, ETH_LABEL),
        };
        let ew = text_w(eth_text) + (12.0 * scale).round() as i64;

        // Stufen der rechten Gruppe von voll bis knapp: die Darstellung als
        // Kürzel, ohne ETH, ohne Darstellung, der Layout-Schalter ohne Text,
        // ohne „alle“ (das steht auch im Layout-Menü). Es gilt die erste
        // Stufe, bei der Symbolfeld und aktive Kerzengröße daneben passen;
        // der volle Name der Darstellung nur mit Symbolfeld voller Breite.
        // Die Wahl hängt nicht vom getippten Text ab, damit die Leiste beim
        // Tippen nicht springt.
        #[derive(Clone, Copy)]
        struct Plan {
            /// Darstellung: `Some(kurz)` oder keine.
            style: Option<bool>,
            eth: bool,
            layout_text: bool,
            sync: bool,
            /// Symbolfeld, das daneben passen muss.
            sym: i64,
        }
        let plan = |style, eth, layout_text, sync, sym| Plan {
            style,
            eth,
            layout_text,
            sync,
            sym,
        };
        let plans = [
            plan(Some(false), true, true, true, sym_base),
            plan(Some(true), true, true, true, sym_short),
            plan(Some(true), false, true, true, sym_short),
            plan(None, false, true, true, sym_short),
            plan(None, false, false, true, sym_short),
            plan(None, false, false, false, sym_short),
        ];
        // Rechtes Ende der linken Gruppe bei einer Stufe, wie unten gelegt.
        let left_end = |p: &Plan| {
            let mut x = ww - pad_x - icon_btn_w - gap;
            if state.can_switch {
                x -= icon_btn_w + div_gap;
                if has_sync && p.sync {
                    x -= sync_w + gap;
                }
                x -= if p.layout_text {
                    layout_full
                } else {
                    layout_icon
                } + div_gap;
            }
            x -= iw + gap;
            if let Some(short) = p.style {
                x -= if short { short_w } else { full_w } + gap;
            }
            if !state.can_switch {
                x -= div_gap.saturating_sub(gap);
            } else if p.eth {
                x -= ew + div_gap;
            }
            x
        };
        let plan = plans
            .iter()
            .copied()
            .find(|p| left_end(p) >= need(p.sym))
            .unwrap_or(plans[plans.len() - 1]);

        // --- Rechte Gruppe (von rechts nach links verankert) ---
        let mut right_edge = ww - pad_x;
        // Einstellungen (immer da).
        let settings_x = right_edge - icon_btn_w;
        fields.push((settings_x, btn_y, icon_btn_w, btn_h, TopBarHit::Settings));
        right_edge = settings_x - gap;

        let mut layout_box = None;
        let mut layout_text = false;
        if state.can_switch {
            // Watchlist-Schalter.
            let list_x = right_edge - icon_btn_w;
            if list_x > pad_x {
                fields.push((list_x, btn_y, icon_btn_w, btn_h, TopBarHit::ToggleList));
                right_edge = list_x - div_gap;
                dividers.push(right_edge + div_gap / 2);
            }
            // „alle“-Schalter bei mehr als einer Zelle.
            if has_sync && plan.sync {
                let sx = right_edge - sync_w;
                if sx > pad_x {
                    fields.push((sx, btn_y, sync_w, btn_h, TopBarHit::SyncToggle));
                    right_edge = sx - gap;
                }
            }
            // Layout-Schalter (Icon + z. B. „2×2“, knapp nur das Icon).
            let lw = if plan.layout_text {
                layout_full
            } else {
                layout_icon
            };
            let lx = right_edge - lw;
            if lx > pad_x {
                layout_box = Some((lx, btn_y, lw, btn_h));
                layout_text = plan.layout_text;
                fields.push((lx, btn_y, lw, btn_h, TopBarHit::LayoutToggle));
                right_edge = lx - div_gap;
            }
        }

        // Indikatoren (auch bei Testdatei und künstlicher Reihe).
        let mut indicators_box = None;
        let ix = right_edge - iw;
        if ix > pad_x {
            indicators_box = Some((ix, btn_y, iw, btn_h));
            fields.push((ix, btn_y, iw, btn_h, TopBarHit::Indicators));
            right_edge = ix - gap;
        }
        // Darstellung links daneben, nur mit „Indikatoren“.
        let mut chart_style_box = None;
        let mut chart_style_short = false;
        if let Some(short) = plan.style
            && indicators_box.is_some()
        {
            let cw = if short { short_w } else { full_w };
            let cx = right_edge - cw;
            if cx > pad_x {
                chart_style_box = Some((cx, btn_y, cw, btn_h));
                chart_style_short = short;
                fields.push((cx, btn_y, cw, btn_h, TopBarHit::ChartStyle));
                right_edge = cx - gap;
            }
        }
        // ETH-Schalter (Vor-/Nachbörse für Aktien/ETFs, nur Live mit
        // Wechsel).
        if !state.can_switch {
            right_edge -= div_gap.saturating_sub(gap);
        } else if plan.eth {
            let ex = right_edge - ew;
            if ex > pad_x {
                fields.push((ex, btn_y, ew, btn_h, eth_hit));
                right_edge = ex - div_gap;
            }
        }

        // --- Linke Gruppe (Symbolfeld, dann Kerzengrößen) ---
        let mut left = pad_x;
        // So breit wie der Name des Charts, zwischen `SYMBOL_MIN_CHARS` und
        // `SYMBOL_MAX_CHARS` Zeichen; in Ruhe und beim Tippen gleich.
        let sym_chars = state
            .symbol
            .chars()
            .count()
            .clamp(SYMBOL_MIN_CHARS, SYMBOL_MAX_CHARS);
        let sym_text_w = chars_w(sym_chars);
        // Das Feld schrumpft bis auf `sym_short`, damit die aktive
        // Kerzengröße daneben passt; längere Texte werden gekürzt.
        let sym_room = (right_edge - left).max(0);
        let sym_w = (pad_x + search_icon_w + sym_text_w + pad_x)
            .min((sym_room - tail).max(sym_short))
            .min(sym_room);
        let symbol_box = (left, btn_y, sym_w.max(0), btn_h);
        if sym_w > 0 && state.can_switch {
            fields.push((left, btn_y, sym_w, btn_h, TopBarHit::SymbolSearch));
        }
        left += sym_w;

        if state.can_switch && left + div_gap < right_edge {
            dividers.push(left + div_gap / 2);
            left += div_gap;
            // Passen nicht alle Größen, bleibt die aktive immer sichtbar:
            // Für sie wird Platz freigehalten, bis sie steht; Größen davor,
            // die nur ohne diesen Platz passten, fallen weg.
            let field_w = size_w;
            let step = (2.0 * scale).round().max(1.0) as i64;
            let active = state.bar_size;
            let mut active_placed = false;
            for &size in &BarSize::ALL {
                let fw = field_w(size);
                let is_active = Some(size) == active;
                let reserve = match active {
                    Some(a) if !active_placed && !is_active => field_w(a) + step,
                    _ => 0,
                };
                if left + fw + reserve > right_edge {
                    if is_active || active_placed || active.is_none() {
                        break;
                    }
                    continue;
                }
                fields.push((left, btn_y, fw, btn_h, TopBarHit::BarSize(size)));
                left += fw + step;
                active_placed |= is_active;
            }
        } else if !state.can_switch
            && let Some(size) = state.bar_size
            && left + div_gap < right_edge
        {
            dividers.push(left + div_gap / 2);
            left += div_gap;
            let fw = size_w(size);
            if left + fw <= right_edge {
                fields.push((left, btn_y, fw, btn_h, TopBarHit::BarSize(size)));
            }
        }

        Some(TopBarLayout {
            width: ww,
            height: bar_h,
            scale,
            metrics,
            pad_x,
            pad_y,
            symbol_box,
            layout_box,
            layout_text,
            indicators_box,
            chart_style_box,
            chart_style_short,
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
        let text = match hit {
            TopBarHit::SymbolSearch => "Symbol suchen oder einfach tippen",
            TopBarHit::BarSize(_) => return None,
            TopBarHit::ExtendedHours => {
                if state.extended_hours {
                    "Vor-/Nachbörse Aktien (ETH ein – Klick für RTH)"
                } else {
                    "Vor-/Nachbörse Aktien (RTH – Klick für ETH)"
                }
            }
            TopBarHit::Continuous => {
                if state.continuous == Some(true) {
                    "Fortlaufende Reihe über die Rolls (ein – Klick für den Kontrakt)"
                } else {
                    "Nur der aktuelle Kontrakt (Klick für die fortlaufende Reihe)"
                }
            }
            TopBarHit::LayoutToggle => "Chart-Raster wählen (z. B. 2×2)",
            TopBarHit::SyncToggle => {
                if state.same_size {
                    "Zeitraum synchron für alle Charts (ein)"
                } else {
                    "Zeitraum für alle Charts synchronisieren"
                }
            }
            TopBarHit::ToggleList => {
                if state.list_open {
                    "Watchlist ausblenden (Befehl/Strg+L)"
                } else {
                    "Watchlist einblenden (Befehl/Strg+L)"
                }
            }
            TopBarHit::Settings => "Einstellungen (Befehl/Strg+,)",
            TopBarHit::Indicators => "Indikatoren wählen oder tippen, z. B. /sma 50",
            TopBarHit::ChartStyle => "Darstellung: Kerzen, Balken, Linie, Fläche, Heikin-Ashi",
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

pub(crate) fn push_frame(scene: &mut Scene, x: i64, y: i64, w: i64, h: i64, b: i64, ink: Ink) {
    for (rx, ry, rw, rh) in [
        (x, y, w, b),
        (x, y + h - b, w, b),
        (x, y, b, h),
        (x + w - b, y, b, h),
    ] {
        scene.overlays.extend(overlay(rx, ry, rw, rh, ink));
    }
}

/// Zeichnet die Kopfleiste in `scene`.
pub fn topbar_scene(
    l: &TopBarLayout,
    state: &TopBarState<'_>,
    hover: Option<TopBarHit>,
    scene: &mut Scene,
) {
    let sep = l.scale.round().max(1.0) as i64;
    let bar_clip = area(0, 0, l.width, l.height);
    scene
        .overlays
        .extend(overlay(0, 0, l.width, l.height, Ink::PanelBack));
    scene
        .overlays
        .extend(overlay(0, l.height - sep, l.width, sep, Ink::Axis));

    // Senkrechte Trennlinien.
    let div_margin = (7.0 * l.scale).round() as i64;
    for &dx in &l.dividers {
        scene.overlays.extend(overlay(
            dx,
            div_margin,
            sep,
            (l.height - sep - 2 * div_margin).max(1),
            Ink::Axis,
        ));
    }

    let box_h = i64::from(l.metrics.box_height(l.scale));
    let text_top = ((l.height - sep - box_h) / 2).max(0);
    let accent_h = (2.0 * l.scale).round().max(1.0) as i64;
    let sw = (1.5 * l.scale).max(1.0) as f32;

    // Symbolfeld immer zeichnen (auch im Offline-Modus als klare Anzeige).
    {
        let (sx, sy, sw_px, sh) = l.symbol_box;
        if sw_px > 0 {
            let searching = state.search_text.is_some();
            let is_hover = state.can_switch && hover == Some(TopBarHit::SymbolSearch);
            let bg = if searching {
                Ink::ActiveCell
            } else if is_hover {
                Ink::HoverBack
            } else {
                Ink::Background
            };
            scene.overlays.extend(overlay(sx, sy, sw_px, sh, bg));
            let border = if searching && state.search_invalid {
                Ink::Drawing(DrawingColor::Red)
            } else if searching {
                Ink::Accent
            } else {
                Ink::Axis
            };
            push_frame(scene, sx, sy, sw_px, sh, sep, border);

            // Lupen-Symbol links im Symbolfeld.
            let ix = sx as f64 + l.pad_x as f64 + 4.5 * l.scale;
            let iy = sy as f64 + sh as f64 * 0.5 - 1.0 * l.scale;
            let r = 3.6 * l.scale;
            let icon_ink = if searching {
                Ink::Accent
            } else {
                Ink::Crosshair
            };
            // Achteck-Kreis für die Lupe.
            let pts = [
                (0.0, -1.0),
                (0.71, -0.71),
                (1.0, 0.0),
                (0.71, 0.71),
                (0.0, 1.0),
                (-0.71, 0.71),
                (-1.0, 0.0),
                (-0.71, -0.71),
            ];
            for k in 0..pts.len() {
                let a = pts[k];
                let b = pts[(k + 1) % pts.len()];
                push_ui_line(
                    scene,
                    ix + a.0 * r,
                    iy + a.1 * r,
                    ix + b.0 * r,
                    iy + b.1 * r,
                    (1.25 * l.scale).max(1.0) as f32,
                    icon_ink,
                    bar_clip,
                );
            }
            push_ui_line(
                scene,
                ix + 0.7 * r,
                iy + 0.7 * r,
                ix + 1.85 * r,
                iy + 1.85 * r,
                sw,
                icon_ink,
                bar_clip,
            );

            let tx = sx + l.pad_x + (18.0 * l.scale).round() as i64;
            let sym_clip = area(sx, sy, sw_px - l.pad_x / 2, sh);
            // Beim Tippen zeigt das Feld das Ende mit dem Cursor; ist der
            // Text zu lang, fällt der Anfang weg (`…`), damit sichtbar
            // bleibt, was Enter übernimmt. In Ruhe bleibt der Anfang des
            // Namens, ein zu langer endet mit `…` (Bildprüfung Formeln).
            let room = sx + sw_px - l.pad_x / 2 - tx;
            let width_of = |t: &str| i64::from(l.metrics.box_width(t, l.scale));
            let (display, style) = match state.search_text {
                Some("") => ("Symbol...".to_owned(), TextStyle::Normal),
                Some(t) => (
                    tail_fit(&format!("{t}_"), room, l.metrics, l.scale),
                    if state.search_invalid {
                        TextStyle::Down
                    } else {
                        TextStyle::Crosshair
                    },
                ),
                None => (
                    crate::sidebar::shortened(state.symbol, room, width_of),
                    TextStyle::Strong,
                ),
            };
            scene
                .labels
                .extend(label(&display, tx, text_top, style, sym_clip));
        }
    }

    for &(fx, fy, fw, fh, hit) in &l.fields {
        let is_hover = hover == Some(hit);
        match hit {
            TopBarHit::SymbolSearch => {}
            TopBarHit::BarSize(size) => {
                let chosen = state.bar_size == Some(size);
                if chosen {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    scene.overlays.extend(overlay(
                        fx + (4.0 * l.scale).round() as i64,
                        l.height - sep - accent_h,
                        (fw - (8.0 * l.scale).round() as i64).max(2),
                        accent_h,
                        Ink::Accent,
                    ));
                } else if is_hover && state.can_switch {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let text = size.label();
                let tw = i64::from(l.metrics.box_width(text, l.scale));
                let style = if chosen {
                    TextStyle::Crosshair
                } else if is_hover {
                    TextStyle::Strong
                } else {
                    TextStyle::Normal
                };
                scene.labels.extend(label(
                    text,
                    fx + (fw - tw) / 2,
                    text_top,
                    style,
                    area(fx, fy, fw, fh),
                ));
            }
            TopBarHit::ExtendedHours | TopBarHit::Continuous => {
                let (active, text) = if hit == TopBarHit::Continuous {
                    (state.continuous == Some(true), CONTINUOUS_LABEL)
                } else {
                    (state.extended_hours, ETH_LABEL)
                };
                if active {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    scene.overlays.extend(overlay(
                        fx + (4.0 * l.scale).round() as i64,
                        l.height - sep - accent_h,
                        (fw - (8.0 * l.scale).round() as i64).max(2),
                        accent_h,
                        Ink::Accent,
                    ));
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let tw = i64::from(l.metrics.box_width(text, l.scale));
                let style = if active {
                    TextStyle::Crosshair
                } else if is_hover {
                    TextStyle::Strong
                } else {
                    TextStyle::Normal
                };
                scene.labels.extend(label(
                    text,
                    fx + (fw - tw) / 2,
                    text_top,
                    style,
                    area(fx, fy, fw, fh),
                ));
            }
            TopBarHit::SyncToggle => {
                let active = state.same_size;
                if active {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    scene.overlays.extend(overlay(
                        fx + (4.0 * l.scale).round() as i64,
                        l.height - sep - accent_h,
                        (fw - (8.0 * l.scale).round() as i64).max(2),
                        accent_h,
                        Ink::Accent,
                    ));
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let tw = i64::from(l.metrics.box_width(SYNC_LABEL, l.scale));
                let style = if active {
                    TextStyle::Crosshair
                } else if is_hover {
                    TextStyle::Strong
                } else {
                    TextStyle::Normal
                };
                scene.labels.extend(label(
                    SYNC_LABEL,
                    fx + (fw - tw) / 2,
                    text_top,
                    style,
                    area(fx, fy, fw, fh),
                ));
            }
            TopBarHit::Indicators => {
                if state.indicators_open {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    push_frame(scene, fx, fy, fw, fh, sep, Ink::Accent);
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let tw = i64::from(l.metrics.box_width(INDICATORS_LABEL, l.scale));
                let style = if state.indicators_open || is_hover {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Strong
                };
                scene.labels.extend(label(
                    INDICATORS_LABEL,
                    fx + (fw - tw) / 2,
                    text_top,
                    style,
                    area(fx, fy, fw, fh),
                ));
            }
            TopBarHit::ChartStyle => {
                if state.chart_style_open {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    push_frame(scene, fx, fy, fw, fh, sep, Ink::Accent);
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let text = if l.chart_style_short {
                    state.chart_style.short_label()
                } else {
                    state.chart_style.label()
                };
                let tw = i64::from(l.metrics.box_width(text, l.scale));
                let style = if state.chart_style_open || is_hover {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Strong
                };
                scene.labels.extend(label(
                    text,
                    fx + (fw - tw) / 2,
                    text_top,
                    style,
                    area(fx, fy, fw, fh),
                ));
            }
            TopBarHit::LayoutToggle => {
                if state.layout_open {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    push_frame(scene, fx, fy, fw, fh, sep, Ink::Accent);
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                // Mini-Raster-Icon (2×2 Kästchen).
                let icon_ink = if state.layout_open {
                    Ink::Accent
                } else if is_hover {
                    Ink::Drawing(DrawingColor::Gray)
                } else {
                    Ink::Crosshair
                };
                let gx = fx as f64 + l.pad_x as f64;
                let gy = fy as f64 + (fh as f64 - 11.0 * l.scale) * 0.5;
                let gsz = 11.0 * l.scale;
                draw_mini_grid(
                    scene, gx, gy, gsz, gsz, state.grid, icon_ink, l.scale, bar_clip,
                );
                // In knappen Leisten nur das Icon.
                if l.layout_text {
                    let style = if state.layout_open || is_hover {
                        TextStyle::Crosshair
                    } else {
                        TextStyle::Strong
                    };
                    scene.labels.extend(label(
                        &state.grid.label(),
                        fx + l.pad_x + (18.0 * l.scale).round() as i64,
                        text_top,
                        style,
                        area(fx, fy, fw, fh),
                    ));
                }
            }
            TopBarHit::ToggleList => {
                if state.list_open {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let icon_ink = if state.list_open {
                    Ink::Accent
                } else if is_hover {
                    Ink::Drawing(DrawingColor::Gray)
                } else {
                    Ink::Crosshair
                };
                // Seitenleisten-Symbol: Rechteck mit rechter Spalte.
                let cx = fx as f64 + fw as f64 * 0.5;
                let cy = fy as f64 + fh as f64 * 0.5;
                let hw = 6.5 * l.scale;
                let hh = 5.5 * l.scale;
                let split = cx + 1.8 * l.scale;
                push_ui_line(
                    scene,
                    cx - hw,
                    cy - hh,
                    cx + hw,
                    cy - hh,
                    sw,
                    icon_ink,
                    bar_clip,
                );
                push_ui_line(
                    scene,
                    cx + hw,
                    cy - hh,
                    cx + hw,
                    cy + hh,
                    sw,
                    icon_ink,
                    bar_clip,
                );
                push_ui_line(
                    scene,
                    cx + hw,
                    cy + hh,
                    cx - hw,
                    cy + hh,
                    sw,
                    icon_ink,
                    bar_clip,
                );
                push_ui_line(
                    scene,
                    cx - hw,
                    cy + hh,
                    cx - hw,
                    cy - hh,
                    sw,
                    icon_ink,
                    bar_clip,
                );
                push_ui_line(
                    scene,
                    split,
                    cy - hh,
                    split,
                    cy + hh,
                    sw,
                    icon_ink,
                    bar_clip,
                );
            }
            TopBarHit::Settings => {
                if state.settings_open {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::ActiveCell));
                    push_frame(scene, fx, fy, fw, fh, sep, Ink::Accent);
                } else if is_hover {
                    scene
                        .overlays
                        .extend(overlay(fx, fy, fw, fh, Ink::HoverBack));
                }
                let icon_ink = if state.settings_open {
                    Ink::Accent
                } else if is_hover {
                    Ink::Drawing(DrawingColor::Gray)
                } else {
                    Ink::Crosshair
                };
                // Drei horizontale Schieberegler-Balken.
                let cx = fx as f64 + fw as f64 * 0.5;
                let cy = fy as f64 + fh as f64 * 0.5;
                let hw = 6.0 * l.scale;
                let dy = 4.2 * l.scale;
                for (row_y, knob_x) in [(cy - dy, -2.0), (cy, 2.5), (cy + dy, -1.0)] {
                    push_ui_line(
                        scene,
                        cx - hw,
                        row_y,
                        cx + hw,
                        row_y,
                        sw,
                        icon_ink,
                        bar_clip,
                    );
                    scene.ui_strokes.push(Stroke {
                        x0: (cx + knob_x * l.scale) as f32,
                        y0: row_y as f32,
                        x1: (cx + knob_x * l.scale) as f32,
                        y1: row_y as f32,
                        width: (3.6 * l.scale).max(2.5) as f32,
                        dash: 0.0,
                        gap: 0.0,
                        ink: icon_ink,
                        alpha: 255,
                        clip: bar_clip,
                    });
                }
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

/// Aufklappbares Layout-Menü unter dem Layout-Schalter der Kopfleiste.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutPopoverLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    pad: i64,
    pad_y: i64,
    header_h: i64,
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
        let scale = normalize_scale(scale);
        let box_h = i64::from(metrics.box_height(scale));
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let normal_pad = (10.0 * scale).round() as i64;
        let normal_gap = (6.0 * scale).round() as i64;
        let normal_pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let compact_pad = (6.0 * scale).round().max(1.0) as i64;
        let compact_gap = (4.0 * scale).round().max(1.0) as i64;
        let compact_pad_y = (2.0 * scale).round().max(1.0) as i64;
        let card_w_norm = (54.0 * scale).round() as i64;
        let card_h_norm = (44.0 * scale).round() as i64;
        let card_h_compact = box_h + (20.0 * scale).round() as i64;
        let card_w_flat = (48.0 * scale).round() as i64;
        let card_h_flat = box_h + (18.0 * scale).round() as i64;

        // Reguläres 4×2-Popover; in sehr niedrigen einzeiligen Rastern (z. B.
        // 2×1 bei 193 px Höhe) schaltet das Popover auf kompakte Abstände bzw.
        // einzeilige Kartenreihe um, damit alle Presets und Sync-Schalter
        // erreichbar bleiben.
        let presets = LAYOUT_PRESETS.len() as i64;
        let candidates = [
            (
                normal_pad,
                normal_gap,
                normal_pad_y,
                4i64,
                card_w_norm,
                card_h_norm,
            ),
            (
                compact_pad,
                compact_gap,
                compact_pad_y,
                4i64,
                card_w_norm,
                card_h_compact,
            ),
            (
                compact_pad,
                compact_gap,
                compact_pad_y,
                presets,
                card_w_flat,
                card_h_flat,
            ),
        ];
        let mut chosen = None;
        for (pad, gap, pad_y, cols, card_w, card_h) in candidates {
            let header_h = box_h + 2 * pad_y;
            let rows = (presets + cols - 1) / cols;
            let grid_w = cols * card_w + (cols - 1) * gap;
            let grid_h = rows * card_h + (rows - 1) * gap;
            let sync_row_h = box_h + 2 * pad_y;
            let sync_h = if show_sync { 3 * sync_row_h + gap } else { 0 };
            let w = grid_w + 2 * pad;
            let h = header_h + pad + grid_h + sync_h + pad;
            if w <= ww && h <= wh {
                chosen = Some((
                    pad, gap, pad_y, header_h, cols, card_w, card_h, grid_w, grid_h, sync_row_h, w,
                    h,
                ));
                break;
            }
        }
        let (pad, gap, pad_y, header_h, cols, card_w, card_h, grid_w, grid_h, sync_row_h, w, h) =
            chosen?;
        let (ax, ay, aw, ah) = anchor;
        let margin = (4.0 * scale).round() as i64;
        let mx = margin.min((ww - w).max(0) / 2);
        let my = margin.min((wh - h).max(0) / 2);
        let x0 = (ax + aw - w).clamp(mx, ww - w - mx);
        let y0 = (ay + ah + (4.0 * scale).round() as i64).clamp(my, wh - h - my);

        let mut items = Vec::with_capacity(LAYOUT_PRESETS.len() + if show_sync { 3 } else { 0 });
        let grid_top = y0 + header_h + pad;
        for (i, &g) in LAYOUT_PRESETS.iter().enumerate() {
            let col = i as i64 % cols;
            let row = i as i64 / cols;
            let cx = x0 + pad + col * (card_w + gap);
            let cy = grid_top + row * (card_h + gap);
            items.push((cx, cy, card_w, card_h, LayoutPopoverHit::Grid(g)));
        }
        if show_sync {
            let sy = grid_top + grid_h + gap;
            for (k, hit) in [
                LayoutPopoverHit::SyncToggle,
                LayoutPopoverHit::SyncSymbol,
                LayoutPopoverHit::SyncCrosshair,
            ]
            .into_iter()
            .enumerate()
            {
                items.push((
                    x0 + pad,
                    sy + k as i64 * sync_row_h,
                    grid_w,
                    sync_row_h,
                    hit,
                ));
            }
        }

        Some(LayoutPopoverLayout {
            x0,
            y0,
            width: w,
            height: h,
            pad,
            pad_y,
            header_h,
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
    let pad = l.pad;
    let pad_y = l.pad_y;
    let box_h = i64::from(l.metrics.box_height(l.scale));
    let header_h = l.header_h;
    let clip = area(l.x0, l.y0, l.width, l.height);

    scene
        .overlays
        .extend(overlay(l.x0, l.y0, l.width, l.height, Ink::PanelBack));
    push_frame(scene, l.x0, l.y0, l.width, l.height, sep, Ink::Axis);
    scene
        .overlays
        .extend(overlay(l.x0, l.y0 + header_h, l.width, sep, Ink::Axis));
    scene.labels.extend(label(
        "Layout wählen",
        l.x0 + pad,
        l.y0 + pad_y,
        TextStyle::Strong,
        clip,
    ));

    for &(ix, iy, iw, ih, hit) in &l.items {
        let is_hover = hover == Some(hit);
        match hit {
            LayoutPopoverHit::Grid(g) => {
                let chosen = g == current;
                let bg = if chosen {
                    Ink::ActiveCell
                } else if is_hover {
                    Ink::HoverBack
                } else {
                    Ink::Background
                };
                scene.overlays.extend(overlay(ix, iy, iw, ih, bg));
                push_frame(
                    scene,
                    ix,
                    iy,
                    iw,
                    ih,
                    sep,
                    if chosen { Ink::Accent } else { Ink::Axis },
                );
                let pad_b = if ih >= (42.0 * l.scale).round() as i64 {
                    (3.0 * l.scale).round() as i64
                } else {
                    (2.0 * l.scale).round().max(1.0) as i64
                };
                let label_y = iy + ih - box_h - pad_b;
                let avail_icon = (label_y - iy - (4.0 * l.scale).round() as i64).max(0) as f64;
                let icon_h = avail_icon.min(16.0 * l.scale);
                let icon_w = (icon_h * 1.5).min(24.0 * l.scale);
                let gx = ix as f64 + (iw as f64 - icon_w) * 0.5;
                let gy = iy as f64 + ((label_y - iy) as f64 - icon_h) * 0.5;
                let icon_ink = if chosen {
                    Ink::Accent
                } else if is_hover {
                    Ink::Drawing(DrawingColor::Gray)
                } else {
                    Ink::Crosshair
                };
                draw_mini_grid(scene, gx, gy, icon_w, icon_h, g, icon_ink, l.scale, clip);
                let text = g.label();
                let tw = i64::from(l.metrics.box_width(&text, l.scale));
                scene.labels.extend(label(
                    &text,
                    ix + (iw - tw) / 2,
                    label_y,
                    if chosen {
                        TextStyle::Crosshair
                    } else {
                        TextStyle::Normal
                    },
                    area(ix, iy, iw, ih),
                ));
            }
            LayoutPopoverHit::SyncToggle
            | LayoutPopoverHit::SyncSymbol
            | LayoutPopoverHit::SyncCrosshair => {
                if is_hover {
                    scene
                        .overlays
                        .extend(overlay(ix, iy, iw, ih, Ink::HoverBack));
                }
                let (on, caption) = match hit {
                    LayoutPopoverHit::SyncToggle => (sync.size, "Zeitraum synchron (alle)"),
                    LayoutPopoverHit::SyncSymbol => (sync.symbol, "Symbol synchron"),
                    LayoutPopoverHit::SyncCrosshair => (sync.crosshair, "Fadenkreuz synchron"),
                    LayoutPopoverHit::Grid(_) => unreachable!(),
                };
                let mark = if on { "●" } else { "○" };
                let text = format!("{mark} {caption}");
                scene.labels.extend(label(
                    &text,
                    ix + (6.0 * l.scale).round() as i64,
                    iy + pad_y,
                    if on {
                        TextStyle::Crosshair
                    } else {
                        TextStyle::Normal
                    },
                    area(ix, iy, iw, ih),
                ));
            }
        }
    }
}

/// Aufklappbare Suchliste direkt unter dem Symbolfeld der Kopfleiste.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDropdownLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    row_h: i64,
    pad_x: i64,
    pad_y: i64,
    scale: f64,
    metrics: TextMetrics,
    /// Klickbare Trefferzeilen `(y_top, choice_index)`.
    rows: Vec<(i64, usize)>,
}

impl SearchDropdownLayout {
    /// Baut die Suchliste unter `symbol_box`. `rows_count` ist die Zahl der
    /// klickbaren Trefferzeilen; ohne Treffer zeigt das Feld eine kurze
    /// Hilfe- oder Hinweiszeile.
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
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let row_h = box_h + 2 * pad_y;
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));

        let mut max_w = symbol_box.2.max(text_w(header_text) + 2 * pad_x);
        for &c in choice_texts {
            max_w = max_w.max(text_w(c) + 3 * pad_x);
        }
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let margin = (4.0 * scale).round() as i64;
        let w = max_w.min((ww - 2 * margin).max(0));
        if w <= 2 * pad_x || bar_bottom >= wh {
            return None;
        }
        let mx = margin.min((ww - w).max(0) / 2);
        let x0 = symbol_box.0.clamp(mx, ww - w - mx);
        let y0 = bar_bottom;
        let avail_h = (wh - y0 - margin).max(0);
        let sep = scale.round().max(1.0) as i64;
        let head_h = if header_text.is_empty() {
            0
        } else {
            row_h + sep
        };
        if avail_h < head_h.max(row_h) {
            return None;
        }
        let max_rows = ((avail_h - head_h) / row_h).max(0) as usize;
        let shown = choice_texts.len().min(max_rows);
        let mut rows = Vec::with_capacity(shown);
        for idx in 0..shown {
            rows.push((y0 + head_h + idx as i64 * row_h, idx));
        }
        let h = (head_h + shown as i64 * row_h + sep).min(avail_h);
        Some(SearchDropdownLayout {
            x0,
            y0,
            width: w,
            height: h,
            row_h,
            pad_x,
            pad_y,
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
    let clip = area(l.x0, l.y0, l.width, l.height);
    scene
        .overlays
        .extend(overlay(l.x0, l.y0, l.width, l.height, Ink::PanelBack));
    push_frame(scene, l.x0, l.y0, l.width, l.height, sep, Ink::Axis);

    if !header_text.is_empty() {
        let style = if header_error {
            TextStyle::Down
        } else {
            TextStyle::Normal
        };
        scene.labels.extend(label(
            header_text,
            l.x0 + l.pad_x,
            l.y0 + l.pad_y,
            style,
            area(l.x0, l.y0, l.width - l.pad_x, l.row_h),
        ));
        if !l.rows.is_empty() {
            scene
                .overlays
                .extend(overlay(l.x0, l.y0 + l.row_h, l.width, sep, Ink::Axis));
        }
    }

    let accent_w = (2.0 * l.scale).round().max(1.0) as i64;
    for &(ry, idx) in &l.rows {
        let Some(&text) = choice_texts.get(idx) else {
            continue;
        };
        let is_sel = selected == Some(idx);
        let is_hover = hover == Some(idx);
        if is_sel {
            scene.overlays.extend(overlay(
                l.x0 + sep,
                ry,
                l.width - 2 * sep,
                l.row_h,
                Ink::ActiveCell,
            ));
            scene
                .overlays
                .extend(overlay(l.x0 + sep, ry, accent_w, l.row_h, Ink::Accent));
        } else if is_hover {
            scene.overlays.extend(overlay(
                l.x0 + sep,
                ry,
                l.width - 2 * sep,
                l.row_h,
                Ink::HoverBack,
            ));
        }
        let style = if is_sel || is_hover {
            TextStyle::Crosshair
        } else {
            TextStyle::Strong
        };
        scene.labels.extend(label(
            text,
            l.x0 + l.pad_x + accent_w,
            ry + l.pad_y,
            style,
            area(l.x0, ry, l.width - l.pad_x, l.row_h),
        ));
    }
    let _ = clip;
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
    fn the_smallest_stacked_window_keeps_the_size_and_drops_extras() {
        // Gestapeltes 1×2-Live-Raster in der kleinsten Fensterbreite
        // (398 logische px), 5m aktiv: ETH, Darstellung und der Text des
        // Layout-Schalters weichen, Kerzengröße und Indikatoren bleiben.
        let st = TopBarState {
            bar_size: Some(BarSize::M5),
            ..state(Grid::new(1, 2).unwrap())
        };
        for scale in [1.0, 2.0] {
            let w = (398.0 * scale) as u32;
            let l = TopBarLayout::new(w, 1400, scale, METRICS, &st).unwrap();
            let hits: Vec<TopBarHit> = l.fields.iter().map(|f| f.4).collect();
            assert!(hits.contains(&TopBarHit::BarSize(BarSize::M5)), "{hits:?}");
            assert!(hits.contains(&TopBarHit::Indicators));
            assert!(hits.contains(&TopBarHit::LayoutToggle));
            assert!(!hits.contains(&TopBarHit::ExtendedHours));
            assert!(l.chart_style_box.is_none());
            assert!(!l.layout_text);
            let mut scene = Scene::default();
            topbar_scene(&l, &st, None, &mut scene);
            assert!(!scene.labels.iter().any(|t| t.text == "1×2"));
            // Breit: alles mit Text.
            let wide =
                TopBarLayout::new((1200.0 * scale) as u32, 1400, scale, METRICS, &st).unwrap();
            assert!(wide.layout_text);
            let mut scene = Scene::default();
            topbar_scene(&wide, &st, None, &mut scene);
            assert!(scene.labels.iter().any(|t| t.text == "1×2"));
        }
    }

    #[test]
    fn the_continuous_switch_takes_the_place_of_eth_and_yields_like_it() {
        // Futures-Wurzel: „fortl.“ statt ETH, an derselben Stelle vor der
        // Darstellung; aktiv mit Akzent, im knappen Fenster weicht es wie
        // ETH vor der aktiven Kerzengröße.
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
                .find(|t| t.text == CONTINUOUS_LABEL)
                .unwrap();
            assert_eq!(
                text.style,
                if on {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                }
            );
            assert!(!scene.labels.iter().any(|t| t.text == ETH_LABEL));
            // Knapp: wie ETH weg, die aktive Kerzengröße bleibt.
            let narrow = (398.0 * scale) as u32;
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
        // `SYMBOL_MAX_CHARS` Zeichen, in Ruhe und beim Tippen gleich breit.
        let formula = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0.1234+1000.5";
        for scale in [1.0, 2.0] {
            let w = (900.0 * scale) as u32;
            let rest = TopBarState {
                symbol: formula,
                ..state(Grid::ONE)
            };
            let l = TopBarLayout::new(w, 1400, scale, METRICS, &rest).unwrap();
            let chars_w = |n: usize| (n as f64 * METRICS.advance * scale).ceil() as i64;
            let field = 2 * l.pad_x + (18.0 * scale).round() as i64 + chars_w(SYMBOL_MAX_CHARS);
            assert_eq!(l.symbol_box.2, field, "{scale}");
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
        // Bis `SYMBOL_MIN_CHARS` Zeichen wie bisher: das Feld für 10
        // Zeichen; auch ein langer getippter Text verschiebt nichts.
        for scale in [1.0, 2.0] {
            let w = (1200.0 * scale) as u32;
            for symbol in ["SPY", "BRK B", "ESZ6@CME", "ABCDEFGHIJ"] {
                let rest = TopBarState {
                    symbol,
                    ..state(Grid::new(2, 2).unwrap())
                };
                let l = TopBarLayout::new(w, 1400, scale, METRICS, &rest).unwrap();
                let chars_w = |n: usize| (n as f64 * METRICS.advance * scale).ceil() as i64;
                let field = 2 * l.pad_x + (18.0 * scale).round() as i64 + chars_w(10);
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
    fn a_narrow_bar_shows_the_style_as_a_short_label() {
        let mut st = state(Grid::ONE);
        st.chart_style = ChartStyle::HeikinAshi;
        for scale in [1.0, 2.0] {
            let wide =
                TopBarLayout::new((1200.0 * scale) as u32, 1400, scale, METRICS, &st).unwrap();
            assert!(!wide.chart_style_short);
            let narrow =
                TopBarLayout::new((500.0 * scale) as u32, 1400, scale, METRICS, &st).unwrap();
            assert!(narrow.chart_style_short);
            let (_, _, nw, _) = narrow.chart_style_box.unwrap();
            assert!(nw < wide.chart_style_box.unwrap().2);
            let mut scene = Scene::default();
            topbar_scene(&narrow, &st, None, &mut scene);
            assert!(scene.labels.iter().any(|t| t.text == "HA"));
            assert!(!scene.labels.iter().any(|t| t.text == "Heikin-Ashi"));
            // Tippen verschiebt das Feld nicht.
            let typing = TopBarState {
                search_text: Some("SEHR LANGER SUCHTEXT"),
                ..st.clone()
            };
            let t =
                TopBarLayout::new((500.0 * scale) as u32, 1400, scale, METRICS, &typing).unwrap();
            assert_eq!(t.chart_style_box, narrow.chart_style_box);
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
        // So breit wie der längste Name: gleich für jede Darstellung.
        assert_eq!(cw, i64::from(METRICS.box_width("Heikin-Ashi", 1.0)) + 16);
        for style in ChartStyle::ALL {
            st.chart_style = style;
            let other = TopBarLayout::new(1200, 700, 1.0, METRICS, &st).unwrap();
            assert_eq!(other.chart_style_box, l.chart_style_box);
            let mut scene = Scene::default();
            topbar_scene(&other, &st, None, &mut scene);
            assert!(scene.labels.iter().any(|t| t.text == style.label()));
        }
        // Offen: Rahmen in Akzentfarbe.
        st.chart_style_open = true;
        let mut scene = Scene::default();
        topbar_scene(&l, &st, None, &mut scene);
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Accent && i64::from(o.x) == cx)
        );
        let tip = l.tooltip_at((cx + 2) as f64, (cy + 2) as f64, &st);
        assert!(tip.is_some_and(|(_, t)| t.contains("Heikin-Ashi")));
        // Ohne Platz für „Indikatoren“ fehlt auch die Darstellung.
        let tiny = TopBarLayout::new(120, 240, 1.0, METRICS, &st).unwrap();
        assert!(tiny.chart_style_box.is_none());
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
        assert!(
            scene
                .all_labels()
                .any(|t| t.text.contains("Zeitraum synchron"))
        );
        assert!(
            scene
                .all_labels()
                .any(|t| t.text.contains("Symbol synchron"))
        );
        assert!(
            scene
                .all_labels()
                .any(|t| t.text.contains("Fadenkreuz synchron"))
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
            "AAPL      STK NASDAQ   APPLE INC",
            "AAP       STK NYSE     ADVANCE",
        ];
        let dd = SearchDropdownLayout::new(
            top.symbol_box,
            top.height,
            1200,
            700,
            1.0,
            METRICS,
            "Suche: AAP",
            &choices,
        )
        .unwrap();
        assert_eq!(
            dd.choice_at(dd.x0 as f64 + 10.0, dd.rows[0].0 as f64 + 4.0),
            Some(0)
        );
        assert_eq!(
            dd.choice_at(dd.x0 as f64 + 10.0, dd.rows[1].0 as f64 + 4.0),
            Some(1)
        );
        assert_eq!(dd.choice_at(dd.x0 as f64 + 10.0, dd.y0 as f64 + 2.0), None);
        let mut scene = Scene::default();
        search_dropdown_scene(
            &dd,
            "Suche: AAP",
            false,
            &choices,
            Some(0),
            Some(1),
            &mut scene,
        );
        assert_eq!(scene.all_labels().count(), 3);
    }
}
