//! Bewegen (Plan S3.1): Verschieben und Zoomen als reine Funktion.
//!
//! Die App übersetzt die Ereignisse von winit in [`Input`] und gibt sie an
//! [`Navigator::input`]; die Antwort sagt, ob sich die Ansicht geändert hat
//! und ein neues Bild nötig ist. Vorzeichen wie bei winit: Positive Werte
//! schieben den Inhalt nach rechts bzw. nach unten.
//!
//! | Quelle | kommt an als | wirkt |
//! |---|---|---|
//! | Mausrad, beide Systeme | `Lines { y }` | Zoom um [`ZOOM_PER_LINE`] je Raste, positiv = hinein |
//! | Mausrad waagrecht (Windows) | `Lines { x }` | Verschieben um [`LINE_PX_LOGICAL`] je Zeile |
//! | Touchpad (macOS) | `Pixels { x, y }`, physische Pixel | x verschiebt um genau x px, y zoomt (Verdopplung je [`ZOOM_DOUBLING_PX_LOGICAL`]) |
//! | Pinch (macOS) | `Pinch(d)` | Zoom um `e^d` |
//! | Pinch auf dem Windows-Touchpad | Strg + `Lines { y }` mit Bruchteilen | Zoom wie das Mausrad |
//! | Ziehen mit der linken Taste | `Press`, `CursorMoved`, `Release` | Verschieben um die Mausbewegung |
//!
//! **Zoomanker** ist die Kerze unter der Maus: Sie bleibt unter der Maus,
//! und ihr Abstand zur Maus wächst mit dem Abstand je Kerze. Ohne bekannte
//! Mausposition ist der Anker die letzte Spalte der Fläche. Der ungerundete
//! Abstand bleibt zwischen zwei Eingaben erhalten; viele kleine Schritte
//! (Rad mit Bruchteilen, Pinch) wirken also wie ein großer.
//!
//! **Ziehen** geht auch über den Fensterrand hinaus und endet mit dem
//! Loslassen ([`Input::Release`]); die App meldet auch den Verlust des
//! Fokus als Loslassen. Ist beim Drücken keine Mausposition bekannt (etwa
//! nach dem Wiedereintritt auf denselben Pixel, winit meldet dann keine
//! Bewegung), legt die erste Bewegung den Ausgangspunkt fest.
//!
//! **Mausposition und Fadenkreuz** (Plan S4): Die Position folgt dem, was
//! winit 0.30.13 meldet, und das ist je Plattform anders ([`Pointer`],
//! Codex S4 R1 und R2):
//! - **Windows** ([`Pointer::Physical`]): winit merkt sich die letzte
//!   physische Position und meldet eine Bewegung nur, wenn die neue davon
//!   abweicht, auch beim Wiedereintritt und nach einem Skalierungswechsel
//!   (`event_loop.rs:1696`). Ohne Meldung steht die Maus also genau dort;
//!   der Navigator behält die Position in physischen Pixeln, auch über
//!   einen Skalierungswechsel, und nimmt sie beim Wiedereintritt wieder.
//! - **macOS** ([`Pointer::Logical`]): Jede Bewegung wird gemeldet, aus der
//!   logischen Lage gerechnet (`view.rs:1061`); ein Skalierungswechsel lässt
//!   die logische Lage stehen, die physische Position wächst mit. Der
//!   Eintritt kommt ohne Position (`view.rs:645`); bis zur nächsten
//!   Bewegung gibt es kein Fadenkreuz statt eines womöglich alten.
//!
//! Nach `CursorLeft` gibt es kein Fadenkreuz, bis die Maus zurück ist
//! (`CursorEntered` oder Bewegung ohne gedrückte Taste). Positionen, die
//! beim Ziehen von außerhalb kommen, verschieben nur (Codex S4 R3).
//!
//! Grenze: Übernimmt ein anderes Fenster die Maus, ohne dass kerzen-watch
//! den Fokus verliert, und wird die Taste dort losgelassen, meldet winit
//! nichts; das Ziehen läuft dann bis zum nächsten Klick weiter.
//!
//! **Grenzen:** Die letzte Kerze kommt höchstens bis zur Mitte der Fläche
//! nach links. Die erste kommt höchstens bis zur Mitte nach rechts; passen
//! alle Kerzen in die rechte Hälfte, höchstens so weit, dass die letzte am
//! rechten Rand steht wie in der Startansicht. Leer bleibt also höchstens
//! eine halbe Fläche, und die Startansicht liegt immer innerhalb. Der
//! Abstand je Kerze liegt zwischen „alle Kerzen passen in die Fläche“
//! (höchstens der Startabstand) und [`MAX_SPACING_LOGICAL`]; ein Zoom läuft
//! nie in die falsche Richtung.
//!
//! Nach jeder Änderung passt sich der Preisbereich den gezeichneten Kerzen
//! an. Größen- und Skalierungswechsel halten die Kerze am rechten Rand fest
//! ([`Navigator::layout`]); ändert sich die Reihe, ruft der Aufrufer
//! [`Navigator::bars_changed`].
//!
//! Ungültige Eingaben (nicht endlich) bewirken nichts; sehr große endliche
//! werden begrenzt und wirken bis zum Anschlag.
//!
//! Gerechnet wird wie in [`crate::view`] ganzzahlig in `1/SUBPIXEL` px; nur
//! die Eingabewerte selbst werden einmal gerundet.

use crate::bar::Bar;
use crate::crosshair;
use crate::view::{PlotRect, START_SPACING_LOGICAL, SUBPIXEL, Viewport, spacing_from_px};

/// Waagrechte Verschiebung je Zeile des Mausrads in logischen Pixeln.
pub const LINE_PX_LOGICAL: f64 = 40.0;

/// Zoomfaktor je Raste des Mausrads.
pub const ZOOM_PER_LINE: f64 = 1.2;

/// Senkrechte Touchpad-Strecke in logischen Pixeln, die den Abstand verdoppelt.
pub const ZOOM_DOUBLING_PX_LOGICAL: f64 = 200.0;

/// Größter Abstand je Kerze in logischen Pixeln.
pub const MAX_SPACING_LOGICAL: f64 = 64.0;

/// Bereich der Skalierung, mit dem gerechnet wird; außerhalb wird begrenzt,
/// nicht endlich oder nicht positiv gilt als 1.
pub const SCALE_RANGE: (f64, f64) = (0.125, 32.0);

/// Größter Zoom je Eingabe als natürlicher Logarithmus (e⁶⁴ ist weit
/// jenseits jeder Abstandsgrenze).
const MAX_LN_ZOOM: f64 = 64.0;

/// Eingabe, unabhängig von winit. Positionen in physischen Pixeln im Fenster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// Mausrad: Zeilen, positiv = Inhalt nach rechts bzw. unten.
    Lines {
        x: f64,
        y: f64,
    },
    /// Touchpad: physische Pixel, positiv = Inhalt nach rechts bzw. unten.
    Pixels {
        x: f64,
        y: f64,
    },
    /// Pinch: Änderung der Vergrößerung, positiv = größer.
    Pinch(f64),
    CursorMoved {
        x: f64,
        y: f64,
    },
    /// Die Maus ist wieder im Fenster, Position noch unbekannt.
    CursorEntered,
    CursorLeft,
    /// Linke Maustaste gedrückt.
    Press,
    /// Linke Maustaste losgelassen oder Fokus verloren.
    Release,
}

/// Wie das Fenstersystem die Mausposition meldet (siehe Modulkopf).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// Letzte physische Position gilt weiter, bis eine andere gemeldet
    /// wird (winit unter Windows).
    Physical,
    /// Logische Lage bleibt über einen Skalierungswechsel; der Eintritt
    /// kommt ohne Position (winit unter macOS).
    Logical,
}

/// Anker einer ununterbrochenen Folge von Zoomschritten: Lage zu Beginn,
/// damit hin und zurück genau die Ausgangsansicht ergibt (Codex S4 R3).
#[derive(Debug, Clone, Copy)]
struct ZoomAnchor {
    /// Maus in Teilpixeln.
    m: i128,
    /// Kerze im Platz unter der Maus und Abstand der Maus zu ihrer Mitte,
    /// beim Abstand `spacing`.
    k: i128,
    offset: i128,
    spacing: i64,
    /// Kerze, die das Fadenkreuz zu Beginn zeigt, und die x-Position der Maus.
    shown: Option<(usize, f64)>,
    /// Ansicht nach dem letzten Schritt; jede andere Änderung beendet die Folge.
    after: Viewport,
}

/// Lage der Ansicht vor einer Änderung der Reihe ([`Navigator::mark`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMark {
    /// Noch keine Ansicht oder keine Kerzen.
    Fresh,
    /// Die letzte Kerze war zu sehen, ihre Mitte lag bei `center` (Teilpixel).
    Follow { center: i128 },
    /// Kerze mit Zeit `time` hatte ihre Mitte bei `center`.
    Keep { time: i64, center: i128 },
}

/// Ansicht samt Maus- und Ziehzustand.
#[derive(Debug, Clone)]
pub struct Navigator {
    view: Option<Viewport>,
    /// Zuletzt gemeldete Mausposition, auch beim Ziehen außerhalb; unter
    /// Windows zugleich die Position, die winit sich merkt.
    pos: Option<(f64, f64)>,
    /// Die Maus hat das Fenster verlassen (`CursorLeft`) und ist nicht
    /// zurück. Dann gibt es kein Fadenkreuz, auch wenn beim Ziehen weitere
    /// Positionen von außerhalb kommen (Codex S4 R3).
    outside: bool,
    pointer: Pointer,
    zoom_anchor: Option<ZoomAnchor>,
    /// Linke Taste gedrückt (seit `Press`, bis `Release`).
    held: bool,
    /// Letzte x-Position beim Ziehen; `None`, solange sie unbekannt ist.
    drag: Option<f64>,
    /// Ungerundeter Abstand in Teilpixeln; gilt nur, solange er auf den
    /// gespeicherten Abstand rundet.
    exact: Option<f64>,
    min_tick: f64,
}

