//! Rolls im fortlaufenden Futures-Chart ([`crate::continuous`]): je Roll
//! eine dezente senkrechte gestrichelte Linie an der Kerzengrenze, ab der
//! der neue Kontrakt gilt, mit kurzer Beschriftung oben in der Fläche, etwa
//! `Roll H7`. Ein Roll ohne verglichene Kerze ([`RollMark::matched`]) ist
//! blasser und trägt ein Fragezeichen (`Roll H7 ?`): Sein Versatz ist 0
//! gesetzt, der Sprung im Chart kann echt oder eine Lücke sein.
//!
//! Gezeichnet wird über [`crate::chart::Decor::rolls`]: die Linien mit den
//! Verfallsmarken der Optionen ([`crate::option_view`]), die Texte erst,
//! wenn Name, Legende und Werte des Fadenkreuzes stehen. Sie beginnen oben
//! in der Fläche und rücken unter jeden dieser Kästen, statt wie die Texte
//! der Preislinien unter ihnen zu verschwinden.

use crate::bar::Bar;
use crate::chart::ChartLayout;
use crate::continuous::RollMark;
use crate::geometry::{Ink, Label, Scene, Stroke, TextStyle};
use crate::price_lines::{DASH_LOGICAL, GAP_LOGICAL};
use crate::text::TextMetrics;
use crate::view::Viewport;

/// Deckkraft der Linie eines verglichenen Rolls.
pub const ROLL_ALPHA: u8 = 150;
/// Deckkraft der Linie eines Rolls ohne verglichene Kerze: blasser, aber
/// auf beiden Farben noch zu sehen.
pub const ROLL_UNMATCHED_ALPHA: u8 = 95;

/// Monatskürzel und Jahr eines Kontraktnamens, etwa `H7` aus `ESH7` oder
/// `MESZ6`; ohne erkennbaren Monat der ganze Name.
pub fn contract_short(name: &str) -> &str {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 || digits > 2 || name.len() <= digits + 1 {
        return name;
    }
    let at = name.len() - digits - 1;
    match name.as_bytes()[at] {
        b'F' | b'G' | b'H' | b'J' | b'K' | b'M' | b'N' | b'Q' | b'U' | b'V' | b'X' | b'Z' => {
            &name[at..]
        }
        _ => name,
    }
}

/// Beschriftung eines Rolls: `Roll H7`, ohne verglichene Kerze `Roll H7 ?`.
pub fn roll_label(mark: &RollMark) -> String {
    let short = contract_short(&mark.to.name);
    if mark.matched() {
        format!("Roll {short}")
    } else {
        format!("Roll {short} ?")
    }
}

/// Stelle der Linie eines Rolls zur Zeit `time` in `bars`: die Kerze, ab der
/// der neue Kontrakt gilt. Genau an der ersten Kerze steht die Linie an
/// ihrem linken Rand: Dort endet die Historie, etwa an einem Roll ohne
/// Vergleich (Codex R3). `None` vor der ersten Kerze und nach der letzten.
pub fn roll_index(bars: &[Bar], time: i64) -> Option<usize> {
    let i = bars.partition_point(|b| b.time < time);
    match bars.get(i) {
        Some(b) if i > 0 || b.time == time => Some(i),
        _ => None,
    }
}

/// Ein sichtbarer Roll: Spalte der Linie in der Fläche und sein Text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RollAt {
    col: i64,
    text: String,
}

/// Zeichnet die Linien der Rolls in `scene` (unter Text und Fadenkreuz) und
/// gibt die sichtbaren für [`place_roll_labels`] zurück.
pub(crate) fn draw_roll_lines(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    marks: &[RollMark],
) -> Vec<RollAt> {
    let p = layout.plot;
    if bars.is_empty() || !p.is_drawable() {
        return Vec::new();
    }
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let scale = layout.scale;
    let mut shown = Vec::new();
    for mark in marks {
        let Some(i) = roll_index(bars, mark.time) else {
            continue;
        };
        let x = view.index_to_x(i as f64) - f64::from(p.x0);
        if !(x.is_finite() && x >= 0.0 && x < pw as f64) {
            continue;
        }
        let col = x.floor() as i64;
        let sx = (f64::from(p.x0) + col as f64 + 0.5) as f32;
        let alpha = if mark.matched() {
            ROLL_ALPHA
        } else {
            ROLL_UNMATCHED_ALPHA
        };
        scene.strokes.push(Stroke {
            x0: sx,
            y0: p.y0 as f32,
            x1: sx,
            y1: (i64::from(p.y0) + ph) as f32,
            width: scale.max(1.0) as f32,
            dash: (DASH_LOGICAL * scale).round().max(1.0) as f32,
            gap: (GAP_LOGICAL * scale).round().max(1.0) as f32,
            ink: Ink::Crosshair,
            alpha,
            clip: p,
        });
        shown.push(RollAt {
            col,
            text: roll_label(mark),
        });
    }
    shown
}

