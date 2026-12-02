//! Watchlist-Leiste rechts im Fenster (Funktion „Watchlist“).
//!
//! ```text
//! ┌──────────────────────┬──────────────────────────┐
//! │ Chart (ChartLayout)  │ Watchlist                │
//! │                      ├──────────────────────────┤
//! │                      │ ▼ Depot                2 │
//! │                      │ SPY ●    598.12  P -4.2% │
//! │                      │ ES ●    6012.25 ▒P -1.8%▒│ ← nah: Kasten
//! │                      ├──────────────────────────┤
//! │                      │▌▼ Indizes              3 │ ← aktive Gruppe
//! │                      │ SPY      598.12   +0.41% │
//! │                      │▒VX▒▒▒▒▒▒▒▒17.85▒▒▒-2.10%▒│ ← aktueller Chart
//! │                      │ RTY     2401.3    +0.05% │
//! │                      ├──────────────────────────┤
//! │                      │ ► Futures              4 │ ← eingeklappt
//! │                      │ + aufnehmen  - entfernen │
//! └──────────────────────┴──────────────────────────┘
//! ```
//!
//! Die Leiste ist [`SIDEBAR_CHARS`] Zeichen breit, mit 1 px Trennlinie
//! links. Je Eintrag ([`SidebarEntry`]) eine Zeile gleicher Höhe:
//! - Kopfzeile einer Gruppe: Pfeil und Titel betont, rechts die Zahl der
//!   Symbole; darüber eine Trennlinie. Die aktive Gruppe (dorthin nimmt `+`
//!   auf) hat links einen schmalen Balken.
//! - Symbol: Symbol links, Kurs und Änderung rechts bündig, die Änderung
//!   grün oder rot; ein veralteter Kurs ist gedimmt. Ist die Zeile
//!   hervorgehoben ([`SidebarRow::alert`]), steht die Änderung auf einem
//!   Kasten in der Farbe verkaufter Puts.
//!
//! Passen nicht alle Einträge, zeigt die Leiste ab dem Eintrag `first`
//! ([`SidebarLayout::first_row`]); Treffer einer Maus:
//! [`SidebarLayout::row_at`]. Beide zählen Einträge, Kopfzeilen
//! eingeschlossen.

use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Direction, Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_lines::LineKind;
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Breite der Leiste in Zeichen.
pub const SIDEBAR_CHARS: usize = 24;
/// Breite der Spalte der Änderung in Zeichen, etwa `+12.34%`.
pub const CHANGE_CHARS: usize = 7;
/// Markierung eines Symbols mit offener Position.
pub const HELD_MARK: &str = "●";
/// Pfeil einer offenen Gruppe. Die mitgelieferte Schrift Fira Mono hat
/// `▾` und `▸` nicht (in ihrer Zeichentabelle geprüft), wohl aber `▼` und
/// `►`, gleich breit wie die übrigen Zeichen.
pub const EXPANDED_MARK: &str = "▼";
/// Pfeil einer eingeklappten Gruppe.
pub const COLLAPSED_MARK: &str = "►";
/// Breite des Balkens der aktiven Gruppe in logischen Pixeln.
const ACTIVE_BAR_LOGICAL: f64 = 2.0;

/// Eine Zeile der Leiste, fertig formatiert.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarRow {
    pub symbol: String,
    pub price: String,
    pub change: String,
    pub direction: Direction,
    /// Der Chart des Fensters.
    pub current: bool,
    /// Der Kurs kann alt sein: Kurs und Änderung in gedimmter Farbe.
    pub stale: bool,
    /// Es gibt eine offene Position (Funktion „Optionen im Chart“): ein
    /// Punkt in der Farbe verkaufter Puts hinter dem Symbol.
    pub held: bool,
    /// Die Änderung ist eine Warnung, etwa ein naher verkaufter Strike
    /// (Gruppe „Depot“): Text in der Farbe des Hintergrunds auf einem
    /// Kasten in der Farbe verkaufter Puts, auch bei altem Kurs.
    pub alert: bool,
}

