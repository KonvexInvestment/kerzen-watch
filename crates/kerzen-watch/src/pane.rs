//! Ein Chart im Raster eines Fensters (Paket 3 „Raster“): Reihe, Achsen,
//! Ansicht, Live-Worker und das Ziehen eigener Linien.
//!
//! Das Fenster ([`crate::app`]) teilt seine Fläche neben der Watchlist in
//! Zellen ([`kw_core::raster`]). Eine Zelle rechnet in eigenen
//! Koordinaten: Ursprung oben links in der Zelle, physische Pixel. Mausorte
//! werden vor dem Weiterreichen in diese Koordinaten gebracht
//! ([`local`]), die fertige Szene erst beim Zusammensetzen an ihre Stelle
//! verschoben ([`kw_core::Scene::translate`]). So bleiben Navigator,
//! Achsen und Fadenkreuz genau wie beim Fenster mit einem Chart.

use std::collections::HashMap;

use kw_core::PriceFormat;
use kw_core::YearOpen;
use kw_core::chart::{MAX_PRICE_CHARS, SeriesCache, chart_scene_cached, price_chars_for_range};
use kw_core::holdings::position_lines_with;
use kw_core::indicators::{self, Indicator, IndicatorSet};
use kw_core::raster;
use kw_core::studies::{self, StudyLayer};
use kw_core::view::Viewport;
use kw_core::{
    AlertGeom, AutoButton, BarClock, BarContext, BarSize, ChartLayout, Decor, DrawAnchor, Drawing,
    DrawingLayer, Holding, Input, JumpButton, LastPrice, LogButton, MeasureOverlay, Navigator,
    PlotRect, PriceLine, Scene, SyncPoint, Target, TargetTag, TextMetrics, TextStyle, Tick,
    bar_countdown_session, countdown_min_chars, crosshair, sync_column_at,
};
use kw_core::{Bar, ChartStyle, SeriesLook, heikin_ashi, update_heikin_ashi};
use kw_core::{OptionDecor, OptionGreeks, expected_move_lines, option_decor, option_overlay};
use kw_hl::worker::{ChartWatch, WeekendEvent};
use kw_ib::backfill::{OlderBars, OlderRequest};
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::LiveEvent;

use crate::alerts_store::PriceSource;
use crate::chart::{Axes, Change, Chart};
use crate::entry::Wish;
use crate::formula_chart::{FormulaChart, Starter};
use crate::input;
use crate::live::Live;
use crate::pace::AutoPan;
use crate::watchlist::Item;
use crate::zuletzt::{ChartSpec, formula_mark};

/// Spalte, Zeile und Preisstufe des Fadenkreuzes; `None` ohne.
pub type CrossKey = Option<(usize, usize, i64)>;

/// Was ein Ereignis des Workers oder eine Antwort mit älteren Kerzen in
/// einer Zelle geändert hat.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Changed {
    /// Die Mindestgröße des Charts ist neu.
    pub min_size: bool,
    /// Der Titel ist neu.
    pub title: bool,
    /// Ein neues Bild ist nötig.
    pub frame: bool,
    /// Der Chart zum Speichern ist neu.
    pub kept: bool,
}

/// Ein Chart in einer Zelle.
pub struct Pane {
    /// Nummer des Charts für die Ereignisse seines Workers.
    pub id: u64,
    pub chart: Chart,
    pub axes: Axes,
    pub nav: Navigator,
    /// Fadenkreuz des zuletzt gezeigten Bildes; `None`, wenn unbekannt.
    pub drawn_cross: Option<CrossKey>,
    /// `--auto-pan`: Verschieben in jedem Bild (nur Fenster mit einem
    /// festen Chart).
    pub auto_pan: Option<AutoPan>,
    /// Live-Chart; `None` bei Testdatei, künstlicher Reihe und Formel.
    pub live: Option<Live>,
    /// Chart einer Formel ([`crate::formula_chart`]); dann ist `live`
    /// `None`.
    pub formula: Option<FormulaChart>,
    /// Legt Worker an der gemeinsamen Verbindung an: für Formeln und den
    /// Weg zurück zu einem Symbol. `None` ohne Verbindung und beim
    /// Mitschnitt.
    pub starter: Option<Starter>,
    /// Zelle in einem Raster mit mehreren Charts: Es gilt die kleinere
    /// Mindestgröße einer Zelle ([`crate::chart::Axes::min_cell`]).
    pub raster: bool,
    /// Volumen und Indikatoren der Zelle ([`kw_core::indicators`]); die
    /// Auswahl bleibt beim Wechsel von Symbol und Kerzengröße.
    pub indicators: IndicatorSet,
    /// Klickflächen des zuletzt gezeigten Bildes (× in der Legende), in
    /// Koordinaten der Zelle.
    pub targets: Vec<Target>,
    /// Im letzten Bild dieser Zelle wurde ein Kerzen-Countdown gezeichnet.
    pub last_countdown_drawn: bool,
    /// Nutzbare Innenbreite der Preisachse im letzten Bild (`None` vor erstem Bild).
    last_axis_inner_w: Option<i64>,
    /// Darstellung der Reihe ([`kw_core::chart_style`]); bleibt wie die
    /// Indikatoren beim Wechsel von Symbol und Kerzengröße.
    pub style: ChartStyle,
    /// Bei Heikin-Ashi die umgerechneten Kerzen der Reihe, sonst leer;
    /// nachgeführt wie die Indikatoren ([`Self::data_changed`]).
    heikin_ashi: Vec<Bar>,
    /// Nur die Geometrie der aktuellen Reihe vor dem Verschieben ins Raster.
    series_cache: SeriesCache,
    /// Jahreseröffnungen des gezeigten Kontrakts aus dem Hub
    /// ([`kw_ib::year_open`]); nur mit dem Indikator, sonst `None`
    /// ([`crate::app`] gleicht sie in jeder Runde ab).
    pub year_opens: Option<PaneYears>,
}

/// Jahreseröffnungen einer Zelle: Kontrakt, Stand des Hubs
/// ([`kw_ib::hub::Hub::year_opens_revision`]), Zeit der Prüfung (Sekunden)
/// und geltende Werte aufsteigend.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneYears {
    pub con_id: i64,
    pub revision: u64,
    pub checked_at: i64,
    pub opens: Vec<YearOpen>,
}

/// `input` in Koordinaten der Zelle `cell`.
pub fn local(input: Input, cell: PlotRect) -> Input {
    match input {
        Input::CursorMoved { x, y } => Input::CursorMoved {
            x: x - f64::from(cell.x0),
            y: y - f64::from(cell.y0),
        },
        other => other,
    }
}

/// Linker Rand der Preisachse der Zelle oben rechts, in Koordinaten des
/// Fensters: Dort endet der Alarm-Toast, damit er keine Achsenmarken und
/// Linienbeschriftungen verdeckt. `None` ohne Zellen.
pub fn toast_right_edge(panes: &[Pane], cells: &[PlotRect], scale: f64) -> Option<i64> {
    let top = cells.iter().map(|c| c.y0).min()?;
    let (i, cell) = cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.y0 == top)
        .max_by_key(|(_, c)| i64::from(c.x0) + i64::from(c.width))?;
    let plot = panes.get(i)?.layout(*cell, scale).plot;
    Some(i64::from(cell.x0) + i64::from(plot.x0) + i64::from(plot.width))
}

/// Mausort `(x, y)` des Fensters in Koordinaten der Zelle `cell`.
pub fn local_point((x, y): (f64, f64), cell: PlotRect) -> (f64, f64) {
    (x - f64::from(cell.x0), y - f64::from(cell.y0))
}

impl Pane {
    pub fn new(id: u64, chart: Chart, live: Option<Live>, metrics: TextMetrics) -> Pane {
        let axes = Axes::new(&chart, metrics);
        let mut indicators = IndicatorSet::new(&indicators::default_list(), chart.session_rule());
        indicators.update(&chart.bars, Change::Full);
        Pane {
            indicators,
            year_opens: None,
            targets: Vec::new(),
            last_countdown_drawn: false,
            last_axis_inner_w: None,
            id,
            nav: Navigator::with_pointer(chart.min_tick, input::pointer()),
            axes,
            drawn_cross: None,
            chart,
            auto_pan: None,
            live,
            formula: None,
            starter: None,
            raster: false,
            style: ChartStyle::default(),
            heikin_ashi: Vec::new(),
            series_cache: SeriesCache::default(),
        }
    }

    /// Live-Chart, der Symbol und Kerzengröße wechseln kann (kein
    /// Mitschnitt, keine Testdatei).
    pub fn can_switch(&self) -> bool {
        self.live.as_ref().is_some_and(Live::can_switch)
            || (self.formula.is_some() && self.starter.is_some())
    }

    /// Schlüssel der Zeichnungen: bei Live-Charts das Symbol in der
    /// Watchlist-Schreibweise (`SPY`, `#756733`), bei Offline-Charts
    /// (`--file`, `--synthetic` ohne `--auto-pan`) `"_OFFLINE"` nur im
    /// Speicher, bei Mitschnitten (`--record`) `None`.
    pub fn drawing_key(&self) -> Option<String> {
        if let Some(f) = self.formula.as_ref() {
            return Some(formula_mark(f.formula()));
        }
        if let Some(live) = self.live.as_ref() {
            live.can_switch()
                .then(|| Item::of(&live.chart_spec()).key())
        } else if self.auto_pan.is_none() {
            Some("_OFFLINE".into())
        } else {
            None
        }
    }

    /// Schlüssel der Preis- und Linien-Alarme: bei Live-Charts nur vordere
    /// Kontrakte (kein `--month`, kein `--record`), bei Offline-Charts
    /// `"_OFFLINE"` nur im Speicher; Formeln haben keine Alarme.
    pub fn alert_key(&self) -> Option<String> {
        if self.formula.is_some() {
            return None;
        }
        if self.live.is_some() {
            self.can_switch()
                .then(|| self.current_item().map(|it| it.key()))
                .flatten()
        } else if self.auto_pan.is_none() {
            Some("_OFFLINE".into())
        } else {
            None
        }
    }

    /// Kurzer Anzeigename des Charts für Kopfleiste und Legende.
    pub fn display_name(&self) -> String {
        if let Some(f) = self.formula.as_ref() {
            return f.name().to_owned();
        }
        if let Some(live) = self.live.as_ref() {
            return live.name().to_owned();
        }
        let raw = self
            .chart
            .title
            .strip_prefix("kerzen-watch – ")
            .unwrap_or(&self.chart.title);
        raw.split_whitespace().next().unwrap_or(raw).to_owned()
    }

    /// Zustand im Bild, außer bei „live“ ([`Live::overlay_text`],
    /// [`FormulaChart::overlay_text`]).
    pub fn overlay_text(&self) -> Option<String> {
        match (self.formula.as_ref(), self.live.as_ref()) {
            (Some(f), _) => f.overlay_text(),
            (None, Some(live)) => live.overlay_text(),
            (None, None) => None,
        }
    }

    /// Effektive Kerzengröße (Live-Anfrage oder aus der geladenen Reihe).
    pub fn bar_size_effective(&self) -> BarSize {
        self.bar_size().unwrap_or(self.chart.bar_size)
    }

