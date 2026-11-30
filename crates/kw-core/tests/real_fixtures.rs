//! Abbildung echter Dateien (Plan, Tests `kw-ib`): liest jede Datei unter
//! `fixtures/real/` und prüft Schema und Kerzen. Die Dateien liegen nur
//! lokal; fehlt der Ordner, wird der Test mit Hinweis übersprungen. Jeder
//! andere Lesefehler lässt ihn scheitern.

use std::path::Path;

use kw_core::Fixture;

#[test]
fn every_local_real_fixture_parses_and_validates() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/real");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Hinweis: {} fehlt, Test übersprungen", dir.display());
            return;
        }
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    let mut checked = 0;
    for entry in entries {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let fixture =
            Fixture::from_json(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let series = fixture.series().unwrap();
        assert!(!series.is_empty(), "{}: keine Kerzen", path.display());
        // Kerzenbeginn liegt auf dem Raster der Kerzengröße (UTC-Sekunden).
        // Für 1h richtet IB an der vollen Stunde aus, bei 9:30-Sitzungen
        // beginnt die erste Kerze trotzdem um 9:30; deshalb nur bis 15m.
        let step = fixture.bar_size.seconds();
        if step <= 900 {
            for bar in series.bars() {
                assert_eq!(
                    bar.time % step,
                    0,
                    "{}: Kerze {} nicht auf dem Raster",
                    path.display(),
                    bar.time
                );
            }
        }
        checked += 1;
    }
    if checked == 0 {
        eprintln!(
            "Hinweis: keine Dateien in {}, Test übersprungen",
            dir.display()
        );
    }
}
