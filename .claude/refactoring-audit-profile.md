# refactoring-audit profile: kerzen-watch

**Erkannt an:** `Cargo.toml` mit den Crates `kw-core`, `kw-ib`, `kw-hl`, `kw-render`, `kerzen-watch`, `check-public`; `docs/plans/2026-11-29-kerzen-watch-m1-plan.md`.

**Typ:** gemischt.

- `kw-core`: Typ A. Reine Rechen- und Szenenbibliothek (Kerzen, Achsen, Indikatoren, Optionen, Wochenend-Anker, Rolls, Layouts). Werte rein, Szene oder Ergebnis raus.
- `kw-ib`, `kw-hl`: Typ B. Threads an der gemeinsamen TWS-Verbindung bzw. an der Hyperliquid-API, Cache auf der Platte, Bremse.
- `kerzen-watch`: Typ B. Fenster (winit), Ereignisschleife, Benutzerdateien, Mitteilungen.
- `kw-render`: Hülle zur GPU (wgpu). `check-public`: Werkzeug, liest git.

**Zuerst lesen:** `CLAUDE.md` (Invarianten, Startbefehle, Prüfbefehle), dann die Abschnitte der CLAUDE.md zu den Crates, die der Befund betrifft.

## Scan

    python3 -I -S "${CLAUDE_PLUGIN_ROOT}/scripts/scan.py" "<repo>"

- Keine zusätzlichen Ausschlüsse nötig: `target/`, `captures/`, `recordings/`, `reports/`, `fixtures/real/`, `lokal/` und `.claude/worktrees/` ignoriert git.
- Interpreter: jedes Python 3.8+; das Repo hat keinen Python-Code.
- Toolchain für Prüfungen: `rust-toolchain.toml` (1.98.1). Ist `cargo` ein Symlink auf eine feste Toolchain, vorher `export PATH="$HOME/.rustup/toolchains/1.98.1-aarch64-apple-darwin/bin:$PATH"`.
- Bekannte Fehlalarme: `/bin/`-Programme (`kw-probe`, `kw-hl-probe`) und `bench_*.rs` sind Einstiegspunkte bzw. Messwerkzeuge; `unwrap`, `print` und Uhrzeit sind dort kein Befund. `let _ = …send(…)` an Threads beim Beenden ist gewollt.

## Umfang

Rust ist voll gescannt. Nicht gescannt und im Bericht zu nennen: WGSL-Shader (`kw-render/src/*.wgsl`), PowerShell- und Shell-Skripte unter `scripts/`.

## Gewichtung

1. K6 Uhrzeit in Entscheidungen (Roll, Verfall, Wochenendfenster, Handelszeiten, Cache-Ablauf): Diese Logik ist sonst nur am echten Tag prüfbar. Der Kern bekommt die Zeit als Parameter; Befund ist jede Hüllen-Stelle, die die Wanduhr mitten in einer Entscheidung liest statt sie zu übergeben.
2. K5 lange Funktionen in der Ereignisbehandlung der App (`app/events.rs`, `app/redraw.rs`, `app/handler.rs`): Kein Test ruft `window_event` auf; die Reihenfolge der Ebenen ist bisher nur am Fenster geprüft. Mausereignisse lassen sich ohne Fenster bauen (`CursorMoved`, `MouseInput`, `MouseWheel` mit dem sicheren `DeviceId::dummy()` aus winit 0.30.13), Tastaturereignisse nicht (`KeyEvent` hat das private Feld `platform_specific`). Vor dem Herauslösen also Charakterisierungstests über Mausereignisse an einem `ChartWindow` ohne `gfx`.
3. K9 doppelte Domänenregeln zwischen Chart, Watchlist und Depot (Wochenend-Nachweis, Anker, Kursquellen): Drift zeigt verschiedene Kurse für dasselbe Symbol.
4. K2 verschluckte Fehler in `kw-ib`/`kw-hl`, die Daten verändern (Cache, Replay, Kette).
5. K7 Sperren im `Hub` (`kw-ib/src/hub.rs`) nur mit Beleg (Wartezeit, mehrere Sperren in wechselnder Reihenfolge).