    /// Zeichenzahl der Preisachse: mindestens die der Reihe (plus Platz für
    /// laufenden Countdown und Off-Tick-Schlusskurs, sofern die Zelle dadurch
    /// nicht unter ihre Mindestgröße fällt), bei manueller Preisskala so breit
    /// wie der sichtbare Bereich (auch über [`MAX_PRICE_CHARS`] hinaus),
    /// solange die Kerzenfläche darstellbar bleibt.
    fn price_chars(&self, cell: PlotRect, scale: f64) -> usize {
        let mut base = self.axes.price_chars.min(MAX_PRICE_CHARS);
        let close_chars = self.chart.bars.last().map_or(0, |b| {
            crosshair::price_format_exact(b.close, self.axes.tick)
                .text(b.close)
                .chars()
                .count()
                .min(MAX_PRICE_CHARS)
        });
        let cd_chars = if self.live.is_some() {
            countdown_min_chars(self.bar_size_effective())
        } else {
            0
        };
        let extra = base.max(close_chars).max(cd_chars);
        if extra > base {
            let (min_w, min_h) = self.axes.min_size_for(extra, self.raster);
            let fits_extra = f64::from(cell.width) / scale + 0.5 >= min_w
                && f64::from(cell.height) / scale + 0.5 >= min_h
                && ChartLayout::new(cell.width, cell.height, scale, self.axes.metrics, extra)
                    .plot
                    .is_drawable();
            if fits_extra {
                base = extra;
            }
        }
        let Some(v) = self.nav.view().filter(|_| self.nav.manual_price()) else {
            return base;
        };
        let wanted = base.max(price_chars_for_range(
            v.price_lo,
            v.price_hi,
            self.axes.tick,
        ));
        if wanted <= base {
            return base;
        }
        if !self
            .axes
            .layout(cell.width, cell.height, scale)
            .plot
            .is_drawable()
        {
            return base;
        }
        if ChartLayout::new(cell.width, cell.height, scale, self.axes.metrics, wanted)
            .plot
            .is_drawable()
        {
            return wanted;
        }
        // Größte Zeichenzahl zwischen `base` und `wanted`, die noch eine
        // darstellbare Kerzenfläche lässt.
        let max_by_width =
            (f64::from(cell.width) / (self.axes.metrics.advance * scale).max(1e-6)).ceil() as usize;
        let mut lo = base;
        let mut hi = wanted.min(max_by_width.max(base));
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if ChartLayout::new(cell.width, cell.height, scale, self.axes.metrics, mid)
                .plot
                .is_drawable()
            {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    /// Aufteilung der Zelle in Fläche, Unterflächen der Indikatoren und
    /// Achsen. Die Unterflächen lassen der Kerzenfläche so viel Höhe, wie
    /// die Mindestgröße für die Texte des Fadenkreuzes verlangt.
    pub fn layout(&self, cell: PlotRect, scale: f64) -> ChartLayout {
        let chars = self.price_chars(cell, scale);
        let base = ChartLayout::new(cell.width, cell.height, scale, self.axes.metrics, chars);
        let groups = studies::pane_groups(&self.indicators.list()).len();
        if groups == 0 {
            return base;
        }
        let (_, min_h) = self.axes.min_size_for(chars, self.raster);
        let axis_h = base.box_h + 2 * base.pad_y + 1;
        let keep = ((min_h * base.scale).ceil().max(0.0) as u32).saturating_sub(axis_h);
        base.with_panes(groups, keep)
    }

    /// Klickfläche des letzten Bildes unter `point` (Koordinaten der Zelle).
    pub fn target_at(&self, point: (f64, f64)) -> Option<TargetTag> {
        let (x, y) = point;
        self.targets
            .iter()
            .find(|t| {
                let r = t.rect;
                x >= f64::from(r.x0)
                    && x < f64::from(r.x0) + f64::from(r.width)
                    && y >= f64::from(r.y0)
                    && y < f64::from(r.y0) + f64::from(r.height)
            })
            .map(|t| t.tag)
    }

    /// Neue Auswahl der Indikatoren; neue werden über die ganze Reihe
    /// gerechnet. `true`, wenn sie sich geändert hat.
    pub fn set_indicators(&mut self, list: &[Indicator]) -> bool {
        if self.indicators.list() == list {
            return false;
        }
        self.indicators.set_list(list, &self.chart.bars);
        true
    }

    /// Neue Darstellung der Reihe; `true`, wenn sie sich geändert hat. Bei
    /// Heikin-Ashi passt sich die Preisskala (Automatik) an die
    /// umgerechneten Kerzen an.
    pub fn set_chart_style(&mut self, style: ChartStyle) -> bool {
        if self.style == style {
            return false;
        }
        self.style = style;
        self.heikin_ashi = if style == ChartStyle::HeikinAshi {
            heikin_ashi(&self.chart.bars)
        } else {
            Vec::new()
        };
        let (nav, fit) = self.nav_fit();
        nav.bars_changed(fit);
        self.drawn_cross = None;
        true
    }

    /// Der Navigator und die Kerzen, an die er den Preisbereich anpasst:
    /// bei Heikin-Ashi die gezeichneten, sonst die Reihe. Beide sind gleich
    /// lang und haben dieselben Zeiten; Lage und Zoom bleiben also gleich.
    fn nav_fit(&mut self) -> (&mut Navigator, &[Bar]) {
        let fit = if self.style == ChartStyle::HeikinAshi
            && self.heikin_ashi.len() == self.chart.bars.len()
        {
            &self.heikin_ashi
        } else {
            &self.chart.bars
        };
        (&mut self.nav, fit)
    }

    /// Fläche der Kerzen in der Zelle; `None`, wenn sie leer ist.
    pub fn plot(&self, cell: PlotRect, scale: f64) -> Option<PlotRect> {
        let plot = self.layout(cell, scale).plot;
        plot.is_drawable().then_some(plot)
    }

    /// `true`, wenn die Zelle mindestens die Mindestgröße des Charts mit der
    /// aktuellen Preisachsenbreite hat; ein halbes logisches Pixel Spiel deckt
    /// die Rundung.
    pub fn fits(&self, cell: PlotRect, scale: f64) -> bool {
        let chars = self.price_chars(cell, scale);
        let (min_w, min_h) = self.axes.min_size_for(chars, self.raster);
        f64::from(cell.width) / scale + 0.5 >= min_w
            && f64::from(cell.height) / scale + 0.5 >= min_h
    }

    /// Ansicht auf die aktuelle Fläche der Zelle bringen (nach Änderungen,
    /// die die Breite der Preisachse ändern können).
    fn relayout(&mut self, cell: PlotRect, scale: f64) {
        if let Some(plot) = self.plot(cell, scale) {
            let (nav, fit) = self.nav_fit();
            nav.layout(fit, plot, scale);
        }
    }

    /// Ansicht der Fläche bei der Größe der Zelle.
    pub fn view(&mut self, cell: PlotRect, scale: f64) -> Option<Viewport> {
        let plot = self.plot(cell, scale)?;
        let (nav, fit) = self.nav_fit();
        Some(nav.layout(fit, plot, scale))
    }

    /// Positionslinien des Charts aus offenen IB-Positionen, bei Optionen
    /// mit Delta, Abstand in Standardabweichungen und GuV aus `greeks`,
    /// dazu die Linien der erwarteten Bewegung bis zu den nächsten
    /// Verfällen; daneben Verfallsmarken und Auszahlungsprofil fürs Bild
    /// (`None` ohne Positionen in diesem Chart). `plain` (im Raster): ohne
    /// verzögerte Bänder, die dort ohne Text wie frische aussähen.
    pub fn position_lines(
        &self,
        holdings: &[Holding],
        greeks: &HashMap<i64, OptionGreeks>,
        plain: bool,
    ) -> (Vec<PriceLine>, Option<OptionDecor>) {
        let Some(instrument) = self.live.as_ref().and_then(Live::instrument) else {
            return (Vec::new(), None);
        };
        let now = jiff::Timestamp::now();
        let today = match instrument.exchange_time_zone() {
            Some(tz) => now.to_zoned_datetime(tz).date(),
            None => now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date(),
        };
        let last = self.chart.bars.last().map(|b| b.close);
        let format = self
            .axes
            .tick
            .map_or(PriceFormat::Decimal(2), PriceFormat::of);
        let mut lines = position_lines_with(instrument, holdings, last, today, format, greeks);
        let overlay = option_overlay(instrument, holdings, greeks, last, today);
        lines.extend(expected_move_lines(&overlay, format, plain));
        if overlay.legs.is_empty() {
            return (lines, None);
        }
        // Aktienoptionen verfallen mit dem regulären Schluss, auch wenn der
        // Chart Vor- und Nachbörse zeigt. Bei Index- und Futures-Optionen
        // ist die Abrechnung (morgens oder abends) hier nicht bekannt: dort
        // keine Marke unter einem Tag.
        let close_hours = match instrument.kind {
            kw_core::InstrumentKind::Stock => instrument.liquid_hours.as_ref(),
            _ => None,
        };
        let decor = option_decor(
            &overlay,
            &self.chart.bars,
            &self.bar_context(),
            close_hours,
            today,
        );
        (lines, Some(decor))
    }

    /// Kerzengröße des Charts.
    pub fn bar_size(&self) -> Option<BarSize> {
        if let Some(f) = self.formula.as_ref() {
            return Some(f.bar_size());
        }
        self.live.as_ref().map(|l| l.request().2)
    }

    /// Das Symbol des Charts für die Watchlist; `None` bei festem
    /// Kontraktmonat (`--month`), denn die Liste zeigt den vorderen
    /// Kontrakt (Codex Watchlist R1).
    pub fn current_item(&self) -> Option<Item> {
        if let Some(f) = self.formula.as_ref() {
            return Some(Item::of_formula(f.formula()));
        }
        let live = self.live.as_ref()?;
        if live.request().1.is_some() {
            return None;
        }
        Item::parse(&Item::of(&live.chart_spec()).key())
    }

    /// Mausort für das Fadenkreuz; `None` unter der Mindestgröße oder beim
    /// Ziehen an der Preisachse.
    pub fn cursor(&self, cell: PlotRect, scale: f64) -> Option<(f64, f64)> {
        if self.fits(cell, scale) && !self.nav.is_price_dragging() {
            self.nav.cursor()
        } else {
            None
        }
    }

    /// Schaltet die Preisskala zurück auf die automatische Anpassung an die
    /// sichtbaren Kerzen. `true`, wenn zuvor die manuelle Skalierung aktiv war.
    pub fn reset_price_scale(&mut self, cell: PlotRect, scale: f64) -> bool {
        let (nav, fit) = self.nav_fit();
        let changed = nav.reset_price_scale(fit);
        if changed {
            self.relayout(cell, scale);
        }
        changed
    }

    /// `true`, wenn die logarithmische Preisskala eingeschaltet ist.
    pub fn log_scale(&self) -> bool {
        self.nav.log_scale()
    }

    /// Schaltet die logarithmische Preisskala ein oder aus und passt die
    /// Ansicht an. `true`, wenn sich der Zustand änderte.
    pub fn set_log_scale(&mut self, cell: PlotRect, scale: f64, on: bool) -> bool {
        if on && !self.positive() {
            return false;
        }
        let (nav, fit) = self.nav_fit();
        let changed = nav.set_log_scale(fit, on);
        if changed {
            self.relayout(cell, scale);
        }
        changed
    }

    /// Setzt die logarithmische Preisskala beim Laden aus `zuletzt.txt`
    /// (noch ohne Fenstergröße).
    pub fn set_log_scale_initial(&mut self, on: bool) {
        let (nav, fit) = self.nav_fit();
        nav.set_log_scale(fit, on);
    }

    /// Alle Kerzen über null: Nur dann gibt es eine logarithmische Skala
    /// (eine Formel wie `ES-NQ` wird negativ).
    pub fn positive(&self) -> bool {
        self.chart.bars.iter().all(|b| b.low > 0.0)
    }

    /// Der Knopf „Log“ steht da (mit Leisten `chrome`): nicht bei einer
    /// Formel mit Werten bis null. Gilt für Bild, Treffer und Tooltip
    /// gleich (Codex Formeln R2).
    pub fn shows_log(&self, chrome: bool) -> bool {
        chrome && (self.formula.is_none() || self.positive())
    }

    /// `true`, wenn die letzte Kerze aktuell sichtbar ist (kein Sprung-Button).
    #[cfg(test)]
    pub fn is_at_latest(&self) -> bool {
        self.nav.is_at_latest(&self.chart.bars)
    }

    /// Springt zurück an das rechte Ende der Reihe (`»` / Taste `Ende`).
    pub fn jump_to_latest(&mut self, cell: PlotRect, scale: f64) -> bool {
        let (nav, fit) = self.nav_fit();
        let changed = nav.jump_to_latest(fit);
        if changed {
            self.relayout(cell, scale);
        }
        changed
    }

    /// `true`, wenn dieser Chart eine Intraday-Aktienreihe mit aktiver
    /// Vor-/Nachbörse (`ETH`) zeigt.
    pub fn is_stock_eth_active(&self) -> bool {
        self.live.as_ref().is_some_and(Live::is_stock_eth_active)
            || self
                .formula
                .as_ref()
                .is_some_and(FormulaChart::is_stock_eth_active)
    }

    /// Automatische Kursmarken von Vortag, Vorbörse und Nacht,
    /// strikt aus der maßgeblichen IB-Reihe ohne synthetische Wochenendkerzen.
    pub fn key_levels(&self, now_secs: i64) -> Vec<PriceLine> {
        let bars = match self.weekend_from() {
            Some(from) => {
                let cut = self.chart.bars.partition_point(|b| b.time < from);
                &self.chart.bars[..cut]
            }
            None => &self.chart.bars,
        };
        kw_core::key_levels(
            bars,
            self.bar_size_effective(),
            self.chart.kind,
            &self.chart.time_zone,
            self.is_stock_eth_active(),
            // Eine geöffnete Datei hat kein „heute“.
            self.is_streaming().then_some(now_secs),
            match (&self.live, &self.formula) {
                (Some(live), _) => live.covered_until(now_secs),
                (_, Some(formula)) => formula.covered_until(now_secs),
                _ => None,
            },
        )
    }

    /// Chart von der TWS (auch Formel), keine geöffnete Datei.
    fn is_streaming(&self) -> bool {
        self.live.is_some() || self.formula.is_some()
    }

    /// Wann der „Vortag“ dieser Zelle als Nächstes wechselt.
    pub fn next_key_levels(&self, now_secs: i64) -> Option<i64> {
        if !self.is_streaming() || self.bar_size_effective() == BarSize::W1 {
            return None;
        }
        kw_core::next_session_start(self.chart.kind, &self.chart.time_zone, now_secs)
    }

    /// Kontrakt, dessen Jahreseröffnungen diese Zelle braucht, mit dem
    /// Jahr ihrer ersten Kerze (ohne Kerzen `i16::MAX`): nur mit dem
    /// Indikator ([`Indicator::YearlyOpen`]) und aufgelöstem Instrument.
    pub fn year_open_target(&self) -> Option<(&kw_core::Instrument, i16)> {
        if !self.indicators.list().contains(&Indicator::YearlyOpen) {
            return None;
        }
        let instrument = self.live.as_ref().and_then(Live::instrument)?;
        // Der Jahresstart-Cache je conId enthält die reguläre Eröffnung.
        if instrument.is_early() {
            return None;
        }
        let from = self
            .chart
            .bars
            .first()
            .and_then(|b| {
                let zone = kw_core::tz::exchange_zone(&instrument.time_zone)?;
                kw_core::year_of(b.time, &zone)
            })
            .unwrap_or(i16::MAX);
        Some((instrument, from))
    }

    /// Werte, wenn der Indikator gewählt ist und sie zum gezeigten
    /// Kontrakt gehören. Eine Zelle ohne Live-Chart bekommt in der App nie
    /// welche ([`crate::app`] leert sie ohne Kontrakt); nur Bildtests geben
    /// sie dort vor.
    fn shown_year_opens(&self) -> &[YearOpen] {
        if !self.indicators.list().contains(&Indicator::YearlyOpen) {
            return &[];
        }
        let Some(y) = &self.year_opens else {
            return &[];
        };
        match &self.live {
            None => &y.opens,
            Some(live)
                if live
                    .instrument()
                    .is_some_and(|i| !i.is_early() && i.con_id == y.con_id) =>
            {
                &y.opens
            }
            Some(_) => &[],
        }
    }

    /// Linie der neuesten Jahreseröffnung über den ganzen Chart
    /// ([`kw_core::year_open_line`]).
    pub fn year_open_line(&self) -> Option<PriceLine> {
        kw_core::split_newest(self.shown_year_opens())
            .0
            .map(kw_core::year_open_line)
    }

    /// Ältere Jahreseröffnungen, je ein Stück über ihr Jahr.
    pub fn year_open_pieces(&self) -> &[YearOpen] {
        kw_core::split_newest(self.shown_year_opens()).1
    }

    /// Tick-Stufe dieser Zelle für exakte Preisformatierung.
    pub fn tick(&self) -> Option<Tick> {
        self.axes.tick
    }

    /// Exakte Preisschreibweise ohne Rundung von Off-Tick-Werten (z. B. Anleihen).
    pub fn price_text_exact(&self, price: f64) -> String {
        crosshair::price_format_exact(price, self.axes.tick).text(price)
    }

    /// Darstellungs-Geometrie dieser Zelle für liniengekoppelte Alarme.
    pub fn alert_geom(&self) -> AlertGeom<'_> {
        AlertGeom {
            bars: &self.chart.bars,
            bar_seconds: self.bar_size_effective().seconds(),
            zone: &self.chart.time_zone,
            weekend: self.weekend(),
        }
    }

    /// Zeitachse dieser Zelle für Zeichnungen, auch vor und hinter den
    /// geladenen Kerzen.
    pub fn clock(&self) -> BarClock<'_> {
        self.alert_geom().clock()
    }

