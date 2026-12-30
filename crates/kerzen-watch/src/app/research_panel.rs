//! Notizen eines Tickers im Fenster. Nur eine sichtbare Notiz wird auf
//! Änderungen geprüft. Der Umbruch bleibt pro Breite und Fassung erhalten.
use super::panel::{Action, Canvas, Control, Hits, PAD, REACH, box_to, contains};
use super::*;
use crate::research::{self, Ticker};
use kw_core::{Face, Ink, Scene, topbar::UiBox, ui};

/// Kleine Seite mit zwei Textzeilen, ohne Notiz blasser und mit Plus.
/// Vollständig gezeichnet, kein Systemfont.
pub(super) fn note_icon(scene: &mut Scene, rect: UiBox, scale: f64, hover: bool, filled: bool) {
    let (x, y, w, h) = rect;
    let px = |n: f64| (n * scale).round().max(1.) as i64;
    let ink = match (hover, filled) {
        (true, _) => Ink::Crosshair,
        (false, true) => Ink::Icon,
        (false, false) => Ink::Edge,
    };
    let (left, top) = (x + (w - px(12.)) / 2, y + (h - px(15.)) / 2);
    if hover {
        ui::surface(
            scene,
            (x, y + (h - px(23.)) / 2, w, px(23.)),
            scale,
            ui::ROW_RADIUS,
            Ink::HoverBack,
        );
    }
    ui::outlined(
        scene,
        (left, top, px(12.), px(15.)),
        scale,
        2.,
        Ink::PanelBack,
        ink,
    );
    if !filled {
        ui::surface(
            scene,
            (left + px(3.), top + px(7.), px(6.), px(1.)),
            scale,
            0.,
            ink,
        );
        ui::surface(
            scene,
            (left + px(5.5), top + px(4.5), px(1.), px(6.)),
            scale,
            0.,
            ink,
        );
        return;
    }
    for (dy, len) in [(5., 6.), (9., 4.)] {
        ui::surface(
            scene,
            (left + px(3.), top + px(dy), px(len), px(1.)),
            scale,
            0.,
            ink,
        );
    }
}

/// Ein Rechtsklick gilt für die ganze sichtbare Zeile. Die Zuordnung stammt
/// wie beim Linksklick auf das Blatt aus dem zuletzt gezeichneten Bild.
pub(super) fn note_for_row(
    layout: &SidebarLayout,
    hits: &Hits,
    mouse: Option<(f64, f64)>,
) -> Option<Action> {
    let (x, y) = mouse?;
    if !layout.contains(x) {
        return None;
    }
    hits.buttons
        .iter()
        .find_map(|&((_, top, _, h), ref action)| {
            (top as f64..(top + h) as f64)
                .contains(&y)
                .then(|| action.clone())
        })
}

pub(super) fn sidebar_notes(
    layout: &SidebarLayout,
    list: &Watchlist,
    slots: &[Slot],
    index: &research::Index,
    first: usize,
    mouse: Option<(f64, f64)>,
    scene: &mut Scene,
) -> Hits {
    let mut hits = Hits::default();
    for (k, &slot) in slots
        .iter()
        .skip(first)
        .take(layout.visible_rows(slots.len()))
        .enumerate()
    {
        let Some(ticker) = list.item_at(slot).and_then(Ticker::from_item) else {
            continue;
        };
        let rect = layout.note_field(k);
        note_icon(
            scene,
            rect,
            layout.scale,
            contains(rect, mouse),
            index.contains(&ticker),
        );
        hits.buttons.push((rect, Action::Research(ticker)));
    }
    hits
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Company,
    Heading,
    Text,
    Source(usize),
    Gap,
}

impl Kind {
    fn face(self) -> Face {
        match self {
            Self::Company | Self::Heading => Face::Title,
            _ => Face::Body,
        }
    }
}

pub(super) struct Research {
    ticker: Ticker,
    document: Result<Option<String>, &'static str>,
    pub market_first: Option<usize>,
    width: i64,
    rows: Vec<(Kind, String)>,
    message: Option<&'static str>,
    check_at: Instant,
}

