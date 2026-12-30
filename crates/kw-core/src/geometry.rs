//! Kerzenform (Plan S2.1): Verdichtung pro Pixelspalte und Rechtecke mit
//! ganzzahligen Kanten in physischen Pixeln.
//!
//! Regeln, `s` = physische Pixel je Kerze:
//! - Jede Kerze gehört zur Pixelspalte ihrer Mitte (exakt in ganzen Zahlen,
//!   siehe [`crate::view`]). Für `s ≥ 1` liegen die Mitten zweier Nachbarn
//!   mindestens `⌊s⌋ ≥ 1` Spalten auseinander, jede Spalte hat also
//!   höchstens eine Kerze. Für `s < 1` fallen mehrere Kerzen in eine Spalte
//!   und werden zusammengefasst: erstes Open, letztes Close, größtes High,
//!   kleinstes Low.
//! - `s ≥ 4`: Körper mit der größten ungeraden Breite `w ≤ 0,8·s`, mittig um
//!   die Spalte `c`; Docht 1 px in Spalte `c`. Weil `w ≤ ⌊s⌋ − 1` gilt
//!   (für `s ∈ [4, 5)` ist `w = 3`, ab `s ≥ 5` ist `0,8·s ≤ s − 1`), bleibt
//!   zwischen zwei Körpern mindestens 1 px frei.
//! - `s < 4`: Körper und Docht 1 px in Spalte `c`. Für `2 ≤ s < 4` bleibt
//!   mindestens 1 px Lücke, für `1 ≤ s < 2` 0–1 px, für `s < 1` keine.
//! - Senkrecht gehört jeder Preis zur Pixelzeile, in der er liegt:
//!   `r(p) = ⌊y(p)⌋`. Docht: Zeilen `r(High) ..= r(Low)`, Körper: Zeilen
//!   `r(max(O, C)) ..= r(min(O, C))`; jeder Körper ist mindestens 1 px hoch.
//! - Rand: Docht und Körper werden je für sich mit der Plotfläche
//!   geschnitten, waagrecht wie senkrecht. Was ganz außerhalb liegt, fällt
//!   weg; nichts wird an den Rand geklemmt. Eine Kerze, deren Körper nur
//!   teilweise in der Fläche liegt, wird beschnitten gezeichnet; ihr Docht
//!   nur, wenn seine Spalte in der Fläche liegt.
//!
//! Die erzeugte Geometrie umfasst höchstens zwei Rechtecke je Pixelspalte
//! der Mitte.
//!
//! [`scene`] fasst das Bild einer Plotfläche zusammen: die Rechtecke und,
//! wenn es keine Kerzen gibt, einen Hinweis mittig in der Fläche. Mehrere
//! Bilder (die Zellen eines Rasters, [`crate::raster`]) setzt
//! [`Scene::translate`] an ihren Platz und [`Scene::append`] zu einem
//! zusammen.

use serde::{Deserialize, Serialize};

use crate::bar::Bar;
use crate::price_lines::LineKind;
use crate::view::{PlotRect, Viewport};

/// Farbauswahl für Zeichnungen im Chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawingColor {
    /// Standardblau (entspricht den bisherigen eigenen Linien).
    #[default]
    Blue,
    Amber,
    Teal,
    Red,
    Violet,
    Gray,
}

impl DrawingColor {
    pub const ALL: [DrawingColor; 6] = [
        DrawingColor::Blue,
        DrawingColor::Amber,
        DrawingColor::Teal,
        DrawingColor::Red,
        DrawingColor::Violet,
        DrawingColor::Gray,
    ];

    /// Name für Tooltips und Beschreibungen.
    pub fn label(self) -> &'static str {
        match self {
            DrawingColor::Blue => "Blau",
            DrawingColor::Amber => "Orange",
            DrawingColor::Teal => "Grün",
            DrawingColor::Red => "Rot",
            DrawingColor::Violet => "Violett",
            DrawingColor::Gray => "Hellgrau",
        }
    }
}

/// Richtung einer Kerze oder Spalte, bestimmt die Farbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Flat,
}

/// Rolle eines Rechtecks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Wick,
    Body,
    /// Waagrechter Strich eines Balkens auf Open (links) oder Close
    /// (rechts), [`crate::chart_style`].
    Tick,
}

/// Achsparalleles Rechteck in physischen Pixeln, `x..x+w`, `y..y+h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub direction: Direction,
    pub part: Part,
}

/// Eine gezeichnete Pixelspalte mit den zusammengefassten Kerzen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    /// Physische Pixelspalte der Mitte.
    pub x: i64,
    /// Erste und letzte Kerze (Index) in dieser Spalte.
    pub first: usize,
    pub last: usize,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

impl Column {
    pub fn direction(&self) -> Direction {
        if self.close > self.open {
            Direction::Up
        } else if self.close < self.open {
            Direction::Down
        } else {
            Direction::Flat
        }
    }
}

/// Fasst die gezeichneten Kerzen pro Pixelspalte zusammen (von links nach rechts).
pub fn columns(bars: &[Bar], view: &Viewport) -> Vec<Column> {
    let mut out: Vec<Column> = Vec::new();
    for i in view.drawn_range(bars.len()) {
        let b = &bars[i];
        let x = view.column_of(i);
        match out.last_mut() {
            Some(col) if col.x == x => {
                col.last = i;
                col.high = col.high.max(b.high);
                col.low = col.low.min(b.low);
                col.close = b.close;
            }
            _ => out.push(Column {
                x,
                first: i,
                last: i,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
            }),
        }
    }
    out
}

pub use crate::view::body_width;

/// Zeilen `[r(oben), r(unten)]` relativ zur Fläche, geschnitten mit
/// `0..Höhe`; `None`, wenn nichts davon in der Fläche liegt.
pub(crate) fn rows(view: &Viewport, upper: f64, lower: f64) -> Option<(i64, i64)> {
    let top = view.local_row(upper).max(0);
    let bottom = view.local_row(lower).min(i64::from(view.plot.height) - 1);
    (top <= bottom).then_some((top, bottom))
}

/// Rechtecke aller gezeichneten Spalten: je Spalte erst der Docht, dann der Körper.
///
/// Gerechnet wird relativ zur Fläche in `i128`, die halbe Körperbreite
/// ungekürzt; erst der Schnitt mit der Fläche wird zur Koordinate. Weil
/// [`crate::view::PlotRect::is_drawable`] gilt, passt jede Koordinate in `i32`.
pub fn rects(bars: &[Bar], view: &Viewport) -> Vec<Rect> {
    if !view.plot.is_drawable() {
        return Vec::new();
    }
    let half = view.body_half();
    let (x0, y0) = (i128::from(view.plot.x0), i128::from(view.plot.y0));
    let width = i128::from(view.plot.width);
    let rect = |left: i128, right: i128, top: i64, bottom: i64, direction, part| {
        Some(Rect {
            x: i32::try_from(x0 + left).ok()?,
            y: i32::try_from(y0 + i128::from(top)).ok()?,
            w: u32::try_from(right - left + 1).ok()?,
            h: u32::try_from(bottom - top + 1).ok()?,
            direction,
            part,
        })
    };
    let mut out = Vec::new();
    for col in columns(bars, view) {
        let dir = col.direction();
        let c = i128::from(col.x) - x0; // Spalte relativ zur Fläche
        if (0..width).contains(&c)
            && let Some((top, bottom)) = rows(view, col.high, col.low)
        {
            out.extend(rect(c, c, top, bottom, dir, Part::Wick));
        }
        let left = (c - half).max(0);
        let right = (c + half).min(width - 1);
        if left <= right
            && let Some((top, bottom)) =
                rows(view, col.open.max(col.close), col.open.min(col.close))
        {
            out.extend(rect(left, right, top, bottom, dir, Part::Body));
        }
    }
    out
}

