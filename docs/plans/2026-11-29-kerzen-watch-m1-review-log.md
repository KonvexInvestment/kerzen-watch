# Prüfprotokoll: kerzen-watch – Meilenstein 1

Plan: docs/plans/2026-11-29-kerzen-watch-m1-plan.md · Prüfer: Codex (codex-cli 0.171.0, Modell und Aufwand aus der Codex-Konfiguration des Nutzers) und Gemini (Plugin gemini 1.0.1 über agy 1.5.20, Modell gemini-4-neon-xhigh); Gemini kam auf Wunsch des Nutzers dazu

Fremde Produktnamen sind seit 2026-12-08 neutral als „zweite Datenquelle“ bezeichnet; der Inhalt ist sonst unverändert.

## Runde 1, 2026-11-29
Prüfer: Codex (liest den Arbeitsordner und die Bibliotheksquellen), Gemini (Export von Commit 78909fc, einem leeren Startcommit, das vor der Veröffentlichung als 9244732 neu angelegt wurde; Plan im Auftrag)
Urteil: Codex „not sound“ · Gemini „sound with fixes“
Hinweise aus dem Lauf: Gemini meldete keine Websuche. In agy ist zusätzlich der MCP-Dienst structural-biology_structure_viewer_mcp aktiv; seine Werkzeuge waren gesperrt, seine Ressourcen lesbar. Gemini nutzte 6 Rechnungen in Pyodide.