/// Kopfzeile einer Gruppe, fertig zum Zeichnen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarHeader {
    pub title: String,
    /// Zahl der Symbole der Gruppe, auch wenn sie eingeklappt ist.
    pub count: usize,
    /// Die Symbole der Gruppe sind ausgeblendet: Pfeil [`COLLAPSED_MARK`]
    /// statt [`EXPANDED_MARK`].
    pub collapsed: bool,
    /// Hierhin nimmt `+` auf: schmaler Balken links.
    pub active: bool,
}

/// Ein Eintrag der Leiste: Kopfzeile einer Gruppe oder Symbol.
#[derive(Debug, Clone, PartialEq)]
pub enum SidebarEntry {
    Header(SidebarHeader),
    Row(SidebarRow),
}

/// Lage der Leiste in einem Fenster, in physischen Pixeln.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarLayout {
    /// Linker Rand mit der Trennlinie; der Chart endet davor.
    pub x0: i64,
    pub width: i64,
    pub height: i64,
    /// Höhe einer Zeile.
    pub row_h: i64,
    pub box_h: i64,
    pub pad_x: i64,
    pub pad_y: i64,
    pub scale: f64,
    pub metrics: TextMetrics,
}

/// Breite der Leiste in logischen Pixeln.
pub fn sidebar_width_logical(metrics: TextMetrics) -> f64 {
    (SIDEBAR_CHARS as f64 * metrics.advance).ceil() + 2.0 * PAD_X_LOGICAL + 1.0
}

impl SidebarLayout {
    /// Leiste am rechten Rand eines Fensters von `width × height`
    /// physischen Pixeln; `None`, wenn sie nicht ganz hineinpasst.
    pub fn new(width: u32, height: u32, scale: f64, metrics: TextMetrics) -> Option<SidebarLayout> {
        let scale = normalize_scale(scale);
        let w = (sidebar_width_logical(metrics) * scale).ceil() as i64;
        let (width, height) = (i64::from(width), i64::from(height));
        let box_h = i64::from(metrics.box_height(scale));
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        (w < width && height > 0).then_some(SidebarLayout {
            x0: width - w,
            width: w,
            height,
            row_h: box_h + 2 * pad_y,
            box_h,
            pad_x: (PAD_X_LOGICAL * scale).round() as i64,
            pad_y,
            scale,
            metrics,
        })
    }

    /// Breite, die dem Chart bleibt.
    pub fn chart_width(&self) -> u32 {
        u32::try_from(self.x0).unwrap_or(0)
    }

    /// `true`, wenn `x` (physisch) auf der Leiste liegt.
    pub fn contains(&self, x: f64) -> bool {
        x >= self.x0 as f64 && x < (self.x0 + self.width) as f64
    }

    /// So viele von `rows` Zeilen passen zwischen Kopf und Hinweis.
    pub fn visible_rows(&self, rows: usize) -> usize {
        let room = (self.height - 2 * self.row_h).max(0) / self.row_h.max(1);
        rows.min(usize::try_from(room).unwrap_or(0))
    }

    /// Erste gezeigte Zeile: `first`, so begrenzt, dass die Leiste voll
    /// bleibt; liegt `reveal` außerhalb, so verschoben, dass sie zu sehen
    /// ist (Auswahl mit ↑/↓).
    pub fn first_row(&self, rows: usize, first: usize, reveal: Option<usize>) -> usize {
        let visible = self.visible_rows(rows);
        let mut first = first;
        if let Some(r) = reveal.filter(|&r| r < rows) {
            if r < first {
                first = r;
            } else if visible > 0 && r >= first + visible {
                first = r + 1 - visible;
            }
        }
        first.min(rows.saturating_sub(visible))
    }

