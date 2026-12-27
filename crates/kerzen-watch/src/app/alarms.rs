//! Alarmzentrale. Preisquellen und Geometrien aller Fenster werden nur
//! bei geöffneter Zentrale ausgewertet. Das Editieren arbeitet auf einer Kopie.
use super::panel::{Action, Canvas, Page};
use super::*;
use crate::alerts_store::HistoryEntry;
use kw_core::{Alert, AlertTarget, Face, Ink, crosshair::price_format_exact};

pub(super) struct Reading {
    pub price: Option<f64>,
    pub target: Option<f64>,
    pub status: String,
    pub tick: Option<Tick>,
    pub active: bool,
}

impl App {
    pub(super) fn readings(&self) -> HashMap<u64, Reading> {
        let now = Timestamp::now().as_second();
        self.alerts
            .all()
            .iter()
            .map(|a| {
                let symbol = &a.symbol;
                let geoms = geoms_for_symbol(&self.windows, symbol);
                let target = self.alerts.target_price(a.id, &self.drawings, now, &geoms);
                let mut tick = tick_for_symbol(&self.windows, symbol);
                let feed = self.watchlist.alarm_quote(symbol, self.settings.weekend);
                tick = tick.or_else(|| feed.tick.and_then(Tick::of));
                let mut price = feed.price;
                let mut weekend = feed.weekend;
                let mut problem = feed.problem;
                if !self.is_quoted(symbol) {
                    price = None;
                    problem = "Kein Kursabo";
                }
                if price.is_none() {
                    for p in self.windows.iter().flat_map(|w| &w.panes) {
                        if p.alert_key().as_ref() != Some(symbol) {
                            continue;
                        }
                        let Some(l) = p.live.as_ref() else {
                            continue;
                        };
                        if !l.is_live_or_weekend() || (l.weekend_from().is_none() && !l.own_last())
                        {
                            continue;
                        }
                        if let Some(b) = p.chart.bars.last() {
                            price = Some(b.close);
                            weekend = l.weekend_from().is_some();
                            break;
                        }
                    }
                }
                let mut active = false;
                let status = if !a.enabled {
                    "Pausiert".into()
                } else if target.is_none() {
                    match a.target {
                        AlertTarget::Drawing {
                            bar_size: Some(b), ..
                        } if !geoms.iter().any(|g| g.bar_seconds == b.seconds()) => {
                            format!("Chart {b} fehlt")
                        }
                        _ => "Linie fehlt".into(),
                    }
                } else if price.is_none() {
                    problem.into()
                } else if weekend && !a.weekend {
                    price = None;
                    "Wartet auf IB".into()
                } else {
                    active = true;
                    if weekend {
                        "~ Wochenende".into()
                    } else {
                        "IB aktiv".into()
                    }
                };
                (
                    a.id,
                    Reading {
                        price,
                        target,
                        tick,
                        status,
                        active,
                    },
                )
            })
            .collect()
    }
}

pub(super) struct Editor {
    old: Option<Alert>,
    draft: Alert,
    price: String,
    focus: Action,
    replace: bool,
    delete: bool,
    error: Option<&'static str>,
}

impl Editor {
    pub fn edit(a: &Alert) -> Self {
        let (price, focus) = match a.target {
            AlertTarget::Price(p) => (p.to_string(), Action::Price),
            _ => (String::new(), Action::Note),
        };
        Self {
            old: Some(a.clone()),
            draft: a.clone(),
            price,
            focus,
            replace: true,
            delete: false,
            error: None,
        }
    }

    pub fn new(symbol: String, price: Option<f64>) -> Self {
        let mut editor = Self::edit(&Alert {
            id: 0,
            symbol,
            target: AlertTarget::Price(price.unwrap_or_default()),
            condition: AlertCondition::Crossing,
            repeat: false,
            weekend: false,
            enabled: true,
            note: String::new(),
            last_triggered: None,
        });
        if price.is_none() {
            editor.price.clear();
        }
        editor.old = None;
        editor
    }

