//! Fadenkreuz (Plan S4.4).
//!
//! - **Treffer:** die gezeichnete Spalte. Ab einem Pixel je Kerze ist es
//!   die Kerze, die in der Pixelspalte unter der Maus gezeichnet ist (Docht
//!   oder Körper); nur in einer Lücke zwischen zwei Kerzen die, in deren
//!   Platz die Maus steht, wenn sie in der Fläche zu sehen ist (Codex S4 R1).
//!   Das Kreuz sitzt auf ihrer Spalte; ist ihr Körper am Rand
//!   angeschnitten, auf der nächsten sichtbaren Spalte (Codex S4 R2). Unter
//!   einem Pixel je Kerze ist es die Pixelspalte unter der Maus mit allen
//!   Kerzen, deren Mitte dort liegt, zusammengefasst wie beim Zeichnen
//!   ([`crate::geometry::columns`]). Der Zoom hält die getroffene Kerze
//!   unter der Maus ([`crate::nav`]).
//! - **Werte:** O H L C der Spalte mit max(Stellen von minTick,
//!   tatsächliche Stellen der vier Werte), höchstens [`MAX_DECIMALS`]; die
//!   tatsächlichen Stellen sind die der kürzesten Darstellung, also des
//!   Rohwerts.
//! - **Preis an der Maus:** Preis in der Mitte der Zeile unter der Maus mit
//!   den Stellen der Preisachse, als Dezimaltext wie die Achse
//!   ([`format_fixed`]): derselbe `f64` ergibt dieselben Ziffern.

use crate::bar::Bar;
use crate::decimal::{MAX_DECIMALS, Tick, format_fixed, shortest_decimals};
use crate::geometry::Column;
use crate::price_format::{PriceFormat, thirty_second_parts};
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

