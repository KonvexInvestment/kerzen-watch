//! Darstellung der Reihe (Charttypen): Kerzen, Balken, Linie, Fläche und
//! Heikin-Ashi.
//!
//! - **Kerzen:** wie [`geometry::rects`].
//! - **Balken:** je Spalte ein senkrechter Stiel von High bis Low und je
//!   ein waagrechter Tick auf Open (links) und auf Close (rechts), in der
//!   Farbe der Kerze. Zusammen sind sie so breit wie der Körper einer Kerze
//!   (`c − half ..= c + half`, [`Viewport::body_half`]); die Ticks schließen
//!   bündig an den Stiel an. Stiel und Ticks sind `t` = [`bar_stroke`]
//!   Pixel stark (1 bei 1×, 2 bei 2×, bei engem Abstand weniger): der Stiel
//!   in den Spalten `c − ⌊(t − 1)/2⌋ ..= c + ⌊t/2⌋`, ein Tick auf dem Preis
//!   `p` in den Zeilen `r(p) − ⌊(t − 1)/2⌋ ..= r(p) + ⌊t/2⌋`; bei gerader
//!   Stärke liegt das zusätzliche Pixel also rechts bzw. unten. Der Stiel
//!   reicht ebenso über `r(High)` und `r(Low)` hinaus, damit ein Tick auf
//!   High oder Low nicht übersteht. Sonst gelten die Pixelregeln der Kerzen
//!   ([`crate::geometry`]): Spalte der Mitte, Zeile `r(p) = ⌊y(p)⌋`, Schnitt
//!   mit der Fläche ohne Klemmen. Unter 4 px je Kerze ist die halbe
//!   Körperbreite 0; dann bleibt der Stiel, 1 px stark. Unter 1 px je Kerze
//!   gilt die Zusammenfassung je Spalte ([`geometry::columns`]).
//! - **Linie:** Schlusskurse als kantengeglättete Linie ([`Ink::SeriesLine`])
//!   durch die Mitten der Pixelspalten, je Spalte der Schluss der letzten
//!   Kerze darin; dazu je eine Kerze vor und nach den gezeichneten, damit die
//!   Linie bis an den Rand der Fläche reicht.
//! - **Fläche:** dieselbe Linie, darunter bis zum unteren Rand der
//!   Kerzenfläche eine schwach deckende Füllung, je Abschnitt ein Viereck.
//!   Wo die Linie unter den Rand fällt, endet die Füllung am Schnittpunkt.
//! - **Heikin-Ashi:** umgerechnete Kerzen ([`heikin_ashi`]), gezeichnet wie
//!   Kerzen. Die Preisskala passt sich im Automatikmodus an sie an (der
//!   Aufrufer gibt sie dem Navigator); Werte des Fadenkreuzes, Preislinie,
//!   Countdown, Alarme und Indikatoren rechnen mit den echten Kerzen.

use std::borrow::Cow;

use crate::bar::{Bar, Change};
use crate::geometry::{self, Fill, Ink, Part, Rect, Scene, Stroke};
use crate::view::Viewport;

/// Linienstärke der Schlusskurslinie in logischen Pixeln.
pub const SERIES_LINE_LOGICAL: f64 = 2.0;
/// Durchmesser des Punkts für einen Schlusskurs ohne Nachbarn (eine
/// einzelne Kerze oder einer zwischen zwei Lücken), in logischen Pixeln.
pub const SERIES_DOT_LOGICAL: f64 = 2.0 * SERIES_LINE_LOGICAL;
/// Deckkraft der Fläche unter der Linie. Gemischt wird linear; 0x20
/// (12,5 %) wirkt auf dunklem Grund wie eine ruhige Tönung, unter der das
/// Volumen lesbar bleibt.
pub const AREA_ALPHA: u8 = 0x20;

/// Wie die Kerzen eines Charts gezeichnet werden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChartStyle {
    #[default]
    Candles,
    /// Balken mit Strichen auf Open und Close.
    Bars,
    /// Linie der Schlusskurse.
    Line,
    /// Linie der Schlusskurse mit Fläche darunter.
    Area,
    /// Kerzen aus geglätteten Werten ([`heikin_ashi`]).
    HeikinAshi,
}

impl ChartStyle {
    /// Alle Arten in der Reihenfolge des Menüs.
    pub const ALL: [ChartStyle; 5] = [
        ChartStyle::Candles,
        ChartStyle::Bars,
        ChartStyle::Line,
        ChartStyle::Area,
        ChartStyle::HeikinAshi,
    ];

    /// Name in Kopfleiste und Menü.
    pub fn label(self) -> &'static str {
        match self {
            ChartStyle::Candles => "Kerzen",
            ChartStyle::Bars => "Balken",
            ChartStyle::Line => "Linie",
            ChartStyle::Area => "Fläche",
            ChartStyle::HeikinAshi => "Heikin-Ashi",
        }
    }

    /// Kürzel für ein schmales Feld der Kopfleiste; den vollen Namen
    /// zeigen Tooltip und Menü.
    pub fn short_label(self) -> &'static str {
        match self {
            ChartStyle::Candles => "K",
            ChartStyle::Bars => "B",
            ChartStyle::Line => "L",
            ChartStyle::Area => "F",
            ChartStyle::HeikinAshi => "HA",
        }
    }

    /// Speicherwort (`zuletzt.txt`), nur ASCII.
    pub fn word(self) -> &'static str {
        match self {
            ChartStyle::Candles => "kerzen",
            ChartStyle::Bars => "balken",
            ChartStyle::Line => "linie",
            ChartStyle::Area => "flaeche",
            ChartStyle::HeikinAshi => "ha",
        }
    }

    /// Art zu einem Speicherwort ([`Self::word`]), ohne Rücksicht auf
    /// Groß- und Kleinschreibung; `None` bei einem unbekannten Wort.
    pub fn from_word(word: &str) -> Option<ChartStyle> {
        let word = word.trim();
        ChartStyle::ALL
            .into_iter()
            .find(|s| s.word().eq_ignore_ascii_case(word))
    }
}

