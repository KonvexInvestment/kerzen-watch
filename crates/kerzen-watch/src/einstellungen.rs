//! `einstellungen.txt` im Benutzerordner ([`crate::zuletzt::dir`]): Farben
//! des Programms. Format und Menü in [`kw_core::settings`].

use std::path::Path;

use kw_core::Settings;

use crate::zuletzt::dir;

pub const FILE: &str = "einstellungen.txt";

/// Aus `dir`; ohne oder mit unlesbarer Datei die Vorgaben.
pub fn load_from(dir: &Path) -> Settings {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => Settings::parse(&text),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("Einstellungen nicht lesbar ({}), Vorgaben", e.kind());
            }
            Settings::default()
        }
    }
}

pub fn save_to(settings: &Settings, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    kw_ib::local::write_atomic(&dir.join(FILE), settings.to_text().as_bytes())
}

/// Aus dem Ordner des Benutzers.
pub fn load() -> Settings {
    dir().map_or_else(Settings::default, |d| load_from(&d))
}

/// In den Ordner des Benutzers; ein Fehler kommt nur ins Log.
pub fn save(settings: &Settings) {
    let Some(d) = dir() else {
        log::warn!("Kein Ordner für die Einstellungen");
        return;
    };
    if let Err(e) = save_to(settings, &d) {
        log::warn!("Einstellungen nicht gespeichert: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::Theme;

    #[test]
    fn settings_come_back_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_from(dir.path()), Settings::default());
        let black = Settings {
            theme: Theme::Black,
            weekend: false,
            extended_hours: true,
            grid: false,
            session_breaks: true,
            key_levels: true,
            positions: false,
            alert_sound: false,
            indicator_favorites: kw_core::indicator_menu::Favorites::parse("stoch,ema,st"),
        };
        let sub = dir.path().join("neu");
        save_to(&black, &sub).unwrap();
        assert_eq!(load_from(&sub), black);
        let text = std::fs::read_to_string(sub.join(FILE)).unwrap();
        assert!(text.contains("\npositionen=aus\n"), "{text}");
        save_to(
            &Settings {
                positions: true,
                ..black
            },
            &sub,
        )
        .unwrap();
        assert!(load_from(&sub).positions);
    }

    #[test]
    fn an_old_file_without_the_positions_line_keeps_them_on() {
        // Stand vor dem Schalter „Positionen“: Die Zeile fehlt.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            "# kerzen-watch Einstellungen\nfarben=schwarz\nwochenende=aus\neth=an\ngitter=an\nsitzungen=an\nlevels=an\nalarm_ton=aus\n",
        )
        .unwrap();
        let read = load_from(dir.path());
        assert!(read.positions);
        assert_eq!(read.theme, Theme::Black);
        assert!(!read.weekend && read.key_levels && !read.alert_sound);
        // Beim nächsten Speichern kommt die Zeile dazu, mit „an“.
        save_to(&read, dir.path()).unwrap();
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.contains("\npositionen=an\n"), "{text}");
        assert_eq!(load_from(dir.path()), read);
    }
}