fn sub() -> i128 {
    i128::from(SUBPIXEL)
}

fn sub_width(plot: PlotRect) -> i128 {
    i128::from(plot.width) * sub()
}

fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if a % b != 0 && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

/// `f64` auf eine ganze Zahl gerundet und auf `±2¹⁰⁰` begrenzt, auch
/// `±∞`; NaN ergibt 0.
fn round_to_i128(x: f64) -> i128 {
    const LIMIT: f64 = 1_267_650_600_228_229_401_496_703_205_376.0; // 2¹⁰⁰
    if x.is_nan() {
        0
    } else {
        x.round().clamp(-LIMIT, LIMIT) as i128
    }
}

/// Skalierung, mit der gerechnet wird, siehe [`SCALE_RANGE`].
pub fn normalize_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(SCALE_RANGE.0, SCALE_RANGE.1)
    } else {
        1.0
    }
}

/// Abstand aus einem ungerundeten Wert in Teilpixeln, mindestens 1.
fn to_spacing(target: f64) -> i64 {
    if target >= i64::MAX as f64 {
        i64::MAX
    } else {
        (target.round() as i64).max(1)
    }
}

/// Kerze, in deren Platz der Teilpixel `m` liegt, und `m` minus ihre Mitte
/// (in `[−⌊s/2⌋, s − ⌊s/2⌋)`).
fn slot_at(v: &Viewport, m: i128) -> (i128, i128) {
    let s = i128::from(v.spacing);
    let k = i128::from(v.anchor) + floor_div(m - i128::from(v.anchor_center) + s / 2, s);
    (k, m - center_of(v, k))
}

/// Abstand zur Mitte bei Abstand `s`, umgerechnet auf `s2` und im Platz
/// der Kerze gehalten.
fn scale_offset(offset: i128, s: i64, s2: i64) -> i128 {
    let (s, s2) = (i128::from(s), i128::from(s2));
    let h2 = s2 / 2;
    floor_div(offset * s2, s).clamp(-h2, s2 - h2 - 1)
}

/// Mitte von Kerze `index` in Teilpixeln ab dem linken Rand der Fläche.
fn center_of(v: &Viewport, index: i128) -> i128 {
    let d = index - i128::from(v.anchor);
    i128::from(v.anchor_center) + d.saturating_mul(i128::from(v.spacing))
}

/// Mitten der ersten und der letzten Kerze.
fn ends(v: &Viewport, len: usize) -> (i128, i128) {
    (center_of(v, 0), center_of(v, len as i128 - 1))
}

/// Legt die Ansicht so fest, dass Kerze `anchor` ihre Mitte bei `center`
/// hat. Gespeichert wird kanonisch: Anker ist die erste Kerze, deren Mitte
/// nicht links der Fläche liegt, ihre Mitte liegt in `[0, spacing)`.
fn place(v: &mut Viewport, anchor: i128, center: i128) {
    let s = i128::from(v.spacing);
    let d = -floor_div(center, s);
    let c = center + d * s;
    // Die Grenzen halten den Anker nahe an der Reihe; die Begrenzung auf
    // i64 ist nur ein Netz.
    v.anchor = (anchor + d).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    v.anchor_center = c as i64;
}

/// Mitte der letzten Kerze in der Startlage beim Abstand `s`, wie in
/// [`Viewport::start`]: eine einzelne Kerze und eine Fläche schmaler als
/// ein Platz mittig, sonst mittig im letzten Platz.
fn start_last(width: i128, s: i128, len: usize) -> i128 {
    if len <= 1 || width < s {
        width / 2
    } else {
        width - s / 2
    }
}

/// Grenzen für die Mitten `(höchstens erste, mindestens letzte)`: die
/// letzte nicht links der Mitte, die erste nicht rechts von
/// `max(Mitte, Startlage)` beim aktuellen Abstand.
pub fn bounds(v: &Viewport, len: usize) -> (i128, i128) {
    let s = i128::from(v.spacing);
    let width = sub_width(v.plot);
    let mid = width / 2;
    let start_first = start_last(width, s, len) - (len as i128 - 1).saturating_mul(s);
    (mid.max(start_first), mid)
}

/// Kleinste Verschiebung in die [`bounds`]. Beides geht zugleich: Rückt die
/// erste Kerze an ihre Grenze (≥ Mitte), liegt die letzte rechts von ihr,
/// also rechts der Mitte; rückt die letzte auf die Mitte, liegt die erste
/// links davon.
fn keep_inside(v: &mut Viewport, len: usize) {
    let (first, last) = ends(v, len);
    let (max_first, min_last) = bounds(v, len);
    let shift = if first > max_first {
        max_first - first
    } else if last < min_last {
        min_last - last
    } else {
        0
    };
    if shift != 0 {
        let anchor = i128::from(v.anchor);
        let center = i128::from(v.anchor_center) + shift;
        place(v, anchor, center);
    }
}

/// Erlaubter Abstand `[min, max]` in Teilpixeln.
pub fn spacing_limits(plot: PlotRect, scale: f64, len: usize) -> (i64, i64) {
    let scale = normalize_scale(scale);
    let start = spacing_from_px(START_SPACING_LOGICAL * scale);
    let max = spacing_from_px(MAX_SPACING_LOGICAL * scale);
    let fit = if len == 0 {
        start
    } else {
        // len · s ≤ Breite: alle Kerzen passen.
        let f = sub_width(plot) / len as i128;
        f.clamp(1, i128::from(i64::MAX)) as i64
    };
    let min = fit.min(start).max(1);
    (min, max.max(min))
}

impl Navigator {
    /// Navigator mit [`Pointer::Logical`].
    pub fn new(min_tick: f64) -> Navigator {
        Navigator::with_pointer(min_tick, Pointer::Logical)
    }

    pub fn with_pointer(min_tick: f64, pointer: Pointer) -> Navigator {
        Navigator {
            view: None,
            pos: None,
            outside: false,
            zoom_anchor: None,
            pointer,
            held: false,
            drag: None,
            exact: None,
            min_tick,
        }
    }

    /// Aktuelle Ansicht, sobald [`Self::layout`] einmal lief.
    pub fn view(&self) -> Option<&Viewport> {
        self.view.as_ref()
    }

    /// Letzte bekannte Mausposition in physischen Pixeln im Fenster.
    pub fn cursor(&self) -> Option<(f64, f64)> {
        if self.outside { None } else { self.pos }
    }

    /// Ansicht für diese Fläche und Skalierung. Beim ersten Aufruf die
    /// Startansicht; danach bleibt die Kerze am rechten Rand stehen, und der
    /// Abstand wächst mit der Skalierung, in den Grenzen der neuen Fläche.
    /// Der Preisbereich passt sich an. Die Skalierung wird mit
    /// [`normalize_scale`] begrenzt.
    pub fn layout(&mut self, bars: &[Bar], plot: PlotRect, scale: f64) -> Viewport {
        let scale = normalize_scale(scale);
        let next = match self.view {
            None => self.start_view(bars, plot, scale),
            Some(v) if v.plot == plot && v.scale == scale => return v,
            Some(v) => {
                if v.scale != scale && self.pointer == Pointer::Logical {
                    // Die Maus bleibt an ihrer logischen Stelle.
                    let r = scale / v.scale;
                    let grow = |(x, y): (f64, f64)| (x * r, y * r);
                    self.pos = self.pos.map(grow);
                    self.drag = self.drag.map(|d| d * r);
                }
                self.refit(bars, &v, plot, scale)
            }
        };
        self.view = Some(next);
        next
    }

    /// Die Reihe hat sich geändert (Kerzen dazu, weg oder mit neuen
    /// Preisen): Abstand in die Grenzen der neuen Länge, Lage in die
    /// Grenzen, Preisbereich neu. Ohne diesen Aufruf hielte [`Self::layout`]
    /// bei gleicher Fläche die alte Ansicht.
    pub fn bars_changed(&mut self, bars: &[Bar]) {
        if let Some(v) = self.view {
            let next = self.refit(bars, &v, v.plot, v.scale);
            self.view = Some(next);
        }
    }

    /// Tick des Instruments; live erst nach dem Auflösen bekannt. Der
    /// Preisbereich wird danach neu angepasst.
    pub fn set_min_tick(&mut self, bars: &[Bar], min_tick: f64) {
        self.min_tick = min_tick;
        self.bars_changed(bars);
    }

    /// Merkt sich vor einer Änderung der Reihe durch Live-Daten, wo die
    /// Ansicht steht (Plan S5.2). Danach [`Self::restore`] mit der neuen
    /// Reihe.
    pub fn mark(&self, bars: &[Bar]) -> ViewMark {
        let Some(v) = self.view.as_ref().filter(|_| !bars.is_empty()) else {
            return ViewMark::Fresh;
        };
        let last = bars.len() - 1;
        let last_center = center_of(v, last as i128);
        // Folgen, solange die letzte Kerze irgendetwas zeichnet, auch wenn
        // ihre Mitte schon rechts außerhalb liegt (Codex S5 R1).
        if v.drawn_range(bars.len()).contains(&last) {
            return ViewMark::Follow {
                center: last_center,
            };
        }
        let at = (i128::from(v.anchor)).clamp(0, last as i128) as usize;
        ViewMark::Keep {
            time: bars[at].time,
            center: center_of(v, at as i128),
        }
    }

