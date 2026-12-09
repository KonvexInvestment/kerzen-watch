//! Zeichnen der Jahreseröffnungen vergangener Jahre
//! ([`crate::Indicator::YearlyOpen`]): je ein Stück Linie über das Jahr in
//! der Börsenzeitzone, von der ersten Kerze des Charts ab Jahresbeginn bis
//! zur letzten vor dem nächsten, in der Farbe der Schlüssel-Niveaus, mit
//! `YO 2025` am linken Ende des sichtbaren Stücks. Kein Preis an der
//! Achse. Die neueste steht als Preislinie über den ganzen Chart
//! ([`crate::year_open_line`]).
//!
//! - Ein Jahr ohne Kerze im Chart fehlt, ebenso ein Stück außerhalb des
//!   Preisbereichs.
//! - Der Text fehlt, wenn das sichtbare Stück kürzer ist als sein Kasten
//!   oder der Kasten einen anderen Text der Fläche berührt (`taken`).

use jiff::tz::TimeZone;

use super::{PixelBox, boxes_meet, label, overlay};
use crate::bar::Bar;
use crate::chart::ChartLayout;
use crate::geometry::{Ink, Label, Scene, TextStyle};
use crate::indicators::yearly_open::{YearOpen, year_span};
use crate::price_lines::LineKind;
use crate::text::TextMetrics;
use crate::view::Viewport;

