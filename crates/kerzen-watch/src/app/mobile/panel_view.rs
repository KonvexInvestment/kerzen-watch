//! Kopplung ohne Terminal. Der QR-Code bleibt in der lokalen Szene.
use super::super::panel::Canvas;
use super::*;
use kw_core::{Face, Ink};

#[derive(Default)]
pub(crate) struct Panel {
    host: String,
    devices: usize,
    keep_awake: bool,
    depot: bool,
    grants: Vec<(Option<&'static str>, bool)>,
    device_page: Option<usize>,
    code: Option<String>,
    qr: Option<Rc<qrcodegen::QrCode>>,
    notice: Option<&'static str>,
    starting: bool,
    remembered: bool,
    confirm: bool,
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
            p.devices = access.count();
            p.keep_awake = access.keep_awake();
            p.depot = access.shares_depot();
            p.device_page = self.device_page;
            p.grants = (1..=p.devices)
                .map(|n| (access.platform(n), access.depot_for(n)))
                .collect();
            p.code = access
                .challenge(Instant::now())
                .map(|(code, _)| code.to_owned());
        }
        p
    }
}

impl Panel {
    pub fn draw(&self, c: &mut Canvas) {
        c.title("Mobilgeräte");
        let (w, h) = (c.width, c.height);
        let full = w - 40;
        if h < 224 || w < 350 {
            c.text(
                (18, 50, full, 30),
                "Bitte das Fenster vergrößern.",
                Face::Body,
                TextStyle::Normal,
            );
            return;
        }
        let button = |command| Action::Mobile(command);
        let bottom = h - 49;
        if self.confirm {
            c.text(
                (20, 62, full, 30),
                "Alle Geräte trennen?",
                Face::Title,
                TextStyle::Strong,
            );
            c.text(
                (20, 94, full, 30),
                "Der Zugriff endet sofort.",
                Face::Body,
                TextStyle::Normal,
            );
            c.text(
                (20, 121, full, 30),
                "Für jedes Gerät ist ein neuer Code nötig.",
                Face::Body,
                TextStyle::Normal,
            );
            c.button(
                (18, bottom, 130, 32),
                "Abbrechen",
                button(Command::Cancel),
                false,
            );
            c.button(
                (w - 179, bottom, 161, 32),
                "Alle trennen",
                button(Command::Confirm),
                true,
            );
            return;
        }
        if let Some(page) = self.device_page {
            self.draw_devices(c, page, bottom);
            return;
        }
        let state = if self.starting {
            "Tailscale wird geprüft …".into()
        } else if self.host.is_empty() {
            "Kein Zugriff".into()
        } else {
            format!("Tailscale verbunden   ·   Geräte  {}", self.devices)
        };
        c.text(
            (20, 46, full, 28),
            &state,
            Face::Body,
            if self.host.is_empty() {
                TextStyle::Normal
            } else {
                TextStyle::Up
            },
        );
        if let Some(code) = &self.code {
            let space = bottom - 94;
            let qr_size = if w >= 530 && space >= 186 {
                space.min(225)
            } else {
                0
            };
            if let Some(qr) = &self.qr
                && qr_size > 0
            {
                draw_qr(c, qr, w - qr_size - 20, 84, qr_size);
            }
            let text_w = full - qr_size - 6;
            c.text(
                (20, 76, text_w, 26),
                "Einmalcode · 5 Minuten gültig",
                Face::Caption,
                TextStyle::Normal,
            );
            c.text(
                (20, 102, text_w, 36),
                &format!("{}  {}", &code[..4], &code[4..]),
                Face::Title,
                TextStyle::Strong,
            );
            let wrap = ((text_w as f64 / c.metrics.advance) as usize).max(1);
            for (i, chunk) in self.host.as_bytes().chunks(wrap).enumerate() {
                let top = 140 + i as i64 * 20;
                if top + 20 > bottom {
                    break;
                }
                c.mono(
                    (20, top, text_w, 20),
                    std::str::from_utf8(chunk).unwrap_or_default(),
                    TextStyle::Accent,
                );
            }
            if bottom > 262 && self.host.len() <= 2 * wrap && qr_size > 0 {
                c.text(
                    (20, 202, text_w, 24),
                    "QR-Code mit der Kamera scannen",
                    Face::Body,
                    TextStyle::Strong,
                );
                c.text(
                    (20, 226, text_w, 24),
                    "oder Adresse und Code eingeben.",
                    Face::Body,
                    TextStyle::Normal,
                );
            }
            if bottom > 341 {
                c.text(
                    (20, 322, full, 24),
                    "Die Watch übernimmt die Verbindung vom iPhone.",
                    Face::Body,
                    TextStyle::Normal,
                );
            }
        } else {
            let mut end = bottom - if self.notice.is_some() { 48 } else { 6 };
            if self.devices > 0 {
                end -= 45;
                let title = if self.keep_awake {
                    "Im Netzbetrieb wach halten · Ein"
                } else {
                    "Im Netzbetrieb wach halten · Aus"
                };
                c.button(
                    (18, end, 266, 32),
                    title,
                    button(Command::Power),
                    self.keep_awake,
                );
                if w >= 570 {
                    c.text(
                        (300, end, w - 315, 32),
                        "Der Bildschirm darf sich ausschalten.",
                        Face::Caption,
                        TextStyle::Normal,
                    );
                }
                if end >= 124 {
                    end -= 42;
                    c.button(
                        (18, end, 266, 32),
                        if self.devices > 1 {
                            "Depot teilen · Geräte …"
                        } else if self.depot {
                            "Depot teilen · Ein"
                        } else {
                            "Depot teilen · Aus"
                        },
                        button(Command::Depot),
                        self.depot,
                    );
                    if w >= 560 {
                        c.text(
                            (300, end, w - 315, 32),
                            if self.devices > 1 {
                                "Freigabe pro Gerät auswählen."
                            } else {
                                "Nur Symbole und Kurse."
                            },
                            Face::Caption,
                            TextStyle::Normal,
                        );
                    }
                }
            }
            let info = if w >= 530 {
                [
                    "iPhone, iPad und Apple TV greifen über Tailscale auf diesen Mac zu.",
                    "Die Watch nutzt das gekoppelte iPhone.",
                    "Depot zeigt nur die Kursliste wie am Mac.",
                    "Mac und TWS müssen für aktuelle Kurse laufen.",
                    "Der private HTTPS-Zugang auf Port 8443 endet beim Beenden der App.",
                ]
            } else {
                [
                    "Auf beiden Geräten Tailscale verbinden.",
                    "Die Watch nutzt dein iPhone.",
                    if self.depot {
                        "Depot für ausgewählte Geräte."
                    } else {
                        "Nur Watchlist und Charts."
                    },
                    "Mac und TWS laufen lassen.",
                    "Die App stellt HTTPS auf Port 8443 bereit.",
                ]
            };
            for (i, line) in info.iter().enumerate() {
                let y = 81 + i as i64 * 29;
                if y + 26 >= end - 4 {
                    break;
                }
                c.text((20, y, full, 26), line, Face::Body, TextStyle::Normal);
            }
            if !self.host.is_empty() && end >= 268 {
                c.mono((20, 236, full, 24), &self.host, TextStyle::Accent);
            }
        }
        if let Some(note) = self.notice {
            c.text(
                (20, bottom - 41, full, 32),
                note,
                Face::Body,
                TextStyle::Down,
            );
        }
        if !self.starting {
            let title = if self.host.is_empty() {
                "Zugriff starten"
            } else {
                "Neuer Code"
            };
            c.button(
                (w - 179, bottom, 161, 32),
                title,
                button(Command::Pair),
                true,
            );
            if self.remembered || !self.host.is_empty() {
                c.button(
                    (18, bottom, 145, 32),
                    "Alle trennen",
                    button(Command::Revoke),
                    false,
                );
            }
        }
    }

