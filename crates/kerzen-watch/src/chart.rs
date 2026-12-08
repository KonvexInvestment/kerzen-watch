//! Daten eines Charts aus einer Testdatei (Plan S2, Startbefehl
//! `kerzen-watch --file fixtures/real/<datei>.json`) und was zum Zeichnen
//! von Achsen und Fadenkreuz einmal je Reihe berechnet wird (Plan S4).
//! Live ändert ein Update meist nur die laufende Kerze oder hängt eine an;
//! dann rechnen die Achsen nur diese nach ([`Axes::update`], Funktion
//! „Leistung“).

use std::path::Path;

use jiff::tz::TimeZone;
use kw_core::chart::{MAX_PRICE_CHARS, min_cell_logical, min_window_logical, price_chars_of};
use kw_core::crosshair::PriceStats;
use kw_core::{
    Bar, BarSize, ChartLayout, Decor, Fixture, InstrumentKind, SessionRule, TextMetrics, Tick,
    TimeIndex,
};

/// Was das Fenster zeigt.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub title: String,
    pub bars: Vec<Bar>,
    pub min_tick: f64,
    /// Börsenzeitzone für Zeitachse und Fadenkreuz.
    pub time_zone: TimeZone,
    pub bar_size: BarSize,
    /// Art des Instruments (Sitzungsgrenze für VWAP, [`SessionRule`]).
    pub kind: InstrumentKind,
}

impl Chart {
    /// Aus dem Text einer Testdatei; Version, Instrument und Kerzen werden geprüft.
    pub fn from_json(text: &str) -> Result<Chart, String> {
        let fixture = Fixture::from_json(text).map_err(|e| format!("Testdatei ungültig: {e}"))?;
        let time_zone = fixture.instrument.exchange_time_zone().ok_or_else(|| {
            format!(
                "Testdatei ungültig: Zeitzone {:?} unbekannt",
                fixture.instrument.time_zone
            )
        })?;
        Ok(Chart {
            title: format!(
                "kerzen-watch – {} {}",
                fixture.instrument.local_symbol,
                fixture.bar_size.as_str()
            ),
            bars: fixture.bars,
            min_tick: fixture.instrument.min_tick,
            time_zone,
            bar_size: fixture.bar_size,
            kind: fixture.instrument.kind,
        })
    }

    pub fn load(path: &Path) -> Result<Chart, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Datei nicht lesbar: {e}"))?;
        Chart::from_json(&text)
    }

    /// Die künstliche Reihe des Bench als Chart: Minutenkerzen, Tick 0,25,
    /// Börsenzeit Chicago.
    pub fn synthetic() -> Chart {
        Chart {
            title: format!("kerzen-watch – {} künstliche Kerzen", crate::bench::BARS),
            bars: crate::bench::synthetic_bars(crate::bench::BARS),
            min_tick: 0.25,
            time_zone: kw_core::tz::exchange_zone("US/Central").unwrap_or(TimeZone::UTC),
            bar_size: BarSize::M1,
            kind: InstrumentKind::Future,
        }
    }
}

pub use kw_core::Change;

impl Chart {
    /// Sitzungsgrenze für VWAP ([`SessionRule`]).
    pub fn session_rule(&self) -> SessionRule {
        SessionRule::new(self.kind, self.time_zone.clone(), self.bar_size)
    }
}

/// Zeitachse, Tick, Breite der Preisachse, Textmaße und Mindestgröße des
/// Fensters eines Charts.
#[derive(Debug, Clone)]
pub struct Axes {
    pub index: TimeIndex,
    pub tick: Option<Tick>,
    pub price_chars: usize,
    pub metrics: TextMetrics,
    /// Ab dieser Größe in logischen Pixeln passt jeder Text des
    /// Fadenkreuzes ganz ([`min_window_logical`]).
    pub min_window: (f64, f64),
    /// Dasselbe für eine Zelle im Raster ([`min_cell_logical`]).
    pub min_cell: (f64, f64),
    /// Zeichen des längsten OHLC-Werts der Reihe (für [`Self::min_size_for`]).
    legend_part_chars: usize,
    /// Preis-Kennzahlen aller Kerzen außer der letzten.
    closed: PriceStats,
    /// Zeitstempel (Unix-Sekunden) der ersten Kerze jeder neuen Intraday-Sitzung.
    pub session_breaks: Vec<i64>,
}

