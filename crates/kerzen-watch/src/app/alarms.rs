//! Alarmzentrale. Preisquellen und Geometrien aller Fenster werden nur
//! bei geöffneter Zentrale ausgewertet. Das Editieren arbeitet auf einer Kopie.
use super::panel::{Action, Canvas, Control, PAD, Page, REACH, box_from, box_to, width};
use super::*;
use crate::alerts_store::HistoryEntry;
use kw_core::{Alert, AlertTarget, Direction, Face, Ink, crosshair::price_format_exact};
use kw_core::{topbar::UiBox, ui};

/// Ab dieser Breite steht jeder Alarm in einer Zeile mit Spalten.
const WIDE: i64 = 640;

pub(super) struct Reading {
    pub price: Option<f64>,
    pub target: Option<f64>,
    pub status: String,
    pub tick: Option<Tick>,
    pub active: bool,
    /// `price` ist ein abgeleiteter Wochenendkurs, kein Kurs von IB.
    pub weekend: bool,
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
                    problem = "Ohne Kursabo";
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
                            format!("Chart {b} nicht offen")
                        }
                        AlertTarget::Drawing { drawing_id, .. }
                            if self.drawings.find(symbol, drawing_id).is_some() =>
                        {
                            let list = self.drawings.get(symbol);
                            if line_ended(&a.target, list, now, &geoms) {
                                "Linie endet vor jetzt".into()
                            } else {
                                "Linie gilt jetzt nicht".into()
                            }
                        }
                        _ => "Zeichnung fehlt".into(),
                    }
                } else if price.is_none() {
                    problem.into()
                } else if weekend && !a.weekend {
                    price = None;
                    "Wartet auf IB".into()
                } else {
                    active = true;
                    if weekend {
                        "~ Wochenendkurs".into()
                    } else {
                        "Überwacht".into()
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
                        weekend: active && weekend,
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
                self.error = Some("Inzwischen geändert oder ausgelöst");
            }
            Action::Save => {
                if matches!(d.target, AlertTarget::Price(_)) {
                    let Ok(price) = self.price.replace(',', ".").parse::<f64>() else {
                        self.error = Some("Bitte einen gültigen Preis eingeben");
                        return false;
                    };
                    if !price.is_finite() {
                        self.error = Some("Bitte einen gültigen Preis eingeben");
                        return false;
                    }
                    d.target = AlertTarget::Price(price);
                }
                if let Some(original) = &self.old {
                    if store.replace(original, d.clone()) {
                        return true;
                    }
                    self.error = Some("Inzwischen geändert oder ausgelöst");
                } else {
                    if store.add_price_draft(d.clone()).is_some() {
                        return true;
                    }
                    self.error = Some("Höchstzahl erreicht, erst einen Alarm löschen");
                }
            }
            _ => {}
        }
        false
    }

    pub fn draw(&self, c: &mut Canvas, weekend_on: bool) {
        let w = c.width;
        let d = &self.draft;
        c.title(&if self.old.is_some() {
            format!("Alarm für {}", d.symbol)
        } else {
            format!("Neuer Alarm für {}", d.symbol)
        });
        let dy = ((c.height - 88) / 5).clamp(29, 48);
        let x = if w < 480 { 108 } else { 132 };
        let space = w - x - PAD;
        let row = |i: i64| (x, 46 + i * dy, space, dy - 7);
        for (i, label) in [
            "Zielpreis",
            "Richtung",
            "Wiederholen",
            "Wochenende",
            "Notiz",
        ]
        .iter()
        .enumerate()
        {
            let (_, y, _, h) = row(i as i64);
            c.text((PAD, y, x - PAD, h), label, Face::Body, TextStyle::Normal);
        }
        if matches!(d.target, AlertTarget::Price(_)) {
            self.field(c, row(0), &self.price, Action::Price, "Preis eingeben");
        } else {
            c.text(
                row(0),
                "Folgt der Zeichnung im Chart",
                Face::Body,
                TextStyle::Strong,
            );
        }
        self.field(c, row(4), &d.note, Action::Note, "Freiwillig");
        let bw = space / 3;
        for (i, (v, name)) in [
            (AlertCondition::Crossing, "Kreuzt"),
            (AlertCondition::CrossingUp, "Steigt über"),
            (AlertCondition::CrossingDown, "Fällt unter"),
        ]
        .into_iter()
        .enumerate()
        {
            let (x, y, _, h) = row(1);
            c.button(
                (x + i as i64 * bw, y, bw - 2, h),
                name,
                Action::Condition(v),
                v == d.condition,
            );
        }
        for (i, on, text, action) in [
            (
                2,
                d.repeat,
                if d.repeat {
                    "Meldet erneut nach 60 Sekunden"
                } else {
                    "Meldet einmal"
                },
                Action::Repeat,
            ),
            (
                3,
                d.weekend,
                match (d.weekend, weekend_on) {
                    (false, _) => "Nur Kurse von IB",
                    (true, true) => "Auch berechnete Kurse",
                    _ => "In den Einstellungen aus",
                },
                Action::Weekend,
            ),
        ] {
            let (x, y, _, h) = row(i);
            let back = (x - REACH, y, space + 2 * REACH, h);
            if c.target(back, action) {
                c.area(back, Ink::HoverBack, ui::ROW_RADIUS);
            }
            c.fitted((x, y, space - 40, h), text, Face::Body, TextStyle::Strong);
            ui::switch(c.scene, c.rect(row(i)), c.scale, on);
        }
        // Eine Meldung nimmt den Platz von „Löschen“ ein, im schmalen
        // Fenster auch den von „Abbrechen“.
        let y = c.height - 42;
        let save = (w - PAD - 100, y, 100, 30);
        let cancel = box_to(save.0 - 8 - REACH, y, 30, "Abbrechen");
        let roomy = w >= 480;
        if let Some(error) = self.error {
            let end = if roomy { cancel.0 } else { save.0 };
            c.fitted(
                (PAD, y, end - PAD - 8, 30),
                error,
                Face::Caption,
                TextStyle::Down,
            );
        } else if self.old.is_some() {
            let text = if self.delete {
                "Wirklich löschen"
            } else {
                "Löschen"
            };
            c.control(
                box_from(PAD, y, 30, text),
                text,
                Action::Delete,
                Control::Danger,
            );
        }
        if self.error.is_none() || roomy {
            c.button(cancel, "Abbrechen", Action::Cancel, false);
        }
        c.control(save, "Speichern", Action::Save, Control::Primary);
    }

    /// Eingabefeld. Frisch gewählt ist der ganze Inhalt markiert und wird
    /// beim Tippen ersetzt; danach steht der Cursor am Ende.
    fn field(&self, c: &mut Canvas, r: UiBox, value: &str, action: Action, empty: &str) {
        let (x, y, w, h) = r;
        let focus = self.focus == action;
        c.target(r, action);
        ui::field(c.scene, c.rect(r), c.scale, focus);
        let text = (x + 10, y, w - 20, h);
        if value.is_empty() && !focus {
            c.fitted(text, empty, Face::Body, TextStyle::Faint);
            return;
        }
        // Das Ende des Texts bleibt neben dem Cursor zu sehen.
        let fits = ((text.2 - 2) as f64 / c.metrics.advance).floor() as usize;
        let skip = value.chars().count().saturating_sub(fits);
        let shown: String = value.chars().skip(skip).collect();
        let end = c.mono_width(&shown);
        if focus && self.replace && !shown.is_empty() {
            c.area((x + 8, y + h / 2 - 10, end + 4, 20), Ink::ActiveCell, 3.);
        } else if focus {
            c.area((x + 10 + end, y + h / 2 - 8, 2, 16), Ink::Accent, 1.);
        }
        c.mono(text, &shown, TextStyle::Strong);
    }
}

