//! Watchlist mit festen Zahlenspalten, Gruppen und einer optionalen
//! Spaltenüberschrift. Zeichnen, Scrollen und Treffer verwenden den
//! gemeinsamen Zeilenanfang aus SidebarLayout::header_h.
//!
//! Farbe trägt nur die Tagesänderung, als Text ohne Kasten. Der Chart des
//! Fensters hat eine graue Zeile; Überschriften und Hinweise bleiben grau.

use crate::geometry::{Direction, DrawingColor, Ink, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::{UiBox, area, label, overlay, push_ui_line};
use crate::{Face, ui};
#[cfg(test)]
use crate::{Label, Overlay};

/// Breite der Leiste in Zeichen.
pub const SIDEBAR_CHARS: usize = 28;
const SIDE_PAD: f64 = 16.0;
/// Eigene Klickfläche vor dem Ticker, unabhängig von Kurs und Depotpunkt.
pub const NOTE_WIDTH: f64 = 22.0;
/// Statt des Kurses, wenn die TWS wegen belegter Datenlinien ablehnt.
pub const LINES_FULL: &str = "Linien voll";
/// Breite der Spalte der Änderung in Zeichen, etwa `+12.34%`.
pub const CHANGE_CHARS: usize = 7;
/// Titel der Gruppe mit den Positionen; eigene Gruppen heißen nie so.
pub const DEPOT_TITLE: &str = "Depot";
/// Spaltentitel von links nach rechts.
pub const COLUMN_TITLES: [&str; 3] = ["Symbol", "Kurs", "Tag"];
/// Rechts in der Überschrift der Gruppe, in die „+ Aufnehmen“ ablegt.
const TARGET_NOTE: &str = "Ziel für +";
/// Rechts in der Überschrift des Depots, erklärt den Punkt an Symbolen.
const DEPOT_NOTE: &str = "Positionen";
const ADD_TITLE: &str = "+ Aufnehmen";
/// Rand der Schaltfläche „+ Aufnehmen“ neben ihrem Text, logisch.
const ADD_PAD: f64 = 10.0;
/// Durchmesser des Punkts für eine offene Position, logisch.
const HELD_DOT: f64 = 5.0;
/// Abstand des Punkts vom Text davor oder dahinter, logisch.
const HELD_GAP: f64 = 6.0;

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
    /// grauer Punkt hinter dem Symbol.
    pub held: bool,
}

/// Kopfzeile einer Gruppe, fertig zum Zeichnen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarHeader {
    pub title: String,
    /// Zahl der Symbole der Gruppe, auch wenn sie eingeklappt ist.
    pub count: usize,
    /// Eingeklappt zeigt die Pfeilspitze nach rechts.
    pub collapsed: bool,
    /// Hierhin nimmt `+` auf: heller Titel und [`TARGET_NOTE`] rechts.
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
    /// Oberer Rand der Leiste (0 oder direkt unter der Kopfleiste).
    pub y0: i64,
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
    (SIDEBAR_CHARS as f64 * metrics.advance).ceil() + 2.0 * SIDE_PAD + 1.0 + NOTE_WIDTH
}

impl SidebarLayout {
    /// Leiste am rechten Rand eines Fensters von `width × height`
    /// physischen Pixeln; `None`, wenn sie nicht ganz hineinpasst.
    pub fn new(width: u32, height: u32, scale: f64, metrics: TextMetrics) -> Option<SidebarLayout> {
        SidebarLayout::with_top(width, height, 0, scale, metrics)
    }