/// Hinweistext für eine Reihe ohne Kerzen.
pub const EMPTY_HINT: &str = "Keine Kerzen";

/// Text, der mittig um einen Punkt in physischen Pixeln steht; gezeichnet
/// nur innerhalb von `clip` (der Fläche, nicht über die Achsen).
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub text: String,
    pub center_x: f64,
    pub center_y: f64,
    pub clip: PlotRect,
}

/// Farbe eines Zusatzrechtecks (Achsen, Fadenkreuz, Chrom und Zeichnungen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ink {
    /// Trennlinie zwischen Fläche und Achsen.
    Axis,
    /// Linien des Fadenkreuzes.
    Crosshair,
    /// Hintergrund eines Kastens mit Text des Fadenkreuzes.
    LabelBack,
    /// Dezenter Hintergrund der impliziten Wochenendkerzen (Hyperliquid).
    WeekendBack,
    /// Dezenter Hintergrund für vor- und nachbörsliche Kerzen (ETH bei Aktien/ETFs).
    ExtendedBack,
    /// Sehr dezente Rasterlinien an Preis- und Zeitachse.
    Grid,
    /// Aktuelle Preislinie und ihr Preiskasten an der Achse (in Kerzenrichtung).
    LastPrice(Direction),
    /// Sekundäre Symbole und abgesetzte Kursänderungen.
    Icon,
    Change(Direction),
    /// Ruhiger Chrom-Hintergrund für Kopfleiste, Werkzeugleiste und Watchlist.
    PanelBack,
    /// Dezente Hervorhebung beim Überfahren von Schaltflächen und Zeilen.
    HoverBack,
    /// Fläche der Auswahl: gewählte Schaltfläche, aktiver Reiter, aktive Zeile.
    ActiveCell,
    /// Grund schwebender Menüs, Dialoge und Hinweise.
    PopupBack,
    /// Feine Kante um Menüs, Dialoge und Eingabefelder.
    Edge,
    /// Akzentfarbe: Fokus, eingeschaltete Schalter und die eine Hauptaktion
    /// eines Dialogs. Auswahl zeigt [`Ink::ActiveCell`], nicht der Akzent.
    Accent,
    /// Hintergrundfarbe des Charts (z. B. innere Füllung von Ankerpunkten).
    Background,
    /// Farbe einer Zeichnung ([`DrawingColor`]).
    Drawing(DrawingColor),
    /// Preislinie und ihr Kasten an der Achse ([`crate::price_lines`]).
    Line(LineKind),
    /// Farbe eines Indikators, Nummer in der Auswahl des Charts
    /// ([`crate::studies::STUDY_COLORS`] Farben, dann von vorn).
    Study(u8),
    /// Volumenbalken in der Farbe ihrer Kerze ([`crate::studies`]).
    Volume(Direction),
    /// Linie und Fläche der Schlusskurse ([`crate::chart_style`]).
    SeriesLine,
}

/// Zusatzrechteck in physischen Pixeln, über den Kerzen gezeichnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlay {
    /// Eckenradius in physischen Pixeln. Null für pixelgenaue Chartflächen.
    pub radius: u16,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub ink: Ink,
}

/// Halbtransparentes konvexes Viereck in physischen Pixeln (etwa Preiszonen,
/// Kanal-Füllungen, Fibonacci-Bänder oder Messkasten), unter den Kerzen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fill {
    /// Vier Ecken in Umlaufrichtung (physische Pixel).
    pub points: [(f32, f32); 4],
    pub ink: Ink,
    /// Deckkraft `0..=255`.
    pub alpha: u8,
    /// Ausschnitt in physischen Pixeln.
    pub clip: PlotRect,
}

/// Kantengeglättete Linie (durchgezogen oder gestrichelt) in physischen
/// Pixeln, für Zeichnungen im Chart und Vektor-Symbole in den Leisten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Linienstärke in physischen Pixeln.
    pub width: f32,
    /// Strichlänge in physischen Pixeln (`0.0` = durchgezogen).
    pub dash: f32,
    /// Lückenlänge in physischen Pixeln.
    pub gap: f32,
    pub ink: Ink,
    /// Deckkraft `0..=255`.
    pub alpha: u8,
    /// Ausschnitt in physischen Pixeln.
    pub clip: PlotRect,
}

/// Textfarbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyle {
    Normal,
    /// Zurückgenommen: Hinweise, Tastenkürzel, Gesperrtes.
    Faint,
    /// Betonte Beschriftung (Wechsel der nächstgrößeren Einheit).
    Strong,
    /// Text des Fadenkreuzes auf seinem Kasten.
    Crosshair,
    /// Gestiegen (Farbe steigender Kerzen), etwa die Änderung in der
    /// Watchlist.
    Up,
    /// Gefallen (Farbe fallender Kerzen).
    Down,
    /// Text in der Farbe einer Preislinie.
    Line(LineKind),
    /// Text auf einem Kasten in der Farbe einer Preislinie (Farbe des
    /// Hintergrunds).
    OnLine,
    /// Text in der Farbe einer Zeichnung.
    Drawing(DrawingColor),
    /// Akzenttext (z. B. aktives Werkzeug oder gewählter Zeitraum).
    Accent,
    /// Text in der Farbe eines Indikators ([`Ink::Study`]).
    Study(u8),
}

/// Klickfläche in einem Bild, etwa das × eines Indikators in der Legende.
/// Wird nicht gezeichnet; das Fenster prüft Klicks gegen die Flächen des
/// zuletzt gezeigten Bildes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Fläche in physischen Pixeln.
    pub rect: PlotRect,
    pub tag: TargetTag,
}

/// Was eine Klickfläche bewirkt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetTag {
    /// Indikator mit dieser Nummer in der Auswahl des Charts entfernen.
    RemoveIndicator(usize),
    /// Zur neuesten Kerze springen (wenn sie links außerhalb des Bildes liegt).
    JumpToLatest,
}

/// Schrift und Ausrichtung innerhalb eines Textausschnitts. Die
/// Preisskala und alle berechneten Zahlenbreiten bleiben nichtproportional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Face {
    #[default]
    Mono,
    Body,
    Title,
    Caption,
    Button,
    Tool,
}

/// Eine Textzeile. `left`, `top` ist die linke obere Ecke ihres Kastens in
/// physischen Pixeln; gezeichnet wird nur innerhalb von `clip`.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub face: Face,
    pub text: String,
    pub left: i32,
    pub top: i32,
    pub style: TextStyle,
    pub clip: PlotRect,
}