/// Eine Heikin-Ashi-Kerze aus der echten Kerze `b` und Open und Close der
/// vorigen Heikin-Ashi-Kerze. Halbieren und Vierteln sind exakt; so läuft
/// auch bei sehr großen Preisen nichts über.
fn ha_bar(b: &Bar, prev: Option<(f64, f64)>) -> Bar {
    let close = b.open / 4.0 + b.high / 4.0 + b.low / 4.0 + b.close / 4.0;
    let open = match prev {
        Some((o, c)) => o / 2.0 + c / 2.0,
        None => b.open / 2.0 + b.close / 2.0,
    };
    Bar {
        time: b.time,
        open,
        high: b.high.max(open).max(close),
        low: b.low.min(open).min(close),
        close,
        volume: b.volume,
    }
}

/// Heikin-Ashi-Kerzen der Reihe, gleich lang und mit gleichen Zeiten und
/// Volumen:
///
/// - Close = (O + H + L + C) / 4
/// - Open = (Open + Close der vorigen) / 2, bei der ersten (O + C) / 2
/// - High = max(H, Open, Close), Low = min(L, Open, Close)
pub fn heikin_ashi(bars: &[Bar]) -> Vec<Bar> {
    let mut out = Vec::with_capacity(bars.len());
    update_heikin_ashi(&mut out, bars, Change::Full);
    out
}

/// Führt `ha` ([`heikin_ashi`] der Reihe vor der Änderung) nach einer
/// Änderung `change` nach: bei [`Change::LastBar`] nur die letzte Kerze, bei
/// [`Change::Appended`] die letzten zwei (die vorige kann ihren Schluss noch
/// bekommen haben), sonst und wenn die Länge nicht dazu passt alles. Danach
/// gilt `*ha == heikin_ashi(bars)`, wenn die Änderung stimmt.
pub fn update_heikin_ashi(ha: &mut Vec<Bar>, bars: &[Bar], change: Change) {
    let keep = match change {
        Change::LastBar if !bars.is_empty() && ha.len() == bars.len() => bars.len() - 1,
        Change::Appended if !ha.is_empty() && ha.len() + 1 == bars.len() => ha.len() - 1,
        _ => 0,
    };
    ha.truncate(keep);
    let mut prev = ha.last().map(|b| (b.open, b.close));
    for b in &bars[keep..] {
        let next = ha_bar(b, prev);
        prev = Some((next.open, next.close));
        ha.push(next);
    }
}

/// Darstellung der Reihe für [`crate::chart::chart_scene_styled`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeriesLook<'a> {
    pub style: ChartStyle,
    /// Bei [`ChartStyle::HeikinAshi`] die umgerechneten Kerzen der Reihe
    /// ([`heikin_ashi`]), damit sie nicht in jedem Bild neu entstehen. Ist
    /// die Länge eine andere als die der Reihe, rechnet
    /// [`Self::drawn`] sie selbst. Für die anderen Arten ungenutzt.
    pub heikin_ashi: &'a [Bar],
}

impl<'a> SeriesLook<'a> {
    /// Darstellung `style` ohne vorgerechnete Heikin-Ashi-Kerzen.
    pub fn of(style: ChartStyle) -> SeriesLook<'static> {
        SeriesLook {
            style,
            heikin_ashi: &[],
        }
    }

    /// Kerzen, die für die Reihe `bars` gezeichnet werden: bei Heikin-Ashi
    /// die umgerechneten, sonst `bars` selbst.
    pub fn drawn<'b>(&self, bars: &'b [Bar]) -> Cow<'b, [Bar]>
    where
        'a: 'b,
    {
        match self.style {
            ChartStyle::HeikinAshi if self.heikin_ashi.len() == bars.len() => {
                Cow::Borrowed(self.heikin_ashi)
            }
            ChartStyle::HeikinAshi => Cow::Owned(heikin_ashi(bars)),
            _ => Cow::Borrowed(bars),
        }
    }
}

impl Default for SeriesLook<'_> {
    fn default() -> Self {
        SeriesLook::of(ChartStyle::Candles)
    }
}

/// Stärke von Stiel und Ticks der Balken in physischen Pixeln: die
/// gerundete Skala ([`Viewport::scale`], 1 bei 1×, 2 bei 2×), höchstens
/// `⌈half / 2⌉` mit der halben Körperbreite `half` ([`Viewport::body_half`]),
/// mindestens 1. So bleibt jeder Tick mindestens so lang, wie er stark ist,
/// und Stiel und Ticks zusammen so breit wie ein Kerzenkörper; zwischen zwei
/// Balken bleibt die Lücke der Kerzen. Die Stärke hängt nur von Skala und
/// Abstand ab und wächst beim Hineinzoomen stufenweise, ohne zurückzufallen.
pub fn bar_stroke(view: &Viewport) -> u32 {
    // NaN wird durch `max` zu 1, sehr große Werte sättigen.
    let wanted = view.scale.round().max(1.0).min(f64::from(u32::MAX)) as i128;
    let cap = (view.body_half() + 1) / 2;
    wanted.min(cap).max(1) as u32
}

/// Rechtecke der Balken: je Spalte erst der Stiel, dann der Tick auf Open
/// links und der auf Close rechts (Regeln im Modulkopf).
pub fn bar_rects(bars: &[Bar], view: &Viewport) -> Vec<Rect> {
    if !view.plot.is_drawable() {
        return Vec::new();
    }
    let half = view.body_half();
    // Pixel vor und nach der Spalte der Mitte bzw. der Zeile eines Preises;
    // bei gerader Stärke liegt das zusätzliche rechts bzw. unten.
    let stroke = i128::from(bar_stroke(view));
    let (before, after) = ((stroke - 1) / 2, stroke / 2);
    let (x0, y0) = (i128::from(view.plot.x0), i128::from(view.plot.y0));
    let width = i128::from(view.plot.width);
    let height = i128::from(view.plot.height);
    // Zeilen `r(upper) − before ..= r(lower) + after`, geschnitten mit der
    // Fläche; `None`, wenn nichts davon darin liegt.
    let rows = |upper: f64, lower: f64| {
        let top = (i128::from(view.local_row(upper)) - before).max(0);
        let bottom = (i128::from(view.local_row(lower)) + after).min(height - 1);
        (top <= bottom).then_some((top, bottom))
    };
    let rect = |left: i128, right: i128, top: i128, bottom: i128, direction, part| {
        Some(Rect {
            x: i32::try_from(x0 + left).ok()?,
            y: i32::try_from(y0 + top).ok()?,
            w: u32::try_from(right - left + 1).ok()?,
            h: u32::try_from(bottom - top + 1).ok()?,
            direction,
            part,
        })
    };
    let mut out = Vec::new();
    for col in geometry::columns(bars, view) {
        let dir = col.direction();
        let c = i128::from(col.x) - x0;
        let (left, right) = ((c - before).max(0), (c + after).min(width - 1));
        if left <= right
            && let Some((top, bottom)) = rows(col.high, col.low)
        {
            out.extend(rect(left, right, top, bottom, dir, Part::Wick));
        }
        for (left, right, price) in [
            (c - half, c - before - 1, col.open),
            (c + after + 1, c + half, col.close),
        ] {
            let (left, right) = (left.max(0), right.min(width - 1));
            if left <= right
                && let Some((top, bottom)) = rows(price, price)
            {
                out.extend(rect(left, right, top, bottom, dir, Part::Tick));
            }
        }
    }
    out
}

