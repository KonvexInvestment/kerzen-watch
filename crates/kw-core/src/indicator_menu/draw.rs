//! Darstellung mit derselben Schrift, Palette und Vektorpipeline wie
//! Kopfleiste und Watchlist. Keine Schriftzeichen für die Aktionssymbole.

use super::{Filter, Hit, INDICATORS_LABEL, IndicatorMenuLayout, SWITCH_AREA, UiBox};
use crate::indicators::{Category, Indicator, MAX_INDICATORS, Place};
use crate::topbar::{area, push_ui_line};
use crate::ui::{self, Control};
use crate::{DrawingColor, Face, Fill, Ink, Scene, TextStyle};

/// Symbol in der Farbe des starken Texts.
const BRIGHT: Ink = Ink::Drawing(DrawingColor::Gray);

pub(super) fn library(l: &IndicatorMenuLayout, hover: Option<Hit>, scene: &mut Scene) {
    let (w, h) = l.window;
    let clip = area(0, 0, i64::from(w), i64::from(h));
    let (w, h) = (w as f32, h as f32);
    scene.fills.push(Fill {
        points: [(0., 0.), (w, 0.), (w, h), (0., h)],
        ink: Ink::Background,
        alpha: 150,
        clip,
    });
    ui::popup(scene, l.bounds, l.scale);
    let mut p = Painter { l, hover, scene };
    if l.state.editor.is_some() {
        p.editor();
    } else {
        p.catalog();
    }
    for &(r, hit) in &l.targets {
        p.control(r, hit);
    }
}

struct Painter<'a> {
    l: &'a IndicatorMenuLayout,
    hover: Option<Hit>,
    scene: &'a mut Scene,
}

