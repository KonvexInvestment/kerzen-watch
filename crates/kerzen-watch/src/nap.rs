//! Drosselung verdeckter Programme (nur macOS, „App Nap“). Liegt das Fenster
//! verdeckt oder ist der Bildschirm gesperrt, darf macOS Zeitgeber strecken
//! und dem Programm Rechenzeit entziehen. Für den Chart allein ist das
//! richtig. Gekoppelte Geräte und Alarme warten aber gerade dann auf den Mac.
//!
//! Die Meldung an macOS verhindert nur die Drosselung. Bildschirm und Mac
//! gehen weiter in den Ruhezustand, darüber entscheidet „Mac wach halten“.

use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};

const OPTIONS: NSActivityOptions = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;

/// Hält die Meldung an macOS, solange sie gebraucht wird; der Inhalt beendet
/// sie.
#[derive(Default)]
pub struct NoNap(Option<Box<dyn FnOnce()>>);

impl NoNap {
    /// Beginnt oder beendet die Meldung nur beim Wechsel.
    pub fn set(&mut self, needed: bool) {
        if needed == self.0.is_some() {
            return;
        }
        log::info!(
            "Drosselung durch macOS {}",
            if needed { "aus" } else { "erlaubt" }
        );
        if let Some(end) = self.0.take() {
            return end();
        }
        let process = NSProcessInfo::processInfo();
        let activity = process
            .beginActivityWithOptions_reason(OPTIONS, ns_string!("Mobilfreigabe oder Alarme"));
        self.0 = Some(Box::new(move || {
            // SAFETY: `activity` stammt aus beginActivity desselben Objekts
            // und wird genau einmal beendet (FnOnce).
            #[allow(unsafe_code)]
            unsafe {
                process.endActivity(&activity);
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_activity_follows_the_need_and_never_keeps_the_mac_awake() {
        assert!(!OPTIONS.contains(NSActivityOptions::IdleSystemSleepDisabled));
        assert!(!OPTIONS.contains(NSActivityOptions::IdleDisplaySleepDisabled));
        let mut nap = NoNap::default();
        nap.set(false);
        assert!(nap.0.is_none());
        for _ in 0..2 {
            nap.set(true);
            nap.set(true);
            assert!(nap.0.is_some());
            nap.set(false);
            assert!(nap.0.is_none());
        }
    }
}
