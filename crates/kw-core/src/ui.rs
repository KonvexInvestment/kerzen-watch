//! Gemeinsame Flächen, Typografie und Schalter der Bedienoberfläche.
//! Alle Rechtecke sind physisch, die Radien dagegen in logischen Pixeln.
use crate::topbar::{UiBox, area, label, overlay};
use crate::{Face, Ink, Scene, TextStyle};

mod width;
pub(crate) use width::font_size;
pub use width::{ui_fitted, ui_width, ui_width_px};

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

/// Radius von Schaltflächen, Reitern und Eingabefeldern, logisch.
pub const CONTROL_RADIUS: f64 = 7.0;
/// Radius hervorgehobener Zeilen in Listen und Menüs, logisch.
pub const ROW_RADIUS: f64 = 6.0;
/// Radius von Menüs, Dialogen und Hinweisen, logisch.
pub const POPUP_RADIUS: f64 = 12.0;

pub fn popup(scene: &mut Scene, rect: UiBox, scale: f64) {
    outlined(scene, rect, scale, POPUP_RADIUS, Ink::PopupBack, Ink::Edge);
}

/// Eingabefeld: Grund des Charts mit feiner Kante, bei Fokus im Akzent.
pub fn field(scene: &mut Scene, rect: UiBox, scale: f64, focused: bool) {
    let edge = if focused { Ink::Accent } else { Ink::Edge };
    outlined(scene, rect, scale, CONTROL_RADIUS, Ink::Background, edge);
}

/// Rolle einer Schaltfläche. Je Ansicht gibt es höchstens eine
/// [`Control::Primary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Ohne Fläche; erst beim Überfahren hinterlegt.
    Quiet,
    /// Gewählter Reiter oder eingeschaltete Ansicht.
    Selected,
    /// Die eine Hauptaktion, etwa „Speichern“.
    Primary,
    /// Löschen und Entfernen.
    Danger,
    /// Zurzeit nicht verfügbar.
    Disabled,
}

impl Control {
    pub fn choice(selected: bool) -> Control {
        if selected {
            Control::Selected
        } else {
            Control::Quiet
        }
    }

    /// Fläche; `None` lässt den Grund durchscheinen.
    pub fn back(self, hover: bool) -> Option<Ink> {
        match self {
            Control::Selected => Some(Ink::ActiveCell),
            Control::Primary => Some(Ink::Accent),
            Control::Quiet | Control::Danger if hover => Some(Ink::HoverBack),
            Control::Quiet | Control::Danger | Control::Disabled => None,
        }
    }

    pub fn style(self, hover: bool) -> TextStyle {
        match self {
            Control::Selected => TextStyle::Strong,
            Control::Primary => TextStyle::OnLine,
            Control::Danger => TextStyle::Down,
            Control::Disabled => TextStyle::Faint,
            Control::Quiet if hover => TextStyle::Strong,
            Control::Quiet => TextStyle::Normal,
        }
    }
}

/// Schaltfläche mit mittigem Text.
pub fn button(
    scene: &mut Scene,
    rect: UiBox,
    line_h: i64,
    scale: f64,
    value: &str,
    control: Control,
    hover: bool,
) {
    if let Some(ink) = control.back(hover) {
        surface(scene, rect, scale, CONTROL_RADIUS, ink);
    }
    text(
        scene,
        rect,
        line_h,
        value,
        Face::Button,
        control.style(hover),
    );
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
        if on { Ink::Accent } else { Ink::Edge },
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
            ROW_RADIUS,
            bg,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_choice_and_main_action_have_a_resting_surface() {
        assert_eq!(Control::choice(false), Control::Quiet);
        assert_eq!(Control::choice(true).back(false), Some(Ink::ActiveCell));
        assert_eq!(Control::Primary.back(false), Some(Ink::Accent));
        for quiet in [Control::Quiet, Control::Danger] {
            assert_eq!(quiet.back(false), None);
            assert_eq!(quiet.back(true), Some(Ink::HoverBack));
        }
        assert_eq!(Control::Disabled.back(true), None);
        assert_eq!(Control::Disabled.style(true), TextStyle::Faint);
    }

    #[test]
    fn a_focused_field_has_an_accent_edge() {
        for (focused, edge) in [(false, Ink::Edge), (true, Ink::Accent)] {
            let mut scene = Scene::default();
            field(&mut scene, (0, 0, 80, 30), 2.0, focused);
            let inks: Vec<Ink> = scene.overlays.iter().map(|o| o.ink).collect();
            assert_eq!(inks, [edge, Ink::Background]);
        }
    }
}
