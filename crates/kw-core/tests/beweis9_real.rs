//! Beweis 9, Teil Rohwerte (Plan S4): Für jede Kerze jeder lokalen Datei
//! unter `fixtures/real/` zeigt das Fadenkreuz genau die Rohwerte der Datei
//! mit den Stellen aus S4 und die Zeit in Börsenzeit; ebenso jede Spalte aus
//! vier Kerzen. Fehlt der Ordner, wird der Test mit Hinweis übersprungen.
//!
//! Unabhängig vom Weg der App (Codex S4 R1 und R2):
//! - Zeit, Zone und minTick kommen aus dem JSON-Baum (`serde_json::Value`),
//!   nicht aus [`kw_core::Fixture`]; die Zone über `jiff` direkt, nicht über
//!   den Zonen-Abgleich der App.
//! - Die erwarteten Werte entstehen aus den Zahlentexten der Datei: auf die
//!   S4-Stellen mit Nullen aufgefüllt, bei mehr als 8 Stellen als
//!   Dezimaltext kaufmännisch gerundet (ab 5 weg von null). Verglichen wird
//!   Zeichen für Zeichen.
//! - Verglichen wird mit den Texten, die `chart_scene` zeichnet, auch für
//!   zusammengefasste Spalten und in einem Fenster der Mindestgröße, wo
//!   Werte und Zeit in mehreren Zeilen stehen.
//! - Die Zeit entsteht über `jiff::Zoned::strftime`, nicht über die
//!   Zeitachse.
//!
//! Der zweite Teil, der Vergleich mit dem Fadenkreuz der TWS, ist eine
//! Sichtprüfung am Bildschirm ([`tws_table`]).

use std::path::Path;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::chart::{ChartLayout, Decor, chart_scene, min_window_logical, price_chars};
use kw_core::crosshair::{hit, legend, legend_part_chars};
use kw_core::decimal::parse_units;
use kw_core::price_axis::price_axis;
use kw_core::{Fixture, Navigator, PlotRect, TextMetrics, TextStyle, Tick, TimeIndex, Viewport};
use serde_json::Value;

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

/// Dezimaltext mit genau `d` Stellen: aufgefüllt, oder bei mehr Stellen
/// kaufmännisch gerundet (erste weggelassene Ziffer ab 5: Betrag + 1).
/// Nie „-0.00“.
fn expected_text(token: &str, d: u32) -> String {
    let (neg, digits, scale) = decimal_token(token);
    let mut all: Vec<u8> = digits.into_bytes();
    if scale <= d {
        all.extend(std::iter::repeat_n(b'0', (d - scale) as usize));
    } else {
        let drop = (scale - d) as usize;
        let up = all.len() >= drop && all[all.len() - drop] >= b'5';
        all.truncate(all.len().saturating_sub(drop));
        if up {
            let mut k = all.len();
            loop {
                if k == 0 {
                    all.insert(0, b'1');
                    break;
                }
                k -= 1;
                if all[k] == b'9' {
                    all[k] = b'0';
                } else {
                    all[k] += 1;
                    break;
                }
            }
        }
    }
    let d = d as usize;
    if all.len() <= d {
        let lead = d + 1 - all.len();
        all.splice(0..0, std::iter::repeat_n(b'0', lead));
    }
    let mut text = String::from_utf8(all).unwrap();
    if d > 0 {
        text.insert(text.len() - d, '.');
    }
    let zero = text.bytes().all(|b| b == b'0' || b == b'.');
    if neg && !zero {
        text.insert(0, '-');
    }
    text
}

/// Zahlentexte nach jedem `"key"` in `text`, Leerraum um den Doppelpunkt
/// erlaubt.
fn tokens_after(text: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    text.match_indices(&pat)
        .filter_map(|(i, _)| {
            let rest = text[i + pat.len()..].trim_start().strip_prefix(':')?;
            Some(
                rest.trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                    .collect(),
            )
        })
        .collect()
}