    fn draw_devices(&self, c: &mut Canvas, page: usize, bottom: i64) {
        let w = c.width;
        let action = |command| Action::Mobile(command);
        let roomy = w >= 570 && bottom >= 240;
        let top = if roomy { 135 } else { 83 };
        let rows = ((bottom - top - 4) / 42).max(1) as usize;
        let pages = self.grants.len().div_ceil(rows).max(1);
        let page = page.min(pages - 1);
        let count = self.grants.iter().filter(|(_, shared)| *shared).count();
        let title = format!("Depot teilen · {count} von {}", self.grants.len());
        c.text((20, 46, w - 40, 30), &title, Face::Body, TextStyle::Strong);
        if roomy {
            c.text(
                (20, 76, w - 40, 24),
                "Die Gerätenummer steht in der App unter Mac-Verbindung.",
                Face::Caption,
                TextStyle::Normal,
            );
            c.text(
                (20, 101, w - 40, 24),
                "Nur Symbole und Kurse. Die Watch gehört zum iPhone.",
                Face::Caption,
                TextStyle::Normal,
            );
        }
        for (i, (name, enabled)) in self.grants.iter().enumerate().skip(page * rows).take(rows) {
            let number = i + 1;
            let name = name.map(|value| format!(" · {value}")).unwrap_or_default();
            let state = if *enabled { "Ein" } else { "Aus" };
            let label = format!("Gerät {number}{name} · {state}");
            c.button(
                (18, top + (i % rows) as i64 * 42, w - 36, 34),
                &label,
                action(Command::Share(number)),
                *enabled,
            );
        }
        if pages > 1 {
            if page > 0 {
                c.button(
                    (18, bottom, 72, 32),
                    "Zurück",
                    action(Command::Devices(page - 1)),
                    false,
                );
            }
            if page + 1 < pages {
                c.button(
                    (98, bottom, 72, 32),
                    "Weiter",
                    action(Command::Devices(page + 1)),
                    false,
                );
            }
        }
        if let Some(note) = self.notice {
            let start = if pages > 1 { 179 } else { 18 };
            if w >= start + 210 {
                c.text(
                    (start, bottom, w - start - 122, 32),
                    note,
                    Face::Caption,
                    TextStyle::Down,
                );
            }
        }
        c.button(
            (w - 112, bottom, 94, 32),
            "Fertig",
            action(Command::Done),
            true,
        );
    }
}