impl Research {
    pub fn new(ticker: Ticker, market_first: Option<usize>) -> Self {
        let document = ticker.load();
        Self {
            ticker,
            document,
            market_first,
            width: 0,
            rows: Vec::new(),
            message: None,
            check_at: Instant::now() + Duration::from_secs(2),
        }
    }

    #[cfg(test)]
    pub fn example() -> Self {
        Self {
            ticker: Ticker::from_item(&Item::parse("ALFA").unwrap()).unwrap(),
            document: Ok(Some("# Beispielunternehmen\nStand 01.01.2026\n\n## Bull Case\nLangfristige Aufträge sichern die Auslastung. Wenn die Kunden mehr Leistungen je Standort abrufen, steigen die Erlöse schneller als die Kosten.\n\n## Bear Case\nNeue Kapazitäten kosten Geld, bevor die ersten Umsätze fließen. Verzögerungen beim Anschluss erhöhen den Finanzierungsbedarf.\n\n## Prüfpunkte\nWie schnell werden Aufträge zu Umsatz? Wie viel Geld bleibt nach Investitionen übrig?\n\n## Quellen\n[Geschäftsbericht](https://example.org/bericht)\n[Quartalszahlen](https://example.org/quartal)".into())),
            market_first: None,
            width: 0,
            rows: Vec::new(),
            message: None,
            check_at: Instant::now() + Duration::from_secs(2),
        }
    }

    fn update(&mut self, fresh: Result<Option<String>, &'static str>) -> bool {
        if self.document == fresh {
            return false;
        }
        self.document = fresh;
        self.width = 0;
        self.message = None;
        true
    }

    pub fn reload(&mut self) {
        self.message = None;
        self.update(self.ticker.load());
    }

    /// Neben dem Editor kann die App sichtbar bleiben, ohne je den Fokus
    /// zu wechseln. Die übrigen Notizen und die Kursabos bleiben unberührt.
    pub fn check(&mut self, now: Instant) -> (Instant, bool) {
        if now < self.check_at {
            return (self.check_at, false);
        }
        self.check_at = now + Duration::from_secs(2);
        (self.check_at, self.update(self.ticker.load()))
    }

    pub fn edit(&mut self) {
        let result = self.ticker.edit();
        self.reload();
        self.message = result.err();
    }

    pub fn link(&mut self, n: usize) {
        let Some(line) = self
            .document
            .as_ref()
            .ok()
            .and_then(|d| d.as_ref())
            .and_then(|s| s.lines().nth(n))
        else {
            return;
        };
        self.message = research::open_source(line.trim()).err();
    }

