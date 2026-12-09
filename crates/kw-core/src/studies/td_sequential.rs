//! Zeichnen von TD Sequential ([`Indicator::TdSequential`]), rein.
//!
//! - **Zahlen:** Gezählt wird alles, gezeigt nur das Ende: vom Setup ab
//!   [`SHOWN_SETUP_FROM`] (7, 8, 9), vom Countdown ab
//!   [`SHOWN_COUNTDOWN_FROM`] (11, 12, 13) und das „+“; so kündigen zwei
//!   Zahlen das Signal an, ohne den Chart zu füllen. Verkaufs-Setup und
//!   -Countdown stehen über der Kerze, Kauf unter ihr; das Setup dicht an
//!   der Kerze, der Countdown eine Zeile weiter außen (ohne Setup an der
//!   Kerze dicht an ihr). Setup 7 und 8 gedämpft, die 9 in der Farbe der erwarteten Wende, wenn das Setup
//!   perfektioniert ist (Verkauf wie fallende, Kauf wie steigende Kerzen),
//!   sonst gedämpft.
//!   Countdown 11, 12 und das „+“ einer aufgeschobenen 13 in der Farbe
//!   des Indikators, die 13 wie eine perfektionierte 9.
//! - **Platz:** Erst die 9 und 13, dann die übrigen Zahlen, je von rechts
//!   nach links. Die übrigen erst, wenn eine Kerze mindestens eine Ziffer
//!   und den Abstand breit ist, so dass Zahlen benachbarter Kerzen sich
//!   nicht berühren; weiter herausgezoomt bleiben nur die Signale. Eine Zahl steht
//!   nur, wo sie keine gezeichnete Kerze, keine andere Zahl und keinen
//!   belegten Kasten berührt; eine farbige 9 oder 13 ohne Platz wird ein
//!   Punkt, alle übrigen fallen weg.
//!   Liegt das Hoch (Verkauf) bzw. Tief (Kauf) außerhalb der Fläche, etwa
//!   bei verschobener Preisskala, fehlt die Zahl.
//! - **TDST:** gestrichelte waagrechte Linien in der Farbe des Indikators,
//!   je Abschnitt gleicher Höhe von der ersten bis zur letzten Kerze.
//!   Abschnitte kürzer als [`TDST_MIN_LOGICAL`] fallen weg (herausgezoomt
//!   wären es viele kurze Striche), außer dem bis zur letzten Kerze: Er ist
//!   die geltende Linie. Gemessen wird der ganze Abschnitt, auch über den
//!   Bildrand hinaus.

use super::{PixelBox, StudyMarks, boxes_meet, colors, label, overlay};
use crate::bar::Bar;
use crate::geometry::{Direction, Ink, Scene, Stroke, TextStyle};
use crate::indicators::{
    Indicator, Output, TD_BUY_COUNTDOWN, TD_BUY_SETUP, TD_COUNTDOWN_BARS, TD_DEFERRED, TD_PERFECT,
    TD_RESISTANCE, TD_SELL_COUNTDOWN, TD_SELL_SETUP, TD_SETUP_BARS, TD_SUPPORT,
};
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL};
use crate::text::TextMetrics;
use crate::view::{SUBPIXEL, Viewport};

/// Erste gezeigte Zahl des Setups (gezählt wird ab 1).
pub const SHOWN_SETUP_FROM: f64 = 7.0;
/// Erste gezeigte Zahl des Countdowns (gezählt wird ab 1).
pub const SHOWN_COUNTDOWN_FROM: f64 = 11.0;
/// Abstand der Zahlen von der Kerze in logischen Pixeln.
pub const TD_GAP_LOGICAL: f64 = 2.0;
/// Kantenlänge des Punkts einer 9 oder 13 ohne Platz, logisch.
pub const TD_DOT_LOGICAL: f64 = 3.0;
/// Stärke der TDST-Linien in logischen Pixeln.
pub const TDST_LOGICAL: f64 = 1.0;
/// Kürzeste gezeichnete TDST-Linie in logischen Pixeln (außer der
/// geltenden bis zur letzten Kerze).
pub const TDST_MIN_LOGICAL: f64 = 40.0;
/// So viele Kerzen links und rechts prüft eine Zahl höchstens auf
/// Berührung; braucht sie mehr, ist herausgezoomt und sie fällt weg.
const MAX_NEIGHBOURS: usize = 8;