/// Die Zahlentexte `open`, `high`, `low`, `close` jeder Kerze.
fn raw_tokens(text: &str) -> Vec<[String; 4]> {
    let start = text.find("\"bars\"").expect("bars");
    let open = start + text[start..].find('[').unwrap();
    let close = open + text[open..].find(']').unwrap();
    let bars = &text[open..close];
    let [o, h, l, c] = ["open", "high", "low", "close"].map(|k| tokens_after(bars, k));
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
fn expected_time(tz: &TimeZone, t: i64) -> String {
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

/// Zeitraum von `from` bis `to`: gleicher Tag und gleiche Zone
/// „Tag Zeit – Zeit Zone“, sonst beide ganz.
fn expected_range(from: &str, to: &str) -> String {
    if from == to {
        return from.to_string();
    }
    if from[..11] == to[..11] && from[17..] == to[17..] {
        format!("{} – {}", &from[..17], &to[12..])
    } else {
        format!("{from} – {to}")
    }
}

fn plot(width: u32) -> PlotRect {
    PlotRect {
        x0: 0,
        y0: 0,
        width,
        height: 600,
    }
}

/// Werte- und Zeittext des Fadenkreuzes, wie `chart_scene` sie zeichnet:
/// die Zeilen der Werte (Ausschnitt = Fläche) und der Zeit (Ausschnitt in
/// der unteren Hälfte), je mit Leerzeichen verbunden.
fn shown(scene: &kw_core::Scene, layout: &ChartLayout) -> (String, String) {
    let cross: Vec<&kw_core::Label> = scene
        .labels
        .iter()
        .filter(|l| l.style == TextStyle::Crosshair)
        .collect();
    let join = |pick: &dyn Fn(&kw_core::Label) -> bool| {
        cross
            .iter()
            .filter(|l| pick(l))
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    (
        join(&|l| l.clip == layout.plot),
        join(&|l| l.clip.x0 == 0 && l.clip.y0 > layout.plot.height as i32 / 2),
    )
}

/// Erwartete Werte „O … H … L … C …“ aus den Zahlentexten mit den Stellen
/// aus S4: max(Stellen von minTick, Stellen der vier Texte), höchstens 8.
fn expected_legend(raw: [&str; 4], tick_decimals: u32) -> (String, u32) {
    let actual = raw.iter().map(|t| decimal_token(t).2).max().unwrap();
    let d = tick_decimals.max(actual).min(8);
    let parts: Vec<String> = ["O", "H", "L", "C"]
        .iter()
        .zip(raw)
        .map(|(k, t)| format!("{k} {}", expected_text(t, d)))
        .collect();
    (parts.join(" "), d)
}

/// Leerraum zusammenfassen, damit Zeilenumbrüche und Doppelabstände nicht zählen.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn decimal_tokens_pad_and_round_as_written() {
    assert_eq!(expected_text("2687.8", 1), "2687.8");
    assert_eq!(expected_text("2687.0", 1), "2687.0");
    assert_eq!(expected_text("22.9", 2), "22.90");
    assert_eq!(expected_text("1e-7", 8), "0.00000010");
    assert_eq!(expected_text("1.5E2", 0), "150");
    assert_eq!(expected_text("0.05", 2), "0.05");
    // Codex S4 R2: gerundet wird der Text, nicht der f64.
    assert_eq!(expected_text("20000000.000000264", 8), "20000000.00000026");
    assert_eq!(expected_text("10.000000085", 8), "10.00000009");
    assert_eq!(expected_text("9.999999995", 8), "10.00000000");
    assert_eq!(expected_text("-0.000000004", 8), "0.00000000");
    assert_eq!(expected_text("-1.000000005", 8), "-1.00000001");
    assert_eq!(
        decimal_token("100000000.00000001"),
        (false, "10000000000000001".into(), 8)
    );
    assert_eq!(
        tokens_after(r#"{"open" : 10, "open":-2.5e3}"#, "open"),
        ["10", "-2.5e3"]
    );
    assert_eq!(
        expected_range("Mo 23.11.26 18:45 CST", "Mo 23.11.26 19:15 CST"),
        "Mo 23.11.26 18:45 – 19:15 CST"
    );
}

#[test]
fn crosshair_shows_the_raw_values_and_exchange_time() {
    let all = fixtures_with_text();
    let (mut checked, mut columns, mut wrapped) = (0, 0, 0);
    for (name, f, text) in &all {
        let bars = &f.bars;
        let tree: Value = serde_json::from_str(text).unwrap();
        let jbars = tree["bars"].as_array().unwrap();
        assert_eq!(jbars.len(), bars.len(), "{name}");
        let times: Vec<i64> = jbars.iter().map(|b| b["time"].as_i64().unwrap()).collect();
        let tz = TimeZone::get(tree["instrument"]["time_zone"].as_str().unwrap()).unwrap();
        let tick_token = &tokens_after(text, "min_tick")[0];
        assert_eq!(
            tick_token.parse::<f64>().unwrap(),
            tree["instrument"]["min_tick"].as_f64().unwrap()
        );
        let tick_decimals = decimal_token(tick_token).2;
        let raw = raw_tokens(text);
        assert_eq!(raw.len(), bars.len(), "{name}");
        for (i, r) in raw.iter().enumerate() {
            for (k, key) in ["open", "high", "low", "close"].into_iter().enumerate() {
                let v = r[k].parse::<f64>().unwrap();
                assert_eq!(v, jbars[i][key].as_f64().unwrap(), "{name}: {}", r[k]);
            }
        }
        // Weg der App: Zone, Tick, Zeitachse, Szene.
        let tick = Tick::of(f.instrument.min_tick);
        assert!(tick.is_some(), "{name}: Tick {}", f.instrument.min_tick);
        let app_tz = f.instrument.exchange_time_zone().unwrap();
        let index = TimeIndex::new(bars, app_tz, f.bar_size.seconds());
        let decor = Decor {
            index: &index,
            tick,
            metrics: METRICS,
        };
        let pc = price_chars(bars, tick);
        let layout = ChartLayout::new(1400, 700, 1.0, METRICS, pc);

        // Jede Kerze einzeln: 8 px je Kerze, Kerze i mit Mitte bei 84.
        for (i, (b, r)) in bars.iter().zip(&raw).enumerate() {
            let v = Viewport::with_left_edge(
                i as f64 - 10.0,
                8.0,
                b.low - 1.0,
                b.high + 1.0,
                layout.plot,
                1.0,
            );
            let scene = chart_scene(bars, &v, &layout, decor, Some((84.5, 300.5)));
            let (legend_text, time_text) = shown(&scene, &layout);
            let (want, _) = expected_legend([&r[0], &r[1], &r[2], &r[3]], tick_decimals);
            assert_eq!(words(&legend_text), want, "{name}: Kerze {i}");
            assert_eq!(time_text, expected_time(&tz, times[i]), "{name}: Kerze {i}");
            checked += 1;
        }

        // Vier Kerzen je Spalte (0,25 px), über die ganze Datei, in einem
        // großen Fenster und in der Mindestgröße (Werte und Zeit mehrzeilig).
        let (wl, hl) = min_window_logical(
            pc,
            legend_part_chars(bars, tick),
            index.crosshair_line_chars(),
            METRICS,
        );
        let small = ChartLayout::new(wl.ceil() as u32, hl.ceil() as u32, 1.0, METRICS, pc);
        for layout in [layout, small] {
            let cols = layout.plot.width as usize;
            let y = f64::from(layout.plot.height) / 2.0 + 0.5;
            for start in (0..bars.len()).step_by(4 * cols) {
                let v = Viewport::with_left_edge(start as f64, 0.25, 0.0, 1.0, layout.plot, 1.0);
                for c in 0..cols {
                    let (first, last) = (start + 4 * c, start + 4 * c + 3);
                    if last >= bars.len() {
                        break;
                    }
                    let scene = chart_scene(bars, &v, &layout, decor, Some((c as f64 + 0.5, y)));
                    let (legend_text, time_text) = shown(&scene, &layout);
                    let group = first..=last;
                    let by = |key: &str, better: fn(f64, f64) -> bool, k: usize| {
                        let mut best = first;
                        for i in group.clone() {
                            let x = jbars[i][key].as_f64().unwrap();
                            if better(x, jbars[best][key].as_f64().unwrap()) {
                                best = i;
                            }
                        }
                        raw[best][k].as_str()
                    };
                    let high = by("high", |a, b| a > b, 1);
                    let low = by("low", |a, b| a < b, 2);
                    let (want, _) =
                        expected_legend([&raw[first][0], high, low, &raw[last][3]], tick_decimals);
                    assert_eq!(words(&legend_text), want, "{name}: Kerzen {first}–{last}");
                    let range = expected_range(
                        &expected_time(&tz, times[first]),
                        &expected_time(&tz, times[last]),
                    );
                    assert_eq!(time_text, range, "{name}: Kerzen {first}–{last}");
                    columns += 1;
                    wrapped += usize::from(
                        scene
                            .labels
                            .iter()
                            .filter(|l| l.style == TextStyle::Crosshair && l.clip.x0 == 0)
                            .filter(|l| l.clip.y0 > layout.plot.height as i32 / 2)
                            .count()
                            == 2,
                    );
                }
            }
        }
    }
    if checked == 0 {
        eprintln!("Hinweis: keine echten Dateien, Test übersprungen");
    } else {
        eprintln!(
            "{checked} Kerzen und {columns} Spalten aus {} Dateien geprüft, \
             {wrapped} Zeiten zweizeilig",
            all.len()
        );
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
/// Instrument (Symbol und Kerzengröße, die Datei mit den meisten Kerzen)
/// die letzte Kerze vor der letzten Sitzungslücke, die erste danach und
/// eine aus der Mitte; Zeit in Börsenzeit und in Berlin, wie die TWS sie
/// zeigen kann. Fehlt ein Instrument oder eine Lücke, scheitert der Test
/// (Codex S4 R2). Die Ausgabe enthält Kurse und gehört nicht ins Repo.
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
            .max_by_key(|(_, f)| f.bars.len())
        else {
            missing.push(format!("{symbol} {size}: keine Datei"));
            continue;
        };
        let bars = &f.bars;
        let secs = f.bar_size.seconds();
        let Some(s) = (1..bars.len())
            .rev()
            .find(|&i| bars[i].time - bars[i - 1].time > secs)
        else {
            missing.push(format!("{symbol} {size}: keine Sitzungslücke"));
            continue;
        };
        let tz = f.instrument.exchange_time_zone().unwrap();
        let index = TimeIndex::new(bars, tz, secs);
        let tick = Tick::of(f.instrument.min_tick);
        println!("{} {}", f.instrument.local_symbol, f.bar_size.as_str());
        for i in [s - 1, s, s / 2] {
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
