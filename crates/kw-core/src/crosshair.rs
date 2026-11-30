//! Fadenkreuz (Plan S4.4).
//!
//! - **Treffer:** die gezeichnete Spalte. Ab einem Pixel je Kerze ist es die
//!   Kerze, in deren Platz die Maus steht; das Kreuz sitzt auf ihrer Spalte.
//!   Unter einem Pixel je Kerze ist es die Pixelspalte unter der Maus mit
//!   allen Kerzen, deren Mitte dort liegt, zusammengefasst wie beim
//!   Zeichnen ([`crate::geometry::columns`]).
//! - **Werte:** O H L C der Spalte mit max(Stellen von minTick,
//!   tatsächliche Stellen der vier Werte), höchstens [`MAX_DECIMALS`]; die
//!   tatsächlichen Stellen sind die der kürzesten Darstellung, also des
//!   Rohwerts.
//! - **Preis an der Maus:** Preis in der Mitte der Zeile unter der Maus mit
//!   den Stellen der Preisachse.

use crate::bar::Bar;
use crate::decimal::{MAX_DECIMALS, Tick, format_fixed, shortest_decimals};
use crate::geometry::Column;
use crate::view::{SUBPIXEL, Viewport};

/// Lage des Fadenkreuzes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crosshair {
    /// Getroffene Spalte; `column.x` ist die absolute Pixelspalte.
    pub column: Column,
    /// Zeile unter der Maus relativ zum oberen Rand der Fläche.
    pub row: i64,
    /// Preis in der Mitte dieser Zeile.
    pub price: f64,
}