/// Alles, was zu zeichnen ist: Unterlagen, halbtransparente Füllungen,
/// darüber Kerzen, darüber Zeichnungslinien, darüber Zusatzrechtecke,
/// darüber UI-Vektoren, darüber Text (erst die Hinweise, dann die Zeilen).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scene {
    /// Rechtecke unter den Kerzen, etwa Lückenlinien: Sie dürfen keine
    /// Kerze verdecken (Codex S5 R1).
    pub underlays: Vec<Overlay>,
    /// Halbtransparente Flächen unter den Kerzen (Zonen, Kanäle, Fib-Bänder).
    pub fills: Vec<Fill>,
    pub rects: Vec<Rect>,
    /// Kantengeglättete Linien über den Kerzen, unter Fadenkreuz und Chrom.
    pub strokes: Vec<Stroke>,
    /// Hinweise mittig in einer Fläche ohne Kerzen; [`scene`] legt
    /// höchstens einen hinein, ein Raster einen je leerer Zelle.
    pub hints: Vec<Hint>,
    pub overlays: Vec<Overlay>,
    /// Kantengeglättete Vektor-Symbole über den Chrom-Flächen.
    pub ui_strokes: Vec<Stroke>,
    pub labels: Vec<Label>,
    /// Klickflächen (nicht gezeichnet).
    pub targets: Vec<Target>,
    /// Ebenen über allem davor, in Reihenfolge (Menüs, Listen, Tooltips,
    /// schwebende Leisten, Toasts; [`Scene::layer`]). Jede wird vollständig
    /// mit Flächen, Linien und Text über die Szene und die Ebenen davor
    /// gezeichnet. So verdeckt ein Menü auch den Text darunter, ohne ihn aus
    /// der Szene zu nehmen.
    pub layers: Vec<Scene>,
}

/// Höchstzahl unbedeckter Reste in [`Scene::layer_covers`]; darüber gilt ein
/// Kasten als sichtbar.
const MAX_COVER_PIECES: usize = 256;

impl Scene {
    /// Beginnt eine neue Ebene über allem, was schon in der Szene steht,
    /// und gibt sie zum Füllen zurück.
    pub fn layer(&mut self) -> &mut Scene {
        self.layers.push(Scene::default());
        self.layers.last_mut().expect("Ebene wurde eben angelegt")
    }

    /// Die Szene und ihre Ebenen in Zeichenreihenfolge, je Eintrag nur mit
    /// den eigenen Teilen (ohne `layers`): zuerst die Szene selbst, dann jede
    /// Ebene samt ihren Ebenen.
    pub fn passes(&self) -> Vec<&Scene> {
        let mut out = vec![self];
        for l in &self.layers {
            out.extend(l.passes());
        }
        out
    }

    /// `true`, wenn der Kasten `x..x+w`, `y..y+h` (physisch) ganz unter den
    /// Zusatzrechtecken der Ebenen über der Grundebene liegt, einzeln oder
    /// zusammen, also verdeckt ist: Menüs, Listen, Tooltips, Leisten und
    /// Toasts haben deckende Hintergründe. Gedacht für Texte der
    /// Grundebene. Bleibt ein Pixel frei, gilt der Kasten als sichtbar; ein
    /// leerer Kasten ist nie verdeckt.
    pub fn layer_covers(&self, x: i32, y: i32, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 {
            return false;
        }
        let (x0, y0) = (i64::from(x), i64::from(y));
        let (x1, y1) = (x0 + i64::from(w), y0 + i64::from(h));
        // Unbedeckte Reste des Kastens, je `(x0, y0, x1, y1)`; `next` wird
        // je Rechteck wiederverwendet.
        let mut rest = vec![(x0, y0, x1, y1)];
        let mut next = Vec::new();
        // Bei runden Flächen decken zwei Streifen die geraden Kanten.
        // Ein zusätzliches inneres Rechteck erfasst die diagonalen Ecken
        // bis auf einen konservativen Rand von einem Drittel des Radius.
        let opaque = |o: &Overlay| {
            let (x, y) = (i64::from(o.x), i64::from(o.y));
            let (right, bottom) = (x + i64::from(o.w), y + i64::from(o.h));
            let r = i64::from(o.radius);
            let d = (r + 2) / 3;
            std::iter::once((x, y + r, right, bottom - r))
                .chain((r > 0).then_some((x + r, y, right - r, bottom)))
                .chain((r > 0).then_some((x + d, y + d, right - d, bottom - d)))
        };
        for (ox0, oy0, ox1, oy1) in self
            .passes()
            .into_iter()
            .skip(1)
            .flat_map(|p| &p.overlays)
            .flat_map(opaque)
        {
            // Rechtecke neben dem Kasten ändern nichts.
            if ox0 >= x1 || ox1 <= x0 || oy0 >= y1 || oy1 <= y0 {
                continue;
            }
            next.clear();
            for &(ax0, ay0, ax1, ay1) in &rest {
                let (ix0, iy0) = (ax0.max(ox0), ay0.max(oy0));
                let (ix1, iy1) = (ax1.min(ox1), ay1.min(oy1));
                if ix0 >= ix1 || iy0 >= iy1 {
                    next.push((ax0, ay0, ax1, ay1));
                    continue;
                }
                // Bis zu vier Reste: oben, unten, links, rechts.
                for r in [
                    (ax0, ay0, ax1, iy0),
                    (ax0, iy1, ax1, ay1),
                    (ax0, iy0, ix0, iy1),
                    (ix1, iy0, ax1, iy1),
                ] {
                    if r.0 < r.2 && r.1 < r.3 {
                        next.push(r);
                    }
                }
            }
            if next.is_empty() {
                return true;
            }
            // Sehr zerklüftet: lieber als sichtbar werten.
            if next.len() > MAX_COVER_PIECES {
                return false;
            }
            std::mem::swap(&mut rest, &mut next);
        }
        false
    }

    /// Alle Textzeilen der Szene und ihrer Ebenen in Zeichenreihenfolge.
    pub fn all_labels(&self) -> impl Iterator<Item = &Label> {
        self.passes().into_iter().flat_map(|p| p.labels.iter())
    }

