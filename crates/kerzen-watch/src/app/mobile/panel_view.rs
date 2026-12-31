//! Kopplung ohne Terminal. Der QR-Code bleibt in der lokalen Szene.
use super::super::panel::Canvas;
use super::*;
use kw_core::topbar::UiBox;
use kw_core::ui::{self, Control};
use kw_core::{Face, Ink};

/// Seitenrand des Inhalts, logisch.
const PAD: i64 = 16;
/// Schaltflächen ohne Fläche beginnen weiter links, damit ihr Text am
/// Seitenrand steht.
const LEFT: i64 = PAD - 10;
/// Reichlich geschätzter Vorschub je Zeichen in [`Face::Body`], logisch.
const BODY_ADVANCE: f64 = 7.1;

/// Zeile der Geräteliste. Nach dem Trennen haben die Nummern Lücken.
struct Device {
    number: usize,
    name: Option<&'static str>,
    depot: bool,
}

impl Device {
    fn title(&self) -> String {
        match self.name {
            Some(name) => format!("{name} · Gerät {}", self.number),
            None => format!("Gerät {}", self.number),
        }
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    host: String,
    devices: Vec<Device>,
    keep_awake: bool,
    device_page: Option<usize>,
    code: Option<String>,
    qr: Option<Rc<qrcodegen::QrCode>>,
    notice: Option<&'static str>,
    starting: bool,
    remembered: bool,
    confirm: Option<Scope>,
}

impl Mobile {
    pub fn panel(&self) -> Panel {
        let mut p = Panel {
            notice: self.notice,
            starting: self.starting,
            remembered: self.remembered,
            confirm: self.confirm,
            qr: self.qr.clone(),
            ..Panel::default()
        };
        if let Some(s) = &self.session
            && let Ok(access) = s.server.access.lock()
        {
            p.host = s.tunnel.host.clone();
            p.devices = access
                .numbers()
                .map(|number| Device {
                    number,
                    name: access.platform(number),
                    depot: access.depot_for(number),
                })
                .collect();
            p.keep_awake = access.keep_awake();
            p.device_page = self.device_page;
            p.code = access
                .challenge(Instant::now())
                .map(|(code, _)| code.to_owned());
        }
        p
    }
}

/// Schaltfläche unten im Fenster. Je Ansicht trägt höchstens eine
/// [`Control::Primary`].
fn button(c: &mut Canvas, rect: UiBox, text: &str, command: Command, control: Control) {
    let hover = c.target(rect, Action::Mobile(command));
    let (r, line) = (c.rect(rect), i64::from(c.metrics.box_height(c.scale)));
    ui::button(c.scene, r, line, c.scale, text, control, hover);
}

/// Rechte Seite einer Zeile.
enum Side {
    Switch(bool),
    /// Schalter mit eigener Aufschrift, weil die Zeile das Gerät nennt.
    Depot(bool),
    /// Führt weiter, davor ein kurzer Stand.
    More(String),
}

/// Zeile von `w` Breite: Aufschrift, wenn Platz ist mit Erklärung, rechts
/// Schalter oder Stand.
fn row(
    c: &mut Canvas,
    (y, w, h): (i64, i64, i64),
    label: &str,
    note: &str,
    side: &Side,
    command: Command,
) {
    let rect = (PAD - 8, y, w - 2 * PAD + 16, h);
    if c.target(rect, Action::Mobile(command)) {
        c.area(rect, Ink::HoverBack, ui::ROW_RADIUS);
    }
    let end = w - PAD;
    let taken = match side {
        Side::Switch(on) | Side::Depot(on) => {
            let r = c.rect((end - 32, y, 32, h));
            ui::switch(c.scene, r, c.scale, *on);
            if matches!(side, Side::Depot(_)) {
                c.text(
                    (end - 74, y, 36, h),
                    "Depot",
                    Face::Caption,
                    TextStyle::Normal,
                );
                82
            } else {
                40
            }
        }
        Side::More(state) => {
            c.text((end - 86, y, 70, h), state, Face::Button, TextStyle::Normal);
            chevron(c, (end - 14, y, 14, h));
            94
        }
    };
    let room = end - PAD - taken;
    if h >= 42 {
        let top = y + (h - 36) / 2;
        c.text((PAD, top, room, 19), label, Face::Body, TextStyle::Strong);
        c.text(
            (PAD, top + 19, room, 17),
            note,
            Face::Caption,
            TextStyle::Normal,
        );
    } else {
        c.text((PAD, y, room, h), label, Face::Body, TextStyle::Strong);
    }
}

fn chevron(c: &mut Canvas, rect: UiBox) {
    let (x, y, w, h) = c.rect(rect);
    let (cx, cy, s) = (
        (x + w) as f64 - 5.0 * c.scale,
        y as f64 + h as f64 / 2.0,
        c.scale,
    );
    for (from, to) in [((-2., -4.), (2., 0.)), ((2., 0.), (-2., 4.))] {
        c.scene.ui_strokes.push(kw_core::Stroke {
            x0: (cx + from.0 * s) as f32,
            y0: (cy + from.1 * s) as f32,
            x1: (cx + to.0 * s) as f32,
            y1: (cy + to.1 * s) as f32,
            width: (1.6 * s).max(1.0) as f32,
            dash: 0.0,
            gap: 0.0,
            ink: Ink::Icon,
            alpha: 255,
            clip: kw_core::PlotRect {
                x0: x as i32,
                y0: y as i32,
                width: w as u32,
                height: h as u32,
            },
        });
    }
}

/// Bricht eine Meldung an Wortgrenzen auf `width` logische Pixel um.
fn wrapped(text: &str, width: i64) -> Vec<String> {
    let limit = (width as f64 / BODY_ADVANCE) as usize;
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(l) if l.chars().count() + 1 + word.chars().count() <= limit => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

impl Panel {
    pub fn draw(&self, c: &mut Canvas) {
        c.title("Mobilgeräte");
        let (w, h) = (c.width, c.height);
        let full = w - 2 * PAD;
        if h < 224 || w < 350 {
            c.text(
                (PAD, 50, full, 30),
                "Bitte das Fenster vergrößern.",
                Face::Body,
                TextStyle::Normal,
            );
            return;
        }
        let bottom = h - 49;
        if let Some(scope) = self.confirm {
            self.draw_confirm(c, scope, bottom);
            return;
        }
        if let Some(page) = self.device_page {
            self.draw_devices(c, page, bottom);
            return;
        }
        // Eine Meldung steht über den Schaltflächen, in niedrigen Fenstern
        // anstelle der Überschrift.
        let low = bottom < 260;
        let lines = self.notice.map(|n| wrapped(n, full)).unwrap_or_default();
        let height = 18 * lines.len() as i64;
        let mut end = bottom - 8;
        let mut start = None;
        if height > 0 {
            let y = if low { 46 } else { end - height };
            for (i, line) in lines.iter().enumerate() {
                let rect = (PAD, y + 18 * i as i64, full, 18);
                c.text(rect, line, Face::Body, TextStyle::Down);
            }
            if low {
                start = Some(y + height + 4);
            } else {
                end = y - 8;
            }
        }
        if self.code.is_some() {
            self.draw_code(c, start, end);
        } else if !self.devices.is_empty() {
            self.draw_access(c, start, end);
        } else {
            self.draw_steps(c, start, end);
        }
        if self.starting {
            c.text(
                (PAD, bottom, full, 32),
                "Tailscale wird geprüft …",
                Face::Body,
                TextStyle::Normal,
            );
            return;
        }
        button(
            c,
            (w - PAD - 160, bottom, 160, 32),
            self.main_action(),
            Command::Pair,
            Control::Primary,
        );
        if self.remembered || !self.host.is_empty() {
            button(
                c,
                (LEFT, bottom, 96, 32),
                "Alle trennen",
                Command::Revoke(Scope::All),
                Control::Danger,
            );
        }
    }

    fn main_action(&self) -> &'static str {
        if self.host.is_empty() {
            "Zugriff starten"
        } else {
            "Neuer Code"
        }
    }

    /// Noch kein Gerät: der Weg dorthin in drei Schritten. `start` ersetzt
    /// hier und unten die Überschrift, wenn dort eine Meldung steht.
    fn draw_steps(&self, c: &mut Canvas, start: Option<i64>, end: i64) {
        let full = c.width - 2 * PAD;
        let wide = c.width >= 530;
        let mut top = start.unwrap_or(48);
        if start.is_none() && end >= 250 {
            c.text(
                (PAD, top, full, 24),
                if wide {
                    "Watchlist und Charts dieses Macs auf iPhone, iPad, Watch und Apple TV."
                } else {
                    "Deine Charts auf iPhone, iPad und Apple TV."
                },
                Face::Body,
                TextStyle::Normal,
            );
            top += 38;
        }
        let step = ((end - top) / 3).min(50);
        for (i, (title, text)) in [
            ("Tailscale verbinden", "Dasselbe Konto auf Mac und Gerät."),
            (self.main_action(), "Zeigt einen QR-Code und acht Ziffern."),
            ("Gerät verbinden", "In der App scannen oder eingeben."),
        ]
        .into_iter()
        .enumerate()
        {
            let y = top + i as i64 * step;
            let mark = (PAD, y + (step - 26) / 2, 26, 26);
            c.area(mark, Ink::ActiveCell, 13.);
            c.text(mark, &(i + 1).to_string(), Face::Button, TextStyle::Strong);
            let (x, room) = (PAD + 40, full - 40);
            if step >= 38 {
                let y = y + (step - 36) / 2;
                c.text((x, y, room, 19), title, Face::Body, TextStyle::Strong);
                c.text(
                    (x, y + 19, room, 17),
                    text,
                    Face::Caption,
                    TextStyle::Normal,
                );
            } else {
                c.text((x, y, room, step), title, Face::Body, TextStyle::Strong);
            }
        }
        self.draw_notes(c, top + 3 * step + 14, end);
    }

    /// Was sonst noch zu wissen ist, soweit Platz bleibt.
    fn draw_notes(&self, c: &mut Canvas, top: i64, end: i64) {
        let full = c.width - 2 * PAD;
        let notes: &[&str] = if c.width >= 530 {
            &[
                "Die Watch nutzt das gekoppelte iPhone. Für aktuelle Kurse müssen Mac und TWS laufen.",
                "Privater Zugang über HTTPS auf Port 8443. Er endet mit dem Programm.",
            ]
        } else {
            &[
                "Die Watch nutzt das gekoppelte iPhone.",
                "Mac und TWS müssen laufen.",
                "Privater Zugang über HTTPS, Port 8443.",
            ]
        };
        for (i, note) in notes.iter().enumerate() {
            let y = top + i as i64 * 20;
            if y + 20 > end {
                break;
            }
            c.text((PAD, y, full, 20), note, Face::Caption, TextStyle::Faint);
        }
    }

    /// Kopplung läuft: links der Weg von Hand, rechts der QR-Code.
    fn draw_code(&self, c: &mut Canvas, start: Option<i64>, end: i64) {
        let Some(code) = &self.code else { return };
        let full = c.width - 2 * PAD;
        let mut y = start.unwrap_or(50);
        let mut text_w = full;
        // Breit steht der QR-Code rechts, schmal und hoch über den Ziffern.
        let beside = c.width >= 600;
        let advance = c.metrics.advance;
        let wrap = |width: i64| ((width as f64 / advance) as usize).max(1);
        let rows = |width: i64| 20 * self.host.len().div_ceil(wrap(width)) as i64;
        // Die Adresse muss ganz lesbar bleiben, der Apple TV braucht sie von
        // Hand. Neben ihr wird der QR-Code kleiner oder entfällt.
        let size = if beside {
            let head = 62 + 46 + if start.is_none() { 28 } else { 0 };
            let space = end - y;
            (180..=space.min(296))
                .rev()
                .find(|size| head + rows(full - size - 24) <= space)
        } else {
            let space = end - y - 140 - rows(full);
            (space >= 150).then(|| space.min(260))
        };
        let qr = self.qr.as_ref().zip(size);
        if let Some((qr, size)) = qr {
            if beside {
                text_w -= size + 24;
            }
            c.text(
                (PAD, y, text_w, 20),
                "QR-Code scannen",
                Face::Body,
                TextStyle::Strong,
            );
            c.text(
                (PAD, y + 20, text_w, 20),
                "In der App oder mit der Kamera.",
                Face::Body,
                TextStyle::Normal,
            );
            if beside {
                draw_qr(c, qr, c.width - PAD - size, y, size);
                y += 62;
            } else {
                draw_qr(c, qr, (c.width - size) / 2, y + 50, size);
                y += size + 64;
            }
        }
        if start.is_none() {
            c.text(
                (PAD, y, text_w, 20),
                if qr.is_some() {
                    "Oder in der App eingeben"
                } else {
                    "In der App eingeben"
                },
                Face::Body,
                TextStyle::Strong,
            );
            y += 28;
        }
        // Jede Ziffer in ihrem Feld, in zwei Vierergruppen.
        let cell = ((text_w - 6 * 4 - 14) / 8).min(34);
        for (i, digit) in code.chars().enumerate() {
            let i = i as i64;
            let x = PAD + i * (cell + 4) + if i >= 4 { 10 } else { 0 };
            let rect = (x, y, cell, 38);
            c.area(rect, Ink::ActiveCell, ui::ROW_RADIUS);
            digit_in(c, rect, digit);
        }
        y += 46;
        let wrap = wrap(text_w);
        for chunk in self.host.as_bytes().chunks(wrap) {
            if y + 20 > end {
                return;
            }
            c.mono(
                (PAD, y, text_w, 20),
                std::str::from_utf8(chunk).unwrap_or_default(),
                TextStyle::Strong,
            );
            y += 20;
        }
        y += 10;
        for note in [
            "Gilt 5 Minuten und für ein Gerät.",
            "Dieses Fenster so lange offen lassen.",
            "Die Watch nutzt den Zugang des iPhones.",
        ] {
            if y + 20 > end {
                return;
            }
            c.text((PAD, y, text_w, 20), note, Face::Caption, TextStyle::Normal);
            y += 20;
        }
    }

    /// Verbundene Geräte und was sie dürfen.
    fn draw_access(&self, c: &mut Canvas, start: Option<i64>, end: i64) {
        let full = c.width - 2 * PAD;
        let mut y = start.unwrap_or(74);
        if start.is_none() {
            let title = match self.devices.len() {
                1 => "1 Gerät verbunden".to_owned(),
                n => format!("{n} Geräte verbunden"),
            };
            c.text((PAD, 48, full, 24), &title, Face::Body, TextStyle::Strong);
        }
        if end >= 250 {
            if self.host.is_empty() {
                c.text(
                    (PAD, y - 2, full, 20),
                    "Zurzeit kein Zugriff",
                    Face::Body,
                    TextStyle::Normal,
                );
            } else {
                c.mono((PAD, y - 2, full, 20), &self.host, TextStyle::Normal);
            }
            y += 32;
            c.area((1, y, c.width - 2, 1), Ink::Axis, 0.);
            y += 8;
        }
        let (w, h) = (c.width, ((end - y) / 3).min(50));
        let count = self.devices.iter().filter(|d| d.depot).count();
        let side = if self.devices.len() > 1 {
            Side::More(format!("{count} von {}", self.devices.len()))
        } else {
            Side::Switch(count > 0)
        };
        row(
            c,
            (y, w, h),
            "Depot teilen",
            "Nur Kurse, keine Stückzahlen.",
            &side,
            Command::Depot,
        );
        y += h;
        row(
            c,
            (y, w, h),
            "Mac wach halten",
            "Nur am Netzteil, Bildschirm darf aus sein.",
            &Side::Switch(self.keep_awake),
            Command::Power,
        );
        y += h;
        row(
            c,
            (y, w, h),
            "Geräte verwalten",
            "Nummern ansehen, ein Gerät trennen.",
            &Side::More(String::new()),
            Command::Devices(0),
        );
        y += h;
        if y + 36 <= end {
            c.area((1, y + 8, c.width - 2, 1), Ink::Axis, 0.);
            self.draw_notes(c, y + 20, end);
        }
    }

    /// Die App löscht ihre Daten erst, wenn der Mac ihren Schlüssel ablehnt.
    /// Ein ausgeschaltetes Gerät behält sie bis dahin.
    fn draw_confirm(&self, c: &mut Canvas, scope: Scope, bottom: i64) {
        let (w, full) = (c.width, c.width - 2 * PAD);
        let device = match scope {
            Scope::All => None,
            Scope::Device(number) => self.devices.iter().find(|d| d.number == number),
        };
        let title = match (scope, device) {
            (Scope::All, _) => "Alle Geräte trennen?".to_owned(),
            (_, Some(device)) => format!("{} trennen?", device.title()),
            (Scope::Device(number), None) => format!("Gerät {number} trennen?"),
        };
        let access = match scope {
            Scope::All => "Der Zugriff endet sofort. Danach braucht jedes Gerät einen neuen Code.",
            Scope::Device(_) => {
                "Der Zugriff endet sofort. Danach braucht das Gerät einen neuen Code."
            }
        };
        let data = match device {
            None => {
                "Beim nächsten Kontakt löscht jedes auch Zeichnungen, Favoriten, Verlauf und Siri-Auswahl."
            }
            // Zeichnungen und Siri gibt es dort nicht.
            Some(d) if d.name == Some("Apple TV") => {
                "Beim nächsten Kontakt löscht es auch Favoriten und gespeicherte Kurse."
            }
            Some(_) => {
                "Beim nächsten Kontakt löscht es auch Zeichnungen, Favoriten, Verlauf und Siri-Auswahl."
            }
        };
        let low = bottom < 240;
        let (top, step) = if low { (46, 18) } else { (60, 22) };
        c.text((PAD, top, full, 26), &title, Face::Title, TextStyle::Strong);
        let mut y = top + if low { 28 } else { 32 };
        for text in [access, data] {
            for line in wrapped(text, full) {
                c.text((PAD, y, full, step), &line, Face::Body, TextStyle::Normal);
                y += step;
            }
            y += if low { 0 } else { 8 };
        }
        button(
            c,
            (LEFT, bottom, 88, 32),
            "Abbrechen",
            Command::Cancel,
            Control::Quiet,
        );
        let (text, width) = match scope {
            Scope::All => ("Alle trennen", 96),
            Scope::Device(_) => ("Trennen", 72),
        };
        button(
            c,
            (w - LEFT - width, bottom, width, 32),
            text,
            Command::Confirm,
            Control::Danger,
        );
    }

    fn draw_devices(&self, c: &mut Canvas, page: usize, bottom: i64) {
        let w = c.width;
        let full = w - 2 * PAD;
        let roomy = w >= 570 && bottom >= 240;
        let top = if roomy { 124 } else { 78 };
        let rows = ((bottom - top - 4) / 42).max(1) as usize;
        let pages = self.devices.len().div_ceil(rows).max(1);
        let page = page.min(pages - 1);
        c.text(
            (PAD, 48, full, 24),
            "Geräte verwalten",
            Face::Body,
            TextStyle::Strong,
        );
        if roomy {
            for (i, text) in [
                "Depot: nur Symbole und Kurse, keine Stückzahlen. Die Watch gehört zum iPhone.",
                "Die Gerätenummer steht in der App unter „Mac-Verbindung“.",
            ]
            .into_iter()
            .enumerate()
            {
                c.text(
                    (PAD, 72 + i as i64 * 20, full, 20),
                    text,
                    Face::Caption,
                    TextStyle::Normal,
                );
            }
        }
        for (i, device) in self.devices.iter().skip(page * rows).take(rows).enumerate() {
            let y = top + i as i64 * 42;
            // Die Zeile schaltet das Depot, „Trennen“ steht daneben.
            row(
                c,
                (y, w - 72, 40),
                &device.title(),
                "",
                &Side::Depot(device.depot),
                Command::Share(device.number),
            );
            button(
                c,
                (w - LEFT - 72, y + 4, 72, 32),
                "Trennen",
                Command::Revoke(Scope::Device(device.number)),
                Control::Quiet,
            );
        }
        if pages > 1 {
            if page > 0 {
                button(
                    c,
                    (LEFT, bottom, 64, 32),
                    "Zurück",
                    Command::Devices(page - 1),
                    Control::Quiet,
                );
            }
            if page + 1 < pages {
                button(
                    c,
                    (LEFT + 72, bottom, 64, 32),
                    "Weiter",
                    Command::Devices(page + 1),
                    Control::Quiet,
                );
            }
        }
        if let Some(note) = self.notice {
            let start = if pages > 1 { 176 } else { PAD };
            if w >= start + 210 {
                c.text(
                    (start, bottom, w - start - 122, 32),
                    note,
                    Face::Caption,
                    TextStyle::Down,
                );
            }
        }
        button(
            c,
            (w - PAD - 94, bottom, 94, 32),
            "Fertig",
            Command::Done,
            Control::Primary,
        );
    }
}

/// Ziffer mittig in ihrem Feld, in der größten Schrift der Bedienung.
fn digit_in(c: &mut Canvas, (x, y, w, h): UiBox, digit: char) {
    // Ziffern in Inter sind bei 15 px im Fettschnitt etwa 10 px breit.
    let left = x + (w - 10) / 2;
    c.text(
        (left, y, x + w - left, h),
        &digit.to_string(),
        Face::Title,
        TextStyle::Strong,
    );
}

/// Heller Grund mit vier Modulen Rand, wie ihn Lesegeräte verlangen, in
/// beiden Farben des Programms mit vollem Kontrast.
fn draw_qr(c: &mut Canvas, qr: &qrcodegen::QrCode, x: i64, y: i64, width: i64) {
    let n = i64::from(qr.size());
    let (left, top, side, _) = c.rect((x, y, width, width));
    let px = side / (n + 8);
    if px < 1 {
        return;
    }
    let left = left + (side - n * px) / 2;
    let top = top + (side - n * px) / 2;
    c.area((x, y, width, width), Ink::Drawing(DrawingColor::Gray), 10.);
    for row in 0..n {
        for col in 0..n {
            if qr.get_module(col as i32, row as i32) {
                ui::surface(
                    c.scene,
                    (left + col * px, top + row * px, px, px),
                    c.scale,
                    0.,
                    Ink::Background,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::panel::Hits;
    use kw_core::Scene;

    fn example() -> Panel {
        let host = "simulator.test.ts.net";
        let code = "01234567";
        let link = format!("kerzenwatch://pair?host={host}&code={code}");
        Panel {
            host: host.into(),
            code: Some(code.into()),
            qr: Some(Rc::new(
                qrcodegen::QrCode::encode_text(&link, qrcodegen::QrCodeEcc::Medium).unwrap(),
            )),
            ..Panel::default()
        }
    }

    fn view(panel: &Panel, size: (u32, u32, f64)) -> (Scene, Hits) {
        let (mut scene, mut hits) = (Scene::default(), Hits::default());
        panel.draw(&mut Canvas::new(
            &mut scene,
            &mut hits,
            None,
            kw_render::metrics(),
            size,
            (680, 426),
        ));
        (scene, hits)
    }

    /// Erfundene Geräte, die ersten `shared` sehen das Depot.
    fn devices(numbers: impl IntoIterator<Item = usize>, shared: usize) -> Vec<Device> {
        numbers
            .into_iter()
            .enumerate()
            .map(|(i, number)| Device {
                number,
                name: Some("Apple TV"),
                depot: i < shared,
            })
            .collect()
    }

    /// Einzelne Ziffern in Lesereihenfolge.
    fn digits(labels: &[kw_core::Label]) -> String {
        labels
            .iter()
            .filter(|l| l.text.len() == 1 && l.text.as_bytes()[0].is_ascii_digit())
            .map(|l| l.text.as_str())
            .collect()
    }

    #[test]
    fn device_selector_keeps_every_grant_separate_and_reachable() {
        for size in [(380, 260, 1.), (710, 540, 1.25), (1480, 1000, 2.)] {
            let mut panel = Panel {
                // Nummer 3 und 7 sind getrennt.
                devices: devices((1..=16).filter(|n| ![3, 7].contains(n)), 2),
                device_page: Some(0),
                ..Panel::default()
            };
            let (mut numbers, mut separate) = (vec![], vec![]);
            loop {
                let (_, hits) = view(&panel, size);
                let mut next = None;
                let (left, top, width, height) = hits.bounds;
                for &((x, y, w, h), ref action) in &hits.buttons {
                    assert!(
                        x >= left && y >= top && x + w <= left + width && y + h <= top + height
                    );
                    assert_eq!(
                        hits.hit(Some(((x + w / 2) as f64, (y + h / 2) as f64)))
                            .as_ref(),
                        Some(action)
                    );
                    match action {
                        Action::Mobile(Command::Share(n)) => numbers.push(*n),
                        Action::Mobile(Command::Revoke(Scope::Device(n))) => separate.push(*n),
                        Action::Mobile(Command::Devices(page))
                            if Some(*page) > panel.device_page =>
                        {
                            next = Some(*page)
                        }
                        Action::Mobile(Command::Done | Command::Devices(_)) | Action::Close => {}
                        _ => panic!("Fremde Aktion in der Geräteliste"),
                    }
                }
                let Some(next) = next else { break };
                panel.device_page = Some(next);
            }
            let expected: Vec<usize> = panel.devices.iter().map(|d| d.number).collect();
            assert_eq!(expected.len(), 14);
            assert_eq!(numbers, expected);
            assert_eq!(separate, expected);
        }
    }

    /// Der Apple TV braucht die Adresse von Hand, sie steht deshalb auch in
    /// flachen Fenstern ganz da (Codex Gestaltung R1).
    #[test]
    fn a_long_address_stays_complete_beside_the_qr_code() {
        let host = format!("{}.beispiel.ts.net", "langer-name-".repeat(7));
        let panel = Panel {
            host: host.clone(),
            ..example()
        };
        for size in [
            (660, 300, 1.),
            (660, 360, 1.),
            (760, 420, 1.),
            (380, 560, 1.),
        ] {
            let (scene, _) = view(&panel, size);
            let shown: String = scene.layers[0]
                .labels
                .iter()
                .filter(|l| l.face == Face::Mono && l.text.chars().count() > 1)
                .map(|l| l.text.as_str())
                .collect();
            assert!(shown.contains(&host), "{size:?} {shown}");
        }
    }

    /// Kein Text läuft in seinen Nachbarn oder aus dem Fenster, und je
    /// Ansicht gibt es höchstens eine Hauptaktion.
    #[test]
    fn every_view_fits_from_the_smallest_window_on() {
        const LONG_HOST: &str = "ein-recht-langer-mac-name-im-netz.tail12ab34.ts.net";
        let connected = |count: usize| Panel {
            host: "simulator.test.ts.net".into(),
            devices: devices(1..=count, count),
            ..Panel::default()
        };
        let panels = [
            Panel::default(),
            Panel {
                starting: true,
                ..Panel::default()
            },
            example(),
            Panel {
                host: LONG_HOST.into(),
                ..example()
            },
            connected(1),
            connected(16),
            Panel {
                notice: Some(POWER_ERROR),
                ..connected(1)
            },
            // Die längste Meldung aus `tailscale`.
            Panel {
                notice: Some("Tailscale mit einem persönlichen Konto ohne Geräte-Tag verwenden."),
                ..Panel::default()
            },
            Panel {
                notice: Some(POWER_ERROR),
                ..example()
            },
            // Die längste Meldung bei verbundenen Geräten.
            Panel {
                notice: Some(UNSAVED),
                ..connected(16)
            },
            Panel {
                confirm: Some(Scope::All),
                ..connected(2)
            },
            Panel {
                confirm: Some(Scope::Device(16)),
                ..connected(16)
            },
            Panel {
                devices: vec![Device {
                    number: 16,
                    name: None,
                    depot: true,
                }],
                confirm: Some(Scope::Device(16)),
                ..connected(1)
            },
            Panel {
                device_page: Some(0),
                ..connected(1)
            },
            Panel {
                device_page: Some(1),
                ..connected(16)
            },
        ];
        for size in [
            (362, 236, 1.),
            (543, 354, 1.5),
            (380, 560, 1.),
            (590, 480, 1.),
            (660, 420, 1.),
            (1480, 1000, 2.),
        ] {
            for panel in &panels {
                let (scene, hits) = view(panel, size);
                let layer = &scene.layers[0];
                let (left, top, width, height) = hits.bounds;
                for l in &layer.labels {
                    // Geschätzt wie in der Indikatorenbibliothek; dort prüft
                    // kw-render die Vorschübe an der Schrift.
                    let advance = match l.face {
                        Face::Mono => kw_render::metrics().advance,
                        Face::Title => 8.65,
                        Face::Caption => 6.3,
                        _ => BODY_ADVANCE,
                    };
                    let needed = l.text.chars().count() as f64 * advance * size.2;
                    assert!(
                        needed <= f64::from(l.clip.width) + 1.0,
                        "{size:?} {}: {needed} > {}",
                        l.text,
                        l.clip.width
                    );
                    let (x, y) = (i64::from(l.clip.x0), i64::from(l.clip.y0));
                    assert!(
                        x >= left
                            && y >= top
                            && x + i64::from(l.clip.width) <= left + width
                            && y + i64::from(l.clip.height) <= top + height,
                        "{size:?} {}",
                        l.text
                    );
                }
                for (i, (a, _)) in hits.buttons.iter().enumerate() {
                    for (b, _) in &hits.buttons[i + 1..] {
                        assert!(
                            a.0 + a.2 <= b.0
                                || b.0 + b.2 <= a.0
                                || a.1 + a.3 <= b.1
                                || b.1 + b.3 <= a.1,
                            "{size:?}: {a:?} über {b:?}"
                        );
                    }
                }
                // Auch eine lange Adresse steht vollständig da, zum Abtippen.
                if panel.host == LONG_HOST {
                    let shown: String = layer
                        .labels
                        .iter()
                        .filter(|l| l.face == Face::Mono)
                        .map(|l| l.text.as_str())
                        .collect();
                    assert_eq!(shown, LONG_HOST, "{size:?}");
                }
                let main = layer
                    .labels
                    .iter()
                    .filter(|l| l.style == TextStyle::OnLine)
                    .count();
                assert!(main <= 1);
            }
        }
    }

    #[test]
    fn staying_awake_is_only_offered_after_pairing() {
        let size = (1480, 1000, 2.);
        let mut panel = Panel::default();
        let has_power = |p: &Panel| {
            view(p, size)
                .1
                .buttons
                .iter()
                .any(|(_, a)| *a == Action::Mobile(Command::Power))
        };
        assert!(!has_power(&panel));
        panel.devices = devices([1], 0);
        assert!(has_power(&panel));
        panel.confirm = Some(Scope::All);
        assert!(!has_power(&panel));
    }

    /// Der Schalter bleibt beim einzigen Gerät direkt erreichbar, die Liste
    /// und das Trennen ebenso, auch im kleinsten Fenster mit Meldung.
    #[test]
    fn a_single_device_keeps_its_switch_and_reaches_the_list() {
        for size in [(362, 236, 1.), (740, 500, 1.), (1480, 1000, 2.)] {
            for (count, notice) in [(1, None), (1, Some(UNSAVED)), (3, None)] {
                let (scene, hits) = view(
                    &Panel {
                        host: "simulator.test.ts.net".into(),
                        devices: devices(4..4 + count, 1),
                        notice,
                        ..Panel::default()
                    },
                    size,
                );
                for command in [Command::Depot, Command::Devices(0), Command::Power] {
                    assert!(
                        hits.buttons
                            .iter()
                            .any(|((_, _, _, h), a)| *a == Action::Mobile(command)
                                && *h as f64 >= 24. * size.2),
                        "{size:?} {command:?}"
                    );
                }
                let state = format!("1 von {count}");
                assert_eq!(
                    scene.layers[0].labels.iter().any(|l| l.text == state),
                    count > 1
                );
            }
        }
    }

    /// Beide Rückfragen nennen Gerät und Folgen vollständig.
    #[test]
    fn revoke_questions_name_the_device_and_what_it_deletes() {
        let panel = |confirm| Panel {
            host: "simulator.test.ts.net".into(),
            devices: vec![Device {
                number: 12,
                name: Some("iPhone"),
                depot: true,
            }],
            device_page: Some(0),
            confirm: Some(confirm),
            ..Panel::default()
        };
        for size in [(362, 236, 1.), (740, 500, 1.), (1480, 1000, 2.)] {
            for (scope, title) in [
                (Scope::All, "Alle Geräte trennen?"),
                (Scope::Device(12), "iPhone · Gerät 12 trennen?"),
            ] {
                let (scene, hits) = view(&panel(scope), size);
                let labels = &scene.layers[0].labels;
                assert!(labels.iter().any(|l| l.text == title), "{title}");
                let text: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
                let text = text.join(" ");
                for part in [
                    "Zeichnungen, Favoriten, Verlauf und Siri-Auswahl",
                    "einen neuen Code",
                ] {
                    assert!(text.contains(part), "{size:?} {text}");
                }
                let actions: Vec<_> = hits
                    .buttons
                    .iter()
                    .filter(|(_, a)| *a != Action::Close)
                    .map(|(_, a)| a.clone())
                    .collect();
                assert_eq!(
                    actions,
                    [Command::Cancel, Command::Confirm].map(Action::Mobile)
                );
            }
        }
    }

    #[test]
    fn pairing_code_and_revoke_confirmation_are_mutually_exclusive() {
        for size in [(380, 260, 1.), (710, 540, 1.25), (1480, 1000, 2.)] {
            let mut panel = example();
            let (scene, hits) = view(&panel, size);
            let labels = &scene.layers[0].labels;
            assert_eq!(digits(labels), "01234567");
            assert!(labels.iter().any(|l| l.text == panel.host));
            assert!(
                hits.buttons
                    .iter()
                    .any(|(_, a)| *a == Action::Mobile(Command::Pair))
            );
            assert!(
                !hits
                    .buttons
                    .iter()
                    .any(|(_, a)| *a == Action::Mobile(Command::Confirm))
            );
            panel.confirm = Some(Scope::All);
            let (scene, hits) = view(&panel, size);
            assert_eq!(digits(&scene.layers[0].labels), "");
            assert!(
                hits.buttons
                    .iter()
                    .any(|(_, a)| *a == Action::Mobile(Command::Confirm))
            );
            let (left, top, width, height) = hits.bounds;
            for &((x, y, w, h), ref action) in &hits.buttons {
                assert!(x >= left && y >= top && x + w <= left + width && y + h <= top + height);
                assert_eq!(
                    hits.hit(Some(((x + w / 2) as f64, (y + h / 2) as f64)))
                        .as_ref(),
                    Some(action)
                );
            }
        }
    }

    #[test]
    #[ignore = "Metal-Sichtprüfung mit erfundenem, funktionslosem QR-Code"]
    fn snapshot_mobile_panel() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mobile-qa");
        std::fs::create_dir_all(&out).unwrap();
        let gpu = kw_render::Headless::new().expect("Grafikadapter");
        let connected = |count: usize| Panel {
            host: "simulator.test.ts.net".into(),
            devices: [
                (1, Some("iPhone"), true),
                (2, Some("Apple TV"), true),
                (4, Some("iPad"), false),
                (16, None, false),
            ]
            .into_iter()
            .take(count)
            .map(|(number, name, depot)| Device {
                number,
                name,
                depot,
            })
            .collect(),
            keep_awake: true,
            ..Panel::default()
        };
        let normal = (740, 500, 1.);
        for (name, panel, size) in [
            ("mac-bereit", Panel::default(), (1480, 1000, 2.)),
            ("mac-verbunden", connected(3), normal),
            ("mac-ein-geraet", connected(1), (1480, 1000, 2.)),
            (
                "mac-geraete",
                Panel {
                    device_page: Some(0),
                    ..connected(4)
                },
                normal,
            ),
            (
                "mac-schmal-geraete",
                Panel {
                    device_page: Some(0),
                    ..connected(4)
                },
                (362, 236, 1.),
            ),
            (
                "mac-trennen",
                Panel {
                    confirm: Some(Scope::All),
                    ..connected(3)
                },
                normal,
            ),
            (
                "mac-trennen-einzeln",
                Panel {
                    confirm: Some(Scope::Device(1)),
                    ..connected(3)
                },
                normal,
            ),
            (
                "mac-schmal-trennen",
                Panel {
                    confirm: Some(Scope::All),
                    ..connected(3)
                },
                (362, 236, 1.),
            ),
            (
                "mac-schmal-trennen-einzeln",
                Panel {
                    confirm: Some(Scope::Device(1)),
                    ..connected(3)
                },
                (362, 236, 1.),
            ),
            (
                "mac-schmal-ungespeichert",
                Panel {
                    notice: Some(UNSAVED),
                    ..connected(3)
                },
                (362, 236, 1.),
            ),
            (
                "mac-meldung",
                Panel {
                    notice: Some(POWER_ERROR),
                    ..connected(1)
                },
                normal,
            ),
            (
                "mac-schmal-meldung",
                Panel {
                    notice: Some(POWER_ERROR),
                    ..Panel::default()
                },
                (380, 260, 1.),
            ),
            ("mac-koppeln", example(), (1480, 1000, 2.)),
            ("mac-schmal", example(), (380, 260, 1.)),
            ("mac-schmal-bereit", Panel::default(), (380, 260, 1.)),
            ("mac-schmal-geraet", connected(1), (380, 260, 1.)),
            ("mac-hoch", example(), (380, 560, 1.)),
        ] {
            let (scene, _) = view(&panel, size);
            for theme in kw_core::Theme::ALL {
                let palette = kw_render::Palette::of_theme(theme);
                let path = out.join(format!("{name}-{}.ppm", theme.word()));
                crate::snapshot::render_ppm(&gpu, size, palette, &scene, &path);
            }
        }
    }
}