/// Texte der Rolls aus [`draw_roll_lines`] mit ihren Kästen in Koordinaten
/// der Fläche (wie die Texte der Preislinien): rechts neben der Linie im
/// neuen Kontrakt, am rechten Rand links davon, ab `pin_top` (unter dem
/// Zustand oben rechts) und unter jedem Kasten in `taken` (Texte der
/// Preislinien, Name, Legende, Werte des Fadenkreuzes). Was nicht mehr in
/// die Fläche passt, fehlt.
pub(crate) fn place_roll_labels(
    shown: Vec<RollAt>,
    layout: &ChartLayout,
    metrics: TextMetrics,
    pin_top: i64,
    taken: &[(i64, i64, i64, i64)],
) -> Vec<((i64, i64, i64, i64), Label)> {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (pad_x, box_h) = (i64::from(layout.pad_x), i64::from(layout.box_h));
    let scale = layout.scale;
    let gap = (2.0 * scale).round() as i64;
    let mut placed: Vec<(i64, i64, i64, i64)> = taken.to_vec();
    let mut out = Vec::new();
    for RollAt { col, text } in shown {
        let box_w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
        if box_w > pw {
            continue;
        }
        let left = if col + 1 + gap + box_w <= pw {
            col + 1 + gap
        } else {
            (col - gap - box_w).max(0)
        };
        let mut top = pin_top.max(0);
        while let Some(hit) = placed
            .iter()
            .find(|r| overlaps((left, top, box_w, box_h), **r))
        {
            top = hit.1 + hit.3 + 1;
        }
        if top + box_h > ph {
            continue;
        }
        let (Ok(l), Ok(t)) = (i32::try_from(left + pad_x), i32::try_from(top)) else {
            continue;
        };
        let rect = (left, top, box_w, box_h);
        placed.push(rect);
        out.push((
            rect,
            Label {
                face: Default::default(),
                text,
                left: p.x0.saturating_add(l),
                top: p.y0.saturating_add(t),
                style: TextStyle::Normal,
                clip: p,
            },
        ));
    }
    out
}

