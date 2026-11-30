//! Übersetzung der winit-Ereignisse in [`kw_core::Input`] (Plan S3.1).
//!
//! Alles Weitere, also was eine Eingabe bewirkt, entscheidet der reine
//! [`kw_core::Navigator`]. Hier wird nur umbenannt:
//!
//! - `MouseWheel` mit `LineDelta` (Mausrad; unter Windows auch Strg + Rad,
//!   so kommt Pinch vom Touchpad an) wird `Lines`, mit `PixelDelta`
//!   (Touchpad unter macOS, physische Pixel) wird `Pixels`.
//! - `PinchGesture` (nur macOS) wird `Pinch`.
//! - Mausbewegung, Verlassen des Fensters und die linke Taste steuern das
//!   Ziehen; es geht über den Fensterrand hinaus. Verliert das Fenster den
//!   Fokus, endet das Ziehen.
//! - Der Eintritt ins Fenster wird `CursorEntered`. Was er bedeutet, hängt
//!   davon ab, wie winit die Maus meldet ([`pointer`], Plan S4).
//! - Rohe Geräteereignisse der Tasten werden nicht genutzt: Sie kennen
//!   weder vertauschte Tasten noch die Maus, die das Ziehen begann, und am
//!   Mac kommen sie vor der letzten Bewegung an (Codex S3 R3).

use kw_core::{Input, Pointer};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};

/// Wie winit 0.30.13 auf dieser Plattform die Maus meldet: Unter Windows
/// gilt die letzte physische Position weiter, bis eine andere gemeldet
/// wird; sonst bleibt die logische Lage, und der Eintritt kommt ohne
/// Position ([`kw_core::nav`]).
pub fn pointer() -> Pointer {
    if cfg!(windows) {
        Pointer::Physical
    } else {
        Pointer::Logical
    }
}

/// Eingabe zu einem Fensterereignis, sonst `None`.
pub fn translate(event: &WindowEvent) -> Option<Input> {
    match event {
        WindowEvent::MouseWheel { delta, .. } => Some(scroll(*delta)),
        WindowEvent::PinchGesture { delta, .. } => Some(Input::Pinch(*delta)),
        WindowEvent::CursorMoved { position, .. } => Some(Input::CursorMoved {
            x: position.x,
            y: position.y,
        }),
        WindowEvent::CursorEntered { .. } => Some(Input::CursorEntered),
        WindowEvent::CursorLeft { .. } => Some(Input::CursorLeft),
        WindowEvent::MouseInput {
            state,
            button: MouseButton::Left,
            ..
        } => Some(button(*state)),
        WindowEvent::Focused(false) => Some(Input::Release),
        _ => None,
    }
}

/// Mausrad oder Touchpad.
pub fn scroll(delta: MouseScrollDelta) -> Input {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => Input::Lines {
            x: f64::from(x),
            y: f64::from(y),
        },
        MouseScrollDelta::PixelDelta(p) => Input::Pixels { x: p.x, y: p.y },
    }
}

/// Linke Maustaste.
pub fn button(state: ElementState) -> Input {
    match state {
        ElementState::Pressed => Input::Press,
        ElementState::Released => Input::Release,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    #[test]
    fn wheel_and_touchpad_keep_sign_and_unit() {
        // Windows: Rad nach vorn +1 Raste, waagrechtes Rad schon von winit gedreht.
        assert_eq!(
            scroll(MouseScrollDelta::LineDelta(0.0, 1.0)),
            Input::Lines { x: 0.0, y: 1.0 }
        );
        assert_eq!(
            scroll(MouseScrollDelta::LineDelta(-0.25, 0.0)),
            Input::Lines { x: -0.25, y: 0.0 }
        );
        // macOS: Touchpad in physischen Pixeln.
        assert_eq!(
            scroll(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                12.5, -3.0
            ))),
            Input::Pixels { x: 12.5, y: -3.0 }
        );
    }

    #[test]
    fn left_button_presses_and_releases() {
        assert_eq!(button(ElementState::Pressed), Input::Press);
        assert_eq!(button(ElementState::Released), Input::Release);
        assert_eq!(
            translate(&WindowEvent::Focused(false)),
            Some(Input::Release)
        );
        assert_eq!(translate(&WindowEvent::Focused(true)), None);
    }
}