    /// Verschiebt alles um `dx`, `dy` physische Pixel: Rechtecke, Unterlagen,
    /// Füllungen, Linien, Zusatzrechtecke, Hinweise und Textzeilen samt ihren
    /// Ausschnitten. Ganzzahlige Koordinaten bleiben am Rand von `i32` stehen,
    /// statt überzulaufen.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        let shift = |clip: &mut PlotRect| {
            clip.x0 = clip.x0.saturating_add(dx);
            clip.y0 = clip.y0.saturating_add(dy);
        };
        let (fdx, fdy) = (dx as f32, dy as f32);
        for o in self.underlays.iter_mut().chain(self.overlays.iter_mut()) {
            o.x = o.x.saturating_add(dx);
            o.y = o.y.saturating_add(dy);
        }
        for f in &mut self.fills {
            for p in &mut f.points {
                p.0 += fdx;
                p.1 += fdy;
            }
            shift(&mut f.clip);
        }
        for r in &mut self.rects {
            r.x = r.x.saturating_add(dx);
            r.y = r.y.saturating_add(dy);
        }
        for s in self.strokes.iter_mut().chain(self.ui_strokes.iter_mut()) {
            s.x0 += fdx;
            s.y0 += fdy;
            s.x1 += fdx;
            s.y1 += fdy;
            shift(&mut s.clip);
        }
        for h in &mut self.hints {
            h.center_x += f64::from(dx);
            h.center_y += f64::from(dy);
            shift(&mut h.clip);
        }
        for l in &mut self.labels {
            l.left = l.left.saturating_add(dx);
            l.top = l.top.saturating_add(dy);
            shift(&mut l.clip);
        }
        for t in &mut self.targets {
            shift(&mut t.rect);
        }
        for l in &mut self.layers {
            l.translate(dx, dy);
        }
    }

    /// Beschneidet alles auf `area` (physisch): Rechtecke werden kleiner
    /// oder fallen weg, die Ausschnitte von Füllungen, Linien, Text und
    /// Hinweisen werden enger; was ganz draußen liegt, fällt weg. So malt eine
    /// Zelle im Raster nicht in ihre Nachbarn, etwa mit Preislinien-Kästen
    /// über dem oberen Rand (Codex Raster R1).
    pub fn clip_to(&mut self, area: PlotRect) {
        let (ax0, ay0) = (i64::from(area.x0), i64::from(area.y0));
        let (ax1, ay1) = (ax0 + i64::from(area.width), ay0 + i64::from(area.height));
        // Schnitt mit der Fläche als (x, y, w, h); `None`, wenn leer.
        let cut = |x: i32, y: i32, w: u32, h: u32| -> Option<(i32, i32, u32, u32)> {
            let (x0, y0) = (i64::from(x).max(ax0), i64::from(y).max(ay0));
            let x1 = (i64::from(x) + i64::from(w)).min(ax1);
            let y1 = (i64::from(y) + i64::from(h)).min(ay1);
            (x1 > x0 && y1 > y0).then(|| {
                (
                    i32::try_from(x0).unwrap_or(i32::MAX),
                    i32::try_from(y0).unwrap_or(i32::MAX),
                    u32::try_from(x1 - x0).unwrap_or(u32::MAX),
                    u32::try_from(y1 - y0).unwrap_or(u32::MAX),
                )
            })
        };
        let cut_rect = |c: PlotRect| {
            cut(c.x0, c.y0, c.width, c.height).map(|(x0, y0, width, height)| PlotRect {
                x0,
                y0,
                width,
                height,
            })
        };
        let cut_overlays = |list: &mut Vec<Overlay>| {
            list.retain_mut(|o| match cut(o.x, o.y, o.w, o.h) {
                Some((x, y, w, h)) => {
                    (o.x, o.y, o.w, o.h) = (x, y, w, h);
                    true
                }
                None => false,
            });
        };
        cut_overlays(&mut self.underlays);
        self.fills.retain_mut(|f| match cut_rect(f.clip) {
            Some(c) => {
                f.clip = c;
                true
            }
            None => false,
        });
        cut_overlays(&mut self.overlays);
        self.rects.retain_mut(|r| match cut(r.x, r.y, r.w, r.h) {
            Some((x, y, w, h)) => {
                (r.x, r.y, r.w, r.h) = (x, y, w, h);
                true
            }
            None => false,
        });
        let cut_strokes = |list: &mut Vec<Stroke>| {
            list.retain_mut(|s| match cut_rect(s.clip) {
                Some(c) => {
                    s.clip = c;
                    true
                }
                None => false,
            });
        };
        cut_strokes(&mut self.strokes);
        cut_strokes(&mut self.ui_strokes);
        self.hints.retain_mut(|h| match cut_rect(h.clip) {
            Some(c) => {
                h.clip = c;
                true
            }
            None => false,
        });
        self.labels.retain_mut(|l| match cut_rect(l.clip) {
            Some(c) => {
                l.clip = c;
                true
            }
            None => false,
        });
        self.targets.retain_mut(|t| match cut_rect(t.rect) {
            Some(c) => {
                t.rect = c;
                true
            }
            None => false,
        });
        for l in &mut self.layers {
            l.clip_to(area);
        }
    }

    /// Hängt `other` an. Gezeichnet wird je Art: alle Unterlagen vor allen
    /// Füllungen vor allen Kerzen vor allen Zeichnungslinien vor allen
    /// Zusatzrechtecken vor allen UI-Symbolen vor allem Text; innerhalb einer
    /// Art kommt `other` nach dem, was schon da ist. Die Ebenen von `other`
    /// kommen hinter die vorhandenen ([`Scene::layers`]).
    pub fn append(&mut self, other: Scene) {
        let Scene {
            underlays,
            fills,
            rects,
            strokes,
            hints,
            overlays,
            ui_strokes,
            labels,
            targets,
            layers,
        } = other;
        self.underlays.extend(underlays);
        self.fills.extend(fills);
        self.rects.extend(rects);
        self.strokes.extend(strokes);
        self.hints.extend(hints);
        self.overlays.extend(overlays);
        self.ui_strokes.extend(ui_strokes);
        self.labels.extend(labels);
        self.targets.extend(targets);
        self.layers.extend(layers);
    }
}

