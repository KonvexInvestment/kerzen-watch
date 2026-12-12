//! Gemeinsame Flächen, Typografie und Schalter der Bedienoberfläche.
//! Alle Rechtecke sind physisch, die Radien dagegen in logischen Pixeln.
use crate::topbar::{UiBox, area, label, overlay};
use crate::{Face, Ink, Scene, TextStyle};

pub fn inset((x, y, w, h): UiBox, dx: i64, dy: i64) -> UiBox {
    (x + dx, y + dy, w - 2 * dx, h - 2 * dy)
}

pub fn surface(scene: &mut Scene, (x, y, w, h): UiBox, scale: f64, radius: f64, ink: Ink) {
    if let Some(mut o) = overlay(x, y, w, h, ink) {
        o.radius = (radius * scale).round().min(w.min(h) as f64 / 2.0) as u16;
        scene.overlays.push(o);
    }
}

pub fn outlined(scene: &mut Scene, rect: UiBox, scale: f64, radius: f64, fill: Ink, edge: Ink) {
    let b = scale.round().max(1.0) as i64;
    surface(scene, rect, scale, radius, edge);
    surface(scene, inset(rect, b, b), scale, radius - 1.0, fill);
}

pub fn popup(scene: &mut Scene, rect: UiBox, scale: f64) {
    outlined(scene, rect, scale, 11.0, Ink::PanelBack, Ink::LabelBack);
}

/// Eine vertikal zentrierte Zeile. Buttons und Werkzeugnamen werden erst
/// nach der Schriftformung zusätzlich horizontal zentriert.
pub fn text(
    scene: &mut Scene,
    rect: UiBox,
    line_h: i64,
    value: &str,
    face: Face,
    style: TextStyle,
) {
    let (x, y, w, h) = rect;
    if w > 0
        && h > 0
        && let Some(mut l) = label(value, x, y + (h - line_h) / 2, style, area(x, y, w, h))
    {
        l.face = face;
        scene.labels.push(l);
    }
}

pub fn switch(scene: &mut Scene, (x, y, w, h): UiBox, scale: f64, on: bool) {
    let height = ((16.0 * scale).round() as i64).min(h);
    let width = (28.0 * scale).round() as i64;
    let pad = (2.0 * scale).round().max(1.0) as i64;
    let x = x + w - width;
    let y = y + (h - height) / 2;
    surface(
        scene,
        (x, y, width, height),
        scale,
        8.0,
        if on { Ink::Accent } else { Ink::LabelBack },
    );
    let offset = if on { width - height } else { 0 };
    surface(
        scene,
        inset((x + offset, y, height, height), pad, pad),
        scale,
        6.0,
        if on { Ink::Background } else { Ink::Icon },
    );
}

/// Kleine kreisförmige Kontur, etwa für die Suchlupe.
pub fn ring(
    scene: &mut Scene,
    (cx, cy): (f64, f64),
    radius: f64,
    weight: f64,
    ink: Ink,
    clip: crate::PlotRect,
) {
    let point = |i: u32| {
        let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 20.0).sin_cos();
        (cx + cos * radius, cy + sin * radius)
    };
    for i in 0..20 {
        let (x, y) = point(i);
        let (u, v) = point(i + 1);
        crate::topbar::push_ui_line(scene, x, y, u, v, weight as f32, ink, clip);
    }
}

pub fn menu_row(scene: &mut Scene, rect: UiBox, scale: f64, chosen: bool, hover: bool) {
    if hover || chosen {
        let bg = if hover {
            Ink::HoverBack
        } else {
            Ink::ActiveCell
        };
        surface(
            scene,
            inset(rect, (4.0 * scale).round() as i64, scale.round() as i64),
            scale,
            6.0,
            bg,
        );
    }
}