Weniger wichtig: K3 (f64 sind Preise, Pixel und Kennzahlen zur Analyse, kein Buchgeld; Roll-Versätze rechnet `decimal::add_decimal` exakt), K8 (`serde_json::Value` nur an der HL-Schnittstelle `kw-hl/src/wire.rs`), K4 (Ausgabe nur in Einstiegspunkten).

## Je Audit messen

- `grep -rn "::now()" crates/kw-core/src` muss leer sein (Kern ohne Uhr); ebenso `std::fs`, `env::var`.
- Uhrzeit in `kw-ib/src/worker.rs`, `hub.rs`, `kw-hl/src/worker.rs`, `kerzen-watch/src/live.rs`: Wo fließt sie in eine Entscheidung statt in Takt, Frist oder Log?
- Länge von `window_event`, `redraw`, `user_event` und `chart_scene_styled` und ob seit dem letzten Audit Teile herausgelöst wurden.
- Schreiben alle Benutzerdateien weiter über `kw_ib::local::write_atomic`?
- Tests, die Daten aus `Timestamp::now()` bauen (abhängig vom Tag).

## Strukturelle Hypothesen

- Die Reihenfolge der Ebenen beim Klick (Toast, Kontextmenü, Popover, Suche, Werkzeugleiste, Zeichenleiste, Watchlist, Preisachse, Chart) und die Wahl des Mauszeigers lassen sich als reine Funktionen aus `window_event` lösen (R1); erster Schritt: der Mauszeiger.
- Das Stapeln der Preisachsen-Kästen in `chart_scene_styled` ist ein eigener reiner Schritt (R1).
- `ChartWatch::covered_at` und `QuoteRef::covered_at` in `kw-hl/src/worker.rs` sind eine Regel und gehören nach `kw-core/src/weekend.rs` (R5).
- `Hub::instrument_at` und `Instrument::hours_need_refresh` nehmen die Zeit schon als Parameter. Die Wanduhr lesen ihre Aufrufer `Hub::instrument` und `Run::sync_hours`; deshalb bauen einige Worker-Tests ihre Ketten relativ zu „heute“. Ansatz dort, nicht in den Funktionen selbst.

## Regeln für den Umbau

- Invarianten der CLAUDE.md gelten: IB nur lesend (`kw-ib/tests/read_only.rs`), nichts Privates im Repo, `kw-core` ohne `ibapi`/`wgpu`/`winit`.
- Je Schritt: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo run -p check-public`; bei Zeichenänderungen die Bildtests (`--ignored snapshot…`).
- Öffentliche Einstiege bleiben als Hülle, die die Uhr liest (`Live::apply` → `Live::apply_at`); neue Zeit-Parameter in Unix-Sekunden wie im Kern.
- Commits nur auf Wunsch, Pushes und PRs nur nach Freigabe in der eigenen Sitzung; Prüfrunde über Codex `review`, höchstens eine je Schritt.

## Verlauf

### Audit 2026-12-09, Commit 67a8331

Kein Umbau nötig, vier Befunde mittel bis klein: Uhr in der Roll-Entscheidung des Workers und beim Wochenend-Nachweis (umgesetzt: `Run::refront(now)`, `Run::follow_roll(now)`, `Run::prime_at(now)`, `Live::apply_at`), Ereignisbehandlung des Fensters, doppeltes `covered_at`, lange Szenenfunktion. Korrektur durch Codex: Die Annahme, winit-Mausereignisse seien ohne `unsafe` nicht baubar, war falsch. Verworfen: f64 (keine Geldbeträge), `unwrap_or_default` im Replay (wie `ibapi`, `validate()` weist ab), `let _ =` (Thread-Sendungen, Logs), HashMap im HL-Worker (Ausgabe über `BTreeSet`), `unsafe` (nur `set_var` beim Start). Nur zur Orientierung; vor dem nächsten Bericht neu messen.
