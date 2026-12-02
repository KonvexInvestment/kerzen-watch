//! Daten eines Charts aus einer Testdatei (Plan S2, Startbefehl
//! `kerzen-watch --file fixtures/real/<datei>.json`) und was zum Zeichnen
//! von Achsen und Fadenkreuz einmal je Reihe berechnet wird (Plan S4).

use std::path::Path;

use jiff::tz::TimeZone;
use kw_core::chart::{min_window_logical, price_chars};
use kw_core::crosshair::legend_part_chars;
use kw_core::{Bar, BarSize, ChartLayout, Decor, Fixture, TextMetrics, Tick, TimeIndex};

/// Was das Fenster zeigt.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub title: String,
    pub bars: Vec<Bar>,
    pub min_tick: f64,
    /// Börsenzeitzone für Zeitachse und Fadenkreuz.
    pub time_zone: TimeZone,
    pub bar_size: BarSize,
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
        }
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
}

impl Axes {
    pub fn new(chart: &Chart, metrics: TextMetrics) -> Axes {
        let tick = Tick::of(chart.min_tick);
        let index = TimeIndex::new(
            &chart.bars,
            chart.time_zone.clone(),
            chart.bar_size.seconds(),
        );
        let price_chars = price_chars(&chart.bars, tick);
        let min_window = min_window_logical(
            price_chars,
            legend_part_chars(&chart.bars, tick),
            index.crosshair_line_chars(),
            metrics,
        );
        Axes {
            index,
            tick,
            price_chars,
            metrics,
            min_window,
        }
    }

    /// Aufteilung eines Fensters von `width × height` physischen Pixeln.
    pub fn layout(&self, width: u32, height: u32, scale: f64) -> ChartLayout {
        ChartLayout::new(width, height, scale, self.metrics, self.price_chars)
    }

    pub fn decor(&self) -> Decor<'_> {
        Decor {
            index: &self.index,
            tick: self.tick,
            metrics: self.metrics,
            status: None,
            gaps: &[],
            top: 0,
        }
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