| # | Prüfer | Schwere | Befund (Datei:Zeile) | Umgang | Änderung im Plan |
|---|---|---|---|---|---|
| 1 | Codex 1, Gemini 3 | P1 | VX heißt bei IB `symbol=VIX`, Handelsklasse VX; Verfall mitten am Tag, `last_trade_time` leer (ibapi `contracts/common/decoders.rs:243`); conId festhalten; mehrdeutige Aktien | angenommen, am Code geprüft | S1.4 neu (Abbildung, Schlusszeit-Tabelle, feste conId, eingesetzte Uhr), Beweis 4 ohne Warten auf den 17.12. |
| 2 | Codex 2 | P1 | `ibapi` 5.8 verlangt Serverversion ≥ 213 (`connection/common.rs:379`); TWS-Version unbekannt; Probe gehört an den Anfang; Update-Takt 4–6 s | angenommen, am Code geprüft | S1.2 Probe gegen die echte TWS zuerst; Annahme und Risiko zur Serverversion |
| 3 | Codex 3, Gemini 2 | P1 | Zehn Tage 5m erreichen den 30.10. und 2.11. nicht; Futures-Sitzungen unbewiesen | angenommen, nachgerechnet | `--end`/`--duration` in `kw-probe`, Beweis 3 mit VX/RTY und Handelszeitplan |
| 4 | Codex 4 | P1 | Datenbeweis zu schwach (95 %, drei Stichproben); fehlende Felder werden zu 0 (`historical/common/decoders.rs:124`); kein immer laufender Test; Volumeneinheit ohne Verbraucher | teilweise angenommen | Zeilenweiser Abgleich mit erklärter Abweichung, Einstellungen der zweiten Quelle festgehalten, `protoc`-Stichprobe je Instrument, künstlicher Abbildungstest, Prüfregel Preis > 0; Volumeneinheit nach S7. Abgelehnt: unabhängige Dekodierung für alle Größen, weil zwei externe End-zu-End-Abgleiche plus `protoc`-Stichprobe Feldfehler schon aufdecken |
| 5 | Codex 5, Gemini 5 | P1 | Reparatur nach Abbruch verliert Korrekturen, Regel „ältere verwerfen“ falsch; kein Nachführen am rechten Rand | angenommen, am Code geprüft (`historical/mod.rs:450`) | S5.2: Snapshot ersetzt Überlappung, Update nach Zeitstempel einsortieren, Lücke markieren, Nachführen nur am Rand; Beweise 10/11 auf abgeschlossene Kerzen im gemeinsamen Zeitraum |
| 6 | Codex 6, Gemini 4 | P1 | Zwei Ebenen der Wiederverbindung (Transport verbindet selbst neu, `transport/sync.rs:554`); 1100/1101/1102; 162 ist ein Sammelcode; 2103/2105/2157 fehlen; Wartezeiten, Abbruch beim Schließen | angenommen, am Code geprüft | `reconnect_forever`, globaler Meldungsstrom, Zustandstabelle S5.3, Fehlerklassen S1.5 inklusive Unterfälle von 162, Wartezeiten, Abbruch beim Schließen |
| 7 | Codex 7 | P1 | 1D-Futures: Settlement kommt später, Handelsdatum über zwei Kalendertage | angenommen durch Vereinfachung | 1D aus M1 nach S6 mit eigener Settlement-Regel |
| 8 | Codex 8, Gemini 11 | P1 | Rohmitschnitt enthält die Kontonummer (`connection/common.rs:274`); Nur-Lesen-Test zu schwach; keine Prüfung vor dem Push; Kontraktdaten für Tests unklar | teilweise angenommen | `check-public` vor jedem Push, Mitschnitte bleiben auf dem Rechner, der sie erzeugt; Liste erlaubter ausgehender Nachrichten (Beweis 12); breiterer Quelltexttest; selbst gebaute Kontraktlisten im Repo. Abgelehnt: TWS „Read-Only API“ als Pflicht, weil ein anderes eigenes Programm über dieselbe TWS Orders bereitstellt (in Runde 2 widerlegt, siehe Nr. 20) |
| 9 | Codex 9, Gemini 7 | P1 | Lebenszyklus von Fenster und Oberfläche fehlt; 0×0 beim Minimieren; Lost/Outdated; Zustand mit 0 Kerzen | angenommen | S2.3 Lebenszyklus nach winit 0.30, S2.1 Sonderfälle 0/1/flach |
| 10 | Codex 10, Gemini 9 | P1 | 1 px Körper plus Lücke passen nicht in 1 px; mittiger Docht nur bei ungerader Breite; Beweis 8 gegen Gesamtdaten falsch | angenommen, nachgerechnet | S2.1 Rechteckregeln je Bereich von s, Beweis 8 pro Spalte gegen direkte Reduktion |
| 11 | Codex 11, Gemini 12 | P2 | Pinch nur unter macOS (`winit event.rs:284`); Windows-Touchpad liefert Strg + Mausrad | angenommen, am Code geprüft | S3.1 Eingaben je Plattform, Anker horizontal |
| 12 | Gemini 1, Codex 12 | P0 | Schritt 2,5 mit Stellen aus minTick ergibt falsch gerundete Beschriftung; feste Anzahl 4–10 widerspricht Höhe und Überlappung; Fadenkreuz bei Zusammenfassung unklar | angenommen, nachgerechnet | S4.2 Schritte {1, 2, 5} als Vielfache von minTick, Stellen = max; Anzahl aus Textmaßen; Fadenkreuz-Regel für Spalten |
| 13 | Gemini 6, Codex 13 | P1 | 6,9 ms mit Vsync auf 59/100 Hz unerfüllbar; Text erst in S4; Zeitstempelabfragen unnötig; Bildbeweis nur Urteil | angenommen | Arbeitszeit ohne Vsync in Release mit `on_submitted_work_done`; Bildtakt extern (Metal-HUD, PresentMon); Wiederholung nach S4/S5; Bildschirmaufnahme in physischen Pixeln |
| 14 | Codex 14 | P2 | Startbefehl je Scheibe fehlt; gleiche Client-ID auf zwei Rechnern kollidiert; 326 als `ClientIdInUse` | angenommen | Startbefehle je Scheibe; Client-ID 81 am Mac, 82 unter Windows; Klasse `ClientIdInUse` |
| 15 | Codex 15 | P3 | Ist-Zustand und Freigaben nach außen ungenau | angenommen | Ist-Zustand mit Startcommit; Entscheidung „Freigaben nach außen“ |
| 16 | Gemini 8 | P1 | `f64::min` übergeht NaN; Zeitart und Kerzengröße fehlen in `Series`; Windows hat keine tz-Datenbank | angenommen | Prüfregeln als Einzelvergleiche, Kerzengröße und Schema, `jiff` mit mitgelieferter tz-Datenbank |
| 17 | Gemini 10 | P2 | Nachführen am rechten Rand; Streaming nicht für alle Größen geprüft | angenommen | S5.2 Nachführen; Probe in S1.2 holt jede Größe |