/// Fasst `bars[first..=last]` zu einer Spalte zusammen. Die Spalte des
/// Kreuzes liegt in der Fläche, bei einem angeschnittenen Körper am Rand.
fn column(bars: &[Bar], view: &Viewport, first: usize, last: usize) -> Column {
    let slice = &bars[first..=last];
    let x0 = i64::from(view.plot.x0);
    let x1 = x0 + i64::from(view.plot.width).max(1) - 1;
    Column {
        x: view.column_of(first).clamp(x0, x1),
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

/// Erste und letzte Kerze der getroffenen Spalte an der physischen
/// x-Position, ohne die Werte zusammenzufassen.
pub fn hit_range(bars: &[Bar], view: &Viewport, x: f64) -> Option<(usize, usize)> {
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
        // Zuerst die in dieser Spalte gezeichnete Kerze, auch angeschnitten.
        if let Some(i) = drawn_at(view, len, px) {
            return Some((i, i));
        }
        // In einer Lücke: die Kerze, in deren Platz die Maus steht, wenn
        // sie in der Fläche zu sehen ist.
        let i = view.x_to_index(x).floor();
        if !(i >= 0.0 && i < len as f64) {
            return None;
        }
        let i = i as usize;
        return view.drawn_range(len).contains(&i).then_some((i, i));
    }
    let first = first_true(len, |i| view.local_column(i) >= px);
    let end = first_true(len, |i| view.local_column(i) > px);
    (first < end).then(|| (first, end - 1))
}

/// Ab einem Pixel je Kerze die Kerze, deren Docht oder Körper die Spalte
/// `px` (relativ zur Fläche) bedeckt. Höchstens eine: Mitten liegen
/// mindestens eine Spalte auseinander, Körper sind höchstens 0,8 · Abstand
/// breit und überlappen nicht. Unter einem Pixel `None`.
pub fn drawn_at(view: &Viewport, len: usize, px: i128) -> Option<usize> {
    if view.spacing < SUBPIXEL {
        return None;
    }
    let half = view.body_half();
    let i = first_true(len, |i| view.local_column(i) + half >= px);
    (i < len && view.local_column(i) - half <= px).then_some(i)
}

/// Getroffene Spalte an der physischen x-Position, wenn sie in der Fläche
/// liegt.
pub fn hit(bars: &[Bar], view: &Viewport, x: f64) -> Option<Column> {
    hit_range(bars, view, x).map(|(first, last)| column(bars, view, first, last))
}

/// Zeile unter der Maus relativ zum oberen Rand der Fläche.
fn row_of(view: &Viewport, y: f64) -> Option<i64> {
    if !y.is_finite() {
        return None;
    }
    let row = y.floor() as i128 - i128::from(view.plot.y0);
    (0..i128::from(view.plot.height))
        .contains(&row)
        .then_some(row as i64)
}

/// Was das Fadenkreuz trifft: erste und letzte Kerze der Spalte und die
/// Zeile. Ändert sich das nicht, zeigt ein neues Bild dasselbe Fadenkreuz;
/// die App fordert dann kein Bild an. Fasst keine Werte zusammen, kostet
/// also auch bei vielen Kerzen je Spalte nur zwei Binärsuchen.
pub fn cross_key(
    bars: &[Bar],
    view: &Viewport,
    cursor: Option<(f64, f64)>,
) -> Option<(usize, usize, i64)> {
    let (x, y) = cursor?;
    let row = row_of(view, y)?;
    let (first, last) = hit_range(bars, view, x)?;
    Some((first, last, row))
}

/// Spalte unter der Pixelspalte `x` (physisch), auch wenn die Maus nicht
/// über der Kerzenfläche steht (etwa in einer Unterfläche der
/// Indikatoren).
pub fn column_at(bars: &[Bar], view: &Viewport, x: f64) -> Option<Column> {
    let (first, last) = hit_range(bars, view, x)?;
    Some(column(bars, view, first, last))
}

/// Spalte zur sichtbaren Kerze `idx` (auch wenn ihre Mitte am linken oder
/// rechten Rand der Fläche angeschnitten ist; bei `< 1 px/Kerze` alle
/// Kerzen derselben sichtbaren Pixelspalte).
pub fn column_for_index(bars: &[Bar], view: &Viewport, idx: usize) -> Option<Column> {
    let len = bars.len();
    if idx >= len || !view.plot.is_drawable() || !view.drawn_range(len).contains(&idx) {
        return None;
    }
    if view.spacing >= SUBPIXEL {
        return Some(column(bars, view, idx, idx));
    }
    let width = i128::from(view.plot.width);
    let px = view.local_column(idx).clamp(0, width - 1);
    let first = first_true(len, |i| view.local_column(i) >= px);
    let end = first_true(len, |i| view.local_column(i) > px);
    if first < end {
        Some(column(bars, view, first, end - 1))
    } else {
        Some(column(bars, view, idx, idx))
    }
}

/// Fadenkreuz für die Mausposition (physische Pixel im Fenster), wenn die
/// Maus über der Fläche steht und eine Spalte trifft.
pub fn crosshair(bars: &[Bar], view: &Viewport, cursor: Option<(f64, f64)>) -> Option<Crosshair> {
    let (first, last, row) = cross_key(bars, view, cursor)?;
    let center = f64::from(view.plot.y0) + row as f64 + 0.5;
    Some(Crosshair {
        column: column(bars, view, first, last),
        row,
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
    tick.map_or(MAX_DECIMALS, |t| t.decimals())
        .max(actual)
        .min(MAX_DECIMALS)
}

/// Schreibweise für O H L C einer Spalte: bei Anleihe-Futures
/// Zweiunddreißigstel, wenn alle vier Werte darin ohne Rundung stehen;
/// sonst dezimal mit [`ohlc_decimals`] Stellen, damit kein Rohwert gerundet
/// erscheint.
pub fn ohlc_format(column: &Column, tick: Option<Tick>) -> PriceFormat {
    let d = ohlc_decimals(column, tick);
    let format = PriceFormat::with_decimals(tick, d);
    let values = [column.open, column.high, column.low, column.close];
    if values.iter().all(|v| format.is_exact(*v)) {
        format
    } else {
        PriceFormat::Decimal(d)
    }
}

/// Schreibweise für einen einzelnen gemeldeten Preis (z. B. Schlusskurs in
/// der Live-Preis-Badge): gleiche Genauigkeitsregel wie [`ohlc_format`], ohne
/// einen Off-Tick-Wert auf den Achsen-Tick zu runden.
pub fn price_format_exact(price: f64, tick: Option<Tick>) -> PriceFormat {
    let actual = shortest_decimals(price);
    let d = tick
        .map_or(MAX_DECIMALS, |t| t.decimals())
        .max(actual)
        .min(MAX_DECIMALS);
    let format = PriceFormat::with_decimals(tick, d);
    if format.is_exact(price) {
        format
    } else {
        PriceFormat::Decimal(d)
    }
}

/// Die vier Werte einer Spalte, etwa `O 4500.25`, `H 4501.00`, `L 4499.75`,
/// `C 4500.50`; bei Anleihe-Futures `O 112'16.5` usw.
pub fn legend_parts(column: &Column, tick: Option<Tick>) -> [String; 4] {
    let f = ohlc_format(column, tick);
    [
        format!("O {}", f.text(column.open)),
        format!("H {}", f.text(column.high)),
        format!("L {}", f.text(column.low)),
        format!("C {}", f.text(column.close)),
    ]
}

/// Werte einer Spalte in einer Zeile, etwa
/// `O 4500.25  H 4501.00  L 4499.75  C 4500.50`.
pub fn legend(column: &Column, tick: Option<Tick>) -> String {
    legend_parts(column, tick).join("  ")
}

/// Höchstens so viele Zeichen hat ein Teil der Werte (`O 4500.25`) bei
/// diesen Kerzen, auch zusammengefasst: Zusammenfassen nimmt nur Werte der
/// Kerzen und keine Stellen dazu. Ein Zeichen Reserve für einen Übertrag
/// beim Runden auf [`MAX_DECIMALS`] Stellen.
pub fn legend_part_chars(bars: &[Bar], tick: Option<Tick>) -> usize {
    PriceStats::of(bars, tick).legend_part_chars()
}

/// Kennzahlen der Preise einer Reihe für die Breite der Preisachse
/// ([`crate::chart::price_chars`]) und der Werte ([`legend_part_chars`]).
/// Zwei Teile einer Reihe ergeben zusammen ([`Self::join`]) genau die
/// Kennzahlen der ganzen; so rechnet ein Update der laufenden Kerze nur
/// diese neu (Funktion „Leistung“). Gilt für einen Tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceStats {
    lo: f64,
    hi: f64,
    /// Meiste Stellen einer Kerze ([`ohlc_decimals`]); `None` ohne Kerzen.
    decimals: Option<u32>,
    /// Teile je Zweiunddreißigstel bei Anleihe-Futures
    /// ([`PriceFormat::ThirtySeconds`]).
    parts: Option<u32>,
    /// Eine Kerze steht nicht exakt in Zweiunddreißigsteln; ihre Werte
    /// stehen dann dezimal ([`ohlc_format`]).
    off_grid: bool,
    /// Größter Betrag von High und Low.
    top: f64,
}

impl PriceStats {
    /// Ohne Kerzen.
    pub const EMPTY: PriceStats = PriceStats {
        lo: f64::INFINITY,
        hi: f64::NEG_INFINITY,
        decimals: None,
        parts: None,
        off_grid: false,
        top: 0.0,
    };

    pub fn of(bars: &[Bar], tick: Option<Tick>) -> PriceStats {
        let parts = tick.and_then(thirty_second_parts);
        let mut d = tick.map_or(MAX_DECIMALS, |t| t.decimals().min(MAX_DECIMALS));
        let mut scale = f64::from(10u32.pow(d));
        let mut stats = Self::EMPTY;
        for bar in bars {
            if d < MAX_DECIMALS {
                for price in [bar.open, bar.high, bar.low, bar.close] {
                    // Ergibt ein ganzzahliges Vielfaches von 10⁻ᵈ wieder
                    // exakt denselben f64, reichen d Stellen aus. Nur im
                    // Zweifelsfall die kürzeste Darstellung ermitteln.
                    let units = (price * scale).round();
                    if units.abs() > (1u64 << 52) as f64 || units / scale != price {
                        d = d.max(shortest_decimals(price)).min(MAX_DECIMALS);
                        scale = f64::from(10u32.pow(d));
                    }
                }
            }
            stats = stats.with_decimals(bar, parts, d);
        }
        stats
    }

    /// Mit einer weiteren Kerze.
    pub fn with(self, b: &Bar, tick: Option<Tick>) -> PriceStats {
        let one = Column {
            x: 0,
            first: 0,
            last: 0,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
        };
        self.with_decimals(
            b,
            tick.and_then(thirty_second_parts),
            ohlc_decimals(&one, tick),
        )
    }

    fn with_decimals(self, b: &Bar, parts: Option<u32>, decimals: u32) -> Self {
        // Raster der Teile direkt geprüft, ohne die Stellen ein zweites
        // Mal zu zählen (Codex ZN R1).
        let off_grid = parts.is_some_and(|parts| {
            let f = PriceFormat::ThirtySeconds { parts };
            ![b.open, b.high, b.low, b.close]
                .iter()
                .all(|v| f.is_exact(*v))
        });
        self.join(PriceStats {
            lo: b.low,
            hi: b.high,
            decimals: Some(decimals),
            parts,
            off_grid,
            top: b.high.abs().max(b.low.abs()),
        })
    }

    /// Beide Teile zusammen.
    pub fn join(self, other: PriceStats) -> PriceStats {
        PriceStats {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            decimals: self.decimals.max(other.decimals),
            parts: self.parts.max(other.parts),
            off_grid: self.off_grid || other.off_grid,
            top: self.top.max(other.top),
        }
    }

    /// Kleinstes Low und größtes High; `None` ohne Kerzen.
    pub fn range(&self) -> Option<(f64, f64)> {
        (self.lo <= self.hi).then_some((self.lo, self.hi))
    }

    /// Wie [`legend_part_chars`]. Reicht ein Tief unter 0, zählt ein Minus
    /// dazu (Bildprüfung Formeln).
    pub fn legend_part_chars(&self) -> usize {
        let d = self.decimals.unwrap_or(MAX_DECIMALS);
        let format = match self.parts {
            Some(parts) if !self.off_grid => PriceFormat::ThirtySeconds { parts },
            _ => PriceFormat::Decimal(d),
        };
        2 + format.chars(self.top) + usize::from(self.lo < 0.0) + 1
    }
}

/// Preis an der Maus mit den Stellen der Preisachse; nie `-0.00`. Derselbe
/// `f64` wie eine Beschriftung ergibt dieselben Ziffern (Codex S4 R2).
pub fn price_text(price: f64, decimals: u32) -> String {
    format_fixed(price, decimals)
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
            volume: 0.0,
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
        // Codex S4 R2: Tick 1e-16, dieselben Ziffern wie die Beschriftung.
        assert_eq!(price_text(100.1, 16), "100.1000000000000000");
        assert_eq!(price_text(-0.0, 2), "0.00");
    }

    #[test]
    fn around_one_pixel_the_drawn_candle_wins() {
        // Codex S4 R1: Bei 1 px je Kerze und verschobener linker Kante lag
        // der Platz einer Kerze über der Spalte ihrer Nachbarin.
        let bars: Vec<Bar> = (0..200)
            .map(|i| {
                let p = 10.0 + i as f64;
                b(p, p + 1.0, p - 1.0, p)
            })
            .collect();
        for spacing in [
            1.0,
            1.0 + 1.0 / 65_536.0,
            1.25,
            1.5,
            2.0,
            2.5,
            3.0,
            4.0,
            5.0,
        ] {
            for first in [0.0, 0.25, 0.5, 0.75, -0.25, -0.75] {
                let v = view(first, spacing, 120);
                let drawn = columns(&bars, &v);
                let half = v.body_half() as i64;
                for px in 0..120i64 {
                    let on = drawn.iter().find(|c| (c.x - px).abs() <= half);
                    for dx in [0.0, 0.3, 0.7, 0.999] {
                        let got = hit(&bars, &v, px as f64 + dx);
                        // Auch ein angeschnittener Körper trifft; das Kreuz
                        // steht dann am Rand der Fläche (Codex S4 R2).
                        let at_edge = |c: &Column| Column {
                            x: c.x.clamp(0, 119),
                            ..*c
                        };
                        if let Some(c) = on {
                            assert_eq!(
                                got,
                                Some(at_edge(c)),
                                "s {spacing}, Kante {first}, x {px}+{dx}"
                            );
                        }
                        if let Some(g) = &got {
                            assert!(
                                drawn.iter().any(|c| at_edge(c) == *g),
                                "s {spacing}, x {px}+{dx}: {g:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_clipped_candle_is_hit_on_its_visible_part() {
        // Codex S4 R2: 8 px je Kerze, linke Kante 0,625: Kerze 0 hat die
        // Mitte in Spalte −1, ihr Körper reicht in die Spalten 0 und 1.
        let bars: Vec<Bar> = (0..40).map(|_| b(10.0, 11.0, 9.0, 10.5)).collect();
        let v = view(0.625, 8.0, 100);
        assert_eq!(v.local_column(0), -1);
        let half = v.body_half() as i64;
        assert!(half >= 2, "{half}");
        for px in 0..half {
            let c = hit(&bars, &v, px as f64 + 0.5).unwrap();
            assert_eq!((c.first, c.x), (0, 0), "x {px}");
        }
        // Rechter Rand: Fläche endet eine Spalte hinter dem Anfang des
        // Körpers von Kerze 13; Kreuz in der letzten Spalte.
        let c13 = v.local_column(13) as i64;
        let width = (c13 - half + 1) as u32;
        let v = view(0.625, 8.0, width);
        let c = hit(&bars, &v, f64::from(width) - 0.5).unwrap();
        assert_eq!((c.first, c.x), (13, i64::from(width) - 1));
    }

    #[test]
    fn the_key_names_the_hit_without_reducing() {
        let bars: Vec<Bar> = (0..400)
            .map(|i| b(10.0, 11.0 + i as f64, 9.0, 10.5))
            .collect();
        let v = view(0.0, 0.25, 100);
        assert_eq!(cross_key(&bars, &v, Some((3.5, 40.2))), Some((12, 15, 40)));
        let c = crosshair(&bars, &v, Some((3.5, 40.2))).unwrap();
        assert_eq!((c.column.first, c.column.last, c.row), (12, 15, 40));
        assert_eq!(c.column.high, 26.0);
        assert_eq!(cross_key(&bars, &v, Some((3.5, 100.0))), None);
    }

    #[test]
    fn bond_futures_show_thirty_seconds_unless_a_value_is_off_the_grid() {
        let zn = Tick::of(1.0 / 64.0);
        let one = |o, h, l, c| Column {
            x: 0,
            first: 0,
            last: 0,
            open: o,
            high: h,
            low: l,
            close: c,
        };
        assert_eq!(
            legend(&one(112.515625, 112.53125, 112.5, 112.515625), zn),
            "O 112'16.5  H 112'17  L 112'16  C 112'16.5"
        );
        // Ein Wert zwischen den Teilen (etwa ein Abrechnungskurs): dezimal,
        // nichts gerundet.
        assert_eq!(
            legend(&one(112.515625, 112.53125, 112.5, 112.51), zn),
            "O 112.515625  H 112.531250  L 112.500000  C 112.510000"
        );
        // Platz: „O 112'16.5“ sind 2 + 8, dazu ein Zeichen Reserve; mit
        // einer Kerze daneben wieder dezimal.
        let grid = vec![b(112.515625, 112.53125, 112.5, 112.515625)];
        assert_eq!(legend_part_chars(&grid, zn), 11);
        let mut off = grid.clone();
        off.push(b(112.515625, 112.53125, 112.5, 112.51));
        assert_eq!(legend_part_chars(&off, zn), 2 + 10 + 1);
    }

    #[test]
    fn legend_parts_fit_the_reserved_width() {
        let bars = vec![
            b(4500.25, 4501.0, 4499.75, 4500.5),
            b(17.05, 17.125, 17.0, 17.1),
        ];
        let n = legend_part_chars(&bars, Tick::of(0.05));
        // „O 4500.250“: 2 + 4 + 1 + 3, dazu ein Zeichen Reserve.
        assert_eq!(n, 11);
        let one = |o, h, l, c| Column {
            x: 0,
            first: 0,
            last: 0,
            open: o,
            high: h,
            low: l,
            close: c,
        };
        for p in legend_parts(&one(4500.25, 4501.0, 4499.75, 4500.5), Tick::of(0.05)) {
            assert!(p.chars().count() <= n, "{p}");
        }
        assert_eq!(
            legend(&one(4500.25, 4501.0, 4499.75, 4500.5), Tick::of(0.25)),
            "O 4500.25  H 4501.00  L 4499.75  C 4500.50"
        );
    }

    #[test]
    fn a_negative_low_counts_its_minus() {
        // Formelreihen können negativ sein: „L -200.50“ sind 2 + 1 + 6, dazu
        // ein Zeichen Reserve (Bildprüfung Formeln).
        let bars = vec![b(-150.0, 200.0, -200.5, -100.25)];
        let n = legend_part_chars(&bars, Tick::of(0.01));
        assert_eq!(n, 10);
        let one = Column {
            x: 0,
            first: 0,
            last: 0,
            open: -150.0,
            high: 200.0,
            low: -200.5,
            close: -100.25,
        };
        for p in legend_parts(&one, Tick::of(0.01)) {
            assert!(p.chars().count() < n, "{p}");
        }
        // Ohne negatives Tief wie bisher.
        let up = vec![b(150.0, 200.5, 100.0, 180.25)];
        assert_eq!(legend_part_chars(&up, Tick::of(0.01)), 9);
    }

    fn check_stats(bars: &[Bar], tick: Option<Tick>) {
        let expected = bars.iter().fold(PriceStats::EMPTY, |s, b| s.with(b, tick));
        let got = PriceStats::of(bars, tick);
        assert_eq!(got, expected, "Tick {tick:?}, Kerzen {bars:?}");
        assert_eq!(got.lo.to_bits(), expected.lo.to_bits());
        assert_eq!(got.hi.to_bits(), expected.hi.to_bits());
        assert_eq!(got.top.to_bits(), expected.top.to_bits());
    }

    #[test]
    fn price_stats_keep_all_digits_and_the_bond_grid_independently() {
        let bars = [
            b(-0., 0., -0., 0.),
            b(0., -0., 0., -0.),
            b(1., 1.25, 0.5, 1.125),
            b(112.5, 112.515625, 112.25, 112.50390625),
            b(0.1, 0.1 + 0.2, -0.03, 0.3),
            b(f64::from_bits(1), f64::MAX, f64::MIN, 1e-8),
            b(f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::NAN),
        ];
        for tick in [
            0.,
            1.,
            0.25,
            0.01,
            1. / 32.,
            1. / 64.,
            1. / 128.,
            1. / 256.,
            1e-12,
        ] {
            for n in 0..=bars.len() {
                check_stats(&bars[..n], Tick::of(tick));
            }
        }
        let tick = Tick::of(1. / 256.);
        assert!(!PriceStats::of(&bars[..4], tick).off_grid);
        assert!(PriceStats::of(&bars[..5], tick).off_grid);
    }

    #[test]
    #[ignore = "Laufzeitmessung mit künstlichen Kursen im Release-Build"]
    fn bench_price_stats() {
        use std::{hint::black_box, time::Instant};

        for (name, scale, n) in [
            ("klein", 4., 10),
            ("kurz", 4., 1_500),
            ("mittel", 4., 10_000),
            ("viertel", 4., 100_000),
            ("cent", 100., 100_000),
            ("anleihe", 64., 100_000),
            ("feiner", 100., 100_000),
        ] {
            let tick = Tick::of(1. / scale);
            let mut bars: Vec<_> = (0..n)
                .map(|i| {
                    let p = 10_000. + (i * 13 % 1253) as f64;
                    b(
                        p / scale,
                        (p + 3.) / scale,
                        (p - 2.) / scale,
                        (p + 1.) / scale,
                    )
                })
                .collect();
            if name == "feiner" {
                bars[n / 2].high = 120.123456789;
            }
            let mut samples = [0; 11];
            let runs = (1_500 / n).max(1);
            black_box(PriceStats::of(&bars, tick));
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..runs {
                    black_box(PriceStats::of(black_box(&bars), black_box(tick)));
                }
                *sample = start.elapsed().as_nanos() / runs as u128;
            }
            samples.sort_unstable();
            println!(
                "{name} {n} Kerzen, Median {} ns, p90 {} ns",
                samples[5], samples[9]
            );
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        #[test]
        fn price_stats_match_individual_bars(
            bits in prop::collection::vec(any::<[u64; 4]>(), 0..24),
            tick in prop_oneof![
                any::<u64>().prop_map(f64::from_bits),
                (0i32..=16).prop_map(|d| 10f64.powi(-d)),
                (5i32..=8).prop_map(|k| 2f64.powi(-k)),
            ],
            scale in 0i32..=8,
        ) {
            let tick = Tick::of(tick);
            let divisor = 10f64.powi(scale);
            for raw in [true, false] {
                let price = |x: u64| {
                    if raw { f64::from_bits(x) } else { (x as i32) as f64 / divisor }
                };
                let bars: Vec<_> = bits.iter().map(|row| {
                    let [o, h, l, c] = row.map(price);
                    b(o, h, l, c)
                }).collect();
                check_stats(&bars, tick);
            }
        }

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
            } else {
                // Unabhängig: die Kerze, deren Docht oder Körper die Spalte
                // unter der Maus bedeckt (Mitte in der Fläche), sonst der Platz.
                let half = v.body_half();
                let on = (0..n).find(|&i| (v.local_column(i) - i128::from(px)).abs() <= half);
                match on {
                    _ if !(0..i64::from(width)).contains(&px) => prop_assert_eq!(got, None),
                    Some(i) => prop_assert_eq!(got.map(|c| c.first), Some(i)),
                    None => {
                        if let Some(c) = got {
                            prop_assert!(v.index_to_x(c.first as f64) <= x + 1e-9);
                            prop_assert!(x < v.index_to_x(c.first as f64 + 1.0) + 1e-9);
                        }
                    }
                }
                if let Some(c) = got {
                    prop_assert_eq!(c.first, c.last);
                    // Gezeichnet mit denselben Werten; das Kreuz steht in der
                    // Fläche, bei einer angeschnittenen Kerze am Rand
                    // (Codex S4 R3).
                    let d = drawn.iter().find(|d| d.first == c.first);
                    prop_assert!(d.is_some(), "{:?} nicht gezeichnet", c);
                    let d = d.unwrap();
                    prop_assert_eq!(
                        (d.open, d.high, d.low, d.close),
                        (c.open, c.high, c.low, c.close)
                    );
                    prop_assert_eq!(c.x, d.x.clamp(0, i64::from(width) - 1));
                }
            }
        }
    }
}