/// Erster Index in `0..len`, für den `pred` gilt (monoton).
fn first_true(len: usize, pred: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0usize, len);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if pred(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

/// Fasst `bars[first..=last]` zu einer Spalte zusammen.
fn column(bars: &[Bar], view: &Viewport, first: usize, last: usize) -> Column {
    let slice = &bars[first..=last];
    Column {
        x: view.column_of(first),
        first,
        last,
        open: slice[0].open,
        high: slice
            .iter()
            .map(|b| b.high)
            .fold(f64::NEG_INFINITY, f64::max),
        low: slice.iter().map(|b| b.low).fold(f64::INFINITY, f64::min),
        close: slice[slice.len() - 1].close,
    }
}

/// Getroffene Spalte an der physischen x-Position, wenn sie in der Fläche
/// liegt.
pub fn hit(bars: &[Bar], view: &Viewport, x: f64) -> Option<Column> {
    let len = bars.len();
    if len == 0 || !view.plot.is_drawable() || !x.is_finite() {
        return None;
    }
    let width = i128::from(view.plot.width);
    let px = x.floor() as i128 - i128::from(view.plot.x0);
    if !(0..width).contains(&px) {
        return None;
    }
    if view.spacing >= SUBPIXEL {
        // Höchstens eine Kerze je Spalte: die, in deren Platz die Maus steht.
        let i = view.x_to_index(x).floor();
        if !(i >= 0.0 && i < len as f64) {
            return None;
        }
        let i = i as usize;
        let c = view.local_column(i);
        return (0..width).contains(&c).then(|| column(bars, view, i, i));
    }
    let first = first_true(len, |i| view.local_column(i) >= px);
    let end = first_true(len, |i| view.local_column(i) > px);
    (first < end).then(|| column(bars, view, first, end - 1))
}

/// Fadenkreuz für die Mausposition (physische Pixel im Fenster), wenn die
/// Maus über der Fläche steht und eine Spalte trifft.
pub fn crosshair(bars: &[Bar], view: &Viewport, cursor: Option<(f64, f64)>) -> Option<Crosshair> {
    let (x, y) = cursor?;
    if !y.is_finite() {
        return None;
    }
    let row = y.floor() as i128 - i128::from(view.plot.y0);
    if !(0..i128::from(view.plot.height)).contains(&row) {
        return None;
    }
    let column = hit(bars, view, x)?;
    let center = f64::from(view.plot.y0) + row as f64 + 0.5;
    Some(Crosshair {
        column,
        row: row as i64,
        price: view.y_to_price(center),
    })
}

/// Stellen für O H L C einer Spalte.
pub fn ohlc_decimals(column: &Column, tick: Option<Tick>) -> u32 {
    let values = [column.open, column.high, column.low, column.close];
    let actual = values
        .iter()
        .map(|v| shortest_decimals(*v))
        .max()
        .unwrap_or(0);
    tick.map_or(MAX_DECIMALS, |t| t.decimals)
        .max(actual)
        .min(MAX_DECIMALS)
}

/// Werte einer Spalte, etwa `O 4500.25  H 4501.00  L 4499.75  C 4500.50`.
pub fn legend(column: &Column, tick: Option<Tick>) -> String {
    let d = ohlc_decimals(column, tick);
    format!(
        "O {}  H {}  L {}  C {}",
        format_fixed(column.open, d),
        format_fixed(column.high, d),
        format_fixed(column.low, d),
        format_fixed(column.close, d)
    )
}

/// Preis an der Maus mit den Stellen der Preisachse; nie `-0.00`.
pub fn price_text(price: f64, decimals: u32) -> String {
    let text = format!("{price:.prec$}", prec = decimals as usize);
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_string(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::columns;
    use crate::view::PlotRect;
    use proptest::prelude::*;

    fn b(open: f64, high: f64, low: f64, close: f64) -> Bar {
        Bar {
            time: 0,
            open,
            high,
            low,
            close,
        }
    }

    fn view(first: f64, spacing: f64, width: u32) -> Viewport {
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width,
            height: 100,
        };
        Viewport::with_left_edge(first, spacing, 0.0, 100.0, plot, 1.0)
    }

    #[test]
    fn the_slot_under_the_mouse_is_hit() {
        let bars = vec![
            b(10.0, 12.0, 9.0, 11.0),
            b(11.0, 13.0, 10.0, 12.0),
            b(12.0, 12.5, 8.0, 9.0),
        ];
        // 10 px je Kerze ab dem linken Rand: Kerze 1 belegt 10..20, Mitte 15.
        let v = view(0.0, 10.0, 100);
        assert_eq!(hit(&bars, &v, 10.0).unwrap().first, 1);
        assert_eq!(hit(&bars, &v, 19.9).unwrap().first, 1);
        assert_eq!(hit(&bars, &v, 19.9).unwrap().x, 15);
        assert_eq!(hit(&bars, &v, 20.0).unwrap().first, 2);
        // Hinter der letzten Kerze und vor der ersten: nichts.
        assert_eq!(hit(&bars, &v, 30.0), None);
        assert_eq!(hit(&bars, &v, -0.5), None);
        let v = view(-1.0, 10.0, 100);
        assert_eq!(hit(&bars, &v, 5.0), None);
    }

    #[test]
    fn crosshair_needs_the_mouse_over_the_plot() {
        let bars = vec![b(10.0, 12.0, 9.0, 11.0)];
        let v = view(0.0, 10.0, 100);
        let c = crosshair(&bars, &v, Some((5.0, 25.3))).unwrap();
        assert_eq!(c.row, 25);
        // Zeile 25 von 100 bei Preis 0 bis 100: Mitte 25,5 → 74,5.
        assert_eq!(c.price, 74.5);
        assert_eq!(crosshair(&bars, &v, Some((5.0, 100.0))), None);
        assert_eq!(crosshair(&bars, &v, Some((5.0, -0.1))), None);
        assert_eq!(crosshair(&bars, &v, None), None);
        assert_eq!(crosshair(&bars, &v, Some((f64::NAN, 5.0))), None);
    }

    #[test]
    fn values_show_the_raw_digits() {
        let one = |o, h, l, c| Column {
            x: 0,
            first: 0,
            last: 0,
            open: o,
            high: h,
            low: l,
            close: c,
        };
        let quarter = Tick::of(0.25);
        assert_eq!(
            legend(&one(4500.25, 4501.0, 4499.75, 4500.5), quarter),
            "O 4500.25  H 4501.00  L 4499.75  C 4500.50"
        );
        // VX mit 0,05: Werte mit mehr Stellen zeigen alle mehr Stellen.
        let vx = Tick::of(0.05);
        assert_eq!(ohlc_decimals(&one(17.05, 17.125, 17.0, 17.1), vx), 3);
        assert_eq!(
            legend(&one(17.05, 17.125, 17.0, 17.1), vx),
            "O 17.050  H 17.125  L 17.000  C 17.100"
        );
        // Höchstens 8 Stellen.
        assert_eq!(
            ohlc_decimals(&one(0.1 + 0.2, 1.0, 0.1, 0.5), Tick::of(0.01)),
            8
        );
        // Ohne lesbaren Tick 8 Stellen.
        assert_eq!(ohlc_decimals(&one(1.0, 1.0, 1.0, 1.0), None), 8);
    }

    #[test]
    fn price_at_the_mouse_uses_the_axis_decimals() {
        assert_eq!(price_text(4500.123, 2), "4500.12");
        assert_eq!(price_text(-0.001, 2), "0.00");
        assert_eq!(price_text(-1.5, 1), "-1.5");
        assert_eq!(price_text(12.0, 0), "12");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        /// Der Treffer ist die gezeichnete Spalte: unter einem Pixel je
        /// Kerze genau die Spalte aus `columns`, darüber die Kerze, in deren
        /// Platz die Maus steht.
        #[test]
        fn hits_are_drawn_columns(
            n in 1usize..400,
            first in -30.0f64..300.0,
            spacing in 0.01f64..12.0,
            width in 1u32..300,
            x in -5.0f64..310.0,
        ) {
            let bars: Vec<Bar> = (0..n)
                .map(|i| {
                    let p = 50.0 + ((i * 37) % 23) as f64;
                    b(p, p + 3.0, p - 2.0, p + 1.0)
                })
                .collect();
            let v = view(first, spacing, width);
            let got = hit(&bars, &v, x);
            let px = x.floor() as i64;
            let drawn = columns(&bars, &v);
            if v.spacing < SUBPIXEL {
                let want = drawn.iter().find(|c| c.x == px).copied();
                if (0..i64::from(width)).contains(&px) {
                    prop_assert_eq!(got, want);
                } else {
                    prop_assert_eq!(got, None);
                }
            } else if let Some(c) = got {
                prop_assert_eq!(c.first, c.last);
                prop_assert!(drawn.contains(&c), "{c:?} nicht gezeichnet");
                prop_assert!(v.index_to_x(c.first as f64) <= x + 1e-9);
                prop_assert!(x < v.index_to_x(c.first as f64 + 1.0) + 1e-9);
            }
        }
    }
}
