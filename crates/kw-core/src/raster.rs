//! Raster: bis zu [`MAX_SIDE`] × [`MAX_SIDE`] Charts in einem Fenster
//! (Paket 3 „Raster“).
//!
//! ```text
//! ┌──────────┬──────────┬──────────┐
//! │ Zelle 0  │┏━━━━━━━━┓│ Zelle 2  │
//! │          │┃Zelle 1 ┃│          │ ← aktive Zelle: Rahmen innen
//! │          │┗━━━━━━━━┛│          │
//! ├──────────┼──────────┼──────────┤ ← Trennlinien, Breite `sep`
//! │ Zelle 3  │ Zelle 4  │ Zelle 5  │
//! └──────────┴──────────┴──────────┘
//! ```
//!
//! [`cells`] teilt eine Fläche in Zellen in Lesereihenfolge; zwischen zwei
//! Zellen liegt eine Trennlinie von [`separator_px`] Pixeln. Pixel, die
//! sich nicht gleichmäßig verteilen lassen, bekommen die ersten Spalten
//! bzw. Zeilen, je eines. [`cell_at`] findet die Zelle unter der Maus,
//! [`raster_scene`] zeichnet Trennlinien und den Rahmen der aktiven Zelle.
//! Alles in physischen Pixeln.

use std::collections::BTreeSet;

use crate::geometry::{Ink, Overlay, Scene};
use crate::nav::normalize_scale;
use crate::view::PlotRect;

/// Höchstens so viele Spalten und Zeilen.
pub const MAX_SIDE: u8 = 4;

/// Aufteilung eines Fensters: Spalten × Zeilen, je `1..=MAX_SIDE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Grid {
    pub cols: u8,
    pub rows: u8,
}

impl Grid {
    /// Ein Chart im Fenster.
    pub const ONE: Grid = Grid { cols: 1, rows: 1 };

    /// Raster mit `cols` Spalten und `rows` Zeilen; `None` außerhalb
    /// `1..=MAX_SIDE`.
    pub fn new(cols: u8, rows: u8) -> Option<Grid> {
        let ok = |n: u8| (1..=MAX_SIDE).contains(&n);
        (ok(cols) && ok(rows)).then_some(Grid { cols, rows })
    }

    /// Zahl der Zellen.
    pub fn count(self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }

    /// Liest `"2x3"`, `"2X3"` oder `"2×3"` (Spalten zuerst), Leerzeichen
    /// um die Zahlen und außen erlaubt. Nur Ziffern, kein Vorzeichen.
    pub fn parse(text: &str) -> Option<Grid> {
        let (cols, rows) = text.split_once(['x', 'X', '×'])?;
        Grid::new(side(cols)?, side(rows)?)
    }

    /// Aufschrift für die Anzeige, etwa `"2×3"`. Die mitgelieferte Schrift
    /// hat das Malzeichen (geprüft in `kw-render`, `text.rs`).
    pub fn label(self) -> String {
        format!("{}×{}", self.cols, self.rows)
    }

    /// Schreibweise für Dateien, etwa `"2x3"`; [`Grid::parse`] liest sie.
    pub fn word(self) -> String {
        format!("{}x{}", self.cols, self.rows)
    }
}

/// Eine Seite des Rasters: Ziffern, außen Leerzeichen erlaubt.
fn side(text: &str) -> Option<u8> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

/// Vorwahlen der Leiste: 1×1, 2×1, 2×2, 3×2, 3×3, 4×3, 4×4.
pub const PRESETS: [Grid; 7] = [
    Grid { cols: 1, rows: 1 },
    Grid { cols: 2, rows: 1 },
    Grid { cols: 2, rows: 2 },
    Grid { cols: 3, rows: 2 },
    Grid { cols: 3, rows: 3 },
    Grid { cols: 4, rows: 3 },
    Grid { cols: 4, rows: 4 },
];

/// Breite der Trennlinien in physischen Pixeln: gerundet `scale`,
/// mindestens 1. Die Skalierung wird wie im Navigator begrenzt.
pub fn separator_px(scale: f64) -> u32 {
    normalize_scale(scale).round().max(1.0) as u32
}