fn draw_qr(c: &mut Canvas, qr: &qrcodegen::QrCode, x: i64, y: i64, width: i64) {
    let n = i64::from(qr.size());
    let (left, top, side, _) = c.rect((x, y, width, width));
    let px = side / (n + 8);
    if px < 1 {
        return;
    }
    let left = left + (side - n * px) / 2;
    let top = top + (side - n * px) / 2;
    c.area((x, y, width, width), Ink::Drawing(DrawingColor::Gray), 0.);
    for row in 0..n {
        for col in 0..n {
            if qr.get_module(col as i32, row as i32) {
                kw_core::ui::surface(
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

    #[test]
    fn device_selector_keeps_every_grant_separate_and_reachable() {
        for size in [(380, 260, 1.), (710, 540, 1.25), (1480, 1000, 2.)] {
            let mut panel = Panel {
                devices: 16,
                grants: (0..16).map(|i| (Some("Apple TV"), i < 2)).collect(),
                device_page: Some(0),
                ..Panel::default()
            };
            let mut numbers = vec![];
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
            assert_eq!(numbers, (1..=16).collect::<Vec<_>>());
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
        panel.devices = 1;
        assert!(has_power(&panel));
        panel.confirm = true;
        assert!(!has_power(&panel));
    }

    #[test]
    fn pairing_code_and_revoke_confirmation_are_mutually_exclusive() {
        for size in [(380, 260, 1.), (710, 540, 1.25), (1480, 1000, 2.)] {
            let mut panel = example();
            let (scene, hits) = view(&panel, size);
            let labels = &scene.layers[0].labels;
            assert!(labels.iter().any(|l| l.text == "0123  4567"));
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
            panel.confirm = true;
            let (scene, hits) = view(&panel, size);
            assert!(
                !scene.layers[0]
                    .labels
                    .iter()
                    .any(|l| l.text.contains("0123"))
            );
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
        for (name, panel, size) in [
            ("mac-bereit", Panel::default(), (740, 500, 1.)),
            (
                "mac-verbunden",
                Panel {
                    host: "simulator.test.ts.net".into(),
                    devices: 3,
                    ..Panel::default()
                },
                (740, 500, 1.),
            ),
            (
                "mac-geraete",
                Panel {
                    devices: 3,
                    grants: vec![
                        (Some("iPhone"), true),
                        (Some("Apple TV"), true),
                        (Some("iPad"), false),
                    ],
                    device_page: Some(0),
                    ..Panel::default()
                },
                (740, 500, 1.),
            ),
            ("mac-koppeln", example(), (1480, 1000, 2.)),
            ("mac-schmal", example(), (380, 260, 1.)),
        ] {
            let (scene, _) = view(&panel, size);
            crate::snapshot::render_ppm(
                &gpu,
                size,
                kw_render::Palette::default(),
                &scene,
                &out.join(format!("{name}.ppm")),
            );
        }
    }
}