fn price(p: Option<f64>, tick: Option<Tick>) -> String {
    p.map(|x| price_format_exact(x, tick).text(x))
        .unwrap_or_else(|| "–".into())
}

/// Spalten der breiten Tabelle als linker Rand und Breite.
struct Table {
    symbol: (i64, i64),
    event: (i64, i64),
    note: (i64, i64),
    price: (i64, i64),
    last: (i64, i64),
}

/// Breite, die Bedingung mit Preis und Kurs in allen Zeilen brauchen.
#[derive(Clone, Copy, Default)]
struct Need {
    event: i64,
    price: i64,
}

impl Need {
    /// Größte Breite aus kürzester Bedingung, Zielpreis und Kurs je Zeile.
    fn of(c: &Canvas, rows: impl Iterator<Item = ([&'static str; 2], String, String)>) -> Need {
        rows.fold(Need::default(), |need, (words, target, now)| Need {
            event: need
                .event
                .max(width(words[1], Face::Body) + 4 + c.mono_width(&target)),
            price: need.price.max(c.mono_width(&now)),
        })
    }
}

impl Table {
    /// Alarme: vorn die Farbmarke, rechts der Abstand und „Pause“.
    fn alerts(w: i64, need: Need) -> Table {
        Table::new(PAD + MARK, numbers_end(w), 64, need)
    }
    /// Verlauf: rechts die Zeit.
    fn history(w: i64, need: Need) -> Table {
        Table::new(PAD, w - PAD, 136, need)
    }
    /// Eher wird die Notiz kürzer als eine Zahl.
    fn new(left: i64, right: i64, last: i64, need: Need) -> Table {
        let event = need.event.clamp(160, 220);
        let note = left + 92 + event + 12;
        let room = right - last - 16 - note - 16 - 40;
        let width = need.price.clamp(76, room.max(76));
        let price = right - last - 16 - width;
        Table {
            symbol: (left, 88),
            event: (left + 92, event),
            note: (note, price - 16 - note),
            price: (price, width),
            last: (right - last, last),
        }
    }
}

/// Platz der Farbmarke vor dem Symbol.
const MARK: i64 = 15;

/// Rechter Rand der Zahlen eines Alarms, links von „Pause“.
fn numbers_end(w: i64) -> i64 {
    w - PAD - width("Pause", Face::Button) - 2 * REACH - 6
}

/// Satz aus Wort und Preis, etwa „steigt über 134.75“; das kurze Wort, wenn
/// der Platz nicht reicht.
fn sentence(c: &mut Canvas, r: UiBox, words: [&str; 2], price: &str, style: TextStyle) {
    let (x, y, w, h) = r;
    let number = if price.is_empty() {
        0
    } else {
        c.mono_width(price) + 4
    };
    let word = words
        .into_iter()
        .find(|t| width(t, Face::Body) + number <= w)
        .unwrap_or(words[1]);
    let used = c.fitted((x, y, w, h), word, Face::Body, TextStyle::Normal);
    if number > 0 {
        c.mono((x + used + 4, y, w - used - 4, h), price, style);
    }
}

/// Bedingung eines ausgelösten Alarms, lang und kurz.
fn past_words(crossed_up: bool) -> [&'static str; 2] {
    if crossed_up {
        ["stieg über", "über"]
    } else {
        ["fiel unter", "unter"]
    }
}

/// Bedingung eines Alarms, lang und kurz.
fn alert_words(a: &Alert) -> [&'static str; 2] {
    let line = matches!(a.target, AlertTarget::Drawing { .. });
    match (a.condition, line) {
        (AlertCondition::Crossing, false) => ["kreuzt"; 2],
        (AlertCondition::CrossingUp, false) => ["steigt über", "über"],
        (AlertCondition::CrossingDown, false) => ["fällt unter", "unter"],
        (AlertCondition::Crossing, true) => ["kreuzt Linie", "Linie"],
        (AlertCondition::CrossingUp, true) => ["steigt über Linie", "über Linie"],
        (AlertCondition::CrossingDown, true) => ["fällt unter Linie", "unter Linie"],
    }
}

fn history_row(c: &mut Canvas, r: &HistoryEntry, need: Need, y: i64, h: i64) {
    let a = &r.event;
    let tick = r.min_tick.and_then(Tick::of);
    let time = |format: &str| {
        Timestamp::from_second(a.triggered_at)
            .ok()
            .map(|t| TimeZone::UTC.to_datetime(t).strftime(format).to_string())
            .unwrap_or_default()
    };
    let w = c.width;
    let row = (REACH, y + 1, w - 2 * REACH, h - 2);
    if Item::parse(&a.symbol).is_some_and(|it| c.target(row, Action::Chart(it, None))) {
        c.area(row, Ink::HoverBack, ui::ROW_RADIUS);
    }
    let words = past_words(a.crossed_up);
    let target = price(Some(a.target_price), tick);
    let at = price(Some(a.price), tick);
    let mut note = a.note.clone();
    if r.weekend {
        note = if note.is_empty() {
            "Wochenendkurs".into()
        } else {
            format!("Wochenendkurs, {note}")
        };
    }
    let (first, second) = lines(w, y, h);
    if w >= WIDE {
        let t = Table::history(w, need);
        let cell = |(x, w): (i64, i64)| (x, y, w, h);
        c.fitted(cell(t.symbol), &a.symbol, Face::Body, TextStyle::Strong);
        sentence(c, cell(t.event), words, &target, TextStyle::Strong);
        c.fitted(cell(t.note), &note, Face::Caption, TextStyle::Normal);
        c.right(cell(t.price), &at, Face::Mono, TextStyle::Strong);
        let time = time("%d.%m.%y %H:%M:%S");
        c.right(cell(t.last), &time, Face::Mono, TextStyle::Normal);
        return;
    }
    let x = PAD;
    let numbers = w - PAD - 112;
    let room = symbol_room(c, numbers - x, words[1], &target);
    let symbol = (x, first.0, room, first.1);
    let used = c.fitted(symbol, &a.symbol, Face::Body, TextStyle::Strong);
    let left = x + used + 8;
    sentence(
        c,
        (left, first.0, numbers - 8 - left, first.1),
        words,
        &target,
        TextStyle::Strong,
    );
    c.right(
        (numbers, first.0, 112, first.1),
        &at,
        Face::Mono,
        TextStyle::Strong,
    );
    c.fitted(
        (x, second.0, numbers - 8 - x, second.1),
        &note,
        Face::Caption,
        TextStyle::Normal,
    );
    c.right(
        (numbers, second.0, 112, second.1),
        &time("%d.%m.%y %H:%M"),
        Face::Mono,
        TextStyle::Normal,
    );
}

/// Platz des Symbols im schmalen Fenster: Ein langes wird gekürzt, damit
/// der Preis des Alarms (kurzes Wort und Zahl) daneben ganz bleibt.
fn symbol_room(c: &Canvas, room: i64, word: &str, price: &str) -> i64 {
    let sentence = width(word, Face::Body) + 4 + c.mono_width(price);
    (room - 16 - sentence).clamp(36, 92)
}

/// Obere Kante und Höhe der beiden Textzeilen einer Listenzeile. In der
/// breiten Tabelle gibt es nur eine.
fn lines(w: i64, y: i64, h: i64) -> ((i64, i64), (i64, i64)) {
    if w >= WIDE {
        ((y, h), (y, h))
    } else {
        ((y + 3, 23), (y + 25, 21))
    }
}

/// Was neben dem Preis zu wissen ist: zuerst, warum der Alarm gerade nicht
/// auslösen kann oder dass er gerade einen Wochenendkurs prüft, dann
/// Häufigkeit, Wochenende und Notiz.
fn details(a: &Alert, r: &Reading) -> String {
    let mut parts = vec![];
    if !r.active {
        parts.push(r.status.as_str());
    } else if r.weekend {
        parts.push("Wochenendkurs");
    }
    parts.push(match (a.repeat, parts.is_empty()) {
        (true, true) => "Wiederholt",
        (true, false) => "wiederholt",
        (false, true) => "Einmalig",
        (false, false) => "einmalig",
    });
    if a.weekend && !r.weekend {
        parts.push("mit Wochenende");
    }
    if !a.note.is_empty() {
        parts.push(&a.note);
    }
    parts.join(", ")
}

fn alert_row(c: &mut Canvas, a: &Alert, r: &Reading, need: Need, y: i64, h: i64) {
    let w = c.width;
    let row = (REACH, y + 1, w - 2 * REACH, h - 2);
    if c.target(row, Action::Edit(a.id)) {
        c.area(row, Ink::HoverBack, ui::ROW_RADIUS);
    }
    let (first, second) = lines(w, y, h);
    let state = if r.active {
        Ink::LastPrice(Direction::Up)
    } else if a.enabled {
        Ink::Drawing(DrawingColor::Amber)
    } else {
        Ink::Edge
    };
    c.dot((PAD, first.0, 6, first.1), state);
    let words = alert_words(a);
    let target = r.target.map(|_| price(r.target, r.tick));
    let target = target.unwrap_or_default();
    let distance = match (r.target, r.price) {
        (Some(t), Some(p)) if p != 0. => format!("{:+.2}%", (t - p) / p.abs() * 100.),
        _ => "–".to_owned(),
    };
    // Ein pausierter Alarm tritt als Ganzes zurück.
    let strong = if a.enabled {
        TextStyle::Strong
    } else {
        TextStyle::Normal
    };
    let button = if a.enabled { "Pause" } else { "Start" };
    let button_box = box_to(w - PAD, y + (h - 30) / 2, 30, button);
    let now = price(r.price, r.tick);
    let note = details(a, r);
    let symbol = if w >= WIDE {
        let t = Table::alerts(w, need);
        let cell = |(x, w): (i64, i64)| (x, y, w, h);
        sentence(c, cell(t.event), words, &target, strong);
        c.fitted(cell(t.note), &note, Face::Caption, TextStyle::Normal);
        c.right(cell(t.price), &now, Face::Mono, strong);
        c.right(cell(t.last), &distance, Face::Mono, TextStyle::Normal);
        cell(t.symbol)
    } else {
        let x = PAD + MARK;
        let column = need.price.clamp(70, 112);
        let numbers = numbers_end(w) - column;
        let room = symbol_room(c, numbers - x, words[1], &target);
        let symbol = (x, first.0, width(&a.symbol, Face::Body).min(room), first.1);
        let left = x + symbol.2 + 8;
        sentence(
            c,
            (left, first.0, numbers - 8 - left, first.1),
            words,
            &target,
            strong,
        );
        c.right(
            (numbers, first.0, column, first.1),
            &now,
            Face::Mono,
            strong,
        );
        c.fitted(
            (x, second.0, numbers - 8 - x, second.1),
            &note,
            Face::Caption,
            TextStyle::Normal,
        );
        c.right(
            (numbers, second.0, column, second.1),
            &distance,
            Face::Mono,
            TextStyle::Normal,
        );
        symbol
    };
    if let Some(item) = Item::parse(&a.symbol) {
        let size = match a.target {
            AlertTarget::Drawing { bar_size, .. } => bar_size,
            AlertTarget::Price(_) => None,
        };
        let (x, y, w, h) = symbol;
        let back = (x - 4, y + (h - 24) / 2, w + 8, 24);
        if c.target(back, Action::Chart(item, size)) {
            c.area(back, Ink::ActiveCell, ui::ROW_RADIUS);
        }
    }
    c.fitted(symbol, &a.symbol, Face::Body, strong);
    c.button(button_box, button, Action::Pause(a.id), false);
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
    let watched = readings.values().filter(|r| r.active).count();
    if !history && watched > 0 && !store.read_only() {
        let x = PAD + width("Alarmzentrale", Face::Title) + 14;
        c.dot((x, 7, 6, 36), Ink::LastPrice(Direction::Up));
        c.fitted(
            (x + 12, 7, w - x - 60, 36),
            &format!("{watched} überwacht"),
            Face::Caption,
            TextStyle::Normal,
        );
    }
    let mut x = PAD;
    for (name, count, page, on) in [
        ("Alarme", store.all().len(), Page::Alerts, !history),
        ("Verlauf", store.history().len(), Page::History, history),
    ] {
        let text = if count > 0 {
            format!("{name} {count}")
        } else {
            name.to_owned()
        };
        let rect = box_from(x, 46, 28, &text);
        c.button(rect, &text, Action::Open(page), on);
        x += rect.2 + 2;
    }
    if allow_new {
        let rect = box_to(w - PAD, 46, 28, "+ Alarm anlegen");
        c.button(rect, "+ Alarm anlegen", Action::New, false);
    }
    let count = if history {
        store.history().len()
    } else {
        store.all().len()
    };
    let wide = w >= WIDE;
    let (top, h) = if wide { (110, 40) } else { (84, 50) };
    let need = if history {
        let rows = store.history().iter().map(|r| {
            let tick = r.min_tick.and_then(Tick::of);
            let text = |p| price(Some(p), tick);
            let e = &r.event;
            (
                past_words(e.crossed_up),
                text(e.target_price),
                text(e.price),
            )
        });
        Need::of(c, rows)
    } else {
        let rows = store.all().iter().filter_map(|a| {
            let r = readings.get(&a.id)?;
            let target = r.target.map(|_| price(r.target, r.tick));
            Some((
                alert_words(a),
                target.unwrap_or_default(),
                price(r.price, r.tick),
            ))
        });
        Need::of(c, rows)
    };
    if wide && count > 0 {
        let (t, names) = if history {
            let names = ["Symbol", "Auslösung", "Kurs", "Zeit (UTC)"];
            (Table::history(w, need), names)
        } else {
            let names = ["Symbol", "Alarm", "Kurs", "Abstand"];
            (Table::alerts(w, need), names)
        };
        c.area((PAD, top - 1, w - 2 * PAD, 1), Ink::Axis, 0.);
        for (i, ((x, w), name)) in [t.symbol, t.event, t.price, t.last]
            .into_iter()
            .zip(names)
            .enumerate()
        {
            let r = (x, 80, w, 28);
            if i < 2 {
                c.text(r, name, Face::Caption, TextStyle::Normal);
            } else {
                c.right(r, name, Face::Caption, TextStyle::Normal);
            }
        }
    }
    let visible = ((c.height - 41 - top) / h).max(1) as usize;
    *first = (*first).min(count.saturating_sub(visible));
    for (i, k) in (*first..count).take(visible).enumerate() {
        let y = top + i as i64 * h;
        if !wide {
            c.area((PAD, y, w - 2 * PAD, 1), Ink::Axis, 0.);
        }
        if history {
            history_row(c, &store.history()[k], need, y, h);
        } else {
            let a = &store.all()[k];
            if let Some(r) = readings.get(&a.id) {
                alert_row(c, a, r, need, y, h);
            }
        }
    }
    if count == 0 {
        c.text(
            (12, 102, w - 24, c.height - 146),
            if history {
                "Ausgelöste Alarme erscheinen hier"
            } else {
                "Noch kein Alarm. Rechtsklick im Chart legt einen an."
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
            "Alarme lassen sich gerade nicht speichern"
        } else if count == 0 {
            "Alt + A legt einen Alarm am Mauszeiger an"
        } else if history && !wide {
            "Zeit in UTC, Klick öffnet Chart"
        } else if history {
            "Klick öffnet den Chart"
        } else if wide {
            "Klick auf die Zeile bearbeitet den Alarm, Klick auf das Symbol öffnet den Chart"
        } else {
            "Zeile bearbeiten, Symbol öffnen"
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Ein Alarm auf einen abgeleiteten Wochenendkurs sieht anders aus als
    /// derselbe Alarm auf einen Kurs von IB (Codex Gestaltung R1).
    #[test]
    fn a_weekend_price_is_named_in_the_row() {
        let mut store = AlertStore::default();
        let mut e = Editor::new("ABC".into(), Some(88.9));
        assert!(e.act(Action::Save, &mut store));
        let mut alert = store.all()[0].clone();
        alert.weekend = true;
        let mut reading = Reading {
            price: Some(1.),
            target: Some(2.),
            status: String::new(),
            tick: None,
            active: true,
            weekend: false,
        };
        assert_eq!(details(&alert, &reading), "Einmalig, mit Wochenende");
        reading.weekend = true;
        assert_eq!(details(&alert, &reading), "Wochenendkurs, einmalig");
    }
    /// Eine lange Zahl nimmt sich Platz von der Notiz, statt gekürzt zu
    /// werden (Codex Gestaltung R2 und R3).
    #[test]
    fn columns_grow_with_the_longest_prices() {
        let exact = 94; // `123.45678901` in Fira Mono
        let need = Need {
            event: width("unter Linie", Face::Body) + 4 + exact,
            price: exact,
        };
        for w in [WIDE, 680, 900, 1500] {
            for (table, right) in [
                (Table::alerts(w, need), numbers_end(w)),
                (Table::history(w, need), w - PAD),
            ] {
                assert!(table.event.1 >= need.event, "{w}");
                assert!(table.price.1 >= exact, "{w}: {}", table.price.1);
                assert!(table.note.1 >= 40, "{w}: {}", table.note.1);
                assert!(table.event.0 + table.event.1 < table.note.0);
                assert!(table.note.0 + table.note.1 < table.price.0);
                assert!(table.price.0 + table.price.1 < table.last.0);
                assert_eq!(table.last.0 + table.last.1, right);
            }
            let short = Table::alerts(w, Need::default());
            assert_eq!((short.event.1, short.price.1), (160, 76));
        }
    }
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
