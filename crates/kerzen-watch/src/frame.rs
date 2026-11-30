//! Umgang mit dem Ergebnis von `get_current_texture()` (Plan S2.3), als reine
//! Regel ohne GPU testbar.
//!
//! | Ergebnis | Reaktion |
//! |---|---|
//! | `Success` | zeichnen |
//! | `Suboptimal` | zeichnen, danach neu konfigurieren |
//! | `Timeout` | Bild auslassen, genau einmal neu anfordern |
//! | `Occluded` | Bild auslassen; `Occluded(false)` oder das nächste Ereignis fordert neu an |
//! | `Outdated` | neu konfigurieren, einmal neu anfordern |
//! | `Lost` | Oberfläche neu erzeugen und konfigurieren |
//! | `Validation` | loggen, auslassen |
//!
//! Nach jeder Wiederherstellung wird ein Bild angefordert, aber ohne
//! Schleife: Die Regel merkt sich, ob ein Bild aussteht (`pending`) und ob
//! sie seit dem letzten gesunden Bild oder äußeren Ereignis schon einmal
//! selbst angefordert hat (`retried`). Ein zweiter Fehlschlag in Folge
//! fordert nichts mehr an. Das nächste äußere Ereignis (Eingabe, Fokus,
//! Bewegen, Sichtbarkeit) gibt genau eine neue Anforderung frei, aber nur,
//! solange ein Bild aussteht; im Leerlauf ohne ausstehendes Bild fordert
//! keine Eingabe ein Bild an.

/// Ergebnis von `get_current_texture()` ohne die Textur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acquire {
    Success,
    Suboptimal,
    Timeout,
    Occluded,
    Outdated,
    Lost,
    Validation,
}

impl Acquire {
    pub fn of(t: &wgpu::CurrentSurfaceTexture) -> Acquire {
        match t {
            wgpu::CurrentSurfaceTexture::Success(_) => Acquire::Success,
            wgpu::CurrentSurfaceTexture::Suboptimal(_) => Acquire::Suboptimal,
            wgpu::CurrentSurfaceTexture::Timeout => Acquire::Timeout,
            wgpu::CurrentSurfaceTexture::Occluded => Acquire::Occluded,
            wgpu::CurrentSurfaceTexture::Outdated => Acquire::Outdated,
            wgpu::CurrentSurfaceTexture::Lost => Acquire::Lost,
            wgpu::CurrentSurfaceTexture::Validation => Acquire::Validation,
        }
    }
}

/// Was nach dem Holen der Textur zu tun ist, in dieser Reihenfolge:
/// zeichnen, Oberfläche neu erzeugen, neu konfigurieren, neues Bild anfordern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reaction {
    pub draw: bool,
    pub recreate: bool,
    pub reconfigure: bool,
    pub request_redraw: bool,
    pub log: Option<&'static str>,
}

/// Ausstehendes Bild und einmalige Selbstanforderung.
#[derive(Debug, Default)]
pub struct FramePolicy {
    pending: bool,
    retried: bool,
}

impl FramePolicy {
    /// Etwas verlangt ein neues Bild: Start, Größe, Skalierung,
    /// Sichtbarkeit, neue Daten. Der Aufrufer fordert ein Bild an.
    pub fn want_frame(&mut self) {
        self.pending = true;
        self.retried = false;
    }

    /// Ein anderes äußeres Ereignis (Eingabe, Fokus, Bewegen …). Rückgabe:
    /// ob jetzt ein Bild anzufordern ist, nämlich nur, wenn eins aussteht.
    pub fn external_event(&mut self) -> bool {
        self.retried = false;
        self.pending
    }

    /// Ein Bild wurde gezeigt.
    pub fn presented(&mut self) {
        self.pending = false;
    }