    /// Wie [`Self::new`], beginnend ab `top_y` (unterhalb der Kopfleiste).
    pub fn with_top(
        width: u32,
        height: u32,
        top_y: i64,
        scale: f64,
        metrics: TextMetrics,
    ) -> Option<SidebarLayout> {
        let scale = normalize_scale(scale);
        let w = (sidebar_width_logical(metrics) * scale).ceil() as i64;
        let (width, avail_h) = (i64::from(width), i64::from(height) - top_y);
        let box_h = i64::from(metrics.box_height(scale));
        let pad_y = (8.0 * scale).round() as i64;
        (w < width && avail_h > 0).then_some(SidebarLayout {
            x0: width - w,
            y0: top_y,
            width: w,
            height: avail_h,
            row_h: box_h + 2 * pad_y,
            box_h,
            pad_x: (SIDE_PAD * scale).round() as i64,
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

    /// Die Spaltenüberschriften weichen bei sehr geringer Höhe den Kursen.
    fn header_h(&self) -> i64 {
        if self.height >= 6 * self.row_h {
            2 * self.row_h
        } else {
            self.row_h
        }
    }

    /// Klickbereiche der sichtbaren Spaltentitel von links nach rechts.
    pub fn column_fields(&self) -> Option<[UiBox; 3]> {
        if self.header_h() == self.row_h {
            return None;
        }
        let y = self.y0 + self.row_h;
        let price_right = self.price_right();
        let price_start = price_right - (58. * self.scale).round() as i64;
        let change_start = price_right + (3. * self.scale).round() as i64;
        Some([
            (self.x0, y, price_start - self.x0, self.row_h),
            (price_start, y, change_start - price_start, self.row_h),
            (
                change_start,
                y,
                self.x0 + self.width - change_start,
                self.row_h,
            ),
        ])
    }

    /// Linker Rand und Breite des Titels von Spalte `i`, physisch: Zahlen
    /// stehen rechtsbündig unter ihrem Titel.
    fn column_title(&self, i: usize) -> (i64, i64) {
        let w = self.ui_width(COLUMN_TITLES[i], Face::Caption);
        let left = match i {
            0 => self.symbol_x(),
            1 => self.price_right() - w,
            _ => self.right() - w,
        };
        (left, w)
    }

    /// So viele von `rows` Zeilen passen zwischen Kopf und Hinweis.
    pub fn visible_rows(&self, rows: usize) -> usize {
        let room = (self.height - self.header_h() - self.row_h).max(0) / self.row_h.max(1);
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

    /// Feld des Menüs ([`crate::settings::MENU_MARK`]) rechts im Kopf:
    /// linker Rand und Breite, physisch.
    fn menu_field(&self) -> (i64, i64) {
        let w = self.text_width(crate::settings::MENU_MARK) + 2 * self.pad_x;
        (self.x0 + self.width - w, w)
    }

    /// `true`, wenn `(x, y)` (physisch) auf dem Feld des Menüs liegt.
    pub fn menu_at(&self, x: f64, y: f64) -> bool {
        let (left, w) = self.menu_field();
        (left as f64..(left + w) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.row_h) as f64).contains(&y)
    }

    /// Klickfeld von „+ Aufnehmen“ im Kopf der Watchlist, bis an den Rand:
    /// linker Rand und Breite, physisch.
    pub fn add_field(&self) -> (i64, i64) {
        let left = self.add_button().0;
        (left, self.x0 + self.width - left)
    }

    /// `true`, wenn `(x, y)` (physisch) auf dem `+`-Knopf im Kopf liegt.
    pub fn add_at(&self, x: f64, y: f64) -> bool {
        let (left, w) = self.add_field();
        (left as f64..(left + w) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.row_h) as f64).contains(&y)
    }

    /// Platz für den Notizknopf in einer sichtbaren Zeile ab null.
    pub fn note_field(&self, visible_index: usize) -> crate::topbar::UiBox {
        let w = (NOTE_WIDTH * self.scale).round() as i64;
        (
            self.inner_x() + self.pad_x - (5. * self.scale).round() as i64,
            self.y0 + self.header_h() + self.row_h * visible_index as i64,
            w,
            self.row_h,
        )
    }

    /// Nummer der Zeile unter der Maus bei `(x, y)` physisch, wenn die
    /// Leiste ab Zeile `first` zeigt; `None` außerhalb der gezeigten
    /// Zeilen.
    pub fn row_at(&self, x: f64, y: f64, rows: usize, first: usize) -> Option<usize> {
        let start_y = (self.y0 + self.header_h()) as f64;
        if !self.contains(x) || y < start_y {
            return None;
        }
        let k = ((y - start_y) / self.row_h as f64).floor();
        let shown = self.visible_rows(rows.saturating_sub(first));
        (k >= 0.0 && (k as usize) < shown).then_some(first + k as usize)
    }

    /// Schaltfläche im Kopf: ihr Text endet am rechten Rand der Spalten.
    fn add_button(&self) -> UiBox {
        let px = |v: f64| (v * self.scale).round() as i64;
        let w = self.ui_width(ADD_TITLE, Face::Button) + 2 * px(ADD_PAD);
        (
            self.right() + px(ADD_PAD) - w,
            self.y0 + px(3.0),
            w,
            self.row_h - 2 * px(3.0),
        )
    }

    fn text_width(&self, text: &str) -> i64 {
        i64::from(self.metrics.box_width(text, self.scale))
    }

    /// Breite in der Bedienschrift, physisch.
    fn ui_width(&self, text: &str, face: Face) -> i64 {
        ui::ui_width_px(text, face, self.scale)
    }

    /// Erster Pixel rechts der Trennlinie.
    fn inner_x(&self) -> i64 {
        self.x0 + 1
    }

    fn inner_w(&self) -> i64 {
        self.width - 1
    }

    /// Zugabe zum Ausschnitt gemessener Texte: Die Breite ist geschätzt.
    fn slack(&self) -> i64 {
        (3.0 * self.scale).ceil() as i64
    }

    /// Linker Rand der Texte.
    fn text_x(&self) -> i64 {
        self.inner_x() + self.pad_x
    }

    /// Linker Rand der Symbole: Davor steht das Blatt der Notiz.
    fn symbol_x(&self) -> i64 {
        self.text_x() + (NOTE_WIDTH * self.scale).round() as i64
    }

    /// Rechter Rand der Texte.
    fn right(&self) -> i64 {
        self.x0 + self.width - self.pad_x
    }

    /// Rechter Rand der Kurse: ein Zeichen vor der Spalte der Änderung.
    fn price_right(&self) -> i64 {
        self.right() - self.chars_width(CHANGE_CHARS + 1)
    }

    fn chars_width(&self, n: usize) -> i64 {
        (n as f64 * self.metrics.advance * self.scale).ceil() as i64
    }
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
    sidebar_scene_hover(l, title, entries, first, hint, None, scene);
}

/// Wie [`sidebar_scene`], mit ruhigem Panel-Hintergrund und optionaler
/// Hover-Zeile (`hover` = Index in `entries`).
pub fn sidebar_scene_hover(
    l: &SidebarLayout,
    title: &str,
    entries: &[SidebarEntry],
    first: usize,
    hint: Option<&str>,
    hover: Option<usize>,
    scene: &mut Scene,
) {
    let total = entries.len();
    let hover_entry = hover.and_then(|i| entries.get(i));
    let entries = entries.get(first..).unwrap_or_default();
    scene.overlays.extend(overlay(
        l.inner_x(),
        l.y0,
        l.inner_w(),
        l.height,
        Ink::PanelBack,
    ));
    scene
        .overlays
        .extend(overlay(l.x0, l.y0, 1, l.height, Ink::Axis));
    let x = l.text_x();
    let header = l.header_h();
    ui::text(
        scene,
        (x, l.y0, l.add_field().0 - x, l.row_h),
        l.box_h,
        title,
        Face::Title,
        TextStyle::Strong,
    );
    if header > l.row_h {
        for (i, name) in COLUMN_TITLES.into_iter().enumerate() {
            let (left, w) = l.column_title(i);
            ui::text(
                scene,
                (left, l.y0 + l.row_h, w + l.slack(), l.row_h),
                l.box_h,
                name,
                Face::Caption,
                TextStyle::Normal,
            );
        }
    }
    scene.overlays.extend(overlay(
        l.inner_x(),
        l.y0 + header - 1,
        l.inner_w(),
        1,
        Ink::Axis,
    ));
    for (k, entry) in entries
        .iter()
        .take(l.visible_rows(entries.len()))
        .enumerate()
    {
        let y = l.y0 + header + l.row_h * k as i64;
        let is_hover = hover == Some(first + k);
        match entry {
            // Über dem ersten gezeigten Eintrag liegt schon die Linie
            // unter dem Kopf.
            SidebarEntry::Header(h) => header_scene(l, h, y, k > 0, is_hover, scene),
            SidebarEntry::Row(row) => row_scene(l, row, y, is_hover, scene),
        }
    }
    // Der Scrollstand bleibt im freien Rand neben der Änderung sichtbar.
    let visible = l.visible_rows(total);
    if visible > 0 && total > visible {
        let track = l.height - header - l.row_h;
        let thumb = ((track as f64 * visible as f64 / total as f64).round() as i64).max(l.box_h);
        let offset = ((track - thumb) as f64 * first.min(total - visible) as f64
            / (total - visible) as f64)
            .round() as i64;
        let w = (3.0 * l.scale).round().max(1.0) as i64;
        ui::surface(
            scene,
            (l.x0 + l.width - w - 1, l.y0 + header + offset, w, thumb),
            l.scale,
            2.0,
            Ink::Edge,
        );
    }
    if let Some(hint) = hint
        && l.height >= 3 * l.row_h
    {
        let hint = match hover_entry {
            Some(SidebarEntry::Header(h)) if h.active => "Neue Symbole landen in dieser Gruppe",
            Some(SidebarEntry::Header(h)) if h.collapsed => "Gruppe ausklappen",
            Some(SidebarEntry::Header(_)) => "Gruppe einklappen",
            Some(SidebarEntry::Row(row)) if row.price == "..." => "Kurs wird geladen",
            Some(SidebarEntry::Row(row)) if row.price == LINES_FULL => {
                "Alle Datenlinien bei IBKR sind belegt"
            }
            Some(SidebarEntry::Row(row)) if row.price == "kein Kurs" => "Kein Kurs gespeichert",
            Some(SidebarEntry::Row(row)) if row.change == "Schluss" => "Gespeicherter Schlusskurs",
            Some(SidebarEntry::Row(row)) if row.change == "gesp." => "Zuletzt gespeicherter Kurs",
            Some(SidebarEntry::Row(row)) if row.stale && row.change == "verz." => {
                "Verzögerter Kurs, veraltet"
            }
            Some(SidebarEntry::Row(row)) if row.change == "verz." => "Verzögerter Kurs",
            Some(SidebarEntry::Row(row)) if row.held && row.stale => {
                "Im Depot, Kurs eventuell veraltet"
            }
            Some(SidebarEntry::Row(row)) if row.stale => "Kurs eventuell veraltet",
            Some(SidebarEntry::Row(row)) if row.price.starts_with('~') => {
                "~ Berechneter Wochenendkurs"
            }
            Some(SidebarEntry::Row(row)) if row.held => "Der Punkt steht für eine Position",
            _ => hint,
        };
        let y = l.y0 + l.height - l.row_h;
        scene
            .overlays
            .extend(overlay(l.inner_x(), y, l.inner_w(), 1, Ink::Axis));
        ui::text(
            scene,
            (x, y, l.inner_w() - 2 * l.pad_x, l.row_h),
            l.box_h,
            hint,
            Face::Caption,
            if hover_entry.is_some() {
                TextStyle::Normal
            } else {
                TextStyle::Faint
            },
        );
    }
}

/// Hängt das Feld des Menüs rechts in den Kopf der Leiste; `open`: Das
/// Menü ist offen, das Feld steht hell.
pub fn menu_mark_scene(l: &SidebarLayout, open: bool, scene: &mut Scene) {
    let (left, w) = l.menu_field();
    let style = if open {
        TextStyle::Crosshair
    } else {
        TextStyle::Normal
    };
    scene.labels.extend(label(
        crate::settings::MENU_MARK,
        left + l.pad_x,
        l.y0 + l.pad_y,
        style,
        area(left, l.y0, w, l.row_h),
    ));
}

/// Hängt „+ Aufnehmen“ rechts in den Kopf der Watchlist (Chart des
/// Fensters in die aktive Gruppe legen).
pub fn add_mark_scene(l: &SidebarLayout, hover: bool, scene: &mut Scene) {
    ui::button(
        scene,
        l.add_button(),
        l.box_h,
        l.scale,
        ADD_TITLE,
        ui::Control::Quiet,
        hover,
    );
}

/// Pfeil der Sortierung neben dem Titel von Spalte `column`: hinter dem
/// linksbündigen Symbol, vor den rechtsbündigen Zahlen.
pub fn sort_mark_scene(l: &SidebarLayout, column: usize, descending: bool, scene: &mut Scene) {
    let Some((_, y, _, h)) = l.column_fields().and_then(|f| f.get(column).copied()) else {
        return;
    };
    let (left, w) = l.column_title(column);
    let offset = 9.0 * l.scale;
    let cx = if column == 0 {
        (left + w) as f64 + offset
    } else {
        left as f64 - offset
    };
    let cy = y as f64 + h as f64 / 2.0;
    let dir = if descending { 1.0 } else { -1.0 };
    chevron(
        l,
        (cx, cy),
        [(-3.6, -1.8 * dir), (0.0, 1.8 * dir), (3.6, -1.8 * dir)],
        Ink::Drawing(DrawingColor::Gray),
        scene,
    );
}

/// Winkel aus zwei Strichen um `(cx, cy)`; Punkte in logischen Pixeln.
fn chevron(
    l: &SidebarLayout,
    (cx, cy): (f64, f64),
    points: [(f64, f64); 3],
    ink: Ink,
    scene: &mut Scene,
) {
    for pair in points.windows(2) {
        push_ui_line(
            scene,
            cx + pair[0].0 * l.scale,
            cy + pair[0].1 * l.scale,
            cx + pair[1].0 * l.scale,
            cy + pair[1].1 * l.scale,
            (1.5 * l.scale) as f32,
            ink,
            area(l.inner_x(), l.y0, l.inner_w(), l.height),
        );
    }
}

/// Punkt für eine offene Position; `x` ist sein linker Rand, `y` die obere
/// Kante der Zeile.
fn held_dot(l: &SidebarLayout, x: i64, y: i64, scene: &mut Scene) {
    // Gerade Zahl von Pixeln, sonst wirkt der kleine Kreis eckig.
    let d = 2 * (HELD_DOT / 2.0 * l.scale).round() as i64;
    ui::surface(
        scene,
        (x, y + (l.row_h - d) / 2, d, d),
        l.scale,
        HELD_DOT,
        Ink::Icon,
    );
}

/// Überschrift einer Gruppe mit oberer Kante `y`: Titel, dahinter leise die
/// Zahl der Symbole; `separator`: Trennlinie darüber. Leiser als die
/// Symbole, damit die Kurse führen. Nur die aktive Gruppe hat einen hellen
/// Titel und sagt rechts, dass „+“ hier ablegt.
fn header_scene(
    l: &SidebarLayout,
    h: &SidebarHeader,
    y: i64,
    separator: bool,
    hover: bool,
    scene: &mut Scene,
) {
    let (inner_x, inner_w) = (l.inner_x(), l.inner_w());
    let px = |v: f64| (v * l.scale).round() as i64;
    if hover {
        ui::menu_row(scene, (inner_x, y, inner_w, l.row_h), l.scale, false, true);
    }
    if separator {
        scene
            .overlays
            .extend(overlay(inner_x, y, inner_w, 1, Ink::Axis));
    }
    let x = l.text_x();
    let center = (x as f64 + 4.0 * l.scale, y as f64 + l.row_h as f64 / 2.0);
    let points = if h.collapsed {
        [(-1.8, -3.6), (1.8, 0.0), (-1.8, 3.6)]
    } else {
        [(-3.6, -1.8), (0.0, 1.8), (3.6, -1.8)]
    };
    chevron(l, center, points, Ink::Crosshair, scene);
    let mut caption = |left: i64, w: i64, text: &str, style| {
        ui::text(
            scene,
            (left, y, w + l.slack(), l.row_h),
            l.box_h,
            text,
            Face::Caption,
            style,
        );
    };
    let depot = h.title == DEPOT_TITLE;
    let note = match (depot, h.active) {
        (true, _) => DEPOT_NOTE,
        (_, true) => TARGET_NOTE,
        _ => "",
    };
    let note_left = l.right() - l.ui_width(note, Face::Caption);
    let count = h.count.to_string();
    let count_w = l.ui_width(&count, Face::Caption);
    let left = x + px(17.0);
    let gap = px(HELD_GAP);
    let room = note_left - 2 * gap - count_w - gap - left;
    let title = ui::ui_fitted(&h.title, Face::Caption, room as f64 / l.scale);
    let title_w = l.ui_width(&title, Face::Caption).min(room);
    let style = if h.active {
        TextStyle::Strong
    } else {
        TextStyle::Normal
    };
    caption(left, title_w, &title, style);
    caption(left + title_w + gap, count_w, &count, TextStyle::Faint);
    if !note.is_empty() {
        caption(note_left, l.right() - note_left, note, TextStyle::Faint);
    }
    if depot {
        held_dot(l, note_left - gap - px(HELD_DOT), y, scene);
    }
}

/// Zeile eines Symbols mit oberer Kante `y`.
fn row_scene(l: &SidebarLayout, row: &SidebarRow, y: i64, hover: bool, scene: &mut Scene) {
    let (inner_x, inner_w, right) = (l.inner_x(), l.inner_w(), l.right());
    if row.current || hover {
        ui::menu_row(
            scene,
            (inner_x, y, inner_w, l.row_h),
            l.scale,
            row.current,
            hover && !row.current,
        );
    }
    let top = y + l.pad_y;
    let row_clip = area(inner_x, y, inner_w, l.row_h);
    // Der Kurs steht in Zeichen ab dem rechten Rand: die Spalte der
    // Änderung, ein Zeichen Abstand, der Kurs. Jeder linke Rand wird einmal
    // über die ganze Strecke gerundet, sonst fehlte bei Faktor 1 ein Pixel.
    // Ein Text breiter als die Spalte der Änderung, etwa `P -12.3%`, schiebt
    // den Kurs nach links, statt ihn zu verdecken.
    let chars = |t: &str| t.chars().count();
    let price_from = chars(&row.change).max(CHANGE_CHARS) + 1 + chars(&row.price);
    let price_left = right - l.chars_width(price_from);
    // Das Symbol endet ein Zeichen vor dem Kurs; ein langes (etwa eine
    // Formel) wird gekürzt und endet mit `…`. Der Punkt einer Position
    // behält dabei seinen Platz.
    let left = l.symbol_x();
    let held_w = if row.held {
        ((HELD_GAP + HELD_DOT) * l.scale).ceil() as i64
    } else {
        0
    };
    let room = price_left - l.chars_width(1) - held_w - left;
    let symbol = ui::ui_fitted(&row.symbol, Face::Body, room as f64 / l.scale);
    ui::text(
        scene,
        (left, y, room, l.row_h),
        l.box_h,
        &symbol,
        Face::Body,
        TextStyle::Strong,
    );
    if row.held {
        let end = left + l.ui_width(&symbol, Face::Body).min(room);
        held_dot(l, end + (HELD_GAP * l.scale).round() as i64, y, scene);
    }
    let price_style = if row.stale {
        TextStyle::Normal
    } else {
        TextStyle::Strong
    };
    scene
        .labels
        .extend(label(&row.price, price_left, top, price_style, row_clip));
    let change_style = match row.direction {
        _ if row.stale => TextStyle::Normal,
        Direction::Up => TextStyle::Up,
        Direction::Down => TextStyle::Down,
        Direction::Flat => TextStyle::Normal,
    };
    scene.labels.extend(label(
        &row.change,
        right - l.text_width(&row.change),
        top,
        change_style,
        row_clip,
    ));
}

/// `text`, wenn sein Kasten in `room` passt; sonst so viele Zeichen wie
/// passen und `…` (mindestens ein Zeichen). `width` misst in derselben
/// Einheit wie `room`, ganze oder gebrochene Pixel.
pub(crate) fn shortened<W: PartialOrd>(text: &str, room: W, width: impl Fn(&str) -> W) -> String {
    if width(text) <= room {
        return text.to_owned();
    }
    // Halbierung statt Zeichen für Zeichen: Notizen aus `alarme.json` können
    // beliebig lang sein und werden bei jedem Bild gekürzt.
    let chars: Vec<char> = text.chars().collect();
    let cut = |n: usize| chars[..n].iter().collect::<String>() + "…";
    let (mut fits, mut over) = (1, chars.len());
    while fits + 1 < over {
        let mid = usize::midpoint(fits, over);
        if width(&cut(mid)) <= room {
            fits = mid;
        } else {
            over = mid;
        }
    }
    if chars.is_empty() {
        String::new()
    } else {
        cut(fits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gleiches Ergebnis wie Zeichen für Zeichen, mit wenigen Messungen.
    #[test]
    fn a_very_long_text_is_shortened_with_few_measurements() {
        let measured = std::cell::Cell::new(0);
        let width = |t: &str| {
            measured.set(measured.get() + 1);
            t.chars().count()
        };
        let long = "Notiz ".repeat(20_000);
        assert_eq!(shortened(&long, 9, width), "Notiz No…");
        assert!(measured.get() < 25, "{}", measured.get());
        assert_eq!(shortened("ABCD", 0, |t| t.chars().count()), "A…");
        assert_eq!(shortened("A", 0, |t| t.chars().count()), "A…");
        assert_eq!(shortened("", 0, |t| t.chars().count()), "");
    }

    #[test]
    fn the_menu_mark_sits_right_in_the_head() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        menu_mark_scene(&l, false, &mut scene);
        let mark = &scene.labels[0];
        assert_eq!(mark.text, crate::settings::MENU_MARK);
        assert_eq!(mark.style, TextStyle::Normal);
        let (x, y) = (f64::from(mark.left) + 1.0, f64::from(mark.top) + 1.0);
        assert!(l.menu_at(x, y));
        assert!(l.menu_at(1199.5, 0.0), "bis an den Rand");
        assert!(!l.menu_at(x, l.row_h as f64), "nicht in der ersten Zeile");
        assert!(!l.menu_at(f64::from(mark.left) - l.pad_x as f64 - 1.0, y));
        let right = i64::from(mark.left) + i64::from(METRICS.box_width(&mark.text, 1.0));
        assert!(right <= 1200);
        let mut open = Scene::default();
        menu_mark_scene(&l, true, &mut open);
        assert_eq!(open.labels[0].style, TextStyle::Crosshair);
    }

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

    /// Rechter Rand eines Texts in der Bedienschrift.
    fn ui_end(l: &SidebarLayout, t: &Label) -> i64 {
        i64::from(t.left) + l.ui_width(&t.text, t.face)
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
                ("Symbol", TextStyle::Normal),
                ("Kurs", TextStyle::Normal),
                ("Tag", TextStyle::Normal),
                ("Depot", TextStyle::Normal),
                ("1", TextStyle::Faint),
                (DEPOT_NOTE, TextStyle::Faint),
                ("SPY", TextStyle::Strong),
                ("598.12", TextStyle::Strong),
                ("+0.41%", TextStyle::Up),
                ("Indizes", TextStyle::Strong),
                ("3", TextStyle::Faint),
                (TARGET_NOTE, TextStyle::Faint),
            ]
        );
        // Je Eintrag eine Zeile gleicher Höhe.
        let top = |text: &str| i64::from(find(&scene, text).top);
        assert_eq!(top("Depot"), l.header_h() + l.pad_y);
        assert_eq!(top("SPY"), l.header_h() + l.row_h + l.pad_y);
        assert_eq!(top("Indizes"), l.header_h() + 2 * l.row_h + l.pad_y);
        // Die Zahl steht dicht hinter dem Titel, der Zusatz rechtsbündig wie
        // die Änderung.
        for (title, count) in [("Depot", "1"), ("Indizes", "3")] {
            let gap = i64::from(find(&scene, count).left) - ui_end(&l, find(&scene, title));
            assert_eq!(gap, 6, "{title}");
        }
        let right = l.x0 + l.width - l.pad_x;
        for note in [DEPOT_NOTE, TARGET_NOTE] {
            assert_eq!(ui_end(&l, find(&scene, note)), right);
        }
        // Trennlinie über jeder Gruppe außer der ersten gezeigten: Dort
        // liegt schon die Linie unter dem Kopf.
        let lines: Vec<i64> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::Axis && o.h == 1)
            .map(|o| i64::from(o.y))
            .collect();
        assert_eq!(lines, [l.header_h() - 1, l.header_h() + 2 * l.row_h]);
        // Klicks treffen Kopfzeilen wie Symbole.
        let h = l.row_h as f64;
        assert_eq!(l.row_at(1000.0, h * 2.5, list.len(), 0), Some(0));
        assert_eq!(l.row_at(1000.0, h * 4.5, list.len(), 0), Some(2));
    }

