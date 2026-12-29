//! Beweis 9, Teil Rohwerte (Plan S4): Für jede Kerze jeder lokalen Datei
//! unter `fixtures/real/` zeigt das Fadenkreuz genau die Rohwerte der Datei
//! mit den Stellen aus S4 und die Zeit in Börsenzeit; ebenso jede Spalte aus
//! bis zu vier Kerzen. Fehlt der Ordner, wird der Test mit Hinweis
//! übersprungen (`cargo test -p kerzen-watch beweis9 -- --nocapture`).
//!
//! **Gezeigt** wird über den Weg der App (Codex S4 R3): [`Chart::from_json`],
//! [`Axes::new`], [`Axes::layout`], [`Axes::decor`] und `chart_scene`, mit
//! einem Preisbereich wie im Fenster (`fit_prices`), also mit gezeichneten
//! Kerzen.
//!
//! **Erwartet** wird unabhängig davon (Codex S4 R1 bis R3):
//! - Zeit, Zone, minTick und die Zahlentexte kommen aus dem Dateitext über
//!   eigene serde-Strukturen (`RawValue` je Feld und Kerze), nicht aus
//!   [`kw_core::Fixture`]. Die Zone über eine eigene Tabelle der
//!   IB-Kurznamen und `jiff`, nicht über den Abgleich der App.
//! - Werte entstehen aus den Zahlentexten: auf die S4-Stellen aufgefüllt,
//!   bei mehr als 8 Stellen als Dezimaltext kaufmännisch gerundet. Hoch und
//!   Tief einer Spalte werden als Dezimaltexte verglichen. Verglichen wird
//!   Zeichen für Zeichen.
//! - Die Zeit entsteht über `jiff::Zoned::strftime`.
//! - Geprüft werden auch Lage und Ausschnitt jedes Texts des Fadenkreuzes,
//!   der Preis an der Maus, die senkrechte Linie in der Spalte der
//!   gezeichneten Kerze, und dass zweizeilige Zeiten vorkommen.

use std::cmp::Ordering;
use std::path::Path;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::chart::ui_width;
use kw_core::geometry::Face;
use kw_core::{ChartLayout, Ink, Label, Scene, TextMetrics, TextStyle, Viewport, chart_scene};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::chart::{Axes, Chart};

/// Textmaße der mitgelieferten Schrift wie im Fenster, einmal gemessen.
fn metrics() -> TextMetrics {
    static M: std::sync::OnceLock<TextMetrics> = std::sync::OnceLock::new();
    *M.get_or_init(kw_render::metrics)
}

#[derive(Deserialize)]
struct RawFile {
    instrument: RawInstrument,
    bar_size: String,
    bars: Vec<RawBar>,
}

impl RawFile {
    /// Tages- und Wochenkerzen: Das Fadenkreuz zeigt nur das Datum.
    fn dated(&self) -> bool {
        matches!(self.bar_size.as_str(), "1d" | "1w")
    }
}

#[derive(Deserialize)]
struct RawInstrument {
    time_zone: String,
    min_tick: Box<RawValue>,
}

#[derive(Deserialize)]
struct RawBar {
    time: i64,
    open: Box<RawValue>,
    high: Box<RawValue>,
    low: Box<RawValue>,
    close: Box<RawValue>,
}

/// Eine Zahl, wie sie in der Datei steht: (negativ, Ziffern ohne führende
/// Nullen, Nachkommastellen ohne Endnullen). `2687.80` → (false, „26878“,
/// 1), `1e-7` → (false, „1“, 7).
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
    if digits.is_empty() {
        return (false, "0".into(), 0);
    }
    (neg, digits, scale as u32)
}