    /// Ansicht nach einer Änderung der Reihe durch Live-Daten:
    /// - **Follow** (die letzte Kerze war zu sehen): Die neue letzte Kerze
    ///   steht, wo die alte stand; neue Kerzen schieben die Ansicht also
    ///   weiter.
    /// - **Keep**: Die Kerze mit der gemerkten Zeit (oder die erste danach)
    ///   bleibt an ihrer Stelle, auch wenn davor Kerzen dazukamen.
    /// - **Fresh** (vorher keine Kerzen): Startansicht.
    ///
    /// Danach wie [`Self::bars_changed`]: Abstand und Lage in die Grenzen,
    /// Preisbereich neu.
    pub fn restore(&mut self, bars: &[Bar], mark: ViewMark) {
        let Some(mut v) = self.view else { return };
        if bars.is_empty() {
            self.bars_changed(bars);
            return;
        }
        match mark {
            ViewMark::Fresh => {
                self.view = Some(self.start_view(bars, v.plot, v.scale));
                self.exact = None;
                return;
            }
            ViewMark::Follow { center } => place(&mut v, bars.len() as i128 - 1, center),
            ViewMark::Keep { time, center } => {
                let at = bars.partition_point(|b| b.time < time);
                place(&mut v, at as i128, center);
            }
        }
        let next = self.refit(bars, &v, v.plot, v.scale);
        self.view = Some(next);
    }

    /// Startansicht für diese Fläche, kanonisch gespeichert und in den Grenzen.
    fn start_view(&self, bars: &[Bar], plot: PlotRect, scale: f64) -> Viewport {
        let mut v = Viewport::start(bars, plot, scale, self.min_tick);
        let (anchor, center) = (i128::from(v.anchor), i128::from(v.anchor_center));
        place(&mut v, anchor, center);
        if !bars.is_empty() {
            // Für s ≤ Breite liegt die Startansicht schon innerhalb.
            keep_inside(&mut v, bars.len());
            v.fit_prices(bars, self.min_tick);
        }
        v
    }

    /// [`relayout`], dann in die Grenzen und Preisbereich neu. Der
    /// ungerundete Abstand bleibt nur bei gleicher Skalierung und wird in
    /// die neuen Grenzen gelegt; rundet er dann nicht mehr auf den Abstand,
    /// verfällt er.
    fn refit(&mut self, bars: &[Bar], v: &Viewport, plot: PlotRect, scale: f64) -> Viewport {
        let mut n = relayout(v, plot, scale, bars.len());
        let (lo, hi) = spacing_limits(n.plot, n.scale, bars.len());
        self.exact = self
            .exact
            .filter(|_| n.scale == v.scale)
            .map(|e| e.clamp(lo as f64, hi as f64))
            .filter(|&e| to_spacing(e) == n.spacing);
        if !bars.is_empty() {
            keep_inside(&mut n, bars.len());
        }
        n.fit_prices(bars, self.min_tick);
        n
    }

    /// Wendet eine Eingabe an; `true`, wenn sich die Ansicht geändert hat.
    pub fn input(&mut self, bars: &[Bar], input: Input) -> bool {
        let scale = normalize_scale(self.view.map_or(1.0, |v| v.scale));
        // Nicht endliche Eingaben bewirken nichts; endliche Ergebnisse, die
        // erst durch die Umrechnung unendlich werden, begrenzen `pan` und `zoom`.
        let ok = |a: f64| a.is_finite();
        match input {
            Input::Lines { x, y } => {
                let panned = ok(x) && self.pan(bars, x * LINE_PX_LOGICAL * scale);
                let zoomed = ok(y) && self.zoom(bars, y * ZOOM_PER_LINE.ln());
                panned || zoomed
            }
            Input::Pixels { x, y } => {
                let panned = ok(x) && self.pan(bars, x);
                let per = ZOOM_DOUBLING_PX_LOGICAL * scale;
                let zoomed = ok(y) && self.zoom(bars, y / per * std::f64::consts::LN_2);
                panned || zoomed
            }
            Input::Pinch(d) => ok(d) && self.zoom(bars, d),
            Input::CursorMoved { x, y } => {
                if !(ok(x) && ok(y)) {
                    return false;
                }
                self.pos = Some((x, y));
                if !self.held {
                    // Ohne gedrückte Taste meldet winit nur Bewegung im Fenster.
                    self.outside = false;
                    return false;
                }
                match self.drag.replace(x) {
                    Some(last) => self.pan(bars, x - last),
                    // Erste bekannte Position beim Ziehen: Ausgangspunkt.
                    None => false,
                }
            }
            Input::CursorEntered => {
                self.outside = false;
                // macOS: Der Eintritt kommt ohne Position; erst die nächste
                // Bewegung zeigt, wo die Maus ist. Windows: Die gemerkte
                // Position gilt, bis winit eine andere meldet.
                if self.pointer == Pointer::Logical {
                    self.pos = None;
                }
                false
            }
            Input::CursorLeft => {
                self.outside = true;
                false
            }
            Input::Press => {
                self.held = true;
                self.drag = self.cursor().map(|(x, _)| x);
                false
            }
            Input::Release => {
                self.held = false;
                self.drag = None;
                false
            }
        }
    }

    /// `true`, wenn die Ansicht höchstens eine Bildbreite vom Anfang der
    /// Reihe entfernt ist: Zeit, ältere Kerzen nachzuladen, bevor der
    /// Anfang ins Bild kommt (Funktion „Schneller“).
    pub fn near_start(&self, bars: &[Bar]) -> bool {
        let Some(v) = self.active(bars) else {
            return false;
        };
        let drawn = v.drawn_range(bars.len());
        drawn.start <= drawn.len().max(1)
    }

    /// Ansicht, auf die eine Eingabe wirken kann (als Kopie).
    fn active(&self, bars: &[Bar]) -> Option<Viewport> {
        self.view
            .filter(|v| !bars.is_empty() && v.plot.is_drawable())
    }

    /// Verschiebt den Inhalt um `dx` physische Pixel nach rechts; `±∞`
    /// verschiebt bis zum Anschlag.
    fn pan(&mut self, bars: &[Bar], dx: f64) -> bool {
        let Some(mut v) = self.active(bars) else {
            return false;
        };
        let shift = round_to_i128(dx * SUBPIXEL as f64);
        if shift == 0 {
            return false;
        }
        let before = ends(&v, bars.len());
        let (anchor, center) = (i128::from(v.anchor), i128::from(v.anchor_center));
        place(&mut v, anchor, center + shift);
        keep_inside(&mut v, bars.len());
        let changed = ends(&v, bars.len()) != before;
        if changed {
            v.fit_prices(bars, self.min_tick);
            self.view = Some(v);
        }
        changed
    }

    /// Zoomt um den Faktor `e^ln_factor` (> 0 hinein) um die Kerze unter
    /// der Maus. `ln_factor` ist endlich und wird auf `±MAX_LN_ZOOM` begrenzt.
    fn zoom(&mut self, bars: &[Bar], ln_factor: f64) -> bool {
        let Some(mut v) = self.active(bars) else {
            return false;
        };
        if ln_factor == 0.0 || ln_factor.is_nan() {
            return false;
        }
        let ln = ln_factor.clamp(-MAX_LN_ZOOM, MAX_LN_ZOOM);
        let old = v.spacing;
        let (lo, hi) = spacing_limits(v.plot, v.scale, bars.len());
        // Weiter mit dem ungerundeten Abstand der letzten Eingaben, wenn er
        // noch zur Ansicht passt.
        let base = match self.exact {
            Some(e) if to_spacing(e) == old => e,
            _ => old as f64,
        };
        // Nie in die falsche Richtung; am Anschlag verfällt der Rest.
        let target = base * ln.exp();
        let target = if ln > 0.0 {
            target.min(hi.max(old) as f64)
        } else {
            target.max(lo.min(old) as f64)
        };
        self.exact = Some(target);
        let new = to_spacing(target);
        if new == old {
            return false;
        }
        let width = sub_width(v.plot);
        let cursor = self.cursor();
        // Maus in Teilpixeln, auf die Fläche begrenzt; ohne Maus die letzte Spalte.
        let m = match cursor {
            Some((x, _)) => round_to_i128((x - f64::from(v.plot.x0)) * SUBPIXEL as f64),
            None => width - 1,
        }
        .clamp(0, width - 1);
        // Lage zu Beginn der Folge: Kerze k im Platz unter der Maus, ihr
        // Abstand zur Maus, und die eine Kerze, die das Fadenkreuz zeigt
        // ([`crosshair::hit_range`]). Die Folge gilt, solange nur gezoomt
        // wird und die Maus stillsteht.
        let anchor = match self.zoom_anchor {
            Some(a) if a.after == v && a.m == m => a,
            _ => {
                let (k, offset) = slot_at(&v, m);
                ZoomAnchor {
                    m,
                    k,
                    offset,
                    spacing: old,
                    shown: cursor.and_then(|(x, _)| {
                        let (i, j) = crosshair::hit_range(bars, &v, x)?;
                        (i == j).then_some((i, x))
                    }),
                    after: v,
                }
            }
        };
        // Der Abstand der Maus zur Mitte von k wächst mit dem Abstand je
        // Kerze, gerechnet vom Beginn der Folge, und bleibt in ihrem Platz.
        let offset2 = scale_offset(anchor.offset, anchor.spacing, new);
        v.spacing = new;
        place(&mut v, anchor.k, m - offset2);
        // Zeigte das Fadenkreuz danach eine andere Kerze, rückt die Ansicht
        // um so wenige ganze Pixel, dass die gezeigte Kerze die Spalte der
        // Maus bedeckt (Codex S4 R2). Unter einem Pixel je Kerze ist der
        // Körper eine Spalte breit; die Mitte kommt dann in diese Spalte.
        // Der Anker bleibt; zurück beim Ausgangsabstand gilt die Ausgangslage.
        if let Some((i, x)) = anchor.shown
            && !crosshair::hit_range(bars, &v, x).is_some_and(|(a, z)| a <= i && i <= z)
        {
            let px = x.floor() as i128 - i128::from(v.plot.x0);
            let c = v.local_column(i);
            let half = v.body_half();
            let shift = c.clamp(px - half, px + half) - c;
            let center = center_of(&v, i as i128) + shift * sub();
            place(&mut v, i as i128, center);
        }
        let free = v;
        keep_inside(&mut v, bars.len());
        v.fit_prices(bars, self.min_tick);
        // Hat eine Grenze geschoben, beginnt der nächste Schritt neu.
        self.zoom_anchor = (ends(&free, bars.len()) == ends(&v, bars.len()))
            .then_some(ZoomAnchor { after: v, ..anchor });
        self.view = Some(v);
        true
    }
}