    /// Beginn der Wochenendkerzen in der Reihe, solange welche gezeigt werden.
    pub fn weekend_from(&self) -> Option<i64> {
        self.live.as_ref().and_then(Live::weekend_from)
    }

    /// Beginn und Ende des gezeigten Wochenendhandels.
    pub fn weekend(&self) -> Option<(i64, i64)> {
        let live = self.live.as_ref()?;
        let from = live.weekend_from()?;
        Some((from, live.weekend_end().unwrap_or(from)))
    }

    /// Eindeutige Datenquelle dieser Zelle für die Alarm-Auswertung.
    pub fn alert_price_source(&self) -> Option<PriceSource> {
        self.live.as_ref().map(|l| {
            if l.weekend_from().is_some() {
                PriceSource::WeekendChart(self.id)
            } else {
                PriceSource::Chart(self.id)
            }
        })
    }

    /// Sitzungs- und Zeitrahmen-Kontext dieser Zelle für Kerzenende und Fadenkreuz-Sync.
    pub fn bar_context(&self) -> BarContext<'_> {
        let inst = self.live.as_ref().and_then(Live::instrument);
        let currency = inst.map_or("USD", |i| i.currency.as_str());
        let eth = self.is_stock_eth_active();
        BarContext {
            bar_size: self.bar_size_effective(),
            kind: self.chart.kind,
            currency,
            zone: &self.chart.time_zone,
            extended_hours: eth,
            weekend_from: self.weekend_from(),
            weekend_end: self.live.as_ref().and_then(Live::weekend_end),
            hours: inst.and_then(|i| i.hours_for(eth)),
        }
    }

    /// Restzeit der laufenden Intraday-Kerze bei aktiver Live-/Wochenend-Quelle,
    /// begrenzt auf die tatsächliche Sitzungs- bzw. Kerzengrenze.
    pub fn countdown_at(&self, now_secs: i64) -> Option<String> {
        let live = self.live.as_ref()?;
        if !live.is_live_or_weekend() {
            return None;
        }
        let last = self.chart.bars.last()?;
        let ctx = self.bar_context();
        bar_countdown_session(&self.chart.bars, last.time, &ctx, now_secs)
    }

    /// `true`, wenn diese Zelle im letzten Bild tatsächlich einen sichtbaren
    /// Kerzen-Countdown gezeichnet hat (also nicht durch Fadenkreuz-Überlappung
    /// oder fehlende Breite ausgeblendet wurde) und die Kerze noch läuft.
    pub fn has_visible_countdown(&self, now_secs: i64) -> bool {
        if !self.last_countdown_drawn || self.bar_size_effective().is_dated() {
            return false;
        }
        let Some(cd) = self.countdown_at(now_secs) else {
            return false;
        };
        let Some(last) = self.chart.bars.last() else {
            return false;
        };
        let Some(view) = self.nav.view() else {
            return false;
        };
        let ph = i64::from(view.plot.height);
        let box_h = (self.axes.metrics.line_height * view.scale).ceil().max(1.0) as i64;
        if ph < 2 * box_h || !(0..ph).contains(&view.local_row(last.close)) {
            return false;
        }
        if let Some(inner_w) = self.last_axis_inner_w {
            let need = i64::from(self.axes.metrics.box_width(&cd, view.scale));
            if need > inner_w {
                return false;
            }
        }
        true
    }

    /// Ort der Kerze unter dem Mauszeiger (für das synchronisierte
    /// Fadenkreuz in anderen Rasterzellen); bei Tages- und Wochenkerzen mit
    /// ihrem Handelstag, damit andere Zeitzonen denselben Tag treffen.
    pub fn sync_time_at(&self, cell: PlotRect, scale: f64) -> Option<SyncPoint> {
        let cursor = self.cursor(cell, scale)?;
        let view = self.nav.view()?;
        let layout = self.layout(cell, scale);
        let (_, last, _) = self.key_at(&layout, view, Some(cursor))?;
        self.chart
            .bars
            .get(last)
            .map(|b| SyncPoint::of_bar(b.time, self.bar_size_effective(), &self.chart.time_zone))
    }

    /// Fadenkreuz der aktuellen Ansicht am aktuellen Mausort.
    #[cfg(test)]
    pub fn cross_key(&self, cell: PlotRect, scale: f64) -> CrossKey {
        self.cross_key_with_sync(cell, scale, None)
    }

    /// Fadenkreuz der aktuellen Ansicht am Mausort oder (ohne eigenen Zeiger)
    /// an einer synchronisierten Zeit `sync_time`.
    pub fn cross_key_with_sync(
        &self,
        cell: PlotRect,
        scale: f64,
        sync_time: Option<SyncPoint>,
    ) -> CrossKey {
        let view = self.nav.view()?;
        let layout = self.layout(cell, scale);
        let cursor = self.cursor(cell, scale);
        if let Some(key) = self.key_at(&layout, view, cursor) {
            return Some(key);
        }
        if cursor.is_none()
            && self.fits(cell, scale)
            && let Some(time) = sync_time
            && let Some(col) = sync_column_at(&self.chart.bars, &self.bar_context(), view, time)
        {
            return Some((col.first, col.last, i64::MIN));
        }
        None
    }

    /// Fadenkreuz in der Kerzenfläche, sonst in einer Unterfläche der
    /// Indikatoren (Zeile dann in Koordinaten der Zelle, unter der
    /// Kerzenfläche, also nie gleich einer Zeile darin).
    fn key_at(
        &self,
        layout: &ChartLayout,
        view: &Viewport,
        cursor: Option<(f64, f64)>,
    ) -> CrossKey {
        if let Some(key) = crosshair::cross_key(&self.chart.bars, view, cursor) {
            return Some(key);
        }
        let (x, y) = cursor?;
        let plot_end = i64::from(layout.plot.y0) + i64::from(layout.plot.height);
        let row = (y.is_finite() && y.abs() < 1e9).then(|| y.floor() as i64)?;
        if layout.panes == 0 || row <= plot_end || row >= layout.time_top() {
            return None;
        }
        let (first, last) = crosshair::hit_range(&self.chart.bars, view, x)?;
        Some((first, last, row))
    }

    /// Eingabe in Koordinaten der Zelle. Erst die Ansicht auf die aktuelle
    /// Größe bringen: Die Eingabe soll auf die Fläche wirken, die der
    /// Nutzer gerade sieht. Bei leerer Fläche wirken nur Loslassen,
    /// Verlassen und Betreten. `true`, wenn sich die Ansicht änderte.
    pub fn input(&mut self, input: Input, cell: PlotRect, scale: f64) -> bool {
        let plot = self.plot(cell, scale);
        let (nav, fit) = self.nav_fit();
        match plot {
            Some(plot) => {
                nav.layout(fit, plot, scale);
            }
            None if !matches!(
                input,
                Input::Release | Input::CursorLeft | Input::CursorEntered
            ) =>
            {
                return false;
            }
            None => {}
        }
        let changed = nav.input(fit, input);
        if changed {
            self.relayout(cell, scale);
        }
        changed
    }

    /// Achsen nach neuen Daten, Tick oder Zeitzone. Die Schriftmaße bleiben
    /// (Codex und Gemini S5 R1). `true`, wenn sich die Mindestgröße
    /// änderte; das Fenster führt dann seine nach.
    pub fn data_changed(&mut self, change: Change) -> bool {
        self.series_cache.invalidate();
        let before = (self.axes.min_window, self.axes.min_cell);
        // Werte bis null (Formel): zurück auf die lineare Skala.
        let below = match change {
            Change::Full => !self.positive(),
            Change::LastBar | Change::Appended => {
                self.chart.bars.last().is_some_and(|b| b.low <= 0.0)
            }
        };
        if below && self.nav.log_scale() {
            let (nav, fit) = self.nav_fit();
            nav.set_log_scale(fit, false);
        }
        self.axes.update(&self.chart, change);
        // Indikatoren: bei der laufenden oder einer neuen Kerze nur die
        // letzten Werte; ein anderes Instrument oder eine andere
        // Kerzengröße ändert die Sitzungsgrenze für VWAP.
        let rule = self.chart.session_rule();
        if *self.indicators.rule() != rule {
            self.indicators = IndicatorSet::new(&self.indicators.list(), rule);
            self.indicators.update(&self.chart.bars, Change::Full);
        } else {
            self.indicators.update(&self.chart.bars, change);
        }
        // Heikin-Ashi ebenso; die Ansicht wurde an die echten Kerzen
        // angepasst und passt sich jetzt an die gezeichneten an.
        if self.style == ChartStyle::HeikinAshi {
            update_heikin_ashi(&mut self.heikin_ashi, &self.chart.bars, change);
            let (nav, fit) = self.nav_fit();
            nav.bars_changed(fit);
        }
        (self.axes.min_window, self.axes.min_cell) != before
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße; die Maus und die
    /// Skalenwahl (`Log`) bleiben erhalten. `true`, wenn gewechselt wurde.
    pub fn switch(&mut self, wish: Wish) -> bool {
        let formula = self.formula.is_some();
        let chart = match wish {
            Wish::Formula(text) => self.start_formula(&text),
            Wish::BarSize(size) if formula => {
                self.formula.as_mut().and_then(|f| f.switch_size(size))
            }
            Wish::Symbol(symbol) if formula => {
                self.start_live(InstrumentSpec::parse(&symbol, None), None)
            }
            Wish::Listed { symbol, exchange } if formula => {
                self.start_live(InstrumentSpec::parse(&symbol, exchange.as_deref()), None)
            }
            _ if formula => None,
            wish => self.live.as_mut().and_then(|l| l.switch(wish)),
        };
        let Some(chart) = chart else {
            return false;
        };
        self.reset_after_switch(chart);
        true
    }

    /// Ersetzt den Chart durch die Formel `text` mit derselben
    /// Kerzengröße; die Worker der Teile legt [`Self::starter`] an. `None`,
    /// wenn sie schon gezeigt wird oder nicht startet.
    fn start_formula(&mut self, text: &str) -> Option<Chart> {
        let starter = self.starter.clone()?;
        let formula = kw_core::Formula::parse(text).ok()?;
        if self
            .formula
            .as_ref()
            .is_some_and(|f| f.formula().text() == formula.text())
        {
            return None;
        }
        let bar_size = self.bar_size()?;
        let extended_hours = self
            .live
            .as_ref()
            .map_or_else(|| self.formula_extended_hours(), Live::extended_hours);
        // Bis die Formel geladen hat, gilt der zuletzt bestätigte Chart
        // (ein Tippfehler in einem Ticker ersetzt ihn nicht).
        let kept = self.kept().cloned();
        let continuous = self.saved_continuous();
        let chart = match FormulaChart::start(formula, bar_size, extended_hours, &starter) {
            Ok(f) => {
                let f = f.with_kept(kept).with_kept_continuous(continuous);
                let chart = f.empty_chart();
                self.drop_charts();
                self.formula = Some(f);
                chart
            }
            Err(e) => {
                log::error!("Formel nicht gestartet: {e}");
                return None;
            }
        };
        Some(chart)
    }

    /// Vor-/Nachbörse der Formel (für den Weg zur nächsten).
    fn formula_extended_hours(&self) -> bool {
        self.formula
            .as_ref()
            .is_some_and(FormulaChart::extended_hours)
    }

    /// Von einer Formel zurück zu einem Symbol: neuer Live-Chart mit
    /// eigenem Worker und neuer Nummer der Zelle, damit späte Ereignisse
    /// der Teile ihn nicht erreichen.
    fn start_live(&mut self, spec: InstrumentSpec, month: Option<String>) -> Option<Chart> {
        let starter = self.starter.clone()?;
        let bar_size = self.bar_size()?;
        let extended_hours = self.formula_extended_hours();
        let symbol = crate::live::spec_symbol(&spec);
        let mut live = Live::new(&symbol, bar_size, None)
            .with_request(spec.clone(), month.clone())
            .with_extended_hours(extended_hours)
            .with_kept(self.kept().cloned())
            .with_kept_continuous(self.saved_continuous());
        let request = kw_ib::worker::LiveRequest {
            spec,
            month,
            bar_size,
            extended_hours,
            continuous: live.continuous(),
        };
        let (id, worker) = match starter(request) {
            Ok(started) => started,
            Err(e) => {
                log::error!("Chart nicht gestartet: {e}");
                return None;
            }
        };
        live.set_worker(worker);
        let chart = live.empty_chart();
        self.drop_charts();
        self.id = id;
        self.live = Some(live);
        Some(chart)
    }

    /// Nimmt Live-Chart und Formel heraus und hält ihre Worker an (vor
    /// einem Wechsel der Art).
    fn drop_charts(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.stop();
        }
        if let Some(mut f) = self.formula.take() {
            f.stop();
        }
    }

    /// Hält die Worker der Zelle an; der Chart bleibt für `zuletzt.txt`.
    pub fn halt(&mut self) {
        if let Some(live) = self.live.as_mut() {
            live.stop();
        }
        if let Some(f) = self.formula.as_mut() {
            f.stop();
        }
    }

    /// Wechselt auf eine volle Instrument-Anfrage samt Kontraktmonat und behält
    /// die eigene Kerzengröße (für Symbol-Sync im Raster).
    pub fn switch_to_spec(&mut self, spec: InstrumentSpec, month: Option<String>) -> bool {
        let chart = match self.formula {
            Some(_) => self.start_live(spec, month),
            None => self
                .live
                .as_mut()
                .and_then(|l| l.switch_to_spec(spec, month)),
        };
        let Some(chart) = chart else {
            return false;
        };
        self.reset_after_switch(chart);
        true
    }

    /// Schaltet die fortlaufende Futures-Reihe um; `true`, wenn der Chart
    /// neu lädt ([`Live::set_continuous`]).
    pub fn set_continuous(&mut self, on: bool) -> bool {
        let Some(chart) = self.live.as_mut().and_then(|l| l.set_continuous(on)) else {
            return false;
        };
        self.reset_after_switch(chart);
        true
    }

    /// Schalter „fortl.“ der Kopfleiste für diese Zelle
    /// ([`Live::continuous_toggle`]).
    pub fn continuous_toggle(&self) -> Option<bool> {
        self.live.as_ref()?.continuous_toggle()
    }

    /// Die Zelle fragt die fortlaufende Reihe an (für `zuletzt.txt`).
    pub fn continuous(&self) -> bool {
        self.live.as_ref().is_some_and(Live::continuous)
    }

    /// Ob der gespeicherte Chart der Zelle fortlaufend ist
    /// ([`Live::saved_continuous`]).
    pub fn saved_continuous(&self) -> bool {
        match self.formula.as_ref() {
            Some(f) => f.saved_continuous(),
            None => self.live.as_ref().is_some_and(Live::saved_continuous),
        }
    }

    /// Schaltet Vor-/Nachbörse (`ETH`) um; `true`, wenn der Chart neu lädt.
    pub fn set_extended_hours(&mut self, on: bool) -> bool {
        let chart = match self.formula.as_mut() {
            Some(f) => f.set_extended_hours(on),
            None => self.live.as_mut().and_then(|l| l.set_extended_hours(on)),
        };
        let Some(chart) = chart else {
            return false;
        };
        self.reset_after_switch(chart);
        true
    }

    fn reset_after_switch(&mut self, chart: Chart) {
        let cursor = self.nav.cursor();
        let log = self.nav.log_scale();
        self.chart = chart;
        self.nav = Navigator::with_pointer(self.chart.min_tick, input::pointer());
        self.nav.set_log_scale(&self.chart.bars, log);
        if let Some((x, y)) = cursor {
            self.nav
                .input(&self.chart.bars, Input::CursorMoved { x, y });
        }
        self.drawn_cross = None;
        self.data_changed(Change::Full);
    }

    /// Ereignis des Workers `id`: ein Teil der Formel oder der Live-Chart.
    pub fn event_from(&mut self, id: u64, event: LiveEvent) -> Changed {
        let Some(f) = self.formula.as_mut() else {
            return self.live_event(event);
        };
        let applied = f.apply(id, event, &mut self.chart, &mut self.nav);
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            title: applied.title,
            frame: applied.frame,
            kept: applied.kept,
        }
    }

    /// Ereignis des Workers.
    pub fn live_event(&mut self, event: LiveEvent) -> Changed {
        let Some(live) = self.live.as_mut() else {
            return Changed::default();
        };
        let applied = live.apply(event, &mut self.chart, &mut self.nav);
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            title: applied.title,
            frame: applied.frame,
            kept: applied.kept,
        }
    }

    /// Beschreibung für den Wochenend-Worker (Hyperliquid).
    pub fn chart_watch(&self) -> Option<ChartWatch> {
        self.live.as_ref()?.chart_watch(self.id)
    }

    /// Ereignis des Wochenend-Workers.
    pub fn weekend_event(&mut self, event: WeekendEvent) -> Changed {
        let Some(live) = self.live.as_mut() else {
            return Changed::default();
        };
        let applied = live.apply_weekend(event, &mut self.chart, &mut self.nav);
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            title: applied.title,
            frame: applied.frame,
            kept: applied.kept,
        }
    }

    /// Entfernt eine aktive Wochenendüberlagerung sofort.
    pub fn clear_weekend(&mut self) -> Changed {
        let Some(live) = self.live.as_mut() else {
            return Changed::default();
        };
        let applied = live.clear_weekend(&mut self.chart, &mut self.nav);
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            title: applied.title,
            frame: applied.frame,
            kept: applied.kept,
        }
    }

    /// Anfrage nach älteren Kerzen, wenn die Ansicht nah am Anfang ist.
    pub fn older_requests(&mut self) -> Vec<OlderRequest> {
        let near = self.nav.near_start(&self.chart.bars);
        if let Some(f) = self.formula.as_mut() {
            return f.older_requests(near, &self.chart);
        }
        let id = self.id;
        self.live
            .as_mut()
            .and_then(|l| l.older_request(id, near))
            .into_iter()
            .collect()
    }

    /// Der Chart, der zuletzt geladen hat (Formel oder Symbol).
    pub fn kept(&self) -> Option<&ChartSpec> {
        match (self.formula.as_ref(), self.live.as_ref()) {
            (Some(f), _) => f.kept(),
            (None, Some(live)) => live.kept(),
            (None, None) => None,
        }
    }

    /// Was die Zelle gerade zeigen soll; `None` ohne Live-Chart.
    pub fn chart_spec(&self) -> Option<ChartSpec> {
        match (self.formula.as_ref(), self.live.as_ref()) {
            (Some(f), _) => Some(f.chart_spec()),
            (None, Some(live)) => Some(live.chart_spec()),
            (None, None) => None,
        }
    }

    /// `true`, wenn Ereignisse des Workers `id` in diese Zelle gehören.
    pub fn owns(&self, id: u64) -> bool {
        self.id == id || self.formula.as_ref().is_some_and(|f| f.owns(id))
    }

    /// Zahl der Reihen, die die Zelle bei IB abonniert (eine Formel eine je
    /// Ticker).
    pub fn streams(&self) -> usize {
        self.formula.as_ref().map_or(1, |f| f.part_keys().len())
    }

    /// Ältere Kerzen in den Chart.
    pub fn older(&mut self, answer: OlderBars) -> Changed {
        let applied = if let Some(f) = self.formula.as_mut() {
            f.older(answer, &mut self.chart, &mut self.nav)
        } else if let Some(live) = self.live.as_mut() {
            live.older(answer, &mut self.chart, &mut self.nav)
        } else {
            return Changed::default();
        };
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            frame: applied.frame,
            ..Changed::default()
        }
    }

    /// Szene der Zelle in ihren eigenen Koordinaten und das Fadenkreuz darin
    /// (Kurzform für Tests ohne Zusatzoptionen).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn scene(
        &mut self,
        cell: PlotRect,
        scale: f64,
        status: Option<&str>,
        lines: &[PriceLine],
        name: Option<&str>,
        drawings: Option<&DrawingLayer<'_>>,
        auto_hover: bool,
    ) -> (Scene, CrossKey) {
        let extra = Extras {
            status: status.map(str::to_owned),
            lines: lines.to_vec(),
            name: name.map(str::to_owned),
            auto_hover,
            ..Extras::default()
        };
        self.scene_with(cell, scale, &extra, drawings)
    }

    /// Szene der Zelle in ihren eigenen Koordinaten mit allen Optionen aus
    /// [`Extras`].
    pub fn scene_with(
        &mut self,
        cell: PlotRect,
        scale: f64,
        extra: &Extras,
        drawings: Option<&DrawingLayer<'_>>,
    ) -> (Scene, CrossKey) {
        let layout = self.layout(cell, scale);
        // Leere Fläche: Ansicht nicht an eine Fläche der Breite 0
        // anpassen, sonst stünde sie danach woanders (Codex S4 R1).
        if !layout.plot.is_drawable() {
            self.targets.clear();
            self.last_countdown_drawn = false;
            self.last_axis_inner_w = Some(0);
            return (Scene::default(), None);
        }
        // Erst die Ansicht: Ein Skalierungswechsel rechnet die Maus dort um
        // (Codex Raster R1).
        let (nav, fit) = self.nav_fit();
        let view = nav.layout(fit, layout.plot, scale);
        let cursor = self.cursor(cell, scale);
        let auto_button = self.nav.manual_price().then_some(if extra.auto_hover {
            AutoButton::Hovered
        } else {
            AutoButton::Shown
        });
        let log_button = extra.show_log.then_some(LogButton {
            active: self.nav.log_scale(),
            hovered: extra.log_hover,
        });
        // Nur aus einer Kerze des aktuellen Kontrakts, nicht aus Historie
        // (Codex R3).
        let last_price = (extra.show_last_price
            && !self.chart.bars.is_empty()
            && self.live.as_ref().is_none_or(Live::own_last))
        .then_some(LastPrice {
            premarket: self.live.as_ref().and_then(Live::premarket),
            countdown: extra.countdown.as_deref(),
        });
        let jump_latest = (extra.show_jump
            && !self.chart.bars.is_empty()
            && !self.nav.is_at_latest(&self.chart.bars))
        .then_some(if extra.jump_hover {
            JumpButton::Hovered
        } else {
            JumpButton::Shown
        });
        let sync_col = if cursor.is_none() && self.fits(cell, scale) {
            let ctx = self.bar_context();
            extra
                .sync_time
                .and_then(|t| sync_column_at(&self.chart.bars, &ctx, &view, t))
        } else {
            None
        };
        let layer = StudyLayer {
            outputs: self.indicators.outputs(),
        };
        let session_breaks: &[i64] = if extra.show_session_breaks {
            &self.axes.session_breaks
        } else {
            &[]
        };
        let mut cache = std::mem::take(&mut self.series_cache);
        let decor = Decor {
            studies: Some(&layer),
            status: extra.status.as_deref(),
            gaps: self.live.as_ref().map_or(&[], |l| l.gaps()),
            session_breaks,
            weekend_from: self.weekend_from(),
            top: 0,
            lines: &extra.lines,
            name: extra.name.as_deref(),
            drawings,
            auto_button,
            log_button,
            last_price,
            show_grid: extra.show_grid,
            extended_hours: extra.extended_hours,
            jump_latest,
            sync_column: sync_col,
            options: extra.options.as_ref(),
            rolls: self.live.as_ref().map_or(&[], Live::rolls),
            year_opens: self.year_open_pieces(),
            ..self.axes.decor()
        };
        let look = SeriesLook {
            style: self.style,
            heikin_ashi: &self.heikin_ashi,
        };
        let scene = chart_scene_cached(
            &self.chart.bars,
            look,
            &view,
            &layout,
            decor,
            cursor,
            &mut cache,
        );
        self.series_cache = cache;
        let cross = self
            .key_at(&layout, &view, cursor)
            .or_else(|| sync_col.map(|c| (c.first, c.last, i64::MIN)));
        self.targets.clone_from(&scene.targets);
        let axis_w = i64::from(layout.width) - i64::from(layout.plot.width) - 1;
        self.last_axis_inner_w = Some((axis_w - 2 * i64::from(layout.pad_x)).max(0));
        self.last_countdown_drawn = extra.countdown.as_deref().is_some_and(|cd| {
            scene
                .labels
                .iter()
                .any(|l| l.style == TextStyle::OnLine && l.text == cd)
        });
        (scene, cross)
    }
}

