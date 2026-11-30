//! Beweis 9, Teil Rohwerte (Plan S4): Für jede Kerze jeder lokalen Datei
//! unter `fixtures/real/` zeigt das Fadenkreuz genau die Rohwerte der Datei
//! mit den Stellen aus S4 und die Zeit in Börsenzeit. Die Zeit wird hier
//! unabhängig über `jiff::ZonedDateTime::strftime` gebildet. Fehlt der Ordner, wird
//! der Test mit Hinweis übersprungen.
//!
//! Der zweite Teil, der Vergleich mit dem Fadenkreuz der TWS, ist eine
//! Sichtprüfung am Bildschirm.

use std::path::Path;

use jiff::Timestamp;
use kw_core::chart::{ChartLayout, Decor, chart_scene};
use kw_core::crosshair::{hit, legend, ohlc_decimals};
use kw_core::decimal::{parse_units, shortest_decimals};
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

/// Datum, Uhrzeit und Zone unabhängig formatiert, Wochentag deutsch.
fn expected_time(tz: &jiff::tz::TimeZone, t: i64) -> String {
    let z = Timestamp::from_second(t)
        .unwrap()
        .to_zoned_datetime(tz.clone());
    let day = match z.strftime("%a").to_string().as_str() {
        "Mon" => "Mo",
        "Tue" => "Di",
        "Wed" => "Mi",
        "Thu" => "Do",
        "Fri" => "Fr",
        "Sat" => "Sa",
        "Sun" => "So",
        other => panic!("{other}"),
    };
    format!("{day} {}", z.strftime("%d.%m.%y %H:%M %Z"))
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
fn crosshair_shows_the_raw_values_and_exchange_time() {
    let all = fixtures();
    let mut checked = 0;
    for (name, f) in &all {
        let bars = &f.bars;
        let tz = f.instrument.exchange_time_zone().unwrap();
        let tick = Tick::of(f.instrument.min_tick);
        assert!(tick.is_some(), "{name}: Tick {}", f.instrument.min_tick);
        let index = TimeIndex::new(bars, tz.clone(), f.bar_size.seconds());
        for (i, b) in bars.iter().enumerate() {
            // 8 px je Kerze, Kerze i mit linker Kante bei 80 px, Mitte 84.
            let v = Viewport::with_left_edge(i as f64 - 10.0, 8.0, 0.0, 1.0, plot(800), 1.0);
            let col = hit(bars, &v, 84.5).unwrap_or_else(|| panic!("{name}: Kerze {i}"));
            assert_eq!((col.first, col.last), (i, i), "{name}");
            let d = ohlc_decimals(&col, tick);
            let actual = [b.open, b.high, b.low, b.close]
                .iter()
                .map(|v| shortest_decimals(*v))
                .max()
                .unwrap();
            assert_eq!(
                d,
                tick.unwrap().decimals.max(actual).min(8),
                "{name}: Kerze {i}"
            );
            let text = legend(&col, tick);
            let fields: Vec<&str> = text.split_whitespace().collect();
            assert_eq!(fields.len(), 8, "{text}");
            for (k, (label, raw)) in [("O", b.open), ("H", b.high), ("L", b.low), ("C", b.close)]
                .into_iter()
                .enumerate()
            {
                assert_eq!(fields[2 * k], label);
                let shown = fields[2 * k + 1];
                assert_eq!(
                    shown.parse::<f64>().unwrap(),
                    raw,
                    "{name}: Kerze {i} {label}"
                );
                assert_eq!(
                    shown.split_once('.').map_or(0, |(_, f)| f.len()) as u32,
                    d,
                    "{name}: {shown}"
                );
            }
            assert_eq!(
                index.crosshair_text(bars, i, i),
                expected_time(&tz, b.time),
                "{name}: Kerze {i}"
            );
        }
        // Mehrere Kerzen je Spalte: 0,25 px je Kerze, vier je Spalte.
        let v = Viewport::with_left_edge(0.0, 0.25, 0.0, 1.0, plot(200), 1.0);
        for c in 0..(bars.len() / 4).min(200) {
            let col = hit(bars, &v, c as f64 + 0.5).unwrap();
            assert_eq!((col.first, col.last), (4 * c, 4 * c + 3), "{name}");
            let s = &bars[col.first..=col.last];
            assert_eq!(col.open, s[0].open);
            assert_eq!(col.close, s[3].close);
            assert_eq!(col.high, s.iter().map(|b| b.high).fold(f64::MIN, f64::max));
            assert_eq!(col.low, s.iter().map(|b| b.low).fold(f64::MAX, f64::min));
            let text = index.crosshair_text(bars, col.first, col.last);
            let (from, to) = (expected_time(&tz, s[0].time), expected_time(&tz, s[3].time));
            // Gleicher Tag und gleiche Zone: „Tag Zeit – Zeit Zone“.
            if from[..11] == to[..11] && from[17..] == to[17..] {
                assert_eq!(text, format!("{} – {}", &from[..17], &to[12..]), "{name}");
            } else {
                assert_eq!(text, format!("{from} – {to}"), "{name}");
            }
        }
        checked += 1;
    }
    if checked == 0 {
        eprintln!("Hinweis: keine echten Dateien, Test übersprungen");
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
            assert!(
                axis.labels.len() >= 2,
                "{name}: {} Preise",
                axis.labels.len()
            );
            let t = tick.unwrap();
            let unit = t.units as i128 * 10i128.pow(axis.decimals - t.decimals);
            for l in &axis.labels {
                assert!(
                    view.price_lo <= l.value && l.value <= view.price_hi,
                    "{name}: {}",
                    l.text
                );
                assert_eq!(
                    parse_units(&l.text, axis.decimals).unwrap() % unit,
                    0,
                    "{name}: {}",
                    l.text
                );
            }
            let decor = Decor {
                index: &index,
                tick,
                metrics: METRICS,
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