/// Teilt `len` Pixel ab `origin` in `n` Stücke mit `sep` Pixeln dazwischen;
/// die ersten `Rest` Stücke sind ein Pixel größer. `None`, wenn ein Stück
/// leer wäre.
fn split(origin: i32, len: u32, n: u8, sep: u32) -> Option<Vec<(i32, u32)>> {
    let n = i64::from(n);
    if n == 0 {
        return None;
    }
    let free = i64::from(len) - (n - 1) * i64::from(sep);
    if free < n {
        return None;
    }
    let (base, rest) = (free / n, free % n);
    let mut at = i64::from(origin);
    let mut out = Vec::new();
    for k in 0..n {
        let size = base + i64::from(k < rest);
        out.push((i32::try_from(at).ok()?, u32::try_from(size).ok()?));
        at += size + i64::from(sep);
    }
    Some(out)
}

/// Zellen der Fläche `area` in Lesereihenfolge (Zeile für Zeile), in
/// physischen Pixeln, mit Trennlinien der Breite `sep` dazwischen.
/// Restpixel gehen an die ersten Spalten bzw. Zeilen, sodass die Zellen
/// die Fläche bis auf die Trennlinien lückenlos füllen. Leere Liste, wenn
/// eine Zelle leer wäre oder die Fläche nicht zeichenbar ist
/// ([`PlotRect::is_drawable`]).
pub fn cells(area: PlotRect, grid: Grid, sep: u32) -> Vec<PlotRect> {
    if !area.is_drawable() {
        return Vec::new();
    }
    let (Some(xs), Some(ys)) = (
        split(area.x0, area.width, grid.cols, sep),
        split(area.y0, area.height, grid.rows, sep),
    ) else {
        return Vec::new();
    };
    ys.iter()
        .flat_map(|&(y0, height)| {
            xs.iter().map(move |&(x0, width)| PlotRect {
                x0,
                y0,
                width,
                height,
            })
        })
        .collect()
}

/// Nummer der Zelle unter dem Punkt `(x, y)` (physisch); auf einer
/// Trennlinie oder außerhalb `None`.
pub fn cell_at(cells: &[PlotRect], x: f64, y: f64) -> Option<usize> {
    let inside =
        |v: f64, origin: i32, len: u32| (0.0..f64::from(len)).contains(&(v - f64::from(origin)));
    cells
        .iter()
        .position(|c| inside(x, c.x0, c.width) && inside(y, c.y0, c.height))
}

