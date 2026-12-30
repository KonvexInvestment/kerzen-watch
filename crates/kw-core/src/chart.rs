//! Aufteilung des Fensters und Bild mit Achsen und Fadenkreuz (Plan S4).
//!
//! ```text
//! ┌────────────────────────────┬────────┐
//! │ Fläche (Kerzen)            │ Preis- │
//! │  O … H … L … C …           │ achse  │
//! ├────────────────────────────┴────────┤
//! │ Zeitachse                           │
//! └─────────────────────────────────────┘
//! ```
//!
//! Die Preisachse ist so breit wie der längste Preis, der in dieser Reihe
//! vorkommen kann ([`price_chars`]); sie springt also beim Verschieben nicht.
//! Die Zeitachse ist eine Textzeile hoch und reicht unter der Preisachse
//! bis zum rechten Rand. Beide Trennlinien sind 1 px breit; die senkrechte
//! endet an der Zeitachse. Ist das Fenster kleiner als die Achsen, ist die
//! Fläche leer, und es wird nichts gezeichnet.
//!
//! Die Texte des Fadenkreuzes bleiben vollständig: Passen die Werte nicht
//! in eine Zeile über der Fläche, stehen sie in zwei oder vier Zeilen;
//! passt die Zeit nicht in die Breite des Fensters, steht sie in zwei
//! Zeilen, und ihr Kasten wächst nach oben über die Fläche. Ab der
//! Mindestgröße [`min_window_logical`] passt so jeder Text in seinen
//! Ausschnitt (Codex S4 R1).
//!
//! Name, Werte, Zustand und Linientexte stehen ohne sichtbaren Kasten auf
//! dem Grund des Charts ([`plot_text`]). An den Achsen haben Kurs, Linien
//! und Fadenkreuz Schilder in einer Form.

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;

use crate::bar::{Bar, BarSize};
use crate::chart_style::{self, ChartStyle, SeriesLook};
use crate::continuous::RollMark;
use crate::crosshair::{self, PriceStats, legend_parts};
use crate::decimal::{MAX_DECIMALS, Tick};
use crate::drawings::{self, DrawingLayer};
use crate::geometry::{
    Column, Direction, Face, Hint, Ink, Label, Overlay, Scene, Target, TargetTag, TextStyle,
};
use crate::indicators::yearly_open::YearOpen;
use crate::instrument::InstrumentKind;
use crate::nav::normalize_scale;
use crate::option_view::{self, OptionDecor};
use crate::price_axis::price_axis;
use crate::price_format::PriceFormat;
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL, LineKind, PriceLine};
use crate::roll_view;
use crate::studies::{self, StudyLayer};
use crate::text::TextMetrics;
use crate::time_axis::TimeIndex;
use crate::topbar::UiBox;
use crate::ui::Control;
use crate::view::{PRICE_PADDING, PlotRect, Viewport};

pub(crate) mod plot_text;

use plot_text::{
    Notice, Piece, PlotText, axis_tag, line_pieces, name_pieces, piece, tag_price, time_tag,
    value_pieces,
};

/// Innenabstand der Achsen und Kästen in logischen Pixeln.
pub const PAD_X_LOGICAL: f64 = 8.0;
pub const PAD_Y_LOGICAL: f64 = 4.0;

/// Höchstens so viele Zeichen breit darf die Preisachse einer geladenen Reihe
/// im Automatikmodus sein. Reihen mit längeren Preisen weist die Prüfung beim
/// Laden ab; manuelles Herauszoomen darf die Anzeige darüber hinaus verbreitern.
pub const MAX_PRICE_CHARS: usize = 24;

/// Untergrenze der Fenstergröße in logischen Pixeln.
pub const MIN_WINDOW_LOGICAL: (f64, f64) = (360.0, 240.0);
/// Untergrenze einer Zelle im Raster ([`crate::raster`]) in logischen
/// Pixeln: kleiner als ein Fenster, damit 4 × 4 Charts auf einen
/// Laptop-Bildschirm passen; die Texte des Fadenkreuzes bleiben ganz
/// ([`min_cell_logical`]).
pub const MIN_CELL_LOGICAL: (f64, f64) = (240.0, 160.0);

/// Ab dieser Fläche in logischen Pixeln bekommen die Texte in ihr mehr Luft
/// ([`ChartLayout::is_roomy`]).
const ROOMY_LOGICAL: (f64, f64) = (440.0, 280.0);

/// Aufteilung eines Fensters von `width × height` physischen Pixeln.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartLayout {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Fläche der Kerzen, links oben im Fenster.
    pub plot: PlotRect,
    /// Höhe eines Textkastens.
    pub box_h: u32,
    pub pad_x: u32,
    pub pad_y: u32,
    /// Zahl der sichtbaren Unterflächen zwischen Kerzenfläche und
    /// Zeitachse ([`Self::with_panes`]); jede mit einer Trennlinie darüber.
    pub panes: u32,
    /// Höhe einer Unterfläche ohne Trennlinie.
    pub pane_h: u32,
}

/// Anteil einer Unterfläche an der Höhe über der Zeitachse.
pub const PANE_SHARE: f64 = 0.2;
/// Eine Unterfläche ist mindestens so viele Textzeilen hoch, sonst fehlt sie.
pub const PANE_MIN_ROWS: u32 = 3;

impl ChartLayout {
    /// Aufteilung für ein Fenster; die Skalierung wird wie im Navigator
    /// begrenzt.
    pub fn new(
        width: u32,
        height: u32,
        scale: f64,
        metrics: TextMetrics,
        price_chars: usize,
    ) -> ChartLayout {
        let scale = normalize_scale(scale);
        let box_h = metrics.box_height(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as u32;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as u32;
        let text_w_f = (price_chars as f64 * metrics.advance * scale).ceil();
        let text_w = if text_w_f.is_finite() && text_w_f < f64::from(u32::MAX) {
            text_w_f as u32
        } else {
            u32::MAX
        };
        let axis_w = text_w.saturating_add(2 * pad_x + 1);
        let axis_h = box_h.saturating_add(2 * pad_y + 1);
        ChartLayout {
            width,
            height,
            scale,
            plot: PlotRect {
                x0: 0,
                y0: 0,
                width: width.saturating_sub(axis_w),
                height: height.saturating_sub(axis_h),
            },
            box_h,
            pad_x,
            pad_y,
            panes: 0,
            pane_h: 0,
        }
    }

    /// Mit `count` Unterflächen unter der Kerzenfläche. Jede nimmt
    /// [`PANE_SHARE`] der Höhe über der Zeitachse, aber die Kerzenfläche
    /// behält mindestens `keep_plot` Pixel, damit die Texte des
    /// Fadenkreuzes passen ([`min_window_logical`]). Es bleiben so viele
    /// Flächen in Auswahlreihenfolge sichtbar, wie mit mindestens
    /// [`PANE_MIN_ROWS`] Textzeilen passen. Der Rest steht in der Legende.
    pub fn with_panes(mut self, count: usize, keep_plot: u32) -> ChartLayout {
        let avail = self.plot.height;
        let room = avail.saturating_sub(keep_plot);
        let minimum = PANE_MIN_ROWS.saturating_mul(self.box_h);
        let fits = room / minimum.saturating_add(1);
        let count = u32::try_from(count).unwrap_or(0).min(fits);
        if count == 0 || !self.plot.is_drawable() {
            return self;
        }
        let share = (f64::from(avail) * PANE_SHARE).round() as u32;
        let pane_h = share.max(minimum).min(room / count - 1);
        self.panes = count;
        self.pane_h = pane_h;
        self.plot.height = avail - count * (pane_h + 1);
        self
    }

    /// `true`, wenn die Fläche Platz für die großen Abstände der Texte hat;
    /// kleine Zellen im Raster bleiben eng. Zählt die Unterflächen mit,
    /// damit ein Oszillator die Legende nicht verschiebt.
    pub(crate) fn is_roomy(&self) -> bool {
        let height = f64::from(self.plot.height) + f64::from(self.strip());
        f64::from(self.plot.width) >= ROOMY_LOGICAL.0 * self.scale
            && height >= ROOMY_LOGICAL.1 * self.scale
    }

    /// Höhe aller Unterflächen samt ihren Trennlinien.
    pub fn strip(&self) -> u32 {
        self.panes * (self.pane_h + 1)
    }

    /// Zeile der Trennlinie über der Zeitachse: unter der Kerzenfläche und
    /// den Unterflächen.
    pub fn time_top(&self) -> i64 {
        i64::from(self.plot.y0) + i64::from(self.plot.height) + i64::from(self.strip())
    }

    /// Unterfläche `k` (ohne Trennlinie), so breit wie die Kerzenfläche.
    pub fn pane_rect(&self, k: u32) -> Option<PlotRect> {
        (k < self.panes).then(|| PlotRect {
            x0: self.plot.x0,
            y0: self.plot.y0.saturating_add(
                i32::try_from(self.plot.height + 1 + k * (self.pane_h + 1)).unwrap_or(i32::MAX),
            ),
            width: self.plot.width,
            height: self.pane_h,
        })
    }

    /// `true`, wenn `(x, y)` (physisch, lokal in der Zelle) auf der Preisachse
    /// liegt (ab der senkrechten Trennlinie bis zum rechten Rand, über der
    /// Zeitachse).
    pub fn on_price_axis(&self, x: f64, y: f64) -> bool {
        if !self.plot.is_drawable() || !(x.is_finite() && y.is_finite()) {
            return false;
        }
        let px1 = f64::from(self.plot.x0) + f64::from(self.plot.width);
        let py0 = f64::from(self.plot.y0);
        let py1 = py0 + f64::from(self.plot.height);
        x >= px1 && x < f64::from(self.width) && y >= py0 && y < py1
    }

    /// Rechteck `(x, y, w, h)` (physisch, lokal in der Zelle) der Ecke unter
    /// der Preisachse für die Schaltfläche „Auto“ bei manueller Preisskala.
    pub fn auto_button(&self) -> Option<(i64, i64, i64, i64)> {
        if !self.plot.is_drawable() {
            return None;
        }
        let x = i64::from(self.plot.x0) + i64::from(self.plot.width) + 1;
        let y = self.time_top() + 1;
        let w = i64::from(self.width) - x;
        let h = i64::from(self.height) - y;
        (w > 0 && h > 0).then_some((x, y, w, h))
    }

    /// Rechtecke `(x, y, w, h)` der Skalen-Schaltflächen (`Log` und ggf. `Auto`)
    /// in der Ecke unter der Preisachse. Ohne `show_log` entspricht `auto`
    /// genau [`Self::auto_button`].
    pub fn scale_buttons(&self, show_auto: bool, show_log: bool) -> ScaleButtons {
        let Some((cx, cy, cw, ch)) = self.auto_button() else {
            return ScaleButtons::default();
        };
        match (show_log, show_auto) {
            (false, false) => ScaleButtons::default(),
            (false, true) => ScaleButtons {
                log: None,
                auto: Some((cx, cy, cw, ch)),
            },
            (true, false) => ScaleButtons {
                log: Some((cx, cy, cw, ch)),
                auto: None,
            },
            (true, true) => {
                // Sehr schmale Achse (< 24 px): „Auto“ hat Vorrang, damit die
                // manuelle Skala immer zurücksetzbar bleibt.
                if cw < 24 {
                    ScaleButtons {
                        log: None,
                        auto: Some((cx, cy, cw, ch)),
                    }
                } else {
                    // 3:4-Verhältnis passend zu „Log“ (3) und „Auto“ (4).
                    let lw = ((cw - 1) * 3) / 7;
                    let aw = cw - lw - 1;
                    ScaleButtons {
                        log: Some((cx, cy, lw, ch)),
                        auto: Some((cx + lw + 1, cy, aw, ch)),
                    }
                }
            }
        }
    }
}

/// Rechtecke der Skalen-Schaltflächen (`Log` / `Auto`) unter der Preisachse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScaleButtons {
    pub log: Option<(i64, i64, i64, i64)>,
    pub auto: Option<(i64, i64, i64, i64)>,
}

/// Zeichen des längsten Preises, der in dieser Reihe an der Achse stehen
/// kann, mit den Stellen des Ticks. Die Ansicht reicht nach
/// [`Viewport::fit_prices`] höchstens um den Rand der ganzen Spanne und
/// zwei Ticks über die Kerzen hinaus; ein Minus zählt nur, wenn sie so
/// unter 0 reichen kann (Codex S4 R2). Nicht begrenzt; mehr als
/// [`MAX_PRICE_CHARS`] weist die Prüfung beim Laden ab.
pub fn price_chars(bars: &[Bar], tick: Option<Tick>) -> usize {
    price_chars_of(&PriceStats::of(bars, tick), tick)
}

/// Wie [`price_chars`], aus den Kennzahlen der Reihe.
pub fn price_chars_of(stats: &PriceStats, tick: Option<Tick>) -> usize {
    let decimals = tick.map_or(MAX_DECIMALS, |t| t.decimals());
    let (lo, hi) = stats.range().unwrap_or((0.0, 1.0));
    let tick_f = tick.map_or(0.0, |t| t.value());
    // Rand wie in `fit_prices`; dazu 4 statt 2 Ticks und ein relativer
    // Spielraum weit über jedem Rundungsfehler.
    let pad = (hi / 2.0 - lo / 2.0) * (2.0 * PRICE_PADDING);
    let slack = 4.0 * tick_f + hi.abs().max(lo.abs()) * 1e-12;
    let (lowest, highest) = (lo - pad - slack, hi + pad + slack);
    // Jeder Wert der Ansicht liegt zwischen beiden Enden; sein Text ist
    // höchstens so lang wie der längere der beiden, je mit Vorzeichen
    // (Codex S4 R3).
    // Bei Anleihe-Futures in Zweiunddreißigsteln (`112'16.5`).
    let format = PriceFormat::with_decimals(tick, decimals);
    let chars = |x: f64| format.chars(x) + usize::from(x < 0.0);
    chars(lowest).max(chars(highest))
}

/// Zeichen des längsten Preises im sichtbaren Bereich `lo..=hi` (etwa bei
/// manueller Preisskala, wenn der Bereich über die Kerzen hinausgeht).
pub fn price_chars_for_range(lo: f64, hi: f64, tick: Option<Tick>) -> usize {
    if !(lo.is_finite() && hi.is_finite()) {
        return 0;
    }
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let decimals = tick.map_or(MAX_DECIMALS, |t| t.decimals());
    let format = PriceFormat::with_decimals(tick, decimals);
    // Rundungsspielraum an den Enden (z. B. 99,999 → 100,00).
    let round_slack = match format {
        PriceFormat::Decimal(d) => 10_f64.powi(-(d.min(MAX_DECIMALS) as i32)),
        PriceFormat::ThirtySeconds { parts } => 1.0 / f64::from(32 * parts.max(1)),
    };
    let slack = round_slack + hi.abs().max(lo.abs()) * 1e-12;
    let chars = |x: f64| format.chars((x.abs() + slack).min(f64::MAX)) + usize::from(x < 0.0);
    chars(lo).max(chars(hi))
}

/// Kleinste Fenstergröße in logischen Pixeln, bei der jeder Text des
/// Fadenkreuzes ganz in seinen Ausschnitt passt: Preisachse und vier
/// Zeilen Werte nebeneinander, zwei Zeilen Zeit in der Breite, Zeitachse,
/// vier Zeilen Werte und eine weitere Zeile Zeit übereinander. Dazu
/// Spielraum für das Runden auf physische Pixel; mindestens
/// [`MIN_WINDOW_LOGICAL`].
pub fn min_window_logical(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    let (w, h) = text_min(price_chars, legend_part_chars, time_line_chars, metrics);
    (w.max(MIN_WINDOW_LOGICAL.0), h.max(MIN_WINDOW_LOGICAL.1))
}

/// Wie [`min_window_logical`], für eine Zelle im Raster: mindestens
/// [`MIN_CELL_LOGICAL`].
pub fn min_cell_logical(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    let (w, h) = text_min(price_chars, legend_part_chars, time_line_chars, metrics);
    (w.max(MIN_CELL_LOGICAL.0), h.max(MIN_CELL_LOGICAL.1))
}

/// Platz für die Texte des Fadenkreuzes, ohne Untergrenze.
fn text_min(
    price_chars: usize,
    legend_part_chars: usize,
    time_line_chars: usize,
    metrics: TextMetrics,
) -> (f64, f64) {
    const SLACK: f64 = 4.0;
    let (adv, line) = (metrics.advance, metrics.line_height);
    let axis_w = price_chars as f64 * adv + 2.0 * PAD_X_LOGICAL + 1.0;
    let legend_w = legend_part_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let time_w = time_line_chars as f64 * adv + 2.0 * PAD_X_LOGICAL;
    let w = (axis_w + legend_w).max(time_w) + SLACK;
    let axis_h = line + 2.0 * PAD_Y_LOGICAL + 1.0;
    let h = axis_h + 4.0 * line + 2.0 * PAD_Y_LOGICAL + line + SLACK;
    (w, h)
}

/// Schaltfläche „Auto“ in der Ecke unter der Preisachse (nur bei manueller
/// Preisskala).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AutoButton {
    /// Manuelle Preisskala aktiv.
    Shown,
    /// Manuelle Preisskala aktiv, Maus über der Schaltfläche.
    Hovered,
}

/// Schaltfläche „Log“ in der Ecke unter der Preisachse (logarithmische Skala).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogButton {
    pub active: bool,
    pub hovered: bool,
}

/// Schaltfläche „»“ unten rechts in der Kerzenfläche (zur neuesten Kerze
/// springen, wenn sie aus dem Bild geschoben wurde).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JumpButton {
    Shown,
    Hovered,
}

/// Aktuelle Preislinie, Preis-Badge auf der Achse und optional Kerzen-Countdown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastPrice<'a> {
    /// Aktueller IB-Handel außerhalb der regulären Sitzung. Nur Anzeige,
    /// weder der Schluss der letzten Kerze noch ein Wert für Indikatoren.
    pub premarket: Option<f64>,
    /// Restzeit der laufenden Intraday-Kerze (`"04:12"` / `"1:05:30"`).
    pub countdown: Option<&'a str>,
}

/// Mindestzeichenzahl der Preisachse, damit ein laufender Kerzen-Countdown
/// (`MM:SS` bzw. `H:MM:SS`) in die Achsenspalte passt; `0` bei `1D`/`1W`.
/// Auch `1h` beginnt bei `1:00:00` (7 Zeichen).
pub fn countdown_min_chars(bar_size: BarSize) -> usize {
    if bar_size.is_dated() {
        0
    } else if bar_size.seconds() >= 3600 {
        7
    } else {
        5
    }
}

/// Sitzungs- und Zeitrahmen-Kontext einer Reihe für Kerzenende ([`bar_end_time`]),
/// Kerzen-Countdown ([`bar_countdown_session`]) und Fadenkreuz-Sync ([`sync_column`]).
#[derive(Debug, Clone)]
pub struct BarContext<'a> {
    pub bar_size: BarSize,
    pub kind: InstrumentKind,
    pub currency: &'a str,
    pub zone: &'a TimeZone,
    pub extended_hours: bool,
    pub weekend_from: Option<i64>,
    pub weekend_end: Option<i64>,
    /// Echte IB-Handelszeiten (`liquidHours`/`tradingHours`), sofern vom
    /// Kontrakt bekannt; überschreiben im abgedeckten Zeitraum die Heuristik
    /// und machen Countdowns/Sync auch für Auslandsbörsen und verkürzte
    /// Futures-Feiertage exakt.
    pub hours: Option<&'a crate::hours::MarketHours>,
}

fn is_us_ny_equity(ctx: &BarContext<'_>) -> bool {
    ctx.currency.eq_ignore_ascii_case("USD")
        && matches!(ctx.kind, InstrumentKind::Stock | InstrumentKind::Index)
        && ctx.zone.iana_name() == Some("America/New_York")
}

fn is_us_future(ctx: &BarContext<'_>) -> bool {
    ctx.currency.eq_ignore_ascii_case("USD")
        && ctx.kind == InstrumentKind::Future
        && matches!(
            ctx.zone.iana_name(),
            Some("America/Chicago" | "America/New_York")
        )
}

/// Reguläre Rasterphase (`time mod step`) einer IB-Intraday-Reihe.
///
/// Bevorzugt volle Schritte (`diff == step`) innerhalb derselben Sitzung; erst
/// wenn die Reihe keine vollen Schritte enthält (z. B. `SPY 4h` in Sommerzeit
/// mit nur `09:30` und `12:00 EDT`), zählt ein kürzerer Schritt innerhalb
/// derselben Sitzung (`SessionRule`). Sitzungswechsel wie `14:00 CT → 17:00 CT`
/// (3 h Pause über den täglichen CME-Schluss) bleiben ausgeschlossen.
pub(crate) fn series_bar_phase(bars: &[Bar], step: i64, ctx: &BarContext<'_>) -> Option<i64> {
    if step <= 0 {
        return None;
    }
    let rule = crate::indicators::SessionRule::new(ctx.kind, ctx.zone.clone(), ctx.bar_size);
    let same_session = |a: i64, b: i64| matches!((rule.session_key(a), rule.session_key(b)), (Some(ka), Some(kb)) if ka == kb);
    for w in bars.windows(2).rev() {
        if ctx.weekend_from.is_some_and(|wf| w[1].time >= wf) {
            continue;
        }
        let diff = w[1].time.saturating_sub(w[0].time);
        if diff == step && same_session(w[0].time, w[1].time) {
            return Some(w[1].time.rem_euclid(step));
        }
    }
    for w in bars.windows(2).rev() {
        if ctx.weekend_from.is_some_and(|wf| w[1].time >= wf) {
            continue;
        }
        let diff = w[1].time.saturating_sub(w[0].time);
        if diff > 0 && diff < step && same_session(w[0].time, w[1].time) {
            return Some(w[1].time.rem_euclid(step));
        }
    }
    None
}

enum BarEnd {
    /// Eindeutige Kerzen-/Sitzungsgrenze.
    Exact(i64),
    /// Verkürzte US-Futures-Sitzung (Black Friday, 3.7., 24.12.) mit
    /// produktabhängigem Viertelstundenschluss (12:15–13:45 CT): bis
    /// `confirmed_until` (12:00 CT) sicher offen; dahinter Countdown aus und
    /// Fadenkreuz-Sync ablehnen.
    UncertainHoliday { confirmed_until: i64 },
    /// Kontrakt außerhalb der bekannten US-Sitzungspläne (z. B. EUR-Aktie an
    /// XETRA ohne `MarketHours`): Countdown unterdrücken, historisches Sync
    /// nutzt die nominale Kerzendauer.
    UnknownSession { nominal_end: i64 },
}

/// Rasterphase (`time mod step`) der Reihe für die Kerze ab `bar_time`:
/// [`series_bar_phase`], sonst bei US-Aktien und -Indizes in `1h`/`4h` an
/// der Eröffnung (09:30; mit Vor- und Nachbörse bei `4h` auch 04:00) das
/// Raster von IB in UTC (Phase 0). `Some(None)` ohne bekannte Phase;
/// `None`, wenn die Zeit nicht lesbar ist. Gemeinsam für das Kerzenende
/// ([`bar_end_time`]) und die Zählung künftiger Kerzen
/// ([`crate::option_view::expiry_index_closing`]).
pub(crate) fn bar_grid_phase(
    bars: &[Bar],
    bar_time: i64,
    ctx: &BarContext<'_>,
) -> Option<Option<i64>> {
    let phase = series_bar_phase(bars, ctx.bar_size.seconds(), ctx);
    if phase.is_none() && is_us_ny_equity(ctx) && matches!(ctx.bar_size, BarSize::H1 | BarSize::H4)
    {
        let tz = TimeZone::get("America/New_York").ok()?;
        let ts = Timestamp::from_second(bar_time).ok()?;
        let dt = tz.to_datetime(ts);
        let is_open = (dt.hour() == 9 && dt.minute() == 30)
            || (ctx.kind == InstrumentKind::Stock
                && ctx.extended_hours
                && ctx.bar_size == BarSize::H4
                && dt.hour() == 4
                && dt.minute() == 0);
        if is_open {
            return Some(Some(0));
        }
    }
    Some(phase)
}