    pub fn input(&mut self, key: &Key, typed: Option<&str>) {
        self.delete = false;
        self.error = None;
        let price = self.focus == Action::Price;
        let value = if price {
            &mut self.price
        } else {
            &mut self.draft.note
        };
        match key {
            Key::Named(NamedKey::Tab) => {
                self.focus = if !price && matches!(self.draft.target, AlertTarget::Price(_)) {
                    Action::Price
                } else {
                    Action::Note
                };
                self.replace = true;
            }
            Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                if self.replace {
                    value.clear();
                } else {
                    value.pop();
                }
                self.replace = false;
            }
            Key::Named(NamedKey::End | NamedKey::ArrowRight) => self.replace = false,
            _ => {
                for c in typed.unwrap_or("").chars().filter(|c| {
                    !c.is_control()
                        && (!price || c.is_ascii_digit() || matches!(c, '.' | ',' | '-'))
                }) {
                    if self.replace {
                        value.clear();
                        self.replace = false;
                    }
                    if value.chars().count() < if price { 24 } else { 96 } {
                        value.push(c);
                    }
                }
            }
        }
    }

    /// Nur bei erfolgreichem Speichern/Löschen schließt der Editor.
    pub fn act(&mut self, action: Action, store: &mut AlertStore) -> bool {
        let d = &mut self.draft;
        self.error = None;
        if action != Action::Delete {
            self.delete = false;
        }
        match action {
            Action::Price | Action::Note => {
                self.replace = self.focus != action;
                self.focus = action;
            }
            Action::Condition(c) => d.condition = c,
            Action::Weekend => d.weekend = !d.weekend,
            Action::Repeat => d.repeat = !d.repeat,
            Action::Delete if !self.delete => self.delete = true,
            Action::Delete if self.old.is_some() => {
                if store.all().iter().any(|a| Some(a) == self.old.as_ref()) {
                    return store.remove(d.id);
                }
                self.error = Some("Alarm geändert oder ausgelöst");
            }
            Action::Save => {
                if matches!(d.target, AlertTarget::Price(_)) {
                    let Ok(price) = self.price.replace(',', ".").parse::<f64>() else {
                        self.error = Some("Preis prüfen");
                        return false;
                    };
                    if !price.is_finite() {
                        self.error = Some("Preis prüfen");
                        return false;
                    }
                    d.target = AlertTarget::Price(price);
                }
                if let Some(original) = &self.old {
                    if store.replace(original, d.clone()) {
                        return true;
                    }
                    self.error = Some("Alarm geändert oder ausgelöst");
                } else {
                    if store.add_price_draft(d.clone()).is_some() {
                        return true;
                    }
                    self.error = Some("Alarmlimit erreicht");
                }
            }
            _ => {}
        }
        false
    }

    pub fn draw(&self, c: &mut Canvas, weekend_on: bool) {
        let w = c.width;
        let d = &self.draft;
        c.title(&format!(
            "{}  ·  {}",
            if self.old.is_some() {
                "Alarm bearbeiten"
            } else {
                "Neuer Alarm"
            },
            d.symbol
        ));
        let dy = ((c.height - 88) / 5).clamp(29, 48);
        let x = if w < 480 { 96 } else { 132 };
        let space = w - x - 16;
        let row = |i: i64| (x, 44 + i * dy, space, dy - 5);
        for (i, label) in ["Zielpreis", "Richtung", "Häufigkeit", "Quelle", "Notiz"]
            .iter()
            .enumerate()
        {
            c.text(
                (16, row(i as i64).1, x - 20, dy - 5),
                label,
                Face::Body,
                TextStyle::Normal,
            );
        }
        for (i, value, action) in [(0, &self.price, Action::Price), (4, &d.note, Action::Note)] {
            if i == 0 && !matches!(d.target, AlertTarget::Price(_)) {
                c.text(
                    row(i),
                    "An Zeichnung gebunden",
                    Face::Body,
                    TextStyle::Strong,
                );
                continue;
            }
            let rect = row(i);
            let focus = self.focus == action;
            c.target(rect, action);
            let edge = if focus { Ink::Accent } else { Ink::Axis };
            kw_core::ui::outlined(c.scene, c.rect(rect), c.scale, 6., Ink::Background, edge);
            let text = if value.is_empty() && !focus {
                "Optional".to_string()
            } else if focus && !self.replace {
                format!("{value}_")
            } else {
                value.clone()
            };
            let n = ((space - 18) as f64 / c.metrics.advance).floor() as usize;
            let skip = text.chars().count().saturating_sub(n);
            c.mono(
                (x + 9, rect.1, space - 18, rect.3),
                &text.chars().skip(skip).collect::<String>(),
                if focus && self.replace {
                    TextStyle::Accent
                } else {
                    TextStyle::Strong
                },
            );
        }
        let bw = space / 3;
        for (i, (v, name)) in [
            (AlertCondition::Crossing, "Beide"),
            (AlertCondition::CrossingUp, "Steigt"),
            (AlertCondition::CrossingDown, "Fällt"),
        ]
        .into_iter()
        .enumerate()
        {
            c.button(
                (x + i as i64 * bw, row(1).1, bw - 3, dy - 5),
                name,
                Action::Condition(v),
                v == d.condition,
            );
        }
        for (i, on, text, act) in [
            (
                2,
                d.repeat,
                if d.repeat {
                    "Wiederholt · 60 s Pause"
                } else {
                    "Einmal"
                },
                Action::Repeat,
            ),
            (
                3,
                d.weekend,
                match (d.weekend, weekend_on) {
                    (false, _) => "Nur IB",
                    (true, true) => "IB + Wochenende (~)",
                    _ => "IB + Wochenende (global aus)",
                },
                Action::Weekend,
            ),
        ] {
            let r = row(i);
            let hover = c.target(r, act);
            c.area(
                r,
                if hover {
                    Ink::HoverBack
                } else {
                    Ink::Background
                },
                6.,
            );
            c.text(
                (x + 9, r.1, space - 52, r.3),
                text,
                Face::Body,
                TextStyle::Strong,
            );
            kw_core::ui::switch(c.scene, c.rect((x, r.1, space - 9, r.3)), c.scale, on);
        }
        let y = c.height - 40;
        if let Some(error) = self.error {
            c.text((12, y, w - 132, 28), error, Face::Caption, TextStyle::Down);
        } else {
            if self.old.is_some() {
                c.button(
                    (12, y, 116, 29),
                    if self.delete {
                        "Bestätigen?"
                    } else {
                        "Löschen"
                    },
                    Action::Delete,
                    false,
                );
            }
            c.button((w - 232, y, 108, 29), "Abbrechen", Action::Cancel, false);
        }
        c.button((w - 117, y, 104, 29), "Speichern", Action::Save, true);
    }
}