/// Besitzende Zeichen-Daten einer Zelle für [`compose`].
#[derive(Debug, Clone, Default)]
pub struct PaneDrawings {
    pub bar_seconds: i64,
    pub weekend: Option<(i64, i64)>,
    pub drawings: Vec<Drawing>,
    pub draft: Option<Drawing>,
    pub selected: Option<u64>,
    pub hovered: Option<u64>,
    pub measure: Option<MeasureOverlay>,
    pub magnet_snap: Option<DrawAnchor>,
    pub hidden: bool,
}

impl PaneDrawings {
    pub fn as_layer(&self) -> DrawingLayer<'_> {
        DrawingLayer {
            bar_seconds: self.bar_seconds,
            weekend: self.weekend,
            drawings: &self.drawings,
            draft: self.draft.as_ref(),
            selected: self.selected,
            hovered: self.hovered,
            measure: self.measure,
            magnet_snap: self.magnet_snap,
            hidden: self.hidden,
        }
    }
}

/// Was eine Zelle außer ihrem Chart zeigt.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    /// Oben in der Fläche: Zustand der Verbindung oder Hinweis des aktiven
    /// Zeichentools.
    pub status: Option<String>,
    /// Positionen aus IB.
    pub lines: Vec<PriceLine>,
    /// Name des Charts links oben (z. B. `SPY · 5m`).
    pub name: Option<String>,
    /// Zeichnungen, Entwurf und Messung dieser Zelle.
    pub drawings: Option<PaneDrawings>,
    /// Maus steht über der Schaltfläche „Auto“ dieser Zelle.
    pub auto_hover: bool,
    /// Schaltfläche „Log“ in der Ecke unter der Preisachse zeigen.
    pub show_log: bool,
    /// Maus steht über der Schaltfläche „Log“ dieser Zelle.
    pub log_hover: bool,
    /// Dezente Gitterlinien im Hintergrund zeigen.
    pub show_grid: bool,
    /// Dezente senkrechte Sitzungsgrenzen im Intraday-Chart zeigen.
    pub show_session_breaks: bool,
    /// Vor-/Nachbörsenkerzen dezent tönen (nur Intraday-Aktien mit ETH).
    pub extended_hours: bool,
    /// Live-Preislinie und Preis-Badge auf der Preisachse zeigen.
    pub show_last_price: bool,
    /// Restzeit der laufenden Kerze unter dem Preis-Badge.
    pub countdown: Option<String>,
    /// Schaltfläche „»“ zum Zurückspringen anzeigen, wenn nach links gescrollt.
    pub show_jump: bool,
    /// Maus steht über der Schaltfläche „»“ dieser Zelle.
    pub jump_hover: bool,
    /// Synchronisierte Zeit eines Fadenkreuzes aus einer anderen Rasterzelle.
    pub sync_time: Option<SyncPoint>,
    /// Verfallsmarken und Auszahlungsprofil der Optionen dieses Charts.
    pub options: Option<OptionDecor>,
}