/// Neue Fläche oder Skalierung: Die Kerze am rechten Rand bleibt dort, ihr
/// Abstand zum Rand wächst mit dem Abstand je Kerze. Der Abstand wächst mit
/// dem Verhältnis der Skalierungen und bleibt in den Grenzen der neuen
/// Fläche. Beide Skalierungen sind schon begrenzt ([`normalize_scale`]).
fn relayout(v: &Viewport, plot: PlotRect, scale: f64, len: usize) -> Viewport {
    let ratio = scale / normalize_scale(v.scale);
    let (lo, hi) = spacing_limits(plot, scale, len);
    let spacing = if ratio == 1.0 {
        v.spacing
    } else {
        spacing_from_px(v.spacing_px() * ratio)
    };
    let mut n = *v;
    n.plot = plot;
    n.scale = scale;
    n.spacing = spacing.clamp(lo, hi);
    // Letzter Teilpixel der alten Fläche und die Kerze in seinem Platz.
    let (k, offset) = slot_at(v, sub_width(v.plot) - 1);
    let offset2 = scale_offset(offset, v.spacing, n.spacing);
    place(&mut n, k, sub_width(plot) - 1 - offset2);
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SUB: i128 = SUBPIXEL as i128;

    fn plot(w: u32, h: u32) -> PlotRect {
        PlotRect {
            x0: 0,
            y0: 0,
            width: w,
            height: h,
        }
    }

    /// `n` Kerzen um 100, jede zehnte mit einem Ausreißer nach oben.
    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let base = 100.0 + (i % 7) as f64;
                Bar {
                    time: i as i64 * 60,
                    open: base,
                    high: base + if i % 10 == 0 { 20.0 } else { 1.0 },
                    low: base - 1.0,
                    close: base + 0.5,
                }
            })
            .collect()
    }

    fn nav(bars: &[Bar], w: u32, scale: f64) -> (Navigator, Viewport) {
        let mut n = Navigator::new(0.01);
        let v = n.layout(bars, plot(w, 600), scale);
        (n, v)
    }

    /// Kerze unter der Teilpixelposition `m` und ihr Abstand zur Mitte.
    fn under(v: &Viewport, m: i128) -> (i128, i128) {
        let s = i128::from(v.spacing);
        let k = i128::from(v.anchor) + floor_div(m - i128::from(v.anchor_center) + s / 2, s);
        (k, m - center_of(v, k))
    }

    /// Kerzen mit Zeiten `t·60` für jedes `t` in `ts`, Preise wie [`bars`].
    fn bars_at(ts: impl IntoIterator<Item = i64>) -> Vec<Bar> {
        let all = bars(2000);
        ts.into_iter()
            .map(|t| Bar {
                time: t * 60,
                ..all[t as usize]
            })
            .collect()
    }

    #[test]
    fn older_bars_are_wanted_one_screen_before_the_start() {
        let b = bars(1000);
        let (mut n, v) = nav(&b, 1200, 1.0);
        let shown = v.drawn_range(b.len()).len();
        assert!(shown > 10 && shown < 500, "{shown}");
        assert!(!n.near_start(&b), "Start rechts am Ende");
        assert!(!n.near_start(&[]));
        // Nach links verschieben, bis der Anfang eine Bildbreite entfernt ist.
        let mut steps = 0;
        while !n.near_start(&b) {
            assert!(n.input(&b, Input::Pixels { x: 100.0, y: 0.0 }));
            steps += 1;
        }
        let v = *n.view().unwrap();
        let first = v.drawn_range(b.len()).start;
        assert!(first > 0 && first <= shown, "{first} {shown} nach {steps}");
        // Ältere Kerzen davor: die Ansicht bleibt bei denselben Kerzen und
        // ist nicht mehr nah am Anfang.
        let older = bars_at(0..2000);
        let shifted: Vec<Bar> = older
            .iter()
            .map(|x| Bar {
                time: x.time - 1000 * 60,
                ..*x
            })
            .collect();
        let mark = n.mark(&b);
        n.restore(&shifted, mark);
        assert_eq!(
            n.view().unwrap().drawn_range(shifted.len()).start,
            first + 1000
        );
        assert!(!n.near_start(&shifted));
    }

    #[test]
    fn a_view_at_the_right_edge_follows_new_bars() {
        let b = bars(1000);
        let (mut n, v) = nav(&b, 1200, 1.5);
        let last_col = v.column_of(999);
        let mark = n.mark(&b);
        assert!(matches!(mark, ViewMark::Follow { .. }));
        let b2 = bars(1001);
        n.restore(&b2, mark);
        let v2 = *n.view().unwrap();
        // Die neue Kerze steht, wo die alte letzte stand; alles rückt um einen Platz.
        assert_eq!(v2.column_of(1000), last_col);
        assert_eq!(v2.column_of(999), v.column_of(998));
        assert_eq!(v2.spacing, v.spacing);
        // Ein Update der letzten Kerze (gleiche Länge) bewegt nichts.
        let mark = n.mark(&b2);
        n.restore(&b2, mark);
        assert_eq!(n.view().unwrap().column_of(1000), last_col);
    }

    #[test]
    fn a_partly_visible_last_bar_still_follows() {
        let b = bars(1000);
        let (mut n, v) = nav(&b, 1200, 1.5);
        assert!(v.body_half() >= 1, "Körper zu schmal für den Test");
        let width = i128::from(v.plot.width);
        // Schrittweise nach links schieben, bis die Mitte der letzten Kerze
        // rechts außerhalb liegt.
        let mut seen = false;
        for _ in 0..200 {
            assert!(n.input(&b, Input::Pixels { x: 1.0, y: 0.0 }));
            let v = *n.view().unwrap();
            if v.local_column(999) < width {
                continue;
            }
            if v.drawn_range(b.len()).contains(&999) {
                seen = true;
                assert!(matches!(n.mark(&b), ViewMark::Follow { .. }));
            } else {
                assert!(matches!(n.mark(&b), ViewMark::Keep { .. }));
                break;
            }
        }
        assert!(seen, "kein Zustand mit halb sichtbarer letzter Kerze");
    }

    #[test]
    fn a_view_moved_away_keeps_its_bars_when_bars_arrive() {
        let b = bars_at(100..1000);
        let (mut n, _) = nav(&b, 1200, 1.5);
        // Inhalt um 900 px nach rechts: die letzte Kerze ist nicht mehr zu sehen.
        assert!(n.input(&b, Input::Pixels { x: 900.0, y: 0.0 }));
        let v = *n.view().unwrap();
        assert!(v.column_of(b.len() - 1) >= 1200);
        let shown = v.drawn_range(b.len());
        let k = shown.start + 10;
        let (time, col) = (b[k].time, v.column_of(k));
        let mark = n.mark(&b);
        assert!(matches!(mark, ViewMark::Keep { .. }));

        // Eine neue Kerze am Ende und 100 ältere vorn (Snapshot nach Neustart).
        let b2 = bars_at(0..1001);
        n.restore(&b2, mark);
        let v2 = *n.view().unwrap();
        let k2 = b2.partition_point(|x| x.time < time);
        assert_eq!(k2, k + 100);
        assert_eq!(v2.column_of(k2), col);
        assert_eq!(v2.spacing, v.spacing);
    }

    #[test]
    fn the_first_bars_get_the_start_view() {
        let mut n = Navigator::new(0.01);
        n.layout(&[], plot(1200, 600), 1.5);
        let mark = n.mark(&[]);
        assert_eq!(mark, ViewMark::Fresh);
        let b = bars(1000);
        n.restore(&b, mark);
        let (_, start) = nav(&b, 1200, 1.5);
        assert_eq!(*n.view().unwrap(), start);
    }

    #[test]
    fn start_view_is_kept_and_stored_canonically() {
        let b = bars(1000);
        let (_, v) = nav(&b, 1200, 1.5);
        // Startabstand 8 · 1,5 = 12 px, letzte Kerze mittig im letzten Platz.
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(center_of(&v, 999), 1194 * SUB);
        assert!((0..i128::from(v.spacing)).contains(&i128::from(v.anchor_center)));
        let s = Viewport::start(&b, plot(1200, 600), 1.5, 0.01);
        assert_eq!(v.column_of(500), s.column_of(500));
        assert_eq!((v.price_lo, v.price_hi), (s.price_lo, s.price_hi));
    }

    /// Windows bei 150 %: Mausrad senkrecht zoomt um die Kerze unter der
    /// Maus, waagrecht verschiebt es um 40 logische = 60 physische Pixel;
    /// Pinch auf dem Touchpad kommt als Strg + Mausrad mit Bruchteilen.
    #[test]
    fn windows_sequence_at_1_5() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 1.5);
        assert!(!n.input(&b, Input::CursorMoved { x: 600.0, y: 300.0 }));
        let (k0, o0) = under(&v0, 600 * SUB);

        assert!(n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        let v1 = *n.view().unwrap();
        // 12 px · 1,2 = 14,4 px
        assert_eq!(v1.spacing, (14.4 * SUBPIXEL as f64).round() as i64);
        let (k1, o1) = under(&v1, 600 * SUB);
        assert_eq!(k1, k0);
        assert_eq!(
            o1,
            floor_div(o0 * i128::from(v1.spacing), i128::from(v0.spacing))
        );

        let first = center_of(&v1, 0);
        assert!(n.input(&b, Input::Lines { x: 1.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 60 * SUB);
        assert!(n.input(&b, Input::Lines { x: -1.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first);

        // Touchpad-Pinch: viermal ein Viertel Raste = eine Raste, bis auf Rundung.
        for _ in 0..4 {
            assert!(n.input(&b, Input::Lines { x: 0.0, y: 0.25 }));
        }
        let v2 = *n.view().unwrap();
        let expected = v1.spacing as f64 * 1.2;
        assert!(
            (v2.spacing as f64 - expected).abs() <= 4.0,
            "{}",
            v2.spacing
        );
        assert_eq!(under(&v2, 600 * SUB).0, k0);
    }

    /// macOS bei 2,0: Touchpad waagrecht verschiebt um genau die
    /// physischen Pixel, senkrecht verdoppeln 400 physische (200 logische)
    /// Pixel den Abstand; Pinch zoomt um e^d.
    #[test]
    fn macos_sequence_at_2() {
        let b = bars(2000);
        let (mut n, v0) = nav(&b, 2400, 2.0);
        n.input(
            &b,
            Input::CursorMoved {
                x: 1000.0,
                y: 500.0,
            },
        );
        let first = center_of(&v0, 0);
        assert!(n.input(&b, Input::Pixels { x: 10.0, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 10 * SUB);
        assert!(n.input(&b, Input::Pixels { x: -2.5, y: 0.0 }));
        assert_eq!(
            center_of(n.view().unwrap(), 0),
            first + 10 * SUB - 5 * SUB / 2
        );

        let v1 = *n.view().unwrap();
        let (k, _) = under(&v1, 1000 * SUB);
        assert!(n.input(&b, Input::Pixels { x: 0.0, y: 400.0 }));
        let v2 = *n.view().unwrap();
        assert_eq!(v2.spacing, 2 * v1.spacing);
        assert_eq!(under(&v2, 1000 * SUB).0, k);

        assert!(n.input(&b, Input::Pinch(-0.1)));
        let v3 = *n.view().unwrap();
        let expected = (v2.spacing as f64 * (-0.1f64).exp()).round() as i64;
        assert_eq!(v3.spacing, expected);
        assert_eq!(under(&v3, 1000 * SUB).0, k);
    }

    #[test]
    fn dragging_pans_by_the_mouse_movement() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        // Drücken ohne bekannte Maus zieht nicht.
        assert!(!n.input(&b, Input::Press));
        assert!(!n.input(&b, Input::CursorMoved { x: 100.0, y: 50.0 }));
        assert!(!n.input(&b, Input::Release));
        assert!(!n.input(&b, Input::Press));
        assert!(n.input(&b, Input::CursorMoved { x: 130.0, y: 80.0 }));
        assert!(n.input(&b, Input::CursorMoved { x: 125.5, y: 80.0 }));
        let first = center_of(&v0, 0);
        assert_eq!(center_of(n.view().unwrap(), 0), first + 25 * SUB + SUB / 2);
        assert!(!n.input(&b, Input::Release));
        assert!(!n.input(&b, Input::CursorMoved { x: 300.0, y: 80.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), first + 25 * SUB + SUB / 2);
    }

    #[test]
    fn panning_stops_at_the_middle() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        let mid = 600 * SUB;
        // Inhalt weit nach rechts: die erste Kerze bleibt in der Mitte stehen.
        assert!(n.input(&b, Input::Pixels { x: 1e12, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), mid);
        assert!(!n.input(&b, Input::Pixels { x: 5.0, y: 0.0 }));
        // weit nach links: die letzte Kerze bleibt in der Mitte stehen.
        assert!(n.input(&b, Input::Pixels { x: -1e300, y: 0.0 }));
        assert_eq!(center_of(n.view().unwrap(), 999), mid);
        assert!(!n.input(&b, Input::Lines { x: -3.0, y: 0.0 }));
        // nicht endliche Werte ändern nichts
        assert!(!n.input(
            &b,
            Input::Pixels {
                x: f64::NAN,
                y: f64::NAN
            }
        ));
        assert!(!n.input(&b, Input::Pinch(f64::INFINITY)));
    }

    #[test]
    fn zoom_stops_at_the_limits() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        for _ in 0..100 {
            n.input(&b, Input::Lines { x: 0.0, y: 3.0 });
        }
        assert_eq!(n.view().unwrap().spacing, 128 * SUBPIXEL);
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        for _ in 0..100 {
            n.input(&b, Input::Lines { x: 0.0, y: -3.0 });
        }
        // 1000 Kerzen auf 1200 px: alle passen ab 1,2 px je Kerze.
        let v = *n.view().unwrap();
        assert_eq!(i128::from(v.spacing), 1200 * SUB / 1000);
        assert!(!n.input(&b, Input::Pinch(-1.0)));
        // Dann passen alle Kerzen in die Fläche, bis auf die Lage der
        // ersten: Anker war die letzte Spalte.
        assert!(v.drawn_range(b.len()).len() >= 999);
    }

    #[test]
    fn few_bars_keep_the_start_view_and_move_only_back() {
        let b = bars(10);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        // Startansicht: rechts ausgerichtet, die erste Kerze weit rechts der Mitte.
        let (first, last) = ends(&v0, 10);
        assert!(first > 600 * SUB);
        assert_eq!(last, 1200 * SUB - 8 * SUB);
        // Weiter nach rechts geht nicht; nach links und wieder zurück.
        assert!(!n.input(&b, Input::Pixels { x: 50.0, y: 0.0 }));
        assert!(n.input(&b, Input::Pixels { x: -50.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).0, first - 50 * SUB);
        assert!(n.input(&b, Input::Pixels { x: 80.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).0, first);
        // Nach links höchstens, bis die letzte Kerze in der Mitte steht.
        assert!(n.input(&b, Input::Pixels { x: -5000.0, y: 0.0 }));
        assert_eq!(ends(n.view().unwrap(), 10).1, 600 * SUB);
        // Herauszoomen ist nur bis zum Startabstand möglich.
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: -1.0 }));
    }

    #[test]
    fn empty_series_or_plot_ignore_input() {
        let (mut n, _) = nav(&[], 1200, 2.0);
        assert!(!n.input(&[], Input::Lines { x: 1.0, y: 1.0 }));
        let b = bars(10);
        let mut n = Navigator::new(0.01);
        // vor dem ersten Layout
        assert!(!n.input(&b, Input::Pixels { x: 1.0, y: 1.0 }));
        n.layout(&b, plot(0, 0), 2.0);
        assert!(!n.input(&b, Input::Pixels { x: 1.0, y: 1.0 }));
    }

    #[test]
    fn resize_keeps_the_right_edge() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        let v1 = n.layout(&b, plot(800, 600), 2.0);
        assert_eq!(v1.spacing, v0.spacing);
        assert_eq!(center_of(&v1, 999), 800 * SUB - 8 * SUB);
        // gleiche Fläche: unverändert
        assert_eq!(n.layout(&b, plot(800, 600), 2.0), v1);
    }

    #[test]
    fn scale_change_scales_spacing_and_keeps_the_right_edge() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 2400, 2.0);
        n.input(&b, Input::Pixels { x: -160.0, y: 0.0 });
        // letzte Kerze 160 px + halber Platz vor dem rechten Rand
        assert_eq!(center_of(n.view().unwrap(), 999), (2400 - 8 - 160) * SUB);
        let v = n.layout(&b, plot(1800, 600), 1.5);
        assert_eq!(v.spacing, 12 * SUBPIXEL);
        assert_eq!(center_of(&v, 999), (1800 - 6 - 120) * SUB);
    }

    /// Codex R1: Breiter werden hebt den kleinsten Abstand; der bleibt
    /// eingehalten, auch beim weiteren Herauszoomen.
    #[test]
    fn widening_raises_the_spacing_to_the_new_minimum() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 400, 1.0);
        for _ in 0..40 {
            n.input(&b, Input::Lines { x: 0.0, y: -3.0 });
        }
        assert_eq!(i128::from(n.view().unwrap().spacing), 400 * SUB / 1000);
        let right = slot_at(n.view().unwrap(), 400 * SUB - 1).0;
        let v = n.layout(&b, plot(1200, 600), 1.0);
        let (lo, _) = spacing_limits(v.plot, 1.0, 1000);
        assert_eq!(i128::from(lo), 1200 * SUB / 1000);
        assert_eq!(v.spacing, lo);
        assert_eq!(slot_at(&v, 1200 * SUB - 1).0, right);
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: -1.0 }));
        assert_eq!(n.view().unwrap().spacing, lo);
    }

    /// Codex R1: Beim Wechsel der Skalierung bleibt genau die Kerze am
    /// rechten Rand, auch ganz herausgezoomt mit 100 000 Kerzen.
    #[test]
    fn scale_change_keeps_the_bar_at_the_right_edge() {
        let b = bars(100_000);
        let (mut n, _) = nav(&b, 2880, 2.0);
        for _ in 0..60 {
            n.input(&b, Input::Lines { x: 0.0, y: -3.0 });
        }
        let v0 = *n.view().unwrap();
        assert_eq!(v0.spacing, spacing_limits(v0.plot, 2.0, 100_000).0);
        assert_eq!(slot_at(&v0, 2880 * SUB - 1).0, 99_999);
        let v1 = n.layout(&b, plot(2160, 600), 1.5);
        assert_eq!(slot_at(&v1, 2160 * SUB - 1).0, 99_999);
        let v2 = n.layout(&b, plot(2880, 600), 2.0);
        assert_eq!(slot_at(&v2, 2880 * SUB - 1).0, 99_999);
    }

    /// Codex S4 R1: Nach einem Wechsel der Skalierung steht die Maus an
    /// derselben logischen Stelle, auch beim Ziehen und außerhalb.
    #[test]
    fn the_cursor_follows_a_scale_change() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1800, 1.5);
        assert_eq!(n.pointer, Pointer::Logical);
        n.input(&b, Input::CursorMoved { x: 150.0, y: 150.0 });
        n.layout(&b, plot(2400, 600), 2.0);
        assert_eq!(n.cursor(), Some((200.0, 200.0)));
        // Ziehen nach dem Wechsel: Ausgangspunkt mitgewachsen.
        n.input(&b, Input::Press);
        n.layout(&b, plot(1800, 600), 1.5);
        assert_eq!(n.cursor(), Some((150.0, 150.0)));
        let before = *n.view().unwrap();
        assert!(!n.input(&b, Input::CursorMoved { x: 150.0, y: 150.0 }));
        assert_eq!(*n.view().unwrap(), before);
        n.input(&b, Input::Release);
        // macOS: Der Eintritt kommt ohne Position; erst die Bewegung gilt.
        n.input(&b, Input::CursorLeft);
        assert_eq!(n.cursor(), None);
        n.input(&b, Input::CursorEntered);
        assert_eq!(n.cursor(), None);
        n.input(&b, Input::CursorMoved { x: 10.0, y: 20.0 });
        assert_eq!(n.cursor(), Some((10.0, 20.0)));
    }

    /// Navigator mit einer gegebenen Ansicht, ohne Grenzen dazwischen.
    fn at(bars: &[Bar], first: f64, spacing_px: f64, w: u32) -> Navigator {
        let mut n = Navigator::new(0.01);
        let mut v = Viewport::with_left_edge(first, spacing_px, 0.0, 100.0, plot(w, 600), 1.0);
        // Kanonisch wie jede Ansicht des Navigators.
        let (anchor, center) = (i128::from(v.anchor), i128::from(v.anchor_center));
        place(&mut v, anchor, center);
        v.fit_prices(bars, 0.01);
        n.view = Some(v);
        n
    }

    /// Erste und letzte Kerze, die das Fadenkreuz an x zeigt.
    fn shown(n: &Navigator, bars: &[Bar], x: f64) -> Option<(usize, usize)> {
        crosshair::hit_range(bars, n.view().unwrap(), x)
    }

    /// Codex S4 R2: 1 px je Kerze, linke Kante 0,75, Maus bei x = 101:
    /// Kerze 102 ist in Spalte 101 gezeichnet. Der Zoom auf 4 px hielt
    /// Kerze 101 unter der Maus, das Fadenkreuz sprang auf sie.
    #[test]
    fn zooming_keeps_the_shown_candle() {
        let b = bars(1000);
        let mut n = at(&b, 0.75, 1.0, 400);
        n.input(&b, Input::CursorMoved { x: 101.5, y: 10.0 });
        assert_eq!(shown(&n, &b, 101.5), Some((102, 102)));
        assert!(n.input(&b, Input::Pinch(4f64.ln())));
        assert_eq!(n.view().unwrap().spacing_px(), 4.0);
        assert_eq!(shown(&n, &b, 101.5), Some((102, 102)));
    }

    /// Codex S4 R3: Ziehen aus dem Fenster, weiter bis x = 420, Loslassen
    /// draußen, Fenster breiter: kein Fadenkreuz an der alten Stelle.
    #[test]
    fn a_drag_released_outside_leaves_no_crosshair() {
        let b = bars(1000);
        for pointer in [Pointer::Logical, Pointer::Physical] {
            let mut n = Navigator::with_pointer(0.25, pointer);
            n.layout(&b, plot(360, 600), 1.0);
            n.input(&b, Input::CursorMoved { x: 300.0, y: 100.0 });
            n.input(&b, Input::Press);
            n.input(&b, Input::CursorMoved { x: 350.0, y: 100.0 });
            n.input(&b, Input::CursorLeft);
            let before = *n.view().unwrap();
            // Bewegung draußen beim Ziehen verschiebt weiter, ohne Fadenkreuz.
            assert!(n.input(&b, Input::CursorMoved { x: 420.0, y: 100.0 }));
            assert_ne!(*n.view().unwrap(), before);
            assert_eq!(n.cursor(), None);
            n.input(&b, Input::Release);
            n.layout(&b, plot(700, 600), 1.0);
            assert_eq!(n.cursor(), None, "{pointer:?}");
            // Zurück auf denselben Pixel: Windows meldet nur den Eintritt.
            n.input(&b, Input::CursorEntered);
            let want = (pointer == Pointer::Physical).then_some((420.0, 100.0));
            assert_eq!(n.cursor(), want, "{pointer:?}");
            n.input(&b, Input::CursorMoved { x: 500.0, y: 50.0 });
            assert_eq!(n.cursor(), Some((500.0, 50.0)));
        }
    }

    /// Codex S4 R3: Mitte einer Kerze bei 100,9375 px, Maus bei x = 101,
    /// 1,125 px je Kerze. Eine Rastung hinaus auf 0,9375 px fasst zwei
    /// Kerzen zusammen; eine zurück ergibt genau die Ausgangsansicht.
    #[test]
    fn zooming_out_and_back_restores_the_view() {
        let b = bars(100_000);
        let s = 1.125;
        // Mitte von Kerze 50 000 bei (50 000 − first + 0,5) · s = 100,9375.
        let first = 50_000.5 - 100.9375 / s;
        let mut n = at(&b, first, s, 600);
        n.input(&b, Input::CursorMoved { x: 101.0, y: 10.0 });
        let v0 = *n.view().unwrap();
        let shown0 = shown(&n, &b, 101.0);
        for steps in [1, 2, 5] {
            for _ in 0..steps {
                n.input(&b, Input::Lines { x: 0.0, y: -1.0 });
            }
            for _ in 0..steps {
                n.input(&b, Input::Lines { x: 0.0, y: 1.0 });
            }
            assert_eq!(*n.view().unwrap(), v0, "{steps} Rastungen");
            assert_eq!(shown(&n, &b, 101.0), shown0);
        }
    }

    /// Codex S4 R2: Unter Windows gilt die letzte physische Position weiter,
    /// über einen Skalierungswechsel und den Wiedereintritt.
    #[test]
    fn windows_keeps_the_physical_position() {
        let b = bars(1000);
        let mut n = Navigator::with_pointer(0.25, Pointer::Physical);
        n.layout(&b, plot(1800, 600), 1.5);
        n.input(&b, Input::CursorMoved { x: 150.0, y: 150.0 });
        // Wechsel im Fenster ohne Bewegung: winit meldet nichts.
        n.layout(&b, plot(2400, 600), 2.0);
        assert_eq!(n.cursor(), Some((150.0, 150.0)));
        // Verlassen bei 1,5, Wechsel draußen, Wiedereintritt auf denselben
        // physischen Pixel: winit meldet nur den Eintritt.
        n.layout(&b, plot(1800, 600), 1.5);
        n.input(&b, Input::CursorLeft);
        assert_eq!(n.cursor(), None);
        n.layout(&b, plot(2400, 600), 2.0);
        n.input(&b, Input::CursorEntered);
        assert_eq!(n.cursor(), Some((150.0, 150.0)));
        // Eintritt mit Bewegung: die neue Position gilt.
        n.input(&b, Input::CursorLeft);
        n.input(&b, Input::CursorEntered);
        n.input(&b, Input::CursorMoved { x: 10.0, y: 20.0 });
        assert_eq!(n.cursor(), Some((10.0, 20.0)));
        // Ziehen über den Wechsel: Ausgangspunkt bleibt physisch.
        n.input(&b, Input::Press);
        n.layout(&b, plot(1800, 600), 1.5);
        let before = *n.view().unwrap();
        assert!(!n.input(&b, Input::CursorMoved { x: 10.0, y: 20.0 }));
        assert_eq!(*n.view().unwrap(), before);
    }

    /// Codex R1: Eine einzelne Kerze steht wie in der Startansicht in der
    /// Mitte, beide Grenzen sind die Mitte.
    #[test]
    fn a_single_bar_stays_in_the_middle() {
        let b = bars(1);
        let (mut n, v0) = nav(&b, 800, 1.0);
        assert_eq!(center_of(&v0, 0), 400 * SUB);
        assert_eq!(bounds(&v0, 1), (400 * SUB, 400 * SUB));
        assert!(!n.input(&b, Input::Pixels { x: 100.0, y: 0.0 }));
        assert!(!n.input(&b, Input::Pixels { x: -100.0, y: 0.0 }));
        n.input(&b, Input::CursorMoved { x: 700.0, y: 1.0 });
        assert!(n.input(&b, Input::Lines { x: 0.0, y: 2.0 }));
        assert_eq!(center_of(n.view().unwrap(), 0), 400 * SUB);
        let v = n.layout(&b, plot(1000, 600), 1.5);
        assert_eq!(center_of(&v, 0), 500 * SUB);
    }

    /// Codex R1: Viele kleine Zoomschritte wirken wie ein großer, auch wenn
    /// jeder einzelne auf den alten Abstand zurückrundet.
    #[test]
    fn small_zoom_steps_add_up() {
        let b = bars(100_000);
        let (mut n, _) = nav(&b, 300, 1.0);
        for _ in 0..40 {
            n.input(&b, Input::Lines { x: 0.0, y: -3.0 });
        }
        let min = n.view().unwrap().spacing;
        assert_eq!(i128::from(min), 300 * SUB / 100_000);
        let mut one = n.clone();
        assert!(one.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        for _ in 0..120 {
            n.input(
                &b,
                Input::Lines {
                    x: 0.0,
                    y: 1.0 / 120.0,
                },
            );
        }
        let (a, c) = (n.view().unwrap().spacing, one.view().unwrap().spacing);
        assert!((a - c).abs() <= 1, "{a} gegen {c}");
        assert!(a > min);

        // Abstand 1 Teilpixel: drei ganze Rasten ergeben 1,728, also 2.
        let mut n = Navigator::new(0.01);
        n.layout(&b, plot(1, 600), 1.0);
        for _ in 0..200 {
            n.input(&b, Input::Lines { x: 0.0, y: -1.0 });
        }
        assert_eq!(n.view().unwrap().spacing, 1);
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        assert!(!n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        assert!(n.input(&b, Input::Lines { x: 0.0, y: 1.0 }));
        assert_eq!(n.view().unwrap().spacing, 2);
    }

    /// Codex R1: Sehr große endliche Eingaben wirken bis zum Anschlag,
    /// eine extreme Skalierung wird begrenzt.
    #[test]
    fn huge_finite_inputs_reach_the_limits() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        let (lo, hi) = spacing_limits(plot(1200, 600), 2.0, 1000);
        assert!(n.input(&b, Input::Pinch(1000.0)));
        assert_eq!(n.view().unwrap().spacing, hi);
        assert!(n.input(&b, Input::Pinch(-1000.0)));
        assert_eq!(n.view().unwrap().spacing, lo);
        assert!(n.input(
            &b,
            Input::Lines {
                x: 0.0,
                y: f64::MAX
            }
        ));
        assert_eq!(n.view().unwrap().spacing, hi);
        assert!(n.input(
            &b,
            Input::Pixels {
                x: f64::MAX,
                y: 0.0
            }
        ));
        let v = *n.view().unwrap();
        assert_eq!(ends(&v, 1000).0, bounds(&v, 1000).0);
        assert!(n.input(
            &b,
            Input::Lines {
                x: -f64::MAX,
                y: 0.0
            }
        ));
        assert_eq!(ends(n.view().unwrap(), 1000).1, 600 * SUB);
        // nicht endlich: nichts
        assert!(!n.input(
            &b,
            Input::Lines {
                x: f64::INFINITY,
                y: f64::NAN
            }
        ));
        assert!(!n.input(
            &b,
            Input::CursorMoved {
                x: f64::NAN,
                y: 1.0
            }
        ));

        let mut n = Navigator::new(0.01);
        let v = n.layout(&b, plot(1200, 600), f64::MAX);
        assert_eq!(v.scale, SCALE_RANGE.1);
        let (lo, hi) = spacing_limits(v.plot, v.scale, 1000);
        assert!(lo <= v.spacing && v.spacing <= hi);
        assert_eq!(n.layout(&b, plot(1200, 600), f64::NAN).scale, 1.0);
    }

    /// Codex R2: Ziehen geht über den Fensterrand und zurück weiter und
    /// endet erst mit dem Loslassen.
    #[test]
    fn drag_continues_outside_and_back_until_release() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        n.input(&b, Input::CursorMoved { x: 500.0, y: 1.0 });
        n.input(&b, Input::Press);
        assert!(n.input(&b, Input::CursorMoved { x: 400.0, y: 1.0 }));
        n.input(&b, Input::CursorLeft);
        assert!(n.input(&b, Input::CursorMoved { x: -50.0, y: 1.0 }));
        assert!(n.input(&b, Input::CursorMoved { x: 300.0, y: 1.0 }));
        n.input(&b, Input::Release);
        assert!(!n.input(&b, Input::CursorMoved { x: 500.0, y: 1.0 }));
    }

    /// Codex R2: Der ungerundete Abstand folgt einer neuen Untergrenze, beim
    /// Breiterwerden wie bei einer kürzeren Reihe.
    #[test]
    fn the_residual_follows_a_raised_minimum() {
        let b = bars(100_000);
        let after_widening = |change: &dyn Fn(&mut Navigator), after: &[Bar]| {
            let mut n = Navigator::new(0.01);
            n.layout(&b, plot(2, 600), 1.0);
            for _ in 0..200 {
                n.input(&b, Input::Lines { x: 0.0, y: -1.0 });
            }
            assert_eq!(n.view().unwrap().spacing, 1);
            for _ in 0..3 {
                n.input(&b, Input::Lines { x: 0.0, y: 1.0 });
            }
            assert_eq!(n.view().unwrap().spacing, 2);
            change(&mut n);
            assert_eq!(n.view().unwrap().spacing, 2);
            // von der neuen Untergrenze 2 aus: zwei Rasten ergeben 2,88, also 3
            n.input(after, Input::Lines { x: 0.0, y: 1.0 });
            n.input(after, Input::Lines { x: 0.0, y: 1.0 });
            n.view().unwrap().spacing
        };
        assert_eq!(
            after_widening(
                &|n| {
                    n.layout(&b, plot(4, 600), 1.0);
                },
                &b
            ),
            3
        );
        // Gleiche Prüfung über bars_changed: 2 px · 65536 / 60 000 = 2 Teilpixel;
        // danach wirken die Eingaben auf die kürzere Reihe (Codex R3).
        let shorter = bars(60_000);
        assert_eq!(spacing_limits(plot(2, 600), 1.0, 60_000).0, 2);
        assert_eq!(
            after_widening(
                &|n| {
                    n.bars_changed(&shorter);
                },
                &shorter
            ),
            3
        );
    }

    /// Codex R3: Drücken ohne bekannte Mausposition (Wiedereintritt auf
    /// denselben Pixel) zieht trotzdem; die erste Bewegung ist der
    /// Ausgangspunkt.
    #[test]
    fn press_without_known_cursor_starts_dragging_on_first_move() {
        let b = bars(1000);
        let (mut n, v0) = nav(&b, 1200, 2.0);
        n.input(&b, Input::CursorMoved { x: 500.0, y: 1.0 });
        n.input(&b, Input::CursorLeft);
        assert!(!n.input(&b, Input::Press));
        assert!(!n.input(&b, Input::CursorMoved { x: 500.0, y: 1.0 }));
        assert!(n.input(&b, Input::CursorMoved { x: 520.0, y: 1.0 }));
        assert_eq!(
            center_of(n.view().unwrap(), 0),
            center_of(&v0, 0) + 20 * SUB
        );
        n.input(&b, Input::Release);
        assert!(!n.input(&b, Input::CursorMoved { x: 600.0, y: 1.0 }));
    }

    /// Codex R1: Nach einer neuen Reihe passen Abstand, Lage und Preise.
    #[test]
    fn bars_changed_refits_limits_position_and_prices() {
        let b = bars(1000);
        let (mut n, _) = nav(&b, 1200, 2.0);
        n.input(&b, Input::Pinch(-10.0));
        let fewer: Vec<Bar> = bars(10)
            .into_iter()
            .map(|mut x| {
                x.open += 500.0;
                x.high += 500.0;
                x.low += 500.0;
                x.close += 500.0;
                x
            })
            .collect();
        // Ohne Meldung bleibt die Ansicht stehen.
        assert_eq!(
            n.layout(&fewer, plot(1200, 600), 2.0).price_hi,
            n.view().unwrap().price_hi
        );
        n.bars_changed(&fewer);
        let v = *n.view().unwrap();
        let (lo, hi) = spacing_limits(v.plot, 2.0, 10);
        assert!(lo <= v.spacing && v.spacing <= hi);
        let (first, last) = ends(&v, 10);
        let (max_first, min_last) = bounds(&v, 10);
        assert!(first <= max_first && last >= min_last);
        assert!(v.price_lo > 500.0 && v.price_hi > 600.0);
    }

    fn input_strategy() -> impl Strategy<Value = Input> {
        prop_oneof![
            (-5.0f64..5.0, -3.0f64..3.0).prop_map(|(x, y)| Input::Lines { x, y }),
            (-3000.0f64..3000.0, -800.0f64..800.0).prop_map(|(x, y)| Input::Pixels { x, y }),
            (-2.0f64..2.0).prop_map(Input::Pinch),
            (-50.0f64..2500.0, 0.0f64..600.0).prop_map(|(x, y)| Input::CursorMoved { x, y }),
            Just(Input::CursorLeft),
            Just(Input::CursorEntered),
            Just(Input::Press),
            Just(Input::Release),
        ]
    }

    /// Eingabe oder neue Fläche und Skalierung.
    #[derive(Debug, Clone)]
    enum Step {
        Input(Input),
        Layout(u32, f64),
    }

    fn step_strategy() -> impl Strategy<Value = Step> {
        prop_oneof![
            6 => input_strategy().prop_map(Step::Input),
            1 => (1u32..2600, prop_oneof![Just(1.0), Just(1.25), Just(1.5), Just(2.0)])
                .prop_map(|(w, s)| Step::Layout(w, s)),
        ]
    }

    proptest! {
        /// Abseits der Grenzen zeigt das Fadenkreuz nach dem Zoom dieselbe
        /// Kerze; unter einem Pixel je Kerze liegt sie in der gezeigten
        /// Spalte (Codex S4 R2).
        #[test]
        fn zoom_keeps_the_candle_under_the_cursor(
            first in 20_000.0f64..20_001.0,
            spacing in prop_oneof![1.0f64..2.0, 1.0f64..24.0, Just(1.0), Just(8.0)],
            x in 0.0f64..600.0,
            ln in -2.5f64..2.5,
        ) {
            let b = bars(60_000);
            let mut n = at(&b, first, spacing, 600);
            n.input(&b, Input::CursorMoved { x, y: 10.0 });
            let before = shown(&n, &b, x);
            n.input(&b, Input::Pinch(ln));
            if let Some((i, j)) = before {
                prop_assert_eq!(i, j);
                let after = shown(&n, &b, x);
                prop_assert!(
                    after.is_some_and(|(a, z)| a <= i && i <= z),
                    "vorher {i}, nachher {after:?}, s {}", n.view().unwrap().spacing_px()
                );
            }
        }

        /// Ohne Eingriff der Grenzen bleibt die Kerze unter der Maus dieselbe,
        /// und ihr Abstand zur Maus wächst mit dem Abstand je Kerze.
        #[test]
        fn zoom_keeps_the_bar_under_the_cursor(
            len in 1usize..5000,
            w in 50u32..3000,
            scale in prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            pan in -2000.0f64..2000.0,
            x_frac in 0.0f64..1.0,
            factor in 0.2f64..5.0,
        ) {
            let b = bars(len);
            let (mut n, _) = nav(&b, w, scale);
            n.input(&b, Input::Pixels { x: pan, y: 0.0 });
            let x = x_frac * f64::from(w);
            n.input(&b, Input::CursorMoved { x, y: 1.0 });
            let v0 = *n.view().unwrap();
            let m = ((x * SUBPIXEL as f64).round() as i128).min(i128::from(w) * SUB - 1);
            let (k, o) = under(&v0, m);
            let changed = n.input(&b, Input::Pinch(factor.ln()));
            let v1 = *n.view().unwrap();
            prop_assert_eq!(changed, v1.spacing != v0.spacing);
            let (lo, hi) = spacing_limits(v0.plot, scale, len);
            prop_assert!(v1.spacing >= lo.min(v0.spacing) && v1.spacing <= hi.max(v0.spacing));
            let (s, s2) = (i128::from(v0.spacing), i128::from(v1.spacing));
            let expected = m - floor_div(o * s2, s).clamp(-(s2 / 2), s2 - s2 / 2 - 1);
            let (first, last) = ends(&v1, len);
            let (max_first, min_last) = bounds(&v1, len);
            let free = center_of(&v1, k) == expected;
            // Entweder sitzt k wie erwartet, oder eine Grenze hat geschoben,
            // oder die Ansicht ist gerückt, damit das Fadenkreuz dieselbe
            // Kerze zeigt (Codex S4 R2).
            let shows = |v: &Viewport| crosshair::hit_range(&b, v, x);
            let kept = matches!(shows(&v0), Some((i, j)) if i == j
                && shows(&v1).is_some_and(|(a, z)| a <= i && i <= z));
            prop_assert!(free || first == max_first || last == min_last || kept);
            if free {
                prop_assert_eq!(under(&v1, m).0, k);
            }
        }

        /// Hin und zurück verschieben ergibt genau die Ausgangsansicht,
        /// solange keine Grenze eingreift.
        #[test]
        fn pan_there_and_back_is_exact(
            len in 1usize..5000,
            w in 50u32..3000,
            dx in -500.0f64..500.0,
        ) {
            let b = bars(len);
            let (mut n, v0) = nav(&b, w, 2.0);
            n.input(&b, Input::Pixels { x: dx, y: 0.0 });
            let v1 = *n.view().unwrap();
            let shift = (dx * SUBPIXEL as f64).round() as i128;
            if ends(&v1, len).0 == ends(&v0, len).0 + shift {
                n.input(&b, Input::Pixels { x: -dx, y: 0.0 });
                prop_assert_eq!(*n.view().unwrap(), v0);
            }
        }

        /// Hinein- und wieder herauszoomen trifft den Abstand bis auf ein
        /// Teilpixel, und die Kerze unter der Maus bleibt dieselbe.
        #[test]
        fn zoom_there_and_back(
            w in 200u32..3000,
            x_frac in 0.0f64..1.0,
            d in 0.01f64..0.7,
        ) {
            let len = 100_000;
            let b = bars(len);
            let (mut n, _) = nav(&b, w, 2.0);
            let x = x_frac * f64::from(w);
            n.input(&b, Input::CursorMoved { x, y: 1.0 });
            // erst heraus, damit links und rechts Kerzen liegen
            n.input(&b, Input::Pinch(-1.0));
            n.input(&b, Input::Pixels { x: f64::from(w) / 3.0, y: 0.0 });
            let v0 = *n.view().unwrap();
            let m = (x * SUBPIXEL as f64).round() as i128;
            n.input(&b, Input::Pinch(d));
            n.input(&b, Input::Pinch(-d));
            let v2 = *n.view().unwrap();
            prop_assert!((v2.spacing - v0.spacing).abs() <= 1);
            prop_assert_eq!(under(&v2, m).0, under(&v0, m).0);
        }

        /// Nach jeder Folge aus Eingaben, Größen- und Skalierungswechseln:
        /// Grenzen eingehalten, Abstand in den Grenzen der aktuellen Fläche,
        /// Preisbereich endlich und echt positiv, Anker kanonisch.
        #[test]
        fn any_input_sequence_stays_inside(
            len in 1usize..3000,
            w in 1u32..2600,
            scale in prop_oneof![Just(1.0), Just(1.5), Just(2.0)],
            steps in proptest::collection::vec(step_strategy(), 0..40),
            physical in any::<bool>(),
        ) {
            let b = bars(len);
            let (mut n, _) = nav(&b, w, scale);
            if physical {
                n.pointer = Pointer::Physical;
            }
            for step in std::iter::once(Step::Input(Input::Release)).chain(steps) {
                match step {
                    Step::Input(input) => {
                        n.input(&b, input);
                    }
                    Step::Layout(w, scale) => {
                        n.layout(&b, plot(w, 600), scale);
                    }
                }
                let v = *n.view().unwrap();
                let (lo, hi) = spacing_limits(v.plot, v.scale, len);
                let (first, last) = ends(&v, len);
                let (max_first, min_last) = bounds(&v, len);
                prop_assert!(first <= max_first, "erste {first} > {max_first}");
                prop_assert!(last >= min_last, "letzte {last} < {min_last}");
                prop_assert!(lo <= v.spacing && v.spacing <= hi, "{lo} ≤ {} ≤ {hi}", v.spacing);
                prop_assert!(v.price_lo.is_finite() && v.price_hi.is_finite() && v.price_lo < v.price_hi);
                prop_assert!((0..i128::from(v.spacing)).contains(&i128::from(v.anchor_center)));
            }
        }

        /// Größen- und Skalierungswechsel halten die Kerze am rechten Rand,
        /// solange weder Abstands- noch Lagegrenze eingreift.
        #[test]
        fn relayout_keeps_the_bar_at_the_right_edge(
            len in 2usize..200_000,
            w in 50u32..3000,
            w2 in 50u32..3000,
            scales in prop_oneof![
                Just((2.0, 1.5)), Just((1.5, 2.0)), Just((1.0, 1.25)), Just((2.0, 2.0)), Just((1.25, 1.0))
            ],
            pan in -3000.0f64..3000.0,
            zoom in -8.0f64..3.0,
        ) {
            let b = bars(len);
            let (mut n, _) = nav(&b, w, scales.0);
            n.input(&b, Input::Pinch(zoom));
            n.input(&b, Input::Pixels { x: pan, y: 0.0 });
            let v0 = *n.view().unwrap();
            let (k, _) = slot_at(&v0, i128::from(w) * SUB - 1);
            let v1 = n.layout(&b, plot(w2, 600), scales.1);
            let (lo, hi) = spacing_limits(v1.plot, scales.1, len);
            let wanted = spacing_from_px(v0.spacing_px() * scales.1 / scales.0);
            let clamped = !(lo..=hi).contains(&wanted);
            let (first, last) = ends(&v1, len);
            let (max_first, min_last) = bounds(&v1, len);
            let pushed = first == max_first || last == min_last;
            if !clamped && !pushed {
                prop_assert_eq!(slot_at(&v1, i128::from(w2) * SUB - 1).0, k);
            }
        }
    }
}