impl Painter<'_> {
    fn surface(&mut self, r: UiBox, ink: Ink, radius: f64) {
        ui::surface(self.scene, self.l.rect(r), self.l.scale, radius, ink);
    }

    fn text(&mut self, r: UiBox, value: &str, face: Face, style: TextStyle) {
        ui::text(
            self.scene,
            self.l.rect(r),
            i64::from(self.l.metrics.box_height(self.l.scale)),
            value,
            face,
            style,
        );
    }

    /// Zeichen, die sicher in `width` passen. Proportionale UI-Schrift:
    /// kw-render prüft die Breiten mit den ausgelieferten Schriften, auch
    /// die Auslassungspunkte brauchen Platz.
    fn limit(width: i64, face: Face) -> usize {
        let advance = match face {
            Face::Caption => 6.2,
            Face::Title => 8.65,
            _ => 7.1,
        };
        ((width - 6) as f64 / advance).floor().max(0.0) as usize
    }

    fn fitted(&mut self, r: UiBox, text: &str, face: Face, style: TextStyle) {
        let limit = Self::limit(r.2, face);
        if text.chars().count() > limit && limit > 1 {
            let t: String = text.chars().take(limit - 1).chain(['…']).collect();
            self.text(r, &t, face, style);
        } else {
            self.text(r, text, face, style);
        }
    }

    /// Pfad in logischen Pixeln relativ zur Mitte der Schaltfläche.
    fn path(&mut self, r: UiBox, points: &[(f64, f64)], ink: Ink, width: f64) {
        let (x, y, w, h) = self.l.rect(r);
        let (cx, cy) = (x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.);
        let s = self.l.scale;
        for pair in points.windows(2) {
            let [(a, b), (c, d)] = pair else {
                unreachable!()
            };
            push_ui_line(
                self.scene,
                cx + a * s,
                cy + b * s,
                cx + c * s,
                cy + d * s,
                (width * s).max(1.) as f32,
                ink,
                area(x, y, w, h),
            );
        }
    }

    /// Umriss, gewählt gefüllt (aus ineinander liegenden Linienzügen).
    fn star(&mut self, r: UiBox, ink: Ink, filled: bool) {
        let rings: &[(f64, f64)] = if filled {
            &[(1., 1.4), (0.7, 2.6), (0.35, 2.6), (0.1, 2.)]
        } else {
            &[(1., 1.3)]
        };
        for &(size, width) in rings {
            let points: [_; 11] = std::array::from_fn(|i| {
                let radius = size * if i % 2 == 0 { 7.4 } else { 3.5 };
                let (sin, cos) = (std::f64::consts::PI * i as f64 / 5.).sin_cos();
                (radius * sin, -radius * cos)
            });
            self.path(r, &points, ink, width);
        }
    }

    fn cross(&mut self, r: UiBox, ink: Ink) {
        self.path(r, &[(-4.5, -4.5), (4.5, 4.5)], ink, 1.7);
        self.path(r, &[(-4.5, 4.5), (4.5, -4.5)], ink, 1.7);
    }

    fn check(&mut self, r: UiBox, ink: Ink) {
        self.path(r, &[(-5., 0.), (-1., 4.), (6., -4.)], ink, 1.8);
    }

    fn catalog(&mut self) {
        let l = self.l;
        let (w, h, nav) = (l.w, l.h, l.side);
        if w >= 494 || l.header == 84 {
            self.text(
                (19, 0, 155, if l.header == 84 { 40 } else { l.header }),
                INDICATORS_LABEL,
                Face::Title,
                TextStyle::Strong,
            );
        }
        self.surface((1, l.header - 1, w - 2, 1), Ink::Axis, 0.);
        if nav > 0 {
            self.surface((nav, l.header, 1, h - l.header - 2), Ink::Axis, 0.);
        }
        if l.total == 0 {
            let (title, help) = if !l.state.query.is_empty() {
                ("Keine Treffer", "Anderen Namen oder andere Werte versuchen")
            } else if l.state.filter == Filter::Favorites {
                (
                    "Noch keine Favoriten",
                    "Der Stern merkt einen Indikator hier vor",
                )
            } else {
                (
                    "Keine aktiven Indikatoren",
                    "Unter „Alle“ einen Indikator einschalten",
                )
            };
            let cy = (l.row_top + h - l.footer) / 2;
            self.text(
                (nav + 8, cy - 22, w - nav - 16, 22),
                title,
                Face::Button,
                TextStyle::Strong,
            );
            self.text(
                (nav + 8, cy, w - nav - 16, 22),
                help,
                Face::Button,
                TextStyle::Normal,
            );
        }
        let y = h - l.footer;
        let pages = l.total > l.capacity;
        let right = if pages { 84 } else { 14 };
        let hint_w = w - nav - right - 122;
        let hint = if let Some(note) = l.state.note {
            note
        } else if let Some(note) = l.state.mark.and_then(|m| l.notice(m)) {
            note
        } else if let Some(i) = self.hover.and_then(Hit::row) {
            match self.hover {
                Some(Hit::Favorite(_)) if l.state.favorites.contains(i) => {
                    "Aus Favoriten entfernen"
                }
                Some(Hit::Favorite(_)) => "Zu Favoriten hinzufügen",
                Some(Hit::Configure(_)) => "Werte ändern",
                _ if l.chosen.contains(&i) => "Aus dem Chart entfernen",
                _ if l.chosen.len() >= MAX_INDICATORS => "Zuerst einen Indikator entfernen",
                _ => "Im Chart anzeigen",
            }
        } else {
            ""
        };
        let style = if l.state.note.is_some() {
            TextStyle::Down
        } else {
            TextStyle::Normal
        };
        if l.state.note.is_some() && hint_w < 250 {
            self.text(
                (nav + 10, y, w - nav - right - 10, l.footer),
                hint,
                Face::Caption,
                style,
            );
        } else {
            self.fitted((nav + 18, y, hint_w, l.footer), hint, Face::Caption, style);
            let page = if pages {
                format!("{}–{} von {}", l.first + 1, l.first + l.capacity, l.total)
            } else if l.state.query.is_empty() {
                String::new()
            } else {
                format!("{} Treffer", l.total)
            };
            self.text(
                (w - right - 100, y, 100, l.footer),
                &page,
                Face::Button,
                TextStyle::Faint,
            );
        }
        if pages {
            let height = l.row_height * l.capacity as i64;
            let thumb = (height * l.capacity as i64 / l.total as i64).max(12);
            let top = l.row_top + (height - thumb) * l.first as i64 / (l.total - l.capacity) as i64;
            self.surface((w - 6, top, 3, thumb), Ink::LabelBack, 1.5);
        }
    }

    fn editor(&mut self) {
        let l = self.l;
        let Some(editor) = &l.state.editor else {
            return;
        };
        let (w, h) = (l.w, l.h);
        let info = editor.original.info();
        let head = (50, 0, w - 100, l.header);
        let title = if info.title.chars().count() <= Self::limit(head.2, Face::Title) {
            info.title
        } else {
            info.short
        };
        self.text(head, title, Face::Title, TextStyle::Strong);
        self.surface((1, l.header - 1, w - 2, 1), Ink::Axis, 0.);
        let full = l.header > 38;
        if full {
            self.fitted(
                (22, l.header, w - 44, 44),
                info.description,
                Face::Body,
                TextStyle::Normal,
            );
        }
        for (i, p) in editor.original.parameters().iter().enumerate() {
            let y = l.row_top + l.row_height * i as i64;
            let x = if full { 22 } else { 12 };
            self.text(
                (x, y, 106, l.row_height),
                p.name,
                Face::Body,
                TextStyle::Strong,
            );
            if w > 414 {
                let bounds = format!("{} bis {}", p.format(p.min), p.format(p.max));
                self.text(
                    (138, y, w - 320, l.row_height),
                    &bounds,
                    Face::Caption,
                    TextStyle::Faint,
                );
            }
        }
        let top = l.row_top + l.row_height * editor.fields.len() as i64;
        let message = editor.error().or_else(|| l.state.note.map(str::to_string));
        let style = if message.is_some() {
            TextStyle::Down
        } else {
            TextStyle::Faint
        };
        let preview = message
            .or_else(|| {
                let command = editor.value()?.command();
                Some(format!("Direkt im Chart tippen: {command}"))
            })
            .unwrap_or_default();
        let left = if full { 22 } else { 12 };
        self.text(
            (left, top, w - left - 10, h - l.footer - top),
            &preview,
            Face::Caption,
            style,
        );
        self.surface((1, h - l.footer, w - 2, 1), Ink::Axis, 0.);
    }

    fn search(&mut self, r: UiBox) {
        let (x, y, w, h) = r;
        let l = self.l;
        let s = l.scale;
        // Getippt wird immer hier hinein, das Feld hat also stets den Fokus.
        ui::field(self.scene, l.rect(r), s, true);
        let icon = (x + 4, y, 28, h);
        let (ix, iy, iw, ih) = l.rect(icon);
        let center = (
            ix as f64 + iw as f64 / 2. - s,
            iy as f64 + ih as f64 / 2. - s,
        );
        ui::ring(
            self.scene,
            center,
            5.2 * s,
            1.6 * s,
            Ink::Icon,
            area(ix, iy, iw, ih),
        );
        self.path(icon, &[(3., 3.), (6.5, 6.5)], Ink::Icon, 1.6);
        if l.state.query.is_empty() {
            let hint = if w > 356 {
                "Name oder Kürzel suchen, etwa SMA 50"
            } else {
                "Indikator suchen"
            };
            self.text((x + 34, y, w - 40, h), hint, Face::Body, TextStyle::Faint);
        } else {
            let room = w - 72;
            let visible = (room as f64 / l.metrics.advance).floor() as usize;
            let text: String = l
                .state
                .query
                .chars()
                .skip(l.state.query.chars().count().saturating_sub(visible))
                .collect();
            self.text((x + 34, y, room, h), &text, Face::Mono, TextStyle::Strong);
            let caret = x + 36 + l.metrics.box_width(&text, 1.) as i64;
            self.surface((caret, y + (h - 16) / 2, 1, 16), Ink::Accent, 0.);
        }
    }

    fn filter(&mut self, r: UiBox, f: Filter, hover: bool) {
        let l = self.l;
        let active = f == l.state.filter;
        let (x, y, w, h) = r;
        let control = Control::choice(active);
        let style = control.style(hover);
        if let Some(back) = control.back(hover) {
            self.surface(r, back, ui::CONTROL_RADIUS);
        }
        let n = l.state.count(f, &l.chosen);
        if l.side == 0 {
            let title = if f == Filter::Active {
                format!("Aktiv {n}")
            } else {
                f.name().to_owned()
            };
            self.text(
                r,
                &title,
                if w < 90 { Face::Tool } else { Face::Button },
                style,
            );
            return;
        }
        let icon = (x + 5, y, 27, h);
        let ink = if active || hover { BRIGHT } else { Ink::Icon };
        match f {
            Filter::All => {
                for dx in [-4, 4] {
                    for dy in [-4, 4] {
                        self.surface((x + 16 + dx, y + h / 2 - 3 + dy, 5, 5), ink, 1.);
                    }
                }
            }
            Filter::Active => self.check(icon, ink),
            Filter::Favorites => self.star(icon, ink, false),
            Filter::Category(Category::Trend) => self.path(
                icon,
                &[(-7., 5.), (-2., -1.), (1., 2.), (7., -6.)],
                ink,
                1.6,
            ),
            Filter::Category(Category::Momentum) => self.path(
                icon,
                &[
                    (-8., 1.),
                    (-5., 1.),
                    (-2., -6.),
                    (2., 6.),
                    (5., -1.),
                    (8., -1.),
                ],
                ink,
                1.5,
            ),
            Filter::Category(Category::Volatility) => {
                for sign in [-1., 1.] {
                    self.path(
                        icon,
                        &[(-7., sign * 3.), (-1., sign * 6.), (7., sign * 2.)],
                        ink,
                        1.5,
                    );
                }
            }
            Filter::Category(Category::Volume) => {
                for (dx, top) in [(-6., 1.), (-2., -5.), (2., -1.), (6., -7.)] {
                    self.path(icon, &[(dx, top), (dx, 6.)], ink, 2.2);
                }
            }
            Filter::Category(Category::Levels) => {
                for (dy, end) in [(-5., 4.), (0., 7.), (5., 1.)] {
                    self.path(icon, &[(-7., dy), (end, dy)], ink, 1.6);
                }
            }
        }
        self.text((x + 38, y, w - 80, h), f.name(), Face::Body, style);
        // „Aktiv“ zeigt zugleich, wie viele Plätze der Chart hat.
        let count = if f == Filter::Active {
            format!("{n} / {MAX_INDICATORS}")
        } else {
            n.to_string()
        };
        self.text(
            (x + w - 42, y, 38, h),
            &count,
            Face::Button,
            if active {
                TextStyle::Normal
            } else {
                TextStyle::Faint
            },
        );
    }

    /// Name und Erklärung links, Kürzel und Ort zurückgenommen, rechts der
    /// Schalter als einziges Zeichen für „im Chart“.
    fn row(&mut self, r: UiBox, entry: Indicator) {
        let l = self.l;
        let (x, y, w, h) = r;
        let active = l.chosen.contains(&entry);
        let hovered = self.hover.and_then(Hit::row) == Some(entry);
        if hovered || l.state.mark == Some(entry) {
            self.surface(ui::inset(r, 0, 1), Ink::HoverBack, ui::ROW_RADIUS);
        }
        let info = entry.info();
        let variants = l.state.variants(&l.chosen, entry);
        let varied = active && variants > 1;
        let place = if varied {
            format!("{variants} Varianten")
        } else if entry.place() == Place::Pane {
            "eigene Fläche".into()
        } else {
            "im Chart".into()
        };
        let notice = l.notice(entry);
        let caption = match notice {
            Some(_) if active => TextStyle::Drawing(DrawingColor::Amber),
            _ => TextStyle::Normal,
        };
        let tx = x + 42;
        if w >= 550 && h >= 43 {
            const CODE_WIDTH: i64 = 84;
            // Auch ohne Werte an derselben Stelle, damit die Spalte steht.
            let code = x + w - SWITCH_AREA - l.parameter_width() - CODE_WIDTH;
            let room = code - tx - 8;
            let top = y + (h - 37) / 2;
            self.fitted(
                (tx, top, room, 20),
                info.title,
                Face::Body,
                TextStyle::Strong,
            );
            self.fitted(
                (tx, top + 20, room, 17),
                notice.unwrap_or(info.description),
                Face::Caption,
                caption,
            );
            self.text(
                (code, top, CODE_WIDTH - 4, 20),
                info.short,
                Face::Body,
                TextStyle::Normal,
            );
            self.text(
                (code, top + 20, CODE_WIDTH - 4, 17),
                &place,
                Face::Caption,
                TextStyle::Faint,
            );
        } else {
            let end = x + w
                - SWITCH_AREA
                - if entry.parameters().is_empty() {
                    0
                } else {
                    l.parameter_width()
                };
            let room = end - tx;
            if h >= 40 {
                let top = y + (h - 36) / 2;
                self.fitted(
                    (tx, top, room, 19),
                    info.title,
                    Face::Body,
                    TextStyle::Strong,
                );
                let text = match notice {
                    Some(notice) if varied => format!("{place} · {notice}"),
                    Some(notice) => notice.to_owned(),
                    None => format!("{} · {place}", info.short),
                };
                self.fitted((tx, top + 19, room, 17), &text, Face::Caption, caption);
            } else {
                // Eine Zeile: Das Kürzel hält ähnliche Namen auseinander.
                let text = if info.title.chars().count() <= Self::limit(room, Face::Body) {
                    info.title.to_owned()
                } else {
                    format!("{}  {}", info.short, info.title)
                };
                // Der Schalter entfernt alle Varianten, ihre Zahl bleibt
                // deshalb auch hier stehen.
                let count = if varied {
                    ui::ui_width(&place, Face::Caption).ceil() as i64 + 8
                } else {
                    0
                };
                self.fitted(
                    (tx, y, room - count, h),
                    &text,
                    Face::Body,
                    TextStyle::Strong,
                );
                if varied {
                    self.text(
                        (end - count + 4, y, count, h),
                        &place,
                        Face::Caption,
                        caption,
                    );
                }
            }
        }
        let switch = l.rect((x + w - 40, y, 30, h));
        ui::switch(self.scene, switch, l.scale, active);
    }

    fn control(&mut self, r: UiBox, hit: Hit) {
        let (x, y, w, h) = r;
        let l = self.l;
        let hover = self.hover == Some(hit);
        let ink = if hover { BRIGHT } else { Ink::Icon };
        match hit {
            Hit::Close | Hit::Clear | Hit::Back => {
                if hover {
                    self.surface(ui::inset(r, 2, 2), Ink::HoverBack, 5.);
                }
                if hit == Hit::Back {
                    self.path(r, &[(3., -6.), (-3., 0.), (3., 6.)], ink, 1.7);
                } else {
                    self.cross(r, ink);
                }
            }
            Hit::Filter(f) => self.filter(r, f, hover),
            Hit::Search => self.search(r),
            Hit::Page(by) => {
                let can = if by < 0 {
                    l.first > 0
                } else {
                    l.first + l.capacity < l.total
                };
                if hover && can {
                    self.surface(r, Ink::HoverBack, ui::ROW_RADIUS);
                }
                let dy = 2.5 * f64::from(by);
                self.path(
                    r,
                    &[(-5., -dy), (0., dy), (5., -dy)],
                    if can { ink } else { Ink::Edge },
                    1.7,
                );
            }
            Hit::Favorite(i) => {
                let on = l.state.favorites.contains(i);
                if hover {
                    self.surface(r, Ink::ActiveCell, ui::ROW_RADIUS);
                }
                let ink = if on || hover { BRIGHT } else { Ink::Crosshair };
                self.star(r, ink, on);
            }
            Hit::Toggle(i) => self.row(r, i),
            Hit::Configure(i) => {
                if hover {
                    self.surface(ui::inset(r, 0, 1), Ink::ActiveCell, ui::CONTROL_RADIUS);
                }
                // Keine abgeschnittenen Zahlen. Falls selbst die kurze
                // Form nicht passt, zeigt der Editor alle Werte.
                let args = i.arguments();
                let width = |t: &String| {
                    let digits = t.chars().filter(char::is_ascii_digit).count();
                    8.5 * digits as f64 + 4.2 * (t.len() - digits) as f64
                };
                let text = [", ", " "]
                    .into_iter()
                    .map(|sep| args.join(sep))
                    .find(|t| width(t) <= (w - 29) as f64)
                    .unwrap_or_else(|| "Werte".into());
                let icon = (x + w - 26, y, 23, h);
                let style = Control::Quiet.style(hover);
                self.text((x + 3, y, w - 29, h), &text, Face::Button, style);
                for (dy, dx) in [(-3., -2.), (3., 2.)] {
                    self.path(icon, &[(-6., dy), (6., dy)], ink, 1.4);
                    self.path(icon, &[(dx, dy - 1.5), (dx, dy + 1.5)], ink, 2.4);
                }
            }
            Hit::Field(index) => {
                let Some(e) = &l.state.editor else { return };
                let focus = e.focus == index;
                ui::field(self.scene, l.rect(r), l.scale, focus);
                if focus && e.selected {
                    self.surface(ui::inset(r, 4, 4), Ink::ActiveCell, 4.);
                }
                self.text(r, &e.fields[index], Face::Button, TextStyle::Strong);
            }
            Hit::Adjust(_, by) => {
                if hover {
                    self.surface(r, Ink::HoverBack, ui::CONTROL_RADIUS);
                }
                self.path(r, &[(-5., 0.), (5., 0.)], ink, 1.6);
                if by > 0 {
                    self.path(r, &[(0., -5.), (0., 5.)], ink, 1.6);
                }
            }
            Hit::Reset | Hit::Apply | Hit::AddAnother => {
                let Some(e) = &l.state.editor else { return };
                let control = match hit {
                    Hit::Apply if e.value().is_some() => Control::Primary,
                    Hit::Apply => Control::Disabled,
                    _ => Control::Quiet,
                };
                let title = match hit {
                    Hit::Reset if w > 100 => "Standardwerte",
                    Hit::Reset => "Standard",
                    Hit::AddAnother if w > 150 => "Zusätzlich hinzufügen",
                    Hit::AddAnother => "Als weitere",
                    _ if l.chosen.contains(&e.original) => "Übernehmen",
                    _ => "Hinzufügen",
                };
                let line = i64::from(l.metrics.box_height(l.scale));
                ui::button(self.scene, l.rect(r), line, l.scale, title, control, hover);
            }
        }
    }
}
