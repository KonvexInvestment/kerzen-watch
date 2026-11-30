//! Beweis 9, Teil Rohwerte (Plan S4): Für jede Kerze jeder lokalen Datei
//! unter `fixtures/real/` zeigt das Fadenkreuz genau die Rohwerte der Datei
//! mit den Stellen aus S4 und die Zeit in Börsenzeit. Fehlt der Ordner, wird
//! der Test mit Hinweis übersprungen.
//!
//! Unabhängig vom Weg der App (Codex S4 R1):
//! - Die erwarteten Texte entstehen aus den Zahlen, wie sie in der Datei
//!   stehen (Dezimaltext, nicht über `f64` und nicht über serde): auf die
//!   S4-Stellen mit Nullen aufgefüllt. Nur bei mehr als 8 Stellen wird
//!   gerundet; dann gilt der Abstand zum Rohwert.
//! - Verglichen wird mit den Texten, die `chart_scene` tatsächlich zeichnet.
//! - Die Zeit entsteht über `jiff::Zoned::strftime`, nicht über die
//!   Zeitachse.
//!
//! Der zweite Teil, der Vergleich mit dem Fadenkreuz der TWS, ist eine
//! Sichtprüfung am Bildschirm.

use std::path::Path;

use jiff::Timestamp;
use kw_core::chart::{ChartLayout, Decor, chart_scene, price_chars};
use kw_core::crosshair::{hit, legend};
use kw_core::decimal::parse_units;
use kw_core::price_axis::price_axis;
use kw_core::{Fixture, Navigator, PlotRect, TextMetrics, TextStyle, Tick, TimeIndex, Viewport};

const METRICS: TextMetrics = TextMetrics {
    advance: 7.8,
    line_height: 16.0,
};

/// Eine Zahl, wie sie in der Datei steht, als Ziffern und Nachkommastellen:
/// `2687.80` → („268780“, 2), `1e-7` → („1“, 7). Endnullen der
/// Nachkommastellen zählen nicht.
fn decimal_token(token: &str) -> (bool, String, u32) {
    let (neg, body) = match token.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let (mantissa, exp) = match body.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i64>().unwrap()),
        None => (body, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut digits = format!("{int}{frac}");
    let mut scale = frac.len() as i64 - exp;
    if scale < 0 {
        digits.extend(std::iter::repeat_n('0', (-scale) as usize));
        scale = 0;
    }
    while scale > 0 && digits.ends_with('0') {
        digits.pop();
        scale -= 1;
    }
    let digits = digits.trim_start_matches('0').to_string();
    (
        neg,
        if digits.is_empty() {
            "0".into()
        } else {
            digits
        },
        scale as u32,
    )
}

/// Dezimaltext mit genau `d` Stellen, wenn die Zahl höchstens so viele hat.
fn padded(token: &str, d: u32) -> Option<String> {
    let (neg, digits, scale) = decimal_token(token);
    if scale > d {
        return None;
    }
    let mut all = digits;
    all.extend(std::iter::repeat_n('0', (d - scale) as usize));
    let d = d as usize;
    if all.len() <= d {
        all.insert_str(0, &"0".repeat(d + 1 - all.len()));
    }
    if d > 0 {
        all.insert(all.len() - d, '.');
    }
    Some(if neg { format!("-{all}") } else { all })
}

/// Die Zahlen `open`, `high`, `low`, `close` jeder Kerze, wie sie im Text
/// der Datei stehen.
fn raw_tokens(text: &str) -> Vec<[String; 4]> {
    let start = text.find("\"bars\"").expect("bars");
    let open = start + text[start..].find('[').unwrap();
    let close = open + text[open..].find(']').unwrap();
    let bars = &text[open..close];
    let take = |key: &str| -> Vec<String> {
        let pat = format!("\"{key}\":");
        bars.match_indices(&pat)
            .map(|(i, _)| {
                bars[i + pat.len()..]
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                    .collect()
            })
            .collect()
    };
    let (o, h, l, c) = (take("open"), take("high"), take("low"), take("close"));
    assert!(o.len() == h.len() && h.len() == l.len() && l.len() == c.len());
    (0..o.len())
        .map(|i| [o[i].clone(), h[i].clone(), l[i].clone(), c[i].clone()])
        .collect()
}

fn fixtures() -> Vec<(String, Fixture)> {
    fixtures_with_text()
        .into_iter()
        .map(|(n, f, _)| (n, f))
        .collect()
}

fn fixtures_with_text() -> Vec<(String, Fixture, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/real");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Hinweis: {} fehlt, Test übersprungen", dir.display());
            return Vec::new();
        }
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    let mut out: Vec<(String, Fixture, String)> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let f = Fixture::from_json(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, f, text)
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
fn decimal_tokens_pad_and_round_as_written() {
    assert_eq!(padded("2687.8", 1).unwrap(), "2687.8");
    assert_eq!(padded("2687.0", 1).unwrap(), "2687.0");
    assert_eq!(padded("22.9", 2).unwrap(), "22.90");
    assert_eq!(padded("1e-7", 8).unwrap(), "0.00000010");
    assert_eq!(padded("1.5E2", 0).unwrap(), "150");
    assert_eq!(padded("0.05", 2).unwrap(), "0.05");
    assert_eq!(padded("1.123456789", 8), None);
    assert_eq!(
        decimal_token("100000000.00000001"),
        (false, "10000000000000001".into(), 8)
    );
}

