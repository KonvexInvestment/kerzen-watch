//! Punktfolge des Parabolic SAR und die beiden Zeitversätze der Ichimoku-Linien.

use super::{BAND_ALPHA, LINE_LOGICAL, Output, Scene, Viewport, line_color, polyline, sample};
use crate::{DrawingColor, Fill, Ink, Overlay, PlotRect, PriceFormat, TextStyle};

pub(super) fn dots(
    scene: &mut Scene,
    view: &Viewport,
    points: &[(usize, f64)],
    values: &[f64],
    ink: Ink,
) {
    let size = (4.0 * view.scale)
        .round()
        .clamp(1.0, view.body_width() as f64) as u32;
    let clip = view.plot;
    let radius = f64::from(size) / 2.0;
    for &(i, x) in points {
        let Some(&v) = values.get(i).filter(|v| v.is_finite()) else {
            continue;
        };
        let left = (x - radius).round();
        let top = (view.price_to_y(v) - radius).round();
        // Rechtecke haben keinen eigenen Clip. Am Rand keine Punkte
        // außerhalb der Kerzenfläche auf die Achse zeichnen.
        if left >= f64::from(clip.x0)
            && top >= f64::from(clip.y0)
            && left + f64::from(size) <= f64::from(clip.x0) + f64::from(clip.width)
            && top + f64::from(size) <= f64::from(clip.y0) + f64::from(clip.height)
        {
            scene.overlays.push(Overlay {
                x: left as i32,
                y: top as i32,
                w: size,
                h: size,
                radius: size.div_ceil(2) as u16,
                ink,
            });
        }
    }
}

/// Die Legende folgt den gezeichneten Punkten am Fadenkreuz. Für die
/// zurückversetzte Schlusskurslinie fehlt am rechten Ende noch ein Wert.
pub(super) fn ichimoku_values(
    o: &Output,
    i: usize,
    shift: usize,
    format: &PriceFormat,
    color: u8,
) -> Vec<(String, TextStyle)> {
    [
        ("T", Some(i)),
        ("K", Some(i)),
        ("A", i.checked_sub(shift)),
        ("B", i.checked_sub(shift)),
        ("Ch", i.checked_add(shift)),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(line, (name, index))| {
        let &v = o.lines.get(line)?.get(index?)?;
        v.is_finite().then(|| {
            (
                format!("{name} {}", format.exact_text(v)),
                line_color(o.indicator, line, color).1,
            )
        })
    })
    .collect()
}

pub(super) fn ichimoku(
    scene: &mut Scene,
    view: &Viewport,
    points: &[(usize, f64)],
    output: &Output,
    shift: usize,
    color: u8,
) {
    let [tenkan, kijun, a, b, close] = output.lines.as_slice() else {
        return;
    };
    let clip = view.plot;
    let y = |v| view.price_to_y(v);
    let width = (LINE_LOGICAL * view.scale) as f32;
    // Auch rechts der letzten Kerze kann die Wolke noch sichtbar sein.
    // Nur die Anzeige hat dort weitere Spalten, die Reihe endet wie zuvor.
    let mut leading = sample(view, a.len().saturating_add(shift));
    leading.retain_mut(|(i, _)| {
        if let Some(source) = i.checked_sub(shift) {
            *i = source;
            true
        } else {
            false
        }
    });
    let trailing: Vec<_> = points
        .iter()
        .map(|&(i, x)| (i.saturating_add(shift), x))
        .collect();
    let edge = |(i, x): (usize, f64)| {
        let (a, b) = (y(*a.get(i)?), y(*b.get(i)?));
        (a.is_finite() && b.is_finite()).then_some((x, a, b))
    };
    for pair in leading.windows(2) {
        if let (Some(left), Some(right)) = (edge(pair[0]), edge(pair[1])) {
            cloud_segment(scene, left, right, clip);
        }
    }
    for (positions, values, line, factor) in [
        (&leading[..], a, 2, 0.65),
        (&leading[..], b, 3, 0.65),
        (&trailing[..], close, 4, 0.75),
        (points, tenkan, 0, 1.0),
        (points, kijun, 1, 1.0),
    ] {
        let (ink, _) = line_color(output.indicator, line, color);
        polyline(scene, positions, values, y, width * factor, ink, clip);
    }
}

/// Bei einem Schnitt entstehen zwei Dreiecke mit verschiedener Farbe.
/// Ein einziges Viereck würde sich selbst kreuzen.
fn cloud_segment(
    scene: &mut Scene,
    (left, a0, b0): (f64, f64, f64),
    (right, a1, b1): (f64, f64, f64),
    clip: PlotRect,
) {
    let fill = |scene: &mut Scene, points: [(f64, f64); 4], difference: f64| {
        scene.fills.push(Fill {
            points: points.map(|(x, y)| (x as f32, y as f32)),
            ink: Ink::Drawing(if difference > 0. {
                DrawingColor::Teal
            } else {
                DrawingColor::Red
            }),
            alpha: BAND_ALPHA * 2,
            clip,
        });
    };
    let d0 = b0 - a0;
    let d1 = b1 - a1;
    if d0 * d1 < 0. {
        let t = d0 / (d0 - d1);
        let cross = (left + t * (right - left), a0 + t * (a1 - a0));
        fill(scene, [(left, a0), cross, cross, (left, b0)], d0);
        fill(scene, [cross, (right, a1), (right, b1), cross], d1);
    } else if d0 != 0. || d1 != 0. {
        fill(
            scene,
            [(left, a0), (right, a1), (right, b1), (left, b0)],
            d0 + d1,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_changes_color_at_the_intersection() {
        let mut scene = Scene::default();
        let clip = PlotRect {
            x0: 0,
            y0: 0,
            width: 30,
            height: 40,
        };
        cloud_segment(&mut scene, (2., 10., 20.), (14., 30., 10.), clip);
        assert_eq!(scene.fills.len(), 2);
        assert_eq!(scene.fills[0].ink, Ink::Drawing(DrawingColor::Teal));
        assert_eq!(scene.fills[1].ink, Ink::Drawing(DrawingColor::Red));
        assert_eq!(scene.fills[0].points[1], scene.fills[1].points[0]);
        assert_eq!(scene.fills[0].points[1].0, 6.);
    }
}