fn bar_end_internal(bars: &[Bar], bar_time: i64, ctx: &BarContext<'_>) -> Option<BarEnd> {
    if ctx.bar_size.is_dated() {
        return None;
    }
    let step = ctx.bar_size.seconds();
    let mut end = bar_time.checked_add(step)?;
    if let (Some(wf), Some(w_end)) = (ctx.weekend_from, ctx.weekend_end)
        && bar_time >= wf
    {
        return Some(BarEnd::Exact(end.min(w_end)));
    }
    // Ausrichtung auf das reale IB-Kerzenraster (z. B. SPY 1h 09:30 → 10:00 ET,
    // SPY 4h 09:30 EDT → 12:00 EDT bzw. 09:30 EST → 11:00 EST, ES 4h 17:00 CST → 18:00 CST).
    let phase = bar_grid_phase(bars, bar_time, ctx)?;
    if let Some(p) = phase {
        let rem = (p - bar_time).rem_euclid(step);
        if rem > 0 {
            end = end.min(bar_time.checked_add(rem)?);
        }
    }
    // Echte IB-Handelszeiten (sofern bekannt und für `bar_time` abgedeckt)
    // gelten exakt für alle Börsen weltweit inkl. verkürzter Feiertage.
    if let Some(hours) = ctx.hours
        && hours.is_covered(bar_time)
    {
        let session_end = hours.session_end_at(bar_time)?;
        return Some(BarEnd::Exact(end.min(session_end)));
    }
    if is_us_ny_equity(ctx) {
        let tz = TimeZone::get("America/New_York").ok()?;
        let ts = Timestamp::from_second(bar_time).ok()?;
        let dt = tz.to_datetime(ts);
        if matches!(dt.weekday(), Weekday::Saturday | Weekday::Sunday) {
            return None;
        }
        let early = crate::weekend::is_us_early_close_day(dt.date());
        let close_hour = if ctx.kind == InstrumentKind::Stock && ctx.extended_hours {
            if early { 17 } else { 20 }
        } else if early {
            13
        } else {
            16
        };
        let close_sec = crate::weekend::civil_to_sec(&tz, dt.date(), close_hour, 0)?;
        if bar_time >= close_sec {
            return None;
        }
        end = end.min(close_sec);
        return Some(BarEnd::Exact(end));
    }
    if is_us_future(ctx) {
        let tz = TimeZone::get("America/Chicago").ok()?;
        let ts = Timestamp::from_second(bar_time).ok()?;
        let dt = tz.to_datetime(ts);
        if dt.weekday() == Weekday::Saturday
            || (dt.weekday() == Weekday::Sunday && dt.hour() < 17)
            || dt.hour() == 16
        {
            return None;
        }
        if let Some(close_sec) = crate::weekend::civil_to_sec(&tz, dt.date(), 16, 0)
            && bar_time < close_sec
        {
            end = end.min(close_sec);
            // Verkürzter Futures-Handelstag (Black Friday, 3.7., 24.12.):
            // Produkt-Schlusszeiten liegen zwischen 12:15 und 13:45 CT
            // (wie in `weekend::anchor_time_of`); 30m/1h/4h-Kerzen über
            // 12:00 CT hinaus haben kein eindeutig ableitbares Ende.
            if crate::weekend::is_us_early_close_day(dt.date())
                && matches!(ctx.bar_size, BarSize::M30 | BarSize::H1 | BarSize::H4)
                && let Some(early_start) = crate::weekend::civil_to_sec(&tz, dt.date(), 12, 0)
                && end > early_start
            {
                return Some(BarEnd::UncertainHoliday {
                    confirmed_until: early_start,
                });
            }
        }
        return Some(BarEnd::Exact(end));
    }
    Some(BarEnd::UnknownSession { nominal_end: end })
}

/// Tatsächliches Ende einer laufenden Intraday-Kerze in Unix-Sekunden unter
/// Berücksichtigung verkürzter IB-Sitzungskerzen:
/// - Eröffnungskerzen werden am realen Kerzenraster der Reihe ausgerichtet
///   (z. B. SPY `1h` `09:30–10:00 ET`, SPY `4h` `09:30–12:00 EDT` / `09:30–11:00 EST`);
/// - Sitzungsschluss kappt Endkerzen (`16:00 ET` / `13:00 ET` RTH, `20:00 ET` /
///   `17:00 ET` ETH; `16:00 CT` bei US-Futures);
/// - an verkürzten US-Futures-Feiertagen (bei `30m`/`1h`/`4h` über 12:00 CT)
///   und bei Kontrakten außerhalb der bekannten US-Sitzungspläne (z. B.
///   EUR-Aktien ohne `MarketHours`) wird `None` geliefert, damit der Countdown
///   niemals über den echten Börsenschluss hinausläuft;
/// - Hyperliquid-Wochenendkerzen laufen durchgehend bis `weekend_end`.
pub fn bar_end_time(bars: &[Bar], bar_time: i64, ctx: &BarContext<'_>) -> Option<i64> {
    match bar_end_internal(bars, bar_time, ctx)? {
        BarEnd::Exact(end) => Some(end),
        BarEnd::UncertainHoliday { .. } | BarEnd::UnknownSession { .. } => None,
    }
}

fn format_countdown_until(bar_time: i64, end: i64, now_secs: i64) -> Option<String> {
    if now_secs < bar_time || now_secs >= end {
        return None;
    }
    let rem = end - now_secs;
    if rem >= 3600 {
        Some(format!(
            "{}:{:02}:{:02}",
            rem / 3600,
            (rem % 3600) / 60,
            rem % 60
        ))
    } else {
        Some(format!("{:02}:{:02}", rem / 60, rem % 60))
    }
}

/// Restzeit bis zum Abschluss einer laufenden Intraday-Kerze (nominale Dauer);
/// `None` bei Tages-/Wochenkerzen oder außerhalb von `[bar_time, bar_time + bar_size)`.
pub fn bar_countdown(bar_time: i64, bar_size: BarSize, now_secs: i64) -> Option<String> {
    if bar_size.is_dated() {
        return None;
    }
    let end = bar_time.checked_add(bar_size.seconds())?;
    format_countdown_until(bar_time, end, now_secs)
}

/// Restzeit bis zum tatsächlichen Sitzungs-/Kerzenende ([`bar_end_time`]).
pub fn bar_countdown_session(
    bars: &[Bar],
    bar_time: i64,
    ctx: &BarContext<'_>,
    now_secs: i64,
) -> Option<String> {
    let end = bar_end_time(bars, bar_time, ctx)?;
    format_countdown_until(bar_time, end, now_secs)
}

/// Handelstag von `sync_time` für datierte Zielkerzen (`1D`/`1W`):
/// - aktive Hyperliquid-Wochenend-Tageskerzen nach dem Ortsdatum;
/// - in einer bekannten IB-Sitzung (höchstens 24 h) das Datum ihres Endes,
///   so zählt eine Abendsitzung für den Folgetag (Codex Abschluss R1, R2:
///   in beiden Richtungen des Fadenkreuz-Syncs gleich);
/// - sonst US-Futures nach Globex-Sitzungskonvention (`America/Chicago`, ab
///   17:00 CT zählt der Folgetag; 16:00–17:00 CT ist die tägliche Pause →
///   `None`);
/// - sonst das Ortsdatum der Börsenzeitzone.
fn trading_date_for(sync_time: i64, ctx: &BarContext<'_>, allow_weekend_d1: bool) -> Option<Date> {
    let ts = Timestamp::from_second(sync_time).ok()?;
    if allow_weekend_d1
        && ctx.weekend_from.is_some_and(|wf| sync_time >= wf)
        && ctx.weekend_end.is_some_and(|we| sync_time < we)
    {
        return Some(ctx.zone.to_datetime(ts).date());
    }
    if let Some((start, end)) = ctx.hours.and_then(|h| h.session_bounds_at(sync_time))
        && end - start <= MAX_SESSION_FOR_DATE
    {
        return session_trading_date(start, end, ctx.zone);
    }
    if is_us_future(ctx) {
        let chi = TimeZone::get("America/Chicago").ok()?;
        let local = chi.to_datetime(ts);
        if local.hour() == 16 {
            return None;
        }
        if local.hour() >= 17 {
            local.date().tomorrow().ok()
        } else {
            Some(local.date())
        }
    } else {
        Some(ctx.zone.to_datetime(ts).date())
    }
}

/// Handelstag einer (zusammengefassten) Sitzung `[start, end)` von
/// höchstens [`MAX_SESSION_FOR_DATE`]: das Datum ihres Endes in `zone`;
/// eine Nachtsitzung, die ins Wochenende reicht (Fr-Abend bis Sa früh),
/// gehört zum nächsten Werktag (Codex Abschluss R3). `None` für längere
/// Sitzungen, die über den Tag nichts sagen.
pub(crate) fn session_trading_date(start: i64, end: i64, zone: &TimeZone) -> Option<Date> {
    if end - start > MAX_SESSION_FOR_DATE {
        return None;
    }
    let date_of = |t: i64| {
        Timestamp::from_second(t)
            .ok()
            .map(|ts| zone.to_datetime(ts).date())
    };
    let (first, last) = (date_of(start)?, date_of(end - 1)?);
    let skip = match last.weekday() {
        Weekday::Saturday if last > first => 2,
        Weekday::Sunday if last > first => 1,
        _ => 0,
    };
    crate::weekend::date_shift(last, skip)
}

pub(crate) fn monday_of(d: Date) -> Option<Date> {
    let offset = i32::from(d.weekday().to_monday_zero_offset());
    crate::weekend::date_shift(d, -offset)
}

/// Ort eines synchronisierten Fadenkreuzes: Zeit der Quellkerze und, wenn die
/// Quelle datiert ist (`1D`/`1W`), ihr Handelstag (bei Wochen der Montag).
///
/// Datierte Kerzen stehen für ein Datum, nicht für einen Zeitpunkt; ihre Zeit
/// ist Mitternacht in der Börsenzeitzone der Quelle. In einer anderen
/// Zeitzone gedeutet fiele sie auf den Vortag (London-Dienstag 00:00 ist in
/// New York noch Montag), deshalb trägt der Punkt das Datum mit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncPoint {
    pub time: i64,
    pub date: Option<Date>,
}

impl SyncPoint {
    /// Ein Zeitpunkt (Intraday-Quelle).
    pub fn instant(time: i64) -> SyncPoint {
        SyncPoint { time, date: None }
    }

    /// Punkt der Kerze mit Zeit `bar_time` aus einer Reihe mit `bar_size` in
    /// der Börsenzeitzone `zone`.
    pub fn of_bar(bar_time: i64, bar_size: BarSize, zone: &TimeZone) -> SyncPoint {
        let date = bar_size
            .is_dated()
            .then(|| Timestamp::from_second(bar_time).ok())
            .flatten()
            .map(|t| zone.to_datetime(t).date());
        let date = match bar_size {
            BarSize::W1 => date.and_then(monday_of),
            _ => date,
        };
        SyncPoint {
            time: bar_time,
            date,
        }
    }
}

/// Längste Sitzung, deren Ende als Handelstag gilt; längere (zusammen-
/// hängende Sitzungen über mehrere Tage) sagen über den Tag nichts.
const MAX_SESSION_FOR_DATE: i64 = 24 * 3600;

/// Handelstag einer Intraday-Kerze ab `time` (für Ziele aus datierten
/// Quellen): wie [`trading_date_for`] samt Wochenendüberlagerung, deren
/// Tageskerzen nach dem Ortsdatum gebildet sind (Codex Abschluss R1); in der
/// Wartungspause der US-Futures das Ortsdatum.
pub fn intraday_trading_date(time: i64, ctx: &BarContext<'_>) -> Option<Date> {
    trading_date_for(time, ctx, true).or_else(|| {
        Timestamp::from_second(time)
            .ok()
            .map(|ts| ctx.zone.to_datetime(ts).date())
    })
}

/// Spalte für ein zeitbasiert synchronisiertes Fadenkreuz aus einer anderen
/// Zelle des Rasters; `None`, wenn `sync_time` in eine Handelslücke fällt
/// oder außerhalb des sichtbaren Ausschnitts liegt. Wie [`sync_column_at`]
/// mit einem Zeitpunkt ohne Datum.
pub fn sync_column(
    bars: &[Bar],
    ctx: &BarContext<'_>,
    view: &Viewport,
    sync_time: i64,
) -> Option<Column> {
    sync_column_at(bars, ctx, view, SyncPoint::instant(sync_time))
}

/// Spalte für ein synchronisiertes Fadenkreuz am Punkt `point`.
///
/// - Datierte Ziele (`1D`, `1W`) ordnen über den Handelstag zu: aus einer
///   datierten Quelle deren Datum, sonst der Handelstag des Zeitpunkts (bei
///   US-Futures inkl. Globex-Abendhandel ab 17:00 Chicago für den Folgetag).
/// - Intraday-Ziele aus einer datierten Quelle zeigen die erste Kerze dieses
///   Handelstags, sonst die Kerze, deren tatsächliches Kerzen- und
///   Sitzungsende ([`bar_end_time`]) nach dem Zeitpunkt liegt.
pub fn sync_column_at(
    bars: &[Bar],
    ctx: &BarContext<'_>,
    view: &Viewport,
    point: SyncPoint,
) -> Option<Column> {
    if bars.is_empty() || !view.plot.is_drawable() {
        return None;
    }
    let sync_time = point.time;
    let idx = match ctx.bar_size {
        BarSize::D1 => {
            let target = match point.date {
                Some(d) => d,
                None => trading_date_for(sync_time, ctx, true)?,
            };
            let bar_date = |b: &Bar| {
                Timestamp::from_second(b.time)
                    .ok()
                    .map(|t| ctx.zone.to_datetime(t).date())
            };
            let i = bars.partition_point(|b| bar_date(b).is_some_and(|d| d < target));
            (bars.get(i).and_then(bar_date) == Some(target)).then_some(i)?
        }
        BarSize::W1 => {
            let target = match point.date {
                Some(d) => d,
                None => trading_date_for(sync_time, ctx, false)?,
            };
            if matches!(target.weekday(), Weekday::Saturday | Weekday::Sunday) {
                return None;
            }
            let target_mon = monday_of(target)?;
            let bar_mon = |b: &Bar| {
                Timestamp::from_second(b.time)
                    .ok()
                    .and_then(|t| monday_of(ctx.zone.to_datetime(t).date()))
            };
            let i = bars.partition_point(|b| bar_mon(b).is_some_and(|m| m < target_mon));
            (bars.get(i).and_then(bar_mon) == Some(target_mon)).then_some(i)?
        }
        _ if point.date.is_some() => {
            let target = point.date?;
            let i = bars.partition_point(|b| {
                intraday_trading_date(b.time, ctx).is_some_and(|d| d < target)
            });
            (bars.get(i).and_then(|b| intraday_trading_date(b.time, ctx)) == Some(target))
                .then_some(i)?
        }
        _ => {
            let i = bars
                .partition_point(|b| b.time <= sync_time)
                .checked_sub(1)?;
            let next_t = bars.get(i + 1).map(|b| b.time);
            match bar_end_internal(bars, bars[i].time, ctx)? {
                BarEnd::Exact(t) | BarEnd::UnknownSession { nominal_end: t } => {
                    let bar_end = next_t.map_or(t, |n| t.min(n));
                    if sync_time >= bar_end {
                        return None;
                    }
                }
                BarEnd::UncertainHoliday { confirmed_until } => {
                    // Vor 12:00 CT (bzw. exakt am Kerzenbeginn) ist die Kerze
                    // bestätigt; im unsicheren Teil dahinter kein Fadenkreuz.
                    let confirmed_end = next_t.map_or(confirmed_until, |n| confirmed_until.min(n));
                    if sync_time > bars[i].time && sync_time >= confirmed_end {
                        return None;
                    }
                }
            }
            i
        }
    };
    crosshair::column_for_index(bars, view, idx)
}

/// Was neben den Kerzen zum Bild gehört.
#[derive(Debug, Clone, Copy)]
pub struct Decor<'a> {
    pub index: &'a TimeIndex,
    pub tick: Option<Tick>,
    pub metrics: TextMetrics,
    /// Zustand der Live-Verbindung, wenn er nicht „live“ ist (Plan S5.3):
    /// ohne Kerzen statt [`EMPTY_HINT`](crate::geometry::EMPTY_HINT) in der
    /// Mitte, mit Kerzen in einem Kasten oben rechts in der Fläche.
    pub status: Option<&'a str>,
    /// Lücken der Reihe: Zeiten der ersten Kerze nach einem Ausfall
    /// ([`LiveSeries::gaps`](crate::LiveSeries::gaps)), aufsteigend; je eine
    /// senkrechte Linie in Achsenfarbe vor dieser Kerze.
    pub gaps: &'a [i64],
    /// Optionale Sitzungsgrenzen (Session-Breaks): Zeiten der ersten Kerze
    /// jeder neuen Handelssitzung (aufsteigend); je eine dezente gestrichelte
    /// senkrechte Trennlinie.
    pub session_breaks: &'a [i64],
    /// Oben in der Fläche belegt (Leiste der Kerzengrößen,
    /// [`crate::toolbar`]), physisch: Werte des Fadenkreuzes und Zustand
    /// stehen darunter.
    pub top: i64,
    /// Waagrechte Preislinien: Positionen und eigene Linien
    /// ([`crate::price_lines`]).
    pub lines: &'a [PriceLine],
    /// Name des Charts, etwa `SPY` (Zellen im Raster): links oben in der
    /// Fläche unter der Leiste, mit Fadenkreuz vor dessen Werten.
    pub name: Option<&'a str>,
    /// Zeitstempel der ersten impliziten Wochenendkerze (Hyperliquid):
    /// ab dort liegt ein dezenter Hintergrund ([`Ink::WeekendBack`]) samt
    /// Trennlinie unter den Kerzen.
    pub weekend_from: Option<i64>,
    /// Zeichentools (Trendlinien, horizontale/vertikale Linien, Zonen,
    /// Kanäle, Fibonacci, Messwerkzeug).
    pub drawings: Option<&'a DrawingLayer<'a>>,
    /// Schaltfläche „Auto“ unter der Preisachse bei manueller Preisskala.
    pub auto_button: Option<AutoButton>,
    /// Schaltfläche „Log“ unter der Preisachse (logarithmische Preisskala).
    pub log_button: Option<LogButton>,
    /// Volumen und Indikatoren ([`crate::studies`]); die Unterflächen
    /// dafür kommen aus [`ChartLayout::with_panes`].
    pub studies: Option<&'a StudyLayer<'a>>,
    /// Aktuelle Preislinie, Preis-Badge und optional Kerzen-Countdown.
    pub last_price: Option<LastPrice<'a>>,
    /// Dezente Rasterlinien an Preis- und Zeitachse zeichnen.
    pub show_grid: bool,
    /// Vor-/Nachbörsenkerzen (ETH bei US-Aktien/ETFs) dezent hinterlegen.
    pub extended_hours: bool,
    /// Schaltfläche „»“ zum Zurückspringen an den aktuellen Kurs.
    pub jump_latest: Option<JumpButton>,
    /// Synchronisiertes Fadenkreuz (nur senkrechte Linie, Zeit und Werte)
    /// aus einer anderen Zelle im Raster, wenn `cursor` `None` ist.
    pub sync_column: Option<Column>,
    /// Optionen im Chart des Basiswerts ([`crate::option_view`]):
    /// Verfallsmarken in der Zeit und Auszahlungsprofil am rechten Rand der
    /// Kerzenfläche.
    pub options: Option<&'a OptionDecor>,
    /// Rolls eines fortlaufenden Futures-Charts ([`crate::roll_view`]):
    /// gestrichelte Linie an der Kerzengrenze mit Text oben, etwa `Roll H7`.
    pub rolls: &'a [RollMark],
    /// Jahreseröffnungen vergangener Jahre, je ein Stück über ihr Jahr
    /// ([`crate::studies`]); die neueste steht in [`Self::lines`].
    pub year_opens: &'a [YearOpen],
}