    fn layout(&mut self, width: i64) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.rows.clear();
        let fallback;
        let raw = match &self.document {
            Ok(Some(s)) if !s.trim().is_empty() => s.as_str(),
            Ok(_) => {
                "## Bull Case\nWelche Entwicklung spricht für das Unternehmen?\n## Bear Case\nWelche Annahme könnte sich als falsch erweisen?\n## Prüfpunkte\nWelche Zahlen und Ereignisse entscheiden zwischen beiden Szenarien?"
            }
            Err(e) => {
                fallback = format!("## Vorschau nicht verfügbar\n{e}");
                &fallback
            }
        };
        let mut fonts = kw_render::text::font_system();
        for (index, line) in raw.lines().enumerate() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            let link;
            let (kind, body) = if let Some(h) = line.strip_prefix("## ") {
                if !self.rows.is_empty() {
                    self.rows.push((Kind::Gap, String::new()));
                }
                (Kind::Heading, h)
            } else if let Some(h) = line.strip_prefix("# ") {
                (Kind::Company, h)
            } else if let Some((label, host, _)) = research::source(line) {
                link = format!("{label} ({host})");
                (Kind::Source(index), link.as_str())
            } else {
                (Kind::Text, line)
            };
            for part in kw_render::text::wrap_lines(
                &mut fonts,
                body,
                kind.face(),
                (width - 2 * PAD - 6).max(10) as f32,
            ) {
                self.rows.push((kind, part));
            }
        }
    }

    pub fn draw(&mut self, c: &mut Canvas, first: &mut usize) {
        let w = c.width;
        c.button((w - 34, 10, 28, 28), "×", Action::Close, false);
        let edit = if matches!(self.document, Ok(None)) {
            "Anlegen"
        } else {
            "Bearbeiten"
        };
        let rect = box_to(w - 46 - REACH, 10, 28, edit);
        c.control(rect, edit, Action::EditResearch, Control::Primary);
        let rect = box_to(rect.0 - REACH - 4, 10, 28, "Neu laden");
        c.button(rect, "Neu laden", Action::ReloadResearch, false);
        let room = rect.0 - PAD - 4;
        let long = format!("Notiz zu {}", self.ticker.name());
        let title = if kw_core::ui::ui_width(&long, Face::Title) <= room as f64 {
            &long
        } else {
            self.ticker.name()
        };
        c.fitted((PAD, 6, room, 36), title, Face::Title, TextStyle::Strong);
        c.area((PAD, 48, w - 2 * PAD, 1), Ink::Axis, 0.);
        self.layout(w);
        let empty = matches!(&self.document, Ok(None))
            || matches!(&self.document,Ok(Some(s)) if s.trim().is_empty());
        let banner = self.message.or(if empty {
            Some("Noch keine Notiz. „Anlegen“ öffnet eine Vorlage im Editor.")
        } else {
            None
        });
        let start = if let Some(text) = banner {
            let style = if self.message.is_some() {
                TextStyle::Drawing(kw_core::DrawingColor::Amber)
            } else {
                TextStyle::Normal
            };
            c.fitted((PAD, 52, w - 2 * PAD, 28), text, Face::Caption, style);
            84
        } else {
            58
        };
        let h = 22;
        let visible = ((c.height - 47 - start) / h).max(1) as usize;
        *first = (*first).min(self.rows.len().saturating_sub(visible));
        for (k, (kind, line)) in self.rows.iter().skip(*first).take(visible).enumerate() {
            let y = start + k as i64 * h;
            let row = (PAD, y, w - 2 * PAD, h);
            let style = match *kind {
                Kind::Gap => continue,
                Kind::Company | Kind::Heading => TextStyle::Strong,
                Kind::Text => TextStyle::Normal,
                Kind::Source(n) => {
                    let rect = (REACH, y, w - 2 * REACH, h);
                    if c.target(rect, Action::Source(n)) {
                        c.area(rect, Ink::HoverBack, ui::ROW_RADIUS);
                        TextStyle::Strong
                    } else {
                        TextStyle::Accent
                    }
                }
            };
            c.text(row, line, kind.face(), style);
        }
        let hint = if self.market_first.is_some() {
            "Esc führt zur Marktübersicht."
        } else if w < 600 {
            "Esc führt zum Chart."
        } else {
            "Esc führt zum Chart. Gespeicherte Änderungen erscheinen von selbst."
        };
        c.footer(*first, visible, self.rows.len(), hint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_changed_note_reflows_and_replaces_the_source_links() {
        let mut view = Research::example();
        let width = 620;
        view.layout(width);
        assert!(view.rows.iter().any(|(k, _)| matches!(k, Kind::Source(_))));
        let before = view.check_at - Duration::from_secs(1);
        assert_eq!(view.check(before), (view.check_at, false));
        assert!(!view.update(view.document.clone()));
        assert_eq!(view.width, width);
        assert!(view.update(Ok(Some("# Beispiel\n## Bear Case\nÄnderung".to_owned()))));
        view.layout(width);
        assert!(view.rows.iter().any(|(_, s)| s == "Änderung"));
        assert!(!view.rows.iter().any(|(k, _)| matches!(k, Kind::Source(_))));
        assert!(view.update(Ok(None)));
        view.layout(width);
        assert!(
            view.rows
                .iter()
                .any(|(k, s)| *k == Kind::Heading && s == "Bull Case")
        );
        assert!(
            view.rows
                .iter()
                .any(|(k, s)| *k == Kind::Heading && s == "Bear Case")
        );
    }
}
