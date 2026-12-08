//! Beweis 9 an den lokalen Dateien unter `fixtures/real/`, Teil Achsen und
//! Teil TWS (Plan S4). Fehlt der Ordner, wird der Test mit Hinweis
//! übersprungen.
//!
//! Der Teil Rohwerte (Fadenkreuz gegen die Zahlentexte der Datei) läuft
//! über den Weg der App und steht deshalb in der App-Crate:
//! `cargo test -p kerzen-watch beweis9 -- --nocapture` (Codex S4 R3).

use std::path::Path;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::chart::{ChartLayout, Decor, chart_scene};
use kw_core::crosshair::{hit, legend};
use kw_core::decimal::parse_units;
use kw_core::price_axis::price_axis;
use kw_core::{Fixture, Navigator, PlotRect, TextMetrics, TextStyle, Tick, TimeIndex, Viewport};

const METRICS: TextMetrics = TextMetrics {
    advance: 7.8,
    line_height: 16.0,
};

fn fixtures() -> Vec<(String, Fixture)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/real");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Hinweis: {} fehlt, Test übersprungen", dir.display());
            return Vec::new();
        }
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    let mut out: Vec<(String, Fixture)> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let f = Fixture::from_json(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, f)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn plot(width: u32) -> PlotRect {
    PlotRect {
        x0: 0,
        y0: 0,
        width,
        height: 600,
    }
}

#[test]
fn axes_on_real_files_are_ticks_in_range_without_overlap() {
    for (name, f) in &fixtures() {
        let bars = &f.bars;
        let tick = Tick::of(f.instrument.min_tick);
        let tz = f.instrument.exchange_time_zone().unwrap();
        let index = TimeIndex::new(bars, tz, f.bar_size.seconds());
        for (w, h, scale) in [
            (2400u32, 1400u32, 2.0f64),
            (1800, 1050, 1.5),
            (450, 1400, 1.5),
        ] {
            let layout = ChartLayout::new(
                w,
                h,
                scale,
                METRICS,
                kw_core::chart::price_chars(bars, tick),
            );
            let mut nav = Navigator::new(f.instrument.min_tick);
            let view = nav.layout(bars, layout.plot, scale);
            let axis = price_axis(&view, tick, layout.box_h);
            // Eine flache Reihe kann genau eine Beschriftung haben.
            assert!(!axis.labels.is_empty(), "{name}: keine Preise");
            let t = tick.unwrap();
            let unit = t.units() as i128 * 10i128.pow(axis.decimals - t.decimals());
            // Anleihe-Futures in Zweiunddreißigsteln: Vielfache eines Teils,
            // Text wie am Fadenkreuz (Codex ZN R1).
            let parts = kw_core::price_format::thirty_second_parts(t);
            for l in &axis.labels {
                assert!(
                    view.price_lo <= l.value && l.value <= view.price_hi,
                    "{name}: {}",
                    l.text
                );
                match parts {
                    Some(p) => {
                        assert_eq!(
                            (l.value * f64::from(32 * p)).fract(),
                            0.0,
                            "{name}: {}",
                            l.text
                        );
                        assert_eq!(axis.format.text(l.value), l.text, "{name}");
                    }
                    None => assert_eq!(
                        parse_units(&l.text, axis.decimals).unwrap() % unit,
                        0,
                        "{name}: {}",
                        l.text
                    ),
                }
            }
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
                status: None,
                gaps: &[],
                top: 0,
                lines: &[],
                name: None,
                weekend_from: None,
                drawings: None,
                auto_button: None,
                studies: None,
            };
            let scene = chart_scene(bars, &view, &layout, decor, None);
            let times: Vec<_> = scene
                .labels
                .iter()
                .filter(|l| l.clip.y0 > 0 && l.style != TextStyle::Crosshair)
                .collect();
            assert!(!times.is_empty(), "{name}: keine Zeiten bei {w}×{h}");
            for p in times.windows(2) {
                let end = p[0].left + METRICS.box_width(&p[0].text, scale) as i32;
                assert!(end < p[1].left, "{name}: {} / {}", p[0].text, p[1].text);
            }
        }
    }
}

/// Beweis 9, Teil TWS: Tabelle für den Vergleich mit dem Fadenkreuz der
/// TWS, von Hand gestartet (`-- --ignored --nocapture tws_table`). Je
/// Instrument (Symbol und Kerzengröße, unter den Dateien mit Handelsplan die
/// mit den meisten Kerzen) die letzte Kerze der vorletzten Sitzung mit
/// Kerzen, die erste der letzten und eine aus der Mitte; Zeit in Börsenzeit
/// und in Berlin, wie die TWS sie zeigen kann. Die Sitzungen kommen aus dem
/// Handelsplan der Datei, nicht aus Lücken zwischen Kerzen; eine fehlende
/// Kerze mitten in einer Sitzung ist keine Sitzungsgrenze (Codex S4 R3).
/// Fehlt ein Instrument, ein Plan oder eine Grenze, scheitert der Test. Die
/// Ausgabe enthält Kurse und gehört nicht ins Repo.
#[test]
#[ignore = "von Hand: Tabelle für den Vergleich mit der TWS"]
fn tws_table() {
    let wanted = [("SPY", "5m"), ("RTY", "5m"), ("VIX", "5m")];
    let berlin = TimeZone::get("Europe/Berlin").unwrap();
    let all = fixtures();
    let mut missing = Vec::new();
    for (symbol, size) in wanted {
        let Some((_, f)) = all
            .iter()
            .filter(|(_, f)| f.instrument.symbol == symbol && f.bar_size.as_str() == size)
            .filter(|(_, f)| f.schedule.is_some())
            .max_by_key(|(_, f)| f.bars.len())
        else {
            missing.push(format!("{symbol} {size}: keine Datei mit Handelsplan"));
            continue;
        };
        let bars = &f.bars;
        let mut sessions = f.schedule.as_ref().unwrap().sessions.clone();
        sessions.sort_by_key(|s| s.start);
        // Je Sitzung die Kerzen darin (Beginn in [start, end)).
        let ranges: Vec<(usize, usize)> = sessions
            .iter()
            .filter_map(|s| {
                let a = bars.partition_point(|b| b.time < s.start);
                let b = bars.partition_point(|b| b.time < s.end);
                (a < b).then_some((a, b - 1))
            })
            .collect();
        let [.., (_, last_before), (first_after, _)] = ranges[..] else {
            missing.push(format!("{symbol} {size}: keine zwei Sitzungen mit Kerzen"));
            continue;
        };
        let tz = f.instrument.exchange_time_zone().unwrap();
        let index = TimeIndex::new(bars, tz, f.bar_size.seconds());
        let tick = Tick::of(f.instrument.min_tick);
        println!("{} {}", f.instrument.local_symbol, f.bar_size.as_str());
        for i in [last_before, first_after, first_after / 2] {
            let v = Viewport::with_left_edge(i as f64 - 10.0, 8.0, 0.0, 1.0, plot(800), 1.0);
            let col = hit(bars, &v, 84.5).unwrap();
            assert_eq!(col.first, i);
            let local = Timestamp::from_second(bars[i].time)
                .unwrap()
                .to_zoned_datetime(berlin.clone());
            println!(
                "  Kerze {i}: {} | Berlin {} | {}",
                index.crosshair_text(bars, i, i),
                local.strftime("%d.%m. %H:%M"),
                legend(&col, tick)
            );
        }
    }
    assert!(missing.is_empty(), "Vergleich unvollständig: {missing:?}");
}