/// Ob sich zwei Kästen `(x, y, b, h)` überlappen.
fn overlaps(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{Decor, chart_scene};
    use crate::continuous::ContractTag;
    use crate::nav::Navigator;
    use crate::time_axis::TimeIndex;
    use jiff::tz::TimeZone;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let p = 4000.0 + ((i * 7) % 40) as f64 * 0.25;
                Bar {
                    time: 1_796_000_000 + 300 * i as i64,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p + 0.5,
                    volume: 0.0,
                }
            })
            .collect()
    }

    fn mark(time: i64, from: &str, to: &str, matched: bool) -> RollMark {
        RollMark {
            time,
            from: ContractTag {
                con_id: 1,
                name: from.into(),
            },
            to: ContractTag {
                con_id: 2,
                name: to.into(),
            },
            offset: if matched { 12.5 } else { 0.0 },
            compared_at: matched.then_some(time - 300),
            shift: 12.5,
        }
    }

    #[test]
    fn labels_name_the_new_contract_short() {
        assert_eq!(contract_short("ESH7"), "H7");
        assert_eq!(contract_short("MESZ6"), "Z6");
        assert_eq!(contract_short("VXF27"), "F27");
        assert_eq!(contract_short("ES"), "ES");
        assert_eq!(contract_short("7"), "7");
        assert_eq!(contract_short("XYZ123"), "XYZ123");
        assert_eq!(contract_short("ESA7"), "ESA7");
        assert_eq!(roll_label(&mark(0, "ESZ6", "ESH7", true)), "Roll H7");
        assert_eq!(roll_label(&mark(0, "ESZ6", "ESH7", false)), "Roll H7 ?");
    }

    #[test]
    fn a_roll_is_a_dashed_line_at_the_bar_boundary_with_its_label_on_top() {
        let data = bars(200);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        let (pw, ph) = (layout.plot.width as f32, layout.plot.height as f32);
        // Roll genau auf Kerze 150, einer zwischen zwei Kerzen (vor 170
        // gehört 170 dem neuen), einer vor allen Kerzen und einer danach.
        let marks = [
            mark(data[150].time, "ESZ6", "ESH7", true),
            mark(data[169].time + 1, "ESH7", "ESM7", false),
            mark(data[0].time - 300, "ESU6", "ESZ6", true),
            mark(data[199].time + 300, "ESM7", "ESU7", true),
        ];
        let decor = Decor {
            rolls: &marks,
            ..Decor::minimal(&index, None, METRICS)
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let strokes: Vec<&Stroke> = scene
            .strokes
            .iter()
            .filter(|s| s.alpha == ROLL_ALPHA || s.alpha == ROLL_UNMATCHED_ALPHA)
            .collect();
        assert_eq!(strokes.len(), 2, "nur Rolls zwischen zwei Kerzen");
        for (s, i, alpha) in [
            (strokes[0], 150, ROLL_ALPHA),
            (strokes[1], 170, ROLL_UNMATCHED_ALPHA),
        ] {
            let x = view.index_to_x(i as f64) as f32;
            assert!((s.x0 - x).abs() <= 1.0 && s.x0 == s.x1, "{} {x}", s.x0);
            assert!((0.0..pw).contains(&s.x0));
            assert_eq!((s.y0, s.y1), (0.0, ph));
            assert!(s.dash > 0.0);
            assert_eq!(s.alpha, alpha);
        }
        // Der ohne Vergleich blasser, in derselben Farbe.
        assert!(strokes.iter().all(|s| s.ink == Ink::Crosshair));
        assert!(strokes[1].alpha < strokes[0].alpha);
        let texts: Vec<&Label> = scene
            .labels
            .iter()
            .filter(|l| l.text.starts_with("Roll"))
            .collect();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].text, "Roll H7");
        assert_eq!(texts[1].text, "Roll M7 ?");
        assert!(texts.iter().all(|l| l.style == TextStyle::Normal));
        // Rechts der Linie, oben in der Fläche.
        assert!(texts[0].left as f32 > strokes[0].x0);
        assert_eq!(texts[0].top, 0);
        // Ohne Rolls nichts davon.
        let bare = chart_scene(
            &data,
            &view,
            &layout,
            Decor::minimal(&index, None, METRICS),
            None,
        );
        assert!(bare.labels.iter().all(|l| !l.text.starts_with("Roll")));
        assert!(
            bare.strokes
                .iter()
                .all(|s| s.alpha != ROLL_ALPHA && s.alpha != ROLL_UNMATCHED_ALPHA)
        );
    }

    #[test]
    fn a_roll_at_the_first_bar_stands_at_its_left_edge() {
        let data = bars(5);
        assert_eq!(roll_index(&data, data[0].time), Some(0));
        assert_eq!(roll_index(&data, data[0].time - 1), None, "davor");
        assert_eq!(roll_index(&data, data[0].time + 1), Some(1));
        assert_eq!(roll_index(&data, data[4].time), Some(4));
        assert_eq!(roll_index(&data, data[4].time + 1), None, "danach");
        assert_eq!(roll_index(&[], 0), None);
    }

    #[test]
    fn a_label_under_the_name_moves_below_it_instead_of_vanishing() {
        let data = bars(200);
        let index = TimeIndex::new(&data, TimeZone::get("America/Chicago").unwrap(), 300);
        let layout = ChartLayout::new(1200, 700, 1.0, METRICS, 7);
        let view = Navigator::new(0.25).layout(&data, layout.plot, 1.0);
        // Die erste Kerze ganz im Bild, die Linie also links unter dem Namen.
        let first = view.x_to_index(f64::from(layout.plot.x0) + 12.0).ceil() as usize;
        let marks = [mark(data[first].time, "ESZ6", "ESH7", false)];
        let decor = Decor {
            rolls: &marks,
            name: Some("ES fortl. · 5m"),
            ..Decor::minimal(&index, None, METRICS)
        };
        let scene = chart_scene(&data, &view, &layout, decor, None);
        let text = scene
            .labels
            .iter()
            .find(|l| l.text == "Roll H7 ?")
            .expect("Text unter dem Namen");
        let name = scene
            .labels
            .iter()
            .find(|l| l.text.starts_with("ES fortl."))
            .unwrap();
        assert!(
            text.top >= name.top + layout.box_h as i32,
            "{} {}",
            text.top,
            name.top
        );
    }
}
