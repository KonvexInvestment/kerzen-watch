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
use kw_core::holdings::position_lines;
use kw_core::price_lines::{HIT_LOGICAL, line_at};
use kw_core::raster;
use kw_core::toolbar::RasterField;
use kw_core::view::Viewport;
use kw_core::{
    BarSize, ChartLayout, Decor, Holding, Input, LineKind, Navigator, PlotRect, PriceLine, Scene,
    TextMetrics, ToolbarLayout, chart_scene, crosshair, toolbar_scene,
};
use kw_hl::worker::{ChartWatch, WeekendEvent};
use kw_ib::backfill::{OlderBars, OlderRequest};
use kw_ib::worker::LiveEvent;

use crate::chart::{Axes, Change, Chart};
use crate::entry::Wish;
use crate::input;
use crate::lines::{Drag, ManualLines};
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
    /// Eigene Linie, die gerade gezogen wird.
    pub drag_line: Option<Drag>,
    /// Nummer der eigenen Linie unter der Maus.
    pub hover_line: Option<usize>,
    /// Zelle in einem Raster mit mehreren Charts: Es gilt die kleinere
    /// Mindestgröße einer Zelle ([`crate::chart::Axes::min_cell`]).
    pub raster: bool,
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
        Pane {
            id,
            nav: Navigator::with_pointer(chart.min_tick, input::pointer()),
            axes,
            drawn_cross: None,
            chart,
            auto_pan: None,
            live,
            drag_line: None,
            hover_line: None,
            raster: false,
        }
    }

    /// Live-Chart, der Symbol und Kerzengröße wechseln kann (kein
    /// Mitschnitt, keine Testdatei).
    pub fn can_switch(&self) -> bool {
        self.live.as_ref().is_some_and(Live::can_switch)
    }

    /// Schlüssel der eigenen Linien: das Symbol in der Schreibweise der
    /// Watchlist; ohne Wechsel (Testdatei, Mitschnitt) keiner.
    pub fn line_key(&self) -> Option<String> {
        let live = self.live.as_ref().filter(|l| l.can_switch())?;
        Some(Item::of(&live.chart_spec()).key())
    }

    /// Aufteilung der Zelle in Fläche und Achsen.
    pub fn layout(&self, cell: PlotRect, scale: f64) -> ChartLayout {
        self.axes.layout(cell.width, cell.height, scale)
    }

    /// Fläche der Kerzen in der Zelle; `None`, wenn sie leer ist.
    pub fn plot(&self, cell: PlotRect, scale: f64) -> Option<PlotRect> {
        let plot = self.layout(cell, scale).plot;
        plot.is_drawable().then_some(plot)
    }

    /// Mindestgröße in logischen Pixeln: allein die eines Fensters, im
    /// Raster die einer Zelle.
    pub fn min_size(&self) -> (f64, f64) {
        if self.raster {
            self.axes.min_cell
        } else {
            self.axes.min_window
        }
    }

    /// `true`, wenn die Zelle mindestens die Mindestgröße des Charts hat;
    /// ein halbes logisches Pixel Spiel deckt die Rundung.
    pub fn fits(&self, cell: PlotRect, scale: f64) -> bool {
        let (min_w, min_h) = self.min_size();
        f64::from(cell.width) / scale + 0.5 >= min_w
            && f64::from(cell.height) / scale + 0.5 >= min_h
    }

    /// Ansicht der Fläche bei der Größe der Zelle.
    pub fn view(&mut self, cell: PlotRect, scale: f64) -> Option<Viewport> {
        let plot = self.plot(cell, scale)?;
        Some(self.nav.layout(&self.chart.bars, plot, scale))
    }

    /// Eigene Linie am Mausort `at` (Zelle), wenn er in der Fläche liegt.
    pub fn line_hit(
        &mut self,
        lines: &ManualLines,
        at: (f64, f64),
        cell: PlotRect,
        scale: f64,
    ) -> Option<usize> {
        let key = self.line_key()?;
        let view = self.view(cell, scale)?;
        if at.0 >= f64::from(view.plot.x0) + f64::from(view.plot.width) {
            return None;
        }
        line_at(lines.get(&key), &view, at.1, HIT_LOGICAL * scale)
    }

    /// Preislinien des Charts: Positionen ([`position_lines`]) und eigene
    /// Linien des Symbols.
    pub fn price_lines(&self, holdings: &[Holding], lines: &ManualLines) -> Vec<PriceLine> {
        let mut out = Vec::new();
        if let Some(instrument) = self.live.as_ref().and_then(Live::instrument) {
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
            out = position_lines(instrument, holdings, last, today, format);
        }
        if let Some(key) = self.line_key() {
            out.extend(lines.get(&key).iter().map(|&price| PriceLine {
                price,
                kind: LineKind::Manual,
                text: String::new(),
                dashed: false,
            }));
        }
        out
    }

    /// Leiste der Kerzengrößen oben links in der Fläche, mit dem Feld des
    /// Rasters, wenn `raster` gesetzt ist; `None` ohne Wechsel oder wenn
    /// die Fläche zu klein ist.
    pub fn toolbar(
        &self,
        cell: PlotRect,
        scale: f64,
        raster: Option<RasterField>,
    ) -> Option<ToolbarLayout> {
        if !self.can_switch() {
            return None;
        }
        let plot = self.plot(cell, scale)?;
        match raster {
            Some(r) => {
                ToolbarLayout::with_raster(plot.width, plot.height, scale, self.axes.metrics, r)
            }
            None => ToolbarLayout::new(plot.width, plot.height, scale, self.axes.metrics),
        }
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

    /// Mausort für das Fadenkreuz; `None` unter der Mindestgröße.
    pub fn cursor(&self, cell: PlotRect, scale: f64) -> Option<(f64, f64)> {
        if self.fits(cell, scale) {
            self.nav.cursor()
        } else {
            None
        }
    }

    /// Fadenkreuz der aktuellen Ansicht am aktuellen Mausort.
    pub fn cross_key(&self, cell: PlotRect, scale: f64) -> CrossKey {
        let view = self.nav.view()?;
        crosshair::cross_key(&self.chart.bars, view, self.cursor(cell, scale))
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
        self.nav.input(&self.chart.bars, input)
    }

    /// Achsen nach neuen Daten, Tick oder Zeitzone. Die Schriftmaße bleiben
    /// (Codex und Gemini S5 R1). `true`, wenn sich die Mindestgröße
    /// änderte; das Fenster führt dann seine nach.
    pub fn data_changed(&mut self, change: Change) -> bool {
        let before = (self.axes.min_window, self.axes.min_cell);
        self.axes.update(&self.chart, change);
        (self.axes.min_window, self.axes.min_cell) != before
    }

    /// Neuer leerer Chart für Symbol oder Kerzengröße; die Maus bleibt, wo
    /// sie ist. `true`, wenn gewechselt wurde.
    pub fn switch(&mut self, wish: Wish) -> bool {
        let Some(chart) = self.live.as_mut().and_then(|l| l.switch(wish)) else {
            return false;
        };
        self.drag_line = None;
        self.hover_line = None;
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

    /// Szene der Zelle in ihren eigenen Koordinaten und das Fadenkreuz
    /// darin. `toolbar` mit der aktuellen Kerzengröße; `status` steht oben
    /// in der Fläche (Eingabe oder Zustand der Verbindung).
    pub fn scene(
        &mut self,
        cell: PlotRect,
        scale: f64,
        toolbar: Option<(ToolbarLayout, BarSize)>,
        status: Option<&str>,
        lines: &[PriceLine],
        name: Option<&str>,
    ) -> (Scene, CrossKey) {
        let layout = self.layout(cell, scale);
        // Leere Fläche: Ansicht nicht an eine Fläche der Breite 0
        // anpassen, sonst stünde sie danach woanders (Codex S4 R1).
        if !layout.plot.is_drawable() {
            return (Scene::default(), None);
        }
        // Erst die Ansicht: Ein Skalierungswechsel rechnet die Maus dort um
        // (Codex Raster R1).
        let view = self.nav.layout(&self.chart.bars, layout.plot, scale);
        let cursor = self.cursor(cell, scale);
        let decor = Decor {
            status,
            gaps: self.live.as_ref().map_or(&[], |l| l.gaps()),
            weekend_from: self.live.as_ref().and_then(Live::weekend_from),
            top: toolbar.map_or(0, |(t, _)| t.height),
            lines,
            name,
            ..self.axes.decor()
        };
        let mut scene = chart_scene(&self.chart.bars, &view, &layout, decor, cursor);
        let cross = crosshair::cross_key(&self.chart.bars, &view, cursor);
        if let Some((t, size)) = toolbar {
            toolbar_scene(&t, size, &mut scene);
        }
        (scene, cross)
    }
}

/// Was eine Zelle außer ihrem Chart zeigt.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    /// Leiste der Kerzengrößen mit der aktuellen Kerzengröße.
    pub toolbar: Option<(ToolbarLayout, BarSize)>,
    /// Oben in der Fläche: Eingabe oder Zustand der Verbindung.
    pub status: Option<String>,
    /// Positionen und eigene Linien.
    pub lines: Vec<PriceLine>,
    /// Name des Charts links oben, nur im Raster.
    pub name: Option<String>,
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
        let (mut part, cross) = pane.scene(
            *cell,
            scale,
            extra.toolbar,
            extra.status.as_deref(),
            &extra.lines,
            extra.name.as_deref(),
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
}
