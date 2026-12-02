# kerzen-watch: Regeln für Claude-Sitzungen

Native Chart-App in Rust mit eigener Kerzen-Engine auf wgpu. Plan: `docs/plans/2026-11-29-kerzen-watch-m1-plan.md`.

## Invarianten

- **IB nur lesend.** Keine Order-Funktionen, keine Einstellungen über die API. Der Test `crates/kw-ib/tests/read_only.rs` sucht nach den verbotenen Namen. An der Live-TWS ist „Read-Only API“ gesetzt.
- **Nichts Privates im Repo.** Marktdaten, Mitschnitte, Berichte, Kontonummern, IPs, IDs anderer Programme und Hardwaremarken kommen nie ins Repo. Sie liegen nur in den ignorierten Ordnern `fixtures/real/`, `recordings/`, `captures/`, `reports/`, `.ki-lab-rohdaten/` und `lokal/`. Neue Texte nennen solche Angaben nur als Platzhalter (`<Mac-IP>`, `<Windows-IP>`).
- **`check-public` vor jedem Push:** `cargo run -p check-public` muss grün sein. Es prüft den Stand und jeden Commit, der noch auf keinem Remote liegt.
- **Kern ohne GPU und TWS.** `kw-core` hat keine Abhängigkeit zu `ibapi`, `wgpu` oder `winit` und ist vollständig mit `cargo test` prüfbar.
- **Client-IDs:** 81 am Mac, 82 unter Windows. Andere IDs sind von anderen Programmen belegt.
- **Mitschnitte bleiben auf dem Rechner, der sie erzeugt hat.** Die Antwortdateien enthalten die Kontonummer.

## Commits und Pushes