    /// Nummer der Zeile unter der Maus bei `(x, y)` physisch, wenn die
    /// Leiste ab Zeile `first` zeigt; `None` außerhalb der gezeigten
    /// Zeilen.
    pub fn row_at(&self, x: f64, y: f64, rows: usize, first: usize) -> Option<usize> {
        if !self.contains(x) || y < self.row_h as f64 {
            return None;
        }
        let k = ((y - self.row_h as f64) / self.row_h as f64).floor();
        let shown = self.visible_rows(rows.saturating_sub(first));
        (k >= 0.0 && (k as usize) < shown).then_some(first + k as usize)
    }

    fn text_width(&self, text: &str) -> i64 {
        i64::from(self.metrics.box_width(text, self.scale))
    }

    /// Erster Pixel rechts der Trennlinie.
    fn inner_x(&self) -> i64 {
        self.x0 + 1
    }

    fn inner_w(&self) -> i64 {
        self.width - 1
    }

    /// Rechter Rand der Texte.
    fn right(&self) -> i64 {
        self.x0 + self.width - self.pad_x
    }

    fn chars_width(&self, n: usize) -> i64 {
        (n as f64 * self.metrics.advance * self.scale).ceil() as i64
    }
}

fn area(x0: i64, y0: i64, width: i64, height: i64) -> PlotRect {
    PlotRect {
        x0: i32::try_from(x0).unwrap_or(i32::MAX),
        y0: i32::try_from(y0).unwrap_or(i32::MAX),
        width: u32::try_from(width.max(0)).unwrap_or(0),
        height: u32::try_from(height.max(0)).unwrap_or(0),
    }
}

fn overlay(x: i64, y: i64, w: i64, h: i64, ink: Ink) -> Option<Overlay> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(Overlay {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        w: u32::try_from(w).ok()?,
        h: u32::try_from(h).ok()?,
        ink,
    })
}

fn label(text: &str, left: i64, top: i64, style: TextStyle, clip: PlotRect) -> Option<Label> {
    (!text.is_empty()).then_some(())?;
    Some(Label {
        text: text.to_owned(),
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        style,
        clip,
    })
}

/// Hängt die Leiste an `scene` an: Trennlinie, Kopf `title`, die Einträge
/// ab `first`, die passen, und unten `hint`, wenn Platz ist.
pub fn sidebar_scene(
    l: &SidebarLayout,
    title: &str,
    entries: &[SidebarEntry],
    first: usize,
    hint: Option<&str>,
    scene: &mut Scene,
) {
    let entries = entries.get(first..).unwrap_or_default();
    let whole = area(l.inner_x(), 0, l.inner_w(), l.height);
    scene
        .overlays
        .extend(overlay(l.x0, 0, 1, l.height, Ink::Axis));
    // Kopf mit Linie darunter.
    scene.labels.extend(label(
        title,
        l.inner_x() + l.pad_x,
        l.pad_y,
        TextStyle::Strong,
        whole,
    ));
    scene
        .overlays
        .extend(overlay(l.inner_x(), l.row_h - 1, l.inner_w(), 1, Ink::Axis));
    for (k, entry) in entries
        .iter()
        .take(l.visible_rows(entries.len()))
        .enumerate()
    {
        let y = l.row_h * (1 + k as i64);
        match entry {
            // Über dem ersten gezeigten Eintrag liegt schon die Linie
            // unter dem Kopf.
            SidebarEntry::Header(h) => header_scene(l, h, y, k > 0, scene),
            SidebarEntry::Row(row) => row_scene(l, row, y, scene),
        }
    }
    if let Some(hint) = hint
        && l.height >= 3 * l.row_h
    {
        let y = l.height - l.row_h;
        scene
            .overlays
            .extend(overlay(l.inner_x(), y, l.inner_w(), 1, Ink::Axis));
        scene.labels.extend(label(
            hint,
            l.inner_x() + l.pad_x,
            y + l.pad_y,
            TextStyle::Normal,
            whole,
        ));
    }
}

