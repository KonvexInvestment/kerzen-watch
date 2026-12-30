//! Watchlist mit festen Zahlenspalten, Gruppen und einer optionalen
//! Spaltenüberschrift. Zeichnen, Scrollen und Treffer verwenden den
//! gemeinsamen Zeilenanfang aus SidebarLayout::header_h.
use crate::geometry::{Direction, Ink, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_lines::LineKind;
use crate::text::TextMetrics;
use crate::topbar::{area, label, overlay, push_ui_line};
use crate::{Face, ui};
#[cfg(test)]
use crate::{Label, Overlay};

/// Breite der Leiste in Zeichen.
pub const SIDEBAR_CHARS: usize = 28;
const SIDE_PAD: f64 = 16.0;
/// Eigene Klickfläche vor dem Ticker, unabhängig von Kurs und Depotpunkt.
pub const NOTE_WIDTH: f64 = 22.0;
/// Breite der Spalte der Änderung in Zeichen, etwa `+12.34%`.
pub const CHANGE_CHARS: usize = 7;
/// Markierung eines Symbols mit offener Position.
pub const HELD_MARK: &str = "●";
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
}

/// Kopfzeile einer Gruppe, fertig zum Zeichnen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarHeader {
    pub title: String,
    /// Zahl der Symbole der Gruppe, auch wenn sie eingeklappt ist.
    pub count: usize,
    /// Eingeklappt zeigt die Pfeilspitze nach rechts.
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
    pub fn column_fields(&self) -> Option<[crate::topbar::UiBox; 3]> {
        if self.header_h() == self.row_h {
            return None;
        }
        let y = self.y0 + self.row_h;
        let price_right = self.right() - self.chars_width(CHANGE_CHARS + 1);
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

    /// Feld des `+`-Knopfs im Kopf der Watchlist (Symbol aufnehmen): linker
    /// Rand und Breite, physisch.
    pub fn add_field(&self) -> (i64, i64) {
        let w = (108.0 * self.scale).round() as i64;
        (self.x0 + self.width - w, w)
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
        self.chars_exact(n).ceil() as i64
    }

    /// Breite von `n` Zeichen in physischen Pixeln, gebrochen.
    fn chars_exact(&self, n: usize) -> f64 {
        n as f64 * self.metrics.advance * self.scale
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
    let x = l.inner_x() + l.pad_x;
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
        let y = l.y0 + l.row_h;
        let price_right = l.right() - l.chars_width(CHANGE_CHARS + 1);
        for (left, name) in [
            (x + (NOTE_WIDTH * l.scale).round() as i64, "Symbol"),
            (price_right - (26.0 * l.scale).round() as i64, "Kurs"),
            (l.right() - (47.0 * l.scale).round() as i64, "Tag in %"),
        ] {
            ui::text(
                scene,
                (left, y, l.right() - left, l.row_h),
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
            Ink::Crosshair,
        );
    }
    if let Some(hint) = hint
        && l.height >= 3 * l.row_h
    {
        let hint = match hover_entry {
            Some(SidebarEntry::Header(h)) if h.collapsed => "Gruppe ausklappen",
            Some(SidebarEntry::Header(_)) => "Gruppe einklappen",
            Some(SidebarEntry::Row(row)) if row.price == "..." => "Kurs wird geladen",
            Some(SidebarEntry::Row(row)) if row.price == "kein Kurs" => "Kein Kurs gespeichert",
            Some(SidebarEntry::Row(row)) if row.change == "Schluss" => "Gespeicherter Schlusskurs",
            Some(SidebarEntry::Row(row)) if row.change == "gesp." => "Zuletzt gespeicherter Kurs",
            Some(SidebarEntry::Row(row)) if row.stale && row.change == "verz." => {
                "Verzögerter Kurs · veraltet"
            }
            Some(SidebarEntry::Row(row)) if row.change == "verz." => "Verzögerter Kurs",
            Some(SidebarEntry::Row(row)) if row.held && row.stale => {
                "Im Depot · Kurs evtl. veraltet"
            }
            Some(SidebarEntry::Row(row)) if row.stale => "Kurs eventuell veraltet",
            Some(SidebarEntry::Row(row)) if row.price.starts_with('~') => {
                "~ Berechneter Wochenendkurs"
            }
            Some(SidebarEntry::Row(row)) if row.held => "Oranger Punkt · Position im Depot",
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
            TextStyle::Normal,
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

/// Hängt einen `+`-Knopf rechts in den Kopf der Watchlist (Symbol in die
/// aktive Gruppe aufnehmen), mit Hover-Hervorhebung.
pub fn add_mark_scene(l: &SidebarLayout, hover: bool, scene: &mut Scene) {
    let (left, w) = l.add_field();
    let unit = l.scale.round().max(1.0) as i64;
    let btn = (left, l.y0 + 4 * unit, w - l.pad_x / 2, l.row_h - 6 * unit);
    ui::surface(
        scene,
        btn,
        l.scale,
        7.0,
        if hover { Ink::Accent } else { Ink::ActiveCell },
    );
    ui::text(
        scene,
        btn,
        l.box_h,
        "+ Aufnehmen",
        Face::Button,
        if hover {
            TextStyle::OnLine
        } else {
            TextStyle::Accent
        },
    );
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
fn header_scene(
    l: &SidebarLayout,
    h: &SidebarHeader,
    y: i64,
    separator: bool,
    hover: bool,
    scene: &mut Scene,
) {
    let (inner_x, inner_w) = (l.inner_x(), l.inner_w());
    if hover {
        scene
            .overlays
            .extend(overlay(inner_x, y, inner_w, l.row_h, Ink::HoverBack));
    }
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
    let x = inner_x + l.pad_x;
    let cx = x as f64 + 5.0 * l.scale;
    let cy = y as f64 + l.row_h as f64 / 2.0;
    for sign in [-1.0, 1.0] {
        let (x0, y0, x1, y1) = if h.collapsed {
            (-2.0, 3.8 * sign, 2.0, 0.0)
        } else {
            (3.8 * sign, -2.0, 0.0, 2.0)
        };
        push_ui_line(
            scene,
            cx + x0 * l.scale,
            cy + y0 * l.scale,
            cx + x1 * l.scale,
            cy + y1 * l.scale,
            (1.6 * l.scale) as f32,
            if h.active { Ink::Accent } else { Ink::Icon },
            area(inner_x, y, inner_w, l.row_h),
        );
    }
    let left = x + (18.0 * l.scale).round() as i64;
    ui::text(
        scene,
        (left, y, count_left - l.chars_width(1) - left, l.row_h),
        l.box_h,
        &h.title,
        Face::Body,
        TextStyle::Strong,
    );
    scene.labels.extend(label(
        &count,
        count_left,
        top,
        TextStyle::Normal,
        area(inner_x, y, inner_w, l.row_h),
    ));
}

/// Zeile eines Symbols mit oberer Kante `y`.
fn row_scene(l: &SidebarLayout, row: &SidebarRow, y: i64, hover: bool, scene: &mut Scene) {
    let (inner_x, inner_w, right) = (l.inner_x(), l.inner_w(), l.right());
    if row.current || hover {
        let inset = (6.0 * l.scale).round() as i64;
        let rect = ui::inset(
            (inner_x, y, inner_w, l.row_h),
            inset,
            l.scale.round() as i64,
        );
        ui::surface(
            scene,
            rect,
            l.scale,
            7.0,
            if row.current {
                Ink::ActiveCell
            } else {
                Ink::HoverBack
            },
        );
        if row.current {
            ui::surface(
                scene,
                (
                    inner_x + inset,
                    y + l.pad_y,
                    (2.5 * l.scale).round() as i64,
                    l.box_h,
                ),
                l.scale,
                1.5,
                Ink::Accent,
            );
        }
    }
    let top = y + l.pad_y;
    let row_clip = area(inner_x, y, inner_w, l.row_h);
    // Kurs und Symbol stehen in Zeichen ab dem rechten Rand: die Spalte der
    // Änderung, ein Zeichen Abstand, der Kurs, ein Zeichen Abstand. Jeder
    // linke Rand wird einmal über die ganze Strecke gerundet; aufgerundete
    // Teile summiert fehlte bei Faktor 1 ein Pixel, und ein Symbol, das genau
    // passt (`GLD*10+5` neben `3005.00`), endete mit `…` (Bildprüfung
    // Formeln). Ein Text breiter als die Spalte der Änderung, etwa
    // `P -12.3%`, schiebt den Kurs nach links, statt ihn zu verdecken.
    let chars = |t: &str| t.chars().count();
    let price_from = chars(&row.change).max(CHANGE_CHARS) + 1 + chars(&row.price);
    let price_left = right - l.chars_width(price_from);
    // Das Symbol endet ein Zeichen vor dem Kurs; ein langes (etwa eine
    // Formel) wird gekürzt und endet mit `…`. Verglichen wird gebrochen,
    // der Ausschnitt endet am ersten ganzen Pixel dahinter.
    let symbol_left = inner_x + l.pad_x + (NOTE_WIDTH * l.scale).round() as i64;
    // Dazu ein Hauch gegen Rundungsfehler der Gleitkommazahlen, wenn die
    // Zeichen die Leiste genau füllen.
    let room = (right - symbol_left) as f64 - l.chars_exact(price_from + 1) + 1e-6;
    let symbol_clip = area(
        inner_x,
        y,
        symbol_left + room.ceil() as i64 - inner_x,
        l.row_h,
    );
    let style = if row.current {
        TextStyle::Crosshair
    } else {
        TextStyle::Normal
    };
    let symbol = shortened(&row.symbol, room, |t| l.metrics.width(t, l.scale));
    scene
        .labels
        .extend(label(&symbol, symbol_left, top, style, symbol_clip));
    if row.held {
        scene.labels.extend(label(
            HELD_MARK,
            symbol_left + l.text_width(&symbol) + l.chars_width(1) / 2,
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
    let change_width = l.text_width(&row.change);
    let change_left = right - change_width;
    if !row.stale && row.change.ends_with('%') && row.direction != Direction::Flat {
        let extra = (5.0 * l.scale).round() as i64;
        let dy = (3.0 * l.scale).round() as i64;
        let width = change_width.max(l.chars_width(CHANGE_CHARS));
        ui::surface(
            scene,
            (
                right - width - extra,
                top - dy,
                width + 2 * extra,
                l.box_h + 2 * dy,
            ),
            l.scale,
            6.0,
            Ink::Change(row.direction),
        );
    }
    let change_style = match row.direction {
        _ if row.stale => TextStyle::Normal,
        Direction::Up => TextStyle::Up,
        Direction::Down => TextStyle::Down,
        Direction::Flat => TextStyle::Normal,
    };
    scene
        .labels
        .extend(label(&row.change, change_left, top, change_style, row_clip));
}

/// `text`, wenn sein Kasten in `room` passt; sonst so viele Zeichen wie
/// passen und `…` (mindestens ein Zeichen). `width` misst in derselben
/// Einheit wie `room`, ganze oder gebrochene Pixel.
pub(crate) fn shortened<W: PartialOrd>(text: &str, room: W, width: impl Fn(&str) -> W) -> String {
    if width(text) <= room {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 1 {
        n -= 1;
        let short: String = chars[..n].iter().collect::<String>() + "…";
        if width(&short) <= room {
            return short;
        }
    }
    chars.first().map_or_else(String::new, |c| format!("{c}…"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
                ("Tag in %", TextStyle::Normal),
                ("Depot", TextStyle::Strong),
                ("1", TextStyle::Normal),
                ("SPY", TextStyle::Normal),
                ("598.12", TextStyle::Strong),
                ("+0.41%", TextStyle::Up),
                ("Indizes", TextStyle::Strong),
                ("3", TextStyle::Normal),
            ]
        );
        // Je Eintrag eine Zeile gleicher Höhe.
        let top = |text: &str| i64::from(find(&scene, text).top);
        assert_eq!(top("Depot"), l.header_h() + l.pad_y);
        assert_eq!(top("SPY"), l.header_h() + l.row_h + l.pad_y);
        assert_eq!(top("Indizes"), l.header_h() + 2 * l.row_h + l.pad_y);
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
        assert_eq!(lines, [l.header_h() - 1, l.header_h() + 2 * l.row_h]);
        // Klicks treffen Kopfzeilen wie Symbole.
        let h = l.row_h as f64;
        assert_eq!(l.row_at(1000.0, h * 2.5, list.len(), 0), Some(0));
        assert_eq!(l.row_at(1000.0, h * 4.5, list.len(), 0), Some(2));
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
            assert_eq!((y, bh), (l.header_h() + l.row_h + l.pad_y, l.box_h));
        }
    }

    #[test]
    fn a_long_group_title_stops_before_its_count() {
        let l = SidebarLayout::new(1200, 700, 1.0, METRICS).unwrap();
        let mut scene = Scene::default();
        let list = [header("Eine sehr lange Gruppe", 12, false, false)];
        sidebar_scene(&l, "W", &list, 0, None, &mut scene);
        let title = find(&scene, "Eine sehr lange Gruppe");
        let count = find(&scene, "12");
        assert!(clip_end(title) < i64::from(count.left));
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
                ("Tag in %", TextStyle::Normal),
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
            .filter(|o| o.ink == Ink::ActiveCell)
            .collect();
        assert_eq!(back.len(), 1);
        assert_eq!(i64::from(back[0].y), l.header_h() + l.row_h + 1);
        assert!(
            scene
                .overlays
                .iter()
                .any(|o| o.ink == Ink::Change(Direction::Down))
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
            assert!(scene.labels.last().unwrap().text.contains("Depot"));
            let scroll = scene
                .overlays
                .iter()
                .find(|o| o.ink == Ink::Crosshair)
                .unwrap();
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
        let symbol = find(&scene, "BRK.B@NYSEXYZ");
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
        // 12 Zeichen Symbol, ein Zeichen Abstand, 7 Zeichen Kurs, ein Zeichen
        // Abstand und 7 Zeichen Spalte der Änderung: genau die 28 Zeichen
        // der Leiste. Bei Faktor 1 fehlte durch das Aufrunden jedes Teils
        // ein Pixel, und `GLD*10+5` endete mit `…` (Bildprüfung Formeln).
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (w, h) = ((1200.0 * scale) as u32, (700.0 * scale) as u32);
            let l = SidebarLayout::new(w, h, scale, METRICS).unwrap();
            let mut fits = row("GLD*10+50000", false);
            fits.price = "3005.00".into();
            let mut scene = Scene::default();
            sidebar_scene(&l, "W", &entries([fits.clone()]), 0, None, &mut scene);
            let (symbol, price) = (&scene.labels[4], &scene.labels[5]);
            assert_eq!(symbol.text, "GLD*10+50000", "{scale}");
            // Ganz im Ausschnitt, der vor dem Kurs endet, und fast ein
            // Zeichen Abstand zum Kurs.
            let end = f64::from(symbol.left) + METRICS.width(&symbol.text, scale);
            assert!(end <= clip_end(symbol) as f64, "{scale}");
            assert!(clip_end(symbol) < i64::from(price.left), "{scale}");
            let gap = f64::from(price.left) - end;
            assert!(gap > METRICS.advance * scale - 1.0, "{scale}: {gap}");
            // Der Kurs bleibt rechts in seiner Spalte, ein Zeichen vor der
            // Spalte der Änderung, auf einen Pixel genau.
            let price_end = f64::from(price.left) + METRICS.width(&price.text, scale);
            let column = (l.x0 + l.width - l.pad_x) as f64 - METRICS.width("1234567 ", scale);
            assert!(
                (price_end - column).abs() < 1.0,
                "{scale}: {price_end} {column}"
            );
            // Ein Zeichen mehr passt nicht.
            let mut long = fits;
            long.symbol = "GLD*10+500000".into();
            let mut scene = Scene::default();
            sidebar_scene(&l, "W", &entries([long]), 0, None, &mut scene);
            assert_eq!(scene.labels[4].text, "GLD*10+5000…", "{scale}");
        }
    }

    #[test]
    fn shortening_also_works_with_fractional_widths() {
        let width = |t: &str| 7.8 * t.chars().count() as f64;
        assert_eq!(shortened("GLD*10+5", 63.2, width), "GLD*10+5");
        assert_eq!(shortened("GLD*10+5", 62.0, width), "GLD*10…");
    }
}