/// Vergleicht zwei Zahlentexte als Dezimalzahlen.
fn cmp_decimal(a: &str, b: &str) -> Ordering {
    let (na, da, sa) = decimal_token(a);
    let (nb, db, sb) = decimal_token(b);
    let scale = sa.max(sb);
    let widen = |d: String, s: u32| {
        let mut d = d;
        d.extend(std::iter::repeat_n('0', (scale - s) as usize));
        d
    };
    let (da, db) = (widen(da, sa), widen(db, sb));
    let magnitude = da.len().cmp(&db.len()).then_with(|| da.cmp(&db));
    match (na, nb) {
        (false, false) => magnitude,
        (true, true) => magnitude.reverse(),
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
    }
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

/// Börsenzeitzone aus dem Namen, den IB meldet: eigene Tabelle der
/// Kurznamen und Windows-Namen (ohne Rand, Groß- und Kleinschreibung egal),
/// sonst der IANA-Name selbst.
fn oracle_zone(name: &str) -> TimeZone {
    let key = name.trim().to_ascii_uppercase();
    let iana = match key.as_str() {
        "EST" | "EDT" | "EST5EDT" | "US/EASTERN" | "EASTERN STANDARD TIME" => "America/New_York",
        "CST" | "CDT" | "CST6CDT" | "US/CENTRAL" | "CENTRAL STANDARD TIME" => "America/Chicago",
        "MST" | "MDT" | "MOUNTAIN STANDARD TIME" => "America/Denver",
        "PST" | "PDT" | "PACIFIC STANDARD TIME" => "America/Los_Angeles",
        "GMT STANDARD TIME" => "Europe/London",
        "W. EUROPE STANDARD TIME" => "Europe/Berlin",
        "ROMANCE STANDARD TIME" => "Europe/Paris",
        _ => name.trim(),
    };
    TimeZone::get(iana).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Datum, Uhrzeit und Zone unabhängig formatiert, Wochentag deutsch; bei
/// Tages- und Wochenkerzen (`dated`) nur „Tag Datum“.
fn expected_time(tz: &TimeZone, t: i64, dated: bool) -> String {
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
    if dated {
        return format!("{day} {}", z.strftime("%d.%m.%y"));
    }
    format!("{day} {}", z.strftime("%d.%m.%y %H:%M %Z"))
}

/// Zeitraum von `from` bis `to`: gleicher Tag und gleiche Zone
/// „Tag Zeit – Zeit Zone“, sonst beide ganz; ein reines Datum immer ganz.
fn expected_range(from: &str, to: &str) -> String {
    if from == to {
        return from.to_string();
    }
    if from.len() > 17 && to.len() > 17 && from[..11] == to[..11] && from[17..] == to[17..] {
        format!("{} – {}", &from[..17], &to[12..])
    } else {
        format!("{from} – {to}")
    }
}

/// Teile je Zweiunddreißigstel aus dem Tick als Text, unabhängig vom Kern:
/// `0.03125` → 1, `0.015625` → 2, `0.0078125` → 4, `0.00390625` → 8;
/// sonst `None` (Paket „ZN-Preisformat“).
fn parts_of(tick: &str) -> Option<u32> {
    let (neg, digits, scale) = decimal_token(tick);
    (!neg)
        .then_some(())
        .and((5..=8u32).find(|k| scale == *k && digits == 5u64.pow(*k).to_string()))
        .map(|k| 1 << (k - 5))
}

/// `112'16.5` aus einem Dezimaltext, wenn er genau auf einem Teil liegt,
/// in ganzen Zahlen gerechnet; sonst `None`.
fn expected_thirty_seconds(token: &str, parts: u32) -> Option<String> {
    let (neg, digits, scale) = decimal_token(token);
    let per_point = 32 * u128::from(parts);
    let num = digits.parse::<u128>().ok()?.checked_mul(per_point)?;
    let den = 10u128.checked_pow(scale)?;
    if num % den != 0 {
        return None;
    }
    let n = num / den;
    let (points, rest) = (n / per_point, n % per_point);
    let (whole, part) = (rest / u128::from(parts), rest % u128::from(parts));
    let fraction = if part == 0 {
        String::new()
    } else {
        let x = format!("{:03}", part * 1000 / u128::from(parts));
        format!(".{}", x.trim_end_matches('0'))
    };
    let sign = if neg && n > 0 { "-" } else { "" };
    Some(format!("{sign}{points}'{whole:02}{fraction}"))
}

/// Preis aus `112'16.5`.
fn parse_thirty_seconds(text: &str) -> Option<f64> {
    let (neg, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (points, rest) = body.split_once('\'')?;
    let whole = rest.split('.').next()?;
    if whole.len() != 2 {
        return None;
    }
    let v = points.parse::<f64>().ok()? + rest.parse::<f64>().ok()? / 32.0;
    Some(if neg { -v } else { v })
}

/// Erwartete Werte „O … H … L … C …“ mit den Stellen aus S4:
/// max(Stellen von minTick, Stellen der vier Texte), höchstens 8. Bei
/// Anleihe-Futures in Zweiunddreißigsteln, wenn alle vier genau auf einem
/// Teil liegen.
fn expected_legend(raw: [&str; 4], tick_decimals: u32, parts: Option<u32>) -> String {
    let keys = ["O", "H", "L", "C"];
    if let Some(texts) = parts.and_then(|p| {
        raw.iter()
            .map(|t| expected_thirty_seconds(t, p))
            .collect::<Option<Vec<_>>>()
    }) {
        return keys
            .iter()
            .zip(texts)
            .map(|(k, t)| format!("{k} {t}"))
            .collect::<Vec<_>>()
            .join(" ");
    }
    let actual = raw.iter().map(|t| decimal_token(t).2).max().unwrap();
    let d = tick_decimals.max(actual).min(8);
    ["O", "H", "L", "C"]
        .iter()
        .zip(raw)
        .map(|(k, t)| format!("{k} {}", expected_text(t, d)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Leerraum zusammenfassen: Zeilenumbrüche und Doppelabstände zählen nicht.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Was das Fadenkreuz in der Szene zeigt.
struct Shown {
    legend: String,
    time: String,
    time_lines: usize,
    price: Option<String>,
    /// Spalte der senkrechten Linie.
    line_x: Option<i32>,
}

/// Liest die Texte des Fadenkreuzes und prüft ihre Lage: jeder ganz in
/// seinem Ausschnitt und im Fenster, keine zwei übereinander. Die
/// Buchstaben vor den Werten der Kerze sind zurückgenommen, gehören aber
/// dazu.
fn shown(scene: &Scene, layout: &ChartLayout, w: u32, h: u32) -> Shown {
    let cross: Vec<&Label> = scene
        .labels
        .iter()
        .filter(|l| {
            l.style == TextStyle::Crosshair
                || (l.clip == layout.plot && ["O", "H", "L", "C"].contains(&l.text.as_str()))
        })
        .collect();
    let box_h = i64::from(layout.box_h);
    let rect = |l: &Label| {
        let (x, y) = (i64::from(l.left), i64::from(l.top));
        let width = match l.face {
            Face::Mono => i64::from(metrics().box_width(&l.text, layout.scale)),
            face => ui_width(&l.text, face, layout.scale).ceil() as i64,
        };
        (x, y, x + width, y + box_h)
    };
    for l in &cross {
        let (x0, y0, x1, y1) = rect(l);
        let c = l.clip;
        let (cx0, cy0) = (i64::from(c.x0), i64::from(c.y0));
        let (cx1, cy1) = (cx0 + i64::from(c.width), cy0 + i64::from(c.height));
        assert!(
            x0 >= cx0.max(0)
                && x1 <= cx1.min(i64::from(w))
                && y0 >= cy0.max(0)
                && y1 <= cy1.min(i64::from(h)),
            "{l:?} ragt aus {c:?} oder dem Fenster {w}×{h}"
        );
    }
    for (k, a) in cross.iter().enumerate() {
        for b in &cross[k + 1..] {
            let (a0, a1) = (rect(a), rect(b));
            let apart = a0.2 <= a1.0 || a1.2 <= a0.0 || a0.3 <= a1.1 || a1.3 <= a0.1;
            assert!(apart, "{} über {}", a.text, b.text);
        }
    }
    let plot = layout.plot;
    let join = |pick: &dyn Fn(&Label) -> bool| -> (String, usize) {
        let picked: Vec<&str> = cross
            .iter()
            .filter(|l| pick(l))
            .map(|l| l.text.as_str())
            .collect();
        (picked.join(" "), picked.len())
    };
    let (legend, _) = join(&|l| l.clip == plot);
    let (time, time_lines) =
        join(&|l| l.clip.x0 == 0 && l.clip.y0 > plot.y0 + plot.height as i32 / 2);
    let price = cross
        .iter()
        .find(|l| l.clip.x0 > plot.x0 + plot.width as i32)
        .map(|l| l.text.clone());
    let line_x = scene
        .overlays
        .iter()
        .find(|o| o.ink == Ink::Crosshair && o.w == 1)
        .map(|o| o.x);
    Shown {
        legend,
        time,
        time_lines,
        price,
        line_x,
    }
}

/// Eine Datei: Text, unabhängig gelesener Inhalt, Chart der App.
struct Case {
    name: String,
    raw: RawFile,
    chart: Chart,
}

fn cases() -> Vec<Case> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/real");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Hinweis: {} fehlt, Test übersprungen", dir.display());
            return Vec::new();
        }
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    let mut out: Vec<Case> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let raw: RawFile = serde_json::from_str(&text).unwrap();
            let chart = Chart::from_json(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            Case { name, raw, chart }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Prüft eine Szene gegen die Erwartung für die Kerzen `first..=last`.
#[allow(clippy::too_many_arguments)]
fn check(
    case: &Case,
    tz: &TimeZone,
    tick_decimals: u32,
    scene: &Scene,
    layout: &ChartLayout,
    (w, h): (u32, u32),
    view: &Viewport,
    (first, last): (usize, usize),
    (x, y): (f64, f64),
) -> usize {
    let raw = &case.raw.bars;
    let s = shown(scene, layout, w, h);
    let at = format!("{}: Kerzen {first}–{last}", case.name);
    // Hoch und Tief als Dezimaltexte; bei Gleichstand die erste.
    let mut high = raw[first].high.get();
    let mut low = raw[first].low.get();
    for b in &raw[first..=last] {
        if cmp_decimal(b.high.get(), high) == Ordering::Greater {
            high = b.high.get();
        }
        if cmp_decimal(b.low.get(), low) == Ordering::Less {
            low = b.low.get();
        }
    }
    let parts = parts_of(case.raw.instrument.min_tick.get());
    let want = expected_legend(
        [raw[first].open.get(), high, low, raw[last].close.get()],
        tick_decimals,
        parts,
    );
    assert_eq!(words(&s.legend), want, "{at}");
    let dated = case.raw.dated();
    let range = expected_range(
        &expected_time(tz, raw[first].time, dated),
        &expected_time(tz, raw[last].time, dated),
    );
    assert_eq!(s.time, range, "{at}");
    // Senkrechte Linie in der Spalte der Maus, dort ist eine Kerze gezeichnet.
    let col = x.floor() as i32;
    assert_eq!(s.line_x, Some(col), "{at}");
    assert!(
        scene
            .rects
            .iter()
            .any(|r| r.x <= col && col < r.x + r.w as i32),
        "{at}: keine Kerze in Spalte {col}"
    );
    // Preis an der Maus: Mitte der Zeile, Stellen des Ticks.
    let price = s.price.unwrap_or_else(|| panic!("{at}: kein Preis"));
    let row = f64::from(y.floor() as i32 - layout.plot.y0);
    let (lo, hi) = (view.price_lo, view.price_hi);
    let per_row = (hi - lo) / f64::from(layout.plot.height);
    let want_price = hi - (row + 0.5) * per_row;
    // Eine halbe Zeile Spiel, dazu die Rundung auf die Stellen des Ticks
    // bzw. auf einen Teil eines Zweiunddreißigstels.
    let rounding = match parts {
        Some(p) => 0.5 / f64::from(32 * p),
        None => 0.5 * 10f64.powi(-(tick_decimals as i32)),
    };
    let slack = per_row / 2.0 + rounding + 1e-9;
    let value = match parts {
        Some(_) => parse_thirty_seconds(&price),
        None => price.parse::<f64>().ok(),
    };
    let value = value.unwrap_or_else(|| panic!("{at}: Preis {price} unlesbar"));
    assert!(
        (value - want_price).abs() <= slack,
        "{at}: Preis {price} statt etwa {want_price}"
    );
    if parts.is_none() {
        assert_eq!(decimal_places(&price), tick_decimals, "{at}: {price}");
    }
    s.time_lines
}

/// Nachkommastellen eines angezeigten Texts.
fn decimal_places(text: &str) -> u32 {
    text.split_once('.').map_or(0, |(_, f)| f.len() as u32)
}

#[test]
fn oracle_writes_bond_prices_in_thirty_seconds() {
    assert_eq!(parts_of("0.015625"), Some(2));
    assert_eq!(parts_of("0.03125"), Some(1));
    assert_eq!(parts_of("0.00390625"), Some(8));
    assert_eq!(parts_of("0.25"), None);
    assert_eq!(parts_of("0.01"), None);
    assert_eq!(
        expected_thirty_seconds("112.515625", 2).as_deref(),
        Some("112'16.5")
    );
    assert_eq!(
        expected_thirty_seconds("112.5", 2).as_deref(),
        Some("112'16")
    );
    assert_eq!(
        expected_thirty_seconds("103.00390625", 8).as_deref(),
        Some("103'00.125")
    );
    assert_eq!(expected_thirty_seconds("112.51", 2), None);
    assert_eq!(
        expected_legend(["112.5", "112.53125", "112.5", "112.515625"], 6, Some(2)),
        "O 112'16 H 112'17 L 112'16 C 112'16.5"
    );
    assert_eq!(
        expected_legend(["112.5", "112.53125", "112.5", "112.51"], 6, Some(2)),
        "O 112.500000 H 112.531250 L 112.500000 C 112.510000"
    );
    assert_eq!(parse_thirty_seconds("112'16.5"), Some(112.515625));
    assert_eq!(parse_thirty_seconds("112'16"), Some(112.5));
    assert_eq!(parse_thirty_seconds("112.5"), None);
}

#[test]
fn oracle_helpers_round_and_compare_as_written() {
    assert_eq!(expected_text("2687.8", 1), "2687.8");
    assert_eq!(expected_text("22.9", 2), "22.90");
    assert_eq!(expected_text("1e-7", 8), "0.00000010");
    assert_eq!(expected_text("1.5E2", 0), "150");
    assert_eq!(expected_text("20000000.000000264", 8), "20000000.00000026");
    assert_eq!(expected_text("10.000000085", 8), "10.00000009");
    assert_eq!(expected_text("10.0000000849999999", 8), "10.00000008");
    assert_eq!(expected_text("9.999999995", 8), "10.00000000");
    assert_eq!(expected_text("-0.000000004", 8), "0.00000000");
    assert_eq!(expected_text("-1.000000005", 8), "-1.00000001");
    assert_eq!(cmp_decimal("1", "1.00000000000000001"), Ordering::Less);
    assert_eq!(cmp_decimal("2687.80", "2687.8"), Ordering::Equal);
    assert_eq!(cmp_decimal("-2", "-1.5"), Ordering::Less);
    assert_eq!(cmp_decimal("-0", "0"), Ordering::Equal);
    assert_eq!(
        expected_range("Mo 23.11.26 18:45 CST", "Mo 23.11.26 19:15 CST"),
        "Mo 23.11.26 18:45 – 19:15 CST"
    );
    // Tageskerzen: Datum ohne Uhrzeit, ein Zeitraum immer ganz.
    let chicago = TimeZone::get("America/Chicago").unwrap();
    let friday = expected_time(&chicago, 1_795_759_200, true);
    assert_eq!(friday, "Fr 27.11.26");
    assert_eq!(
        expected_range("Mo 23.11.26", &friday),
        "Mo 23.11.26 – Fr 27.11.26"
    );
    // Eigene Zonentabelle: Windows-Name und Kurzname wie die App, nie die
    // feste Zone EST der Datenbank.
    let summer = Timestamp::from_second(1_783_000_000).unwrap();
    for name in ["Eastern Standard Time", "EST", "US/Eastern", " est5edt "] {
        assert_eq!(oracle_zone(name).to_offset(summer).seconds(), -4 * 3600);
    }
    // Schlüssel mit Escape und Leerraum werden wie in JSON gelesen.
    let raw: RawBar =
        serde_json::from_str(r#"{"time": 1, "open" : 10, "high":1.5e1, "low": 9, "close": 10.50}"#)
            .unwrap();
    assert_eq!((raw.open.get(), raw.close.get()), ("10", "10.50"));
}

#[test]
fn crosshair_shows_the_raw_values_and_exchange_time() {
    let all = cases();
    let (mut single, mut columns, mut wrapped) = (0, 0, 0);
    for case in &all {
        let (raw, chart) = (&case.raw, &case.chart);
        let bars = &chart.bars;
        assert_eq!(raw.bars.len(), bars.len(), "{}", case.name);
        let tz = oracle_zone(&raw.instrument.time_zone);
        let tick_decimals = decimal_token(raw.instrument.min_tick.get()).2;
        let axes = Axes::new(chart, metrics());
        let fit = |mut v: Viewport| {
            v.fit_prices(bars, chart.min_tick);
            v
        };

        // Jede Kerze einzeln: 8 px je Kerze, Kerze i mit Mitte bei 84.
        let (w, h) = (1400, 700);
        let layout = axes.layout(w, h, 1.0);
        let mouse = (84.5, 300.5);
        for i in 0..bars.len() {
            let v = fit(Viewport::with_left_edge(
                i as f64 - 10.0,
                8.0,
                0.0,
                1.0,
                layout.plot,
                1.0,
            ));
            let scene = chart_scene(bars, &v, &layout, axes.decor(), Some(mouse));
            check(
                case,
                &tz,
                tick_decimals,
                &scene,
                &layout,
                (w, h),
                &v,
                (i, i),
                mouse,
            );
            single += 1;
        }

        // Bis zu vier Kerzen je Spalte (0,25 px), über die ganze Datei samt
        // letzter, angebrochener Spalte, im großen Fenster und in der
        // Mindestgröße (Werte und Zeit mehrzeilig).
        let (wl, hl) = axes.min_window;
        let small = (wl.ceil() as u32, hl.ceil() as u32);
        for (w, h) in [(w, h), small] {
            let layout = axes.layout(w, h, 1.0);
            let cols = layout.plot.width as usize;
            let y = f64::from(layout.plot.height) / 2.0 + 0.5;
            for start in (0..bars.len()).step_by(4 * cols) {
                let v = fit(Viewport::with_left_edge(
                    start as f64,
                    0.25,
                    0.0,
                    1.0,
                    layout.plot,
                    1.0,
                ));
                for c in 0..cols {
                    let first = start + 4 * c;
                    if first >= bars.len() {
                        break;
                    }
                    let last = (first + 3).min(bars.len() - 1);
                    let mouse = (c as f64 + 0.5, y);
                    let scene = chart_scene(bars, &v, &layout, axes.decor(), Some(mouse));
                    let lines = check(
                        case,
                        &tz,
                        tick_decimals,
                        &scene,
                        &layout,
                        (w, h),
                        &v,
                        (first, last),
                        mouse,
                    );
                    columns += 1;
                    wrapped += usize::from(lines == 2);
                }
            }
        }
    }
    if all.is_empty() {
        eprintln!("Hinweis: keine echten Dateien, Test übersprungen");
        return;
    }
    // Die Mindestgröße bricht Zeiträume über zwei Tage um; das muss
    // vorgekommen sein (Codex S4 R3).
    assert!(wrapped > 0, "keine zweizeilige Zeit geprüft");
    eprintln!(
        "{single} Kerzen und {columns} Spalten aus {} Dateien geprüft, \
         {wrapped} Zeiten zweizeilig",
        all.len()
    );
}