/// Zeichnet die Stücke von `opens` und gibt die Texte mit ihren Kästen
/// zurück. `pin_top`: darüber steht kein Text (Zustand oben in der Fläche).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_year_pieces(
    scene: &mut Scene,
    bars: &[Bar],
    view: &Viewport,
    layout: &ChartLayout,
    metrics: TextMetrics,
    zone: &TimeZone,
    opens: &[YearOpen],
    pin_top: i64,
    taken: &[PixelBox],
) -> Vec<(PixelBox, Label)> {
    let p = layout.plot;
    let (pw, ph) = (i64::from(p.width), i64::from(p.height));
    let (pad_x, box_h) = (i64::from(layout.pad_x), i64::from(layout.box_h));
    let scale = layout.scale;
    let half = (view.spacing_px() / 2.0).round() as i128;
    let ink = Ink::Line(LineKind::KeyLevel);
    let mut out: Vec<(PixelBox, Label)> = Vec::new();
    for o in opens {
        let Some((start, end)) = year_span(o.year, zone) else {
            continue;
        };
        let first = bars.partition_point(|b| b.time < start);
        let after = bars.partition_point(|b| b.time < end);
        if first >= after || !o.open.is_finite() {
            continue;
        }
        let row = view.local_row(o.open);
        if !(0..ph).contains(&row) {
            continue;
        }
        let left = (view.local_column(first) - half).max(0);
        let right = (view.local_column(after - 1) + half + 1).min(i128::from(pw));
        if right <= left {
            continue;
        }
        let (left, right) = (left as i64, right as i64);
        scene
            .overlays
            .extend(overlay(left, row, right - left, 1, ink));
        let text = o.text();
        let box_w = i64::from(metrics.box_width(&text, scale)) + 2 * pad_x;
        let box_left = left + pad_x;
        let top = row - (box_h - 1) / 2;
        let rect = (box_left, top, box_w, box_h);
        let fits = box_left + box_w <= right
            && top >= pin_top
            && top + box_h <= ph
            && !taken
                .iter()
                .chain(out.iter().map(|(r, _)| r))
                .any(|t| boxes_meet(*t, rect));
        if !fits {
            continue;
        }
        out.extend(
            label(
                text,
                box_left + pad_x,
                top,
                TextStyle::Line(LineKind::KeyLevel),
                p,
            )
            .map(|l| (rect, l)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{Input, Navigator};
    use jiff::civil::date;

    fn chicago() -> TimeZone {
        TimeZone::get("America/Chicago").unwrap()
    }

    fn day(d: jiff::civil::Date) -> i64 {
        chicago()
            .to_timestamp(d.at(0, 0, 0, 0))
            .unwrap()
            .as_second()
    }

    /// Tageskerzen vom 1.12.2024 bis 31.1.2026, Preise 95 bis 105.
    fn bars() -> Vec<Bar> {
        let mut out = Vec::new();
        let mut d = date(2024, 12, 1);
        while d <= date(2026, 1, 31) {
            out.push(Bar {
                time: day(d),
                open: 100.0,
                high: 105.0,
                low: 95.0,
                close: 100.0,
                volume: 1.0,
            });
            d = d.tomorrow().unwrap();
        }
        out
    }

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 16.0,
    };

    /// Weit genug heraus, dass der Januar 2025 im Bild ist; Preise 90 bis 110.
    fn setup(bars: &[Bar]) -> (ChartLayout, Viewport) {
        let layout = ChartLayout::new(1600, 600, 1.0, METRICS, 7);
        let jan25 = bars.partition_point(|b| b.time < day(date(2025, 1, 1)));
        let mut nav = Navigator::new(0.25);
        let mut view = nav.layout(bars, layout.plot, 1.0);
        for _ in 0..12 {
            if view.drawn_range(bars.len()).start + 20 < jan25 {
                break;
            }
            nav.input(bars, Input::Pinch(-0.5));
            view = nav.layout(bars, layout.plot, 1.0);
        }
        assert!(view.drawn_range(bars.len()).start + 20 < jan25);
        (
            layout,
            Viewport {
                price_lo: 90.0,
                price_hi: 110.0,
                ..view
            },
        )
    }

    #[test]
    fn each_older_year_gets_a_piece_over_its_own_bars() {
        let bars = bars();
        let (layout, view) = setup(&bars);
        let mut scene = Scene::default();
        let opens = [
            YearOpen {
                year: 2024,
                time: bars[0].time,
                open: 97.0,
            },
            YearOpen {
                year: 2025,
                time: day(date(2025, 1, 2)),
                open: 103.0,
            },
            // Ohne Kerze im Chart: kein Stück.
            YearOpen {
                year: 2023,
                time: 0,
                open: 99.0,
            },
        ];
        let texts = draw_year_pieces(
            &mut scene,
            &bars,
            &view,
            &layout,
            METRICS,
            &chicago(),
            &opens,
            0,
            &[],
        );
        let pieces: Vec<_> = scene.overlays.iter().map(|o| (o.x, o.y, o.w)).collect();
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        let jan25 = bars
            .iter()
            .position(|b| b.time == day(date(2025, 1, 1)))
            .unwrap();
        let jan26 = bars
            .iter()
            .position(|b| b.time == day(date(2026, 1, 1)))
            .unwrap();
        let half = (view.spacing_px() / 2.0).round() as i128;
        // 2024: vom linken Rand bis zur letzten Kerze vor dem 1.1.2025.
        let end24 = (view.local_column(jan25 - 1) + half + 1) as i64;
        assert_eq!(i64::from(pieces[0].0) + i64::from(pieces[0].2), end24);
        // 2025: ab der ersten Kerze im Jahr bis vor den 1.1.2026.
        assert_eq!(
            i64::from(pieces[1].0),
            (view.local_column(jan25) - half) as i64
        );
        let end25 = (view.local_column(jan26 - 1) + half + 1) as i64;
        assert_eq!(i64::from(pieces[1].0) + i64::from(pieces[1].2), end25);
        assert_eq!(i64::from(pieces[1].1), view.local_row(103.0));
        // Je ein Text am linken Ende.
        let words: Vec<&str> = texts.iter().map(|(_, l)| l.text.as_str()).collect();
        assert_eq!(words, ["YO 2024", "YO 2025"]);
        assert!(texts[1].0.0 > i64::from(pieces[1].0));
    }

    #[test]
    fn pieces_outside_the_prices_and_crowded_texts_are_left_out() {
        let bars = bars();
        let (layout, view) = setup(&bars);
        let mut scene = Scene::default();
        let open = |year, open| YearOpen {
            year,
            time: 0,
            open,
        };
        let row = view.local_row(103.0);
        // Ein anderer Text liegt dort, wo der von 2025 stünde.
        let taken = [(0, row - 20, 1600, 40)];
        let texts = draw_year_pieces(
            &mut scene,
            &bars,
            &view,
            &layout,
            METRICS,
            &chicago(),
            &[open(2024, 150.0), open(2025, 103.0)],
            0,
            &taken,
        );
        assert_eq!(scene.overlays.len(), 1, "2024 liegt über dem Preisbereich");
        assert!(texts.is_empty(), "der Text weicht");
    }
}