Ideen zum Umfang: Gemini schlägt die TWS-Einstellung „Read-Only API“ vor. Abgelehnt, siehe Nr. 8.

## Runde 2, 2026-11-29
Prüfer: Codex, Gemini (Bestätigungsrunde mit Diff zur Fassung aus Runde 1)
Urteil: Codex „not sound“ · Gemini „sound with fixes“
Hinweise aus dem Lauf: Gemini meldete keine Websuche; der zusätzliche MCP-Dienst in agy blieb gesperrt; 7 Rechnungen in Pyodide. Gemini bestätigte beide Ablehnungen aus Runde 1, ohne die Dateien des anderen eigenen Programms zu sehen (nicht im Export).

| # | Prüfer | Schwere | Befund (Datei:Zeile) | Umgang | Änderung im Plan |
|---|---|---|---|---|---|
| 18 | Codex 1 | P0 | Fehlerfälle der Oberfläche passen nicht zu wgpu 30: kein `OutOfMemory`, `Lost` heißt neu erzeugen (`wgpu api/surface_texture.rs:48`) | angenommen, am Code geprüft | S2.3 Tabelle mit allen sieben Ergebnissen |
| 19 | Codex 2, Gemini 7 | P0 | `check-public` prüft nur den Stand, nicht die Commits; Muster übersehen `DF` und achtstellige Nummern; läuft unter Windows nicht ohne Shell | angenommen, am Code eines anderen eigenen Programms geprüft (Kontoformat) | `check-public` als Rust-Programm, prüft jeden noch nicht gepushten Commit, Muster `\bD?[UFI]\d{7,8}\b` |
| 20 | Codex 3 | P1 | Ablehnung „Read-Only API“ beruht auf einer falschen Annahme über ein anderes eigenes Programm an der TWS | Nutzerentscheidung: „Read-Only API“ wird gesetzt; Ablehnung aus Runde 1 zurückgezogen | Entscheidung, Annahme und Voraussetzung der Probe; Beweis 12 nennt die Einstellung; Freischaltung des LAN-Zugangs in den Annahmen |
| 21 | Codex 4 | P1 | Die Hilfe zum Neu-Abonnieren blockiert in `next()` (`subscriptions/resubscribe.rs:135`); Status und Schließen hängen | angenommen, am Code geprüft | eigener Worker mit `next_timeout`/`try_next`/Befehlskanal, Neu-Abo genau einmal je Ereignis |
| 22 | Codex 5 | P1 | Fristen und Bremse greifen nicht an den echten Aufrufen: TCP-Aufbau ohne Frist (`transport/sync.rs:1313`), `fetch()` sendet nach Wiederverbindung selbst neu | angenommen, am Code geprüft | Verbinden im Hilfsthread mit Frist, Kontraktsuche über `contract_details_stream`, Probe ohne automatische Wiederverbindung |
| 23 | Codex 6 | P1 | Ausschluss der VX-Wochenkontrakte fehlt nach der Überarbeitung | angenommen | Probe ermittelt die Unterscheidung, Filter vor dem Sortieren, Testliste mit Wochenkontrakt und VXM |
| 24 | Codex 7 | P1 | Die zweite Datenquelle (lokales Werkzeug) liefert höchstens 500 letzte Kerzen; Regel für Abweichungen fehlt | angenommen, am Code geprüft | Fenster ≤ 500 je Instrument und Größe, jede Abweichung > 1 Tick braucht eine Ursache, Dividendenbereinigung aus |
| 25 | Codex 8 | P1 | Handshake und StartApi umgehen den Mitschnitt (`connection/sync.rs:270`); Abbruch der Kontraktsuche fehlt in der Liste; `protoc` braucht die Nutzlast ohne Kennung | angenommen, am Code geprüft | Beweis 12 mit Prüfung der Startnachrichten, Abbruch Kontraktdetails, nicht leerer Mitschnitt; Beweis 1 ohne die 4 Byte |
| 26 | Codex 9 | P1 | `on_submitted_work_done` allein kann hängen; Bildtakt und Leerlauf vermischt | angenommen | Bild-für-Bild mit `device.poll`; getrennte Aufnahmen für Bildtakt und Leerlauf |
| 27 | Gemini 1 | P1 | Nach 1100 → 1102 fehlen Kerzen aus dem Ausfall, weil keepUpToDate nichts nachliefert | angenommen | Neuer Snapshot auch bei 1102 nach 1100 |
| 28 | Gemini 2 | P1 | Zustände für 10182, Farm-OK, 162 Pacing/keine Daten/abgebrochen und „live ab End“ fehlen | teilweise angenommen | Zustandstabelle und Auslöser ergänzt. Abgelehnt: nur „relevante“ Farmen auswerten, weil ein unnötiger neuer Snapshot eine Abfrage kostet und die Zuordnung der Farmnamen eine eigene Fehlerquelle wäre |
| 29 | Gemini 3, Codex 10 | P1 | Rechteckregeln: bei s = 3,75 keine Lücke; Bereich 1 ≤ s < 2 ohne Verdichtung; Mindesthöhe und Farben weggefallen; Fadenkreuz für 1 ≤ s < 2 offen | angenommen, nachgerechnet | Vier Bereiche (≥ 4, 2–4, 1–2, < 1), Mindesthöhe, Farben; Fadenkreuz über die gezeichnete Spalte |
| 30 | Gemini 4 | P1 | Zeitachse endet bei „Tag“; 1h über 3 Monate passt nicht ohne Überlappung | angenommen, nachgerechnet | Schritte bis Woche, Monat, Quartal, Jahr; Test für 1h im schmalen Fenster |
| 31 | Gemini 5 | P2 | Preis an der Maus würde 8 Stellen zeigen | angenommen | Preis an der Maus mit den Stellen der Preisachse |
| 32 | Gemini 6 | P2 | `historical_schedules` wird nirgends abgerufen | angenommen | in Probe, `kw-ib` und `kw-probe fetch --schedule` |
| 33 | Codex 11, Gemini 8 | P2 | Windows meldet horizontales Scrollen als `LineDelta(x, 0)` (`winit platform_impl/windows/event_loop.rs:1747`) | angenommen, am Code geprüft | horizontale Anteile beider Arten verschieben |
| 34 | Codex 12, Gemini 9 | P2 | Live nur für eine Größe geprüft; Taktmessung außerhalb der Handelszeit nicht möglich; 1h-Prüfung ohne drei Schlüsse | angenommen | Probe streamt jede Größe, Takt zur Handelszeit; Beweis 10 mit 1h über 2 h und einer Kerze |
| 35 | Gemini 10 | P3 | `--exchange` fehlt in den Startbefehlen | angenommen | ergänzt |