impl Axes {
    pub fn new(chart: &Chart, metrics: TextMetrics) -> Axes {
        let tick = Tick::of(chart.min_tick);
        let index = TimeIndex::new(
            &chart.bars,
            chart.time_zone.clone(),
            chart.bar_size.seconds(),
        );
        let session_breaks = kw_core::session_break_times(&chart.bars, &chart.session_rule());
        let n = chart.bars.len().saturating_sub(1);
        let mut axes = Axes {
            index,
            tick,
            price_chars: 0,
            metrics,
            min_window: (0.0, 0.0),
            min_cell: (0.0, 0.0),
            legend_part_chars: 0,
            closed: PriceStats::of(&chart.bars[..n], tick),
            session_breaks,
        };
        axes.measure(&chart.bars);
        axes
    }

    /// Nach einer Änderung der Kerzen; gleich [`Self::new`] mit denselben
    /// Textmaßen. Bei [`Change::LastBar`] und [`Change::Appended`] wird nur
    /// die letzte Kerze nachgerechnet.
    pub fn update(&mut self, chart: &Chart, change: Change) {
        let bars = &chart.bars;
        match change {
            Change::LastBar if bars.len() == self.index.len() && !bars.is_empty() => {}
            Change::Appended if bars.len() == self.index.len() + 1 && bars.len() >= 2 => {
                self.closed = self.closed.with(&bars[bars.len() - 2], self.tick);
                self.index.push(bars);
                let rule = chart.session_rule();
                if rule.intraday {
                    let prev_k = rule.session_key(bars[bars.len() - 2].time);
                    let cur_k = rule.session_key(bars[bars.len() - 1].time);
                    if cur_k.is_some() && cur_k != prev_k {
                        self.session_breaks.push(bars[bars.len() - 1].time);
                    }
                }
            }
            _ => {
                *self = Axes::new(chart, self.metrics);
                return;
            }
        }
        self.measure(bars);
    }

    /// Preisachse und Mindestgröße aus den abgeschlossenen Kerzen und der
    /// letzten.
    fn measure(&mut self, bars: &[Bar]) {
        let stats = bars
            .last()
            .map_or(self.closed, |b| self.closed.with(b, self.tick));
        self.price_chars = price_chars_of(&stats, self.tick);
        let (legend, time) = (stats.legend_part_chars(), self.index.crosshair_line_chars());
        self.legend_part_chars = legend;
        let base_chars = self.price_chars.min(MAX_PRICE_CHARS);
        self.min_window = min_window_logical(base_chars, legend, time, self.metrics);
        self.min_cell = min_cell_logical(base_chars, legend, time, self.metrics);
    }

    /// Mindestgröße in logischen Pixeln bei einer abweichenden Zeichenzahl der
    /// Preisachse (z. B. im manuellen Modus).
    pub fn min_size_for(&self, price_chars: usize, raster: bool) -> (f64, f64) {
        let time = self.index.crosshair_line_chars();
        if raster {
            min_cell_logical(price_chars, self.legend_part_chars, time, self.metrics)
        } else {
            min_window_logical(price_chars, self.legend_part_chars, time, self.metrics)
        }
    }

    /// Aufteilung eines Fensters von `width × height` physischen Pixeln.
    pub fn layout(&self, width: u32, height: u32, scale: f64) -> ChartLayout {
        ChartLayout::new(
            width,
            height,
            scale,
            self.metrics,
            self.price_chars.min(MAX_PRICE_CHARS),
        )
    }