/// Szene aller Zellen eines Fensters: jede in ihren Koordinaten gezeichnet
/// und an ihre Stelle verschoben, darüber bei mehr als einer Zelle
/// Trennlinien und der Rahmen der aktiven ([`raster::raster_scene`]).
/// Dazu je Zelle das gezeichnete Fadenkreuz.
pub fn compose(
    panes: &mut [Pane],
    cells: &[PlotRect],
    area: PlotRect,
    active: usize,
    scale: f64,
    extras: &[Extras],
) -> (Scene, Vec<CrossKey>) {
    let mut scene = Scene::default();
    let mut crosses = Vec::with_capacity(cells.len());
    for ((pane, cell), extra) in panes.iter_mut().zip(cells).zip(extras) {
        let layer = extra.drawings.as_ref().map(PaneDrawings::as_layer);
        let (mut part, cross) = pane.scene_with(*cell, scale, extra, layer.as_ref());
        part.translate(cell.x0, cell.y0);
        // Nichts malt in die Nachbarzellen (Codex Raster R1).
        if cells.len() > 1 {
            part.clip_to(*cell);
        }
        scene.append(part);
        crosses.push(cross);
    }
    if cells.len() > 1 {
        raster::raster_scene(area, cells, active, raster::separator_px(scale), &mut scene);
    }
    (scene, crosses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cursor_positions_move_into_the_cell() {
        let cell = PlotRect {
            x0: 300,
            y0: 200,
            width: 300,
            height: 200,
        };
        assert_eq!(
            local(Input::CursorMoved { x: 310.5, y: 250.0 }, cell),
            Input::CursorMoved { x: 10.5, y: 50.0 }
        );
        assert_eq!(local(Input::Press, cell), Input::Press);
        assert_eq!(
            local(Input::Lines { x: 1.0, y: -2.0 }, cell),
            Input::Lines { x: 1.0, y: -2.0 }
        );
        assert_eq!(local_point((300.0, 200.0), cell), (0.0, 0.0));
    }

    /// Erfundene Reihe: `n` Kerzen um 200, ab `drop` um 100.
    fn dropping_chart(n: usize, drop: usize) -> Chart {
        let bars: Vec<kw_core::Bar> = (0..n)
            .map(|i| {
                let p = if i < drop { 200.0 } else { 100.0 };
                kw_core::Bar {
                    time: 1_700_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 0.5,
                    low: p - 0.5,
                    close: p + if i % 2 == 0 { 0.25 } else { -0.25 },
                    volume: 10.0,
                }
            })
            .collect();
        Chart {
            title: "kerzen-watch – DEMO 5m".into(),
            bars,
            min_tick: 0.01,
            time_zone: jiff::tz::TimeZone::UTC,
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        }
    }

    /// Das Referenzbild entsteht mit leerem Speicher. Vor und nach Änderungen
    /// prüfen, damit auch die erste Darstellung nach einem Wechsel stimmt.
    fn compare_fresh(pane: &mut Pane, cell: PlotRect, extra: &Extras) -> Scene {
        let frame = pane.scene_with(cell, 1.0, extra, None);
        let cache = std::mem::take(&mut pane.series_cache);
        assert_eq!(frame, pane.scene_with(cell, 1.0, extra, None));
        pane.series_cache = cache;
        frame.0
    }

    #[test]
    fn dense_crosshair_matches_fresh_scene_through_style_and_view_changes() {
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let mut p = Pane::new(1, dropping_chart(6000, 3300), None, kw_render::metrics());
        let mut extra = Extras {
            show_grid: true,
            show_last_price: true,
            ..Default::default()
        };
        compare_fresh(&mut p, cell, &extra);
        p.input(Input::Pinch(-10.0), cell, 1.0);
        for style in ChartStyle::ALL {
            p.set_chart_style(style);
            for indicators in [
                vec![Indicator::Volume, Indicator::Sma(20)],
                vec![Indicator::Sma(20)],
            ] {
                p.set_indicators(&indicators);
                for x in [80., 125., 385.] {
                    p.input(Input::CursorMoved { x, y: 170. }, cell, 1.0);
                    extra.show_grid = !extra.show_grid;
                    extra.countdown = Some(format!("0:{:02}", x as u32 % 60));
                    let scene = compare_fresh(&mut p, cell, &extra);
                    assert_eq!(
                        scene
                            .fills
                            .iter()
                            .any(|f| matches!(f.ink, kw_core::Ink::Volume(_))),
                        indicators.contains(&Indicator::Volume)
                    );
                }
            }
        }
        p.set_log_scale(cell, 1.0, true);
        compare_fresh(&mut p, cell, &extra);
        compare_fresh(&mut p, cell, &extra);
        assert!(p.input(Input::Pixels { x: 7., y: 0. }, cell, 1.0));
        compare_fresh(&mut p, cell, &extra);
        compare_fresh(
            &mut p,
            PlotRect {
                width: 1050,
                ..cell
            },
            &extra,
        );
    }

    #[test]
    fn dense_scene_tracks_live_changes_and_disconnects() {
        use kw_ib::live::Status;
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let live = Live::new("DEMO", BarSize::M5, None);
        let mut p = Pane::new(1, live.empty_chart(), Some(live), kw_render::metrics());
        let mut bars = dropping_chart(6000, 3000).bars;
        let span = kw_core::Span {
            from: bars[0].time,
            to: bars.last().unwrap().time + 300,
        };
        p.live_event(LiveEvent::Snapshot {
            session: 1,
            span,
            bars: bars.clone(),
            rejected: 0,
            epoch: 0,
        });
        p.input(Input::Pinch(-10.0), cell, 1.0);
        let mut extra = Extras::default();
        compare_fresh(&mut p, cell, &extra);
        let original = compare_fresh(&mut p, cell, &extra);
        // Nur das Volumen ändert sich, der sichtbare Bereich bleibt gleich.
        let mut bar = *bars.last().unwrap();
        bar.volume *= 10.;
        p.live_event(LiveEvent::Update { session: 1, bar });
        let tick = compare_fresh(&mut p, cell, &extra);
        assert_ne!(original.fills, tick.fills);
        p.live_event(LiveEvent::Status(Status::Disconnected { retry_in: 3 }));
        extra.status = p.overlay_text();
        let disconnected = compare_fresh(&mut p, cell, &extra);
        assert!(
            disconnected
                .labels
                .iter()
                .any(|l| l.text.contains("IBKR offline"))
        );
        bars[1000].volume = 99.;
        p.live_event(LiveEvent::Snapshot {
            session: 2,
            span,
            bars,
            rejected: 0,
            epoch: 1,
        });
        extra.status = None;
        let reloaded = compare_fresh(&mut p, cell, &extra);
        assert_ne!(tick.fills, reloaded.fills);
        bar.time += 300;
        p.live_event(LiveEvent::Update { session: 2, bar });
        compare_fresh(&mut p, cell, &extra);
        assert_eq!(p.chart.bars.len(), 6001);
        p.live_event(LiveEvent::Status(Status::NoData));
        assert!(compare_fresh(&mut p, cell, &extra).rects.is_empty());
    }

    #[test]
    fn heikin_ashi_is_drawn_fitted_and_follows_new_bars() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        // Erste gezeichnete Kerze der Startansicht (hängt nur von der Länge ab).
        let n = 300;
        let mut probe = Pane::new(1, dropping_chart(n, 0), None, metrics);
        let first = probe.view(cell, 1.0).unwrap().drawn_range(n).start;
        assert!(first > 10);
        // Der Sturz liegt drei Kerzen vor dem Bild: Heikin-Ashi-Open der
        // ersten gezeichneten Kerze ist 100 + 100/8 = 112,5, weit über
        // jedem echten High im Bild (100,5).
        let mut pane = Pane::new(1, dropping_chart(n, first - 3), None, metrics);
        let real = pane.view(cell, 1.0).unwrap();
        assert!(real.price_hi < 101.0, "{}", real.price_hi);
        assert!(pane.set_chart_style(ChartStyle::HeikinAshi));
        assert!(!pane.set_chart_style(ChartStyle::HeikinAshi));
        let view = pane.view(cell, 1.0).unwrap();
        assert_eq!(view.drawn_range(n), real.drawn_range(n), "Lage bleibt");
        assert!(view.price_hi >= 112.5, "{}", view.price_hi);
        let (scene, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        let ha = heikin_ashi(&pane.chart.bars);
        assert_eq!(scene.rects, kw_core::geometry::rects(&ha, &view));
        // Eine neue und eine geänderte letzte Kerze: nachgeführt wie die
        // Indikatoren.
        let mut next = *pane.chart.bars.last().unwrap();
        next.time += 300;
        next.close = 101.0;
        next.high = 101.0;
        pane.chart.bars.push(next);
        pane.data_changed(Change::Appended);
        assert_eq!(pane.heikin_ashi, heikin_ashi(&pane.chart.bars));
        pane.chart.bars.last_mut().unwrap().close = 99.75;
        pane.data_changed(Change::LastBar);
        assert_eq!(pane.heikin_ashi, heikin_ashi(&pane.chart.bars));
        // Zurück zu Kerzen: Preisskala wieder an den echten Kerzen.
        assert!(pane.set_chart_style(ChartStyle::Candles));
        assert!(pane.heikin_ashi.is_empty());
        let back = pane.view(cell, 1.0).unwrap();
        assert!(back.price_hi < 102.0, "{}", back.price_hi);
    }

    #[test]
    fn line_and_bars_draw_without_bodies_and_keep_the_real_crosshair_values() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let mut pane = Pane::new(1, Chart::synthetic(), None, metrics);
        let view = pane.view(cell, 1.0).unwrap();
        let x = view.column_of(view.drawn_range(pane.chart.bars.len()).end - 5) as f64 + 0.5;
        pane.input(Input::CursorMoved { x, y: 200.0 }, cell, 1.0);
        let (candles, cross) = pane.scene(cell, 1.0, None, &[], None, None, false);
        for style in [ChartStyle::Bars, ChartStyle::Line, ChartStyle::Area] {
            pane.set_chart_style(style);
            let (scene, c) = pane.scene(cell, 1.0, None, &[], None, None, false);
            assert_eq!(c, cross, "{style:?}");
            assert_eq!(scene.labels, candles.labels, "{style:?}");
            assert!(scene.rects.iter().all(|r| r.part != kw_core::Part::Body));
            let lines = scene
                .strokes
                .iter()
                .filter(|k| k.ink == kw_core::Ink::SeriesLine)
                .count();
            assert_eq!(lines > 0, style != ChartStyle::Bars, "{style:?}");
        }
    }

    #[test]
    fn price_axis_drag_hides_crosshair_and_shows_auto_button_until_reset() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let mut pane = Pane::new(1, Chart::synthetic(), None, metrics);
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let layout = pane.layout(cell, 1.0);
        let axis_x = f64::from(layout.plot.width) + 12.0;
        let (scene0, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert!(scene0.labels.iter().all(|l| l.text != "Auto"));

        // Auf der Preisachse drücken und nach unten ziehen (auch leicht links in die Fläche).
        assert!(!pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 200.0
            },
            cell,
            1.0
        ));
        assert!(!pane.input(Input::Press, cell, 1.0));
        assert!(pane.input(
            Input::CursorMoved {
                x: f64::from(layout.plot.width) - 20.0,
                y: 350.0,
            },
            cell,
            1.0
        ));
        assert!(pane.nav.manual_price());
        assert!(pane.nav.is_price_dragging());
        // Während des Ziehens an der Preisachse kein Fadenkreuz.
        assert_eq!(pane.cursor(cell, 1.0), None);
        assert!(!pane.input(Input::Release, cell, 1.0));
        assert!(!pane.nav.is_price_dragging());
        assert!(pane.cursor(cell, 1.0).is_some());

        // Im manuellen Modus erscheint die „Auto“-Schaltfläche.
        let (scene1, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert!(scene1.labels.iter().any(|l| l.text == "Auto"));

        // Zurücksetzen stellt die Automatik wieder her und blendet „Auto“ aus.
        assert!(pane.reset_price_scale(cell, 1.0));
        assert!(!pane.nav.manual_price());
        let (scene2, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert!(scene2.labels.iter().all(|l| l.text != "Auto"));
    }

    #[test]
    fn manual_price_zoom_widens_axis_so_labels_and_crosshair_never_clip() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let bars: Vec<kw_core::Bar> = (0..60)
            .map(|i| kw_core::Bar {
                time: 1_700_000_000 + i * 300,
                open: 2.0,
                high: 6.0,
                low: 1.0,
                close: 3.5,
                volume: 0.0,
            })
            .collect();
        let chart = Chart {
            title: "kerzen-watch – LOW 5m".into(),
            bars,
            min_tick: 0.01,
            time_zone: jiff::tz::TimeZone::UTC,
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        };
        let mut pane = Pane::new(1, chart, None, metrics);
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let base_layout = pane.layout(cell, 1.0);
        let axis_x = f64::from(base_layout.plot.width) + 10.0;
        pane.scene(cell, 1.0, None, &[], None, None, false);

        // Weit herauszoomen bis zu negativen Tausender-Preisen (`-1000.00`).
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 100.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Press, cell, 1.0);
        assert!(pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 1500.0,
            },
            cell,
            1.0,
        ));
        pane.input(Input::Release, cell, 1.0);
        let v = pane.nav.view().unwrap();
        assert!(v.price_lo < -500.0, "price_lo = {}", v.price_lo);

        let wide_layout = pane.layout(cell, 1.0);
        assert!(
            wide_layout.plot.width < base_layout.plot.width,
            "Preisachse muss im manuellen Modus breiter werden"
        );
        // Maus in die Fläche für das Fadenkreuz nahe dem unteren Ende (-1000.00).
        pane.input(
            Input::CursorMoved {
                x: 200.0,
                y: f64::from(wide_layout.plot.height) - 5.0,
            },
            cell,
            1.0,
        );
        let (scene, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert!(
            scene.labels.iter().any(|l| l.text.starts_with('-')),
            "erwarte negative Preisbeschriftung"
        );
        for l in &scene.labels {
            let w = metrics.box_width(&l.text, 1.0) as i32;
            let right = l.left + w;
            let clip_right = l.clip.x0 + l.clip.width as i32;
            assert!(
                l.left >= l.clip.x0 && right <= clip_right,
                "Text {:?} ragt über Clip hinaus: {}..{} vs {}..{}",
                l.text,
                l.left,
                right,
                l.clip.x0,
                clip_right
            );
        }

        // Nach dem Zurücksetzen hat die Preisachse wieder ihre Ausgangsbreite.
        assert!(pane.reset_price_scale(cell, 1.0));
        assert_eq!(pane.layout(cell, 1.0), base_layout);
    }

    #[test]
    fn narrow_cell_fits_tracks_widened_manual_axis_so_ohlc_never_clips() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let bars: Vec<kw_core::Bar> = (0..60)
            .map(|i| kw_core::Bar {
                time: 1_700_000_000 + i * 300,
                open: 1.0,
                high: 99_999.0,
                low: 1.0,
                close: 50_000.0,
                volume: 0.0,
            })
            .collect();
        let chart = Chart {
            title: "kerzen-watch – FINE 5m".into(),
            bars,
            min_tick: 1e-8,
            time_zone: jiff::tz::TimeZone::UTC,
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        };
        let mut pane = Pane::new(1, chart, None, metrics);
        pane.raster = true;
        let (min_w, min_h) = pane.axes.min_cell;
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: min_w.ceil() as u32,
            height: min_h.ceil() as u32,
        };
        assert!(pane.fits(cell, 1.0));
        let base_layout = pane.layout(cell, 1.0);
        pane.scene(cell, 1.0, None, &[], None, None, false);

        // Weit herauszoomen: die verbreiterte Preisachse drückt die Fläche
        // unter die Breite der OHLC-Legende → `fits` wird `false` statt zu clippen.
        let axis_x = f64::from(base_layout.plot.width) + 10.0;
        pane.input(Input::CursorMoved { x: axis_x, y: 80.0 }, cell, 1.0);
        pane.input(Input::Press, cell, 1.0);
        assert!(pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 800.0,
            },
            cell,
            1.0,
        ));
        pane.input(Input::Release, cell, 1.0);
        assert!(pane.layout(cell, 1.0).plot.width < base_layout.plot.width);
        assert!(!pane.fits(cell, 1.0));
        pane.input(Input::CursorMoved { x: 60.0, y: 80.0 }, cell, 1.0);
        assert_eq!(pane.cursor(cell, 1.0), None);
        let (scene, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        for l in &scene.labels {
            let w = metrics.box_width(&l.text, 1.0) as i32;
            let right = l.left + w;
            let clip_right = l.clip.x0 + l.clip.width as i32;
            assert!(
                l.left >= l.clip.x0 && right <= clip_right,
                "Text {:?} ragt über Clip hinaus: {}..{} vs {}..{}",
                l.text,
                l.left,
                right,
                l.clip.x0,
                clip_right
            );
        }
    }

    #[test]
    fn manual_price_axis_exceeds_24_char_series_cap_without_clipping() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let bars: Vec<kw_core::Bar> = (0..40)
            .map(|i| kw_core::Bar {
                time: 1_700_000_000 + i * 300,
                open: 1_000_000.0,
                high: 2_000_000.0,
                low: 1_000_000.0,
                close: 1_500_000.0,
                volume: 0.0,
            })
            .collect();
        let chart = Chart {
            title: "kerzen-watch – WIDE16 5m".into(),
            bars,
            min_tick: 1e-16,
            time_zone: jiff::tz::TimeZone::UTC,
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        };
        let mut pane = Pane::new(1, chart, None, metrics);
        assert_eq!(pane.axes.price_chars, MAX_PRICE_CHARS);
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 1400,
            height: 600,
        };
        let base_layout = pane.layout(cell, 1.0);
        pane.scene(cell, 1.0, None, &[], None, None, false);

        // Weit herauszoomen bis zu 27-stelligen Preisen (`-100000000.0000000000000000`).
        let axis_x = f64::from(base_layout.plot.width) + 10.0;
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 100.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Press, cell, 1.0);
        assert!(pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 1500.0,
            },
            cell,
            1.0,
        ));
        pane.input(Input::Release, cell, 1.0);

        let wide_layout = pane.layout(cell, 1.0);
        assert!(
            wide_layout.plot.width < base_layout.plot.width,
            "manuelle Preisachse muss über 24 Zeichen hinaus wachsen"
        );
        assert!(pane.fits(cell, 1.0));
        pane.input(
            Input::CursorMoved {
                x: 300.0,
                y: f64::from(wide_layout.plot.height) - 5.0,
            },
            cell,
            1.0,
        );
        let (scene, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert!(
            scene.labels.iter().any(|l| l.text.len() > MAX_PRICE_CHARS),
            "erwarte Preisbeschriftung mit > 24 Zeichen"
        );
        for l in &scene.labels {
            let w = metrics.box_width(&l.text, 1.0) as i32;
            let right = l.left + w;
            let clip_right = l.clip.x0 + l.clip.width as i32;
            assert!(
                l.left >= l.clip.x0 && right <= clip_right,
                "Text {:?} ragt über Clip hinaus: {}..{} vs {}..{}",
                l.text,
                l.left,
                right,
                l.clip.x0,
                clip_right
            );
        }
    }

    #[test]
    fn pinch_on_price_axis_stays_on_price_axis_even_when_axis_narrows() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let bars: Vec<kw_core::Bar> = (0..100)
            .map(|i| kw_core::Bar {
                time: 1_700_000_000 + i * 300,
                open: 2.0,
                high: 6.0,
                low: 1.0,
                close: 3.5,
                volume: 0.0,
            })
            .collect();
        let chart = Chart {
            title: "kerzen-watch – PINCH 5m".into(),
            bars,
            min_tick: 0.01,
            time_zone: jiff::tz::TimeZone::UTC,
            bar_size: BarSize::M5,
            kind: kw_core::InstrumentKind::Stock,
        };
        let mut pane = Pane::new(1, chart, None, metrics);
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let base_layout = pane.layout(cell, 1.0);
        pane.scene(cell, 1.0, None, &[], None, None, false);

        // Zuerst weit herauszoomen, sodass die Preisachse breiter wird.
        let axis_x = f64::from(base_layout.plot.width) + 10.0;
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 100.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Press, cell, 1.0);
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 1500.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Release, cell, 1.0);

        let wide_pw = pane.layout(cell, 1.0).plot.width;
        assert!(wide_pw < base_layout.plot.width);
        let spacing_before = pane.nav.view().unwrap().spacing;

        // Maus genau 1 px rechts der Trennlinie parken und durch fortlaufenden
        // Pinch wieder hineinzoomen, bis die Preisachse schmaler wird und der
        // Mausort nun links der neuen Trennlinie liegt.
        let edge_x = f64::from(wide_pw) + 1.0;
        pane.input(
            Input::CursorMoved {
                x: edge_x,
                y: 250.0,
            },
            cell,
            1.0,
        );
        for _ in 0..12 {
            assert!(pane.input(Input::Pinch(0.6), cell, 1.0));
        }
        assert!(
            f64::from(pane.layout(cell, 1.0).plot.width) > edge_x,
            "Trennlinie muss am stehenden Zeiger vorbeigezogen sein"
        );
        // Der Kerzenabstand darf während der gesamten Geste nicht verändert worden sein.
        assert_eq!(pane.nav.view().unwrap().spacing, spacing_before);

        // Nach Gestenende prüft der nächste Pinch neu und zoomt nun die Zeitachse.
        pane.nav.end_gesture();
        assert!(pane.input(Input::Pinch(0.6), cell, 1.0));
        assert!(pane.nav.view().unwrap().spacing > spacing_before);
    }

    #[test]
    fn indicators_take_room_below_follow_new_bars_and_can_be_removed() {
        use kw_core::{Indicator, IndicatorSet, TargetTag};
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 1200,
            height: 700,
        };
        let mut pane = Pane::new(1, Chart::synthetic(), None, metrics);
        assert_eq!(pane.indicators.list(), [Indicator::Volume]);
        let plain = pane.layout(cell, 1.0);
        assert_eq!(plain.panes, 0);
        let list = [
            Indicator::Volume,
            Indicator::Sma(20),
            Indicator::Rsi(14),
            Indicator::Atr(14),
            Indicator::Rsi(2),
        ];
        assert!(pane.set_indicators(&list));
        assert!(!pane.set_indicators(&list));
        let l = pane.layout(cell, 1.0);
        assert_eq!(l.panes, 2);
        assert!(l.plot.height < plain.plot.height);
        assert_eq!(l.time_top(), plain.time_top());
        assert!(pane.fits(cell, 1.0));

        // Neue Kerze: nur die letzten Werte, gleich einer vollen Rechnung.
        let mut bar = *pane.chart.bars.last().unwrap();
        bar.time += 60;
        bar.close += 1.0;
        bar.high = bar.high.max(bar.close);
        bar.volume = 1234.0;
        pane.chart.bars.push(bar);
        pane.data_changed(Change::Appended);
        let mut full = IndicatorSet::new(&list, pane.chart.session_rule());
        full.update(&pane.chart.bars, Change::Full);
        let bits = |s: &IndicatorSet| -> Vec<Vec<Vec<u64>>> {
            s.outputs()
                .iter()
                .map(|o| {
                    o.lines
                        .iter()
                        .map(|l| l.iter().map(|v| v.to_bits()).collect())
                        .collect()
                })
                .collect()
        };
        assert_eq!(bits(&pane.indicators), bits(&full));

        // Bild: je Indikator ein ×, das ihn trifft.
        let (scene, _) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert_eq!(scene.targets.len(), list.len());
        let t = scene.targets[1];
        let center = (
            f64::from(t.rect.x0) + f64::from(t.rect.width) / 2.0,
            f64::from(t.rect.y0) + f64::from(t.rect.height) / 2.0,
        );
        assert_eq!(pane.target_at(center), Some(t.tag));
        assert_eq!(pane.target_at((-5.0, -5.0)), None);

        // Fadenkreuz in der Fläche des RSI: Zeile in der Zelle.
        let rsi = l.pane_rect(0).unwrap();
        let y = f64::from(rsi.y0) + 10.5;
        pane.input(Input::CursorMoved { x: 300.5, y }, cell, 1.0);
        let key = pane.cross_key(cell, 1.0).expect("Fadenkreuz");
        assert_eq!(key.2, y.floor() as i64);
        // Im Abstand rechts der letzten Kerze keins, auch nicht gezeichnet
        // (Codex Indikatoren R1).
        let margin_x = f64::from(l.plot.width) - 3.5;
        pane.input(Input::CursorMoved { x: margin_x, y }, cell, 1.0);
        assert_eq!(pane.cross_key(cell, 1.0), None);
        let (scene, cross) = pane.scene(cell, 1.0, None, &[], None, None, false);
        assert_eq!(cross, None);
        let row = y.floor() as i32;
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| o.ink == kw_core::Ink::Crosshair && o.y == row && o.h == 1),
            "keine Linie des Fadenkreuzes in der Unterfläche"
        );
        // Auf der Trennlinie unter der Kerzenfläche keins.
        let line = f64::from(l.plot.y0) + f64::from(l.plot.height);
        pane.input(Input::CursorMoved { x: 300.5, y: line }, cell, 1.0);
        assert_eq!(pane.cross_key(cell, 1.0), None);
        assert!(matches!(t.tag, TargetTag::RemoveIndicator(_)));
    }

    #[test]
    fn the_price_line_waits_for_a_bar_of_the_current_contract() {
        // Codex R3: Endet eine fortlaufende Reihe mit zurückgerechneter
        // Historie, ist ihr letzter Schluss kein Kurs des aktuellen
        // Kontrakts: keine Preislinie, bis seine erste Kerze kommt.
        use kw_core::{Instrument, InstrumentKind, Span};
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 900,
            height: 500,
        };
        let live = Live::new("ES", kw_core::BarSize::M5, None)
            .with_request(InstrumentSpec::parse("ES", None), None)
            .with_continuous(true);
        let chart = live.empty_chart();
        let mut pane = Pane::new(1, chart, Some(live), metrics);
        let own_from = 1_800_000_000;
        let bar = |time, close| Bar {
            time,
            open: 6000.0,
            high: 6010.0,
            low: 5990.0,
            close,
            volume: 1.0,
        };
        pane.live_event(LiveEvent::Instrument(Box::new(Instrument {
            con_id: 7,
            kind: InstrumentKind::Future,
            symbol: "ES".into(),
            local_symbol: "ESH7".into(),
            exchange: "CME".into(),
            primary_exchange: None,
            trading_class: "ES".into(),
            currency: "USD".into(),
            multiplier: Some(50.0),
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            contract_month: Some("202703".into()),
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        })));
        pane.live_event(LiveEvent::Series {
            key: kw_ib::cache::SeriesKey {
                con_id: 7,
                bar_size: kw_core::BarSize::M5,
                hours: kw_ib::cache::SeriesHours::Full,
                continuous: true,
            },
            own_from: Some(own_from),
        });
        pane.live_event(LiveEvent::Snapshot {
            session: 1,
            span: Span {
                from: own_from - 300 * 50,
                to: own_from,
            },
            bars: (1..=50)
                .map(|i| bar(own_from - 300 * i, 6000.0))
                .rev()
                .collect(),
            rejected: 0,
            epoch: 0,
        });
        let extra = Extras {
            show_last_price: true,
            ..Extras::default()
        };
        let has_line = |pane: &mut Pane| {
            let (scene, _) = pane.scene_with(cell, 1.0, &extra, None);
            scene
                .overlays
                .iter()
                .any(|o| matches!(o.ink, kw_core::Ink::LastPrice(_)))
        };
        assert!(!pane.chart.bars.is_empty());
        assert!(!has_line(&mut pane), "nur Historie");
        pane.live_event(LiveEvent::Update {
            session: 1,
            bar: bar(own_from, 6004.0),
        });
        assert!(has_line(&mut pane), "die erste eigene Kerze");
    }

    #[test]
    fn log_scale_jump_to_latest_and_sync_crosshair_work_on_pane() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 900,
            height: 500,
        };
        let mut pane = Pane::new(1, Chart::synthetic(), None, metrics);
        let extra = Extras {
            show_log: true,
            show_grid: true,
            show_last_price: true,
            show_jump: true,
            ..Extras::default()
        };
        let (scene0, _) = pane.scene_with(cell, 1.0, &extra, None);
        assert!(scene0.labels.iter().any(|l| l.text == "Log"));
        assert!(pane.is_at_latest());
        assert!(
            !scene0
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::JumpToLatest)
        );
        // Log einschalten.
        assert!(pane.set_log_scale(cell, 1.0, true));
        assert!(pane.log_scale());
        assert!(pane.nav.view().unwrap().log_scale);
        // Nach links verschieben → Sprung-Button erscheint und bringt zurück.
        assert!(pane.nav.pan_px(&pane.chart.bars, 400.0));
        assert!(!pane.is_at_latest());
        let (scene1, _) = pane.scene_with(cell, 1.0, &extra, None);
        assert!(
            scene1
                .targets
                .iter()
                .any(|t| t.tag == TargetTag::JumpToLatest)
        );
        assert!(pane.jump_to_latest(cell, 1.0));
        assert!(pane.is_at_latest());
        // Synchronisiertes Fadenkreuz ohne eigenen Zeiger liefert sentinel-Key.
        let sync_t = SyncPoint::instant(pane.chart.bars[pane.chart.bars.len() - 10].time);
        let sync_extra = Extras {
            sync_time: Some(sync_t),
            ..extra
        };
        let (scene2, cross) = pane.scene_with(cell, 1.0, &sync_extra, None);
        assert_eq!(cross.map(|(_, _, r)| r), Some(i64::MIN));
        assert_eq!(pane.cross_key_with_sync(cell, 1.0, Some(sync_t)), cross);
        assert!(
            scene2
                .overlays
                .iter()
                .any(|o| o.ink == kw_core::Ink::Crosshair && o.w == 1)
        );
    }

    #[test]
    fn countdown_reserves_axis_width_and_pauses_when_last_close_panned_offscreen() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 900,
            height: 500,
        };
        // Aktie bei 5.00 (nur 4 Preiszeichen) auf 4h (Countdown `H:MM:SS` = 7 Zeichen).
        let bar_t = "2026-12-08T14:30:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_second();
        let bars = vec![kw_core::Bar {
            time: bar_t,
            open: 5.0,
            high: 5.2,
            low: 4.9,
            close: 5.1,
            volume: 100.0,
        }];
        let mut live = Live::new("LOW", BarSize::H4, None);
        let mut chart = Chart {
            title: "kerzen-watch – LOW 4h".into(),
            bars: bars.clone(),
            min_tick: 0.01,
            time_zone: kw_core::tz::exchange_zone("US/Eastern").unwrap(),
            bar_size: BarSize::H4,
            kind: kw_core::InstrumentKind::Stock,
        };
        let mut nav = Navigator::new(0.01);
        live.apply(
            LiveEvent::Instrument(Box::new(kw_core::Instrument {
                con_id: 9,
                kind: kw_core::InstrumentKind::Stock,
                symbol: "LOW".into(),
                local_symbol: "LOW".into(),
                exchange: "SMART".into(),
                primary_exchange: Some("ARCA".into()),
                trading_class: "LOW".into(),
                currency: "USD".into(),
                multiplier: None,
                min_tick: 0.01,
                time_zone: "US/Eastern".into(),
                contract_month: None,
                last_trade_date: None,
                liquid_hours: None,
                trading_hours: None,
            })),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: kw_core::Span {
                    from: bar_t,
                    to: bar_t + 14400,
                },
                bars,
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Status(kw_ib::live::Status::Live),
            &mut chart,
            &mut nav,
        );
        let mut pane = Pane::new(1, chart, Some(live), metrics);
        let now_secs = bar_t + 60;
        let cd = pane.countdown_at(now_secs).expect("4h-Countdown");
        // IB-4h-Eröffnungskerze 09:30–11:00 EST dauert 90 min (1:29:00 = 7 Zeichen).
        assert_eq!(cd, "1:29:00");
        let extra = Extras {
            show_last_price: true,
            countdown: Some(cd.clone()),
            ..Extras::default()
        };
        let (scene, _) = pane.scene_with(cell, 1.0, &extra, None);
        assert!(
            scene.labels.iter().any(|l| l.text == cd),
            "4h-Countdown muss in Achse einer $5-Aktie passen"
        );
        assert!(pane.last_countdown_drawn);
        assert!(pane.has_visible_countdown(now_secs));

        // Parkt das Fadenkreuz direkt auf der Höhe des letzten Schlusskurses,
        // blendet `chart_scene` den Countdown aus — der Sekundentakt muss sofort ruhen.
        let view = pane.nav.view().unwrap();
        let close_y = f64::from(view.plot.y0) + view.local_row(5.10) as f64 + 0.5;
        let bar_x = f64::from(view.plot.x0) + view.local_column(0) as f64 + 0.5;
        pane.input(
            Input::CursorMoved {
                x: bar_x,
                y: close_y,
            },
            cell,
            1.0,
        );
        let (occluded_scene, _) = pane.scene_with(cell, 1.0, &extra, None);
        assert!(
            !occluded_scene
                .labels
                .iter()
                .any(|l| l.style == TextStyle::OnLine && l.text == cd),
            "Fadenkreuz auf dem Schlusskurs muss Countdown ausblenden"
        );
        assert!(!pane.last_countdown_drawn);
        assert!(
            !pane.has_visible_countdown(now_secs),
            "verdeckter Countdown darf keinen Sekundentakt auslösen"
        );
        // Maus wegbewegen → Countdown und Timer wieder aktiv.
        pane.input(Input::CursorLeft, cell, 1.0);
        let _ = pane.scene_with(cell, 1.0, &extra, None);
        assert!(pane.last_countdown_drawn);
        assert!(pane.has_visible_countdown(now_secs));

        // Preisskala manuell verschieben, bis 5.10 außerhalb des Plots liegt → kein Timer.
        let lay = pane.layout(cell, 1.0);
        let axis_x = f64::from(lay.plot.width) + 10.0;
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 200.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Press, cell, 1.0);
        pane.input(
            Input::CursorMoved {
                x: axis_x,
                y: 120.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Release, cell, 1.0);
        pane.input(Input::CursorMoved { x: 200.0, y: 200.0 }, cell, 1.0);
        pane.input(Input::Press, cell, 1.0);
        pane.input(
            Input::CursorMoved {
                x: 200.0,
                y: 2000.0,
            },
            cell,
            1.0,
        );
        pane.input(Input::Release, cell, 1.0);
        assert!(
            !pane.has_visible_countdown(now_secs),
            "aus dem Bild geschobener Schlusskurs darf keinen Sekundentakt halten"
        );
    }
}