fn price(p: Option<f64>, tick: Option<Tick>) -> String {
    p.map(|x| price_format_exact(x, tick).text(x))
        .unwrap_or_else(|| "–".into())
}

fn history_row(c: &mut Canvas, r: &HistoryEntry, y: i64, h: i64) {
    let a = &r.event;
    let tick = r.min_tick.and_then(Tick::of);
    let time = Timestamp::from_second(a.triggered_at)
        .ok()
        .map(|t| {
            TimeZone::UTC
                .to_datetime(t)
                .strftime("%d.%m.%y %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();
    let w = c.width;
    let direction = if a.crossed_up { "▲" } else { "▼" };
    let s = if a.crossed_up {
        TextStyle::Up
    } else {
        TextStyle::Down
    };
    let text = format!(
        "{direction} {}   Ziel {}",
        price(Some(a.price), tick),
        price(Some(a.target_price), tick)
    );
    let source = if r.weekend { "~ Wochenende" } else { "IB" };
    let row = (9, y, w - 18, h - 2);
    if Item::parse(&a.symbol).is_some_and(|it| c.target(row, Action::Chart(it, None))) {
        c.area(row, Ink::HoverBack, 5.);
    }
    let col = (w / 3).clamp(130, 210);
    c.mono((18, y, col - 22, 25), &a.symbol, TextStyle::Strong);
    c.mono((col, y, w - col - 10, 25), &text, s);
    c.text(
        (18, y + 22, w - 36, 22),
        &format!("{time} UTC    ·    {source}    {}", a.note),
        Face::Caption,
        TextStyle::Normal,
    );
}

fn alert_row(c: &mut Canvas, a: &Alert, r: &Reading, y: i64, h: i64) {
    let w = c.width;
    let wide = w >= 680;
    let rect = (9, y, w - 18, h - 2);
    if c.target(rect, Action::Edit(a.id)) {
        c.area(rect, Ink::HoverBack, 6.);
    }
    let cell = if wide { w / 5 } else { (w - 88) / 3 };
    let top = y + 2;
    let first = (19, top, cell - 21, 23);
    let state = if r.active {
        TextStyle::Up
    } else if a.enabled {
        TextStyle::Drawing(DrawingColor::Amber)
    } else {
        TextStyle::Normal
    };
    c.mono(first, &a.symbol, TextStyle::Strong);
    if let Some(item) = Item::parse(&a.symbol) {
        let size = match a.target {
            AlertTarget::Drawing { bar_size, .. } => bar_size,
            AlertTarget::Price(_) => None,
        };
        c.target(first, Action::Chart(item, size));
    }
    let label = format!("{} {}", a.condition.mark(), price(r.target, r.tick));
    c.mono((cell, top, cell - 2, 23), &label, TextStyle::Strong);
    c.mono(
        (cell * 2, top, cell - 2, 23),
        &price(r.price, r.tick),
        TextStyle::Normal,
    );
    let distance = match (r.target, r.price) {
        (Some(t), Some(p)) if p != 0. => format!("{:+.2}%", (t - p) / p.abs() * 100.),
        _ => "–".to_owned(),
    };
    let origin = if a.weekend { "IB + WE" } else { "Nur IB" };
    let kind = if matches!(a.target, AlertTarget::Price(_)) {
        "Preis"
    } else {
        "Linie"
    };
    let frequency = if a.repeat { "wiederholt" } else { "einmal" };
    if wide {
        c.mono(
            (3 * cell, top, w - 3 * cell - 108, 23),
            &distance,
            TextStyle::Accent,
        );
        c.text((19, y + 25, cell - 22, 22), &r.status, Face::Caption, state);
        c.text(
            (cell, y + 25, w - cell - 116, 22),
            &format!("{kind} · {frequency} · {origin}    {}", a.note),
            Face::Caption,
            TextStyle::Normal,
        );
    } else {
        c.text(
            (18, y + 25, w - 106, 22),
            &format!(
                "{}    {distance}   ·   {frequency}   ·   {origin}",
                r.status
            ),
            Face::Caption,
            state,
        );
    }
    c.button(
        (w - 88, y + 10, 72, 28),
        if a.enabled { "Pause" } else { "Start" },
        Action::Pause(a.id),
        false,
    );
}

pub(super) fn draw(
    c: &mut Canvas,
    page: Page,
    first: &mut usize,
    store: &AlertStore,
    readings: &HashMap<u64, Reading>,
    allow_new: bool,
) {
    let w = c.width;
    let history = page == Page::History;
    c.title("Alarmzentrale");
    c.button(
        (14, 46, 97, 28),
        &format!("Alarme  {}", store.all().len()),
        Action::Open(Page::Alerts),
        !history,
    );
    c.button(
        (116, 46, 100, 28),
        &format!("Verlauf  {}", store.history().len()),
        Action::Open(Page::History),
        history,
    );
    if allow_new {
        c.button((w - 125, 46, 110, 28), "+ Preisalarm", Action::New, true);
    }
    if !history && w >= 540 && !store.read_only() {
        let n = readings.values().filter(|r| r.active).count();
        c.text(
            (178, 8, w - 250, 32),
            &format!("{n} überwacht   ·   {} angelegt", store.all().len()),
            Face::Caption,
            TextStyle::Normal,
        );
    }
    let cell = if w >= 680 { w / 5 } else { (w - 88) / 3 };
    if history {
        c.text(
            (18, 79, w - 36, 26),
            "Auslösungen   ·   Neueste zuerst   ·   UTC",
            Face::Caption,
            TextStyle::Normal,
        );
    } else {
        for (x, name) in [
            (18, "Symbol"),
            (cell, "Ziel"),
            (2 * cell, "Kurs"),
            (3 * cell, "Abstand"),
        ] {
            if x != 3 * cell || w >= 680 {
                c.text((x, 79, cell, 26), name, Face::Caption, TextStyle::Normal);
            }
        }
    }
    let count = if history {
        store.history().len()
    } else {
        store.all().len()
    };
    let h = 50;
    let visible = ((c.height - 146) / h).max(1) as usize;
    *first = (*first).min(count.saturating_sub(visible));
    for (i, k) in (*first..count).take(visible).enumerate() {
        let y = 105 + i as i64 * h;
        c.area((14, y, w - 28, 1), Ink::Axis, 0.);
        if history {
            history_row(c, &store.history()[k], y, h);
        } else {
            let a = &store.all()[k];
            if let Some(r) = readings.get(&a.id) {
                alert_row(c, a, r, y, h);
            }
        }
    }
    if count == 0 {
        c.text(
            (12, 102, w - 24, c.height - 146),
            if history {
                "Noch keine Auslösungen"
            } else {
                "Rechtsklick im Chart oder Alt + A setzt einen Alarm"
            },
            Face::Button,
            TextStyle::Normal,
        );
    }
    c.footer(
        *first,
        visible,
        count,
        if store.read_only() {
            "Speichern nicht möglich"
        } else if history && w < 565 {
            "Klick öffnet Chart"
        } else if history {
            "Klick öffnet den Chart    ·    ~ Berechneter Wochenendkurs"
        } else if w < 690 {
            "Zeile bearbeiten · Symbol öffnen"
        } else {
            "Zeile bearbeiten   ·   Symbol öffnet Chart   ·   WE = berechneter Wochenendkurs"
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_alert_needs_an_explicit_price_if_chart_is_empty() {
        let mut store = AlertStore::default();
        let mut e = Editor::new("ABC".into(), None);
        assert!(!e.act(Action::Save, &mut store));
        assert!(store.all().is_empty());
        e.input(&Key::Character("1".into()), Some("12,5"));
        assert!(e.act(Action::Save, &mut store));
        let a = &store.all()[0];
        assert!(!a.weekend);
        assert_eq!(a.target, AlertTarget::Price(12.5));
    }
    #[test]
    fn editor_validates_price_and_does_not_restore_already_fired_alerts() {
        let mut store = AlertStore::default();
        let mut e = Editor::new("ABC".into(), Some(88.9));
        e.input(&Key::Named(NamedKey::Delete), None);
        assert!(!e.act(Action::Save, &mut store));
        assert!(store.all().is_empty());
        e.input(&Key::Character("1".into()), Some("101,25"));
        e.act(Action::Condition(AlertCondition::CrossingDown), &mut store);
        e.act(Action::Note, &mut store);
        e.input(&Key::Character("N".into()), Some("Nähe Tief"));
        assert!(e.act(Action::Save, &mut store));
        let a = store.all()[0].clone();
        assert_eq!(a.target, AlertTarget::Price(101.25));
        assert_eq!(a.note, "Nähe Tief");
        assert_eq!(a.condition, AlertCondition::CrossingDown);
        let mut edit = Editor::edit(&a);
        edit.act(Action::Repeat, &mut store);
        store.remove(a.id);
        assert!(!edit.act(Action::Save, &mut store));
        assert!(store.all().is_empty());
    }
    #[test]
    fn delete_requires_confirmation_and_editing_keeps_line_target() {
        let mut s = AlertStore::default();
        s.add_drawing_alert(
            "ABC",
            5,
            true,
            Some(BarSize::M5),
            AlertCondition::Crossing,
            false,
            "".into(),
        )
        .unwrap();
        let a = s.all()[0].clone();
        let mut e = Editor::edit(&a);
        e.act(Action::Weekend, &mut s);
        e.act(Action::Repeat, &mut s);
        assert!(e.act(Action::Save, &mut s));
        assert!(s.all()[0].repeat);
        assert_eq!(s.all()[0].target, a.target);
        let mut edited = Editor::edit(&s.all()[0]);
        assert!(!edited.act(Action::Delete, &mut s));
        assert_eq!(s.all().len(), 1);
        assert!(edited.act(Action::Delete, &mut s));
        assert!(s.all().is_empty());
    }
}
