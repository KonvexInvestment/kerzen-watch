# kerzen-watch

Eine native Chart-App in Rust mit eigener Kerzen-Engine auf wgpu. Die Daten kommen über die API von Interactive Brokers (TWS), und zwar nur lesend.

**Stand:** Die Planung ist abgeschlossen, die Umsetzung hat noch nicht begonnen.
- Plan für Meilenstein 1: [docs/plans/2026-11-29-kerzen-watch-m1-plan.md](docs/plans/2026-11-29-kerzen-watch-m1-plan.md)
- Prüfprotokoll der drei Prüfrunden mit Codex und Gemini: [docs/plans/2026-11-29-kerzen-watch-m1-review-log.md](docs/plans/2026-11-29-kerzen-watch-m1-review-log.md)

## Meilenstein 1: „Ein Chart, der stimmt“

- Läuft auf macOS und Windows.
- Zeigt US-Aktien und ETFs in der regulären Handelszeit sowie VX- und RTY-Futures in der vollen Handelszeit, mit Kerzen von 1 Minute, 5 Minuten, 15 Minuten und 1 Stunde.
- Bietet Verschieben, Zoomen, Achsen, Fadenkreuz und Live-Kurse.
- Jeder Schritt wird von außen geprüft: gegen TradingView, den TWS-Chart, die Börsenkalender, von Hand nachgerechnete Pixel und eine Messung des Bildtakts.

Gebaut wird in fünf Scheiben, von klein nach groß:
1. Daten holen
2. erstes Fenster
3. Bewegen
4. Achsen und Fadenkreuz
5. Live

## Grundsätze

- Rein nativ: kein Tauri, keine Webview, keine fertige Chart-Bibliothek.
- Zugriff auf IB nur lesend. Es gibt keine Order-Funktionen.
- Marktdaten, Mitschnitte und Kontonummern kommen nie ins Repo.

## Entstehung

Geplant und gebaut mit Claude Code. Den Plan haben Codex und Gemini vor der ersten Zeile Code geprüft.

Das Projekt ist ein Werkzeug- und Lernprojekt und keine Anlageberatung.

## Lizenz

Wahlweise unter [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE).

Ausgenommen ist die mitgelieferte Schrift Fira Mono (`crates/kw-render/assets/FiraMono-Medium.ttf`, © Mozilla Foundation und Telefonica S.A.). Sie steht unter der [SIL Open Font License 1.1](crates/kw-render/assets/FiraMono-LICENSE). Das Programm enthält die Schrift; `kerzen-watch --lizenzen` gibt ihren Lizenztext aus.