/// Kopfzeile einer Gruppe mit oberer Kante `y`; `separator`: Trennlinie
/// darüber.
///
/// Die aktive Gruppe zeigt ein schmaler Balken direkt an der Trennlinie
/// links, so hoch wie der Text, in der Farbe der Fadenkreuzlinien: Er ist
/// heller als die Trennlinien und darum zu sehen, aber grau, also ruhig
/// neben den Farben, die etwas bedeuten (Orange für verkaufte Puts und
/// Warnungen, Blau für eigene Linien, Grün und Rot für die Änderung). Er
/// liegt im Rand vor dem Text, kostet also keine Zeichen, und braucht kein
/// Zeichen der Schrift.
fn header_scene(l: &SidebarLayout, h: &SidebarHeader, y: i64, separator: bool, scene: &mut Scene) {
    let (inner_x, inner_w) = (l.inner_x(), l.inner_w());
    if separator {
        scene
            .overlays
            .extend(overlay(inner_x, y, inner_w, 1, Ink::Axis));
    }
    let top = y + l.pad_y;
    if h.active {
        let w = ((ACTIVE_BAR_LOGICAL * l.scale).round() as i64).max(1);
        scene
            .overlays
            .extend(overlay(inner_x, top, w, l.box_h, Ink::Crosshair));
    }
    let count = h.count.to_string();
    let count_left = l.right() - l.text_width(&count);
    let mark = if h.collapsed {
        COLLAPSED_MARK
    } else {
        EXPANDED_MARK
    };
    // Ein langer Titel endet vor der Zahl.
    let title_clip = area(inner_x, y, count_left - l.chars_width(1) - inner_x, l.row_h);
    scene.labels.extend(label(
        &format!("{mark} {}", h.title),
        inner_x + l.pad_x,
        top,
        TextStyle::Strong,
        title_clip,
    ));
    scene.labels.extend(label(
        &count,
        count_left,
        top,
        TextStyle::Normal,
        area(inner_x, y, inner_w, l.row_h),
    ));
}