/// Punkte der Schlusskurslinie in physischen Pixeln: je Pixelspalte die
/// letzte Kerze, dazu je eine vor und nach den gezeichneten; `x` in der
/// Mitte der Spalte. `None` unterbricht die Linie (ein Preis ohne Ort, etwa
/// ≤ 0 in logarithmischer Skala).
///
/// Erst wird je Spalte nur der Index der letzten Kerze behalten (reine
/// Ganzzahlrechnung), dann werden nur diese Schlüsse projiziert: Auch mit
/// 100 000 Kerzen im Bild sind es höchstens Plotbreite + 2 Punkte und
/// ebenso viele Umrechnungen in Zeilen (in logarithmischer Skala je ein
/// Logarithmus).
fn close_points(bars: &[Bar], view: &Viewport) -> Vec<Option<(f64, f64)>> {
    let range = view.drawn_range(bars.len());
    if range.is_empty() {
        return Vec::new();
    }
    let from = range.start.saturating_sub(1);
    let to = (range.end + 1).min(bars.len());
    let cap = (to - from).min(view.plot.width as usize + 2);
    let mut last: Vec<(i128, usize)> = Vec::with_capacity(cap);
    for i in from..to {
        let col = view.local_column(i);
        match last.last_mut() {
            Some((c, k)) if *c == col => *k = i,
            _ => last.push((col, i)),
        }
    }
    last.into_iter()
        .map(|(col, i)| {
            let x = f64::from(view.plot.x0) + col as f64 + 0.5;
            let y = view.price_to_y(bars[i].close);
            (x.is_finite() && y.is_finite()).then_some((x, y))
        })
        .collect()
}

/// Füllung unter dem Abschnitt `a`–`b` bis zur Zeile `bottom`, als konvexes
/// Viereck in Umlaufrichtung. Liegt ein Ende unter dem Rand, endet sie am
/// Schnittpunkt (ein Dreieck mit doppelter Ecke); liegen beide darunter,
/// gibt es keine.
fn area_quad(a: (f64, f64), b: (f64, f64), bottom: f64) -> Option<[(f32, f32); 4]> {
    let ((ax, ay), (bx, by)) = (a, b);
    let cross = || ax + (bottom - ay) / (by - ay) * (bx - ax);
    let p = |x: f64, y: f64| (x as f32, y as f32);
    match (ay < bottom, by < bottom) {
        (true, true) => Some([p(ax, ay), p(bx, by), p(bx, bottom), p(ax, bottom)]),
        (true, false) => {
            let xc = cross();
            Some([p(ax, ay), p(xc, bottom), p(xc, bottom), p(ax, bottom)])
        }
        (false, true) => {
            let xc = cross();
            Some([p(xc, bottom), p(bx, by), p(bx, bottom), p(xc, bottom)])
        }
        (false, false) => None,
    }
}

/// Linie der Schlusskurse und, mit `area`, die Füllung darunter. Ein
/// Schluss ohne Nachbarn (eine einzelne Kerze, einer zwischen zwei Lücken)
/// wird ein Punkt: ein Strich der Länge 0 mit [`SERIES_DOT_LOGICAL`] als
/// Breite, den der Renderer rund zeichnet; Fläche hat er keine.
fn close_line(scene: &mut Scene, bars: &[Bar], view: &Viewport, area: bool) {
    let plot = view.plot;
    let width = (SERIES_LINE_LOGICAL * view.scale) as f32;
    let dot = (SERIES_DOT_LOGICAL * view.scale) as f32;
    let bottom = f64::from(plot.y0) + f64::from(plot.height);
    let points = close_points(bars, view);
    let stroke = |a: (f64, f64), b: (f64, f64), width: f32| Stroke {
        x0: a.0 as f32,
        y0: a.1 as f32,
        x1: b.0 as f32,
        y1: b.1 as f32,
        width,
        dash: 0.0,
        gap: 0.0,
        ink: Ink::SeriesLine,
        alpha: 255,
        clip: plot,
    };
    for (k, &point) in points.iter().enumerate() {
        let Some(a) = point else {
            continue;
        };
        let before = k.checked_sub(1).and_then(|j| points[j]);
        let Some(b) = points.get(k + 1).copied().flatten() else {
            if before.is_none() {
                scene.strokes.push(stroke(a, a, dot));
            }
            continue;
        };
        if area && let Some(points) = area_quad(a, b, bottom) {
            scene.fills.push(Fill {
                points,
                ink: Ink::SeriesLine,
                alpha: AREA_ALPHA,
                clip: plot,
            });
        }
        scene.strokes.push(stroke(a, b, width));
    }
}