/// Eine Zahl an einer Kerze.
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    index: usize,
    /// Über der Kerze (Verkauf) oder darunter (Kauf).
    above: bool,
    /// 0 dicht an der Kerze, 1 eine Zeile weiter außen.
    row: i64,
    text: String,
    style: TextStyle,
    /// 9 oder 13 in Farbe: wird ohne Platz ein Punkt.
    signal: Option<Direction>,
}

/// Zahlen einer Kerze `i` auf einer Seite; ohne `counts` nur die Signale.
fn marks_at(o: &Output, i: usize, above: bool, study: u8, counts: bool, out: &mut Vec<Mark>) {
    let (setup_line, count_line, direction) = if above {
        (TD_SELL_SETUP, TD_SELL_COUNTDOWN, Direction::Down)
    } else {
        (TD_BUY_SETUP, TD_BUY_COUNTDOWN, Direction::Up)
    };
    let at = |k: usize| o.lines[k].get(i).copied().filter(|v| !v.is_nan());
    // Setup-Zahl und ob sie eine perfektionierte 9 ist.
    let setup = at(setup_line)
        .map(|n| (n, n == f64::from(TD_SETUP_BARS) && at(TD_PERFECT).is_some()))
        .filter(|&(n, perfect)| perfect || (counts && n >= SHOWN_SETUP_FROM));
    if let Some((n, perfect)) = setup {
        out.push(Mark {
            index: i,
            above,
            row: 0,
            text: format!("{}", n as u32),
            style: if perfect {
                direction_style(direction)
            } else {
                TextStyle::Normal
            },
            signal: perfect.then_some(direction),
        });
    }
    if let Some(n) = at(count_line) {
        let thirteen = n == f64::from(TD_COUNTDOWN_BARS);
        let shown = n == TD_DEFERRED || n >= SHOWN_COUNTDOWN_FROM;
        if !thirteen && !(counts && shown) {
            return;
        }
        let (text, style) = if n == TD_DEFERRED {
            ("+".to_owned(), TextStyle::Study(study))
        } else if thirteen {
            (format!("{}", n as u32), direction_style(direction))
        } else {
            (format!("{}", n as u32), TextStyle::Study(study))
        };
        out.push(Mark {
            index: i,
            above,
            row: i64::from(setup.is_some()),
            text,
            style,
            signal: thirteen.then_some(direction),
        });
    }
}

fn direction_style(direction: Direction) -> TextStyle {
    match direction {
        Direction::Down => TextStyle::Down,
        _ => TextStyle::Up,
    }
}