    #[test]
    fn only_the_active_group_is_bright_and_says_where_plus_adds() {
        for scale in [1.0, 2.0] {
            let w = (1200.0 * scale) as u32;
            let l = SidebarLayout::new(w, (700.0 * scale) as u32, scale, METRICS).unwrap();
            let mut scene = Scene::default();
            let list = [
                header("Futures", 0, false, false),
                header("Indizes", 0, false, true),
            ];
            sidebar_scene(&l, "W", &list, 0, None, &mut scene);
            assert_eq!(find(&scene, "Futures").style, TextStyle::Normal);
            assert_eq!(find(&scene, "Indizes").style, TextStyle::Strong);
            let notes: Vec<&Label> = scene
                .labels
                .iter()
                .filter(|t| t.text == TARGET_NOTE)
                .collect();
            assert_eq!(notes.len(), 1, "{scale}");
            assert_eq!(notes[0].top, find(&scene, "Indizes").top);
            // Kein Balken und keine Fläche: nur Grund und Haarlinien.
            assert!(
                scene
                    .overlays
                    .iter()
                    .all(|o| matches!(o.ink, Ink::PanelBack | Ink::Axis))
            );
        }
    }

    #[test]
    fn a_long_group_title_stops_before_its_count() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let list = [header("Eine sehr lange Gruppe mit Namen", 12, false, true)];
        sidebar_scene(&l, "W", &list, 0, None, &mut scene);
        let title = &scene.labels[4];
        assert!(title.text.starts_with("Eine sehr") && title.text.ends_with('…'));
        let count = find(&scene, "12");
        assert!(clip_end(title) < i64::from(count.left));
        assert!(clip_end(count) < i64::from(find(&scene, TARGET_NOTE).left));
    }

    #[test]
    fn a_wide_change_pushes_the_price_left_instead_of_covering_it() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let mut wide = row("SPY", false);
        wide.change = "+123.45%".into();
        sidebar_scene(
            &l,
            "W",
            &entries([wide, row("QQQ", false)]),
            0,
            None,
            &mut scene,
        );
        let prices: Vec<&Label> = scene.labels.iter().filter(|t| t.text == "598.12").collect();
        let change = find(&scene, "+123.45%");
        assert_eq!(end(change), l.x0 + l.width - l.pad_x);
        // Ein Zeichen Abstand zwischen Kurs und Änderung, auf einen Pixel
        // genau: Die Lage rechnet in Zeichen ab dem rechten Rand und rundet
        // je Text einmal.
        let gap = f64::from(change.left) - f64::from(prices[0].left) - METRICS.width("598.12", 1.0);
        assert!(gap > METRICS.advance - 1.0, "{gap}");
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
        // 28 Zeichen à 7,8, dazu 2 × 16 Rand, 1 Linie und 22 für die Notiz.
        assert_eq!(l.width, 274);
        assert_eq!(l.chart_width(), 926);
        assert!(l.contains(926.0) && l.contains(1199.5) && !l.contains(925.9));
        let l2 = SidebarLayout::new(2400, 1400, 2.0, METRICS).unwrap();
        assert_eq!(l2.width, 2 * l.width);
        assert_eq!(SidebarLayout::new(274, 700, 1.0, METRICS), None);
        for scale in [1., 1.25, 1.5, 2.] {
            let layout = SidebarLayout::new(1200, 700, scale, METRICS).unwrap();
            let (x, y, w, h) = layout.note_field(1);
            let symbol_left = layout.inner_x() + layout.pad_x + (NOTE_WIDTH * scale).round() as i64;
            assert!(x > layout.x0 && x + w < symbol_left);
            assert_eq!(
                layout.row_at((x + w / 2) as f64, (y + h / 2) as f64, 10, 3),
                Some(4)
            );
        }
    }

    #[test]
    fn clicks_hit_the_rows_below_the_header() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let h = l.row_h as f64;
        assert_eq!(l.row_at(1000.0, h * 0.5, 3, 0), None, "Kopf");
        assert_eq!(l.row_at(1000.0, h * 1.5, 3, 0), None, "Spalten");
        assert_eq!(l.row_at(1000.0, h * 2.5, 3, 0), Some(0));
        assert_eq!(l.row_at(1000.0, h * 4.99, 3, 0), Some(2));
        assert_eq!(l.row_at(1000.0, h * 5.5, 3, 0), None, "unter der letzten");
        assert_eq!(l.row_at(900.0, h * 2.5, 3, 0), None, "im Chart");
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
                ("Symbol", TextStyle::Normal),
                ("Kurs", TextStyle::Normal),
                ("Tag", TextStyle::Normal),
                ("SPY", TextStyle::Strong),
                ("598.12", TextStyle::Strong),
                ("+0.41%", TextStyle::Up),
                ("VX", TextStyle::Strong),
                ("598.12", TextStyle::Strong),
                ("-2.10%", TextStyle::Down),
                ("RTY", TextStyle::Strong),
                ("598.12", TextStyle::Normal),
                ("+0.41%", TextStyle::Normal),
                ("+ aufnehmen  - entfernen", TextStyle::Faint),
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
        // Namen in der Bedienschrift, Zahlen in fester Breite.
        let face = |text: &str| find(&scene, text).face;
        assert_eq!((face("SPY"), face("598.12")), (Face::Body, Face::Mono));
        // Der Punkt einer Position steht hinter dem Symbol, vor dem Kurs.
        let mark = scene.overlays.iter().find(|o| o.ink == Ink::Icon).unwrap();
        assert!(i64::from(mark.x) > ui_end(&l, find(&scene, "RTY")));
        assert!(mark.x + (mark.w as i32) < scene.labels[11].left);
        // Der aktuelle Chart hat einen Hintergrund in seiner Zeile.
        let back: Vec<&Overlay> = scene
            .overlays
            .iter()
            .filter(|o| o.ink == Ink::ActiveCell)
            .collect();
        assert_eq!(back.len(), 1);
        assert_eq!(i64::from(back[0].y), l.header_h() + l.row_h + 1);
        // Die Änderung ist Text in Kursfarbe, ohne Kasten.
        assert!(
            !scene
                .overlays
                .iter()
                .any(|o| matches!(o.ink, Ink::Change(_)))
        );
    }

    #[test]
    fn scroll_indicator_tracks_limits_and_the_footer_explains_holdings() {
        let l = SidebarLayout::new(1200, 320, 1.0, METRICS).unwrap();
        let mut held = row("T", false);
        held.held = true;
        let list = entries(vec![held; 40]);
        let last = list.len() - l.visible_rows(list.len());
        for first in [0, last] {
            let mut scene = Scene::default();
            sidebar_scene_hover(
                &l,
                "Watchlist",
                &list,
                first,
                Some("Tasten"),
                Some(first),
                &mut scene,
            );
            assert!(scene.labels.last().unwrap().text.contains("Position"));
            let scroll = scene.overlays.iter().find(|o| o.ink == Ink::Edge).unwrap();
            if first == 0 {
                assert_eq!(i64::from(scroll.y), l.header_h());
            } else {
                assert_eq!(
                    i64::from(scroll.y) + i64::from(scroll.h),
                    l.height - l.row_h
                );
            }
        }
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
        let symbol = &scene.labels[4];
        assert!(symbol.text.starts_with("BRK.B@NYS"), "{}", symbol.text);
        let price = find(&scene, "598.12");
        let clip_end = i64::from(symbol.clip.x0) + i64::from(symbol.clip.width);
        assert!(clip_end < i64::from(price.left));
        // Ohne Hinweis kein Text unten.
        assert_eq!(scene.labels.len(), 7);
    }

    #[test]
    fn a_long_formula_ends_with_an_ellipsis_before_the_price() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        sidebar_scene(
            &l,
            "W",
            &entries([row("(AAPL+MSFT+GOOGL)/3", false)]),
            0,
            None,
            &mut scene,
        );
        let symbol = &scene.labels[4];
        let price = &scene.labels[5];
        assert!(symbol.text.ends_with('…'), "{}", symbol.text);
        assert!(symbol.text.starts_with("(AAPL"));
        let right = i64::from(symbol.left) + l.text_width(&symbol.text);
        assert!(right < i64::from(price.left));
        // Ein kurzes bleibt ganz.
        assert_eq!(
            shortened("SPY", 100, |t| 10 * t.chars().count() as i64),
            "SPY"
        );
        assert_eq!(
            shortened("ABCDEFG", 40, |t| 10 * t.chars().count() as i64),
            "ABC…"
        );
    }

    #[test]
    fn a_symbol_that_just_fits_stays_whole_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (w, h) = ((1200.0 * scale) as u32, (700.0 * scale) as u32);
            let l = SidebarLayout::new(w, h, scale, METRICS).unwrap();
            for (text, held, whole) in [
                ("GLD*10+5", true, true),
                ("GLD*10+500", false, true),
                ("(AAPL+MSFT)/2+10", false, false),
                ("(AAPL+MSFT)/2+10", true, false),
            ] {
                let mut r = row(text, false);
                r.price = "3005.00".into();
                r.held = held;
                let mut scene = Scene::default();
                sidebar_scene(&l, "W", &entries([r]), 0, None, &mut scene);
                let (symbol, price) = (&scene.labels[4], &scene.labels[5]);
                assert_eq!(symbol.text == text, whole, "{scale} {text}");
                assert_eq!(symbol.text.ends_with('…'), !whole, "{scale} {text}");
                // Das Symbol und der Punkt dahinter enden vor dem Kurs.
                assert!(ui_end(&l, symbol) <= clip_end(symbol) + 1, "{scale}");
                assert!(clip_end(symbol) < i64::from(price.left), "{scale}");
                let dot = scene.overlays.iter().find(|o| o.ink == Ink::Icon);
                assert_eq!(dot.is_some(), held);
                assert!(dot.is_none_or(|o| o.x + (o.w as i32) < price.left));
                // Der Kurs bleibt rechts in seiner Spalte, ein Zeichen vor
                // der Spalte der Änderung, auf einen Pixel genau.
                let price_end = f64::from(price.left) + METRICS.width(&price.text, scale);
                let column = (l.x0 + l.width - l.pad_x) as f64 - METRICS.width("1234567 ", scale);
                assert!((price_end - column).abs() < 1.0, "{scale}: {price_end}");
            }
        }
    }

    #[test]
    fn titles_end_with_their_columns_and_the_sort_arrow_stays_in_its_field() {
        for scale in [1.0, 1.5, 2.0] {
            let (w, h) = ((1200.0 * scale) as u32, (700.0 * scale) as u32);
            let l = SidebarLayout::new(w, h, scale, METRICS).unwrap();
            let mut scene = Scene::default();
            sidebar_scene(&l, "W", &entries([row("SPY", false)]), 0, None, &mut scene);
            let column = |text: &str| {
                let t = find(&scene, text);
                (f64::from(t.left) + METRICS.width(text, scale)).round() as i64
            };
            assert!((ui_end(&l, find(&scene, "Kurs")) - column("598.12")).abs() <= 1);
            assert!((ui_end(&l, find(&scene, "Tag")) - column("+0.41%")).abs() <= 1);
            for (i, (x, y, w, h)) in l.column_fields().unwrap().into_iter().enumerate() {
                let mut arrow = Scene::default();
                sort_mark_scene(&l, i, true, &mut arrow);
                assert_eq!(arrow.ui_strokes.len(), 2);
                let (left, width) = l.column_title(i);
                for s in &arrow.ui_strokes {
                    for (px, py) in [(s.x0, s.y0), (s.x1, s.y1)] {
                        assert!((x as f32..(x + w) as f32).contains(&px), "{i} {scale}");
                        assert!((y as f32..(y + h) as f32).contains(&py), "{i} {scale}");
                        assert!(px < left as f32 || px > (left + width) as f32);
                    }
                }
            }
        }
    }

    #[test]
    fn the_add_button_ends_with_the_columns_inside_its_click_field() {
        for scale in [1.0, 1.5, 2.0] {
            let (w, h) = ((1200.0 * scale) as u32, (700.0 * scale) as u32);
            let l = SidebarLayout::new(w, h, scale, METRICS).unwrap();
            let (x, y, w, h) = l.add_button();
            for (px, py) in [(x, y), (x + w - 1, y + h - 1)] {
                assert!(l.add_at(px as f64, py as f64), "{scale}");
            }
            assert_eq!(x + w - (ADD_PAD * scale).round() as i64, l.right());
            // Ruhig: ohne Fläche, bis die Maus darauf steht.
            for (hover, surfaces) in [(false, 0), (true, 1)] {
                let mut scene = Scene::default();
                add_mark_scene(&l, hover, &mut scene);
                assert_eq!(scene.overlays.len(), surfaces);
                assert_eq!(scene.labels[0].text, ADD_TITLE);
            }
        }
    }

    #[test]
    fn shortening_also_works_with_fractional_widths() {
        let width = |t: &str| 7.8 * t.chars().count() as f64;
        assert_eq!(shortened("GLD*10+5", 63.2, width), "GLD*10+5");
        assert_eq!(shortened("GLD*10+5", 62.0, width), "GLD*10…");
    }

    #[test]
    fn a_refused_quote_explains_itself_within_the_bar() {
        for scale in [1.0, 1.5, 2.0] {
            let l = SidebarLayout::new(2400, 1400, scale, METRICS).unwrap();
            let entry = SidebarEntry::Row(SidebarRow {
                symbol: "GOOGL".into(),
                price: LINES_FULL.into(),
                change: String::new(),
                direction: Direction::Flat,
                current: false,
                stale: false,
                held: false,
            });
            let mut scene = Scene::default();
            sidebar_scene_hover(&l, "", &[entry], 0, Some("Hinweis"), Some(0), &mut scene);
            let hint = scene
                .labels
                .iter()
                .find(|t| t.text.starts_with("Alle Datenlinien"))
                .expect("Hinweis zur Zeile");
            assert!(l.ui_width(&hint.text, Face::Caption) <= l.inner_w() - 2 * l.pad_x);
            assert!(scene.labels.iter().any(|t| t.text == "GOOGL"));
        }
    }
}