/// Erstes Pixel hinter einer Strecke ab `origin` mit `len` Pixeln.
fn end(origin: i32, len: u32) -> i64 {
    i64::from(origin) + i64::from(len)
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        radius: 0,
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

/// Hängt die Trennlinien zwischen den Zellen (`Ink::Axis`, Breite `sep`,
/// über die ganze Fläche) an `scene` an und, bei mehr als einer Zelle,
/// einen halb so dicken Rahmen innen am Rand der Zelle `active`
/// (`Ink::Accent`). `cells` kommt aus [`cells`] mit derselben Fläche
/// und demselben `sep`.
///
/// Senkrechte Linien stehen rechts jeder Zelle, die nicht am rechten Rand
/// der Fläche endet, waagrechte unter jeder, die nicht am unteren endet.
/// Alles sind Zusatzrechtecke, also über den Kerzen; nach den Szenen der
/// Zellen aufgerufen, liegt der Rahmen auch über deren Kästen, unter ihrem
/// Text.
pub fn raster_scene(
    area: PlotRect,
    cells: &[PlotRect],
    active: usize,
    sep: u32,
    scene: &mut Scene,
) {
    let (left, top) = (i64::from(area.x0), i64::from(area.y0));
    let (right, bottom) = (end(area.x0, area.width), end(area.y0, area.height));
    let sep = i64::from(sep);
    let xs: BTreeSet<i64> = cells
        .iter()
        .map(|c| end(c.x0, c.width))
        .filter(|&x| (left..right).contains(&x))
        .collect();
    let ys: BTreeSet<i64> = cells
        .iter()
        .map(|c| end(c.y0, c.height))
        .filter(|&y| (top..bottom).contains(&y))
        .collect();
    for x in xs {
        let w = sep.min(right - x);
        scene
            .overlays
            .extend(overlay(x, top, w, bottom - top, Ink::Axis));
    }
    for y in ys {
        let h = sep.min(bottom - y);
        scene
            .overlays
            .extend(overlay(left, y, right - left, h, Ink::Axis));
    }
    let Some(c) = cells.get(active).filter(|_| cells.len() > 1) else {
        return;
    };
    // Rahmen aus vier Rechtecken ohne Überlappung: oben und unten über die
    // ganze Breite, links und rechts dazwischen. Ist die Zelle schmaler
    // oder niedriger als zwei Rahmen, füllt er sie, ohne über sie hinaus
    // zu reichen.
    let (x0, y0) = (i64::from(c.x0), i64::from(c.y0));
    let (x1, y1) = (end(c.x0, c.width), end(c.y0, c.height));
    let line = (sep + 1) / 2;
    let top_end = (y0 + line).min(y1);
    let bottom_start = (y1 - line).max(top_end);
    let left_end = (x0 + line).min(x1);
    let right_start = (x1 - line).max(left_end);
    let mid = bottom_start - top_end;
    for frame in [
        overlay(x0, y0, x1 - x0, top_end - y0, Ink::Accent),
        overlay(x0, bottom_start, x1 - x0, y1 - bottom_start, Ink::Accent),
        overlay(x0, top_end, left_end - x0, mid, Ink::Accent),
        overlay(right_start, top_end, x1 - right_start, mid, Ink::Accent),
    ] {
        scene.overlays.extend(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x0: i32, y0: i32, width: u32, height: u32) -> PlotRect {
        PlotRect {
            x0,
            y0,
            width,
            height,
        }
    }

    fn g(cols: u8, rows: u8) -> Grid {
        Grid::new(cols, rows).unwrap()
    }

    #[test]
    fn grid_bounds() {
        assert_eq!(Grid::new(1, 1), Some(Grid::ONE));
        assert_eq!(Grid::new(4, 4), Some(Grid { cols: 4, rows: 4 }));
        assert_eq!(Grid::new(3, 1), Some(Grid { cols: 3, rows: 1 }));
        for (c, r) in [(0, 1), (1, 0), (5, 1), (1, 5), (0, 0), (255, 255)] {
            assert_eq!(Grid::new(c, r), None, "{c}×{r}");
        }
        assert_eq!(g(1, 1).count(), 1);
        assert_eq!(g(3, 2).count(), 6);
        assert_eq!(g(4, 4).count(), 16);
    }

    #[test]
    fn grid_parse_reads_columns_first() {
        for text in ["2x3", "2X3", "2×3", " 2 x 3 ", "2 ×3", "\t2x 3\n", "02x03"] {
            assert_eq!(Grid::parse(text), Some(g(2, 3)), "{text:?}");
        }
        assert_eq!(Grid::parse("4x1"), Some(g(4, 1)));
        assert_eq!(Grid::parse("1×4"), Some(g(1, 4)));
        for text in [
            "", "x", "2x", "x3", "2", "23", "0x1", "1x0", "5x1", "1x5", "2x3x4", "2*3", "2,3",
            "+2x3", "2x-3", "2.0x3", "a×b", "300x1", "２x3",
        ] {
            assert_eq!(Grid::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn grid_label_and_word() {
        assert_eq!(g(2, 3).label(), "2×3");
        assert_eq!(g(2, 3).word(), "2x3");
        assert_eq!(Grid::ONE.label(), "1×1");
        // Jede Vorwahl und jedes andere Raster liest sich aus beiden zurück.
        for c in 1..=MAX_SIDE {
            for r in 1..=MAX_SIDE {
                let grid = g(c, r);
                assert_eq!(Grid::parse(&grid.word()), Some(grid));
                assert_eq!(Grid::parse(&grid.label()), Some(grid));
            }
        }
    }

    #[test]
    fn presets_grow_from_one_to_sixteen() {
        let words: Vec<String> = PRESETS.iter().map(|p| p.word()).collect();
        assert_eq!(words, ["1x1", "2x1", "2x2", "3x2", "3x3", "4x3", "4x4"]);
        for p in PRESETS {
            assert_eq!(Grid::new(p.cols, p.rows), Some(p));
        }
        assert_eq!(PRESETS[0], Grid::ONE);
    }

    #[test]
    fn separator_follows_the_scale() {
        assert_eq!(separator_px(1.0), 1);
        assert_eq!(separator_px(1.25), 1);
        assert_eq!(separator_px(1.5), 2);
        assert_eq!(separator_px(2.0), 2);
        assert_eq!(separator_px(3.0), 3);
        assert_eq!(separator_px(0.5), 1);
        assert_eq!(separator_px(0.0), 1);
        assert_eq!(separator_px(f64::NAN), 1);
    }

    #[test]
    fn one_by_one_is_the_area() {
        let a = area(10, 20, 640, 480);
        assert_eq!(cells(a, Grid::ONE, 2), [a]);
    }

    #[test]
    fn cells_fill_the_area_except_the_separators() {
        // 2×2 auf 101 × 51 ab (10, 20), Trennlinie 1: Breiten 50 + 1 + 50,
        // Höhen 25 + 1 + 25.
        let got = cells(area(10, 20, 101, 51), g(2, 2), 1);
        assert_eq!(
            got,
            [
                area(10, 20, 50, 25),
                area(61, 20, 50, 25),
                area(10, 46, 50, 25),
                area(61, 46, 50, 25),
            ]
        );
        // Jedes Pixel liegt in genau einer Zelle oder auf einer Trennlinie,
        // für viele Größen und Raster.
        for (w, h, cols, rows, sep) in [
            (101, 51, 2, 2, 1),
            (640, 480, 3, 2, 2),
            (97, 83, 4, 4, 3),
            (13, 7, 4, 3, 1),
            (8, 8, 4, 4, 0),
        ] {
            let a = area(-5, 3, w, h);
            let cs = cells(a, g(cols, rows), sep);
            assert_eq!(cs.len(), usize::from(cols) * usize::from(rows));
            let mut covered = 0u64;
            for y in 3..3 + h as i32 {
                for x in -5..-5 + w as i32 {
                    let hits = cs
                        .iter()
                        .filter(|c| {
                            (c.x0..c.x0 + c.width as i32).contains(&x)
                                && (c.y0..c.y0 + c.height as i32).contains(&y)
                        })
                        .count();
                    assert!(hits <= 1, "{w}×{h} {cols}×{rows}: ({x}, {y})");
                    covered += hits as u64;
                }
            }
            // Was nicht in einer Zelle liegt, sind genau die Trennlinien.
            let free_w = u64::from(w) - u64::from(cols - 1) * u64::from(sep);
            let free_h = u64::from(h) - u64::from(rows - 1) * u64::from(sep);
            assert_eq!(covered, free_w * free_h, "{w}×{h} {cols}×{rows}");
            // Letzte Zelle endet am Rand der Fläche.
            let last = cs.last().unwrap();
            assert_eq!(last.x0 + last.width as i32, -5 + w as i32);
            assert_eq!(last.y0 + last.height as i32, 3 + h as i32);
        }
    }

    #[test]
    fn leftover_pixels_go_to_the_first_columns_and_rows() {
        // 4 Spalten auf 103 px mit 2 px Trennlinien: 97 frei = 4 · 24 + 1.
        // 3 Zeilen auf 50 px mit 2 px: 46 frei = 3 · 15 + 1.
        let got = cells(area(0, 0, 103, 50), g(4, 3), 2);
        let widths: Vec<u32> = got[..4].iter().map(|c| c.width).collect();
        assert_eq!(widths, [25, 24, 24, 24]);
        let xs: Vec<i32> = got[..4].iter().map(|c| c.x0).collect();
        assert_eq!(xs, [0, 27, 53, 79]);
        let heights: Vec<u32> = got.iter().step_by(4).map(|c| c.height).collect();
        assert_eq!(heights, [16, 15, 15]);
        let ys: Vec<i32> = got.iter().step_by(4).map(|c| c.y0).collect();
        assert_eq!(ys, [0, 18, 35]);
        // Lesereihenfolge: erst die Zeile, dann die nächste.
        assert_eq!((got[5].x0, got[5].y0), (27, 18));
        // 3 Rest: die ersten drei von vier Spalten je ein Pixel mehr.
        let widths: Vec<u32> = cells(area(0, 0, 103, 10), g(4, 1), 0)
            .iter()
            .map(|c| c.width)
            .collect();
        assert_eq!(widths, [26, 26, 26, 25]);
    }

    #[test]
    fn a_too_small_area_has_no_cells() {
        // 4 Spalten mit 2 px Trennlinien brauchen 4 + 3 · 2 = 10 px.
        assert_eq!(cells(area(0, 0, 10, 10), g(4, 4), 2).len(), 16);
        assert!(cells(area(0, 0, 9, 10), g(4, 4), 2).is_empty());
        assert!(cells(area(0, 0, 10, 9), g(4, 4), 2).is_empty());
        assert!(cells(area(0, 0, 0, 100), Grid::ONE, 1).is_empty());
        assert!(cells(area(0, 0, 100, 0), Grid::ONE, 1).is_empty());
        // Eine Seite 0 (an `Grid::new` vorbei gebaut) ergibt nichts.
        assert!(cells(area(0, 0, 100, 100), Grid { cols: 0, rows: 1 }, 1).is_empty());
        // Nicht zeichenbare Fläche.
        assert!(cells(area(i32::MAX, 0, 2, 100), Grid::ONE, 1).is_empty());
    }

    #[test]
    fn cell_at_edges_and_separators() {
        let cs = cells(area(10, 20, 101, 51), g(2, 2), 1);
        // Linke obere Ecke gehört zur Zelle, die rechte untere Kante nicht.
        assert_eq!(cell_at(&cs, 10.0, 20.0), Some(0));
        assert_eq!(cell_at(&cs, 59.999, 44.999), Some(0));
        assert_eq!(cell_at(&cs, 60.0, 30.0), None, "senkrechte Trennlinie");
        assert_eq!(cell_at(&cs, 60.5, 30.0), None);
        assert_eq!(cell_at(&cs, 61.0, 30.0), Some(1));
        assert_eq!(cell_at(&cs, 30.0, 45.0), None, "waagrechte Trennlinie");
        assert_eq!(cell_at(&cs, 30.0, 46.0), Some(2));
        assert_eq!(cell_at(&cs, 60.0, 45.0), None, "Kreuzung");
        assert_eq!(cell_at(&cs, 110.9, 70.9), Some(3));
        // Außerhalb.
        assert_eq!(cell_at(&cs, 111.0, 70.0), None);
        assert_eq!(cell_at(&cs, 9.99, 30.0), None);
        assert_eq!(cell_at(&cs, 30.0, 71.0), None);
        assert_eq!(cell_at(&cs, f64::NAN, 30.0), None);
        assert_eq!(cell_at(&[], 30.0, 30.0), None);
    }

    fn of(scene: &Scene, ink: Ink) -> Vec<(i32, i32, u32, u32)> {
        scene
            .overlays
            .iter()
            .filter(|o| o.ink == ink)
            .map(|o| (o.x, o.y, o.w, o.h))
            .collect()
    }

    #[test]
    fn one_cell_has_no_lines_and_no_frame() {
        let a = area(0, 0, 200, 100);
        let mut scene = Scene::default();
        raster_scene(a, &cells(a, Grid::ONE, 2), 0, 2, &mut scene);
        assert_eq!(scene, Scene::default());
    }

    #[test]
    fn separators_run_between_the_cells_across_the_area() {
        // 3×2 auf 104 × 52 ab (10, 20), Trennlinie 2: Breiten 34, 33, 33,
        // Höhen 25, 25.
        let a = area(10, 20, 104, 52);
        let cs = cells(a, g(3, 2), 2);
        let mut scene = Scene::default();
        raster_scene(a, &cs, 0, 2, &mut scene);
        assert_eq!(
            of(&scene, Ink::Axis),
            [(44, 20, 2, 52), (79, 20, 2, 52), (10, 45, 104, 2)]
        );
        // Jede Trennlinie liegt außerhalb aller Zellen.
        for o in scene.overlays.iter().filter(|o| o.ink == Ink::Axis) {
            for y in o.y..o.y + o.h as i32 {
                for x in o.x..o.x + o.w as i32 {
                    assert_eq!(cell_at(&cs, f64::from(x), f64::from(y)), None);
                }
            }
        }
    }

    #[test]
    fn the_frame_lies_inside_the_active_cell() {
        let a = area(10, 20, 104, 52);
        let cs = cells(a, g(3, 2), 2);
        for active in 0..cs.len() {
            let mut scene = Scene::default();
            raster_scene(a, &cs, active, 2, &mut scene);
            let c = cs[active];
            let frame = of(&scene, Ink::Accent);
            let (x, y, w, h) = (c.x0, c.y0, c.width, c.height);
            assert_eq!(
                frame,
                [
                    (x, y, w, 1),
                    (x, y + h as i32 - 1, w, 1),
                    (x, y + 1, 1, h - 2),
                    (x + w as i32 - 1, y + 1, 1, h - 2),
                ],
                "Zelle {active}"
            );
            // Jedes Pixel des Rahmens liegt in der aktiven Zelle, keines doppelt.
            let mut pixels = std::collections::HashSet::new();
            for &(fx, fy, fw, fh) in &frame {
                for py in fy..fy + fh as i32 {
                    for px in fx..fx + fw as i32 {
                        assert_eq!(cell_at(&cs, f64::from(px), f64::from(py)), Some(active));
                        assert!(pixels.insert((px, py)));
                    }
                }
            }
            // Ring der Dicke 1: Fläche der Zelle minus ihr Inneres.
            assert_eq!(pixels.len() as u32, w * h - (w - 2) * (h - 2));
        }
        // Eine Nummer ohne Zelle: Trennlinien ja, Rahmen nein.
        let mut scene = Scene::default();
        raster_scene(a, &cs, cs.len(), 2, &mut scene);
        assert_eq!(of(&scene, Ink::Axis).len(), 3);
        assert!(of(&scene, Ink::Accent).is_empty());
    }

    #[test]
    fn the_frame_of_a_tiny_cell_stays_inside_it() {
        // 2×1 auf 8 × 1 mit Rahmen 1: Zellen 3 × 1 ab x = 0 und x = 5. Der
        // Rahmen der zweiten ist nur sein oberes Stück, 3 × 1.
        let a = area(0, 0, 8, 1);
        let cs = cells(a, g(2, 1), 2);
        assert_eq!(cs, [area(0, 0, 3, 1), area(5, 0, 3, 1)]);
        let mut scene = Scene::default();
        raster_scene(a, &cs, 1, 2, &mut scene);
        assert_eq!(of(&scene, Ink::Accent), [(5, 0, 3, 1)]);
        assert_eq!(of(&scene, Ink::Axis), [(3, 0, 2, 1)]);
        // 5 × 5 mit Rahmen 2: Ring ohne das mittlere Pixel.
        let a = area(0, 0, 14, 5);
        let cs = cells(a, g(2, 1), 4);
        assert_eq!(cs[0], area(0, 0, 5, 5));
        let mut scene = Scene::default();
        raster_scene(a, &cs, 0, 4, &mut scene);
        assert_eq!(
            of(&scene, Ink::Accent),
            [(0, 0, 5, 2), (0, 3, 5, 2), (0, 2, 2, 1), (3, 2, 2, 1)]
        );
    }
}