/// Zahlen von TD Sequential an den sichtbaren Kerzen (siehe Modul).
/// `drawn` sind die Kerzen wie gezeichnet (etwa Heikin-Ashi), `taken` die
/// belegten Kästen des Charts.
pub(crate) fn td_marks(
    bars: &[Bar],
    drawn: &[Bar],
    view: &Viewport,
    outputs: &[Output],
    metrics: TextMetrics,
    taken: &[PixelBox],
) -> StudyMarks {
    let mut out = StudyMarks::default();
    if !outputs
        .iter()
        .any(|o| o.indicator == Indicator::TdSequential)
    {
        return out;
    }
    let drawn = if drawn.len() == bars.len() {
        drawn
    } else {
        bars
    };
    let p = view.plot;
    let (left_edge, right_edge) = (i64::from(p.x0), i64::from(p.x0) + i64::from(p.width));
    let (top_edge, bottom_edge) = (i64::from(p.y0), i64::from(p.y0) + i64::from(p.height));
    let text_h = i64::from(metrics.box_height(view.scale));
    let dot = ((TD_DOT_LOGICAL * view.scale).round() as i64).max(1);
    if dot > bottom_edge - top_edge {
        return out;
    }
    let gap = (TD_GAP_LOGICAL * view.scale).round() as i64;
    let spacing = view.spacing as f64 / SUBPIXEL as f64;
    let half_body = i64::try_from(view.body_half()).unwrap_or(0);
    let range = view.drawn_range(bars.len());
    let colors = colors(outputs);
    // Zahlen außer den Signalen nur ab einer Ziffer und dem Abstand je Kerze.
    let counts_fit = spacing >= metrics.width("8", view.scale) + gap as f64;
    // Zeilen der gezeichneten Kerze `j`: oben, unten.
    let rows = |j: usize| -> Option<(i64, i64)> {
        let (hi, lo) = (
            view.price_to_y(drawn[j].high),
            view.price_to_y(drawn[j].low),
        );
        (hi.is_finite() && lo.is_finite()).then(|| {
            let (hi, lo) = (hi.floor() as i64, lo.floor() as i64);
            (hi.min(lo), hi.max(lo))
        })
    };
    let candle = |j: usize| -> Option<PixelBox> {
        let col = left_edge + i64::try_from(view.local_column(j)).ok()?;
        let (top, bottom) = rows(j)?;
        Some((col - half_body, top, 2 * half_body + 1, bottom - top + 1))
    };
    for (o, &c) in outputs.iter().zip(&colors) {
        if o.indicator != Indicator::TdSequential || o.lines.len() <= TD_PERFECT {
            continue;
        }
        let mut marks: Vec<Mark> = Vec::new();
        for i in range.clone().rev() {
            marks_at(o, i, true, c, counts_fit, &mut marks);
            marks_at(o, i, false, c, counts_fit, &mut marks);
        }
        // Erst die Signale, dann die übrigen; je von rechts nach links.
        marks.sort_by_key(|m| m.signal.is_none());
        let mut last_dot: [Option<PixelBox>; 2] = [None, None];
        for m in marks {
            let Some((top, bottom)) = rows(m.index) else {
                continue;
            };
            // Hoch bzw. Tief außerhalb der Fläche: keine Zahl am Rand.
            let anchor = if m.above { top } else { bottom };
            if anchor < top_edge || anchor >= bottom_edge {
                continue;
            }
            let Ok(center) = i64::try_from(view.local_column(m.index)) else {
                continue;
            };
            let center = left_edge + center;
            let place = |h: i64, row: i64| {
                let y = if m.above {
                    top - gap - h - row * text_h
                } else {
                    bottom + 1 + gap + row * text_h
                };
                y.clamp(top_edge, (bottom_edge - h).max(top_edge))
            };
            let free = |r: PixelBox| !taken.iter().any(|t| boxes_meet(r, *t));
            let w = i64::from(metrics.box_width(&m.text, view.scale));
            let x = center - w / 2;
            let rect = (x, place(text_h, m.row), w, text_h);
            // Kerzen, die unter der Zahl liegen können.
            let reach =
                ((w as f64 / 2.0 + half_body as f64) / spacing.max(1e-9)).ceil() as usize + 1;
            let fits = reach <= MAX_NEIGHBOURS
                && text_h <= bottom_edge - top_edge
                && x >= left_edge
                && x + w <= right_edge
                && free(rect)
                && !out.texts.iter().any(|(r, _)| boxes_meet(*r, rect))
                && !out.dots.iter().any(|(r, _)| boxes_meet(*r, rect))
                && !(m.index.saturating_sub(reach)..(m.index + reach + 1).min(drawn.len()))
                    .filter_map(candle)
                    .any(|b| boxes_meet(b, rect));
            if fits && let Some(l) = label(m.text.clone(), x, rect.1, m.style, p) {
                out.texts.push((rect, l));
                continue;
            }
            let Some(direction) = m.signal else {
                continue;
            };
            let x0 = (center - dot / 2).max(left_edge);
            let x1 = (center - dot / 2 + dot).min(right_edge);
            let rect = (x0, place(dot, 0), x1 - x0, dot);
            let side = usize::from(!m.above);
            if rect.2 <= 0
                || !free(rect)
                || out.texts.iter().any(|(r, _)| boxes_meet(*r, rect))
                || last_dot[side].is_some_and(|d| boxes_meet(d, rect))
            {
                continue;
            }
            // Farbe der erwarteten Wende wie die Zahl.
            if let Some(d) = overlay(rect.0, rect.1, rect.2, rect.3, Ink::LastPrice(direction)) {
                out.dots.push((rect, d));
                last_dot[side] = Some(rect);
            }
        }
    }
    out
}