/// Zeile eines Symbols mit oberer Kante `y`.
fn row_scene(l: &SidebarLayout, row: &SidebarRow, y: i64, scene: &mut Scene) {
    let (inner_x, inner_w, right) = (l.inner_x(), l.inner_w(), l.right());
    if row.current {
        scene
            .overlays
            .extend(overlay(inner_x, y, inner_w, l.row_h, Ink::LabelBack));
    }
    let top = y + l.pad_y;
    let row_clip = area(inner_x, y, inner_w, l.row_h);
    let gap = l.chars_width(1);
    // Ein Text breiter als die Spalte der Änderung, etwa `P -12.3%`,
    // schiebt den Kurs nach links, statt ihn zu verdecken.
    let change_width = l.text_width(&row.change);
    let price_right = right - change_width.max(l.chars_width(CHANGE_CHARS)) - gap;
    let price_left = price_right - l.text_width(&row.price);
    // Das Symbol endet vor dem Kurs; ein langes wird abgeschnitten.
    let symbol_clip = area(inner_x, y, price_left - gap - inner_x, l.row_h);
    let style = if row.current {
        TextStyle::Crosshair
    } else {
        TextStyle::Normal
    };
    scene.labels.extend(label(
        &row.symbol,
        inner_x + l.pad_x,
        top,
        style,
        symbol_clip,
    ));
    if row.held {
        scene.labels.extend(label(
            HELD_MARK,
            inner_x + l.pad_x + l.text_width(&row.symbol) + l.chars_width(1) / 2,
            top,
            TextStyle::Line(LineKind::ShortPut),
            symbol_clip,
        ));
    }
    let price_style = if row.stale {
        TextStyle::Normal
    } else {
        TextStyle::Strong
    };
    scene
        .labels
        .extend(label(&row.price, price_left, top, price_style, row_clip));
    let change_left = right - change_width;
    let change_style = if row.alert && !row.change.is_empty() {
        // Kasten um den Text mit einem halben Rand links und rechts; er
        // bleibt vor dem Rand der Leiste und hinter der Lücke zum Kurs.
        let pad = (l.pad_x / 2).min(gap - 1).max(0);
        scene.overlays.extend(overlay(
            change_left - pad,
            top,
            change_width + 2 * pad,
            l.box_h,
            Ink::Line(LineKind::ShortPut),
        ));
        TextStyle::OnLine
    } else {
        match row.direction {
            _ if row.stale => TextStyle::Normal,
            Direction::Up => TextStyle::Up,
            Direction::Down => TextStyle::Down,
            Direction::Flat => TextStyle::Normal,
        }
    };
    scene
        .labels
        .extend(label(&row.change, change_left, top, change_style, row_clip));
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.8,
        line_height: 16.0,
    };

    fn row(symbol: &str, current: bool) -> SidebarRow {
        SidebarRow {
            symbol: symbol.into(),
            price: "598.12".into(),
            change: "+0.41%".into(),
            direction: Direction::Up,
            current,
            stale: false,
            held: false,
            alert: false,
        }
    }

    fn entries(rows: impl IntoIterator<Item = SidebarRow>) -> Vec<SidebarEntry> {
        rows.into_iter().map(SidebarEntry::Row).collect()
    }

    fn header(title: &str, count: usize, collapsed: bool, active: bool) -> SidebarEntry {
        SidebarEntry::Header(SidebarHeader {
            title: title.into(),
            count,
            collapsed,
            active,
        })
    }

    fn find<'a>(scene: &'a Scene, text: &str) -> &'a Label {
        scene.labels.iter().find(|t| t.text == text).unwrap()
    }

    /// Rechter Rand eines Texts.
    fn end(t: &Label) -> i64 {
        i64::from(t.left) + i64::from(METRICS.box_width(&t.text, 1.0))
    }

    fn clip_end(t: &Label) -> i64 {
        i64::from(t.clip.x0) + i64::from(t.clip.width)
    }

    #[test]
    fn group_headers_show_their_state_and_count() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let list = [
            header("Depot", 1, false, false),
            SidebarEntry::Row(row("SPY", false)),
            header("Indizes", 3, true, true),
        ];
        sidebar_scene(&l, "Watchlist", &list, 0, None, &mut scene);
        let texts: Vec<(&str, TextStyle)> = scene
            .labels
            .iter()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        assert_eq!(
            texts,
            [
                ("Watchlist", TextStyle::Strong),
                ("▼ Depot", TextStyle::Strong),
                ("1", TextStyle::Normal),
                ("SPY", TextStyle::Normal),
                ("598.12", TextStyle::Strong),
                ("+0.41%", TextStyle::Up),
                ("► Indizes", TextStyle::Strong),
                ("3", TextStyle::Normal),
            ]
        );
        // Je Eintrag eine Zeile gleicher Höhe.
        let top = |text: &str| i64::from(find(&scene, text).top);
        assert_eq!(top("▼ Depot"), l.row_h + l.pad_y);
        assert_eq!(top("SPY"), 2 * l.row_h + l.pad_y);
        assert_eq!(top("► Indizes"), 3 * l.row_h + l.pad_y);
        // Die Zahl steht rechtsbündig wie die Änderung.
        let right = l.x0 + l.width - l.pad_x;
        assert_eq!(end(find(&scene, "1")), right);
        assert_eq!(end(find(&scene, "3")), right);
        // Trennlinie über jeder Gruppe außer der ersten gezeigten: Dort
        // liegt schon die Linie unter dem Kopf.
        let lines: Vec<i64> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.h == 1)
            .map(|o| i64::from(o.y))
            .collect();
        assert_eq!(lines, [l.row_h - 1, 3 * l.row_h]);
        // Klicks treffen Kopfzeilen wie Symbole.
        let h = l.row_h as f64;
        assert_eq!(l.row_at(1000.0, h * 1.5, list.len(), 0), Some(0));
        assert_eq!(l.row_at(1000.0, h * 3.5, list.len(), 0), Some(2));
    }

    #[test]
    fn the_active_group_has_a_narrow_bar_at_the_left_edge() {
        for scale in [1.0, 2.0] {
            let w = (1200.0 * scale) as u32;
            let l = SidebarLayout::new(w, (700.0 * scale) as u32, scale, METRICS).unwrap();
            let mut scene = Scene::default();
            let list = [
                header("Depot", 0, false, false),
                header("Indizes", 0, false, true),
            ];
            sidebar_scene(&l, "W", &list, 0, None, &mut scene);
            let bars: Vec<&Overlay> = scene
                .overlays
                .iter()
                .filter(|o| o.ink == Ink::Crosshair)
                .collect();
            assert_eq!(bars.len(), 1, "{scale}");
            let b = bars[0];
            let (x, y, bw, bh) = (
                i64::from(b.x),
                i64::from(b.y),
                i64::from(b.w),
                i64::from(b.h),
            );
            // Direkt an der Trennlinie, schmaler als der Rand vor dem Text,
            // so hoch wie der Text der Kopfzeile.
            assert_eq!(x, l.x0 + 1);
            assert_eq!(bw, (2.0 * scale) as i64);
            assert!(bw < l.pad_x);
            assert_eq!((y, bh), (2 * l.row_h + l.pad_y, l.box_h));
        }
    }

    #[test]
    fn a_long_group_title_stops_before_its_count() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let list = [header("Eine sehr lange Gruppe", 12, false, false)];
        sidebar_scene(&l, "W", &list, 0, None, &mut scene);
        let title = find(&scene, "▼ Eine sehr lange Gruppe");
        let count = find(&scene, "12");
        assert!(clip_end(title) < i64::from(count.left));
    }

    #[test]
    fn a_near_short_strike_stands_on_a_box_in_the_colour_of_short_puts() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let mut near = row("SPY", false);
        near.change = "P -2.1%".into();
        near.direction = Direction::Down;
        near.alert = true;
        let mut far = row("QQQ", false);
        far.change = "P -8.4%".into();
        far.direction = Direction::Flat;
        // Auch bei altem Kurs und im aktuellen Chart bleibt die Warnung.
        let mut stale = row("RTY", true);
        stale.change = "C +1.0%".into();
        stale.stale = true;
        stale.alert = true;
        sidebar_scene(&l, "W", &entries([near, far, stale]), 0, None, &mut scene);
        assert_eq!(find(&scene, "P -2.1%").style, TextStyle::OnLine);
        assert_eq!(find(&scene, "P -8.4%").style, TextStyle::Normal);
        assert_eq!(find(&scene, "C +1.0%").style, TextStyle::OnLine);
        let boxes: Vec<(usize, &Overlay)> = scene
            .overlays
            .iter()
            .enumerate()
            .filter(|(_, o)| o.ink == Ink::Line(LineKind::ShortPut))
            .collect();
        assert_eq!(boxes.len(), 2);
        let prices: Vec<&Label> = scene.labels.iter().filter(|t| t.text == "598.12").collect();
        for ((_, b), (text, price)) in boxes
            .iter()
            .zip([("P -2.1%", prices[0]), ("C +1.0%", prices[2])])
        {
            let t = find(&scene, text);
            let (x, y) = (i64::from(b.x), i64::from(b.y));
            let (w, h) = (i64::from(b.w), i64::from(b.h));
            // Der Kasten umschließt den Text, mit Rand links und rechts …
            assert!(x < i64::from(t.left) && x + w > end(t), "{text}");
            assert_eq!((y, h), (i64::from(t.top), l.box_h), "{text}");
            // … bleibt in der Leiste und lässt den Kurs frei.
            assert!(x + w <= l.x0 + l.width, "{text}");
            assert!(end(price) < x, "{text}");
        }
        // Er liegt über dem Hintergrund des aktuellen Charts.
        let back = scene
            .overlays
            .iter()
            .position(|o| o.ink == Ink::LabelBack)
            .unwrap();
        assert!(back < boxes[1].0);
    }

    #[test]
    fn a_wide_distance_pushes_the_price_left_instead_of_covering_it() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let mut wide = row("SPY", false);
        wide.change = "P -12.3%".into();
        sidebar_scene(
            &l,
            "W",
            &entries([wide, row("QQQ", false)]),
            0,
            None,
            &mut scene,
        );
        let prices: Vec<&Label> = scene.labels.iter().filter(|t| t.text == "598.12").collect();
        let change = find(&scene, "P -12.3%");
        assert_eq!(end(change), l.x0 + l.width - l.pad_x);
        assert!(end(prices[0]) + l.chars_width(1) <= i64::from(change.left));
        // Die übrigen Zeilen behalten ihre Spalte.
        assert_eq!(
            end(prices[1]),
            l.x0 + l.width - l.pad_x - l.chars_width(CHANGE_CHARS) - l.chars_width(1)
        );
        assert!(prices[0].left < prices[1].left);
    }

    #[test]
    fn the_bar_sits_at_the_right_edge_and_leaves_the_rest_to_the_chart() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        // 24 Zeichen à 7,8 = 187,2 → 188, dazu 2 × 8 Rand und 1 Linie.
        assert_eq!(l.width, 205);
        assert_eq!(l.chart_width(), 995);
        assert!(l.contains(995.0) && l.contains(1199.5) && !l.contains(994.9));
        // Doppelte Skalierung: doppelt so breit.
        let l2 = SidebarLayout::new(2400, 1400, 2.0, METRICS).unwrap();
        assert_eq!(l2.width, 410);
        // Zu schmales Fenster: keine Leiste.
        assert_eq!(SidebarLayout::new(205, 700, 1.0, METRICS), None);
    }

    #[test]
    fn clicks_hit_the_rows_below_the_header() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let h = l.row_h as f64;
        assert_eq!(l.row_at(1000.0, h * 0.5, 3, 0), None, "Kopf");
        assert_eq!(l.row_at(1000.0, h * 1.5, 3, 0), Some(0));
        assert_eq!(l.row_at(1000.0, h * 3.99, 3, 0), Some(2));
        assert_eq!(l.row_at(1000.0, h * 4.5, 3, 0), None, "unter der letzten");
        assert_eq!(l.row_at(900.0, h * 1.5, 3, 0), None, "im Chart");
        // Kleines Fenster: nur so viele Zeilen, wie zwischen Kopf und
        // Hinweis passen.
        let small = SidebarLayout::new(1200, (l.row_h * 4) as u32, 1.0, METRICS).unwrap();
        assert_eq!(small.visible_rows(10), 2);
        assert_eq!(small.row_at(1000.0, h * 3.5, 10, 0), None);
        // Geblättert: die erste gezeigte Zeile ist Zeile 5.
        assert_eq!(small.row_at(1000.0, h * 1.5, 10, 5), Some(5));
        assert_eq!(small.row_at(1000.0, h * 2.5, 10, 5), Some(6));
        assert_eq!(small.row_at(1000.0, h * 2.5, 6, 5), None, "nur noch eine");
    }

    #[test]
    fn a_long_list_scrolls_and_shows_the_selected_row() {
        let l = SidebarLayout::new(1200, 0, 1.0, METRICS);
        assert_eq!(l, None);
        let probe = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        // Platz für 3 Zeilen.
        let l = SidebarLayout::new(1200, (probe.row_h * 5) as u32, 1.0, METRICS).unwrap();
        assert_eq!(l.visible_rows(50), 3);
        assert_eq!(l.first_row(50, 0, None), 0);
        assert_eq!(l.first_row(50, 60, None), 47, "nicht über das Ende");
        assert_eq!(l.first_row(50, 0, Some(10)), 8, "Auswahl unten sichtbar");
        assert_eq!(l.first_row(50, 20, Some(10)), 10, "Auswahl oben sichtbar");
        assert_eq!(l.first_row(50, 9, Some(10)), 9, "schon sichtbar");
        assert_eq!(l.first_row(2, 5, Some(1)), 0, "alles passt");
        let rows = entries((0..50).map(|i| row(&format!("S{i}"), false)));
        let mut scene = Scene::default();
        sidebar_scene(&l, "W", &rows, 8, None, &mut scene);
        let symbols: Vec<&str> = scene
            .labels
            .iter()
            .map(|t| t.text.as_str())
            .filter(|t| t.starts_with('S'))
            .collect();
        assert_eq!(symbols, ["S8", "S9", "S10"]);
    }

    #[test]
    fn rows_are_drawn_inside_the_bar_with_colours_and_the_current_one_marked() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let mut down = row("VX", true);
        down.direction = Direction::Down;
        down.change = "-2.10%".into();
        let mut stale = row("RTY", false);
        stale.stale = true;
        stale.held = true;
        sidebar_scene(
            &l,
            "Watchlist",
            &entries([row("SPY", false), down, stale]),
            0,
            Some("+ aufnehmen  - entfernen"),
            &mut scene,
        );
        let texts: Vec<(&str, TextStyle)> = scene
            .labels
            .iter()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        assert_eq!(
            texts,
            [
                ("Watchlist", TextStyle::Strong),
                ("SPY", TextStyle::Normal),
                ("598.12", TextStyle::Strong),
                ("+0.41%", TextStyle::Up),
                ("VX", TextStyle::Crosshair),
                ("598.12", TextStyle::Strong),
                ("-2.10%", TextStyle::Down),
                ("RTY", TextStyle::Normal),
                (HELD_MARK, TextStyle::Line(LineKind::ShortPut)),
                ("598.12", TextStyle::Normal),
                ("+0.41%", TextStyle::Normal),
                ("+ aufnehmen  - entfernen", TextStyle::Normal),
            ]
        );
        for t in &scene.labels {
            assert!(i64::from(t.left) > l.x0, "{}", t.text);
            let w = i64::from(METRICS.box_width(&t.text, 1.0));
            assert!(i64::from(t.left) + w <= l.x0 + l.width, "{}", t.text);
        }
        // Kurs und Änderung enden rechtsbündig.
        let right = |text: &str| {
            let t = scene.labels.iter().find(|t| t.text == text).unwrap();
            i64::from(t.left) + i64::from(METRICS.box_width(text, 1.0))
        };
        assert_eq!(right("+0.41%"), right("-2.10%"));
        assert_eq!(right("+0.41%"), l.x0 + l.width - l.pad_x);
        // Der Punkt einer Position steht hinter dem Symbol, vor dem Kurs.
        let mark = scene.labels.iter().find(|t| t.text == HELD_MARK).unwrap();
        assert!(i64::from(mark.left) >= l.x0 + l.pad_x + l.text_width("RTY"));
        assert!(
            i64::from(mark.left) + i64::from(METRICS.box_width(HELD_MARK, 1.0))
                <= mark.clip.x0 as i64 + i64::from(mark.clip.width)
        );
        // Der aktuelle Chart hat einen Hintergrund in seiner Zeile.
        let back: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::LabelBack)
            .collect();
        assert_eq!(back.len(), 1);
        assert_eq!(i64::from(back[0].y), 2 * l.row_h);
    }

    #[test]
    fn a_long_symbol_stops_before_the_price() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        sidebar_scene(
            &l,
            "W",
            &entries([row("BRK.B@NYSEXYZ", false)]),
            0,
            None,
            &mut scene,
        );
        let symbol = &scene.labels[1];
        let price = &scene.labels[2];
        let clip_end = i64::from(symbol.clip.x0) + i64::from(symbol.clip.width);
        assert!(clip_end < i64::from(price.left));
        // Ohne Hinweis kein Text unten.
        assert_eq!(scene.labels.len(), 4);
    }
}