Ideen zum Umfang: keine.

## Runde 3, 2026-11-29
Prüfer: Codex, Gemini (Bestätigungsrunde; beide hatten in Runde 2 P0/P1 gemeldet)
Urteil: Codex „sound with fixes“ · Gemini „sound with fixes“
Hinweise aus dem Lauf: Gemini meldete keine Websuche; der zusätzliche MCP-Dienst in agy blieb gesperrt; 10 Rechnungen in Pyodide (Zustandssimulation, Geometrie, Kalender). Gemini bestätigte die Geometrie, Daten, Verfall und die Read-Only-Entscheidung.

| # | Prüfer | Schwere | Befund (Datei:Zeile) | Umgang | Änderung im Plan |
|---|---|---|---|---|---|
| 36 | Codex 1 | P1 | Still abgerissene LAN-Verbindung bleibt unbemerkt (Lese-Timeout gilt als Leerlauf, `transport/sync.rs:547`); Verbindungsversuch der Wiederverbindung ohne Frist (`:1354`); Schließen wartet auf den Dispatcher (`:1069`) | Nutzerentscheidung: A „Neustart statt Reparatur“ | S5.1 neu: eine Sitzung ohne automatische Wiederverbindung, Lebenszeichen alle 10 s, ein Neustart-Weg für alle Auslöser, Zusammenfassen während der Wartezeit, Sec-Def-Meldungen nur Hinweis, Schließen ohne Warten; Beweis 11 mit stillem Netzabriss |
| 37 | Codex 2 | P1 | Mehrere Meldungen eines Ausfalls lösen mehrere Reparaturen aus; Reparatur vor Bereitschaft der Farm; Sec-Def-Farm sollte bei fester conId nur Hinweis sein; `TRANSPORT_RECONNECT_CODE` (`messages/notice.rs:394`) | Nutzerentscheidung: A „Neustart statt Reparatur“ | S5.1 neu: eine Sitzung ohne automatische Wiederverbindung, Lebenszeichen alle 10 s, ein Neustart-Weg für alle Auslöser, Zusammenfassen während der Wartezeit, Sec-Def-Meldungen nur Hinweis, Schließen ohne Warten; Beweis 11 mit stillem Netzabriss |
| 38 | Gemini 1 | P1 | Farm-Erholung über 2107/2108 lässt den Chart in „veraltet“ hängen; mehrere gestörte Farmen gleichzeitig; Ablehnung Nr. 28 nachgeschärft | Nutzerentscheidung: A „Neustart statt Reparatur“ | S5.1 neu: eine Sitzung ohne automatische Wiederverbindung, Lebenszeichen alle 10 s, ein Neustart-Weg für alle Auslöser, Zusammenfassen während der Wartezeit, Sec-Def-Meldungen nur Hinweis, Schließen ohne Warten; Beweis 11 mit stillem Netzabriss |
| 39 | Gemini 2 | P1 | Ablauf der Snapshot-Frist, unerwartetes Abo-Ende und sonstige 162/502/504 ohne Folgezustand | Nutzerentscheidung: A „Neustart statt Reparatur“ | S5.1 neu: eine Sitzung ohne automatische Wiederverbindung, Lebenszeichen alle 10 s, ein Neustart-Weg für alle Auslöser, Zusammenfassen während der Wartezeit, Sec-Def-Meldungen nur Hinweis, Schließen ohne Warten; Beweis 11 mit stillem Netzabriss |
| 40 | Codex 3, Gemini 3 | P1 | Falsche Abbildung von 15m fiele durch beide Datenbeweise; SPY 1h ist gegen die zweite Quelle systematisch um 30 min versetzt (IB richtet an der vollen Stunde aus) | angenommen, nach Runde 3 eingearbeitet | Beweis 1 mit 15m-Fenstern, SPY 1h gegen TWS und auf das IB-Stundenraster zusammengefasste 15m der zweiten Quelle; Test der Kerzengröße je Startangabe |
| 41 | Codex 4 | P1 | Beweise 10/11 fallen bei korrekt arbeitendem Chart durch, wenn IB eine Kerze nachträglich ändert | angenommen, nach Runde 3 eingearbeitet | exakte Gleichheit gegen den eigenen Mitschnitt; Abweichungen zur frischen Historie mit beiden Mitschnitten belegt |
| 42 | Codex 5, Gemini 6 | P2/P3 | Ein Update ergibt keinen Takt | angenommen, nach Runde 3 eingearbeitet | 120 s nach dem ersten Update, Abstände gemeldet |
| 43 | Codex 6 | P2 | `Validation` ohne Fehlerbereich bricht in wgpu ab (`api/device.rs:896`) | angenommen, nach Runde 3 eingearbeitet | `push_error_scope` bzw. `on_uncaptured_error` vor dem ersten Bild |
| 44 | Gemini 4, 5 | P2 | Einmalabfragen ohne Frist; `Timeout` und `Occluded` zusammengelegt | angenommen, nach Runde 3 eingearbeitet | `one_shot_timeout` 30 s; `Timeout` einmal neu, `Occluded(false)` als Auslöser |
| 45 | Gemini 7 | P3 | Bench ohne feste Zielgröße | angenommen, nach Runde 3 eingearbeitet | 2880×5120 bei 2,0 und 2160×3840 bei 1,5 |

Ideen zum Umfang: keine.

Stand nach der letzten Runde: In allen drei Runden kamen in S5 (Live-Verbindung) neue Sonderfälle an derselben Stelle dazu. Vorschlag an den Nutzer: strukturelle Vereinfachung „Neustart statt Reparatur“. Der Nutzer wählte A; Nr. 36–39 sind damit aufgelöst, ohne erneute Prüfung.