/// TDST-Linien: je Abschnitt gleicher Höhe eine gestrichelte Linie von der
/// ersten bis zur letzten Kerze (je eine halbe Kerzenbreite weiter), unter
/// den gezeichneten auch die erste davor und danach, damit Linien über den
/// Rand reichen; kurze Abschnitte nur, wenn sie bis zur letzten Kerze
/// gehen.
pub(crate) fn draw_levels(scene: &mut Scene, len: usize, view: &Viewport, o: &Output, ink: Ink) {
    let range = view.drawn_range(len);
    if range.is_empty() || o.lines.len() <= TD_RESISTANCE {
        return;
    }
    let from = range.start.saturating_sub(1);
    let to = (range.end + 1).min(len);
    let half = view.spacing as f64 / SUBPIXEL as f64 / 2.0;
    let x_of = |i: usize| f64::from(view.plot.x0) + view.local_column(i) as f64 + 0.5;
    let width = (TDST_LOGICAL * view.scale).max(1.0) as f32;
    let dash = (DASH_LOGICAL * view.scale).round().max(1.0) as f32;
    let gap = (GAP_LOGICAL * view.scale).round().max(1.0) as f32;
    let shortest = TDST_MIN_LOGICAL * view.scale;
    for k in [TD_SUPPORT, TD_RESISTANCE] {
        let line = &o.lines[k];
        let mut run: Option<(usize, usize, f64)> = None;
        let flush = |run: Option<(usize, usize, f64)>, scene: &mut Scene| {
            let Some((first, last, v)) = run else {
                return;
            };
            let (x0, x1) = (x_of(first) - half, x_of(last) + half);
            if x1 - x0 < shortest {
                // Über den Bildrand hinaus nachsehen, höchstens so weit, bis
                // der Abschnitt lang genug wäre.
                let more = (shortest / (2.0 * half).max(1e-9)).ceil() as usize + 1;
                let same = |j: usize| line.get(j) == Some(&v);
                let (mut a, mut b) = (first, last);
                while first - a < more && a > 0 && same(a - 1) {
                    a -= 1;
                }
                while b - last < more && same(b + 1) {
                    b += 1;
                }
                if x_of(b) - x_of(a) + 2.0 * half < shortest && b + 1 < len {
                    return;
                }
            }
            let y = view.price_to_y(v);
            if !y.is_finite() {
                return;
            }
            let y = (y.floor() + 0.5) as f32;
            scene.strokes.push(Stroke {
                x0: x0 as f32,
                y0: y,
                x1: x1 as f32,
                y1: y,
                width,
                dash,
                gap,
                ink,
                alpha: 255,
                clip: view.plot,
            });
        };
        for i in from..to {
            let v = line.get(i).copied().unwrap_or(f64::NAN);
            match run {
                Some((first, _, level)) if v == level => run = Some((first, i, level)),
                _ => {
                    flush(run, scene);
                    run = v.is_finite().then_some((i, i, v));
                }
            }
        }
        flush(run, scene);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::{BarSize, Change};
    use crate::indicators::{IndicatorSet, SessionRule};
    use crate::instrument::InstrumentKind;
    use crate::nav::{Input, Navigator};
    use crate::view::PlotRect;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 16.0,
    };

    /// Lange Wellen mit Rauschen in Vierteln.
    fn trending(count: usize) -> Vec<Bar> {
        (0..count)
            .map(|i| {
                let t = i as f64;
                let mid = 100.0 + 8.0 * (t / 11.0).sin() + 3.0 * (t / 3.7).cos();
                let close = (mid * 4.0).round() / 4.0;
                let span = 0.25 * (1 + i % 4) as f64;
                Bar {
                    time: 1_800_000_000 + 60 * i as i64,
                    open: close,
                    high: close + span,
                    low: close - span,
                    close,
                    volume: 100.0,
                }
            })
            .collect()
    }

    fn computed(bars: &[Bar]) -> IndicatorSet {
        let zone = crate::tz::exchange_zone("US/Eastern").unwrap();
        let rule = SessionRule::new(InstrumentKind::Stock, zone, BarSize::M1);
        let mut set = IndicatorSet::new(&[Indicator::TdSequential], rule);
        set.update(bars, Change::Full);
        set
    }

    /// Ansicht nach `pinches` Schritten heraus (negativ: hinein).
    fn view_after(bars: &[Bar], pinches: i32) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let mut nav = Navigator::new(0.25);
        nav.layout(bars, plot, 1.0);
        for _ in 0..pinches.unsigned_abs() {
            let zoom = if pinches > 0 { -0.5 } else { 0.5 };
            nav.input(bars, Input::Pinch(zoom));
        }
        nav.layout(bars, plot, 1.0)
    }

    fn candle_box(view: &Viewport, bars: &[Bar], j: usize) -> PixelBox {
        let half = view.body_half() as i64;
        let hi = view.price_to_y(bars[j].high).floor() as i64;
        let lo = view.price_to_y(bars[j].low).floor() as i64;
        (
            view.local_column(j) as i64 - half,
            hi,
            2 * half + 1,
            lo - hi + 1,
        )
    }

    /// Sichtbare Signale (perfektionierte 9, 13) je Kerze.
    fn signals(o: &Output, range: std::ops::Range<usize>) -> Vec<usize> {
        range
            .filter(|&i| {
                let at = |k: usize| o.lines[k][i];
                (at(TD_PERFECT) == 1.0)
                    || at(TD_SELL_COUNTDOWN) == 13.0
                    || at(TD_BUY_COUNTDOWN) == 13.0
            })
            .collect()
    }

    #[test]
    fn numbers_sit_beside_their_candles_and_signals_come_first() {
        let bars = trending(400);
        let set = computed(&bars);
        let o = &set.outputs()[0];
        for pinches in [-3, 0, 2, 10] {
            let view = view_after(&bars, pinches);
            let range = view.drawn_range(bars.len());
            let marks = td_marks(&bars, &bars, &view, set.outputs(), METRICS, &[]);
            let wanted = signals(o, range.clone());
            assert!(!wanted.is_empty(), "Testannahme: Signale im Bild");
            for (n, (rect, l)) in marks.texts.iter().enumerate() {
                assert!(rect.0 >= 0 && rect.0 + rect.2 <= 800);
                assert!(rect.1 >= 0 && rect.1 + rect.3 <= 500);
                // Nur das Ende der Zählungen.
                let number: Option<u32> = l.text.parse().ok();
                assert!(
                    l.text == "+"
                        || number.is_some_and(|n| (7..=9).contains(&n) || (11..=13).contains(&n)),
                    "{l:?}"
                );
                // Farbig nur 9 und 13.
                if matches!(l.style, TextStyle::Up | TextStyle::Down) {
                    assert!(l.text == "9" || l.text == "13", "{l:?}");
                }
                for j in range.clone() {
                    assert!(!boxes_meet(*rect, candle_box(&view, &bars, j)), "{l:?} {j}");
                }
                for (other, _) in &marks.texts[n + 1..] {
                    assert!(!boxes_meet(*rect, *other));
                }
            }
            // Jedes Signal hat eine Zahl oder einen Punkt an seiner Spalte.
            let at_column = |i: usize| {
                let c = view.local_column(i) as i64;
                marks
                    .texts
                    .iter()
                    .filter(|(_, l)| matches!(l.style, TextStyle::Up | TextStyle::Down))
                    .map(|(r, _)| *r)
                    .chain(marks.dots.iter().map(|(r, _)| *r))
                    .any(|r| r.0 <= c && c < r.0 + r.2)
            };
            let spacing = view.spacing as f64 / SUBPIXEL as f64;
            if pinches <= 0 {
                assert!(wanted.iter().all(|&i| at_column(i)), "{wanted:?}");
            }
            // Mit Platz auch 7 und 8 (bzw. 11 und 12), ohne nur die Signale.
            if spacing >= 9.0 {
                assert!(marks.texts.len() > wanted.len(), "auch 7 und 8");
            } else {
                assert!(
                    marks
                        .texts
                        .iter()
                        .all(|(_, l)| matches!(l.style, TextStyle::Up | TextStyle::Down))
                );
            }
            // Beide Fälle kommen vor; weit heraus werden Signale auch Punkte.
            match pinches {
                -3 => assert!(spacing >= 9.0),
                10 => assert!(spacing < 9.0 && !marks.dots.is_empty()),
                _ => {}
            }
        }
    }

    /// Gleiche Kerzen bei 100 (Hoch 100,5, Tief 99,5).
    fn flat(count: usize) -> Vec<Bar> {
        (0..count)
            .map(|i| Bar {
                time: 1_800_000_000 + 60 * i as i64,
                open: 100.0,
                high: 100.5,
                low: 99.5,
                close: 100.0,
                volume: 100.0,
            })
            .collect()
    }

    fn empty_td(len: usize) -> Output {
        Output::new(
            Indicator::TdSequential,
            vec![vec![f64::NAN; len]; crate::indicators::TD_LINES],
        )
    }

    #[test]
    fn only_the_end_of_each_count_is_shown() {
        // Setup 1 bis 9 in Folge, Countdown 1 bis 12, „+“ und 13 je jede
        // zweite Kerze: zu sehen sind 7, 8, 9, 11, 12, + und 13.
        let bars = flat(400);
        let view = Viewport {
            price_lo: 95.0,
            price_hi: 105.0,
            ..view_after(&bars, -1)
        };
        let range = view.drawn_range(bars.len());
        assert!(range.len() >= 44, "{range:?}");
        let start = range.start + 2;
        let mut o = empty_td(bars.len());
        for n in 1..=9 {
            o.lines[TD_BUY_SETUP][start + n] = n as f64;
        }
        for n in 1..=12 {
            o.lines[TD_BUY_COUNTDOWN][start + 10 + 2 * n] = n as f64;
        }
        o.lines[TD_BUY_COUNTDOWN][start + 37] = TD_DEFERRED;
        o.lines[TD_BUY_COUNTDOWN][start + 40] = 13.0;
        let marks = td_marks(&bars, &bars, &view, &[o], METRICS, &[]);
        let mut shown: Vec<&str> = marks.texts.iter().map(|(_, l)| l.text.as_str()).collect();
        shown.sort_unstable();
        assert_eq!(shown, ["+", "11", "12", "13", "7", "8", "9"]);
        assert!(marks.dots.is_empty());
    }

    #[test]
    fn marks_of_candles_outside_the_price_range_are_left_out() {
        let bars = trending(400);
        let set = computed(&bars);
        let view = view_after(&bars, -3);
        assert!(
            !td_marks(&bars, &bars, &view, set.outputs(), METRICS, &[])
                .texts
                .is_empty()
        );
        // Preisbereich weit über bzw. unter allen Kerzen, wie nach
        // Verschieben der Preisskala: nichts am Rand.
        for (lo, hi) in [(500.0, 600.0), (10.0, 20.0)] {
            let moved = Viewport {
                price_lo: lo,
                price_hi: hi,
                ..view
            };
            let marks = td_marks(&bars, &bars, &moved, set.outputs(), METRICS, &[]);
            assert!(marks.texts.is_empty() && marks.dots.is_empty(), "{lo}");
        }
    }

    #[test]
    fn a_setup_number_never_covers_the_dot_of_a_thirteen() {
        // Kerze `i` mit Verkaufs-Setup 8 und Countdown 13; der Platz der 13
        // (eine Zeile außen) ist belegt: Sie wird ein Punkt in der Zeile
        // an der Kerze, und die 8 darf ihn nicht verdecken.
        let bars = flat(400);
        // Fester Preisbereich: die Kerzen mitten in der Fläche.
        let view = Viewport {
            price_lo: 95.0,
            price_hi: 105.0,
            ..view_after(&bars, -3)
        };
        let i = view.drawn_range(bars.len()).end - 10;
        let mut o = empty_td(bars.len());
        o.lines[TD_SELL_SETUP][i] = 8.0;
        o.lines[TD_SELL_COUNTDOWN][i] = 13.0;
        let text_h = i64::from(METRICS.box_height(1.0));
        let gap = TD_GAP_LOGICAL as i64;
        let top = view.price_to_y(100.5).floor() as i64;
        let center = view.local_column(i) as i64;
        let blocked = (center - 30, top - gap - 2 * text_h, 60, text_h);
        let marks = td_marks(&bars, &bars, &view, &[o.clone()], METRICS, &[blocked]);
        assert_eq!(marks.dots.len(), 1);
        for (r, l) in &marks.texts {
            assert!(!boxes_meet(*r, marks.dots[0].0), "{l:?}");
        }
        // Ohne Belegung stehen beide Zahlen.
        let marks = td_marks(&bars, &bars, &view, &[o], METRICS, &[]);
        assert_eq!(marks.texts.len(), 2);
        assert!(marks.dots.is_empty());
    }

    #[test]
    fn sell_numbers_stand_above_and_buy_numbers_below() {
        let bars = trending(400);
        let set = computed(&bars);
        let o = &set.outputs()[0];
        let view = view_after(&bars, -1);
        let marks = td_marks(&bars, &bars, &view, set.outputs(), METRICS, &[]);
        let range = view.drawn_range(bars.len());
        let mut checked = 0;
        for i in range.clone() {
            let c = view.local_column(i) as i64;
            let centered = |r: &PixelBox| r.0 + r.2 / 2 == c || r.0 + (r.2 - 1) / 2 == c;
            let (top, bottom) = {
                let b = candle_box(&view, &bars, i);
                (b.1, b.1 + b.3)
            };
            for (r, l) in marks.texts.iter().filter(|(r, _)| centered(r)) {
                let sell = [TD_SELL_SETUP, TD_SELL_COUNTDOWN]
                    .iter()
                    .any(|&k| o.lines[k][i].is_finite());
                let above = r.1 + r.3 <= top;
                let below = r.1 >= bottom;
                assert!(above || below, "{l:?}");
                if above {
                    assert!(sell, "{l:?} über Kerze {i}");
                } else {
                    let buy = [TD_BUY_SETUP, TD_BUY_COUNTDOWN]
                        .iter()
                        .any(|&k| o.lines[k][i].is_finite());
                    assert!(buy, "{l:?} unter Kerze {i}");
                }
                checked += 1;
            }
        }
        assert!(checked >= 5, "{checked}");
    }

    #[test]
    fn a_level_running_past_the_edge_is_measured_in_full() {
        // Ansicht weit in der Vergangenheit; eine lange Linie beginnt kurz
        // vor dem rechten Rand und läuft darüber hinaus, eine kurze liegt
        // ganz im Bild.
        let bars = flat(2000);
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 800,
            height: 500,
        };
        let mut nav = Navigator::new(0.25);
        nav.layout(&bars, plot, 1.0);
        nav.pan_px(&bars, 4000.0);
        let view = nav.layout(&bars, plot, 1.0);
        let range = view.drawn_range(bars.len());
        assert!(range.end + 200 < bars.len(), "{range:?}");
        let spacing = view.spacing as f64 / SUBPIXEL as f64;
        assert!(3.0 * spacing < TDST_MIN_LOGICAL, "{spacing}");
        let mut o = empty_td(bars.len());
        for i in range.end - 1..range.end + 150 {
            o.lines[TD_RESISTANCE][i] = 100.25;
        }
        let middle = (range.start + range.end) / 2;
        for i in middle..middle + 2 {
            o.lines[TD_SUPPORT][i] = 99.75;
        }
        let mut scene = Scene::default();
        draw_levels(&mut scene, bars.len(), &view, &o, Ink::Study(0));
        let y = |p: f64| (view.price_to_y(p).floor() + 0.5) as f32;
        assert_eq!(scene.strokes.len(), 1);
        assert_eq!(scene.strokes[0].y0, y(100.25));
    }

    #[test]
    fn tdst_lines_are_dashed_and_horizontal_and_short_old_ones_drop() {
        let bars = trending(400);
        let set = computed(&bars);
        let o = &set.outputs()[0];
        // Abschnitte gleicher Höhe unter den gezeichneten Kerzen.
        let runs = |view: &Viewport| -> usize {
            let range = view.drawn_range(bars.len());
            let from = range.start.saturating_sub(1);
            let to = (range.end + 1).min(bars.len());
            [TD_SUPPORT, TD_RESISTANCE]
                .iter()
                .map(|&k| {
                    (from..to)
                        .filter(|&i| {
                            let v = o.lines[k][i];
                            v.is_finite() && (i == from || o.lines[k][i - 1] != v)
                        })
                        .count()
                })
                .sum()
        };
        let last_x = |view: &Viewport| view.local_column(bars.len() - 1) as f32 + 0.5;
        for (pinches, all) in [(-3, true), (10, false)] {
            let view = view_after(&bars, pinches);
            let mut scene = Scene::default();
            draw_levels(&mut scene, bars.len(), &view, o, Ink::Study(3));
            assert!(!scene.strokes.is_empty());
            for s in &scene.strokes {
                assert_eq!(s.y0, s.y1);
                assert!(s.x1 > s.x0 && s.dash > 0.0 && s.gap > 0.0);
                assert_eq!(s.ink, Ink::Study(3));
                assert_eq!(s.clip, view.plot);
                // Kurz nur die geltende bis zur letzten Kerze.
                assert!(f64::from(s.x1 - s.x0) >= TDST_MIN_LOGICAL || s.x1 > last_x(&view));
            }
            // Nah je Abschnitt eine Linie, weit heraus weniger.
            if all {
                assert_eq!(scene.strokes.len(), runs(&view));
            } else {
                assert!(scene.strokes.len() < runs(&view));
            }
        }
    }
}