/// Bild der Plotfläche: Rechtecke der sichtbaren Kerzen; ohne Kerzen eine
/// leere Fläche mit [`EMPTY_HINT`] in der Mitte.
pub fn scene(bars: &[Bar], view: &Viewport) -> Scene {
    let hint = (bars.is_empty() && view.plot.is_drawable()).then(|| Hint {
        text: EMPTY_HINT.into(),
        center_x: f64::from(view.plot.x0) + f64::from(view.plot.width) / 2.0,
        center_y: f64::from(view.plot.y0) + f64::from(view.plot.height) / 2.0,
        clip: view.plot,
    });
    Scene {
        rects: rects(bars, view),
        hints: hint.into_iter().collect(),
        ..Scene::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    /// bei y = 100 − p, also r(p) = ⌊100 − p⌋.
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
    fn body_width_rule() {
        // s → 0,8·s → größte ungerade ganze Zahl ≤ 0,8·s
        let cases = [
            (1.0, 1),
            (2.0, 1),
            (3.75, 1),
            (4.0, 3),   // 3,2 → 3
            (4.99, 3),  // 3,99 → 3
            (5.0, 3),   // 4,0 → 4 → 3
            (6.0, 3),   // 4,8 → 3
            (6.25, 5),  // 5,0 → 5
            (8.0, 5),   // 6,4 → 5
            (8.75, 7),  // 7,0 → 7
            (12.0, 9),  // 9,6 → 9
            (16.0, 11), // 12,8 → 11
            (24.0, 19), // 19,2 → 19
        ];
        for (s, w) in cases {
            assert_eq!(body_width(crate::view::spacing_from_px(s)), w, "s = {s}");
        }
    }

    #[test]
    fn scale_1_s_8() {
        // Skalierung 1, s = 8 (Start: 8 logische px), first = 0, Plot 32 px breit.
        // Kerze 0: Mitte x = 4 → Spalte 4. Körper w = 5 (6,4 → 5): Spalten 2..7.
        // O 60 C 70 H 80 L 50 → Docht Zeilen ⌊100−80⌋=20 ..= ⌊100−50⌋=50 → y 20, h 31.
        // Körper Zeilen ⌊100−70⌋=30 ..= ⌊100−60⌋=40 → y 30, h 11. Steigend.
        // Kerze 1: Mitte x = 12. O 70 C 65 H 72.5 L 64.5 → Docht ⌊27,5⌋=27 ..= ⌊35,5⌋=35,
        // Körper ⌊30⌋=30 ..= ⌊35⌋=35. Fallend. Lücke zwischen Körpern: 10 − 7 = 3 px.
        let bars = [b(60.0, 80.0, 50.0, 70.0), b(70.0, 72.5, 64.5, 65.0)];
        assert_eq!(
            rects(&bars, &view(0.0, 8.0, 32, 1.0)),
            [
                r(4, 20, 1, 31, Direction::Up, Part::Wick),
                r(2, 30, 5, 11, Direction::Up, Part::Body),
                r(12, 27, 1, 9, Direction::Down, Part::Wick),
                r(10, 30, 5, 6, Direction::Down, Part::Body),
            ]
        );
    }

    #[test]
    fn scale_1_5_s_12_fractional_first() {
        // Skalierung 1,5, s = 12 (8 logische px · 1,5), first = 0,25.
        // Kerze 0: Mitte x = (0,5 − 0,25)·12 = 3 → Spalte 3; w = 9 (9,6 → 9), halbe Breite 4:
        // Körper Spalten −1..8 → auf die Plotfläche geschnitten 0..8 (w = 8).
        // Kerze 1: Mitte x = 1,25·12 = 15 → Körper 11..20.
        // Flache Kerze 1 (O = C = 40, H = L = 40): Docht und Körper je eine Zeile ⌊60⌋ = 60.
        let bars = [b(10.0, 20.0, 10.0, 20.0), b(40.0, 40.0, 40.0, 40.0)];
        assert_eq!(
            rects(&bars, &view(0.25, 12.0, 30, 1.5)),
            [
                r(3, 80, 1, 11, Direction::Up, Part::Wick),
                r(0, 80, 8, 11, Direction::Up, Part::Body),
                r(15, 60, 1, 1, Direction::Flat, Part::Wick),
                r(11, 60, 9, 1, Direction::Flat, Part::Body),
            ]
        );
    }

    #[test]
    fn scale_2_s_16() {
        // Skalierung 2, s = 16, w = 11 (12,8 → 11). Mitte Kerze 0 bei x = 8: Körper 3..14.
        // Preise mit Bruchteilen: H 90,4 → y 9,6 → Zeile 9; L 10,6 → y 89,4 → Zeile 89.
        // O 30,2 → y 69,8 → 69; C 70,9 → y 29,1 → 29.
        let bars = [b(30.2, 90.4, 10.6, 70.9)];
        assert_eq!(
            rects(&bars, &view(0.0, 16.0, 16, 2.0)),
            [
                r(8, 9, 1, 81, Direction::Up, Part::Wick),
                r(3, 29, 11, 41, Direction::Up, Part::Body)
            ]
        );
    }

    #[test]
    fn boundary_s_4() {
        // s = 4: w = 3. Mitten bei 2, 6, 10 → Körper 1..4, 5..8, 9..12: Lücke genau 1 px.
        let bars = [b(50.0, 60.0, 40.0, 55.0); 3];
        let got = rects(&bars, &view(0.0, 4.0, 12, 1.0));
        let bodies: Vec<(i32, u32)> = got
            .iter()
            .filter(|r| r.part == Part::Body)
            .map(|r| (r.x, r.w))
            .collect();
        assert_eq!(bodies, [(1, 3), (5, 3), (9, 3)]);
        let wicks: Vec<i32> = got
            .iter()
            .filter(|r| r.part == Part::Wick)
            .map(|r| r.x)
            .collect();
        assert_eq!(wicks, [2, 6, 10]);
    }

    #[test]
    fn boundary_s_3_75() {
        // s = 3,75: Körper 1 px. Mitten bei ⌊1,875⌋=1, ⌊5,625⌋=5, ⌊9,375⌋=9, ⌊13,125⌋=13.
        let bars = [b(50.0, 60.0, 40.0, 55.0); 4];
        let got = rects(&bars, &view(0.0, 3.75, 15, 1.0));
        let bodies: Vec<(i32, u32)> = got
            .iter()
            .filter(|r| r.part == Part::Body)
            .map(|r| (r.x, r.w))
            .collect();
        assert_eq!(bodies, [(1, 1), (5, 1), (9, 1), (13, 1)]);
    }

    #[test]
    fn boundary_s_2() {
        // s = 2: Mitten bei 1, 3, 5 → Lücke 1 px.
        let bars = [b(50.0, 60.0, 40.0, 55.0); 3];
        let xs: Vec<i32> = rects(&bars, &view(0.0, 2.0, 6, 1.0))
            .iter()
            .filter(|r| r.part == Part::Body)
            .map(|r| r.x)
            .collect();
        assert_eq!(xs, [1, 3, 5]);
    }

    #[test]
    fn boundary_s_1() {
        // s = 1: jede Spalte genau eine Kerze, keine Lücke. Mitten bei ⌊i + 0,5⌋ = i.
        let bars: Vec<Bar> = (0..5)
            .map(|i| b(50.0, 60.0 + f64::from(i), 40.0, 55.0))
            .collect();
        let cols = columns(&bars, &view(0.0, 1.0, 5, 1.0));
        assert_eq!(
            cols.iter()
                .map(|c| (c.x, c.first, c.last))
                .collect::<Vec<_>>(),
            [(0, 0, 0), (1, 1, 1), (2, 2, 2), (3, 3, 3), (4, 4, 4)]
        );
    }

    #[test]
    fn below_1_aggregates_per_column() {
        // s = 0,5: zwei Kerzen je Spalte. Mitten bei ⌊(i + 0,5)·0,5⌋: 0,0,1,1.
        let bars = [
            b(50.0, 55.0, 45.0, 52.0),
            b(52.0, 70.0, 48.0, 49.0),
            b(49.0, 51.0, 20.0, 30.0),
            b(30.0, 35.0, 25.0, 33.0),
        ];
        let cols = columns(&bars, &view(0.0, 0.5, 2, 1.0));
        assert_eq!(
            cols,
            [
                Column {
                    x: 0,
                    first: 0,
                    last: 1,
                    open: 50.0,
                    high: 70.0,
                    low: 45.0,
                    close: 49.0
                },
                Column {
                    x: 1,
                    first: 2,
                    last: 3,
                    open: 49.0,
                    high: 51.0,
                    low: 20.0,
                    close: 33.0
                },
            ]
        );
        // Spalte 0: O 50 → C 49 fallend; Docht Zeilen 30 ..= 55, Körper ⌊50⌋ ..= ⌊51⌋.
        let got = rects(&bars, &view(0.0, 0.5, 2, 1.0));
        assert_eq!(got[0], r(0, 30, 1, 26, Direction::Down, Part::Wick));
        assert_eq!(got[1], r(0, 50, 1, 2, Direction::Down, Part::Body));
        assert_eq!(got.len(), 4);
    }

    #[test]
    fn zero_bars_give_no_geometry() {
        assert!(rects(&[], &view(0.0, 8.0, 100, 1.0)).is_empty());
    }

    #[test]
    fn empty_scene_has_a_centred_hint_and_bars_have_none() {
        // Plot 100 × 100 ab (0, 0): Mitte (50, 50).
        let empty = scene(&[], &view(0.0, 8.0, 100, 1.0));
        assert!(empty.rects.is_empty());
        assert_eq!(
            empty.hints,
            [Hint {
                text: EMPTY_HINT.into(),
                center_x: 50.0,
                center_y: 50.0,
                clip: view(0.0, 8.0, 100, 1.0).plot,
            }]
        );
        let one = scene(&[b(50.0, 60.0, 40.0, 55.0)], &view(0.0, 8.0, 8, 1.0));
        assert_eq!(one.rects.len(), 2);
        assert!(one.hints.is_empty());
    }

    /// Eine Szene mit je einem Eintrag auf jeder Ebene, alle mit `tag`
    /// unterscheidbar.
    fn every_layer(tag: i32) -> Scene {
        let clip = PlotRect {
            x0: tag,
            y0: 2 * tag,
            width: 30,
            height: 40,
        };
        let o = |ink| Overlay {
            radius: 0,
            x: tag,
            y: tag + 1,
            w: 3,
            h: 4,
            ink,
        };
        Scene {
            underlays: vec![o(Ink::Axis)],
            fills: vec![Fill {
                points: [
                    (tag as f32, tag as f32),
                    ((tag + 4) as f32, tag as f32),
                    ((tag + 4) as f32, (tag + 4) as f32),
                    (tag as f32, (tag + 4) as f32),
                ],
                ink: Ink::Accent,
                alpha: 40,
                clip,
            }],
            rects: vec![r(tag, tag + 2, 1, 5, Direction::Up, Part::Wick)],
            strokes: vec![Stroke {
                x0: tag as f32,
                y0: (tag + 1) as f32,
                x1: (tag + 5) as f32,
                y1: (tag + 6) as f32,
                width: 1.5,
                dash: 0.0,
                gap: 0.0,
                ink: Ink::Drawing(DrawingColor::Blue),
                alpha: 255,
                clip,
            }],
            hints: vec![Hint {
                text: format!("Hinweis {tag}"),
                center_x: f64::from(tag) + 0.5,
                center_y: f64::from(tag) + 1.5,
                clip,
            }],
            overlays: vec![o(Ink::Crosshair)],
            ui_strokes: vec![Stroke {
                x0: (tag + 2) as f32,
                y0: (tag + 2) as f32,
                x1: (tag + 8) as f32,
                y1: (tag + 8) as f32,
                width: 1.0,
                dash: 0.0,
                gap: 0.0,
                ink: Ink::Accent,
                alpha: 255,
                clip,
            }],
            labels: vec![Label {
                face: Default::default(),
                text: format!("Text {tag}"),
                left: tag + 3,
                top: tag + 4,
                style: TextStyle::Normal,
                clip,
            }],
            targets: vec![Target {
                rect: clip,
                tag: TargetTag::RemoveIndicator(tag as usize),
            }],
            layers: Vec::new(),
        }
    }

    #[test]
    fn layers_draw_in_order_and_move_and_clip_with_the_scene() {
        let label = |text: &str, left: i32| Label {
            face: Default::default(),
            text: text.into(),
            left,
            top: 5,
            style: TextStyle::Normal,
            clip: PlotRect {
                x0: 0,
                y0: 0,
                width: 100,
                height: 100,
            },
        };
        let mut a = Scene::default();
        a.labels.push(label("unten", 10));
        a.layer().labels.push(label("Menü", 20));
        let mut b = Scene::default();
        b.labels.push(label("Zelle", 30));
        b.layer().labels.push(label("Tooltip", 40));
        a.append(b);
        // Inhalt von `b` geht in die Grundebene, seine Ebene hinter die von `a`.
        let order: Vec<&str> = a.all_labels().map(|l| l.text.as_str()).collect();
        assert_eq!(order, ["unten", "Zelle", "Menü", "Tooltip"]);
        assert_eq!(a.passes().len(), 3);
        // Verschachtelte Ebenen kommen direkt hinter ihre Ebene.
        a.layers[0].layer().labels.push(label("Untermenü", 50));
        let order: Vec<&str> = a.all_labels().map(|l| l.text.as_str()).collect();
        assert_eq!(order, ["unten", "Zelle", "Menü", "Untermenü", "Tooltip"]);
        a.translate(5, 0);
        assert_eq!(a.layers[0].labels[0].left, 25);
        assert_eq!(a.layers[0].layers[0].labels[0].left, 55);
        assert_eq!(a.layers[0].labels[0].clip.x0, 5);
        a.clip_to(PlotRect {
            x0: 0,
            y0: 0,
            width: 10,
            height: 10,
        });
        assert_eq!(a.layers[1].labels[0].clip.width, 5);
    }

    #[test]
    fn rounded_layer_keeps_corners_visible() {
        let mut scene = Scene::default();
        scene.layer().overlays.push(Overlay {
            x: 10,
            y: 15,
            w: 60,
            h: 35,
            ink: Ink::Axis,
            radius: 12,
        });
        assert!(!scene.layer_covers(10, 15, 2, 2));
        assert!(scene.layer_covers(14, 19, 52, 27));
        assert!(scene.layer_covers(22, 15, 36, 35));
    }

    #[test]
    fn layer_covers_needs_the_whole_box_under_the_layers_together() {
        let ov = |x, y, w, h| Overlay {
            radius: 0,
            x,
            y,
            w,
            h,
            ink: Ink::PanelBack,
        };
        let mut s = Scene::default();
        // Kästen der Grundebene verdecken nichts.
        s.overlays.push(ov(0, 0, 100, 100));
        assert!(!s.layer_covers(10, 10, 20, 10));
        // Linke Hälfte: halb verdeckt bleibt sichtbar.
        s.layer().overlays.push(ov(0, 0, 20, 100));
        assert!(!s.layer_covers(10, 10, 20, 10));
        assert!(s.layer_covers(10, 10, 10, 10));
        // Rechte Hälfte in einer zweiten Ebene: zusammen ganz verdeckt.
        s.layer().overlays.push(ov(20, 5, 50, 20));
        assert!(s.layer_covers(10, 10, 20, 10));
        // Ein Pixel unten ragt heraus.
        assert!(!s.layer_covers(10, 10, 20, 16));
        assert!(!s.layer_covers(10, 10, 0, 10));
    }

    #[test]
    fn clip_to_keeps_everything_inside_the_area() {
        let area = PlotRect {
            x0: 10,
            y0: 20,
            width: 100,
            height: 50,
        };
        let o = |x, y, w, h| Overlay {
            radius: 0,
            x,
            y,
            w,
            h,
            ink: Ink::Axis,
        };
        let clip = |x0, y0, width, height| PlotRect {
            x0,
            y0,
            width,
            height,
        };
        let mut s = Scene {
            underlays: vec![o(0, 30, 50, 5)],
            overlays: vec![o(20, 5, 30, 20), o(200, 30, 5, 5), o(60, 60, 100, 100)],
            labels: vec![
                Label {
                    face: Default::default(),
                    text: "über dem Rand".into(),
                    left: 20,
                    top: 5,
                    style: TextStyle::Normal,
                    clip: clip(0, 0, 200, 30),
                },
                Label {
                    face: Default::default(),
                    text: "draußen".into(),
                    left: 20,
                    top: 0,
                    style: TextStyle::Normal,
                    clip: clip(0, 0, 200, 15),
                },
            ],
            hints: vec![Hint {
                text: "Keine Kerzen".into(),
                center_x: 60.0,
                center_y: 45.0,
                clip: clip(0, 0, 500, 500),
            }],
            ..Scene::default()
        };
        s.clip_to(area);
        assert_eq!(s.underlays, vec![o(10, 30, 40, 5)]);
        // Oben abgeschnitten, rechts draußen weg, rechts unten gekürzt.
        assert_eq!(s.overlays, vec![o(20, 20, 30, 5), o(60, 60, 50, 10)]);
        assert_eq!(s.labels.len(), 1);
        assert_eq!(s.labels[0].clip, clip(10, 20, 100, 10));
        assert_eq!(s.hints[0].clip, area);
    }

    #[test]
    fn translate_moves_every_layer_and_every_clip() {
        let mut s = every_layer(10);
        s.translate(100, -7);
        let clip = PlotRect {
            x0: 110,
            y0: 13,
            width: 30,
            height: 40,
        };
        assert_eq!((s.underlays[0].x, s.underlays[0].y), (110, 4));
        assert_eq!((s.underlays[0].w, s.underlays[0].h), (3, 4));
        assert_eq!(s.rects[0], r(110, 5, 1, 5, Direction::Up, Part::Wick));
        assert_eq!((s.overlays[0].x, s.overlays[0].y), (110, 4));
        assert_eq!(s.overlays[0].ink, Ink::Crosshair);
        let h = &s.hints[0];
        assert_eq!((h.center_x, h.center_y, h.clip), (110.5, 4.5, clip));
        let l = &s.labels[0];
        assert_eq!((l.left, l.top, l.clip), (113, 7, clip));
        // Zurück ergibt wieder dieselbe Szene.
        s.translate(-100, 7);
        assert_eq!(s, every_layer(10));
    }

    #[test]
    fn translate_stops_at_the_edge_of_i32() {
        // 10 + i32::MAX läuft über; 12 + i32::MIN noch nicht, erst ein
        // zweites Mal.
        let mut s = every_layer(10);
        s.translate(i32::MAX, i32::MIN);
        assert_eq!((s.rects[0].x, s.rects[0].y), (i32::MAX, i32::MIN + 12));
        s.translate(0, i32::MIN);
        assert_eq!((s.rects[0].x, s.rects[0].y), (i32::MAX, i32::MIN));
        assert_eq!(s.labels[0].clip.x0, i32::MAX);
        assert_eq!(s.labels[0].clip.y0, i32::MIN);
    }

    #[test]
    fn append_keeps_the_order_within_each_layer() {
        let mut s = every_layer(1);
        s.append(every_layer(2));
        let (a, b) = (every_layer(1), every_layer(2));
        assert_eq!(s.underlays, [a.underlays[0], b.underlays[0]]);
        assert_eq!(s.fills, [a.fills[0], b.fills[0]]);
        assert_eq!(s.rects, [a.rects[0], b.rects[0]]);
        assert_eq!(s.strokes, [a.strokes[0], b.strokes[0]]);
        assert_eq!(s.hints, [a.hints[0].clone(), b.hints[0].clone()]);
        assert_eq!(s.overlays, [a.overlays[0], b.overlays[0]]);
        assert_eq!(s.ui_strokes, [a.ui_strokes[0], b.ui_strokes[0]]);
        assert_eq!(s.labels, [a.labels[0].clone(), b.labels[0].clone()]);
        // An eine leere Szene angehängt bleibt die Szene gleich.
        let mut empty = Scene::default();
        empty.append(every_layer(3));
        assert_eq!(empty, every_layer(3));
    }

    #[test]
    fn undrawable_plot_has_no_hint() {
        // Codex S2-R3 Nr. 6.
        let plot = PlotRect {
            x0: i32::MAX,
            y0: 0,
            width: 2,
            height: 100,
        };
        let v = Viewport::with_left_edge(0.0, 8.0, 0.0, 100.0, plot, 1.0);
        assert_eq!(scene(&[], &v), Scene::default());
    }

    #[test]
    fn rect_coordinates_stay_inside_i32() {
        // Codex S2-R2 Nr. 9: x0 = i32::MAX − 1, Breite 2: Kerze in Spalte 1.
        let plot = PlotRect {
            x0: i32::MAX - 1,
            y0: 0,
            width: 2,
            height: 100,
        };
        let v = Viewport::with_left_edge(-1.0, 1.0, 0.0, 100.0, plot, 1.0);
        let out = rects(&[b(10.0, 90.0, 5.0, 80.0)], &v);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().all(|r| r.x == i32::MAX && r.w == 1));
        let plot = PlotRect {
            x0: i32::MAX,
            ..plot
        };
        assert!(rects(&[b(10.0, 90.0, 5.0, 80.0)], &Viewport { plot, ..v }).is_empty());
    }

    #[test]
    fn body_above_the_view_is_dropped_not_clamped() {
        // Codex S2-R1 Nr. 5: Preis 0..100, O 110 C 115 H 120 L 80.
        // Docht r(120) = −20 bis r(80) = 20 → geschnitten Zeilen 0..=20.
        // Körper r(115) = −15 bis r(110) = −10 → ganz oberhalb, fällt weg.
        let got = rects(&[b(110.0, 120.0, 80.0, 115.0)], &view(0.0, 8.0, 8, 1.0));
        assert_eq!(got, [r(4, 0, 1, 21, Direction::Up, Part::Wick)]);
        // Kerze ganz oberhalb: nichts.
        assert!(rects(&[b(110.0, 130.0, 105.0, 120.0)], &view(0.0, 8.0, 8, 1.0)).is_empty());
        // Kerze ganz unterhalb: nichts. Preis 0 liegt bei y = 100, also schon außerhalb.
        assert!(rects(&[b(-5.0, 0.0, -9.0, -1.0)], &view(0.0, 8.0, 8, 1.0)).is_empty());
    }

    #[test]
    fn body_overlapping_the_left_and_right_edges_is_clipped() {
        // s = 8, Körper 5. first = 0,75: Mitte von Kerze 0 bei (0,5 − 0,75) · 8 = −2,
        // Körper −4..0 → Spalte 0 bleibt, Docht (Spalte −2) fehlt.
        // Kerze 1: Mitte 6, Körper 4..8 → bei Breite 8 bleiben 4..7, Docht in 6.
        let bars = [b(50.0, 60.0, 40.0, 55.0), b(50.0, 60.0, 40.0, 45.0)];
        let got = rects(&bars, &view(0.75, 8.0, 8, 1.0));
        assert_eq!(
            got,
            [
                r(0, 45, 1, 6, Direction::Up, Part::Body),
                r(6, 40, 1, 21, Direction::Down, Part::Wick),
                r(4, 50, 4, 6, Direction::Down, Part::Body),
            ]
        );
    }

    #[test]
    fn prices_outside_are_clamped_to_plot() {
        // High 150 liegt über der Fläche: Zeile auf 0 begrenzt; Low −10 auf 99.
        let got = rects(&[b(50.0, 150.0, -10.0, 60.0)], &view(0.0, 8.0, 8, 1.0));
        assert_eq!(got[0], r(4, 0, 1, 100, Direction::Up, Part::Wick));
    }

    #[test]
    fn at_most_two_rects_per_column() {
        let bars: Vec<Bar> = (0..10_000)
            .map(|i| b(50.0, 60.0, 40.0, 50.0 + f64::from(i % 7)))
            .collect();
        let v = view(0.0, 0.037, 300, 1.0);
        let got = rects(&bars, &v);
        assert!(got.len() <= 2 * 300, "{}", got.len());
    }

    /// Beweis 8 (Plan S3.2): keine verlorenen Ausreißer.
    mod beweis8 {
        use super::*;
        use crate::view::SUBPIXEL;
        use proptest::prelude::*;
        use std::collections::BTreeMap;

        /// Halbe Körperbreite nach der Planregel, unabhängig von
        /// `body_width` gerechnet: unter 4 px Abstand 1 px, sonst die größte
        /// ungerade Breite `w` mit `w ≤ 0,8 · s`, gesucht in Zweierschritten
        /// (`5 · w · SUBPIXEL ≤ 4 · spacing` exakt in ganzen Zahlen).
        fn plan_half(spacing: i64) -> i128 {
            let (sub, s) = (i128::from(SUBPIXEL), i128::from(spacing));
            if s < 4 * sub {
                return 0;
            }
            let mut w = 1;
            while 5 * (w + 2) * sub <= 4 * s {
                w += 2;
            }
            (w - 1) / 2
        }

        /// Direkte Reduktion: jede Kerze, deren Körper die Fläche schneidet,
        /// in die Spalte ihrer Mitte (`⌊Mitte / SUBPIXEL⌋`, ohne Zerlegung
        /// und ohne Suche gerechnet); je Spalte erstes Open, letztes Close,
        /// größtes High, kleinstes Low.
        fn direct(bars: &[Bar], v: &Viewport) -> Vec<Column> {
            let sub = i128::from(SUBPIXEL);
            let half = plan_half(v.spacing);
            let width = i128::from(v.plot.width);
            let mut groups: BTreeMap<i128, Vec<usize>> = BTreeMap::new();
            for i in 0..bars.len() {
                let center = i128::from(v.anchor_center)
                    + (i as i128 - i128::from(v.anchor)) * i128::from(v.spacing);
                let c = center.div_euclid(sub);
                if c + half >= 0 && c - half < width {
                    groups.entry(c).or_default().push(i);
                }
            }
            groups
                .into_iter()
                .map(|(c, idx)| {
                    let (first, last) = (idx[0], idx[idx.len() - 1]);
                    // Die Kerzen einer Spalte folgen lückenlos aufeinander.
                    assert_eq!(last - first + 1, idx.len());
                    let fold = |f: fn(f64, f64) -> f64, g: fn(&Bar) -> f64, init: f64| {
                        idx.iter().map(|&i| g(&bars[i])).fold(init, f)
                    };
                    Column {
                        x: (c + i128::from(v.plot.x0)) as i64,
                        first,
                        last,
                        open: bars[first].open,
                        high: fold(f64::max, |b| b.high, f64::NEG_INFINITY),
                        low: fold(f64::min, |b| b.low, f64::INFINITY),
                        close: bars[last].close,
                    }
                })
                .collect()
        }

        /// Codex R1: feste Fälle am Rand, beidseits des Übergangs zu 3 px
        /// Körper bei 4 px Abstand. Eine Kerze mit Mitte in Spalte −1 bzw.
        /// `Breite` liegt mit 3 px Körper noch in der Fläche, mit 1 px nicht.
        #[test]
        fn clipped_edges_follow_the_body_width() {
            let sub = SUBPIXEL;
            let bars: Vec<Bar> = (0..40)
                .map(|i| {
                    let p = 100.0 + f64::from(i);
                    Bar {
                        time: i64::from(i),
                        open: p,
                        high: p + 1.0,
                        low: p - 1.0,
                        close: p + 0.5,
                        volume: 0.0,
                    }
                })
                .collect();
            let plot = PlotRect {
                x0: 5,
                y0: 0,
                width: 20,
                height: 100,
            };
            for (spacing, body) in [(4 * sub, 3), (4 * sub - 1, 1)] {
                assert_eq!(plan_half(spacing), (body - 1) / 2);
                // Kerze 10 mittig in Spalte −1: Mitte bei −SUB/2.
                let mut v = Viewport {
                    anchor: 10,
                    anchor_center: -sub / 2,
                    spacing,
                    price_lo: 0.0,
                    price_hi: 200.0,
                    plot,
                    scale: 1.0,
                    log_scale: false,
                };
                let xs: Vec<i64> = columns(&bars, &v).iter().map(|c| c.x).collect();
                assert_eq!(
                    xs.first() == Some(&(5 - 1)),
                    body == 3,
                    "links, s = {spacing}: {xs:?}"
                );
                assert_eq!(columns(&bars, &v), direct(&bars, &v));
                // Kerze 10 mittig in Spalte 20 (eins rechts der Fläche).
                v.anchor_center = 20 * sub + sub / 2;
                let xs: Vec<i64> = columns(&bars, &v).iter().map(|c| c.x).collect();
                assert_eq!(
                    xs.last() == Some(&(5 + 20)),
                    body == 3,
                    "rechts, s = {spacing}: {xs:?}"
                );
                assert_eq!(columns(&bars, &v), direct(&bars, &v));
            }
        }

        /// Kerze um `base`; mit `spike` ein Ausreißer bis 100 nach oben und unten.
        fn bar_strategy() -> impl Strategy<Value = Bar> {
            (
                50.0f64..150.0,
                0.0f64..1.0,
                0.0f64..1.0,
                0.0f64..1.0,
                0.0f64..1.0,
                prop::bool::weighted(0.05),
            )
                .prop_map(|(base, a, c, up, down, spike)| {
                    let open = base + a * 5.0 - 2.5;
                    let close = base + c * 5.0 - 2.5;
                    let reach = if spike { 100.0 } else { 1.0 };
                    Bar {
                        time: 0,
                        open,
                        high: open.max(close) + up * reach,
                        low: open.min(close) - down * reach,
                        close,
                        volume: 0.0,
                    }
                })
        }

        proptest! {
            /// Für jede Spalte sind O H L C gleich der direkten Reduktion,
            /// mit verschobener Ansicht, abgeschnittenen Rändern und
            /// Übergängen bei s ≈ 1, 2, 4. Im Bild reicht der Docht jeder
            /// Spalte genau von der Zeile ihres Highs bis zu der ihres Lows.
            #[test]
            fn columns_equal_the_direct_reduction(
                bars in proptest::collection::vec(bar_strategy(), 1..1500),
                base in prop_oneof![Just(0.07), Just(0.5), Just(1.0), Just(2.0), Just(4.0), Just(7.3)],
                jitter in prop_oneof![Just(0.0), -0.01f64..0.01],
                first_frac in -0.1f64..1.1,
                width in 1u32..700,
                x0 in 0i32..20,
                scale in prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            ) {
                let len = bars.len();
                let first = first_frac * len as f64 - 10.0;
                let plot = PlotRect { x0, y0: 0, width, height: 300 };
                let mut v = Viewport::with_left_edge(first, base * (1.0 + jitter), 0.0, 1.0, plot, scale);
                v.fit_prices(&bars, 0.01);
                let got = columns(&bars, &v);
                let want = direct(&bars, &v);
                prop_assert_eq!(&got, &want);
                if let (Some(f), Some(l)) = (want.first(), want.last()) {
                    let drawn = &bars[f.first..=l.last];
                    let high = drawn.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
                    let low = drawn.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
                    prop_assert_eq!(got.iter().map(|c| c.high).fold(f64::NEG_INFINITY, f64::max), high);
                    prop_assert_eq!(got.iter().map(|c| c.low).fold(f64::INFINITY, f64::min), low);
                }
                let rs = rects(&bars, &v);
                for col in &got {
                    if !(0..i64::from(width)).contains(&(col.x - i64::from(x0))) {
                        continue;
                    }
                    let wick = rs
                        .iter()
                        .find(|r| r.part == Part::Wick && i64::from(r.x) == col.x)
                        .expect("Docht in jeder Spalte der Fläche");
                    // Der Preisbereich umfasst alle gezeichneten Kerzen: nichts abgeschnitten.
                    prop_assert_eq!(i64::from(wick.y), v.local_row(col.high));
                    prop_assert_eq!(i64::from(wick.y) + i64::from(wick.h) - 1, v.local_row(col.low));
                }
            }
        }
    }
}
