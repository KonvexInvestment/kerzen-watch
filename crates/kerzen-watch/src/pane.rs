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

use kw_core::PriceFormat;
use kw_core::chart::{MAX_PRICE_CHARS, price_chars_for_range};
use kw_core::holdings::position_lines;
use kw_core::indicators::{self, Indicator, IndicatorSet};
use kw_core::raster;
use kw_core::studies::{self, StudyLayer};
use kw_core::view::Viewport;
use kw_core::{
    AutoButton, BarSize, ChartLayout, Decor, DrawAnchor, Drawing, DrawingLayer, Holding, Input,
    MeasureOverlay, Navigator, PlotRect, PriceLine, Scene, Target, TargetTag, TextMetrics,
    chart_scene, crosshair,
};
use kw_hl::worker::{ChartWatch, WeekendEvent};
use kw_ib::backfill::{OlderBars, OlderRequest};
use kw_ib::worker::LiveEvent;

use crate::chart::{Axes, Change, Chart};
use crate::entry::Wish;
use crate::input;
use crate::live::Live;
use crate::pace::AutoPan;
use crate::watchlist::Item;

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
    /// Live-Chart; `None` bei Testdatei und künstlicher Reihe.
    pub live: Option<Live>,
    /// Zelle in einem Raster mit mehreren Charts: Es gilt die kleinere
    /// Mindestgröße einer Zelle ([`crate::chart::Axes::min_cell`]).
    pub raster: bool,
    /// Volumen und Indikatoren der Zelle ([`kw_core::indicators`]); die
    /// Auswahl bleibt beim Wechsel von Symbol und Kerzengröße.
    pub indicators: IndicatorSet,
    /// Klickflächen des zuletzt gezeigten Bildes (× in der Legende), in
    /// Koordinaten der Zelle.
    pub targets: Vec<Target>,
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
            targets: Vec::new(),
            id,
            nav: Navigator::with_pointer(chart.min_tick, input::pointer()),
            axes,
            drawn_cross: None,
            chart,
            auto_pan: None,
            live,
            raster: false,
        }
    }

    /// Live-Chart, der Symbol und Kerzengröße wechseln kann (kein
    /// Mitschnitt, keine Testdatei).
    pub fn can_switch(&self) -> bool {
        self.live.as_ref().is_some_and(Live::can_switch)
    }

    /// Schlüssel der Zeichnungen: bei Live-Charts das Symbol in der
    /// Watchlist-Schreibweise (`SPY`, `#756733`), bei Offline-Charts
    /// (`--file`, `--synthetic` ohne `--auto-pan`) `"_OFFLINE"` nur im
    /// Speicher, bei Mitschnitten (`--record`) `None`.
    pub fn drawing_key(&self) -> Option<String> {
        if let Some(live) = self.live.as_ref() {
            live.can_switch()
                .then(|| Item::of(&live.chart_spec()).key())
        } else if self.auto_pan.is_none() {
            Some("_OFFLINE".into())
        } else {
            None
        }
    }

    /// Kurzer Anzeigename des Charts für Kopfleiste und Legende.
    pub fn display_name(&self) -> String {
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

    /// Effektive Kerzengröße (Live-Anfrage oder aus der geladenen Reihe).
    pub fn bar_size_effective(&self) -> BarSize {
        self.bar_size().unwrap_or(self.chart.bar_size)
    }

    /// Zeichenzahl der Preisachse: mindestens die der Reihe, bei manueller
    /// Preisskala so breit wie der sichtbare Bereich (auch über
    /// [`MAX_PRICE_CHARS`] hinaus), solange die Kerzenfläche darstellbar bleibt.
    fn price_chars(&self, cell: PlotRect, scale: f64) -> usize {
        let base = self.axes.price_chars.min(MAX_PRICE_CHARS);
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

    /// Ansicht der Fläche bei der Größe der Zelle.
    pub fn view(&mut self, cell: PlotRect, scale: f64) -> Option<Viewport> {
        let plot = self.plot(cell, scale)?;
        Some(self.nav.layout(&self.chart.bars, plot, scale))
    }

    /// Positionslinien des Charts aus offenen IB-Positionen.
    pub fn position_lines(&self, holdings: &[Holding]) -> Vec<PriceLine> {
        let Some(instrument) = self.live.as_ref().and_then(Live::instrument) else {
            return Vec::new();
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
        position_lines(instrument, holdings, last, today, format)
    }

    /// Kerzengröße des Charts.
    pub fn bar_size(&self) -> Option<BarSize> {
        self.live.as_ref().map(|l| l.request().2)
    }

    /// Das Symbol des Charts für die Watchlist; `None` bei festem
    /// Kontraktmonat (`--month`), denn die Liste zeigt den vorderen
    /// Kontrakt (Codex Watchlist R1).
    pub fn current_item(&self) -> Option<Item> {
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
        let changed = self.nav.reset_price_scale(&self.chart.bars);
        if changed && let Some(plot) = self.plot(cell, scale) {
            self.nav.layout(&self.chart.bars, plot, scale);
        }
        changed
    }

    /// Fadenkreuz der aktuellen Ansicht am aktuellen Mausort.
    pub fn cross_key(&self, cell: PlotRect, scale: f64) -> CrossKey {
        let view = self.nav.view()?;
        let layout = self.layout(cell, scale);
        self.key_at(&layout, view, self.cursor(cell, scale))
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
        match self.plot(cell, scale) {
            Some(plot) => {
                self.nav.layout(&self.chart.bars, plot, scale);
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
        let changed = self.nav.input(&self.chart.bars, input);
        if changed && let Some(plot) = self.plot(cell, scale) {
            self.nav.layout(&self.chart.bars, plot, scale);
        }
        changed
    }

    /// Achsen nach neuen Daten, Tick oder Zeitzone. Die Schriftmaße bleiben
    /// (Codex und Gemini S5 R1). `true`, wenn sich die Mindestgröße
    /// änderte; das Fenster führt dann seine nach.
    pub fn data_changed(&mut self, change: Change) -> bool {
        let before = (self.axes.min_window, self.axes.min_cell);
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
        (self.axes.min_window, self.axes.min_cell) != before
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße; die Maus bleibt, wo
    /// sie ist. `true`, wenn gewechselt wurde.
    pub fn switch(&mut self, wish: Wish) -> bool {
        let Some(chart) = self.live.as_mut().and_then(|l| l.switch(wish)) else {
            return false;
        };
        let cursor = self.nav.cursor();
        self.chart = chart;
        self.nav = Navigator::with_pointer(self.chart.min_tick, input::pointer());
        if let Some((x, y)) = cursor {
            self.nav
                .input(&self.chart.bars, Input::CursorMoved { x, y });
        }
        self.drawn_cross = None;
        self.data_changed(Change::Full);
        true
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
    pub fn older_request(&mut self) -> Option<OlderRequest> {
        let near = self.nav.near_start(&self.chart.bars);
        self.live.as_mut()?.older_request(self.id, near)
    }

    /// Ältere Kerzen in den Chart.
    pub fn older(&mut self, answer: OlderBars) -> Changed {
        let Some(live) = self.live.as_mut() else {
            return Changed::default();
        };
        let applied = live.older(answer, &mut self.chart, &mut self.nav);
        let min_size = applied.data.is_some_and(|c| self.data_changed(c));
        Changed {
            min_size,
            frame: applied.frame,
            ..Changed::default()
        }
    }

    /// Szene der Zelle in ihren eigenen Koordinaten und das Fadenkreuz darin.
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
        let layout = self.layout(cell, scale);
        // Leere Fläche: Ansicht nicht an eine Fläche der Breite 0
        // anpassen, sonst stünde sie danach woanders (Codex S4 R1).
        if !layout.plot.is_drawable() {
            self.targets.clear();
            return (Scene::default(), None);
        }
        // Erst die Ansicht: Ein Skalierungswechsel rechnet die Maus dort um
        // (Codex Raster R1).
        let view = self.nav.layout(&self.chart.bars, layout.plot, scale);
        let cursor = self.cursor(cell, scale);
        let auto_button = self.nav.manual_price().then_some(if auto_hover {
            AutoButton::Hovered
        } else {
            AutoButton::Shown
        });
        let layer = StudyLayer {
            outputs: self.indicators.outputs(),
        };
        let decor = Decor {
            studies: Some(&layer),
            status,
            gaps: self.live.as_ref().map_or(&[], |l| l.gaps()),
            weekend_from: self.live.as_ref().and_then(Live::weekend_from),
            top: 0,
            lines,
            name,
            drawings,
            auto_button,
            ..self.axes.decor()
        };
        let scene = chart_scene(&self.chart.bars, &view, &layout, decor, cursor);
        let cross = self.key_at(&layout, &view, cursor);
        self.targets.clone_from(&scene.targets);
        (scene, cross)
    }
}

/// Besitzende Zeichen-Daten einer Zelle für [`compose`].
#[derive(Debug, Clone, Default)]
pub struct PaneDrawings {
    pub bar_seconds: i64,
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
        let (mut part, cross) = pane.scene(
            *cell,
            scale,
            extra.status.as_deref(),
            &extra.lines,
            extra.name.as_deref(),
            layer.as_ref(),
            extra.auto_hover,
        );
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
}