    pub fn decor(&self) -> Decor<'_> {
        Decor::minimal(&self.index, self.tick, self.metrics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{BarSize, Instrument, InstrumentKind, SCHEMA_VERSION};

    fn fixture(bars: Vec<Bar>) -> Fixture {
        Fixture {
            schema_version: SCHEMA_VERSION,
            instrument: Instrument {
                con_id: 1,
                kind: InstrumentKind::Future,
                symbol: "TEST".into(),
                local_symbol: "TESTZ6".into(),
                exchange: "XCHG".into(),
                primary_exchange: None,
                trading_class: "TEST".into(),
                currency: "USD".into(),
                multiplier: Some(50.0),
                min_tick: 0.25,
                time_zone: "US/Central".into(),
                contract_month: Some("202612".into()),
                last_trade_date: None,
                liquid_hours: None,
                trading_hours: None,
            },
            bar_size: BarSize::M5,
            what_to_show: "TRADES".into(),
            use_rth: false,
            requested_end: None,
            duration: "10 D".into(),
            fetched_at: 1_800_000_000,
            rejected_bars: 0,
            bars,
            schedule: None,
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close,
            volume: 0.0,
        }
    }

    #[test]
    fn chart_takes_title_bars_and_tick_from_the_file() {
        let text = fixture(vec![bar(300, 10.5), bar(600, 9.5)]).to_json_pretty();
        let chart = Chart::from_json(&text).unwrap();
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 5m");
        assert_eq!(chart.bars.len(), 2);
        assert_eq!(chart.min_tick, 0.25);
        assert_eq!(chart.bar_size, BarSize::M5);
        assert_eq!(chart.time_zone, TimeZone::get("America/Chicago").unwrap());
    }

    #[test]
    fn empty_file_is_a_chart_without_bars() {
        let text = fixture(Vec::new()).to_json_pretty();
        assert!(Chart::from_json(&text).unwrap().bars.is_empty());
    }

    fn same(a: &Axes, b: &Axes) {
        assert_eq!(a.index, b.index);
        assert_eq!(a.tick, b.tick);
        assert_eq!(a.price_chars, b.price_chars);
        assert_eq!(a.min_window, b.min_window);
        assert_eq!(a.closed, b.closed);
    }

    #[test]
    fn axes_follow_live_changes_like_a_rebuild() {
        let metrics = TextMetrics {
            advance: 7.0,
            line_height: 14.0,
        };
        let mut chart = Chart::from_json(&fixture(vec![bar(300, 10.5)]).to_json_pretty()).unwrap();
        let mut axes = Axes::new(&chart, metrics);
        // Laufende Kerze wächst: breitere Preise und mehr Stellen.
        let steps: [(Change, Bar); 6] = [
            (
                Change::LastBar,
                Bar {
                    high: 12_345.5,
                    ..bar(300, 10.5)
                },
            ),
            (Change::Appended, bar(600, 9.75)),
            (
                Change::LastBar,
                Bar {
                    low: 0.125,
                    ..bar(600, 9.75)
                },
            ),
            (Change::Appended, bar(900, 10.0)),
            (Change::Appended, bar(90_000, 10.25)),
            (Change::LastBar, bar(90_000, 10.5)),
        ];
        for (change, b) in steps {
            match change {
                Change::Appended => chart.bars.push(b),
                _ => *chart.bars.last_mut().unwrap() = b,
            }
            axes.update(&chart, change);
            same(&axes, &Axes::new(&chart, metrics));
        }
        // Passt die Änderung nicht zum Stand, wird alles neu gerechnet.
        chart.bars.remove(0);
        axes.update(&chart, Change::Appended);
        same(&axes, &Axes::new(&chart, metrics));
        chart.bars.clear();
        axes.update(&chart, Change::LastBar);
        same(&axes, &Axes::new(&chart, metrics));
    }

    #[test]
    fn broken_series_is_refused_with_a_reason() {
        let text = fixture(vec![bar(600, 10.0), bar(300, 10.0)]).to_json_pretty();
        let e = Chart::from_json(&text).unwrap_err();
        assert!(
            e.starts_with("Testdatei ungültig: Kerzen ungültig: Kerze 1"),
            "{e}"
        );
        assert!(Chart::from_json("{").is_err());
    }
}