impl<'a> Decor<'a> {
    /// Minimale Ausstattung ohne Zusätze (für Tests und Basisansichten).
    pub fn minimal(index: &'a TimeIndex, tick: Option<Tick>, metrics: TextMetrics) -> Decor<'a> {
        Decor {
            index,
            tick,
            metrics,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        }
    }
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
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

fn label(text: String, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    Some(Label {
        face: Default::default(),
        text,
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

/// Ausschnitt aus Werten, die schon in `i32` bzw. `u32` liegen.
fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

/// Texte der Preislinien, die [`chart_scene`] noch einordnet.
struct LineLabels {
    /// An der Preisachse: gewünschte obere Kante, Farbe des Kastens und Text.
    /// Wird gemeinsam mit horizontalen Zeichnungen gestapelt, bevor Hintergründe
    /// und Texte ausgegeben werden.
    axis: Vec<(i64, Ink, Label)>,
    /// In der Fläche: Kasten (links, oben, Breite, Höhe) und Text. Den Grund
    /// dahinter zeichnet [`chart_scene`] erst, wenn klar ist, welche Texte
    /// dem Fadenkreuz weichen.
    plot: Vec<(UiBox, Vec<Label>)>,
}

/// Bricht jede Zeile von `text`, die breiter als `inner` Pixel ist
/// (`width_of`), an Leerzeichen um; Zwischenräume innerhalb einer Zeile
/// bleiben. Ein Wort, das allein zu breit ist, steht allein in seiner
/// Zeile. Passt jede Zeile, bleibt `text` unverändert.
fn wrap_rows(text: &str, inner: i64, width_of: impl Fn(&str) -> i64) -> String {
    if text.lines().all(|r| width_of(r) <= inner) {
        return text.to_owned();
    }
    let mut out: Vec<&str> = Vec::new();
    for row in text.lines() {
        let mut rest = row;
        while width_of(rest) > inner {
            // Letztes Leerzeichen nach dem ersten Wort, vor dem der Anfang
            // passt; passt schon das erste Wort nicht, das Leerzeichen danach.
            let start = rest.len() - rest.trim_start().len();
            let mut cut = None;
            for (i, _) in rest
                .char_indices()
                .filter(|&(i, c)| i > start && c.is_whitespace())
            {
                let fits = width_of(rest[..i].trim_end()) <= inner;
                if fits || cut.is_none() {
                    cut = Some(i);
                }
                if !fits {
                    break;
                }
            }
            let Some(i) = cut else {
                break;
            };
            out.push(rest[..i].trim_end());
            rest = rest[i..].trim_start();
        }
        out.push(rest);
    }
    out.join("\n")
}

/// Kürzt den Text einer Preislinie von hinten um ganze Teile „ · …“, bis
/// er höchstens `inner` Pixel breit ist (`width_of`); der erste Teil bleibt
/// immer. So steht in einer schmalen Fläche kein halber Teil wie „-4“ von
/// „-4.2%“ (Bildprüfung Raster).
pub(crate) fn drop_parts(text: &str, inner: i64, width_of: impl Fn(&str) -> i64) -> String {
    let mut end = text.len();
    while width_of(&text[..end]) > inner
        && let Some(i) = text[..end].rfind(" · ")
    {
        end = i;
    }
    text[..end].to_owned()
}

/// Text eines Schilds an der Achse in der Farbe seiner Linie.
fn tag_style(ink: Ink) -> TextStyle {
    match ink {
        Ink::Line(kind) => TextStyle::Line(kind),
        Ink::Drawing(color) => TextStyle::Drawing(color),
        _ => TextStyle::Crosshair,
    }
}

/// Zeilen eines Hinweises mittig in seiner Fläche, in Inter.
fn hint_labels(hint: &Hint, text: &PlotText, style: TextStyle) -> Vec<Label> {
    let rows = hint.text.lines().count() as f64;
    let top = hint.center_y - rows * text.box_h as f64 / 2.0;
    hint.text
        .lines()
        .enumerate()
        .flat_map(|(k, row)| {
            let row = vec![piece(row, Face::Body, style, 0.0)];
            let left = hint.center_x - text.row_width(&row) as f64 / 2.0;
            let top = top.round() as i64 + k as i64 * text.box_h;
            text.labels(row, left.round() as i64, top, hint.clip)
        })
        .map(|(_, l)| l)
        .collect()
}

/// Name des Charts in höchstens `room` Pixeln (`width_of`): Zuerst fallen
/// hintere Teile „ · …“ weg (Kerzengröße, ETH), dann endet der Name mit
/// `…` ([`crate::sidebar::shortened`]). Nie leer, so fehlt er nicht ganz
/// (Bildprüfung Formeln).
fn fit_name(name: &str, room: i64, width_of: impl Fn(&str) -> i64) -> String {
    let kept = drop_parts(name, room, &width_of);
    crate::sidebar::shortened(&kept, room, width_of)
}

/// Namen für die Werte des Fadenkreuzes vom vollen bis zum kürzesten: ohne
/// hintere Teile „ · …“ einer nach dem anderen, zuletzt der Name ohne Teile
/// auf `room` Pixel gekürzt ([`fit_name`]), wenn er dafür zu lang ist.
fn name_candidates(name: &str, room: i64, width_of: impl Fn(&str) -> i64) -> Vec<String> {
    let mut out = vec![name.to_owned()];
    let mut end = name.len();
    while let Some(i) = name[..end].rfind(" · ") {
        end = i;
        out.push(name[..end].to_owned());
    }
    let short = crate::sidebar::shortened(&name[..end], room, width_of);
    if short != name[..end] {
        out.push(short);
    }
    out
}

/// Überschneiden sich zwei Rechtecke (links, oben, Breite, Höhe)?
fn intersects(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Schiebt Kästen mit den gewünschten oberen Kanten `tops` (aufsteigend)
/// so, dass je zwei mindestens `step` auseinander liegen, möglichst
/// zwischen `lo` und `hi`. Reicht der Platz nicht, überlappen sie oben.
fn stack(tops: &mut [i64], step: i64, lo: i64, hi: i64) {
    let mut prev: Option<i64> = None;
    for t in tops.iter_mut() {
        *t = (*t).max(lo);
        if let Some(p) = prev {
            *t = (*t).max(p + step);
        }
        prev = Some(*t);
    }
    let mut next: Option<i64> = None;
    for t in tops.iter_mut().rev() {
        *t = (*t).min(hi);
        if let Some(n) = next {
            *t = (*t).min(n - step);
        }
        next = Some(*t);
    }
}

/// Preislinien ([`crate::price_lines`]): In der Ansicht eine Linie über
/// die Fläche (gestrichelt beim Breakeven) und ein Schild an der Achse in
/// ihrer Farbe; Texte rechts in der Fläche auf der Höhe ihrer Linie,
/// Linien außerhalb der Ansicht mit ▲ oben bzw. ▼ unten. Schilder und
/// Texte, die sich überlappen würden, rücken auseinander. Texte in der
/// Fläche beginnen nicht über `pin_top`.
///
/// Vortag, Vorbörse und Nacht ([`LineKind::KeyLevel`]) treten in kleinen
/// Flächen zurück: Ihr Text steht nur, wenn er höchstens die halbe Breite
/// braucht, und außerhalb der Ansicht fehlen sie dort.
fn draw_lines(
    scene: &mut Scene,
    lines: &[PriceLine],
    view: &Viewport,
    layout: &ChartLayout,
    metrics: TextMetrics,
    format: PriceFormat,
    pin_top: i64,
) -> LineLabels {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let w = i64::from(layout.width);
    let (pad_x, box_h) = (i64::from(layout.pad_x), i64::from(layout.box_h));
    let scale = layout.scale;
    let text = PlotText::new(layout, metrics);
    let price_clip = area(pw + 1, 0, w - pw - 1, ph);
    let dash = ((DASH_LOGICAL * scale).round() as i64).max(1);
    let gap = ((GAP_LOGICAL * scale).round() as i64).max(1);
    // (gewünschte obere Kante, Reihenfolge, Text, Schrift, Farbe)
    let mut plot: Vec<(i64, usize, String, Face, TextStyle)> = Vec::new();
    let mut out = LineLabels {
        axis: Vec::new(),
        plot: Vec::new(),
    };
    for (k, l) in lines.iter().enumerate() {
        if !l.price.is_finite() {
            continue;
        }
        let row = view.local_row(l.price);
        // Ein Breakeven ohne Text (schlicht, [`crate::price_lines::plain_lines`])
        // fehlt außerhalb der Ansicht ganz.
        if l.dashed && l.text.is_empty() && !(0..ph).contains(&row) {
            continue;
        }
        // Einstand und Breakeven liegen nicht immer auf dem Tick.
        let price = format.exact_text(l.price);
        let level = l.kind == LineKind::KeyLevel;
        let style = TextStyle::Line(l.kind);
        if !(0..ph).contains(&row) {
            if level && !layout.is_roomy() {
                continue;
            }
            let (at, mark) = if row < 0 {
                (i64::MIN, '▲')
            } else {
                (i64::MAX, '▼')
            };
            let (shown, face) = if l.text.is_empty() {
                (&price, Face::Mono)
            } else {
                (&l.text, Face::Caption)
            };
            plot.push((at, k, format!("{mark} {shown}"), face, style));
            continue;
        }
        let ink = Ink::Line(l.kind);
        if l.dashed {
            let mut x = 0;
            while x < pw {
                scene
                    .overlays
                    .extend(overlay(x, row, dash.min(pw - x), 1, ink));
                x += dash + gap;
            }
        } else {
            scene.overlays.extend(overlay(0, row, pw, 1, ink));
        }
        let top = row - (box_h - 1) / 2;
        let (price, price_left) = tag_price(layout, &text, l.price, price, pw + 1 + pad_x);
        out.axis.extend(
            label(price, price_left, top, TextStyle::OnLine, price_clip).map(|l| (top, ink, l)),
        );
        if !l.text.is_empty() {
            let width = |t: &str| text.row_width(&line_pieces(t, Face::Caption, style));
            let shown = if level {
                drop_parts(&l.text, pw / 2, width)
            } else {
                l.text.clone()
            };
            if !level || width(&shown) <= pw / 2 {
                plot.push((top, k, shown, Face::Caption, style));
            }
        }
    }
    // Ist die Fläche unter `pin_top` niedriger als ein Text, steht in ihr
    // keiner (Codex Optionen R1: sonst `clamp` mit oberer < unterer Grenze).
    let pin_top = pin_top + text.edge;
    let lowest = ph - box_h - text.edge;
    if lowest < pin_top {
        return out;
    }
    plot.sort_by_key(|&(t, k, ..)| (t, k));
    let mut tops: Vec<i64> = plot.iter().map(|a| a.0.clamp(pin_top, lowest)).collect();
    stack(&mut tops, box_h + text.gap(1.0), pin_top, lowest);
    for ((_, _, shown, face, style), top) in plot.into_iter().zip(tops) {
        if top < 0 || top + box_h > ph {
            continue;
        }
        // Eine lange Notiz ohne Trennzeichen wird gekürzt. Ihre Fläche bleibt
        // in der Kerzenfläche, sonst deckte sie das Schild des Kurses ab.
        let room = pw - 2 * pad_x;
        let measure = |t: &str| text.row_width(&line_pieces(t, face, style));
        let shown = crate::sidebar::shortened(&drop_parts(&shown, room, measure), room, measure);
        let pieces = line_pieces(&shown, face, style);
        let width = text.row_width(&pieces);
        if width > room {
            continue;
        }
        let left = pw - pad_x - width;
        let back = (left - text.clear).max(0);
        let end = (left + width + text.clear).min(pw);
        let rect = (back, top, end - back, box_h);
        let labels = text.labels(pieces, left, top, p);
        out.plot
            .push((rect, labels.into_iter().map(|(_, l)| l).collect()));
    }
    out
}

/// Bild eines Fensters: Kerzen der Ansicht, Achsen und, wenn die Maus über
/// der Fläche steht, das Fadenkreuz. `view` gehört zu `layout.plot`.
pub fn chart_scene(
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    decor: Decor<'_>,
    cursor: Option<(f64, f64)>,
) -> Scene {
    chart_scene_styled(bars, SeriesLook::default(), view, layout, decor, cursor)
}

/// Wie [`chart_scene`], die Reihe in der Darstellung `look`
/// ([`crate::chart_style`]). Nur das Bild der Reihe folgt der Darstellung;
/// Fadenkreuz, Preislinie, Countdown, Indikatoren und Zeichnungen rechnen
/// mit den echten Kerzen `bars`.
pub fn chart_scene_styled(
    bars: &[Bar],
    look: SeriesLook<'_>,
    view: &Viewport,
    layout: &ChartLayout,
    decor: Decor<'_>,
    cursor: Option<(f64, f64)>,
) -> Scene {
    chart_scene_cached(
        bars,
        look,
        view,
        layout,
        decor,
        cursor,
        &mut SeriesCache::default(),
    )
}

/// Kerzen und Volumenbalken einer einzigen verdichteten Ansicht. Die Zahl der
/// Elemente ist durch die Breite der Zeichenfläche begrenzt. Achsen,
/// Fadenkreuz, Indikatorwerte und Zusätze entstehen in jedem Bild neu.
#[derive(Default)]
pub struct SeriesCache {
    key: Option<(Viewport, ChartStyle, bool)>,
    scene: Option<Scene>,
}

impl SeriesCache {
    /// Bei jeder Änderung der Kerzen aufrufen, auch bei gleicher Länge.
    /// Bei gleichbleibender Ansicht lässt sich die nächste Zeichnung sofort
    /// wiederverwenden, etwa nach einem einzelnen Kursupdate.
    pub fn invalidate(&mut self) {
        self.scene = None;
    }

    fn series(
        &mut self,
        bars: &[Bar],
        look: SeriesLook<'_>,
        view: &Viewport,
        volume: bool,
    ) -> Scene {
        let build = || {
            let mut scene = chart_style::series_scene(look.style, &look.drawn(bars), view);
            if volume {
                studies::draw_volume(&mut scene, bars, view);
            }
            scene
        };
        // Ab einem Pixel je Kerze gibt es keine Verdichtung. Bei einem
        // Wechsel der Ansicht zunächst nur den Schlüssel merken, damit
        // Verschieben und Zoomen ohne zusätzliche Kopien bleiben.
        let key = (view.spacing < crate::view::SUBPIXEL && !bars.is_empty())
            .then_some((*view, look.style, volume));
        if key.is_some() && self.key == key {
            return self.scene.get_or_insert_with(build).clone();
        }
        self.key = key;
        self.scene = None;
        build()
    }
}

/// Wie [`chart_scene_styled`], mit einem Speicher für die aktuelle Reihe.
/// Bei Änderungen der Kerzen [`SeriesCache::invalidate`] aufrufen.
pub fn chart_scene_cached(
    bars: &[Bar],
    look: SeriesLook<'_>,
    view: &Viewport,
    layout: &ChartLayout,
    decor: Decor<'_>,
    cursor: Option<(f64, f64)>,
    cache: &mut SeriesCache,
) -> Scene {
    // Fenster über i32::MAX Pixel gibt es nicht; so passt jede Rechnung
    // unten in i64 und jedes Ergebnis wieder in i32 (Codex S4 R1).
    let fits_i32 = i32::try_from(layout.width).is_ok() && i32::try_from(layout.height).is_ok();
    let drawable = layout.plot.is_drawable() && view.plot == layout.plot && fits_i32;
    let volume = drawable && decor.studies.is_some_and(StudyLayer::shows_volume);
    let mut scene = cache.series(bars, look, view, volume);
    let text = PlotText::new(layout, decor.metrics);
    let notice = decor.status.map(Notice::of);
    // Breiter als die Fläche, etwa ein Zustand in einer kleinen Zelle des
    // Rasters: umbrechen statt links und rechts abschneiden (Bildprüfung
    // Raster).
    let hint_inner = i64::from(layout.plot.width) - 2 * i64::from(layout.pad_x);
    let hint_face = notice.as_ref().map_or(Face::Body, Notice::face);
    for hint in &mut scene.hints {
        if let Some(n) = &notice {
            hint.text.clone_from(&n.text);
        }
        hint.text = wrap_rows(&hint.text, hint_inner, |t| text.width(t, hint_face));
    }
    let p = layout.plot;
    if !drawable {
        return scene;
    }
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (w, h) = (i64::from(layout.width), i64::from(layout.height));
    let (pad_x, pad_y) = (i64::from(layout.pad_x), i64::from(layout.pad_y));
    let box_h = i64::from(layout.box_h);
    let scale = layout.scale;
    let metrics = decor.metrics;
    let width_of = |text: &str| i64::from(metrics.box_width(text, scale));
    let price_clip = area(pw + 1, 0, w - pw - 1, ph);
    // Zeitachse unter der Kerzenfläche und den Unterflächen (Indikatoren).
    let tt = layout.time_top();
    let time_clip = area(0, tt + 1, w, h - tt - 1);
    // Trennlinien; die senkrechte endet an der Zeitachse. Über jeder
    // Unterfläche und über der Zeitachse eine waagrechte.
    scene.overlays.extend(overlay(pw, 0, 1, tt, Ink::Axis));
    scene.overlays.extend(overlay(0, ph, w, 1, Ink::Axis));
    for k in 1..=i64::from(layout.panes) {
        let y = ph + k * (i64::from(layout.pane_h) + 1);
        scene.overlays.extend(overlay(0, y, w, 1, Ink::Axis));
    }
    // Vor-/Nachbörse (ETH bei US-Aktien/ETFs): dezente Unterlage je
    // zusammenhängendem Abschnitt außerhalb der regulären Handelszeit, vor
    // dem Wochenendbereich und unter den Kerzen.
    if decor.extended_hours && !bars.is_empty() {
        let range = view.drawn_range(bars.len());
        let half = view.body_half();
        let mut run_start: Option<usize> = None;
        let flush_run = |scene: &mut Scene, start: usize, end: usize| {
            let left = if start == 0 {
                (view.local_column(0) - half).clamp(0, i128::from(pw)) as i64
            } else {
                ((view.local_column(start - 1) + view.local_column(start)).div_euclid(2))
                    .clamp(0, i128::from(pw)) as i64
            };
            let right = if end + 1 < bars.len() {
                ((view.local_column(end) + view.local_column(end + 1)).div_euclid(2))
                    .clamp(0, i128::from(pw)) as i64
            } else {
                (view.local_column(end) + half + 1).clamp(0, i128::from(pw)) as i64
            };
            if right > left {
                scene
                    .underlays
                    .extend(overlay(left, 0, right - left, ph, Ink::ExtendedBack));
            }
        };
        for i in range {
            let is_weekend = decor.weekend_from.is_some_and(|wf| bars[i].time >= wf);
            if !is_weekend && decor.index.is_extended_hours(i) {
                if run_start.is_none() {
                    run_start = Some(i);
                }
            } else if let Some(s) = run_start.take() {
                flush_run(&mut scene, s, i - 1);
            }
        }
        if let Some(s) = run_start.take() {
            let end = view.drawn_range(bars.len()).end.saturating_sub(1);
            if end >= s {
                flush_run(&mut scene, s, end);
            }
        }
    }
    // Wochenendbereich: dezente Unterlage ab der Grenze zur ersten
    // Hyperliquid-Kerze, darunter keine Kerze verdeckend.
    if let Some(from) = decor.weekend_from {
        let i = bars.partition_point(|b| b.time < from);
        if i < bars.len() {
            let edge = if i > 0 {
                (view.local_column(i - 1) + view.local_column(i)).div_euclid(2)
            } else {
                view.local_column(0)
            };
            let left = edge.clamp(0, i128::from(pw)) as i64;
            if left < pw {
                scene
                    .underlays
                    .extend(overlay(left, 0, pw - left, ph, Ink::WeekendBack));
            }
            if i > 0 && (0..i128::from(pw)).contains(&edge) {
                scene
                    .underlays
                    .extend(overlay(edge as i64, 0, 1, ph, Ink::Axis));
            }
        }
    }
    // Lücken: Linie mittig zwischen der Kerze davor und der danach, unter
    // den Kerzen; bei einem Pixel je Kerze fiele sie sonst auf eine Kerze.
    for &gap in decor.gaps {
        let i = bars.partition_point(|b| b.time < gap);
        if i == 0 || i >= bars.len() || bars[i].time != gap {
            continue;
        }
        let x = (view.local_column(i - 1) + view.local_column(i)).div_euclid(2);
        if (0..i128::from(pw)).contains(&x) {
            scene
                .underlays
                .extend(overlay(x as i64, 0, 1, ph, Ink::Axis));
        }
    }
    // Optionale Sitzungsgrenzen (Session-Breaks): gestrichelte vertikale
    // Trennlinien nur im sichtbaren Kerzenbereich.
    if !decor.session_breaks.is_empty() && !bars.is_empty() {
        let drawn = view.drawn_range(bars.len());
        if !drawn.is_empty() {
            let t_lo = bars[drawn.start].time;
            let t_hi = bars[drawn.end - 1].time;
            let s_start = decor.session_breaks.partition_point(|&t| t < t_lo);
            let s_end = decor.session_breaks.partition_point(|&t| t <= t_hi);
            let dash = (3.0 * scale).round().max(1.0) as i64;
            let gap = (4.0 * scale).round().max(1.0) as i64;
            for &brk in &decor.session_breaks[s_start..s_end] {
                let i = bars.partition_point(|b| b.time < brk);
                if i == 0 || i >= bars.len() || bars[i].time != brk {
                    continue;
                }
                let x = (view.local_column(i - 1) + view.local_column(i)).div_euclid(2);
                if (0..i128::from(pw)).contains(&x) {
                    let mut y = 0;
                    while y < ph {
                        scene.underlays.extend(overlay(
                            x as i64,
                            y,
                            1,
                            dash.min(ph - y),
                            Ink::Axis,
                        ));
                        y += dash + gap;
                    }
                }
            }
        }
    }
    let mut axis = price_axis(view, decor.tick, layout.box_h);
    // Ohne Kerzen gibt es keine Preise, nur eine gedachte Spanne 0 bis 1.
    if bars.is_empty() {
        axis.labels.clear();
    }
    let time_labels = decor.index.labels(view, metrics, scale, w);
    // Dezente Rasterlinien an Preis- und Zeitachse, über Sitzungstönungen
    // aber unter Volumen und Kerzen.
    if decor.show_grid {
        for l in &axis.labels {
            let row = view.local_row(l.value);
            if (0..ph).contains(&row) {
                scene.underlays.extend(overlay(0, row, pw, 1, Ink::Grid));
            }
        }
        for tl in &time_labels {
            let col = view.local_column(tl.index);
            if (0..i128::from(pw)).contains(&col) {
                scene
                    .underlays
                    .extend(overlay(col as i64, 0, 1, tt, Ink::Grid));
            }
        }
    }
    // Profil und Linien der Indikatoren ergänzen. Die Volumenbalken
    // stammen schon aus der Szene der Reihe.
    if let Some(layer) = decor.studies {
        // Neben dem Auszahlungsprofil der Optionen, nicht darunter.
        let inset = decor
            .options
            .map_or(0.0, |o| crate::option_view::payoff_strip_width(o, layout));
        studies::draw_indicators_beside(&mut scene, bars, view, layer, inset);
    }
    // Rechte Kante der Legende und die obere Kante ihrer nächsten Zeile.
    let mut legend_right = 0;
    let legend_top = decor.top + text.top;
    let mut legend_bottom = legend_top;
    let name = decor.name.filter(|n| !n.is_empty());

    let price_x = pw + 1 + pad_x;
    let time_y = tt + 1 + pad_y;
    // Zeigt die Achse negative Werte, rücken die übrigen Texte an der Achse
    // um die Breite des Minus ein, damit die Ziffern bündig stehen (`200.00`
    // über `-200.00`, Bildprüfung Formeln). Nur, wenn jede Beschriftung auch
    // mit einem Zeichen mehr in die Achse passt; sonst bleibt alles am
    // linken Rand. Rein positive Achsen bleiben unverändert.
    let axis_room = w - pw - 1 - 2 * pad_x;
    let fits_signed = |text: &str| width_of(&format!("-{text}")) <= axis_room;
    let signed = axis.labels.iter().any(|l| l.text.starts_with('-'))
        && axis
            .labels
            .iter()
            .all(|l| l.text.starts_with('-') || fits_signed(&l.text));
    let minus_w = metrics.width("-", scale).round() as i64;
    let indent = |text: &str| -> i64 {
        if signed && !text.starts_with('-') && fits_signed(text) {
            minus_w
        } else {
            0
        }
    };
    let mut prices: Vec<(i64, Label)> = axis
        .labels
        .into_iter()
        .filter_map(|l| {
            let (top, left) = (l.top, price_x + indent(&l.text));
            label(l.text, left, top, TextStyle::Normal, price_clip).map(|lab| (top, lab))
        })
        .collect();
    // Preislinien unter dem Fadenkreuz; ihre Schilder an der Achse
    // verdrängen die Beschriftung dort. Ihre Texte in der Fläche beginnen
    // unter dem Zustand oben rechts.
    let status_h = match &notice {
        Some(n) if !bars.is_empty() => {
            let rows = n.text.lines().count().max(1) as i64;
            text.top + rows * text.row_h + if n.typed { 2 * pad_y } else { 0 }
        }
        _ => 0,
    };
    let mut line_labels = draw_lines(
        &mut scene,
        decor.lines,
        view,
        layout,
        metrics,
        axis.format,
        decor.top + status_h,
    );
    let mut draw_time_axis: Vec<(i64, i64, Ink, Label)> = Vec::new();
    let mut axis_tags: Vec<(i64, usize, Ink, Label)> = line_labels
        .axis
        .into_iter()
        .enumerate()
        .map(|(k, (top, ink, lab))| (top, k, ink, lab))
        .collect();
    // Kästen der Preislinien und Zeichnungen rücken mit den Beschriftungen
    // der Achse ein.
    let indent_tag = |lab: &mut Label| {
        lab.left = lab
            .left
            .saturating_add(i32::try_from(indent(&lab.text)).unwrap_or(0));
    };
    for (.., lab) in &mut axis_tags {
        indent_tag(lab);
    }
    if let Some(layer) = decor.drawings {
        let dl = drawings::draw_layer(
            &mut scene,
            bars,
            view,
            layout,
            decor.index,
            metrics,
            axis.format,
            layer,
        );
        let base_idx = axis_tags.len();
        axis_tags.extend(
            dl.price_axis
                .into_iter()
                .enumerate()
                .map(|(k, (top, ink, mut lab))| {
                    indent_tag(&mut lab);
                    (top, base_idx + k, ink, lab)
                }),
        );
        // Überlappende Zeit-Badges vertikaler Linien vermeiden.
        let mut raw_time = dl.time_axis;
        raw_time.sort_by_key(|&(left, ..)| left);
        let mut last_right: Option<i64> = None;
        for entry in raw_time {
            if last_right.is_none_or(|r| entry.0 >= r + 2) {
                last_right = Some(entry.0 + entry.1);
                draw_time_axis.push(entry);
            }
        }
        line_labels
            .plot
            .extend(dl.plot.into_iter().map(|(r, l)| (r, vec![l])));
    }
    // Optionen: Auszahlungsprofil (Füllungen unter den Kerzen) und
    // Verfallsmarken; deren Texte stehen oben in der Fläche wie die Texte
    // der Preislinien und weichen ihnen und dem Fadenkreuz.
    if let Some(opts) = decor.options {
        let taken: Vec<(i64, i64, i64, i64)> = line_labels.plot.iter().map(|(r, _)| *r).collect();
        let marks = option_view::draw_options(
            &mut scene,
            bars,
            view,
            layout,
            metrics,
            decor.top + status_h + text.edge,
            opts,
            &taken,
        );
        line_labels
            .plot
            .extend(marks.into_iter().map(|(r, l)| (r, vec![l])));
    }
    // Rolls des fortlaufenden Charts: Linien hier mit den Verfallsmarken,
    // Texte unten, wenn Name, Legende und Fadenkreuz stehen.
    // Jahreseröffnungen vergangener Jahre: Stücke über ihr Jahr, Texte
    // weichen denen der Preislinien und der Optionen.
    if !decor.year_opens.is_empty() {
        let taken: Vec<(i64, i64, i64, i64)> = line_labels.plot.iter().map(|(r, _)| *r).collect();
        let pieces = studies::draw_year_pieces(
            &mut scene,
            bars,
            view,
            layout,
            metrics,
            decor.index.zone(),
            decor.year_opens,
            decor.top + status_h,
            &taken,
        );
        line_labels
            .plot
            .extend(pieces.into_iter().map(|(r, l)| (r, vec![l])));
    }
    let rolls_shown = roll_view::draw_roll_lines(&mut scene, bars, view, layout, decor.rolls);
    // Aktuelle Preislinie, Preis-Badge und optional Kerzen-Countdown.
    // `(top, height, ink, price_label, countdown_label)`
    let mut last_price_tag: Option<(i64, i64, Ink, Label, Option<Label>)> = None;
    if let (Some(lp), Some(last)) = (decor.last_price, bars.last()) {
        let (price, reference) = match lp.premarket {
            Some(p) if p.is_finite() && p > 0.0 => (p, last.close),
            _ => (last.close, last.open),
        };
        let dir = if price > reference {
            Direction::Up
        } else if price < reference {
            Direction::Down
        } else {
            Direction::Flat
        };
        let row = view.local_row(price);
        if (0..ph).contains(&row) {
            let ink = Ink::LastPrice(dir);
            let dash = (DASH_LOGICAL * scale).round().max(1.0) as i64;
            let gap = (GAP_LOGICAL * scale).round().max(1.0) as i64;
            let mut x = 0;
            while x < pw {
                scene
                    .overlays
                    .extend(overlay(x, row, dash.min(pw - x), 1, ink));
                x += dash + gap;
            }
            let p_text = crosshair::price_format_exact(price, decor.tick).text(price);
            if ph >= box_h && width_of(&p_text) + 2 * pad_x < w - pw {
                let cd_str = lp
                    .countdown
                    .filter(|cd| ph >= 2 * box_h && width_of(cd) + 2 * pad_x < w - pw);
                let (lp_top, lp_h) = if cd_str.is_some() {
                    let t = (row - (box_h - 1) / 2).clamp(0, ph - 2 * box_h);
                    (t, 2 * box_h)
                } else {
                    let t = (row - (box_h - 1) / 2).clamp(0, ph - box_h);
                    (t, box_h)
                };
                let p_left = price_x + indent(&p_text);
                if let Some(p_lab) = label(p_text, p_left, lp_top, TextStyle::OnLine, price_clip) {
                    let cd_lab = cd_str.and_then(|cd| {
                        label(
                            cd.to_owned(),
                            price_x,
                            lp_top + box_h,
                            TextStyle::OnLine,
                            price_clip,
                        )
                    });
                    last_price_tag = Some((lp_top, lp_h, ink, p_lab, cd_lab));
                }
            }
        }
    }
    // Positions- und Zeichnungs-Preistags gemeinsam an der Preisachse stapeln,
    // um den aktuellen Preiskasten herum, damit sich nichts überschreibt.
    let mut stacked_price_axis: Vec<(i64, Ink, Label)> = Vec::new();
    if ph >= box_h && !axis_tags.is_empty() {
        axis_tags.sort_by_key(|&(top, k, ..)| (top, k));
        if let Some((lp_top, lp_h, ..)) = last_price_tag {
            let lp_bot = lp_top + lp_h;
            let cap_above = usize::try_from((lp_top / box_h).max(0)).unwrap_or(0);
            let cap_below = usize::try_from(((ph - lp_bot) / box_h).max(0)).unwrap_or(0);
            let mut above = Vec::new();
            let mut below = Vec::new();
            for item in axis_tags {
                if item.0 < lp_top {
                    above.push(item);
                } else {
                    below.push(item);
                }
            }
            // Ist eine Seite voll und die andere hat freien Platz, weichen die
            // nächstgelegenen Tags auf die andere Seite des Preiskastens aus,
            // bevor irgendwelche Preis-Labels verworfen werden.
            if above.len() > cap_above && below.len() < cap_below {
                let move_n = (above.len() - cap_above).min(cap_below - below.len());
                let mut spill = above.split_off(above.len() - move_n);
                spill.append(&mut below);
                below = spill;
            } else if below.len() > cap_below && above.len() < cap_above {
                let move_n = (below.len() - cap_below).min(cap_above - above.len());
                above.extend(below.drain(..move_n));
            }
            let mut emit_group = |group: Vec<(i64, usize, Ink, Label)>, lo: i64, hi: i64| {
                if group.is_empty() || hi < lo {
                    return;
                }
                let mut tops: Vec<i64> = group.iter().map(|a| a.0.clamp(lo, hi)).collect();
                stack(&mut tops, box_h, lo, hi);
                let mut last_bottom: Option<i64> = None;
                for ((_, _, ink, mut lab), top) in group.into_iter().zip(tops) {
                    if top < lo || top > hi {
                        continue;
                    }
                    if last_bottom.is_some_and(|b| top < b) {
                        continue;
                    }
                    if let Ok(top_i32) = i32::try_from(top) {
                        lab.top = top_i32;
                        last_bottom = Some(top + box_h);
                        stacked_price_axis.push((top, ink, lab));
                    }
                }
            };
            if cap_above > 0 {
                emit_group(above, 0, lp_top - box_h);
            }
            if cap_below > 0 {
                emit_group(below, lp_bot, ph - box_h);
            }
        } else {
            let mut tops: Vec<i64> = axis_tags.iter().map(|a| a.0).collect();
            stack(&mut tops, box_h, 0, ph - box_h);
            for ((_, _, ink, mut lab), top) in axis_tags.into_iter().zip(tops) {
                if let Ok(top_i32) = i32::try_from(top) {
                    lab.top = top_i32;
                    stacked_price_axis.push((top, ink, lab));
                }
            }
        }
    }
    for (b, _, _) in &stacked_price_axis {
        prices.retain(|(t, _)| *t + box_h + pad_y <= *b || *t >= *b + box_h + pad_y);
    }
    if let Some((lp_top, lp_h, ..)) = last_price_tag {
        prices.retain(|(t, _)| *t + box_h + pad_y <= lp_top || *t >= lp_top + lp_h + pad_y);
    }
    // Hier kommen die Hintergründe der Texte in der Fläche hinein: über die
    // Linien, unter das Fadenkreuz.
    let plot_backs_at = scene.overlays.len();
    // Kästen des Fadenkreuzes in der Fläche, denen diese Texte weichen.
    let mut cross_boxes: Vec<(i64, i64, i64, i64)> = Vec::new();
    let mut times: Vec<(i64, i64, Label)> = time_labels
        .into_iter()
        .filter_map(|l| {
            let style = if l.strong {
                TextStyle::Strong
            } else {
                TextStyle::Normal
            };
            let (left, right) = (l.left, l.left + i64::from(l.width));
            label(l.text, l.left, time_y, style, time_clip).map(|lab| (left, right, lab))
        })
        .collect();
    for &(dl, dw, _, _) in &draw_time_axis {
        times.retain(|(l, r, _)| *r + pad_x <= dl || *l >= dl + dw + pad_x);
    }

    // Lage der Schaltfläche „»“ vor dem Fadenkreuz festlegen, damit ein
    // zweizeiliger Zeitkasten des Fadenkreuzes dem Button ausweicht statt ihn
    // beim Überfahren auszublenden.
    let jump_rect = decor
        .jump_latest
        .filter(|_| !bars.is_empty())
        .and_then(|_| {
            let jw = (width_of("»") + 2 * pad_x).max(box_h + pad_x);
            let jh = box_h + 2 * pad_y;
            let jx = pw - jw - pad_x;
            let jy = ph - jh - pad_y;
            (jx >= pad_x && jy >= decor.top + pad_y).then_some((jx, jy, jw, jh))
        });

    let cross = crosshair::crosshair(bars, view, cursor);
    // Steht die Maus in einer Unterfläche, gibt es Spalte, Zeit und Werte,
    // aber keinen Preis; Linie und Wert dort zeichnet [`studies`]. Ist die
    // Maus nicht hier, übernimmt optional ein synchronisiertes Fadenkreuz
    // (`decor.sync_column`) senkrechte Linie, Zeit und Werte.
    let column = cross
        .as_ref()
        .map(|c| c.column)
        .or_else(|| {
            let (x, y) = cursor?;
            let row =
                (y.is_finite() && y.abs() < 1e9).then(|| y.floor() as i64 - i64::from(p.y0))?;
            (layout.panes > 0 && row > ph && row < tt)
                .then(|| crosshair::column_at(bars, view, x))
                .flatten()
        })
        .or(decor.sync_column);
    if let Some(column) = column {
        let cx = column.x - i64::from(p.x0);
        scene.overlays.extend(overlay(cx, 0, 1, tt, Ink::Crosshair));
        if let Some(c) = &cross {
            scene
                .overlays
                .extend(overlay(0, c.row, pw, 1, Ink::Crosshair));
        }

        // Zeit der Spalte im Kasten auf der Zeitachse; passt sie nicht in
        // die Breite des Fensters, in zwei Zeilen nach oben über die Fläche.
        // Würde der Kasten den „»“-Button verdecken, rückt er links daneben
        // (oder weicht ganz, wenn zu wenig Breite bleibt).
        let (first, last) = (column.first, column.last);
        let one = decor.index.crosshair_text(bars, first, last);
        let lines: Vec<String> = if width_of(&one) + 2 * pad_x <= w {
            vec![one]
        } else {
            decor.index.crosshair_lines(bars, first, last)
        };
        let box_w = lines.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad_x;
        let box_top = (h - lines.len() as i64 * box_h - 2 * pad_y).max(0);
        let mut left =
            ((cx as f64 + 0.5 - box_w as f64 / 2.0).round() as i64).clamp(0, (w - box_w).max(0));
        let mut draw_time_box = true;
        if let Some(jr) = jump_rect
            && intersects((left, box_top, box_w, h - box_top), jr)
        {
            let shifted = jr.0 - box_w - pad_x;
            if shifted >= 0 {
                left = shifted;
            } else {
                draw_time_box = false;
            }
        }
        let gutter_end = if draw_time_box {
            let rect = (left, box_top, box_w, h - box_top);
            scene.overlays.extend(time_tag(rect, scale, Ink::LabelBack));
            cross_boxes.push(rect);
            let clip = area(0, box_top, w, h - box_top);
            for (k, text) in lines.into_iter().enumerate() {
                let top = box_top + pad_y + k as i64 * box_h;
                scene
                    .labels
                    .extend(label(text, left + pad_x, top, TextStyle::Crosshair, clip));
            }
            times.retain(|(l, r, _)| *r + pad_x <= left || *l >= left + box_w + pad_x);
            draw_time_axis.retain(|&(dl, dw, _, _)| dl + dw <= left || dl >= left + box_w);
            // Reicht ein zweizeiliger Kasten in die Preisachse, endet die Achse
            // für Beschriftung und Preiskasten über ihm (Codex S4 R2).
            if left + box_w > pw + 1 {
                box_top.min(ph)
            } else {
                ph
            }
        } else {
            ph
        };
        if gutter_end < ph {
            prices.retain(|(t, _)| *t + box_h + pad_y <= gutter_end);
            stacked_price_axis.retain(|(t, _, _)| *t + box_h <= gutter_end);
            if let Some((lp_top, lp_h, ink, p_lab, cd_lab)) = last_price_tag.take() {
                if lp_top + lp_h <= gutter_end {
                    last_price_tag = Some((lp_top, lp_h, ink, p_lab, cd_lab));
                } else if lp_top + box_h <= gutter_end {
                    last_price_tag = Some((lp_top, box_h, ink, p_lab, None));
                }
            }
        }

        // Preis an der Maus im Kasten auf der Preisachse, nie unter die
        // Fläche oder in den Zeitkasten hinein.
        if let Some(c) = &cross {
            let top = (c.row - (box_h - 1) / 2).clamp(0, (gutter_end - box_h).max(0));
            scene.overlays.extend(axis_tag(
                layout,
                top,
                box_h.min(gutter_end - top),
                Ink::LabelBack,
            ));
            let text = axis.format.text(c.price);
            let left = price_x + indent(&text);
            scene
                .labels
                .extend(label(text, left, top, TextStyle::Crosshair, price_clip));
            // Achsenbeschriftungen weichen dem Kasten samt Rand, Texte der
            // Preislinien und der aktuelle Preiskasten dem Kasten selbst.
            prices.retain(|(t, _)| *t + box_h + pad_y <= top || *t >= top + box_h + pad_y);
            stacked_price_axis.retain(|(t, _, _)| *t + box_h <= top || *t >= top + box_h);
            if let Some((lp_top, lp_h, ink, p_lab, cd_lab)) = last_price_tag.take() {
                let hits_price = !(lp_top + box_h <= top || lp_top >= top + box_h);
                if !hits_price {
                    let hits_cd = cd_lab.is_some()
                        && !(lp_top + lp_h <= top || lp_top + box_h >= top + box_h);
                    if hits_cd {
                        last_price_tag = Some((lp_top, box_h, ink, p_lab, None));
                    } else {
                        last_price_tag = Some((lp_top, lp_h, ink, p_lab, cd_lab));
                    }
                }
            }
        }

        // Werte links oben in der Fläche: so wenige Zeilen wie möglich,
        // eine, zwei oder vier. Mit Namen steht er vorn oder in einer
        // eigenen ersten Zeile, aber nur, wo das Ganze hinpasst; sonst gehen
        // die vier Werte vor (Codex Raster R2). Ist er zu breit, fallen
        // zuerst seine hinteren Teile weg, dann endet er mit `…`
        // ([`name_candidates`], Bildprüfung Formeln); in der Höhe gehen die
        // Werte weiter vor.
        let parts = legend_parts(&column, decor.tick);
        let avail = pw - 2 * text.left;
        let wide = |rows: &Vec<Vec<Piece>>| rows.iter().all(|r| text.row_width(r) <= avail);
        let tall =
            |rows: &Vec<Vec<Piece>>| legend_top + rows.len() as i64 * text.row_h + pad_y <= ph;
        let halves = || vec![value_pieces(&parts[..2]), value_pieces(&parts[2..])];
        let single = || parts.iter().map(|p| value_pieces([p])).collect();
        let named: Vec<Vec<Vec<Piece>>> = name.map_or_else(Vec::new, |n| {
            name_candidates(n, avail, |t| text.row_width(&name_pieces(t)))
                .into_iter()
                .flat_map(|n| {
                    let name = || name_pieces(&n);
                    let before = |rows: Vec<Vec<Piece>>| {
                        std::iter::once(name()).chain(rows).collect::<Vec<_>>()
                    };
                    let mut first = halves();
                    first[0].splice(0..0, name());
                    [
                        vec![name().into_iter().chain(value_pieces(&parts)).collect()],
                        first,
                        before(halves()),
                        before(single()),
                    ]
                })
                .collect()
        });
        let plain = [vec![value_pieces(&parts)], halves()];
        let rows = named
            .into_iter()
            .find(|rows| wide(rows) && tall(rows))
            .or_else(|| plain.into_iter().find(wide))
            .unwrap_or_else(single);
        for row in rows {
            let (_, right) = text.legend_row(&mut scene, row, text.left, legend_bottom, p);
            legend_right = legend_right.max(right);
            legend_bottom += text.row_h;
        }
        cross_boxes.push((0, decor.top, legend_right, legend_bottom - decor.top));
    }
    // Ohne Fadenkreuz steht an seiner Stelle nur der Name (Raster, Wunsch
    // nach dem Live-Test). Ohne Kerzen rückt der mittige Hinweis unter ihn
    // (Bildprüfung Raster); passt er dort nicht ganz, etwa die Treffer der
    // Tickersuche in einer kleinen Zelle, geht er vor und der Name fehlt
    // (Codex Raster R2). Zu breit fallen erst seine hinteren Teile weg, dann
    // endet er mit `…` ([`fit_name`], Bildprüfung Formeln).
    if legend_right == 0
        && let Some(n) = name
    {
        let n = fit_name(n, pw - 2 * text.left, |t| text.row_width(&name_pieces(t)));
        let row = name_pieces(&n);
        let right = text.left + text.row_width(&row);
        let bottom = legend_top + text.row_h;
        let below = (bottom + pad_y) as f64;
        let y0 = f64::from(p.y0);
        let moved: Option<Vec<f64>> = scene
            .hints
            .iter()
            .map(|hint| {
                let half = (hint.text.lines().count().max(1) as i64 * box_h) as f64 / 2.0;
                if hint.center_y - half - y0 >= below {
                    Some(hint.center_y)
                } else if below + 2.0 * half <= ph as f64 {
                    Some(y0 + below + half)
                } else {
                    None
                }
            })
            .collect();
        if right <= pw
            && bottom <= ph
            && let Some(moved) = moved
        {
            for (hint, y) in scene.hints.iter_mut().zip(moved) {
                hint.center_y = y;
            }
            text.legend_row(&mut scene, row, text.left, legend_top, p);
            legend_right = right;
            legend_bottom = bottom;
            cross_boxes.push((0, decor.top, right, bottom - decor.top));
        }
    }
    // Zustand einer leeren Fläche in der Schrift der Bedienung; nur die
    // getippte Eingabe behält die Spalten der Treffer.
    if hint_face != Face::Mono {
        let style = notice.as_ref().map_or(TextStyle::Normal, Notice::style);
        for hint in std::mem::take(&mut scene.hints) {
            scene.labels.extend(hint_labels(&hint, &text, style));
        }
    }
    // Indikatoren: Zeilen unter den Werten des Fadenkreuzes bzw. dem Namen,
    // Unterflächen samt ihrem Fadenkreuz. Werte an der Spalte der Maus,
    // sonst an der letzten Kerze.
    // Beim Laden stehen sie noch nicht da.
    if let Some(layer) = decor.studies.filter(|_| !bars.is_empty()) {
        // Erste und letzte Kerze der Spalte: Linien zeigen die letzte, das
        // Volumen das größte, wie gezeichnet (Codex Indikatoren R1).
        let span = column
            .map(|c| (c.first, c.last))
            .or(bars.len().checked_sub(1).map(|l| (l, l)));
        let (tick_decimals, _) = studies::tick_parts(decor.tick);
        let top = legend_bottom;
        // Eine Warnung wie „Kurse verzögert“ geht den letzten Zeilen vor.
        let reserve = notice.as_ref().filter(|n| !n.typed).map_or(0, |n| {
            let face = n.face();
            let rows = wrap_rows(&n.text, pw - 2 * text.left, |t| text.width(t, face));
            rows.lines().count() as i64 * text.row_h + text.clear
        });
        if let Some((right, bottom)) = studies::legend(
            &mut scene,
            bars,
            layer,
            span,
            layout,
            metrics,
            &axis.format,
            tick_decimals,
            top,
            reserve,
            view.drawn_range(bars.len()),
        ) {
            cross_boxes.push((0, top, right, bottom - top));
            legend_right = legend_right.max(right);
            legend_bottom = bottom;
        }
        studies::draw_panes(
            &mut scene,
            bars,
            view,
            layout,
            layer,
            metrics,
            &axis.format,
            decor.tick,
            span,
            // Fadenkreuz in den Unterflächen nur über Kerzen, wie der
            // Schlüssel des Bildes ([`crosshair::column_at`], Codex
            // Indikatoren R1).
            cursor.filter(|_| column.is_some()),
        );
    }
    // Zustand oben rechts in der Fläche auf der Höhe der ersten Zeile der
    // Legende. Nur eine Eingabe mit ihren Treffern steht als Menü da, mit
    // linksbündigen Zeilen: die erste und eine mit `>` beginnende betont,
    // die übrigen gedimmt. Neben den Werten des Fadenkreuzes, wenn er dort
    // ungekürzt passt; sonst darunter, wenn er dort ungekürzt passt; sonst
    // gekürzt, wo die erste Zeile ganz passt. Zeilen, die unten nicht mehr
    // passen, fallen weg. Passt nicht einmal die erste Zeile, steht er nur
    // im Fenstertitel (Bildprüfung Paket 2).
    if let Some(notice) = notice.filter(|_| !bars.is_empty()) {
        let face = notice.face();
        let width_of = |t: &str| text.width(t, face);
        // Ein Zustand bricht im schmalen Chart um, statt zu fehlen: Ohne ihn
        // sähen verzögerte Kerzen aus wie aktuelle.
        let wrapped =
            (!notice.typed).then(|| wrap_rows(&notice.text, pw - 2 * text.left, width_of));
        let rows: Vec<&str> = wrapped.as_deref().unwrap_or(&notice.text).lines().collect();
        // Rand des Menüs um die Eingabe; ein Zustand hat keinen.
        let pad = if notice.typed { pad_x } else { 0 };
        let pad_v = if notice.typed { pad_y } else { 0 };
        // Gekürzt wird an einer Wortgrenze, damit kein halbes Wort wie „S“
        // von „STK“ stehen bleibt.
        let fit = |text: &str, inner: i64| -> String {
            let mut out: String = text.to_owned();
            while !out.is_empty() && width_of(&out) > inner {
                out.pop();
            }
            let cut_in_word = text[out.len()..].starts_with(|c: char| !c.is_whitespace());
            if cut_in_word && let Some(space) = out.rfind(char::is_whitespace) {
                out.truncate(space);
            }
            out.trim_end().to_owned()
        };
        // Kasten mit Breite höchstens `avail` ab `top`: Zeilen und Breite,
        // oder `None`, wenn die erste Zeile nicht ganz hineinpasst.
        let place = |avail: i64, top: i64| -> Option<(Vec<String>, i64)> {
            let inner = avail - 2 * pad;
            let first = *rows.first()?;
            if width_of(first) > inner || top + text.row_h + 2 * pad_v > ph {
                return None;
            }
            let fits_rows = usize::try_from((ph - top - 2 * pad_v) / text.row_h).unwrap_or(0);
            // Passen nicht alle Zeilen, bleibt die gewählte (`>`) sichtbar:
            // Die Zeilen darüber fallen dann weg, die erste bleibt (Codex
            // Paket 2 R1).
            let selected = rows.iter().position(|r| r.starts_with('>'));
            let shown: Vec<&str> = match selected {
                Some(sel) if fits_rows >= 2 && sel >= fits_rows => {
                    let from = sel + 2 - fits_rows;
                    std::iter::once(first)
                        .chain(rows[from..=sel].iter().copied())
                        .collect()
                }
                _ => rows.iter().take(fits_rows).copied().collect(),
            };
            let texts: Vec<String> = shown
                .into_iter()
                .map(|r| fit(r, inner))
                .filter(|t| !t.is_empty())
                .collect();
            let box_w = texts.iter().map(|t| width_of(t)).max().unwrap_or(0) + 2 * pad;
            Some((texts, box_w))
        };
        let edge = pw - text.left;
        let left_of = if legend_right > 0 {
            legend_right + text.gap(16.0)
        } else {
            text.left
        };
        let beside = place(edge - left_of, legend_top).map(|p| (legend_top, p));
        let below_top = legend_bottom + text.clear;
        let below = (legend_bottom > legend_top)
            .then(|| place(edge - text.left, below_top).map(|p| (below_top, p)))
            .flatten();
        let whole = |c: &Option<(i64, (Vec<String>, i64))>| {
            c.as_ref()
                .is_some_and(|(_, (t, _))| t.iter().zip(&rows).all(|(a, b)| a == b.trim_end()))
        };
        let chosen = if whole(&beside) || (!whole(&below) && beside.is_some()) {
            beside
        } else {
            below.or(beside)
        };
        if let Some((top, (texts, box_w))) = chosen {
            let left = edge - box_w;
            let height = texts.len() as i64 * text.row_h + 2 * pad_v;
            let rect = (left, top, box_w, height);
            if notice.typed {
                crate::ui::popup(&mut scene, rect, scale);
            }
            cross_boxes.push(rect);
            for (k, row) in texts.into_iter().enumerate() {
                let y = top + pad_v + k as i64 * text.row_h;
                if !notice.typed {
                    let row = vec![piece(row, face, notice.style(), 0.0)];
                    text.legend_row(&mut scene, row, left, y, p);
                    continue;
                }
                let style = if k == 0 || row.starts_with('>') {
                    TextStyle::Crosshair
                } else {
                    TextStyle::Normal
                };
                let y = y + (text.row_h - box_h) / 2;
                scene.labels.extend(label(row, left + pad, y, style, p));
            }
        }
    }
    // Texte der Rolls rücken unter Name, Legende und Werte des
    // Fadenkreuzes, statt mit den Texten der Preislinien zu weichen.
    if !rolls_shown.is_empty() {
        let taken: Vec<(i64, i64, i64, i64)> = line_labels
            .plot
            .iter()
            .map(|(r, _)| *r)
            .chain(cross_boxes.iter().copied())
            .collect();
        let marks = roll_view::place_roll_labels(
            rolls_shown,
            layout,
            metrics,
            decor.top + status_h + text.edge,
            &taken,
        );
        line_labels
            .plot
            .extend(marks.into_iter().map(|(r, l)| (r, vec![l])));
    }
    // Schilder der Positions-, Zeichnungs- und aktuellen Preislinie an den
    // Achsen (unter dem Fadenkreuz, über der regulären Achsenbeschriftung).
    // Nur der Kurs ist in seiner Farbe gefüllt; die übrigen tragen ihre
    // Farbe im Text.
    let mut axis_backs: Vec<Overlay> = Vec::new();
    for (top, ink, label) in &mut stacked_price_axis {
        axis_backs.extend(axis_tag(layout, *top, box_h, Ink::LabelBack));
        label.style = tag_style(*ink);
    }
    let mut last_price_labels: Vec<Label> = Vec::new();
    if let Some((lp_top, lp_h, ink, p_lab, cd_lab)) = last_price_tag {
        axis_backs.extend(axis_tag(layout, lp_top, lp_h, ink));
        last_price_labels.push(p_lab);
        last_price_labels.extend(cd_lab);
    }
    // Schaltflächen „Log“ und „Auto“ in der Ecke unter der Preisachse; weichen
    // einem Zeitkasten des Fadenkreuzes und verdrängen überlappende Zeit-Texte.
    let scale_btns = layout.scale_buttons(decor.auto_button.is_some(), decor.log_button.is_some());
    let show_log = decor
        .log_button
        .zip(scale_btns.log)
        .filter(|&(_, r)| !cross_boxes.iter().any(|c| intersects(r, *c)));
    let show_auto = decor
        .auto_button
        .zip(scale_btns.auto)
        .filter(|&(_, r)| !cross_boxes.iter().any(|c| intersects(r, *c)));
    for (_, (bx, _, bw, _)) in show_log
        .map(|(s, r)| (s.active, r))
        .into_iter()
        .chain(show_auto.map(|(_, r)| (false, r)))
    {
        times.retain(|(l, r, _)| *r + pad_x <= bx || *l >= bx + bw);
        draw_time_axis.retain(|&(dl, dw, _, _)| dl + dw <= bx || dl >= bx + bw);
    }
    for (left, box_w, ink, label) in &mut draw_time_axis {
        let rect = (*left, tt + 1, *box_w, h - tt - 1);
        axis_backs.extend(time_tag(rect, scale, Ink::LabelBack));
        label.style = tag_style(*ink);
    }
    // Ohne Fläche im Ruhezustand; eingeschaltet grau wie jede Auswahl.
    let mut buttons = Scene::default();
    let corner = [
        show_log.map(|(s, r)| (r, "Log", "L", Control::choice(s.active), s.hovered)),
        show_auto.map(|(s, r)| (r, "Auto", "A", Control::Quiet, s == AutoButton::Hovered)),
    ];
    for (rect, long, short, control, hover) in corner.into_iter().flatten() {
        let (_, _, bw, bh) = rect;
        let Some(name) = [long, short].into_iter().find(|t| width_of(t) + 2 <= bw) else {
            continue;
        };
        let inset = (2.0 * scale).round() as i64;
        if box_h <= bh {
            let rect = crate::ui::inset(rect, inset, inset);
            crate::ui::button(&mut buttons, rect, box_h, scale, name, control, hover);
        }
    }
    axis_backs.append(&mut buttons.overlays);
    let scale_labels = buttons.labels;
    // Schaltfläche „»“ unten rechts in der Kerzenfläche, wenn die neueste
    // Kerze außerhalb des Bildes liegt. Der Zeitkasten des Fadenkreuzes ist
    // bereits ausgewichen, sodass der Button auch unter dem Mauszeiger
    // klickbar bleibt.
    let mut jump_label: Option<Label> = None;
    if let (Some(jb), Some(jrect @ (jx, jy, jw, jh))) = (decor.jump_latest, jump_rect)
        && !cross_boxes.iter().any(|c| intersects(jrect, *c))
    {
        cross_boxes.push(jrect);
        let mut button = Scene::default();
        let hovered = jb == JumpButton::Hovered;
        let back = if hovered {
            Ink::HoverBack
        } else {
            Ink::PopupBack
        };
        crate::ui::outlined(
            &mut button,
            jrect,
            scale,
            crate::ui::CONTROL_RADIUS,
            back,
            Ink::Edge,
        );
        crate::ui::text(
            &mut button,
            jrect,
            box_h,
            "»",
            Face::Button,
            TextStyle::Strong,
        );
        axis_backs.append(&mut button.overlays);
        jump_label = button.labels.pop();
        scene.targets.push(Target {
            rect: area(jx, jy, jw, jh),
            tag: TargetTag::JumpToLatest,
        });
    }
    // Texte der Preislinien und Zeichnungen in der Fläche weichen den Werten
    // und dem Zeitkasten des Fadenkreuzes (Codex Optionen R1).
    line_labels
        .plot
        .retain(|(r, _)| !cross_boxes.iter().any(|c| intersects(*r, *c)));
    // Texte und Punkte an Kerzen (Pivots, TD Sequential) weichen den Kästen
    // des Fadenkreuzes, der Legende und des Zustands, den Texten der
    // Preislinien und der Leiste oben in der Fläche; ein Signal ohne Platz
    // wird zum Punkt.
    let (mark_texts, mark_dots) = match decor.studies {
        Some(layer) => {
            let taken: Vec<(i64, i64, i64, i64)> = cross_boxes
                .iter()
                .copied()
                .chain(line_labels.plot.iter().map(|(r, _)| *r))
                .chain(std::iter::once((0, 0, pw, decor.top)))
                .collect();
            let marks = studies::study_marks(
                bars,
                &look.drawn(bars),
                view,
                layer,
                metrics,
                decor.tick,
                &taken,
            );
            let texts: Vec<Label> = marks.texts.into_iter().map(|(_, l)| l).collect();
            let dots: Vec<Overlay> = marks.dots.into_iter().map(|(_, d)| d).collect();
            (texts, dots)
        }
        None => (Vec::new(), Vec::new()),
    };
    let backs: Vec<Overlay> = mark_dots
        .into_iter()
        .chain(axis_backs)
        .chain(
            line_labels
                .plot
                .iter()
                .filter_map(|&(rect, _)| text.ground(rect)),
        )
        .collect();
    scene.overlays.splice(plot_backs_at..plot_backs_at, backs);
    // Achsentext vor dem Text des Fadenkreuzes, damit dessen Kästen oben liegen.
    let mut labels: Vec<Label> = prices.into_iter().map(|(_, l)| l).collect();
    labels.extend(stacked_price_axis.into_iter().map(|(_, _, l)| l));
    labels.extend(last_price_labels);
    labels.extend(times.into_iter().map(|(_, _, l)| l));
    labels.extend(draw_time_axis.into_iter().map(|(_, _, _, l)| l));
    labels.extend(scale_labels);
    labels.extend(jump_label);
    labels.extend(mark_texts);
    labels.extend(line_labels.plot.into_iter().flat_map(|(_, l)| l));
    labels.append(&mut scene.labels);
    scene.labels = labels;
    scene
}

#[cfg(test)]
mod tests {
    use super::plot_text::testing::{rows, text_box};
    use super::*;
    use crate::decimal::format_fixed;
    use crate::geometry;
    use crate::nav::{Input, Navigator};
    use jiff::tz::TimeZone;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 4000.0 + ((i * 7) % 40) as f64 * 0.25;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p + 0.5,
                    volume: 0.0,
                }
            })
            .collect()
    }

    fn overlaps(a: &Label, b: &Label, metrics: TextMetrics, scale: f64) -> bool {
        let a = text_box(a, metrics, scale);
        let b = text_box(b, metrics, scale);
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    #[test]
    fn only_a_repeated_dense_view_keeps_geometry() {
        let bars = bars(5000);
        let plot = ChartLayout::new(700, 500, 1.0, METRICS, 7).plot;
        let mut view = Viewport::with_left_edge(0.0, 0.1, 3990.0, 4020.0, plot, 1.0);
        let mut cache = SeriesCache::default();
        for _ in 0..2 {
            cache.series(&bars, SeriesLook::default(), &view, true);
            assert!(cache.scene.is_none());
            view.anchor_center += 1;
        }
        let first = cache.series(&bars, SeriesLook::default(), &view, true);
        let second = cache.series(&bars, SeriesLook::default(), &view, true);
        assert_eq!(first, second);
        assert_eq!(cache.scene.as_ref(), Some(&first));
        assert!(first.rects.len() <= 2 * plot.width as usize);
        cache.invalidate();
        assert!(cache.scene.is_none());
        cache.series(&bars, SeriesLook::default(), &view, true);
        assert!(cache.scene.is_some());
        view.spacing = crate::view::SUBPIXEL;
        for _ in 0..2 {
            cache.series(&bars, SeriesLook::default(), &view, true);
            assert!(cache.scene.is_none());
        }
    }

    #[test]
    fn layout_reserves_the_axes() {
        let l = ChartLayout::new(1000, 600, 2.0, METRICS, 7);
        assert_eq!(l.box_h, 32);
        // 7 · 7,8 · 2 = 109,2 → 110, dazu 2 · 16 Rand und 1 px Linie.
        assert_eq!(l.plot.width, 1000 - 143);
        assert_eq!(l.plot.height, 600 - (32 + 16 + 1));
        let tiny = ChartLayout::new(50, 20, 2.0, METRICS, 7);
        assert!(tiny.plot.is_empty());
    }

    #[test]
    fn price_width_covers_every_view() {
        let tick = Tick::of(0.25);
        // 4000 … 4011: 4 Stellen vorne, mit Spanne sicher 4, dazu ,00.
        assert_eq!(price_chars(&bars(100), tick), 7);
        let tiny = [Bar {
            time: 0,
            open: 0.01,
            high: 0.01,
            low: 0.01,
            close: 0.01,
            volume: 0.0,
        }];
        // Kann unter 0 reichen: Minus.
        assert_eq!(price_chars(&tiny, Tick::of(0.01)), 5);
        // Ohne Kerzen 0 bis 1, mit Rand nach unten: „-0.09“.
        assert_eq!(price_chars(&[], Tick::of(0.01)), 5);
        // Codex S4 R2: 1 000 000 bis 2 000 000 mit Tick 1e-16 bleibt über 0
        // und braucht 24 Zeichen („2050000.0000000000000000“), kein Minus.
        let wide = [1_000_000.0, 2_000_000.0].map(|p| Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
            volume: 0.0,
        });
        assert_eq!(price_chars(&wide, Tick::of(1e-16)), 24);
        // Codex S4 R3: 1 bis 2 000 000 reicht unter 0 („-99999.…“, 23
        // Zeichen), das obere Ende braucht 24; nicht 25.
        for part in [&wide[..], &wide[..1], &wide[1..]] {
            let (lo, hi) = view_range(part, 1e-16);
            assert!(lo > 0.0);
            assert!(format_fixed(hi.trunc(), 16).len() <= 24);
        }
        let wider = [1.0, 2_000_000.0].map(|p| Bar {
            time: 0,
            open: p,
            high: p,
            low: p,
            close: p,
            volume: 0.0,
        });
        assert_eq!(price_chars(&wider, Tick::of(1e-16)), 24);
        let huge = [Bar {
            time: 0,
            open: 1e300,
            high: 1e300,
            low: 1e300,
            close: 1e300,
            volume: 0.0,
        }];
        assert!(price_chars(&huge, Tick::of(0.01)) > MAX_PRICE_CHARS);
    }

    /// Preisbereich der Ansicht über genau diese Kerzen.
    fn view_range(visible: &[Bar], tick: f64) -> (f64, f64) {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 100,
            height: 100,
        };
        let mut v = Viewport::with_left_edge(0.0, 8.0, 0.0, 1.0, plot, 1.0);
        v.fit_prices(visible, tick);
        (v.price_lo, v.price_hi)
    }

    proptest::proptest! {
        /// Jede Ansicht über einen Teil der Reihe hat Endpunkte, deren Text
        /// (mit Minus) in `price_chars` passt (Codex S4 R2).
        #[test]
        fn price_chars_covers_every_view(
            lo in -1e7f64..1e9,
            span_log in -3.0f64..8.0,
            tick_i in 0usize..6,
            n in 1usize..40,
            from in 0usize..40,
            len in 1usize..40,
        ) {
            let tick_f = [0.01, 0.25, 1e-8, 1e-16, 5.0, 0.03125][tick_i];
            let span = 10f64.powf(span_log);
            let data: Vec<Bar> = (0..n)
                .map(|i| {
                    let p = lo + span * ((i * 7919) % n) as f64 / n as f64;
                    Bar { time: i as i64, open: p, high: p, low: p, close: p, volume: 0.0 }
                })
                .collect();
            let tick = Tick::of(tick_f).unwrap();
            let chars = price_chars(&data, Some(tick));
            let from = from.min(n - 1);
            let part = &data[from..(from + len).min(n)];
            let (vlo, vhi) = view_range(part, tick_f);
            for x in [vlo, vhi] {
                // Mit der Schreibweise der Achse; bei 1/32 Zweiunddreißigstel.
                let format = PriceFormat::with_decimals(Some(tick), tick.decimals());
                let text = format.text(x.trunc());
                let need = text.trim_start_matches('-').len() + usize::from(x < 0.0);
                proptest::prop_assert!(need <= chars, "{x}: {need} > {chars}");
            }
        }
    }

    /// Kerzen um 98 765 mit vier Stellen, Tick 0,0001.
    fn long_prices(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 98_765.0 + ((i * 7) % 40) as f64 * 0.0125;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p + 0.5,
                    volume: 0.0,
                }
            })
            .collect()
    }

    /// Codex S4 R1: Ab der Mindestgröße steht jeder Text ganz in seinem
    /// Ausschnitt, auch Werte und Zeitraum des Fadenkreuzes über Mitternacht
    /// bei zusammengefassten Spalten; der Kasten des Preises bleibt in der
    /// Höhe der Fläche.
    #[test]
    fn every_text_fits_its_clip_from_the_minimum_size() {
        let tz = TimeZone::get("America/Chicago").unwrap();
        let mut two_lines = 0;
        for (data, tick_f) in [(bars(3000), 0.25), (long_prices(3000), 0.0001)] {
            let tick = Tick::of(tick_f);
            let index = TimeIndex::new(&data, tz.clone(), 300);
            let pc = price_chars(&data, tick);
            let legend = crosshair::legend_part_chars(&data, tick);
            let (wl, hl) = min_window_logical(pc, legend, index.crosshair_line_chars(), METRICS);
            // Auch die kleinere Mindestgröße einer Zelle im Raster.
            let (cl, rl) = min_cell_logical(pc, legend, index.crosshair_line_chars(), METRICS);
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
                status: None,
                gaps: &[],
                session_breaks: &[],
                top: 0,
                lines: &[],
                name: None,
                weekend_from: None,
                drawings: None,
                auto_button: None,
                log_button: None,
                studies: None,
                last_price: None,
                show_grid: false,
                extended_hours: false,
                jump_latest: None,
                sync_column: None,
                options: None,
                rolls: &[],
                year_opens: &[],
            };
            // Auch mit Namen wie in einer Zelle des Rasters (Codex Raster R2)
            // und mit eingeblendeter „Auto“-Schaltfläche.
            for (scale, decor) in [1.0, 1.25, 1.5, 2.0].into_iter().flat_map(|s| {
                [
                    (s, decor),
                    (
                        s,
                        Decor {
                            name: Some("TESTZ6"),
                            auto_button: Some(AutoButton::Shown),
                            ..decor
                        },
                    ),
                ]
            }) {
                let (wmin, hmin) = ((wl * scale).ceil() as u32, (hl * scale).ceil() as u32);
                let cell = ((cl * scale).ceil() as u32, (rl * scale).ceil() as u32);
                for (w, h) in [(wmin, hmin), cell, (wmin + 37, hmin + 11), (1800, 1050)] {
                    let layout = ChartLayout::new(w, h, scale, METRICS, pc);
                    let (pw, ph) = (f64::from(layout.plot.width), f64::from(layout.plot.height));
                    let mut nav = Navigator::new(tick_f);
                    let mut views = vec![nav.layout(&data, layout.plot, scale)];
                    for _ in 0..6 {
                        nav.input(&data, Input::Pinch(-1.0));
                    }
                    views.push(nav.layout(&data, layout.plot, scale));
                    assert!(views[1].spacing_px() < 1.0);
                    for view in &views {
                        let mut hit_count = 0usize;
                        for k in 0..24 {
                            for y in [0.5, ph / 2.0, ph - 0.5] {
                                let x = (f64::from(k) + 0.5) * pw / 24.0;
                                let has_hit =
                                    crosshair::crosshair(&data, view, Some((x, y))).is_some();
                                let scene = chart_scene(&data, view, &layout, decor, Some((x, y)));
                                let cross = scene
                                    .labels
                                    .iter()
                                    .filter(|l| l.style == TextStyle::Crosshair)
                                    .count();
                                if has_hit {
                                    hit_count += 1;
                                    assert!(cross >= 3, "{w}×{h} @{scale}: {cross}");
                                }
                                for l in &scene.labels {
                                    let (left, top, right, bottom) = text_box(l, METRICS, scale);
                                    let c = l.clip;
                                    assert!(
                                        left >= i64::from(c.x0)
                                            && right <= i64::from(c.x0) + i64::from(c.width)
                                            && top >= i64::from(c.y0)
                                            && bottom <= i64::from(c.y0) + i64::from(c.height),
                                        "{w}×{h} @{scale}: {l:?}"
                                    );
                                }
                                for o in &scene.overlays {
                                    if o.x == layout.plot.width as i32 + 1
                                        && o.y < layout.plot.height as i32
                                    {
                                        assert!(o.y + o.h as i32 <= layout.plot.height as i32);
                                    }
                                }
                                // Kein Text überdeckt einen anderen, auch über
                                // verschiedene Ausschnitte (Codex S4 R2).
                                let rects: Vec<(i64, i64, i64, i64, &str)> = scene
                                    .labels
                                    .iter()
                                    .map(|l| {
                                        let (x0, y0, x1, y1) = text_box(l, METRICS, scale);
                                        (x0, y0, x1, y1, l.text.as_str())
                                    })
                                    .collect();
                                for (i, a) in rects.iter().enumerate() {
                                    for b in &rects[i + 1..] {
                                        let apart =
                                            a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1;
                                        assert!(
                                            apart,
                                            "{w}×{h} @{scale}, Maus {x},{y}: {a:?} {b:?}"
                                        );
                                    }
                                }
                                // Zeit in zwei Zeilen: Preis, Zeit 2, Werte ≥ 1.
                                if cross >= 4 && y == ph - 0.5 && k >= 16 {
                                    let time_lines = scene
                                        .labels
                                        .iter()
                                        .filter(|l| {
                                            l.style == TextStyle::Crosshair
                                                && f64::from(l.clip.y0) > ph / 2.0
                                                && l.clip.x0 == 0
                                        })
                                        .count();
                                    two_lines += usize::from(time_lines == 2);
                                }
                            }
                        }
                        assert!(hit_count >= 16 * 3, "{w}×{h} @{scale}: {hit_count}");
                    }
                }
            }
        }
        // Der zweizeilige Zeitkasten unten rechts kam vor.
        assert!(two_lines > 0);
    }

    #[test]
    fn the_minimum_window_has_a_floor() {
        assert_eq!(min_window_logical(7, 9, 23, METRICS), MIN_WINDOW_LOGICAL);
        assert_eq!(min_cell_logical(7, 9, 23, METRICS), MIN_CELL_LOGICAL);
        // Viel Text: Zelle und Fenster brauchen gleich viel Breite.
        assert_eq!(
            min_cell_logical(24, 60, 40, METRICS).0,
            min_window_logical(24, 60, 40, METRICS).0
        );
        let (w, _) = min_window_logical(24, 30, 23, METRICS);
        assert!(w > MIN_WINDOW_LOGICAL.0);
    }

    #[test]
    fn scene_has_axes_and_a_crosshair_without_overlap() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        for scale in [1.5, 2.0] {
            let layout = ChartLayout::new(1800, 1050, scale, METRICS, price_chars(&data, tick));
            let mut nav = Navigator::new(0.25);
            let view = nav.layout(&data, layout.plot, scale);
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
                status: None,
                gaps: &[],
                session_breaks: &[],
                top: 0,
                lines: &[],
                name: None,
                weekend_from: None,
                drawings: None,
                auto_button: None,
                log_button: None,
                studies: None,
                last_price: None,
                show_grid: false,
                extended_hours: false,
                jump_latest: None,
                sync_column: None,
                options: None,
                rolls: &[],
                year_opens: &[],
            };
            let idle = chart_scene(&data, &view, &layout, decor, None);
            assert!(idle.labels.iter().all(|l| l.style != TextStyle::Crosshair));
            assert_eq!(idle.overlays.len(), 2);
            assert!(idle.labels.len() > 4);
            let x = f64::from(layout.plot.width) / 2.0;
            let y = f64::from(layout.plot.height) / 3.0;
            let scene = chart_scene(&data, &view, &layout, decor, Some((x, y)));
            let cross: Vec<&Label> = scene
                .labels
                .iter()
                .filter(|l| l.style == TextStyle::Crosshair)
                .collect();
            // Zeit, Preis und die vier Werte der Kerze in einer Zeile.
            assert_eq!(cross.len(), 6);
            let rows = rows(&scene, METRICS, scale);
            assert!(
                rows.iter()
                    .any(|r| r.starts_with("O  ") && r.contains("  C  "))
            );
            assert_eq!(
                scene
                    .overlays
                    .iter()
                    .filter(|o| o.ink == Ink::Crosshair)
                    .count(),
                2
            );
            for (i, a) in scene.labels.iter().enumerate() {
                for b in &scene.labels[i + 1..] {
                    if a.clip == b.clip {
                        assert!(!overlaps(a, b, METRICS, scale), "{a:?} / {b:?}");
                    }
                }
            }
            // Maus über der Achse: kein Fadenkreuz.
            let off = chart_scene(
                &data,
                &view,
                &layout,
                decor,
                Some((f64::from(layout.plot.width) + 5.0, y)),
            );
            assert_eq!(off.overlays.len(), 2);
        }
    }

    fn chicago() -> TimeZone {
        TimeZone::get("America/Chicago").unwrap()
    }

    #[test]
    fn a_status_replaces_the_empty_hint() {
        let index = TimeIndex::new(&[], chicago(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&[], layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: Some("lädt"),
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        // Mittig, in Inter, ohne Kasten und ohne Preise einer gedachten Spanne.
        let scene = chart_scene(&[], &view, &layout, decor, None);
        assert!(scene.hints.is_empty());
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Lädt …"]);
        let (left, top, right, bottom) = text_box(&scene.labels[0], METRICS, 1.0);
        let p = layout.plot;
        assert!((left + right - i64::from(p.width)).abs() <= 2);
        assert!((top + bottom - i64::from(p.height)).abs() <= 2);
        assert!(scene.overlays.iter().all(|o| o.ink == Ink::Axis));
        // Eine getippte Eingabe behält ihre Spalten.
        let typed = Decor {
            status: Some("Eingabe: X"),
            ..decor
        };
        let scene = chart_scene(&[], &view, &layout, typed, None);
        assert_eq!(scene.hints[0].text, "Eingabe: X");
        let plain = Decor {
            status: None,
            ..decor
        };
        let scene = chart_scene(&[], &view, &layout, plain, None);
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, [geometry::EMPTY_HINT]);
    }

    #[test]
    fn a_wide_status_wraps_in_a_narrow_plot() {
        // Fläche 220 − (32 + 17) = 171 breit, innen 155.
        let index = TimeIndex::new(&[], chicago(), 300);
        let layout = ChartLayout::new(220, 300, 1.0, METRICS, 4);
        let view = Navigator::new(0.25).layout(&[], layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: Some("getrennt, neuer Versuch in 5 s"),
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let scene = chart_scene(&[], &view, &layout, decor, None);
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["TWS getrennt, neuer", "Versuch in 5 s"]);
        for l in &scene.labels {
            let (left, _, right, _) = text_box(l, METRICS, 1.0);
            assert!(left >= 8 && right <= 163, "{l:?}");
            assert_eq!(l.style, TextStyle::Drawing(crate::DrawingColor::Amber));
        }
        // Breit genug: unverändert.
        let wide = ChartLayout::new(1200, 300, 1.0, METRICS, 4);
        let view = Navigator::new(0.25).layout(&[], wide.plot, 1.0);
        let scene = chart_scene(&[], &view, &wide, decor, None);
        assert_eq!(scene.labels[0].text, "TWS getrennt, neuer Versuch in 5 s");
    }

    #[test]
    fn wrap_rows_breaks_at_spaces_and_keeps_inner_gaps() {
        let len = |t: &str| t.chars().count() as i64;
        assert_eq!(wrap_rows("abc def ghi", 7, len), "abc def\nghi");
        assert_eq!(wrap_rows("abc def ghi", 11, len), "abc def ghi");
        // Ein zu langes Wort steht allein.
        assert_eq!(wrap_rows("abcdefghij kl", 5, len), "abcdefghij\nkl");
        assert_eq!(wrap_rows("abcdefghij", 5, len), "abcdefghij");
        // Spalten der Tickersuche bleiben, führende Leerzeichen auch.
        assert_eq!(wrap_rows("> AB   CD   EFGH", 11, len), "> AB   CD\nEFGH");
        assert_eq!(wrap_rows("  ab cd", 4, len), "  ab\ncd");
        // Nur zu breite Zeilen werden umbrochen.
        assert_eq!(
            wrap_rows("Eingabe: X\n> ABCD STK NASDAQ", 12, len),
            "Eingabe: X\n> ABCD STK\nNASDAQ"
        );
        assert_eq!(wrap_rows("a\nb c", 10, len), "a\nb c");
        assert_eq!(wrap_rows("", 0, len), "");
    }

    #[test]
    fn line_texts_drop_whole_parts_in_a_narrow_plot() {
        use crate::price_lines::{LineKind, PriceLine};
        let len = |t: &str| t.chars().count() as i64;
        let full = "-2 P 540 · 19.12. · 17 T · -4.2%";
        assert_eq!(drop_parts(full, 32, len), full);
        assert_eq!(drop_parts(full, 31, len), "-2 P 540 · 19.12. · 17 T");
        assert_eq!(drop_parts(full, 24, len), "-2 P 540 · 19.12. · 17 T");
        assert_eq!(drop_parts(full, 10, len), "-2 P 540");
        // Der erste Teil bleibt, auch wenn er nicht passt.
        assert_eq!(drop_parts(full, 3, len), "-2 P 540");
        assert_eq!(drop_parts("xxxxx", 2, len), "xxxxx");

        // In der Szene: In einer schmalen Fläche steht der Text gekürzt
        // und ganz sichtbar, in einer breiten ungekürzt.
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let text = "-2 P 4005 · 19.12. · 17 T · -0.1%";
        let lines = [PriceLine {
            price: 4005.0,
            kind: LineKind::ShortPut,
            text: text.into(),
            dashed: false,
        }];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        for (width, whole) in [(1200, true), (240, false)] {
            let layout = ChartLayout::new(width, 300, 1.0, METRICS, price_chars(&data, tick));
            let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
            let scene = chart_scene(&data, &view, &layout, decor, None);
            let first = scene
                .labels
                .iter()
                .position(|l| l.face == Face::Caption)
                .expect("Text der Linie");
            let pieces: Vec<&Label> = scene.labels[first..]
                .iter()
                .take_while(|l| l.face == Face::Caption)
                .collect();
            let shown: Vec<&str> = pieces.iter().map(|l| l.text.as_str()).collect();
            let shown = shown.join(" · ");
            assert_eq!(shown == text, whole, "{width}: {shown}");
            assert!(text.starts_with(&shown));
            assert!(text[shown.len()..].is_empty() || text[shown.len()..].starts_with(" · "));
            for l in pieces {
                let (left, _, right, _) = text_box(l, METRICS, 1.0);
                assert!(
                    left >= 0 && right <= i64::from(layout.plot.width),
                    "{width}: ganz sichtbar"
                );
            }
        }
    }

    #[test]
    fn legend_and_status_move_below_the_toolbar() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "lädt";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            session_breaks: &[],
            top: 40,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width, f64::from(layout.plot.height));
        let cursor = Some((f64::from(pw) / 2.0, ph / 2.0));
        let scene = chart_scene(&data, &view, &layout, decor, cursor);
        let s = scene.labels.iter().find(|l| l.text == "Lädt …").unwrap();
        // Mit Abstand unter der Leiste, auf der Höhe der ersten Werte.
        let o = scene.labels.iter().find(|l| l.text == "O").unwrap();
        assert!(s.top > 40 + layout.pad_y as i32);
        assert_eq!(s.top, o.top);
        // Nichts in der Fläche liegt mehr unter der Leiste, außer Linien.
        assert!(
            scene
                .labels
                .iter()
                .filter(|l| l.left < pw as i32)
                .all(|l| l.top >= 40)
        );
        assert!(
            scene
                .overlays
                .iter()
                .filter(|o| matches!(o.ink, Ink::LabelBack | Ink::Background))
                .all(|o| o.y >= 40)
        );
    }

    #[test]
    fn the_name_stands_below_the_toolbar_and_leads_the_legend() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some("lädt"),
            gaps: &[],
            session_breaks: &[],
            top: 40,
            lines: &[],
            name: Some("TESTZ6"),
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        // Ohne Fadenkreuz: nur der Name, links unter der Leiste, auf dem
        // Grund des Charts; der Zustand steht rechts daneben.
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let n = scene.labels.iter().find(|l| l.text == "TESTZ6").unwrap();
        let (left, top, right, bottom) = text_box(n, METRICS, 2.0);
        assert_eq!((left, top), (24, 40 + 16 + 4));
        assert_eq!((n.style, n.face), (TextStyle::Crosshair, Face::Title));
        let back = scene
            .overlays
            .iter()
            .find(|o| o.ink == Ink::Background && o.y == 40 + 16)
            .unwrap();
        assert!(i64::from(back.x) < left && right < i64::from(back.x) + i64::from(back.w));
        assert!(bottom < i64::from(back.y) + i64::from(back.h));
        let s = scene.labels.iter().find(|l| l.text == "Lädt …").unwrap();
        assert!(s.left > back.x + back.w as i32);
        assert_eq!(text_box(s, METRICS, 2.0).1, top, "auf einer Linie");
        // Mit Fadenkreuz steht er vor den Werten, nicht zweimal.
        let (pw, ph) = (layout.plot.width, f64::from(layout.plot.height));
        let cursor = Some((f64::from(pw) / 2.0, ph / 2.0));
        let crossed = chart_scene(&data, &view, &layout, decor, cursor);
        let named: Vec<&Label> = crossed
            .labels
            .iter()
            .filter(|l| l.text.contains("TESTZ6"))
            .collect();
        assert_eq!(named.len(), 1);
        let row = rows(&crossed, METRICS, 2.0)
            .into_iter()
            .find(|r| r.contains("TESTZ6"))
            .unwrap();
        assert!(row.starts_with("TESTZ6  O  "), "{row}");
        // Ohne Kerzen rückt der Hinweis unter den Namen.
        let flat = ChartLayout::new(600, 190, 2.0, METRICS, pc);
        let empty_view = Navigator::new(0.25).layout(&[], flat.plot, 2.0);
        let empty = chart_scene(&[], &empty_view, &flat, decor, None);
        let of = |text: &str| {
            let l = empty.labels.iter().find(|l| l.text == text).unwrap();
            text_box(l, METRICS, 2.0)
        };
        let (name, hint) = (of("TESTZ6"), of("Lädt …"));
        assert!(
            (hint.1 + hint.3) / 2 > i64::from(flat.plot.height) / 2,
            "gerückt: {hint:?}"
        );
        assert!(hint.1 >= name.3, "{hint:?}");
        // Passen die Treffer der Suche nicht unter den Namen, gehen sie vor.
        let rows = "Eingabe: ABC\n> ABCD  STK\n  ABCE  STK";
        let search = Decor {
            status: Some(rows),
            ..decor
        };
        let short = ChartLayout::new(600, 170, 2.0, METRICS, pc);
        let short_view = Navigator::new(0.25).layout(&[], short.plot, 2.0);
        let found = chart_scene(&[], &short_view, &short, search, None);
        assert!(found.labels.iter().all(|l| l.text != "TESTZ6"));
        let center = f64::from(short.plot.y0) + f64::from(short.plot.height) / 2.0;
        assert_eq!(found.hints[0].center_y, center, "nicht gerückt");
        // In einer schmalen Fläche bekommt er eine eigene Zeile.
        let narrow = ChartLayout::new(420, 600, 2.0, METRICS, pc);
        let view = nav.layout(&data, narrow.plot, 2.0);
        let cursor = Some((f64::from(narrow.plot.width) / 2.0, 200.0));
        let small = chart_scene(&data, &view, &narrow, decor, cursor);
        let first = small
            .labels
            .iter()
            .filter(|l| l.left < narrow.plot.width as i32 && l.style == TextStyle::Crosshair)
            .min_by_key(|l| l.top)
            .unwrap();
        assert_eq!(first.text, "TESTZ6");
        // Ohne Namen fehlt nur er.
        let plain = chart_scene(
            &data,
            &view,
            &narrow,
            Decor {
                name: None,
                ..decor
            },
            None,
        );
        assert!(plain.labels.iter().all(|l| !l.text.contains("TESTZ6")));
    }

    #[test]
    fn a_name_drops_its_parts_before_it_ends_with_an_ellipsis() {
        let len = |t: &str| 10 * t.chars().count() as i64;
        assert_eq!(fit_name("ABC · 5m · ETH", 140, len), "ABC · 5m · ETH");
        assert_eq!(fit_name("ABC · 5m · ETH", 100, len), "ABC · 5m");
        assert_eq!(fit_name("ABC · 5m · ETH", 50, len), "ABC");
        assert_eq!(fit_name("ABC · 5m · ETH", 20, len), "A…");
        // Nie leer: mindestens ein Zeichen und `…`.
        assert_eq!(fit_name("ABC", 5, len), "A…");
        // Für die Werte des Fadenkreuzes alle Stufen nacheinander.
        assert_eq!(
            name_candidates("ABC · 5m · ETH", 20, len),
            ["ABC · 5m · ETH", "ABC · 5m", "ABC", "A…"]
        );
        assert_eq!(name_candidates("ABC", 50, len), ["ABC"]);
    }

    #[test]
    fn a_long_formula_name_is_never_left_out() {
        // Bildprüfung Formeln: Passte `Name · 5m` nicht in die Fläche, fehlte
        // der Name ganz, mit und ohne Fadenkreuz. Jetzt fällt zuerst die
        // Größe weg, dann endet der Name mit `…`.
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let formula = "(AAPL+MSFT+GOOGL+AMZN+META+NVDA)/6*0.1234+1000.5";
        let full = format!("{formula} · 5m");
        let decor = Decor {
            name: Some(&full),
            top: 40,
            ..Decor::minimal(&index, tick, METRICS)
        };
        let pc = price_chars(&data, tick);
        for scale in [1.0, 2.0] {
            let width_of = |t: &str| (crate::ui::ui_width(t, Face::Title) * scale).ceil() as i64;
            // Fläche 530 bzw. 200 logische px: Der Name passt ohne Größe
            // bzw. nur gekürzt.
            for (lw, whole) in [(602.0, true), (272.0, false)] {
                let w = (lw * scale) as u32;
                let layout = ChartLayout::new(w, (600.0 * scale) as u32, scale, METRICS, pc);
                let pw = i64::from(layout.plot.width);
                let room = pw - 2 * PlotText::new(&layout, METRICS).left;
                let view = Navigator::new(0.25).layout(&data, layout.plot, scale);
                let at = format!("{lw} {scale}");
                // Ohne Fadenkreuz: der Name allein.
                let scene = chart_scene(&data, &view, &layout, decor, None);
                let name = scene
                    .labels
                    .iter()
                    .find(|l| l.text.starts_with("(AAPL"))
                    .expect(&at);
                if whole {
                    assert_eq!(name.text, formula, "{at}");
                } else {
                    assert!(name.text.ends_with('…'), "{at}: {}", name.text);
                    assert!(formula.starts_with(name.text.trim_end_matches('…')));
                    let more = format!("{}x…", name.text.trim_end_matches('…'));
                    assert!(width_of(&more) > room, "{at}: so lang wie möglich");
                }
                assert!(width_of(&name.text) <= room, "{at}");
                let back = scene
                    .overlays
                    .iter()
                    .find(|o| o.ink == Ink::Background)
                    .expect(&at);
                assert!(i64::from(back.x) + i64::from(back.w) <= pw, "{at}");
                // Mit Fadenkreuz: derselbe Name als erste Zeile der Werte.
                let cursor = Some((pw as f64 / 2.0, 300.0 * scale));
                let crossed = chart_scene(&data, &view, &layout, decor, cursor);
                let first = crossed
                    .labels
                    .iter()
                    .filter(|l| i64::from(l.left) < pw && l.style == TextStyle::Crosshair)
                    .min_by_key(|l| l.top)
                    .expect(&at);
                assert_eq!(first.text, name.text, "{at}");
            }
        }
    }

    /// Kerzen um 0 mit Werten von −205 bis 205, Tick 0,01.
    fn around_zero(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = -200.0 + ((i * 37) % 400) as f64;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 5.0,
                    low: p - 5.0,
                    close: p + 1.0,
                    volume: 0.0,
                }
            })
            .collect()
    }

    #[test]
    fn digits_stand_flush_when_the_axis_shows_negative_values() {
        // Bildprüfung Formeln: Formelreihen können negativ sein. Linksbündig
        // standen die Ziffern negativer Werte eine Stelle weiter rechts
        // (`200.00`, `0.00`, `-200.00`); jetzt rücken die übrigen um das
        // Minus ein. Ebenso der Preis an der Maus und der aktuelle Preis.
        let data = around_zero(300);
        let tick = Tick::of(0.01);
        let index = TimeIndex::new(&data, chicago(), 300);
        let pc = price_chars(&data, tick);
        for scale in [1.0, 1.5, 2.0] {
            let layout = ChartLayout::new(
                (1200.0 * scale) as u32,
                (800.0 * scale) as u32,
                scale,
                METRICS,
                pc,
            );
            let view = Navigator::new(0.01).layout(&data, layout.plot, scale);
            let (pw, ph) = (layout.plot.width as i32, layout.plot.height as i32);
            let base = pw + 1 + layout.pad_x as i32;
            let minus = METRICS.width("-", scale).round() as i32;
            let left_of = |text: &str| {
                if text.starts_with('-') {
                    base
                } else {
                    base + minus
                }
            };
            let decor = Decor::minimal(&index, tick, METRICS);
            let scene = chart_scene(&data, &view, &layout, decor, None);
            let axis: Vec<&Label> = scene
                .labels
                .iter()
                .filter(|l| l.left > pw && l.top < ph)
                .collect();
            assert!(axis.iter().any(|l| l.text.starts_with('-')), "{scale}");
            assert!(axis.iter().any(|l| l.text == "0.00"), "{scale}");
            for l in &axis {
                assert_eq!(l.left, left_of(&l.text), "{scale} {}", l.text);
                // In der Achse; das Minus ist auf ganze Pixel gerundet, das
                // Ende reicht also höchstens ein halbes Pixel in den Rand.
                let end = f64::from(l.left) + METRICS.width(&l.text, scale);
                let edge = f64::from(layout.width) - f64::from(layout.pad_x);
                assert!(end <= edge + 0.5, "{scale} {}: {end} {edge}", l.text);
            }
            // Preis an der Maus oben (positiv) und unten (negativ), aktueller
            // Preis der letzten Kerze.
            for y in [ph as f64 * 0.1, ph as f64 * 0.9] {
                let cursor = Some((f64::from(pw) / 2.0, y));
                let crossed = chart_scene(&data, &view, &layout, decor, cursor);
                let price = crossed
                    .labels
                    .iter()
                    .find(|l| l.left > pw && l.style == TextStyle::Crosshair)
                    .unwrap();
                assert_eq!(price.left, left_of(&price.text), "{scale} {}", price.text);
            }
            let live = Decor {
                last_price: Some(LastPrice {
                    premarket: None,
                    countdown: None,
                }),
                ..decor
            };
            let scene = chart_scene(&data, &view, &layout, live, None);
            let badge = scene
                .labels
                .iter()
                .find(|l| l.left > pw && l.style == TextStyle::OnLine)
                .unwrap();
            assert_eq!(badge.left, left_of(&badge.text), "{scale} {}", badge.text);
        }
    }

    #[test]
    fn a_positive_axis_and_one_without_room_stay_left_aligned() {
        // Nur positive Werte: wie bisher alles am linken Rand der Achse.
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let layout = ChartLayout::new(1200, 800, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(
            &data,
            &view,
            &layout,
            Decor::minimal(&index, tick, METRICS),
            None,
        );
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as i32);
        let base = pw + 1 + layout.pad_x as i32;
        let axis: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.left > pw && l.top < ph)
            .collect();
        assert!(!axis.is_empty());
        assert!(axis.iter().all(|l| l.left == base));
        // Negativ, aber die positiven Werte haben mehr Stellen, als die Achse
        // für ein Minus davor Platz hat: alles bleibt linksbündig, nichts
        // wird abgeschnitten.
        let wide: Vec<Bar> = (0..300)
            .map(|i| {
                let p = -40.0 + ((i * 37) % 1040) as f64;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p,
                    volume: 0.0,
                }
            })
            .collect();
        let tick = Tick::of(0.01);
        let index = TimeIndex::new(&wide, chicago(), 300);
        let pc = price_chars(&wide, tick);
        let layout = ChartLayout::new(1200, 800, 1.0, METRICS, pc);
        let mut nav = Navigator::new(0.01);
        let view = nav.layout(&wide, layout.plot, 1.0);
        let scene = chart_scene(
            &wide,
            &view,
            &layout,
            Decor::minimal(&index, tick, METRICS),
            None,
        );
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as i32);
        let base = pw + 1 + layout.pad_x as i32;
        let axis: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.left > pw && l.top < ph)
            .collect();
        assert!(axis.iter().any(|l| l.text.starts_with('-')), "{axis:?}");
        assert!(axis.iter().any(|l| l.text.starts_with("1000")), "{axis:?}");
        assert!(axis.iter().all(|l| l.left == base), "{axis:?}");
    }

    #[test]
    fn a_status_of_several_rows_is_one_box_with_left_aligned_rows() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "Eingabe: AAP\n> AAPL  STK NASDAQ\n  AAP   STK NYSE";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, price_chars(&data, tick));
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let rows: Vec<_> = status
            .lines()
            .map(|r| scene.labels.iter().find(|l| l.text == r).unwrap())
            .collect();
        assert!(rows.iter().all(|l| l.left == rows[0].left));
        assert!(rows[1].top > rows[0].top && rows[2].top > rows[1].top);
        let back = scene
            .overlays
            .iter()
            .find(|o| o.ink == Ink::PopupBack)
            .unwrap();
        assert!(back.x < rows[0].left && back.y < rows[0].top);
        assert!(back.x + (back.w as i32) < layout.plot.width as i32);
        assert!(back.y + back.h as i32 > rows[2].top);
        assert_eq!(rows[0].style, TextStyle::Crosshair);
        assert_eq!(rows[1].style, TextStyle::Crosshair, "gewählt");
        assert_eq!(rows[2].style, TextStyle::Normal, "gedimmt");
        // Niedrige Fläche: Die gewählte Zeile bleibt sichtbar.
        let many = "Eingabe: A\n  A1\n  A2\n  A3\n  A4\n> A5";
        let decor_many = Decor {
            status: Some(many),
            ..decor
        };
        let pc = price_chars(&data, tick);
        let low = ChartLayout::new(1800, 120, 1.0, METRICS, pc);
        let view = Navigator::new(0.25).layout(&data, low.plot, 1.0);
        let scene = chart_scene(&data, &view, &low, decor_many, None);
        let texts: Vec<&str> = scene.labels.iter().map(|l| l.text.as_str()).collect();
        assert!(
            texts.contains(&"Eingabe: A") && texts.contains(&"> A5"),
            "{texts:?}"
        );
        assert!(!texts.contains(&"  A1"));
        // Schmale Fläche mit Fadenkreuz: Eingabe bleibt, Treffer gekürzt.
        let layout = ChartLayout::new(560, 1050, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let cursor = Some((f64::from(layout.plot.width) / 2.0, 300.0));
        let scene = chart_scene(&data, &view, &layout, decor, cursor);
        assert!(scene.labels.iter().any(|l| l.text == "Eingabe: AAP"));
        for l in scene
            .labels
            .iter()
            .filter(|l| l.text.starts_with('>') || l.text.starts_with("  "))
        {
            let w = METRICS.box_width(&l.text, 1.0) as i32;
            assert!(
                l.left >= 0 && l.left + w <= layout.plot.width as i32,
                "{}",
                l.text
            );
        }
    }

    #[test]
    fn a_status_box_sits_top_right_and_yields_to_the_legend() {
        let data = bars(300);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let status = "getrennt, neuer Versuch in 15 s";
        let shown = "TWS getrennt, neuer Versuch in 15 s";
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: Some(status),
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let pc = price_chars(&data, tick);
        let layout = ChartLayout::new(1800, 1050, 2.0, METRICS, pc);
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&data, layout.plot, 2.0);
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as f64);
        for cursor in [None, Some((f64::from(pw) / 2.0, ph / 2.0))] {
            let scene = chart_scene(&data, &view, &layout, decor, cursor);
            assert!(scene.hints.is_empty());
            // Klartext in der Warnfarbe, auf dem Grund des Charts.
            let l = scene.labels.iter().find(|l| l.text == shown).unwrap();
            let (left, top, right, _) = text_box(l, METRICS, 2.0);
            assert_eq!((top, right), (16 + 4, i64::from(pw) - 24));
            assert_eq!(l.style, TextStyle::Drawing(crate::DrawingColor::Amber));
            assert!(scene.overlays.iter().any(|o| {
                o.ink == Ink::Background
                    && i64::from(o.x) < left
                    && i64::from(o.x) + i64::from(o.w) > right
            }));
        }
        // Fläche, in die er allein passt, aber nicht neben die
        // Werte des Fadenkreuzes: mit Fadenkreuz rückt er darunter, damit
        // eine Eingabe sichtbar bleibt (Bildprüfung Paket 2).
        let box_w = crate::ui::ui_width(shown, Face::Body).ceil() as u32 + 2 * 8;
        let axis = 1800 - ChartLayout::new(1800, 1050, 1.0, METRICS, pc).plot.width;
        let layout = ChartLayout::new(box_w + 100 + axis, 1050, 1.0, METRICS, pc);
        assert_eq!(layout.plot.width, box_w + 100);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let idle = chart_scene(&data, &view, &layout, decor, None);
        assert!(idle.labels.iter().any(|l| l.text == shown));
        let x = f64::from(layout.plot.width) / 2.0;
        let crossed = chart_scene(&data, &view, &layout, decor, Some((x, 5.0)));
        let legend = crossed.labels.iter().find(|l| l.text == "O").unwrap();
        let moved = crossed.labels.iter().find(|l| l.text == shown).unwrap();
        assert!(
            moved.top > legend.top + layout.box_h as i32,
            "unter den Werten"
        );
        // Eine schmalere Fläche: Der Zustand bricht um, statt zu fehlen
        // (Codex Gestaltung R1). Nur wo kein Wort passt, entfällt er.
        let warnings = |width: u32| -> Vec<String> {
            let narrow = ChartLayout::new(width + axis, 1050, 1.0, METRICS, pc);
            let view = Navigator::new(0.25).layout(&data, narrow.plot, 1.0);
            let scene = chart_scene(&data, &view, &narrow, decor, None);
            let warn = TextStyle::Drawing(crate::DrawingColor::Amber);
            let rows = scene.labels.iter().filter(|l| l.style == warn);
            rows.map(|l| l.text.clone()).collect()
        };
        let rows = warnings(box_w - 10);
        assert!(rows.len() > 1, "{rows:?}");
        assert_eq!(rows.join(" "), shown);
        assert!(warnings(20).is_empty());
    }

    /// Eine lange Notiz ohne Trennzeichen bleibt in der Kerzenfläche und
    /// deckt das Schild des Kurses nicht ab (Codex Gestaltung R1).
    #[test]
    fn a_long_line_note_never_covers_the_price_axis() {
        use crate::price_lines::{LineKind, PriceLine};
        let data = bars(40);
        let index = TimeIndex::new(&data, chicago(), 300);
        let lines = [PriceLine {
            price: data.last().unwrap().close,
            kind: LineKind::Alert,
            text: "Notiz ".repeat(80).trim().to_owned(),
            dashed: false,
        }];
        let mut decor = Decor::minimal(&index, Tick::of(0.25), METRICS);
        decor.lines = &lines;
        let layout = ChartLayout::new(600, 400, 1.0, METRICS, price_chars(&data, decor.tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let note = scene.labels.iter().find(|l| l.text.starts_with("Notiz"));
        let note = note.unwrap();
        assert!(note.text.ends_with('…'), "{}", note.text);
        let pw = i64::from(layout.plot.width);
        let row = i64::from(note.top) + i64::from(layout.box_h) / 2;
        for o in scene.overlays.iter().filter(|o| o.ink == Ink::Background) {
            let (x, y) = (i64::from(o.x), i64::from(o.y));
            if x < pw && y <= row && row < y + i64::from(o.h) {
                assert!(x >= 0 && x + i64::from(o.w) <= pw, "{o:?}");
            }
        }
    }

    #[test]
    fn line_texts_give_way_to_the_crosshair_and_short_plots_do_not_panic() {
        use crate::price_lines::{LineKind, PriceLine};
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        // Über der Ansicht: Text oben, mit langem Text bis in die Werte des
        // Fadenkreuzes links oben.
        let long = "x".repeat(200);
        let lines = [PriceLine {
            price: 9000.0,
            kind: LineKind::ShortCall,
            text: long,
            dashed: false,
        }];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        // Gekürzt auf die Fläche, links beginnend mit dem Pfeil.
        let pinned = |s: &Scene| s.labels.iter().any(|l| l.text.starts_with("▲ xxx"));
        let without = chart_scene(&data, &view, &layout, decor, None);
        assert!(pinned(&without));
        // Auf der letzten Kerze, damit es ein Fadenkreuz gibt.
        let last_x = view.local_column(data.len() - 1) as f64 + 0.5;
        let cursor = Some((last_x, 300.0));
        let with = chart_scene(&data, &view, &layout, decor, cursor);
        assert!(with.labels.iter().any(|l| l.style == TextStyle::Crosshair));
        assert!(!pinned(&with));
        // Mit dem Text fällt auch sein Hintergrund weg.
        let backs = |s: &Scene| {
            s.overlays
                .iter()
                .filter(|o| o.ink == Ink::Background)
                .count()
        };
        assert_eq!(
            backs(&with),
            backs(&chart_scene(
                &data,
                &view,
                &layout,
                Decor {
                    lines: &[],
                    ..decor
                },
                cursor
            ))
        );
        // Fläche niedriger als ein Text unter dem Zustand: kein Absturz.
        for height in 30..80 {
            let layout = ChartLayout::new(400, height, 1.0, METRICS, price_chars(&data, tick));
            if !layout.plot.is_drawable() {
                continue;
            }
            let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
            let decor = Decor {
                status: Some("keine Verbindung"),
                top: 20,
                ..decor
            };
            let _ = chart_scene(&data, &view, &layout, decor, cursor);
        }
    }

    #[test]
    fn price_lines_draw_line_axis_box_and_text() {
        use crate::price_lines::{LineKind, PriceLine};
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let line = |price: f64, kind, text: &str, dashed| PriceLine {
            price,
            kind,
            text: text.into(),
            dashed,
        };
        let lines = [
            line(4005.0, LineKind::ShortPut, "-2 P 4005", false),
            line(4002.0, LineKind::ShortPut, "BE P 4005", true),
            line(5000.0, LineKind::Manual, "", false),
            line(3000.0, LineKind::LongOption, "+1 P 3000", false),
        ];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &lines,
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let (pw, ph) = (layout.plot.width as i32, layout.plot.height as i32);
        let box_h = layout.box_h as i32;
        let row = |p: f64| view.local_row(p) as i32;
        let put = Ink::Line(LineKind::ShortPut);
        // Durchgezogen über die ganze Fläche.
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == put && (o.x, o.y, o.w, o.h) == (0, row(4005.0), pw as u32, 1))
        );
        // Gestrichelt: Striche von 6 px im Abstand von 10 px.
        let dashes: Vec<_> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == put && o.y == row(4002.0))
            .collect();
        assert_eq!(dashes.len() as i32, (pw + 9) / 10);
        assert!(dashes.iter().all(|o| o.h == 1 && o.w <= 6 && o.x % 10 == 0));
        // Schild an der Achse auf der Höhe der Linie, Preis in ihrer Farbe.
        let axis_box = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::LabelBack && o.x > pw)
            .min_by_key(|o| o.y)
            .unwrap();
        assert_eq!(axis_box.h as i32, box_h);
        assert!(axis_box.radius > 0 && axis_box.x + (axis_box.w as i32) < 1200);
        assert!(axis_box.y <= row(4005.0) && row(4005.0) < axis_box.y + box_h);
        let price = scene.labels.iter().find(|l| l.text == "4005.00").unwrap();
        assert_eq!(price.style, TextStyle::Line(LineKind::ShortPut));
        // Text in der Fläche in der Farbe der Linie.
        let text = scene.labels.iter().find(|l| l.text == "-2 P 4005").unwrap();
        assert_eq!(text.style, TextStyle::Line(LineKind::ShortPut));
        assert!(text.left < pw);
        // Außerhalb: nur Text am Rand, ohne Linie; ohne eigenen Text der Preis.
        let up = scene.labels.iter().find(|l| l.text == "▲ 5000.00").unwrap();
        assert_eq!((up.top, up.style), (8, TextStyle::Line(LineKind::Manual)));
        let down = scene
            .labels
            .iter()
            .find(|l| l.text == "▼ +1 P 3000")
            .unwrap();
        assert_eq!(text_box(down, METRICS, 1.0).3, i64::from(ph) - 8);
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Line(LineKind::Manual))
        );
        // Die Achsenbeschriftung weicht den Kästen.
        let boxes: Vec<_> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::LabelBack && o.x > pw)
            .collect();
        assert_eq!(boxes.len(), 2);
        for l in scene
            .labels
            .iter()
            .filter(|l| l.style == TextStyle::Normal && l.left > pw)
        {
            for b in &boxes {
                assert!(l.top + box_h <= b.y || l.top >= b.y + box_h, "{}", l.text);
            }
        }
        // Die Kästen der beiden Linien nah beieinander überlappen nicht.
        assert!((boxes[0].y - boxes[1].y).abs() >= box_h);
    }

    #[test]
    fn stacking_keeps_order_and_distance() {
        let mut t = [5, 6, 6, 100];
        stack(&mut t, 10, 0, 200);
        assert_eq!(t, [5, 15, 25, 100]);
        let mut t = [195, 196];
        stack(&mut t, 10, 0, 190);
        assert_eq!(t, [180, 190]);
        let mut t = [-50, 0];
        stack(&mut t, 10, 4, 190);
        assert_eq!(t, [4, 14]);
    }

    #[test]
    fn a_gap_gets_a_line_between_its_bars() {
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let gaps = [12_345, data[0].time, data[20].time, data[20].time + 1];
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &gaps,
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let pw = layout.plot.width as i32;
        let lines: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.w == 1 && o.x < pw)
            .collect();
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Axis && o.w == 1 && o.x > 0 && o.x < pw),
            "Lücken liegen unter den Kerzen"
        );
        // Nur die Lücke vor Kerze 20; vor der ersten Kerze und an Zeiten
        // ohne Kerze keine Linie.
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!((lines[0].y, lines[0].h), (0, layout.plot.height));
        let x = i128::from(lines[0].x);
        assert!(view.local_column(19) < x && x < view.local_column(20));
    }

    #[test]
    fn weekend_from_draws_underlay_and_boundary_line() {
        let data = bars(40);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: Some(data[30].time),
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let back: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::WeekendBack)
            .collect();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].x + back[0].w as i32, layout.plot.width as i32);
        assert_eq!(back[0].h, layout.plot.height);
        let sep: Vec<_> = scene
            .underlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.w == 1)
            .collect();
        assert_eq!(sep.len(), 1);
        assert_eq!(sep[0].x, back[0].x);
        let x = i128::from(sep[0].x);
        assert!(view.local_column(29) < x && x < view.local_column(30));
    }

    #[test]
    fn horizontal_drawings_and_position_lines_stack_together_on_price_axis() {
        let data = bars(80);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let layout = ChartLayout::new(1000, 600, 1.0, METRICS, price_chars(&data, tick));
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let mid = data[40].close;
        let pos = [crate::PriceLine {
            price: mid,
            kind: crate::LineKind::ShortPut,
            text: "-1 P".into(),
            dashed: false,
        }];
        let drawn = [
            crate::Drawing {
                id: 1,
                shape: crate::DrawingShape::HorizontalLine { price: mid + 0.05 },
                color: crate::DrawingColor::Blue,
                style: crate::LineStyle::Solid,
                width: crate::StrokeWidth::Thin,
            },
            crate::Drawing {
                id: 2,
                shape: crate::DrawingShape::HorizontalLine { price: mid - 0.05 },
                color: crate::DrawingColor::Teal,
                style: crate::LineStyle::Solid,
                width: crate::StrokeWidth::Thin,
            },
        ];
        let layer = crate::DrawingLayer {
            bar_seconds: 300,
            weekend: None,
            drawings: &drawn,
            draft: None,
            selected: None,
            hovered: None,
            measure: None,
            magnet_snap: None,
            hidden: false,
        };
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &pos,
            name: None,
            weekend_from: None,
            drawings: Some(&layer),
            auto_button: None,
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let pw = layout.plot.width as i32;
        let price_labels: Vec<&Label> = scene.labels.iter().filter(|l| l.left > pw).collect();
        assert!(price_labels.len() >= 3);
        for (i, a) in price_labels.iter().enumerate() {
            for b in price_labels.iter().skip(i + 1) {
                assert!(
                    !overlaps(a, b, METRICS, 1.0),
                    "Preistags auf der Achse überlappen sich: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn price_axis_hit_and_auto_button_render_cleanly() {
        let data = bars(80);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&data, chicago(), 300);
        let layout = ChartLayout::new(1000, 600, 1.0, METRICS, price_chars(&data, tick));
        let (pw, ph) = (f64::from(layout.plot.width), f64::from(layout.plot.height));
        assert!(!layout.on_price_axis(pw - 0.5, ph / 2.0));
        assert!(layout.on_price_axis(pw, ph / 2.0));
        assert!(layout.on_price_axis(pw + 10.0, 0.0));
        assert!(!layout.on_price_axis(pw + 10.0, ph));
        assert!(!layout.on_price_axis(1000.0, ph / 2.0));
        assert!(!layout.on_price_axis(f64::NAN, 10.0));

        let (ax, ay, aw, ah) = layout.auto_button().unwrap();
        assert_eq!(
            (ax, ay),
            (layout.plot.width as i64 + 1, layout.plot.height as i64 + 1)
        );
        assert!(aw > 0 && ah > 0);

        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: Some(AutoButton::Shown),
            log_button: None,
            studies: None,
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let auto = scene
            .labels
            .iter()
            .find(|l| l.text == "Auto")
            .expect("Auto-Schaltfläche");
        assert_eq!(auto.style, TextStyle::Normal);
        let backs = |s: &Scene| -> Vec<(i32, i32)> {
            s.overlays
                .iter()
                .filter(|o| o.ink == Ink::HoverBack)
                .map(|o| (o.x, o.y))
                .collect()
        };
        assert!(backs(&scene).is_empty(), "ohne Fläche im Ruhezustand");

        // Gehovert: Fläche und kräftiger Text.
        let hovered = chart_scene(
            &data,
            &view,
            &layout,
            Decor {
                auto_button: Some(AutoButton::Hovered),
                ..decor
            },
            None,
        );
        let auto_h = hovered
            .labels
            .iter()
            .find(|l| l.text == "Auto")
            .expect("Auto gehovert");
        assert_eq!(auto_h.style, TextStyle::Strong);
        assert_eq!(backs(&hovered), [(ax as i32 + 2, ay as i32 + 2)]);

        // Sehr schmale Preisachse (1 Zeichen): Fallback „A“.
        let narrow_axis = ChartLayout::new(600, 400, 1.0, METRICS, 1);
        let v_narrow = Navigator::new(1.0).layout(&data, narrow_axis.plot, 1.0);
        let s_narrow = chart_scene(&data, &v_narrow, &narrow_axis, decor, None);
        assert!(s_narrow.labels.iter().any(|l| l.text == "A"));
    }

    #[test]
    fn price_chars_for_range_covers_widened_manual_prices_and_rounding() {
        let cents = Tick::of(0.01);
        assert_eq!(price_chars_for_range(1.0, 6.0, cents), 4);
        assert_eq!(price_chars_for_range(-1000.0, 1006.0, cents), 8);
        assert_eq!(price_chars_for_range(0.0, 99.999, cents), 6);
        assert_eq!(price_chars_for_range(0.0, 99.5, cents), 5);
        assert_eq!(price_chars_for_range(f64::NAN, 10.0, cents), 0);
        let bond = Tick::of(1.0 / 64.0);
        assert_eq!(
            price_chars_for_range(-100.0, 120.0, bond),
            PriceFormat::of(bond.unwrap()).chars(100.0) + 1
        );
        // Manuelle Preisskala darf auch über `MAX_PRICE_CHARS` (24) hinaus
        // verbreitert werden (z. B. 1e-16-Tick weit herausgezoomt → 27 Zeichen).
        let wide_layout = ChartLayout::new(1200, 600, 1.0, METRICS, 27);
        let cap_layout = ChartLayout::new(1200, 600, 1.0, METRICS, MAX_PRICE_CHARS);
        assert!(wide_layout.plot.width < cap_layout.plot.width);
    }

    /// Viele Indikatoren lassen in einer kleinen Zelle Platz für die Warnung
    /// (Codex Gestaltung R2).
    #[test]
    fn a_warning_wins_against_the_last_rows_of_the_legend() {
        use crate::indicators::{Indicator, IndicatorSet, SessionRule};
        use crate::{BarSize, Change, InstrumentKind};
        let data = bars(300);
        let index = TimeIndex::new(&data, chicago(), 300);
        let list = [5, 10, 20, 50, 100, 200].map(Indicator::Sma);
        let rule = SessionRule::new(InstrumentKind::Stock, chicago(), BarSize::M5);
        let mut set = IndicatorSet::new(&list, rule);
        set.update(&data, Change::Full);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let layout = ChartLayout::new(320, 160, 1.0, METRICS, 6);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let mut decor = Decor::minimal(&index, Tick::of(0.25), METRICS);
        decor.name = Some("SPY · 5m · Vor- und Nachbörse");
        decor.studies = Some(&layer);
        let rows = |decor: Decor<'_>| {
            let scene = chart_scene(&data, &view, &layout, decor, None);
            let warn = TextStyle::Drawing(crate::DrawingColor::Amber);
            let count = scene.labels.iter().filter(|l| l.text.starts_with("SMA"));
            let warned = scene.labels.iter().any(|l| l.style == warn);
            (count.count(), warned)
        };
        let (all, _) = rows(decor);
        decor.status = Some("Kurse verzögert");
        let (left, warned) = rows(decor);
        assert!(warned && left > 0 && left < all, "{all} {left}");
    }

    #[test]
    fn studies_draw_volume_lines_panes_and_their_removal_marks() {
        use crate::geometry::{Stroke, TargetTag};
        use crate::indicators::{Indicator, IndicatorSet, SessionRule};
        use crate::{BarSize, Change, InstrumentKind};
        let mut data = bars(300);
        for (i, b) in data.iter_mut().enumerate() {
            b.volume = 1000.0 + (i % 17) as f64 * 100.0;
        }
        let index = TimeIndex::new(&data, chicago(), 300);
        let list = [
            Indicator::Volume,
            Indicator::Sma(20),
            Indicator::Bollinger(20, 20),
            Indicator::Rsi(14),
            Indicator::Atr(14),
        ];
        let rule = SessionRule::new(InstrumentKind::Future, chicago(), BarSize::M5);
        let mut set = IndicatorSet::new(&list, rule);
        set.update(&data, Change::Full);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let base = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let layout = base.with_panes(2, 300);
        assert_eq!(layout.panes, 2);
        // Die Zeitachse bleibt unten, die Kerzenfläche gibt die Höhe ab.
        assert_eq!(layout.time_top(), base.time_top());
        assert!(layout.plot.height >= 300);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: Some(&layer),
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        // Volumen nur im unteren Teil der Kerzenfläche.
        let bottom = (layout.plot.y0 + layout.plot.height as i32) as f32;
        let top = bottom - layout.plot.height as f32 * studies::VOLUME_SHARE as f32 - 0.01;
        let volume: Vec<_> = scene
            .fills
            .iter()
            .filter(|f| matches!(f.ink, Ink::Volume(_)))
            .collect();
        assert!(!volume.is_empty());
        assert!(volume.iter().all(|f| {
            f.points
                .iter()
                .all(|&(_, y)| y >= top && y <= bottom + 0.01)
        }));
        // SMA 0, Bollinger 1 im Chart; RSI 2 und ATR 3 je in ihrer Fläche.
        let study = |c: u8| -> Vec<&Stroke> {
            scene
                .strokes
                .iter()
                .filter(|s| s.ink == Ink::Study(c))
                .collect()
        };
        assert!(study(0).iter().all(|s| s.clip == layout.plot));
        assert!(study(0).len() > 50);
        assert!(!study(1).is_empty());
        let rsi = layout.pane_rect(0).unwrap();
        let atr = layout.pane_rect(1).unwrap();
        assert!(!study(2).is_empty() && study(2).iter().all(|s| s.clip == rsi));
        assert!(!study(3).is_empty() && study(3).iter().all(|s| s.clip == atr));
        assert!(rsi.y0 > layout.plot.y0 + layout.plot.height as i32);
        assert_eq!(i64::from(atr.y0) + i64::from(atr.height), layout.time_top());
        // Je Indikator ein ×.
        let mut tags: Vec<usize> = scene
            .targets
            .iter()
            .filter_map(|t| match t.tag {
                TargetTag::RemoveIndicator(k) => Some(k),
                TargetTag::JumpToLatest => None,
            })
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, [0, 1, 2, 3, 4]);
        // Werte der letzten Kerze in der Legende.
        let rows = rows(&scene, METRICS, 1.0);
        for name in ["SMA 20  ", "RSI 14  ", "Volumen  "] {
            assert!(rows.iter().any(|t| t.starts_with(name)), "{rows:?}");
        }
        // Zu wenig Höhe: keine Flächen.
        let low = ChartLayout::new(600, 160, 1.0, METRICS, 7).with_panes(2, 100);
        assert_eq!(low.panes, 0);
    }

    #[test]
    fn adding_an_oscillator_never_hides_the_ones_that_fit() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let base = ChartLayout::new(900, 600, scale, METRICS, 7);
            let minimum = PANE_MIN_ROWS * base.box_h;
            let keep = base.plot.height - 2 * (minimum + 1);
            let two = base.with_panes(2, keep);
            assert_eq!(two.panes, 2);
            assert_eq!(two.plot.height, keep);
            assert_eq!(two.pane_h, minimum);
            assert_eq!(base.with_panes(8, keep), two);
            assert_eq!(base.with_panes(8, keep + 1).panes, 1);
            assert_eq!(base.with_panes(8, keep + minimum + 2).panes, 0);
            assert_eq!(base.time_top(), two.time_top());
        }
    }

    #[test]
    fn removal_marks_stay_inside_a_narrow_plot() {
        use crate::indicators::{Indicator, IndicatorSet, SessionRule};
        use crate::{BarSize, Change, InstrumentKind};
        let data = bars(80);
        let index = TimeIndex::new(&data, chicago(), 300);
        let list = [Indicator::Volume, Indicator::Bollinger(20, 25)];
        let rule = SessionRule::new(InstrumentKind::Future, chicago(), BarSize::M5);
        let mut set = IndicatorSet::new(&list, rule);
        set.update(&data, Change::Full);
        let layer = StudyLayer {
            outputs: set.outputs(),
        };
        let layout = ChartLayout::new(300, 400, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let decor = Decor {
            index: &index,
            tick: Tick::of(0.25),
            metrics: METRICS,
            status: None,
            gaps: &[],
            session_breaks: &[],
            top: 0,
            lines: &[],
            name: None,
            weekend_from: None,
            drawings: None,
            auto_button: None,
            log_button: None,
            studies: Some(&layer),
            last_price: None,
            show_grid: false,
            extended_hours: false,
            jump_latest: None,
            sync_column: None,
            options: None,
            rolls: &[],
            year_opens: &[],
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let right = layout.plot.x0 + layout.plot.width as i32;
        // Die Zeile der Bänder mit allen drei Werten wäre breiter als die
        // Fläche: Sie zeigt nur so viele, dass ihr × bleibt (Codex Analyse
        // R2); beide × liegen in der Fläche.
        assert_eq!(scene.targets.len(), 2);
        let bands = scene
            .labels
            .iter()
            .find(|l| l.text.starts_with(&Indicator::Bollinger(20, 25).label()))
            .expect("Zeile der Bänder");
        assert!(bands.text.matches("  ").count() < 3, "{}", bands.text);
        assert!(
            scene
                .targets
                .iter()
                .all(|t| t.rect.x0 + t.rect.width as i32 <= right)
        );
    }

    #[test]
    fn bar_countdown_formats_intraday_and_ignores_dated_or_expired() {
        let t0 = 1_796_000_000;
        assert_eq!(bar_countdown(t0, BarSize::M5, t0), Some("05:00".into()));
        assert_eq!(
            bar_countdown(t0, BarSize::M5, t0 + 48),
            Some("04:12".into())
        );
        assert_eq!(
            bar_countdown(t0, BarSize::M5, t0 + 299),
            Some("00:01".into())
        );
        assert_eq!(bar_countdown(t0, BarSize::M5, t0 + 300), None);
        assert_eq!(bar_countdown(t0, BarSize::M5, t0 - 1), None);
        assert_eq!(
            bar_countdown(t0, BarSize::H4, t0 + 1),
            Some("3:59:59".into())
        );
        assert_eq!(bar_countdown(t0, BarSize::H1, t0), Some("1:00:00".into()));
        assert_eq!(bar_countdown(t0, BarSize::D1, t0 + 10), None);
        assert_eq!(bar_countdown(t0, BarSize::W1, t0 + 10), None);
    }

    #[test]
    fn last_price_countdown_grid_log_jump_and_sync_render_without_overlap() {
        let tz = TimeZone::get("America/New_York").unwrap();
        // Kerzen von 08:30 (ETH) bis 10:30 (RTH) New York.
        let start = jiff::civil::date(2026, 12, 1)
            .at(8, 30, 0, 0)
            .to_zoned_datetime(tz.clone())
            .unwrap()
            .timestamp()
            .as_second();
        let data: Vec<Bar> = (0..40)
            .map(|i| {
                let p = 500.0 + i as f64 * 0.5;
                Bar {
                    time: start + i * 300,
                    open: p,
                    high: p + 1.0,
                    low: p - 0.5,
                    close: p + 0.75,
                    volume: 100.0,
                }
            })
            .collect();
        let tick = Tick::of(0.01);
        let index = TimeIndex::new(&data, tz.clone(), 300);
        let layout = ChartLayout::new(1000, 600, 1.0, METRICS, price_chars(&data, tick));
        let mut nav = Navigator::new(0.01);
        nav.set_log_scale(&data, true);
        let view = nav.layout(&data, layout.plot, 1.0);
        let ctx = BarContext {
            bar_size: BarSize::M5,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &tz,
            extended_hours: true,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        let sync = sync_column(&data, &ctx, &view, data[10].time);
        assert!(sync.is_some());
        let decor = Decor {
            last_price: Some(LastPrice {
                premarket: None,
                countdown: Some("03:45"),
            }),
            show_grid: true,
            extended_hours: true,
            log_button: Some(LogButton {
                active: true,
                hovered: false,
            }),
            auto_button: Some(AutoButton::Shown),
            jump_latest: Some(JumpButton::Shown),
            sync_column: sync,
            options: None,
            ..Decor::minimal(&index, tick, METRICS)
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        assert!(scene.underlays.iter().any(|u| u.ink == Ink::ExtendedBack));
        assert!(scene.underlays.iter().any(|u| u.ink == Ink::Grid));
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| matches!(o.ink, Ink::LastPrice(Direction::Up)))
        );
        assert!(scene.labels.iter().any(|l| l.text == "03:45"));
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text == "Log" || l.text == "L")
        );
        assert!(
            scene
                .labels
                .iter()
                .any(|l| l.text == "Auto" || l.text == "A")
        );
        assert!(
            scene
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::JumpToLatest)
        );
        // Keine Überlappung zwischen Labels auf der Preisachse.
        let price_labels: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.clip.x0 > layout.plot.width as i32 && l.clip.y0 == 0)
            .collect();
        for (i, a) in price_labels.iter().enumerate() {
            for b in &price_labels[i + 1..] {
                assert!(
                    !overlaps(a, b, METRICS, 1.0),
                    "Preisachse überlappt: {a:?} und {b:?}"
                );
            }
        }
    }

    #[test]
    fn session_countdown_caps_opening_hour_four_hour_and_early_close_bars() {
        assert_eq!(countdown_min_chars(BarSize::H1), 7);
        assert_eq!(countdown_min_chars(BarSize::H4), 7);
        assert_eq!(countdown_min_chars(BarSize::M30), 5);
        assert_eq!(countdown_min_chars(BarSize::D1), 0);

        let ny = TimeZone::get("America/New_York").unwrap();
        let chi = TimeZone::get("America/Chicago").unwrap();
        let stock_h1 = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &ny,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        // SPY 1h-Eröffnungskerze 09:30–10:00 EST am 2026-12-08: um 09:45 noch 15:00.
        let open_930 = "2026-12-08T14:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], open_930, &stock_h1, open_930 + 15 * 60),
            Some("15:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], open_930, &stock_h1, open_930 + 30 * 60),
            None
        );

        // SPY 4h-Eröffnungskerze: in EST 09:30 → 11:00 EST (90 min), in EDT 09:30 → 12:00 EDT (150 min).
        let stock_h4 = BarContext {
            bar_size: BarSize::H4,
            ..stock_h1.clone()
        };
        let open_est = "2026-11-12T14:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let next_est = "2026-11-12T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(bar_end_time(&[], open_est, &stock_h4), Some(next_est));
        assert_eq!(
            bar_countdown_session(&[], open_est, &stock_h4, open_est + 60 * 60),
            Some("30:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], open_est, &stock_h4, next_est),
            None
        );

        let open_edt = "2026-10-29T13:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let next_edt = "2026-10-29T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(bar_end_time(&[], open_edt, &stock_h4), Some(next_edt));

        // Black Friday 2026-11-27 11:00 EST (4h-Kerze): RTH schließt 13:00 EST.
        let bf_1100 = "2026-11-27T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], bf_1100, &stock_h4, bf_1100 + 105 * 60),
            Some("15:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], bf_1100, &stock_h4, bf_1100 + 120 * 60),
            None
        );

        // Verkürzte US-Futures-Sitzung (Black Friday 2026-11-27):
        // 11:00–12:00 CT ist eindeutig, 12:00 CT 1h (Schluss je Produkt 12:15–13:45)
        // unterdrückt den Countdown statt bis 13:00 CT weiterzulaufen.
        let fut_h1 = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chi,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        let bf_1100_ct = "2026-11-27T17:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let bf_1200_ct = "2026-11-27T18:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], bf_1100_ct, &fut_h1, bf_1100_ct + 45 * 60),
            Some("15:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], bf_1200_ct, &fut_h1, bf_1200_ct + 10 * 60),
            None
        );
        // 15m-Kerzen treffen die Viertelstundenschlüsse (z. B. 12:15 CT) exakt.
        let fut_m15 = BarContext {
            bar_size: BarSize::M15,
            ..fut_h1
        };
        assert_eq!(
            bar_countdown_session(&[], bf_1200_ct, &fut_m15, bf_1200_ct + 10 * 60),
            Some("05:00".into())
        );
    }

    #[test]
    fn sync_column_rejects_historical_gaps_and_hits_clipped_edge_candles() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let stock_m5 = BarContext {
            bar_size: BarSize::M5,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &ny,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        // Freitag 15:55 und Montag 09:30 (Wochenendlücke dazwischen).
        let fri = "2026-12-04T20:55:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let mon = "2026-12-07T14:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let bars = vec![
            Bar {
                time: fri,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            },
            Bar {
                time: mon,
                open: 101.0,
                high: 102.0,
                low: 100.5,
                close: 101.5,
                volume: 0.0,
            },
        ];
        let view = Viewport::start(
            &bars,
            PlotRect {
                x0: 0,
                y0: 0,
                width: 400,
                height: 300,
            },
            1.0,
            0.01,
        );
        // Sonntag 18:00 liegt in der Lücke zwischen Fr 15:55 und Mo 09:30 → kein Treffer.
        let sun = "2026-12-06T23:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert!(sync_column(&bars, &stock_m5, &view, sun).is_none());
        // Innerhalb der Freitagskerze → Treffer auf Kerze 0.
        assert_eq!(
            sync_column(&bars, &stock_m5, &view, fri + 120).map(|c| c.first),
            Some(0)
        );
        // Angeschnittene Randkerze (Mitte links außerhalb von plot.x0, Körper ragt hinein).
        let edge_view =
            Viewport::with_left_edge(0.6, 20.0, view.price_lo, view.price_hi, view.plot, 1.0);
        assert!(edge_view.drawn_range(bars.len()).contains(&0));
        assert!(edge_view.column_of(0) < 0);
        let col = sync_column(&bars, &stock_m5, &edge_view, fri + 60)
            .expect("angeschnittene Randkerze muss synchronisiert werden");
        assert_eq!(col.first, 0);
        assert_eq!(col.x, 0);
    }

    #[test]
    fn sync_column_uses_futures_trading_date_and_intraday_session_close() {
        let chi = TimeZone::get("America/Chicago").unwrap();
        let ny = TimeZone::get("America/New_York").unwrap();
        // ES-Tageskerzen für Di 2026-12-01 und Mi 2026-12-02 (Mitternacht Chicago).
        let tue_d1 = "2026-12-01T06:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let wed_d1 = "2026-12-02T06:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let d1_bars = vec![
            Bar {
                time: tue_d1,
                open: 6000.0,
                high: 6010.0,
                low: 5990.0,
                close: 6005.0,
                volume: 0.0,
            },
            Bar {
                time: wed_d1,
                open: 6005.0,
                high: 6020.0,
                low: 6000.0,
                close: 6015.0,
                volume: 0.0,
            },
        ];
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 400,
            height: 300,
        };
        let d1_view = Viewport::start(&d1_bars, plot, 1.0, 0.25);
        let fut_d1 = BarContext {
            bar_size: BarSize::D1,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chi,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        // Dienstag 18:00 Chicago (= 00:00 UTC Mi) gehört bereits zur Mittwochssitzung.
        let tue_1800_ct = "2026-12-02T00:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            sync_column(&d1_bars, &fut_d1, &d1_view, tue_1800_ct).map(|c| c.first),
            Some(1)
        );
        // Dienstag 15:30 Chicago gehört zur Dienstagssitzung.
        let tue_1530_ct = "2026-12-01T21:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            sync_column(&d1_bars, &fut_d1, &d1_view, tue_1530_ct).map(|c| c.first),
            Some(0)
        );
        // Dienstag 16:30 Chicago liegt in der täglichen CME-Wartungspause → kein Treffer.
        let tue_1630_ct = "2026-12-01T22:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert!(sync_column(&d1_bars, &fut_d1, &d1_view, tue_1630_ct).is_none());

        // Verkürzte SPY-4h-RTH-Kerze ab 15:00 EST (endet 16:00 EST): 17:30 EST darf nicht treffen.
        let spy_1500_est = "2026-12-01T20:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let spy_bars = vec![Bar {
            time: spy_1500_est,
            open: 600.0,
            high: 602.0,
            low: 599.0,
            close: 601.0,
            volume: 0.0,
        }];
        let spy_view = Viewport::start(&spy_bars, plot, 1.0, 0.01);
        let spy_h4 = BarContext {
            bar_size: BarSize::H4,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &ny,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        assert_eq!(
            sync_column(&spy_bars, &spy_h4, &spy_view, spy_1500_est + 30 * 60).map(|c| c.first),
            Some(0)
        );
        assert!(sync_column(&spy_bars, &spy_h4, &spy_view, spy_1500_est + 150 * 60).is_none());
    }

    #[test]
    fn axis_tags_spill_to_free_side_around_last_price_badge() {
        let bars = vec![Bar {
            time: 1_700_000_000,
            open: 100.0,
            high: 110.0,
            low: 80.0,
            close: 108.0, // Nahe am oberen Rand → oben Platz für 1 Tag, unten viel Platz.
            volume: 0.0,
        }];
        let idx = TimeIndex::new(&bars, TimeZone::UTC, 300);
        let layout = ChartLayout::new(800, 300, 1.0, METRICS, 8);
        let view = Viewport::with_left_edge(0.0, 12.0, 80.0, 110.0, layout.plot, 1.0);
        let lines = vec![
            PriceLine {
                price: 109.8,
                kind: crate::price_lines::LineKind::Manual,
                text: "Call A".into(),
                dashed: false,
            },
            PriceLine {
                price: 109.2,
                kind: crate::price_lines::LineKind::Manual,
                text: "Call B".into(),
                dashed: false,
            },
        ];
        let decor = Decor {
            last_price: Some(LastPrice {
                premarket: None,
                countdown: None,
            }),
            lines: &lines,
            ..Decor::minimal(&idx, Tick::of(0.01), METRICS)
        };
        let scene = chart_scene(&bars, &view, &layout, decor, None);
        assert!(
            scene.labels.iter().any(|l| l.text == "109.80"),
            "erster Strike muss erhalten bleiben: {:?}",
            scene.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
        assert!(
            scene.labels.iter().any(|l| l.text == "109.20"),
            "zweiter Strike muss auf freien Platz unterhalb ausweichen: {:?}",
            scene.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn premarket_badge_and_line_follow_quote_instead_of_previous_close() {
        let bars = [Bar {
            time: 1_700_000_000,
            open: 100.,
            high: 110.,
            low: 90.,
            close: 105.75,
            volume: 100.,
        }];
        let idx = TimeIndex::new(&bars, TimeZone::UTC, 86400);
        let layout = ChartLayout::new(800, 400, 1.0, METRICS, 12);
        let view = Viewport::start(&bars, layout.plot, 1.0, 0.01);
        let decor = Decor {
            last_price: Some(LastPrice {
                premarket: Some(102.13),
                countdown: None,
            }),
            ..Decor::minimal(&idx, Tick::of(0.01), METRICS)
        };
        let scene = chart_scene(&bars, &view, &layout, decor, None);
        assert!(scene.labels.iter().any(|l| l.text == "102.13"));
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::LastPrice(Direction::Down))
        );
    }

    #[test]
    fn last_price_badge_preserves_off_tick_bond_settlement() {
        let tick = Tick::of(1.0 / 32.0).unwrap();
        let bars = vec![Bar {
            time: 1_700_000_000,
            open: 112.5,
            high: 113.0,
            low: 112.0,
            close: 112.51, // Off-Tick Settlement (kein genaues 1/32)
            volume: 0.0,
        }];
        let idx = TimeIndex::new(&bars, TimeZone::UTC, 300);
        let layout = ChartLayout::new(800, 400, 1.0, METRICS, 12);
        let view = Viewport::start(&bars, layout.plot, 1.0, tick.value());
        let decor = Decor {
            last_price: Some(LastPrice {
                premarket: None,
                countdown: None,
            }),
            ..Decor::minimal(&idx, Some(tick), METRICS)
        };
        let scene = chart_scene(&bars, &view, &layout, decor, None);
        assert!(
            scene.labels.iter().any(|l| l.text == "112.51000"),
            "Off-Tick-Bond-Schlusskurs darf nicht auf 1/32 gerundet werden: {:?}",
            scene.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
        assert!(!scene.labels.iter().any(|l| l.text == "112'16"));

        // Auch Dezimal-Off-Tick (z. B. ES mit 0.25-Tick, Settlement 4500.125).
        let es_tick = Tick::of(0.25).unwrap();
        let es_bars = vec![Bar {
            time: 1_700_000_000,
            open: 4500.0,
            high: 4502.0,
            low: 4499.0,
            close: 4500.125,
            volume: 0.0,
        }];
        let es_idx = TimeIndex::new(&es_bars, TimeZone::UTC, 300);
        let es_view = Viewport::start(&es_bars, layout.plot, 1.0, es_tick.value());
        let es_decor = Decor {
            last_price: Some(LastPrice {
                premarket: None,
                countdown: None,
            }),
            ..Decor::minimal(&es_idx, Some(es_tick), METRICS)
        };
        let es_scene = chart_scene(&es_bars, &es_view, &layout, es_decor, None);
        assert!(
            es_scene.labels.iter().any(|l| l.text == "4500.125"),
            "Dezimal-Off-Tick-Schlusskurs darf nicht gerundet werden: {:?}",
            es_scene.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn countdown_suppresses_unknown_sessions_and_excludes_futures_reopen_from_phase() {
        // 1) Nicht-US-Aktie (EUR / Europe/Berlin): Börsenschluss (z. B. 17:30 CET)
        //    ohne MarketHours unbekannt → Countdown wird unterdrückt.
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        let eur_ctx = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Stock,
            currency: "EUR",
            zone: &berlin,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        let xetra_1700 = "2026-12-08T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], xetra_1700, &eur_ctx, xetra_1700 + 45 * 60),
            None
        );
        // Auch USD-Aktie außerhalb von America/New_York (z. B. Europe/London)
        // darf keinen New-York-Schluss bekommen.
        let london = TimeZone::get("Europe/London").unwrap();
        let lse_usd_ctx = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &london,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        assert_eq!(
            bar_countdown_session(&[], xetra_1700, &lse_usd_ctx, xetra_1700 + 10 * 60),
            None
        );

        // 2) Winter-Futures 4h (UTC-Raster 00/04/08/12/16/20 UTC):
        //    10:00 CST (16:00 UTC) → 14:00 CST (20:00 UTC) → 17:00 CST (23:00 UTC).
        //    Die 3-Stunden-Lücke über den täglichen 16:00-Schluss darf nicht als
        //    Phase gelten; 17:00 CST muss um 18:00 CST (00:00 UTC) enden.
        let chi = TimeZone::get("America/Chicago").unwrap();
        let fut_h4 = BarContext {
            bar_size: BarSize::H4,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chi,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        let t10 = "2026-12-08T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let t14 = "2026-12-08T20:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let t17 = "2026-12-08T23:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let t18 = "2026-12-09T00:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let mk = |time: i64| Bar {
            time,
            open: 6000.0,
            high: 6010.0,
            low: 5990.0,
            close: 6005.0,
            volume: 100.0,
        };
        let bars = vec![mk(t10), mk(t14), mk(t17)];
        assert_eq!(bar_end_time(&bars, t17, &fut_h4), Some(t18));
        assert_eq!(
            bar_countdown_session(&bars, t17, &fut_h4, t17 + 15 * 60),
            Some("45:00".into())
        );
    }

    #[test]
    fn sync_column_declines_uncertain_holiday_futures_portion() {
        let chi = TimeZone::get("America/Chicago").unwrap();
        let fut_h1 = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chi,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        // Black Friday 2026-11-27: 11:00 CT und 12:00 CT (ES schließt 12:15 CT).
        let bf_1100 = "2026-11-27T17:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let bf_1200 = "2026-11-27T18:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let bars = vec![
            Bar {
                time: bf_1100,
                open: 6000.0,
                high: 6005.0,
                low: 5995.0,
                close: 6002.0,
                volume: 0.0,
            },
            Bar {
                time: bf_1200,
                open: 6002.0,
                high: 6006.0,
                low: 6000.0,
                close: 6004.0,
                volume: 0.0,
            },
        ];
        let view = Viewport::start(
            &bars,
            PlotRect {
                x0: 0,
                y0: 0,
                width: 400,
                height: 300,
            },
            1.0,
            0.25,
        );
        // 11:30 CT (vor 12:00) trifft 11:00-Kerze; 12:00 exakt trifft 12:00-Kerze;
        // 12:45 CT im unsicheren Teil hinter 12:00 CT wird abgelehnt.
        assert_eq!(
            sync_column(&bars, &fut_h1, &view, bf_1100 + 30 * 60).map(|c| c.first),
            Some(0)
        );
        assert_eq!(
            sync_column(&bars, &fut_h1, &view, bf_1200).map(|c| c.first),
            Some(1)
        );
        assert!(sync_column(&bars, &fut_h1, &view, bf_1200 + 45 * 60).is_none());
    }

    #[test]
    fn jump_button_stays_clickable_when_two_line_crosshair_time_hovers_it() {
        // Schmale Zelle mit zusammengefasster Mehr-Kerzen-Spalte (langer Zeittext
        // bricht in zwei Zeilen um und würde den „»“-Button unten rechts treffen).
        let t0 = "2026-12-01T14:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        let bars: Vec<Bar> = (0..400)
            .map(|i| Bar {
                time: t0 + i * 300,
                open: 100.0,
                high: 102.0,
                low: 98.0,
                close: 101.0,
                volume: 0.0,
            })
            .collect();
        let tz = TimeZone::get("America/New_York").unwrap();
        let idx = TimeIndex::new(&bars, tz, 300);
        let layout = ChartLayout::new(260, 200, 1.0, METRICS, 7);
        // Extrem herausgezoomt, sodass mehrere Kerzen in eine Pixelspalte fallen.
        let view = Viewport::with_left_edge(0.0, 0.25, 95.0, 105.0, layout.plot, 1.0);
        // Maus genau über dem „»“-Button unten rechts.
        let pad_x = i64::from(layout.pad_x);
        let pad_y = i64::from(layout.pad_y);
        let box_h = i64::from(layout.box_h);
        let jw = (i64::from(METRICS.box_width("»", 1.0)) + 2 * pad_x).max(box_h + pad_x);
        let jh = box_h + 2 * pad_y;
        let jx = i64::from(layout.plot.width) - jw - pad_x;
        let jy = i64::from(layout.plot.height) - jh - pad_y;
        let cursor = Some((jx as f64 + jw as f64 * 0.5, jy as f64 + jh as f64 * 0.5));
        let decor = Decor {
            jump_latest: Some(JumpButton::Hovered),
            ..Decor::minimal(&idx, Tick::of(0.01), METRICS)
        };
        let scene = chart_scene(&bars, &view, &layout, decor, cursor);
        assert!(
            scene
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::JumpToLatest),
            "»-Button darf beim Überfahren mit zweizeiligem Fadenkreuz-Zeittext nicht verschwinden"
        );
        assert!(scene.labels.iter().any(|l| l.text == "»"));
    }

    #[test]
    fn market_hours_enable_exact_countdown_and_sync_worldwide() {
        // 1) XETRA-Aktie (EUR / Europe/Berlin): mit echten IB-liquidHours
        //    (09:00–17:30 CET) endet die 17:00-1h-Kerze exakt um 17:30 CET.
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        let xetra_hours =
            crate::hours::MarketHours::parse(&["20261208:0900-20261208:1730"], &berlin).unwrap();
        let eur_ctx = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Stock,
            currency: "EUR",
            zone: &berlin,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: Some(&xetra_hours),
        };
        let xetra_1700 = "2026-12-08T16:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], xetra_1700, &eur_ctx, xetra_1700 + 20 * 60),
            Some("10:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], xetra_1700, &eur_ctx, xetra_1700 + 30 * 60),
            None
        );

        // 2) CME-Future am Black Friday mit echten tradingHours (Schluss 12:15 CT):
        //    12:00-1h-Kerze zählt exakt bis 12:15 CT und Sync akzeptiert 12:05, lehnt 12:20 ab.
        let chi = TimeZone::get("America/Chicago").unwrap();
        let es_bf =
            crate::hours::MarketHours::parse(&["20261126:1700-20261127:1215"], &chi).unwrap();
        let fut_ctx = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chi,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: Some(&es_bf),
        };
        let bf_1200 = "2026-11-27T18:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        assert_eq!(
            bar_countdown_session(&[], bf_1200, &fut_ctx, bf_1200 + 5 * 60),
            Some("10:00".into())
        );
        assert_eq!(
            bar_countdown_session(&[], bf_1200, &fut_ctx, bf_1200 + 15 * 60),
            None
        );
        let bars = vec![Bar {
            time: bf_1200,
            open: 6000.0,
            high: 6005.0,
            low: 5995.0,
            close: 6002.0,
            volume: 0.0,
        }];
        let view = Viewport::start(
            &bars,
            PlotRect {
                x0: 0,
                y0: 0,
                width: 400,
                height: 300,
            },
            1.0,
            0.25,
        );
        assert_eq!(
            sync_column(&bars, &fut_ctx, &view, bf_1200 + 5 * 60).map(|c| c.first),
            Some(0)
        );
        assert!(sync_column(&bars, &fut_ctx, &view, bf_1200 + 20 * 60).is_none());
    }

    fn day_bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 0.0,
        }
    }

    fn at(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_second()
    }

    #[test]
    fn dated_sync_keeps_the_trading_date_across_time_zones() {
        let london = TimeZone::get("Europe/London").unwrap();
        let ny = TimeZone::get("America/New_York").unwrap();
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 400,
            height: 300,
        };
        // Quelle: Londoner Tageskerze Di 2026-12-01 (Mitternacht London =
        // 00:00 UTC, in New York noch Montag 19:00).
        let src = SyncPoint::of_bar(at("2026-12-01T00:00:00Z"), BarSize::D1, &london);
        assert_eq!(src.date, Some(jiff::civil::date(2026, 12, 1)));
        // Ziel: New Yorker Tageskerzen Mo und Di (Mitternacht New York).
        let ny_d1 = vec![
            day_bar(at("2026-11-30T05:00:00Z"), 600.0),
            day_bar(at("2026-12-01T05:00:00Z"), 601.0),
        ];
        let view = Viewport::start(&ny_d1, plot, 1.0, 0.01);
        let ctx = BarContext {
            bar_size: BarSize::D1,
            kind: InstrumentKind::Stock,
            currency: "USD",
            zone: &ny,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: None,
        };
        // Nur der Zeitpunkt träfe den Montag; mit Datum der Dienstag.
        assert_eq!(
            sync_column(&ny_d1, &ctx, &view, src.time).map(|c| c.first),
            Some(0)
        );
        assert_eq!(
            sync_column_at(&ny_d1, &ctx, &view, src).map(|c| c.first),
            Some(1)
        );

        // Wochen: Londoner Woche ab Mo 2026-11-30 00:00 London (in New York
        // Sonntag), New Yorker Wochenkerzen ab Mo 2026-11-23 und 2026-11-30.
        let src_w = SyncPoint::of_bar(at("2026-11-30T00:00:00Z"), BarSize::W1, &london);
        assert_eq!(src_w.date, Some(jiff::civil::date(2026, 11, 30)));
        let ny_w1 = vec![
            day_bar(at("2026-11-23T05:00:00Z"), 590.0),
            day_bar(at("2026-11-30T05:00:00Z"), 600.0),
        ];
        let view_w = Viewport::start(&ny_w1, plot, 1.0, 0.01);
        let ctx_w = BarContext {
            bar_size: BarSize::W1,
            ..ctx.clone()
        };
        assert!(
            sync_column(&ny_w1, &ctx_w, &view_w, src_w.time).is_none(),
            "Sonntag in New York wird als Zeitpunkt verworfen"
        );
        assert_eq!(
            sync_column_at(&ny_w1, &ctx_w, &view_w, src_w).map(|c| c.first),
            Some(1)
        );

        // Intraday-Ziel aus datierter Quelle: erste Kerze des Handelstags.
        let ny_h1 = vec![
            day_bar(at("2026-11-30T20:00:00Z"), 600.0),
            day_bar(at("2026-12-01T14:30:00Z"), 601.0),
            day_bar(at("2026-12-01T15:30:00Z"), 602.0),
        ];
        let view_h = Viewport::start(&ny_h1, plot, 1.0, 0.01);
        let ctx_h = BarContext {
            bar_size: BarSize::H1,
            ..ctx.clone()
        };
        assert_eq!(
            sync_column_at(&ny_h1, &ctx_h, &view_h, src).map(|c| c.first),
            Some(1)
        );
        // Intraday-Quelle bleibt ein Zeitpunkt.
        let intraday = SyncPoint::of_bar(at("2026-12-01T15:45:00Z"), BarSize::M15, &ny);
        assert_eq!(intraday.date, None);
        assert_eq!(
            sync_column_at(&ny_h1, &ctx_h, &view_h, intraday).map(|c| c.first),
            Some(2)
        );
    }

    #[test]
    fn dated_sync_into_weekend_overlay_and_overnight_sessions() {
        let chicago = TimeZone::get("America/Chicago").unwrap();
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 400,
            height: 300,
        };
        // ES-Stundenkerzen mit Wochenendüberlagerung ab Fr 16:00 CT: Fr
        // 17:00 CT gehört nach der Globex-Regel zum Folgetag, in der
        // Überlagerung aber zum Freitag (Tageskerzen nach Ortsdatum).
        let es_h1 = vec![
            day_bar(at("2026-12-04T21:00:00Z"), 6000.0), // Fr 15:00 CT (IB)
            day_bar(at("2026-12-04T23:00:00Z"), 6001.0), // Fr 17:00 CT (HL)
            day_bar(at("2026-12-05T06:00:00Z"), 6002.0), // Sa 00:00 CT (HL)
            day_bar(at("2026-12-05T07:00:00Z"), 6003.0), // Sa 01:00 CT (HL)
        ];
        let view = Viewport::start(&es_h1, plot, 1.0, 0.25);
        let ctx = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Future,
            currency: "USD",
            zone: &chicago,
            extended_hours: false,
            weekend_from: Some(at("2026-12-04T22:00:00Z")),
            weekend_end: Some(at("2026-12-06T23:00:00Z")),
            hours: None,
        };
        let saturday = SyncPoint::of_bar(at("2026-12-05T06:00:00Z"), BarSize::D1, &chicago);
        assert_eq!(saturday.date, Some(jiff::civil::date(2026, 12, 5)));
        assert_eq!(
            sync_column_at(&es_h1, &ctx, &view, saturday).map(|c| c.first),
            Some(2),
            "Samstag in der Überlagerung, nicht Fr 17:00 CT"
        );

        // Auslands-Future mit Abendsitzung Mo 18:00 bis Di 06:00 (Ortszeit),
        // dann Di 08:00 bis 17:00: Die Abendsitzung zählt zum Dienstag.
        let tokyo = TimeZone::get("Asia/Tokyo").unwrap();
        let hours = crate::hours::MarketHours::parse(
            &["20261130:1800-20261201:0600", "20261201:0800-1700"],
            &tokyo,
        )
        .unwrap();
        let jp_h1 = vec![
            day_bar(at("2026-11-30T07:00:00Z"), 100.0), // Mo 16:00 (davor)
            day_bar(at("2026-11-30T09:00:00Z"), 101.0), // Mo 18:00 → Di
            day_bar(at("2026-11-30T15:00:00Z"), 102.0), // Di 00:00
        ];
        let view_jp = Viewport::start(&jp_h1, plot, 1.0, 0.01);
        let ctx_jp = BarContext {
            bar_size: BarSize::H1,
            kind: InstrumentKind::Future,
            currency: "JPY",
            zone: &tokyo,
            extended_hours: false,
            weekend_from: None,
            weekend_end: None,
            hours: Some(&hours),
        };
        let tuesday = SyncPoint::of_bar(at("2026-11-30T15:00:00Z"), BarSize::D1, &tokyo);
        assert_eq!(tuesday.date, Some(jiff::civil::date(2026, 12, 1)));
        assert_eq!(
            sync_column_at(&jp_h1, &ctx_jp, &view_jp, tuesday).map(|c| c.first),
            Some(1),
            "erste Kerze der Abendsitzung, die zum Dienstag zählt"
        );
        // Rückweg: Die Kerze Mo 18:00 zeigt in den Tageskerzen den Dienstag
        // (Codex Abschluss R2); Mo 16:00 außerhalb der Sitzungen den Montag.
        let jp_d1 = vec![
            day_bar(at("2026-11-29T15:00:00Z"), 100.0), // Mo
            day_bar(at("2026-11-30T15:00:00Z"), 101.0), // Di
        ];
        let view_d = Viewport::start(&jp_d1, plot, 1.0, 0.01);
        let ctx_d = BarContext {
            bar_size: BarSize::D1,
            ..ctx_jp.clone()
        };
        assert_eq!(
            sync_column(&jp_d1, &ctx_d, &view_d, at("2026-11-30T09:00:00Z")).map(|c| c.first),
            Some(1)
        );
        assert_eq!(
            sync_column(&jp_d1, &ctx_d, &view_d, at("2026-11-30T07:00:00Z")).map(|c| c.first),
            Some(0)
        );

        // Freitagabend-Sitzung bis Samstag früh zählt zum Montag (Codex
        // Abschluss R3), in beiden Richtungen und für Wochen.
        let fri = crate::hours::MarketHours::parse(
            &[
                "20261204:0845-1545",
                "20261204:1700-20261205:0600",
                "20261207:0845-1545",
            ],
            &tokyo,
        )
        .unwrap();
        let ctx_fri = BarContext {
            hours: Some(&fri),
            ..ctx_jp.clone()
        };
        let fri_h1 = vec![
            day_bar(at("2026-12-04T05:00:00Z"), 100.0), // Fr 14:00
            day_bar(at("2026-12-04T08:00:00Z"), 101.0), // Fr 17:00 → Mo
            day_bar(at("2026-12-06T23:45:00Z"), 102.0), // Mo 08:45
        ];
        let view_fri = Viewport::start(&fri_h1, plot, 1.0, 0.01);
        let monday = SyncPoint::of_bar(at("2026-12-06T15:00:00Z"), BarSize::D1, &tokyo);
        assert_eq!(monday.date, Some(jiff::civil::date(2026, 12, 7)));
        assert_eq!(
            sync_column_at(&fri_h1, &ctx_fri, &view_fri, monday).map(|c| c.first),
            Some(1)
        );
        let fri_d1 = vec![
            day_bar(at("2026-12-03T15:00:00Z"), 100.0), // Fr
            day_bar(at("2026-12-06T15:00:00Z"), 101.0), // Mo
        ];
        let view_fd = Viewport::start(&fri_d1, plot, 1.0, 0.01);
        let ctx_fd = BarContext {
            bar_size: BarSize::D1,
            ..ctx_fri.clone()
        };
        assert_eq!(
            sync_column(&fri_d1, &ctx_fd, &view_fd, at("2026-12-04T20:00:00Z")).map(|c| c.first),
            Some(1),
            "Sa 05:00 Tokio in der Nachtsitzung → Montag"
        );
        let fri_w1 = vec![
            day_bar(at("2026-11-29T15:00:00Z"), 100.0), // Woche ab Mo 30.11.
            day_bar(at("2026-12-06T15:00:00Z"), 101.0), // Woche ab Mo 07.12.
        ];
        let view_fw = Viewport::start(&fri_w1, plot, 1.0, 0.01);
        let ctx_fw = BarContext {
            bar_size: BarSize::W1,
            ..ctx_fri.clone()
        };
        assert_eq!(
            sync_column(&fri_w1, &ctx_fw, &view_fw, at("2026-12-04T20:00:00Z")).map(|c| c.first),
            Some(1)
        );
    }
}