#[test]
fn crosshair_shows_the_raw_values_and_exchange_time() {
    let all = fixtures_with_text();
    let mut checked = 0;
    for (name, f, text) in &all {
        let bars = &f.bars;
        let tokens = raw_tokens(text);
        assert_eq!(tokens.len(), bars.len(), "{name}");
        let tz = f.instrument.exchange_time_zone().unwrap();
        let tick = Tick::of(f.instrument.min_tick);
        assert!(tick.is_some(), "{name}: Tick {}", f.instrument.min_tick);
        let tick_decimals = decimal_token(&f.instrument.min_tick.to_string()).2;
        let index = TimeIndex::new(bars, tz.clone(), f.bar_size.seconds());
        let layout = ChartLayout::new(1400, 700, 1.0, METRICS, price_chars(bars, tick));
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
        };
        for (i, (b, raw)) in bars.iter().zip(&tokens).enumerate() {
            // 8 px je Kerze, Kerze i mit linker Kante bei 80 px, Mitte 84.
            let v = Viewport::with_left_edge(
                i as f64 - 10.0,
                8.0,
                b.low - 1.0,
                b.high + 1.0,
                layout.plot,
                1.0,
            );
            let scene = chart_scene(bars, &v, &layout, decor, Some((84.5, 300.5)));
            let cross: Vec<&kw_core::Label> = scene
                .labels
                .iter()
                .filter(|l| l.style == TextStyle::Crosshair)
                .collect();
            let shown_legend = cross
                .iter()
                .filter(|l| l.clip == layout.plot)
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("  ");
            let shown_time = cross
                .iter()
                .filter(|l| l.clip.y0 > layout.plot.height as i32 / 2)
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            // Stellen aus den Zahlen der Datei, nicht aus dem f64.
            let actual = raw.iter().map(|t| decimal_token(t).2).max().unwrap();
            let d = tick_decimals.max(actual).min(8);
            let fields: Vec<&str> = shown_legend.split_whitespace().collect();
            assert_eq!(fields.len(), 8, "{name}: {shown_legend}");
            let values = [b.open, b.high, b.low, b.close];
            for (k, label) in ["O", "H", "L", "C"].into_iter().enumerate() {
                assert_eq!(fields[2 * k], label);
                let shown = fields[2 * k + 1];
                // Der gelesene f64 ist der nächstgelegene zum Text der Datei.
                assert_eq!(
                    raw[k].parse::<f64>().unwrap(),
                    values[k],
                    "{name}: {}",
                    raw[k]
                );
                match padded(&raw[k], d) {
                    Some(want) => {
                        assert_eq!(shown, want, "{name}: Kerze {i} {label}");
                        assert_eq!(shown.parse::<f64>().unwrap(), values[k]);
                    }
                    None => {
                        // Mehr als 8 Stellen: gerundet auf 8, höchstens ein
                        // halber Schritt der letzten Stelle daneben.
                        let diff = (shown.parse::<f64>().unwrap() - values[k]).abs();
                        assert!(
                            diff <= 0.5e-8 * (1.0 + 1e-9),
                            "{name}: {shown} / {}",
                            raw[k]
                        );
                    }
                }
                assert_eq!(
                    shown.split_once('.').map_or(0, |(_, f)| f.len()) as u32,
                    d,
                    "{name}: {shown}"
                );
            }
            assert_eq!(shown_time, expected_time(&tz, b.time), "{name}: Kerze {i}");
            checked += 1;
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
    }
    if checked == 0 {
        eprintln!("Hinweis: keine echten Dateien, Test übersprungen");
    } else {
        eprintln!("{checked} Kerzen aus {} Dateien geprüft", all.len());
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
            let unit = t.units() as i128 * 10i128.pow(axis.decimals - t.decimals());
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

/// Beweis 9, Teil TWS: Tabelle für den Vergleich mit dem Fadenkreuz der
/// TWS, von Hand gestartet (`-- --ignored --nocapture tws_table`). Je
/// Instrument die erste und letzte Kerze einer Sitzung und eine weitere;
/// Zeit in Börsenzeit und in Berlin, wie die TWS sie zeigen kann. Die
/// Ausgabe enthält Kurse und gehört nicht ins Repo.
#[test]
#[ignore = "von Hand: Tabelle für den Vergleich mit der TWS"]
fn tws_table() {
    let picks: [(&str, [usize; 3]); 3] = [
        ("SPY_5m_20261128T000000Z.json", [1482, 1559, 1580]),
        ("RTYZ6_5m_20261130T075107Z.json", [1286, 1287, 1000]),
        ("VXZ6_5m_20261130T075100Z.json", [1268, 1269, 1000]),
    ];
    let berlin = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
    let all = fixtures();
    for (file, idx) in picks {
        let Some((_, f)) = all.iter().find(|(n, _)| n == file) else {
            eprintln!("Hinweis: {file} fehlt");
            continue;
        };
        let bars = &f.bars;
        let tz = f.instrument.exchange_time_zone().unwrap();
        let index = TimeIndex::new(bars, tz, f.bar_size.seconds());
        let tick = Tick::of(f.instrument.min_tick);
        println!("{} {}", f.instrument.local_symbol, f.bar_size.as_str());
        for i in idx {
            let v = Viewport::with_left_edge(i as f64 - 10.0, 8.0, 0.0, 1.0, plot(800), 1.0);
            let col = hit(bars, &v, 84.5).unwrap();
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
}