/// Bild der Reihe in der Darstellung `style` aus den gezeichneten Kerzen
/// `drawn` (bei Heikin-Ashi die umgerechneten, [`SeriesLook::drawn`]):
/// Rechtecke, Linie oder Fläche; ohne Kerzen der Hinweis wie in
/// [`geometry::scene`].
pub fn series_scene(style: ChartStyle, drawn: &[Bar], view: &Viewport) -> Scene {
    if drawn.is_empty() {
        return geometry::scene(drawn, view);
    }
    let mut scene = Scene::default();
    if !view.plot.is_drawable() {
        return scene;
    }
    match style {
        ChartStyle::Candles | ChartStyle::HeikinAshi => scene.rects = geometry::rects(drawn, view),
        ChartStyle::Bars => scene.rects = bar_rects(drawn, view),
        ChartStyle::Line => close_line(&mut scene, drawn, view, false),
        ChartStyle::Area => close_line(&mut scene, drawn, view, true),
    }
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Direction;
    use crate::view::PlotRect;

    fn b(open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time: 0,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    /// Ansicht mit Preis 0 unten und 100 oben auf 100 Zeilen: Preis p liegt
    /// bei y = 100 − p, also r(p) = ⌊100 − p⌋ (wie in [`crate::geometry`]).
    fn view(first: f64, spacing: f64, width: u32, scale: f64) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width,
            height: 100,
        };
        Viewport::with_left_edge(first, spacing, 0.0, 100.0, plot, scale)
    }

    fn r(x: i32, y: i32, w: u32, h: u32, direction: Direction, part: Part) -> Rect {
        Rect {
            x,
            y,
            w,
            h,
            direction,
            part,
        }
    }

    #[test]
    fn names_words_and_order() {
        assert_eq!(ChartStyle::default(), ChartStyle::Candles);
        let labels: Vec<&str> = ChartStyle::ALL.iter().map(|s| s.label()).collect();
        assert_eq!(
            labels,
            ["Kerzen", "Balken", "Linie", "Fläche", "Heikin-Ashi"]
        );
        let words: Vec<&str> = ChartStyle::ALL.iter().map(|s| s.word()).collect();
        assert_eq!(words, ["kerzen", "balken", "linie", "flaeche", "ha"]);
        let short: Vec<&str> = ChartStyle::ALL.iter().map(|s| s.short_label()).collect();
        assert_eq!(short, ["K", "B", "L", "F", "HA"]);
        for s in ChartStyle::ALL {
            assert_eq!(ChartStyle::from_word(s.word()), Some(s));
        }
        assert_eq!(ChartStyle::from_word(" HA "), Some(ChartStyle::HeikinAshi));
        assert_eq!(ChartStyle::from_word("fläche"), None);
        assert_eq!(ChartStyle::from_word(""), None);
    }

    /// Erfundene Kerzen mit Werten, die sich in `f64` genau darstellen.
    fn sample() -> Vec<Bar> {
        let bars = [
            (10.0, 14.0, 8.0, 12.0),
            (12.0, 16.0, 11.0, 15.0),
            (15.0, 15.5, 13.0, 13.5),
            (11.0, 11.5, 10.0, 10.5),
        ];
        bars.iter()
            .enumerate()
            .map(|(i, &(o, h, l, c))| Bar {
                time: 1_000 + 60 * i as i64,
                open: o,
                high: h,
                low: l,
                close: c,
                volume: 100.0 + i as f64,
            })
            .collect()
    }

    #[test]
    fn heikin_ashi_follows_the_formula() {
        let bars = sample();
        let ha = heikin_ashi(&bars);
        // Kerze 0: Close (10+14+8+12)/4 = 11, Open (10+12)/2 = 11.
        // Kerze 1: Close 54/4 = 13,5, Open (11+11)/2 = 11.
        // Kerze 2: Close 57/4 = 14,25, Open (11+13,5)/2 = 12,25 – Low
        //          min(13, 12,25) = 12,25 liegt unter dem echten Low.
        // Kerze 3: Close 43/4 = 10,75, Open (12,25+14,25)/2 = 13,25 – High
        //          13,25 liegt über dem echten High 11,5.
        let want = [
            (11.0, 14.0, 8.0, 11.0),
            (11.0, 16.0, 11.0, 13.5),
            (12.25, 15.5, 12.25, 14.25),
            (13.25, 13.25, 10.0, 10.75),
        ];
        assert_eq!(ha.len(), bars.len());
        for ((h, real), (o, hi, lo, c)) in ha.iter().zip(&bars).zip(want) {
            assert_eq!((h.open, h.high, h.low, h.close), (o, hi, lo, c));
            assert_eq!((h.time, h.volume), (real.time, real.volume));
        }
        assert!(heikin_ashi(&[]).is_empty());
    }

    #[test]
    fn heikin_ashi_updates_only_the_end() {
        let mut bars = sample();
        let mut ha = heikin_ashi(&bars[..3]);
        // Neue Kerze am Ende; die vorige bekommt zugleich ihren Schluss.
        bars[2].close = 14.0;
        update_heikin_ashi(&mut ha, &bars, Change::Appended);
        assert_eq!(ha, heikin_ashi(&bars));
        // Die letzte Kerze ändert sich.
        bars[3].close = 11.0;
        bars[3].high = 12.0;
        update_heikin_ashi(&mut ha, &bars, Change::LastBar);
        assert_eq!(ha, heikin_ashi(&bars));
        // Passt die Länge nicht zur Änderung, wird alles neu gerechnet.
        let mut short = heikin_ashi(&bars[..1]);
        update_heikin_ashi(&mut short, &bars, Change::LastBar);
        assert_eq!(short, heikin_ashi(&bars));
        let mut stale = vec![b(1.0, 1.0, 1.0, 1.0); 9];
        update_heikin_ashi(&mut stale, &bars, Change::Appended);
        assert_eq!(stale, heikin_ashi(&bars));
        // Erste Kerze per `Appended` und leere Reihe.
        let mut first = Vec::new();
        update_heikin_ashi(&mut first, &bars[..1], Change::Appended);
        assert_eq!(first, heikin_ashi(&bars[..1]));
        update_heikin_ashi(&mut first, &[], Change::LastBar);
        assert!(first.is_empty());
    }

    #[test]
    fn look_uses_given_heikin_ashi_bars_or_computes_them() {
        let bars = sample();
        let ha = heikin_ashi(&bars);
        let given = SeriesLook {
            style: ChartStyle::HeikinAshi,
            heikin_ashi: &ha,
        };
        assert!(matches!(given.drawn(&bars), Cow::Borrowed(d) if d == ha.as_slice()));
        // Veraltet (andere Länge): selbst gerechnet.
        let stale = SeriesLook {
            style: ChartStyle::HeikinAshi,
            heikin_ashi: &ha[..2],
        };
        assert_eq!(stale.drawn(&bars).as_ref(), ha.as_slice());
        for style in [ChartStyle::Candles, ChartStyle::Line] {
            let look = SeriesLook {
                style,
                heikin_ashi: &ha,
            };
            assert_eq!(look.drawn(&bars).as_ref(), bars.as_slice());
        }
        assert_eq!(SeriesLook::default(), SeriesLook::of(ChartStyle::Candles));
    }

    #[test]
    fn bars_draw_a_wick_and_ticks_on_open_and_close() {
        // s = 8, Körper 5, halbe Breite 2 (wie `geometry::scale_1_s_8`).
        // Kerze 0 in Spalte 4: Docht Zeilen 20..=50; Open 60 → Zeile 40 in
        // Spalten 2..=3, Close 70 → Zeile 30 in Spalten 5..=6.
        // Kerze 1 in Spalte 12, fallend: Open 70 → Zeile 30 in 10..=11,
        // Close 65 → Zeile 35 in 13..=14.
        let bars = [b(60.0, 80.0, 50.0, 70.0), b(70.0, 72.5, 64.5, 65.0)];
        assert_eq!(
            bar_rects(&bars, &view(0.0, 8.0, 32, 1.0)),
            [
                r(4, 20, 1, 31, Direction::Up, Part::Wick),
                r(2, 40, 2, 1, Direction::Up, Part::Tick),
                r(5, 30, 2, 1, Direction::Up, Part::Tick),
                r(12, 27, 1, 9, Direction::Down, Part::Wick),
                r(10, 30, 2, 1, Direction::Down, Part::Tick),
                r(13, 35, 2, 1, Direction::Down, Part::Tick),
            ]
        );
    }

    #[test]
    fn narrow_bars_keep_only_the_wick_and_aggregate_below_one_pixel() {
        let bars = [
            b(50.0, 55.0, 45.0, 52.0),
            b(52.0, 70.0, 48.0, 49.0),
            b(49.0, 51.0, 20.0, 30.0),
            b(30.0, 35.0, 25.0, 33.0),
        ];
        // Unter 4 px je Kerze und unter 1 px (zwei Kerzen je Spalte): nur
        // die Dochte, genau wie bei den Kerzen.
        for (spacing, width) in [(2.0, 8), (0.5, 2)] {
            let v = view(0.0, spacing, width, 1.0);
            let wicks: Vec<Rect> = geometry::rects(&bars, &v)
                .into_iter()
                .filter(|r| r.part == Part::Wick)
                .collect();
            assert_eq!(bar_rects(&bars, &v), wicks, "s = {spacing}");
        }
        // Spalte 0 bei s = 0,5: High 70, Low 45 → Zeilen 30..=55, fallend
        // (Open 50 der ersten, Close 49 der zweiten Kerze).
        assert_eq!(
            bar_rects(&bars, &view(0.0, 0.5, 2, 1.0))[0],
            r(0, 30, 1, 26, Direction::Down, Part::Wick)
        );
    }

    #[test]
    fn bar_ticks_are_clipped_at_the_edges_not_clamped() {
        // first = 0,75, s = 8: Kerze 0 mit Mitte in Spalte −2 (Docht und
        // Open-Strich draußen, Close-Strich −1..=0 → nur Spalte 0), Kerze 1
        // in Spalte 6 (Close-Strich 7..=8 → nur 7 bei Breite 8).
        let bars = [b(50.0, 60.0, 40.0, 55.0), b(50.0, 60.0, 40.0, 45.0)];
        assert_eq!(
            bar_rects(&bars, &view(0.75, 8.0, 8, 1.0)),
            [
                r(0, 45, 1, 1, Direction::Up, Part::Tick),
                r(6, 40, 1, 21, Direction::Down, Part::Wick),
                r(4, 50, 2, 1, Direction::Down, Part::Tick),
                r(7, 55, 1, 1, Direction::Down, Part::Tick),
            ]
        );
        // Open über der Fläche (Preis 120): der Strich fällt weg, der Docht
        // wird geschnitten.
        let got = bar_rects(&[b(120.0, 130.0, 90.0, 95.0)], &view(0.0, 8.0, 8, 1.0));
        assert_eq!(
            got,
            [
                r(4, 0, 1, 11, Direction::Down, Part::Wick),
                r(5, 5, 2, 1, Direction::Down, Part::Tick),
            ]
        );
    }

    #[test]
    fn the_bar_stroke_grows_with_the_scale_but_not_into_the_ticks() {
        // (Skala, Abstand in px, halbe Körperbreite, Stärke).
        let cases = [
            // 1×: immer 1, auch breit.
            (1.0, 24.0, 9, 1),
            // 2×, Körper 11: 2.
            (2.0, 14.0, 5, 2),
            // 3×, Körper 19: 3.
            (3.0, 24.0, 9, 3),
            // Gerundete Skala.
            (1.5, 14.0, 5, 2),
            (1.25, 14.0, 5, 1),
            // Eng gezoomt: höchstens ⌈half / 2⌉.
            (2.0, 10.0, 3, 2),
            (2.0, 8.0, 2, 1),
            (3.0, 10.0, 3, 2),
            (3.0, 12.0, 4, 2),
            (3.0, 14.0, 5, 3),
            // half == 0: unter 4 px je Kerze und unter 1 px.
            (2.0, 3.0, 0, 1),
            (3.0, 0.5, 0, 1),
        ];
        for (scale, s, half, t) in cases {
            let v = view(0.0, s, 64, scale);
            assert_eq!(v.body_half(), half, "s = {s}");
            assert_eq!(bar_stroke(&v), t, "Skala {scale}, s = {s}");
        }
        // Ungültige Skala: 1.
        assert_eq!(bar_stroke(&view(0.0, 14.0, 64, f64::NAN)), 1);
    }

    #[test]
    fn bars_at_scale_two_have_two_pixel_strokes() {
        // s = 14, Körper 11, halbe Breite 5, Stärke 2: Stiel in den Spalten
        // c ..= c + 1, Open-Tick c − 5 ..= c − 1 (5 px), Close-Tick
        // c + 2 ..= c + 5 (4 px), je Tick die Zeilen r(p) ..= r(p) + 1; der
        // Stiel reicht bis r(Low) + 1.
        // Kerze 0 in Spalte 7: Stiel Zeilen 20..=51; Open 60 → 40..=41 in
        // Spalten 2..=6, Close 70 → 30..=31 in 9..=12.
        // Kerze 1 in Spalte 21, fallend: Stiel 27..=36; Open 70 → 30..=31 in
        // 16..=20, Close 65 → 35..=36 in 23..=26.
        let bars = [b(60.0, 80.0, 50.0, 70.0), b(70.0, 72.5, 64.5, 65.0)];
        assert_eq!(
            bar_rects(&bars, &view(0.0, 14.0, 32, 2.0)),
            [
                r(7, 20, 2, 32, Direction::Up, Part::Wick),
                r(2, 40, 5, 2, Direction::Up, Part::Tick),
                r(9, 30, 4, 2, Direction::Up, Part::Tick),
                r(21, 27, 2, 10, Direction::Down, Part::Wick),
                r(16, 30, 5, 2, Direction::Down, Part::Tick),
                r(23, 35, 4, 2, Direction::Down, Part::Tick),
            ]
        );
    }

    #[test]
    fn bars_at_scale_three_have_centered_three_pixel_strokes() {
        // s = 24, Körper 19, halbe Breite 9, Stärke 3: Kerze 0 in Spalte 12,
        // Stiel 11..=13 von Zeile 19 bis 51, Ticks je 8 px und 3 Zeilen um
        // r(p).
        let bars = [b(60.0, 80.0, 50.0, 70.0)];
        assert_eq!(
            bar_rects(&bars, &view(0.0, 24.0, 32, 3.0)),
            [
                r(11, 19, 3, 33, Direction::Up, Part::Wick),
                r(3, 39, 8, 3, Direction::Up, Part::Tick),
                r(14, 29, 8, 3, Direction::Up, Part::Tick),
            ]
        );
    }

    #[test]
    fn thick_bars_are_clipped_at_the_edges_not_clamped() {
        // first = 0,5625, s = 14, Skala 2: Kerze 0 mit Mitte in Spalte −1
        // (Stiel −1..=0, nur Spalte 0; Open-Tick draußen; Close-Tick 1..=4),
        // Kerze 1 in Spalte 13 (Close-Tick 15..=18, nur 15 bei Breite 16).
        // Low 0,5 → Zeile 99, Stiel bis 100: geschnitten bei 99. High 101
        // und Open 100,5 → Zeile −1: Stiel und Tick ab Zeile 0.
        let bars = [b(50.0, 60.0, 0.5, 45.0), b(100.5, 101.0, 40.0, 55.0)];
        assert_eq!(
            bar_rects(&bars, &view(0.5625, 14.0, 16, 2.0)),
            [
                r(0, 40, 1, 60, Direction::Down, Part::Wick),
                r(1, 55, 4, 2, Direction::Down, Part::Tick),
                r(13, 0, 2, 62, Direction::Down, Part::Wick),
                r(8, 0, 5, 1, Direction::Down, Part::Tick),
                r(15, 45, 1, 2, Direction::Down, Part::Tick),
            ]
        );
    }

    #[test]
    fn stem_and_ticks_fill_the_body_width_at_every_zoom() {
        // Für jeden Abstand von 1 bis 40 px in Viertelschritten und jede
        // Skala: Stiel so breit wie die Stärke, Ticks so hoch, bündig am
        // Stiel, zusammen genau die Körperbreite, jeder Tick mindestens so
        // lang wie stark. Die Stärke fällt beim Hineinzoomen nie zurück.
        let bar = b(40.0, 80.0, 20.0, 60.0);
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let mut before = 1;
            for quarter in 4..=160 {
                let s = f64::from(quarter) / 4.0;
                // Kerze 0 mit Mitte bei 1,5 · s, weit weg von den Rändern.
                let v = view(-1.0, s, 200, scale);
                let t = bar_stroke(&v);
                assert!(t >= before, "Skala {scale}, s = {s}: {t} nach {before}");
                before = t;
                let half = v.body_half() as i32;
                let c = v.column_of(0) as i32;
                let got = bar_rects(&[bar], &v);
                let wick = got[0];
                assert_eq!(wick.part, Part::Wick);
                assert_eq!(wick.w, t, "Skala {scale}, s = {s}");
                assert!(wick.x <= c && c < wick.x + t as i32);
                if half == 0 {
                    assert_eq!((got.len(), t), (1, 1), "s = {s}");
                    continue;
                }
                let (open, close) = (got[1], got[2]);
                assert_eq!(got.len(), 3);
                assert_eq!((open.h, close.h), (t, t));
                assert_eq!(open.x, c - half);
                assert_eq!(open.x + open.w as i32, wick.x);
                assert_eq!(close.x, wick.x + t as i32);
                assert_eq!(close.x + close.w as i32 - 1, c + half);
                assert!(open.w >= t && close.w >= t, "Skala {scale}, s = {s}");
                // Der Stiel überdeckt die Zeilen beider Ticks.
                for tick in [open, close] {
                    assert!(wick.y <= tick.y && tick.y + tick.h as i32 <= wick.y + wick.h as i32);
                }
            }
        }
    }

    #[test]
    fn the_line_joins_the_closes_and_reaches_past_both_edges() {
        // Linker Rand bei Kerze 1, s = 8, Breite 16: gezeichnet werden die
        // Kerzen 1 und 2 (Spalten 4 und 12), dazu 0 (Spalte −4) und 3
        // (Spalte 20) außerhalb. Punkte in der Mitte der Spalte.
        let bars: Vec<Bar> = [40.0, 50.0, 45.0, 60.0]
            .iter()
            .map(|&c| b(c, c + 1.0, c - 1.0, c))
            .collect();
        let v = view(1.0, 8.0, 16, 1.5);
        let s = series_scene(ChartStyle::Line, &bars, &v);
        assert!(s.rects.is_empty() && s.fills.is_empty() && s.hints.is_empty());
        let segs: Vec<(f32, f32, f32, f32)> =
            s.strokes.iter().map(|k| (k.x0, k.y0, k.x1, k.y1)).collect();
        assert_eq!(
            segs,
            [
                (-3.5, 60.0, 4.5, 50.0),
                (4.5, 50.0, 12.5, 55.0),
                (12.5, 55.0, 20.5, 40.0),
            ]
        );
        for k in &s.strokes {
            assert_eq!((k.ink, k.alpha, k.clip), (Ink::SeriesLine, 255, v.plot));
            assert_eq!(k.width, 3.0, "2 logische px bei Skalierung 1,5");
            assert_eq!((k.dash, k.gap), (0.0, 0.0));
        }
    }

    #[test]
    fn below_one_pixel_the_line_takes_the_last_close_per_column() {
        // s = 0,5: Kerzen 0, 1 in Spalte 0, Kerzen 2, 3 in Spalte 1.
        let bars: Vec<Bar> = [30.0, 35.0, 70.0, 65.0]
            .iter()
            .map(|&c| b(c, c, c, c))
            .collect();
        let s = series_scene(ChartStyle::Line, &bars, &view(0.0, 0.5, 2, 1.0));
        let segs: Vec<(f32, f32, f32, f32)> =
            s.strokes.iter().map(|k| (k.x0, k.y0, k.x1, k.y1)).collect();
        assert_eq!(segs, [(0.5, 65.0, 1.5, 35.0)]);
    }

    #[test]
    fn the_area_fills_down_to_the_bottom_and_ends_where_the_line_leaves() {
        // Schlüsse 50, −50, 20 auf Preis 0..100: Punkt 1 liegt unter der
        // Fläche (y = 150). Abschnitt 0–1 schneidet den Rand y = 100 bei
        // x = 4,5 + 0,5 · 8 = 8,5, Abschnitt 1–2 (nach y = 80) bei
        // x = 12,5 + 50/70 · 8.
        let bars: Vec<Bar> = [50.0, -50.0, 20.0].iter().map(|&c| b(c, c, c, c)).collect();
        let v = view(0.0, 8.0, 24, 1.0);
        let s = series_scene(ChartStyle::Area, &bars, &v);
        assert_eq!(s.strokes.len(), 2);
        assert_eq!(s.fills.len(), 2);
        assert_eq!(
            s.fills[0].points,
            [(4.5, 50.0), (8.5, 100.0), (8.5, 100.0), (4.5, 100.0)]
        );
        let xc = (12.5 + 50.0 / 70.0 * 8.0) as f32;
        assert_eq!(
            s.fills[1].points,
            [(xc, 100.0), (20.5, 80.0), (20.5, 100.0), (xc, 100.0)]
        );
        for f in &s.fills {
            assert_eq!(
                (f.ink, f.alpha, f.clip),
                (Ink::SeriesLine, AREA_ALPHA, v.plot)
            );
        }
        // Ganz über dem Rand: ein volles Viereck je Abschnitt.
        let up: Vec<Bar> = [50.0, 60.0].iter().map(|&c| b(c, c, c, c)).collect();
        let s = series_scene(ChartStyle::Area, &up, &view(0.0, 8.0, 16, 1.0));
        assert_eq!(
            s.fills[0].points,
            [(4.5, 50.0), (12.5, 40.0), (12.5, 100.0), (4.5, 100.0)]
        );
        // Beide Enden darunter: keine Füllung.
        assert_eq!(area_quad((0.0, 120.0), (8.0, 100.0), 100.0), None);
    }

    #[test]
    fn a_price_without_a_place_breaks_the_line() {
        // Logarithmische Skala: ein Schluss ≤ 0 hat keinen Ort.
        let bars: Vec<Bar> = [20.0, 0.0, 30.0, 40.0]
            .iter()
            .map(|&c| b(c, c, c, c))
            .collect();
        let mut v = view(0.0, 8.0, 32, 1.0);
        v.price_lo = 1.0;
        v.log_scale = true;
        let s = series_scene(ChartStyle::Area, &bars, &v);
        // Der Abschnitt 2–3 bleibt; Kerze 0 steht allein und wird ein Punkt
        // ohne Fläche.
        assert_eq!(s.strokes.len(), 2);
        let dot = s.strokes[0];
        assert_eq!((dot.x0, dot.x1, dot.y0 == dot.y1), (4.5, 4.5, true));
        assert_eq!(dot.width as f64, SERIES_DOT_LOGICAL);
        assert_eq!((s.strokes[1].x0, s.strokes[1].x1), (20.5, 28.5));
        assert_eq!(s.fills.len(), 1);
    }

    #[test]
    fn a_single_close_is_drawn_as_a_dot() {
        // Eine Kerze, Schluss 40 auf Preis 0..100 in Spalte 4 (y = 60).
        let one = [b(40.0, 45.0, 35.0, 40.0)];
        for (style, scale) in [(ChartStyle::Line, 1.0), (ChartStyle::Area, 2.0)] {
            let v = view(0.0, 8.0, 32, scale);
            let s = series_scene(style, &one, &v);
            assert_eq!(s.strokes.len(), 1, "{style:?}");
            let k = s.strokes[0];
            assert_eq!((k.x0, k.y0), (k.x1, k.y1), "Länge 0");
            assert_eq!((k.x0, k.y0), (4.5, 60.0));
            assert_eq!(f64::from(k.width), SERIES_DOT_LOGICAL * scale);
            assert_eq!((k.ink, k.alpha, k.clip), (Ink::SeriesLine, 255, v.plot));
            assert!(s.fills.is_empty(), "ein Punkt hat keine Fläche");
            assert!(s.rects.is_empty());
        }
        // Zwei Kerzen: eine Linie, kein Punkt.
        let two = [b(40.0, 45.0, 35.0, 40.0), b(40.0, 55.0, 35.0, 50.0)];
        let s = series_scene(ChartStyle::Line, &two, &view(0.0, 8.0, 32, 1.0));
        assert_eq!(s.strokes.len(), 1);
        assert_ne!(s.strokes[0].x0, s.strokes[0].x1);
    }

    #[test]
    fn far_out_the_line_keeps_one_point_per_column() {
        // 100 000 Kerzen auf 1000 Spalten (100 je Spalte), logarithmische
        // Skala. Schlüsse ≤ 0 mitten in einer Spalte haben keinen Ort,
        // zählen aber nicht, weil nur der letzte Schluss je Spalte
        // projiziert wird; die Linie bleibt ganz.
        let n = 100_000usize;
        let mut v = view(0.0, 0.01, 1000, 1.0);
        v.price_lo = 5.0;
        v.price_hi = 80.0;
        v.log_scale = true;
        let inner = |i: usize| i + 1 < n && v.local_column(i + 1) == v.local_column(i);
        let bars: Vec<Bar> = (0..n)
            .map(|i| {
                let c = if i % 7 == 0 && inner(i) {
                    0.0
                } else {
                    10.0 + (i / 100) as f64 * 0.05
                };
                b(c, c, c, c)
            })
            .collect();
        assert!(bars.iter().filter(|x| x.close == 0.0).count() > 10_000);
        let points = close_points(&bars, &v);
        assert!(points.len() <= 1000 + 2, "{}", points.len());
        assert!(points.iter().all(Option::is_some));
        // Je Spalte der letzte Schluss, wie in der Spaltenzusammenfassung.
        let cols = geometry::columns(&bars, &v);
        assert_eq!(cols.len(), points.len());
        for (c, p) in cols.iter().zip(&points) {
            let (x, y) = p.unwrap();
            assert_eq!(x, c.x as f64 + 0.5);
            assert_eq!(y, v.price_to_y(c.close));
        }
        let s = series_scene(ChartStyle::Line, &bars, &v);
        assert_eq!(s.strokes.len(), points.len() - 1);
    }

    #[test]
    fn the_chart_follows_the_style_but_its_values_come_from_the_real_bars() {
        use crate::chart::{ChartLayout, Decor, LastPrice, chart_scene, chart_scene_styled};
        use crate::decimal::Tick;
        use crate::nav::Navigator;
        use crate::text::TextMetrics;
        use crate::time_axis::TimeIndex;

        const METRICS: TextMetrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        // Erfundene Reihe: steigt, dann fällt sie.
        let bars: Vec<Bar> = (0..40)
            .map(|i| {
                let p = 100.0 + f64::from(20 - (i - 20i32).abs()) * 0.5;
                Bar {
                    time: 1_800_000_000 + 300 * i64::from(i),
                    open: p,
                    high: p + 1.25,
                    low: p - 0.75,
                    close: p + 0.25 * f64::from(i % 3) - 0.25,
                    volume: 10.0,
                }
            })
            .collect();
        let ha = heikin_ashi(&bars);
        let tick = Tick::of(0.25);
        let index = TimeIndex::new(&bars, jiff::tz::TimeZone::UTC, 300);
        let layout = ChartLayout::new(900, 500, 1.0, METRICS, 8);
        // Der Navigator passt den Preisbereich an die gezeichneten Kerzen an.
        let mut nav = Navigator::new(0.25);
        let view = nav.layout(&ha, layout.plot, 1.0);
        let decor = Decor {
            last_price: Some(LastPrice {
                premarket: None,
                countdown: None,
            }),
            ..Decor::minimal(&index, tick, METRICS)
        };
        let k = 30;
        let cursor = Some((
            view.column_of(k) as f64 + 0.5,
            f64::from(layout.plot.height) / 2.0,
        ));
        let plain = chart_scene(&bars, &view, &layout, decor, cursor);
        let look = SeriesLook {
            style: ChartStyle::HeikinAshi,
            heikin_ashi: &ha,
        };
        let styled = chart_scene_styled(&bars, look, &view, &layout, decor, cursor);
        assert_eq!(styled.rects, geometry::rects(&ha, &view));
        assert_ne!(styled.rects, plain.rects);
        // Fadenkreuz, Preislinie und Achsen wie bei den echten Kerzen.
        assert_eq!(styled.labels, plain.labels);
        assert_eq!(styled.overlays, plain.overlays);
        let close = crate::crosshair::price_text(bars[k].close, 2);
        assert!(
            styled.labels.iter().any(|l| l.text.contains(&close)),
            "Schluss {close} der echten Kerze im Fadenkreuz"
        );
        // Linie: keine Rechtecke, eine Linie, sonst dasselbe Bild.
        let line = chart_scene_styled(
            &bars,
            SeriesLook::of(ChartStyle::Line),
            &view,
            &layout,
            decor,
            cursor,
        );
        assert!(line.rects.is_empty());
        assert!(line.strokes.iter().all(|s| s.ink == Ink::SeriesLine));
        assert!(!line.strokes.is_empty());
        assert_eq!(line.labels, plain.labels);
    }

    #[test]
    fn each_style_draws_its_own_parts_and_empty_series_keep_the_hint() {
        let bars = sample();
        let v = view(0.0, 8.0, 40, 1.0);
        // Preis 0..100 reicht für die erfundenen Kerzen (Preise 8 bis 16).
        let candles = series_scene(ChartStyle::Candles, &bars, &v);
        assert_eq!(candles, geometry::scene(&bars, &v));
        let ha = heikin_ashi(&bars);
        assert_eq!(
            series_scene(ChartStyle::HeikinAshi, &ha, &v),
            geometry::scene(&ha, &v)
        );
        let ohlc = series_scene(ChartStyle::Bars, &bars, &v);
        assert_eq!(
            ohlc.rects.iter().filter(|r| r.part == Part::Tick).count(),
            8
        );
        assert!(ohlc.rects.iter().all(|r| r.part != Part::Body));
        let line = series_scene(ChartStyle::Line, &bars, &v);
        assert_eq!(
            (line.rects.len(), line.fills.len(), line.strokes.len()),
            (0, 0, 3)
        );
        let area = series_scene(ChartStyle::Area, &bars, &v);
        assert_eq!(
            (area.rects.len(), area.fills.len(), area.strokes.len()),
            (0, 3, 3)
        );
        for style in ChartStyle::ALL {
            let empty = series_scene(style, &[], &v);
            assert_eq!(empty, geometry::scene(&[], &v), "{style:?}");
            assert_eq!(empty.hints.len(), 1);
        }
        // Eine leere Fläche zeichnet nichts.
        let none = view(0.0, 8.0, 0, 1.0);
        for style in ChartStyle::ALL {
            assert_eq!(series_scene(style, &bars, &none), Scene::default());
        }
    }
}