    #[cfg(test)]
    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn on_acquire(&mut self, a: Acquire) -> Reaction {
        let mut r = match a {
            Acquire::Success => Reaction {
                draw: true,
                ..Reaction::default()
            },
            Acquire::Suboptimal => Reaction {
                draw: true,
                reconfigure: true,
                request_redraw: true,
                log: Some("Oberfläche nicht optimal, wird neu konfiguriert"),
                ..Reaction::default()
            },
            Acquire::Timeout => Reaction {
                request_redraw: true,
                log: Some("Zeitüberschreitung beim Holen der Textur, Bild ausgelassen"),
                ..Reaction::default()
            },
            Acquire::Occluded => Reaction::default(),
            Acquire::Outdated => Reaction {
                reconfigure: true,
                request_redraw: true,
                log: Some("Oberfläche veraltet, wird neu konfiguriert"),
                ..Reaction::default()
            },
            Acquire::Lost => Reaction {
                recreate: true,
                reconfigure: true,
                request_redraw: true,
                log: Some("Oberfläche verloren, wird neu erzeugt"),
                ..Reaction::default()
            },
            Acquire::Validation => Reaction {
                log: Some("Validierungsfehler beim Holen der Textur, Bild ausgelassen"),
                ..Reaction::default()
            },
        };
        if a == Acquire::Success {
            self.retried = false;
        } else if r.request_redraw {
            r.request_redraw = !self.retried;
            self.retried = true;
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_from_the_plan() {
        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Success);
        assert!(r.draw && !r.reconfigure && !r.recreate && !r.request_redraw);

        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Suboptimal);
        assert!(r.draw && r.reconfigure && !r.recreate && r.request_redraw);

        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Timeout);
        assert!(!r.draw && !r.reconfigure && r.request_redraw);

        let mut p = FramePolicy::default();
        assert_eq!(p.on_acquire(Acquire::Occluded), Reaction::default());

        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Outdated);
        assert!(!r.draw && r.reconfigure && !r.recreate && r.request_redraw);

        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Lost);
        assert!(!r.draw && r.recreate && r.reconfigure && r.request_redraw);

        let mut p = FramePolicy::default();
        let r = p.on_acquire(Acquire::Validation);
        assert!(!r.draw && !r.request_redraw && r.log.is_some());
    }

    #[test]
    fn timeout_requests_exactly_once_without_a_loop() {
        let mut p = FramePolicy::default();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Timeout).request_redraw);
        // Das angeforderte Bild läuft wieder in eine Zeitüberschreitung: keine zweite Anforderung.
        assert!(!p.on_acquire(Acquire::Timeout).request_redraw);
        assert!(!p.on_acquire(Acquire::Outdated).request_redraw);
        assert!(p.pending());
    }

    #[test]
    fn timeout_timeout_then_focus_recovers_once() {
        // Codex S2-R1 Nr. 7: Timeout → Timeout → Fokus.
        let mut p = FramePolicy::default();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Timeout).request_redraw);
        assert!(!p.on_acquire(Acquire::Timeout).request_redraw);
        assert!(p.external_event(), "Fokus fordert das ausstehende Bild an");
        assert!(p.on_acquire(Acquire::Timeout).request_redraw);
        assert!(!p.on_acquire(Acquire::Timeout).request_redraw);
    }

    #[test]
    fn occluded_then_input_recovers() {
        let mut p = FramePolicy::default();
        p.want_frame();
        assert_eq!(p.on_acquire(Acquire::Occluded), Reaction::default());
        assert!(p.external_event());
        assert!(p.on_acquire(Acquire::Success).draw);
        p.presented();
        assert!(!p.pending());
    }

    #[test]
    fn idle_input_requests_nothing() {
        let mut p = FramePolicy::default();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Success).draw);
        p.presented();
        for _ in 0..100 {
            assert!(!p.external_event());
        }
    }

    #[test]
    fn a_healthy_frame_frees_the_next_recovery() {
        let mut p = FramePolicy::default();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Outdated).request_redraw);
        assert!(p.on_acquire(Acquire::Success).draw);
        p.presented();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Lost).request_redraw);
    }

    #[test]
    fn steady_suboptimal_does_not_redraw_forever() {
        let mut p = FramePolicy::default();
        p.want_frame();
        assert!(p.on_acquire(Acquire::Suboptimal).request_redraw);
        p.presented();
        for _ in 0..5 {
            let r = p.on_acquire(Acquire::Suboptimal);
            assert!(r.draw && r.reconfigure && !r.request_redraw);
            p.presented();
        }
    }
}