- Commits nur auf Wunsch. Am Ende steht `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`, ohne Claude-Session-Link. Autor ist die GitHub-noreply-Adresse aus der lokalen Git-Konfiguration.
- Pushes und PRs nur nach Freigabe in der eigenen Sitzung. PR-Beschreibungen enden mit „🤖 Generated with [Claude Code](https://claude.com/claude-code)“, ohne Session-Link.

## Bauen und prüfen

Die Toolchain steht in `rust-toolchain.toml` (1.98.1). Ist `cargo` kein rustup-Proxy (etwa ein Symlink auf eine feste Toolchain), wird die Datei übergangen. Dann vorher den Toolchain-Ordner in den `PATH` setzen, zum Beispiel am Mac `export PATH="$HOME/.rustup/toolchains/1.98.1-aarch64-apple-darwin/bin:$PATH"`.

Je Scheibe auf Mac und Windows:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -p check-public
```

## Startbefehle

- S1: `cargo run -p kw-ib --bin kw-probe -- check [--host H --port 7496 --client-id 81] [--record]` und `… -- fetch SYMBOL BARSIZE [--month JJJJ-MM] [--exchange X] [--end ZEIT] [--duration "10 D"] [--schedule]`
- S2: `cargo run -p kerzen-watch -- --file fixtures/real/<datei>.json` (Log mit `KW_LOG=debug`, je gezeigtes Bild eine Zeile „Bild n gezeigt“); `cargo run -p kerzen-watch -- --lizenzen`
- S3: dasselbe Fenster, jetzt mit Verschieben (Touchpad waagrecht, Mausrad waagrecht, Ziehen) und Zoomen (Touchpad oder Mausrad senkrecht, Pinch, unter Windows Strg + Rad). Beweis 7: `cargo run --release -p kerzen-watch -- --bench [--bench-frames N] [--bench-size BxH] [--bench-scale S]`; Bildtakt im Fenster mit `cargo run --release -p kerzen-watch -- --synthetic --auto-pan 10`, gemessen mit Instruments (Metal System Trace) bzw. PresentMon
- S4: dasselbe Fenster mit Preisachse, Zeitachse in Börsenzeit und Fadenkreuz. Bilder ohne Fenster: `cargo test -p kerzen-watch -- --ignored snapshot` legt je Datei unter `fixtures/real/` PPM-Bilder in `captures/s4/` ab. Beweis 9 (Fadenkreuz gegen die Rohwerte, über den Weg der App): `cargo test -p kerzen-watch beweis9 -- --nocapture`; Achsen echter Dateien und TWS-Tabelle: `cargo test -p kw-core --test beweis9_real [-- --ignored --nocapture tws_table]`
- S5: `cargo run -p kerzen-watch -- SYMBOL BARSIZE [--month JJJJ-MM] [--exchange X] [--host H --port 7496 --client-id 81] [--record]` zeigt den Chart live von der TWS (unter Windows mit `--host <Mac-IP>`; die Client-ID 82 ist dort voreingestellt). Zustand im Fenstertitel und, außer bei „live“, oben rechts im Bild. `--record` schneidet jede Sitzung unter `recordings/<lauf>/` mit und legt beim Schließen `chart.json` und `schluss.txt` (Zustand und Zeit des Schließens) dazu; Beweis 10 besteht nur, wenn das Fenster beim Schließen „live“ war. Beweis 10 ohne TWS: `cargo run -p kw-ib --bin kw-probe -- replay recordings/<lauf>/ [--against fixtures/real/<datei>.json]`; Prüfung des Dekodierers an echten Mitschnitten: `cargo test -p kw-ib --lib -- --ignored real_recordings --nocapture`
- Alltag: `cargo run -p kerzen-watch` ohne Argumente zeigt den zuletzt gezeigten Live-Chart (`zuletzt.txt` und `kerzen-watch.log` im Benutzerordner, macOS `~/Library/Application Support/kerzen-watch/`, Windows `%APPDATA%\kerzen-watch\`). Im Fenster Symbol oder Kerzengröße (`1`, `5`, `15`, `60`) tippen und Enter; mit `--record` kein Wechsel. Programm bauen: `scripts/mac-app.sh` bzw. `scripts/windows-verknuepfung.ps1`.
- Mehrere Charts: Ohne Argumente kommen alle zuletzt offenen Fenster mit Lage und Größe zurück (`zuletzt.txt`, Zeilen `fenster=SYMBOL[@BÖRSE] BARSIZE [x,y BxH]`). Befehl + N bzw. Strg + N öffnet ein weiteres Fenster, Befehl + W bzw. Strg + W schließt eines. Alle Fenster teilen eine TWS-Verbindung (`kw-ib/src/hub.rs`) mit der Client-ID des Systems. Mit `--record` gibt es nur ein Fenster.
- Laufzeiten: Leiste oben links in jedem Live-Fenster (`kw-core/src/toolbar.rs`) wechselt die Kerzengröße per Klick: 1m, 5m, 15m, 30m, 1h, 4h, 1D, 1W. Tages- und Wochenkerzen haben bei IB nur ein Datum; ihre Zeit ist Mitternacht in der Börsenzeitzone, bei Wochen am Montag (`kw-ib/src/ib.rs`, `map_bars`). Mitschnitte (`--record`) nur mit 1m bis 4h. `kw-probe` fragt weiter nur 1m, 5m, 15m und 1h an.
- Cache: Kontrakte (`kontrakte.json`, Aktien 7 Tage, Futures bis Handelsende) und Kerzen je Reihe (`kerzen/<conId>-<Größe>-<rth|voll>.json`) unter `cache/` im Benutzerordner (`zuletzt::cache_dir`), nie im Repo, nicht mit `--record`. Start und Wechsel zeigen den Cache sofort (`LiveEvent::Cached`), der Stream fragt nur die Lücke ab (`kw-core/src/cache.rs`, `plan`/`merge`); weicht eine bestätigte Kerze im Überlapp oder in einer vollen Antwort ab, wird die Reihe verworfen und voll neu geladen; ihre Epoche (`Hub::epoch`) steigt, und Charts mit Daten einer älteren ersetzen beim nächsten Snapshot alles. Charts mit derselben Reihe teilen einen Stream (`kw-ib/src/feed.rs`, `Hub::tap`). Die Bremse hat zwei Spuren: Kontraktsuche und Historie (`throttle.rs`, `Lane`), je höchstens 5 Abfragen in 2 s; die IB-Grenzen für gleiche Abfragen gelten erst bis 30-s-Kerzen.
- Watchlist: Leiste rechts in jedem Live-Fenster (`kerzen-watch/src/watchlist.rs`, Zeichnen in `kw-core/src/sidebar.rs`), Liste in `watchlist.txt` im Benutzerordner. Klick oder ↑/↓ wechselt den Chart, `+`/`-` nimmt auf oder entfernt, Befehl + L bzw. Strg + L blendet aus. Kurse über einen eigenen Thread an der gemeinsamen Verbindung (`kw-ib/src/quotes.rs`, `reqMktData`, nur lesend); er beginnt keinen Verbindungsversuch selbst. Mit `--record` keine Watchlist.
- Optionen im Chart: Ein Thread liest die Positionen an der gemeinsamen Verbindung (`kw-ib/src/positions.rs`, `reqPositions`, nur lesend; Basiswert, echter Verfall und Multiplikator aus den Kontraktdetails der Option, `Session::option_details`, nur bei freier Bremse; nach 1101 neues Abo) und meldet sie als `UserEvent::Holdings`. Linien je Chart in `kw-core/src/holdings.rs` (`position_lines`), gezeichnet in `kw-core/src/chart.rs` (`draw_lines`). Rohe Positionen verlassen `ib.rs` nicht (`PositionFeed`, `PositionEvent`); das Konto wird dort nur als Hash mit Zufallsschlüssel je Abo gelesen (`AccountKeys`), TWS-Meldungen zum Abo nur mit Kennung; `read_only.rs` prüft das. Eigene Linien: Alt + Klick, Ziehen, Entf, gespeichert in `linien.txt` im Benutzerordner (`kerzen-watch/src/lines.rs`). Nicht mit `--record`. Indizes (`SPX`, `XSP`, `NDX`, `RUT`, `VIX`) und Futures (`ES`, `MES`, `NQ`, `MNQ`, `YM`, `MYM`, `M2K` neben `VX`, `RTY`) in `kw-ib/src/select.rs`. Live prüfen: `cargo run -p kw-ib --bin kw-probe -- resolve SPX ES NQ YM M2K` und `… -- positions` (nur Bildschirm, ohne `--record`). Bild ohne Fenster: `cargo test -p kerzen-watch -- --ignored snapshot_lines` nach `captures/optionen/`.
- Schneller: Ein Thread lädt die Reihen der Watchlist in den Kerzengrößen der offenen Fenster vorab in den Cache, nur wenn die Bremse 1 s frei war (`kw-ib/src/prefetch.rs`, `Hub::adopt_series`). Nähert sich die Ansicht auf eine Bildbreite dem Anfang (`Navigator::near_start`), lädt ein zweiter Thread ältere Kerzen davor und legt sie in den Cache (`kw-ib/src/backfill.rs`, `Hub::extend_older`); nicht mit `--record`. Messen: `cargo run --release -p kerzen-watch -- --bench-start [--bench-fenster N] [--bench-kerzen K]` (Start ohne Fenster und TWS); `… -- --bench-wechsel "SPY 5m, QQQ, RTY, SPY, 1h, älter" [--bench-runden N] [--bench-takt MS] [--bench-cache ORDNER] [--bench-vorladen]` an der TWS (die App darf nicht laufen). Im Log je Start und Wechsel „Kerzen aus dem Cache nach“, „Snapshot … nach“, „live nach“ und „Kerzen im Bild nach“.
