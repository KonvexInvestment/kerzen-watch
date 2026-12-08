# Plan: kerzen-watch – Meilenstein 1 „Ein Chart, der stimmt“

Datum: 2026-11-29 · Status: freigegeben am 2026-11-29 · Umsetzung noch nicht gestartet (auf Wunsch des Nutzers)

Fremde Produktnamen sind seit 2026-12-08 neutral als „zweite Datenquelle“ bezeichnet; der Inhalt ist sonst unverändert.

## Kern
- Ziel: native Rust-App für macOS und Windows mit eigener Kerzen-Engine auf wgpu. Sie zeigt echte IB-Kerzen (1m, 5m, 15m, 1h) für US-Aktien/ETFs (reguläre Handelszeit) sowie VX- und RTY-Futures (volle Handelszeit, bestimmter Kontrakt), lässt sich verschieben und zoomen, hat Achsen und Fadenkreuz und läuft live mit.
- Aufbau:
  - `kw-core` ist rein und ohne GPU oder TWS testbar: Daten, Prüfregeln, Zeitachse nach Kerzen-Index, Umrechnung, Verdichtung pro Pixelspalte, Rechtecke in physischen Pixeln, Live-Zusammenführung.
  - `kw-render` zeichnet nur Rechtecke und Text mit wgpu.
  - `kw-ib` liest TWS über `ibapi` 5.8 (sync), nur lesend. Ein eigener Worker besitzt die Verbindung und startet sie bei jeder Störung neu („Neustart statt Reparatur“).
- Zuerst kommt eine kleine Probe gegen die echte TWS (Version, Kontrakte, Historie, Live für jede Größe, LAN von Windows). Erst danach wird der Adapter gebaut.
- Beweise:
  - Kerzen zeilenweise gegen eine zweite Datenquelle, Stichproben im TWS-Chart, `protoc --decode_raw`.
  - Zeiten und Verfall gegen NYSE-, Cboe- und CME-Kalender.
  - Pixel gegen Handrechnung auf Metal und DX12 und in echten Fenstern.
  - Arbeitszeit pro Bild und Bildtakt extern gemessen.
  - Live und Neustart gegen den eigenen Mitschnitt und frische Historie.
- Scheiben: S1 Daten holen · S2 Erstes Fenster · S3 Bewegen · S4 Achsen und Fadenkreuz · S5 Live. Jede Scheibe wird auf macOS und Windows über ihren eigenen Startbefehl abgenommen.

## Vertiefte Aufgabe
Baue in Rust eine native Chart-App ohne Webview mit eigener Kerzen-Engine auf wgpu, Schritt für Schritt, und jeder Schritt läuft auf macOS und Windows.
- **Daten:** Beginne mit einer Probe gegen die echte TWS und mit echten Rohdaten für SPY/AAPL, VX und RTY; die Rohdaten bleiben lokal.
- **Kern:** Daten, Umrechnung, Kerzenform und Live-Zusammenführung bleiben ohne Grafikkarte und TWS testbar.
- **Zeit:** Die Zeitachse zählt Kerzen und kennt Sommerzeit, halbe Handelstage und Futures-Sitzungen.
- **Darstellung:** Sie liegt exakt auf physischen Pixeln bei Skalierung 1,5 und 2, verliert beim Herauszoomen keine Ausreißer und zeichnet nur bei Bedarf.
- **IB-Anbindung:** Sie liest nur, hält die Abfragegrenzen ein und nutzt eigene Client-IDs. Sie wählt den richtigen Futures-Kontrakt bis auf die Verfallsminute und startet nach jeder Störung frisch, wobei der neue Snapshot die Lücke füllt.
- **Prüfung:** Jedes Ergebnis wird von außen geprüft: zweite Datenquelle, TWS-Chart, Börsenkalender, Handrechnung, externe Bildtaktmessung.

## Vertiefung
1. Profi-Zusätze:
   - Tiefe, im Plan: Probe zuerst; reiner Kern; Index-Zeitachse; Rechtecke in physischen Pixeln; Verdichtung pro Pixelspalte; Zeichnen nur bei Bedarf; Abfragegrenzen, Fehlerklassen, ein einziger Neustart-Weg bei Störungen; nur lesend; echte Mitschnitte nur lokal.
   - Umfang, vom Nutzer entschieden: Live in M1, Futures VX und RTY, Windows sofort.
2. Rohmaterial:
   - TWS-Antworten: `IBAPI_RECORDING_DIR` für Anfragen und Antworten, `IBAPI_RAW_CAPTURE_DIR` für Bytes.
   - IB-Kontraktdetails und historische Handelszeitpläne.
   - Offizielle TWS-API-Doku, Quellcode von `ibapi` 5.8.0, `wgpu` 30 und `winit` 0.30.
   - Spezifikationen von Cboe (VX) und CME (RTY), NYSE-Kalender.
3. Methoden: `cargo test`, `proptest`, Offscreen-Rendern mit Rücklesen, `kw-probe`, Abruf der zweiten Datenquelle (lokales Werkzeug), `protoc --decode_raw`, Bench-Modus, Metal-HUD/Instruments und PresentMon, `clippy`, `fmt`.
4. Unabhängiger Beweis: siehe „Woran wir wissen, dass es stimmt“.

## Ziel und Nicht-Ziele
Ziel: Meilenstein 1 wie im Kern.

Nicht in M1:
- Tageskerzen (1D), weil Futures-Settlement und Handelsdatum eine eigene Regel brauchen
- Symbol oder Zeitebene im Fenster wechseln
- Volumen und die Klärung der IB-Volumeneinheit
- Indikatoren, lokaler Speicher, Nachladen älterer Historie
- Zeichenwerkzeuge, mehrere Charts, durchgehende Futures-Reihe
- Paketierung, CI
- Orders (nie)

Fahrplan danach, je mit eigenem Plan:
- S6 Symbol und Zeitebene im Fenster plus 1D mit Settlement-Regel; vorher entscheiden: `egui` oder eigene Bedienelemente
- S7 Volumen
- S8 Indikatoren
- S9 lokaler Speicher und Nachladen
- danach Zeichenwerkzeuge, mehrere Charts und Watchlist, durchgehende Futures-Reihe

## Entscheidungen
| Entscheidung | Wahl | Entschieden von | Warum |
|---|---|---|---|
| Umfang M1 | S1–S5 einschließlich Live | Nutzer | Chart, der beim Handeln offen bleiben kann |
| Zeichnen | von Anfang an wgpu | Nutzer | kein doppelter Zeichenteil |
| Instrumente | US-Aktien/ETFs (reguläre Zeit), VX, RTY | Nutzer | |
| Futures-Kontrakt | bestimmter Kontrakt, Standard nächster nicht abgelaufener Monatsverfall, Monat wählbar | Nutzer | Historie und Live aus einer Quelle |
| Futures-Handelszeit | volle Handelszeit | Nutzer | Nachtbewegung zählt |
| Plattformen | macOS und Windows ab S1; Windows-Abnahme über die Claude-Sitzung auf dem Windows-PC | Nutzer | |
| Code-Transport | öffentliches GitHub-Repo, keine Tests bei GitHub | Nutzer | |
| Prüfer des Plans | Codex und Gemini | Nutzer | zwei Modellfamilien |
| TWS „Read-Only API“ an der Live-TWS (7496) | gesetzt, bevor die Probe läuft | Nutzer | Schutz vor Live-Orders über die Schnittstelle, auch aus dem LAN |
| Kerzengrößen M1 | 1m, 5m, 15m, 1h; 1D erst S6 | Annahme (nach Prüfung) | Settlement und Handelsdatum bei 1D-Futures |
| Zeitachse | Kerzen-Index statt Uhrzeit | Annahme | keine Lücken für Nacht und Wochenende |
| Zeitzonen | `jiff` 1.x mit mitgelieferter tz-Datenbank auf beiden Systemen; IB-Namen wie `US/Eastern` über deren Aliase | Annahme (nach Prüfung) | Windows hat keine IANA-Datenbank |
| Geometrie | CPU rechnet Rechtecke mit ganzzahligen Kanten in physischen Pixeln, GPU zeichnet Instanzen | Annahme | exakt ohne GPU testbar; erzeugte Geometrie ≤ eine Kerze pro Pixelspalte |
| Neuzeichnen | nur bei Eingabe, Größenänderung, Skalierungswechsel, Invalidierung durch das System, Wiederherstellung der Oberfläche oder neuen Daten | Annahme | Leerlauf ohne Last |
| IB-Modus | `ibapi` mit Feature `sync`, ohne automatische Wiederverbindung. Ein eigener Worker liest mit Fristen und startet die Sitzung bei jeder Störung neu, mit Lebenszeichen alle 10 s | Nutzer (Vereinfachung nach Runde 3) | ein einziger, vollständig testbarer Weg; stiller Netzabriss wird erkannt; Status zeigt nie fälschlich „live“ |
| Live-Quelle | ein `stream()` (keepUpToDate) je Sitzung; der Snapshot nach einem Neustart füllt die Lücke | Annahme (nach Prüfung) | Snapshot und Updates aus einer Quelle |
| Anzeigezeit | Börsenzeitzone aus Kontraktdetails | Annahme | Zeiten so, wie die Börse sie nennt |
| Verbindung | Mac-TWS live, Port 7496; Client-ID 81 am Mac, 82 unter Windows; Host, Port und ID per Startangabe | Annahme (nach Prüfung) | 71 und 7100–7199 sind belegt; zwei Rechner gleichzeitig ohne Konflikt |
| Schrift | mitgelieferte OFL-Schrift mit gleich breiten Ziffern | Annahme | gleiches Bild auf beiden Systemen |
| Toolchain | `rust-toolchain.toml` fest auf 1.98.1, Edition 2024 | Annahme | auf beiden Rechnern installiert |
| Marktdaten im Repo | nie; Mitschnitte enthalten die Kontonummer aus `ManagedAccounts` und bleiben auf dem Rechner, der sie erzeugt hat | Annahme | öffentliches Repo |
| Freigaben nach außen | Repo-Anlage, jeder Push und die Installation von `protoc` erst nach Freigabe des Nutzers | Annahme (nach Prüfung) | globale Regel: Freigaben je Sitzung |

## Annahmen
- „GH repo machen wir öffentlich“ heißt: Das öffentliche Repo ist der Transport zum Windows-PC.
- Die TWS auf dem Mac hat Serverversion ≥ 213, das verlangt `ibapi` 5.8. Die Probe prüft das; ist sie älter, ist ein TWS-Update nötig (Blocker bis zur Entscheidung).
- Das IB-Konto hat Berechtigungen für US-Aktien, CFE und CME. Die Probe prüft das; fehlt eine, meldet die App „keine Berechtigung“.
- Vor der Probe setzt der Nutzer in der Mac-Live-TWS „Read-Only API“. Für Windows stellt er dort „Allow connections from localhost only“ ab und trägt `<Windows-IP>` als vertrauenswürdige Adresse ein.
- Feste Historienlänge je Kerzengröße: 1m 2 Tage, 5m 10 Tage, 15m 20 Tage, 1h 3 Monate. `kw-probe` erlaubt für Prüfungen `--end` und `--duration`.

## Ist-Zustand
- **Projekt:** Öffentliches Git-Repo mit leerem Startcommit `9244732`. Darauf folgen Plan, Prüfprotokoll, README, Lizenz und `.gitignore`. Private Angaben zur Umgebung (LAN-Adressen, IDs anderer Programme, Hardware) liegen lokal in `lokal/umgebung.md`, das in der `.gitignore` steht.
- **Mac:**
  - Apple Silicon, arm64.
  - `rustc` 1.95.0 aktiv, 1.98.1 installiert.
  - Mehrere Bildschirme, darunter hochkant, alle mit Skalierung 2.
  - `protoc` fehlt.
- **Windows-PC** (Meldung der Windows-Sitzung, 2026-11-29):
  - Windows 11, x64.
  - Zwei Grafikkarten (dediziert, daran der Bildschirm, und integriert).
  - Bildschirm: 4K hochkant, 150 %.
  - `rustc` 1.96.0 aktiv, 1.98.1 installiert; Visual Studio Build Tools mit C++; git.
  - TWS installiert, läuft nicht.
- **Bibliotheken:** `ibapi` 5.8.0 (MIT, sync über crossbeam), `wgpu` 30.0.2, `winit` 0.30.13, `glyphon` 0.12.0 auf wgpu 30, `jiff` 1.0.3.
- **`ibapi` 5.8.0:**
  - Verbindung:
    - Serverversion ≥ 213 ist Pflicht (`connection/common.rs:379`).
    - Der TCP-Aufbau läuft ohne eigene Frist (`transport/sync.rs:1313`).
    - Handshake und StartApi umgehen den Mitschnitt (`connection/sync.rs:270`).
    - Die Kontonummer kommt beim Verbinden über `ManagedAccounts` (`connection/common.rs:274`).
    - Die Kennung 326 wird zum Fehler `ClientIdInUse` (`connection/common.rs:278`).
  - Wiederverbindung und Abos:
    - Der Transport verbindet sich selbst neu, mit Fibonacci-Wartezeit und standardmäßig 20 Versuchen (`transport/sync.rs:554`, `transport/common.rs:135`); `max_reconnect_attempts` und `reconnect_forever` stehen im Builder (`client/builders/client_builder.rs:222`, `:236`); kerzen-watch schaltet die Wiederverbindung ab.
    - Die Hilfe zum Neu-Abonnieren wartet in `next()` auf die Wiederverbindung (`subscriptions/resubscribe.rs:135`).
    - Abos und globale Meldungen lassen sich mit Frist lesen (`subscriptions/sync.rs:401`, `:424`; `subscriptions/notice_stream.rs:62`, `:77`).
    - Der Verbindungszustand ist abfragbar (`client/sync.rs:261`); `server_time()` fragt die Serverzeit ab (`accounts/sync.rs:33`).
    - Globale Meldungen 1100/1101/1102 und 2104–2108 kommen über einen eigenen Strom (`client/sync.rs:397`).
  - Daten:
    - Fehlende OHLC-Felder werden zu 0 (`market_data/historical/common/decoders.rs:121–131`).
    - `stream()` liefert `Historical` → `End` → `Update`, das Update kommt etwa alle 4–6 s (`market_data/historical/mod.rs:450–470`).
    - Wer ein Kontraktdetail-Abo vor dem Ende verwirft, schickt ab Server 215 einen Abbruch (`contracts/sync.rs:44`).
    - `last_trade_time` bleibt bei Kontraktdetails leer (`contracts/common/decoders.rs:243`).
  - Mitschnitt: `IBAPI_RECORDING_DIR` schreibt Anfragen und Antworten; Protobuf-Frames beginnen mit 4 Byte Nachrichtenkennung (`transport/recorder.rs:1–7`, `:90`).
- **`wgpu` 30:** `get_current_texture()` liefert `Success`, `Suboptimal`, `Timeout`, `Occluded`, `Outdated`, `Lost` oder `Validation` (`api/surface_texture.rs:48`).
- **`winit` 0.30.13:** `PinchGesture` gibt es nur unter macOS und iOS (`event.rs:280–286`). Horizontales Mausrad meldet Windows als `LineDelta(x, 0)` (`platform_impl/windows/event_loop.rs:1747`).
- **Zweite Datenquelle** (lokales Werkzeug): liefert höchstens die letzten 500 geladenen Kerzen.
- **Client-IDs:** Andere eigene Programme an derselben TWS nutzen feste IDs (Liste in `lokal/umgebung.md`). 81 und 82 sind frei.
- **TWS:** läuft derzeit weder auf dem Mac noch unter Windows.
- **Extern:**
  - NYSE schließt am 27.11.2026 um 13:00 ET.
  - IB-Grenzen für historische Daten sind hart nur für Kerzen bis 30 s.

## Schritte

### S1 Daten holen (Kommandozeile, kein Fenster)
1. **Gerüst**
   - Das öffentliche GitHub-Repo kommt nach Freigabe.
   - Workspace mit `crates/kw-core`, `crates/kw-ib` und `crates/check-public`; `rust-toolchain.toml`.
   - `.gitignore` für `target/`, `captures/`, `recordings/`, `fixtures/real/`, `reports/`, `.ki-lab-rohdaten/` und `lokal/` (lokale Angaben und Konfiguration).
   - Projekt-`CLAUDE.md` mit den Invarianten.
   - `check-public` als Rust-Programm, also auf beiden Systemen lauffähig:
     - prüft den Stand und jeden Commit, der noch nicht auf GitHub liegt, beim ersten Push die ganze Historie;
     - prüft auf Pfade unter den ignorierten Ordnern, `*.bin`, `*.msg` und Kontonummer-Muster `\bD?[UFI]\d{7,8}\b`;
     - hat eigene Tests mit künstlichen Treffern.
   - Fertig: `cargo build`, `clippy -D warnings`, `fmt --check` und `check-public` sind auf Mac und Windows grün.
2. **Probe gegen die echte TWS**
   - Aufruf: `kw-probe check --host --port --client-id [--record]`.
   - Meldet die ausgehandelte Serverversion.
   - Listet alle Kandidaten für VIX/FUT/CFE und RTY/FUT/CME mit Handelsklasse, lokalem Symbol, Multiplikator, `contract_month` und letztem Handelstag. Daraus ergibt sich, woran IB die monatlichen VX-Kontrakte von Wochen- und Mini-Kontrakten unterscheidet.
   - Löst SPY und AAPL auf.
   - Holt je eine Historie pro Kerzengröße und den Handelszeitplan (`historical_schedules`) für die Prüftage.
   - Führt für jede Größe `stream()` bis `Historical`, `End` und mindestens einem `Update` aus. Zur Messung des Takts läuft er nach dem ersten `Update` 120 s weiter und meldet die Abstände zwischen den Updates. Außerhalb der Handelszeit prüft er nur bis `End`; Update und Takt folgen dann zur Handelszeit.
   - Meldet Berechtigungsfehler und die Kennungen aller aufgezeichneten Anfragen.
   - Bericht nach `reports/`, Mitschnitt nach `recordings/`.
   - Voraussetzung: „Read-Only API“ ist an der Live-TWS gesetzt.
   - Fertig: läuft auf dem Mac (localhost, ID 81) und unter Windows (LAN, ID 82), während die anderen eigenen IB-Programme laufen. Version, Berechtigungen, VX-Unterscheidung und Takt sind bekannt.
3. **`kw-core`-Datentypen und Prüfregeln**
   - `Bar`: UTC-Sekunden, OHLC als `f64`.
   - `Series`: Kerzengröße, Zeiten streng steigend.
   - `Instrument`: conId, Symbol, lokales Symbol, Börse, Handelsklasse, Multiplikator, minTick, Zeitzone, letzter Handelstag.
   - Prüfregeln: alle Preise endlich und > 0; `low ≤ open, close ≤ high` als Einzelvergleiche (sicher gegen NaN).
   - Gemeinsames JSON-Schema mit Versionsnummer für Testdateien.
   - Fertig: Unit-Tests mit NaN, ±∞, 0 und vertauschtem Hoch/Tief.
4. **Kontraktauflösung**
   - Abbildung:
     - `VX` → `symbol=VIX, FUT, CFE, USD`, Handelsklasse `VX`, Multiplikator 1000, zusätzlich mit der Monats-Unterscheidung aus der Probe
     - `RTY` → `FUT, CME, USD`, Handelsklasse `RTY`, Multiplikator 50
     - Aktie → `STK, SMART, USD`; mehrdeutige Treffer werden mit Liste abgewiesen, `--exchange` wählt die Primärbörse
   - Die Filter wirken vor dem Sortieren und vor `--month YYYY-MM`, das mit `contract_month` verglichen wird.
   - Abgelaufen ist ein Kontrakt ab dem letzten Handelstag plus Schlusszeit in Börsenzeit. Die Schlusszeit steht in einer eigenen Tabelle mit Quelle: VX laut Cboe, RTY laut CME, eingetragen in S1.
   - Die conId bleibt für die ganze Sitzung fest, auch über Verfall und Wiederverbindung hinweg.
   - Fertig: Unit-Tests auf selbst gebauten Kontraktlisten im Repo (mit einem näheren Wochenkontrakt und VXM, ohne Preise und Konten), mit eingesetzter Uhr auf beiden Seiten der Schlusszeit.
5. **Historie und Abfragen**
   - Anfrage TRADES; `useRTH=1` für Aktien, `0` für Futures.
   - Abbildung auf `kw-core`; Kerzen, die die Prüfregeln verletzen, werden abgewiesen und gezählt. Handelszeitplan über `historical_schedules`.
   - Bremse: mindestens 2 s zwischen Abfragen und keine identische Abfrage binnen 15 s. Sie gilt für jede Abfrage, die `kw-ib` selbst schickt.
   - `kw-probe` verbindet ohne automatische Wiederverbindung (`max_reconnect_attempts(0)`), damit `fetch()` nichts unbemerkt neu sendet.
   - Fristen:
     - Verbinden: Versuch in einem Hilfsthread, nach 10 s Abbruch mit Status, eine späte Verbindung wird getrennt.
     - Kontraktsuche: per `contract_details_stream` mit 10 s; Verwerfen schickt den Abbruch.
     - Snapshot bis `End`: 30 s.
     - Einmalabfragen (`fetch()`, `historical_schedules`): 30 s über `one_shot_timeout` (`client/builders/client_builder.rs:288`).
   - Fehlerklassen nach der offiziellen IB-Codeliste, mit Quelle im Code:

     | Klasse | Kennungen |
     |---|---|
     | Info | 2104, 2106, 2107, 2108, 2158 |
     | Warnung „Farm gestört“ | 2103, 2105, 2157 |
     | Verbindung | 502, 504, 1100, 1101, 1102, 10182 |
     | Andere Sitzung aktiv | 10197 |
     | Berechtigung | 354; 162 mit Berechtigungstext |
     | Pacing | 162 mit Pacing-Text |
     | Keine Daten | 162 mit Text „keine Daten“ |
     | Abgebrochen | 162 mit Text „abgebrochen“ |
     | Kontrakt | 200, 321 |
     | Client-ID belegt | `ClientIdInUse` |
   - Fertig: Unit-Tests für jede Klasse, für alle Unterfälle von 162 und für die Bremse mit eingesetzter Uhr; Test, dass jede Größe der Kommandozeile die richtige IB-Kerzengröße ergibt (1m → 1 min, 5m → 5 mins, 15m → 15 mins, 1h → 1 hour); immer laufender Abbildungstest mit künstlichen `ibapi`-Kerzen, darunter fehlende Felder als 0 und eine leere Antwort.
6. **`kw-probe fetch`**
   - Aufruf: `kw-probe fetch SYMBOL BARSIZE [--month] [--exchange] [--end] [--duration] [--schedule] [--host --port --client-id]`.
   - Schreibt `fixtures/real/<lokales-symbol>_<größe>_<ende>.json` nach dem Schema aus Schritt 3; mit `--schedule` zusätzlich den Handelszeitplan.
   - Gibt keine Kontonummer aus und loggt sie nicht.
7. **Datenabnahme:** Beweise 1, 3, 4 und 12.

Nach S1 gibt es echte Kerzen aller Instrumente als lokale Dateien auf beiden Rechnern, noch keine Grafik. Startbefehle: `kw-probe check`, `kw-probe fetch`.

### S2 Erstes Fenster, erste Kerzen
1. **`kw-core`-Ansicht**
   - `Viewport`: sichtbarer Index-Bereich, Preisbereich, Plotfläche in physischen Pixeln, Skalierungsfaktor. Umrechnung Index↔x und Preis↔y.
   - Rechteckregeln mit ganzzahligen Kanten, `s` = physische Pixel je Kerze:
     - `s ≥ 4`: Körper hat die größte ungerade Breite ≤ 0,8·s, Docht 1 px genau mittig, Lücke ≥ 1 px.
     - `2 ≤ s < 4`: Körper 1 px, Lücke ≥ 1 px.
     - `1 ≤ s < 2`: Körper 1 px, Lücke 0–1 px, höchstens eine Kerze pro Spalte.
     - `s < 1`: Körper 1 px, keine Lücke. Pro Pixelspalte wird zusammengefasst: erstes Open, letztes Close, größtes High, kleinstes Low.
   - Körperhöhe mindestens 1 px; eigene Farben für steigend, fallend und gleich.
   - Startansicht: die letzten N Kerzen.
   - Sonderfälle: 0 Kerzen zeigen eine leere Fläche mit Hinweis; 1 Kerze steht mittig; Preisspanne mindestens 4·minTick.
   - Fertig: Tests mit von Hand gerechneten Rechtecken (Rechenweg im Kommentar) bei Skalierung 1, 1,5 und 2, für jeden Bereich von `s` samt Grenzen (s = 1, 2, 3,75, 4) und für 0, 1 und flache Kerzen.
2. **`kw-render`**
   - Adapter mit `PowerPreference::HighPerformance`, passend zur Oberfläche; Adapter und Backend werden geloggt.
   - Instanz-Pipeline für Rechtecke, sRGB, Vsync.
   - Offscreen-Ziel mit Rücklesen.
   - Fertig: GPU-Pixeltest gegen Pixelmasken aus den Handrechnungen auf Metal und DX12.
3. **App `crates/kerzen-watch`, Lebenszyklus nach winit 0.30 und wgpu 30**
   - Fenster und Oberfläche entstehen bei `Resumed`; danach wird das erste Bild angefordert.
   - Gezeichnet wird bei `RedrawRequested`, auch nach Invalidierung durch das System.
   - Größe 0×0 wird übersprungen.
   - Umgang mit `get_current_texture()`:

     | Ergebnis | Reaktion |
     |---|---|
     | `Success` | zeichnen |
     | `Suboptimal` | zeichnen, danach neu konfigurieren |
     | `Timeout` | Bild auslassen, genau einmal neu anfordern, keine Schleife |
     | `Occluded` | Bild auslassen; `WindowEvent::Occluded(false)` oder das nächste Ereignis fordert neu an |
     | `Outdated` | neu konfigurieren, einmal neu anfordern |
     | `Lost` | Oberfläche neu erzeugen und konfigurieren |
     | `Validation` | loggen, auslassen; dafür ist vor dem ersten Bild ein Fehlerbereich (`push_error_scope`) bzw. `on_uncaptured_error` gesetzt, sonst würde wgpu abbrechen (`api/device.rs:896`) |
     | Gerät verloren (Callback) | klare Meldung und Ende |

     Nach jeder Wiederherstellung wird ein Bild angefordert.
   - Fertig: Beweise 5 und 6; Minimieren und Wiederherstellen, Größenänderung und Skalierungswechsel (Mac zwischen Bildschirmen, Windows 150 %) ohne leeres Bild und ohne Absturz.

Startbefehl: `kerzen-watch --file fixtures/real/<datei>.json`.

### S3 Bewegen
1. **Eingabe als reine Funktion in `kw-core`**
   - Horizontale Anteile von `LineDelta` und `PixelDelta` verschieben; Ziehen verschiebt ebenfalls.
   - Vertikale Anteile von `LineDelta` und `PixelDelta` zoomen, ebenso `PinchGesture` (macOS) und Strg + Mausrad (Windows, so kommt Pinch vom Touchpad an).
   - Der Zoomanker ist der Kerzen-Index unter der Maus. Die Preisachse passt sich danach den sichtbaren Kerzen an.
   - Verschieben ist nur bis zu einem Rand hinter der ersten und letzten Kerze möglich.
   - Fertig: `proptest` für Anker, Hin- und Rückrechnung und Grenzen; Tests der Eingabefunktion mit Ereignisfolgen beider Plattformen bei Skalierung 1,5 und 2.
2. **Verdichtung:** wie in S2. Fertig: Beweis 8.
3. **Messung**
   - Bench-Modus `--bench` in Release: 100 000 künstliche Kerzen, skriptgesteuertes Verschieben und Zoomen, offscreen und ohne Vsync, Zielgröße wie die echten Bildschirme: 2880×5120 bei 2,0 (Mac) und 2160×3840 bei 1,5 (Windows).
   - Gemessen wird Bild für Bild: CPU vom Bildanfang bis zum Absenden, dann `device.poll` mit Warten bis zum Abschluss.
   - Bildtakt im Normalbetrieb: eigene Aufnahme mit dauerndem Verschieben im echten Fenster mit Vsync, Metal-HUD/Instruments und PresentMon.
   - Leerlauf: getrennte Aufnahme über 10 s.
   - Fertig: Beweis 7. Er läuft nach S4 und S5 erneut.

### S4 Achsen und Fadenkreuz
1. **Text:** `glyphon` mit mitgelieferter Schrift auf derselben Oberfläche.
2. **Preisachse**
   - Schritte {1, 2, 5}·10^k, nur ganzzahlige Vielfache von minTick.
   - Nachkommastellen = max(Stellen von minTick, Stellen des Schritts).
   - Abstand und Anzahl folgen aus der gemessenen Texthöhe.
3. **Zeitachse**
   - Börsenzeit über `jiff`.
   - Schritte 1, 5, 15, 30 min, 1, 2, 4 h, 1, 2 Tage, Woche, Monat, Quartal, Jahr.
   - Wechsel der nächstgrößeren Einheit betont; Abstand aus der gemessenen Textbreite, keine Überlappung.
4. **Fadenkreuz**
   - Getroffen wird die gezeichnete Spalte. Mit einer Kerze zeigt es deren Zeit, mit mehreren den Zeitraum von bis und die zusammengefassten O H L C.
   - Stellen für O H L C = max(Stellen von minTick, tatsächliche Stellen der Werte, höchstens 8).
   - Der Preis an der Maus hat die Stellen der Preisachse.
5. Fertig: `proptest` der Achsen (Werte im Bereich, Vielfache von minTick, keine Überlappung nach Textmaßen) für dichte, schmale und flache Charts bei 1,5 und 2, auch für 1h über 3 Monate in einem schmalen Fenster; Beweis 9.

Startbefehl: wie S2.

### S5 Live
1. **Sitzung und Worker in `kw-ib`, ein eigener Thread je Chart (Neustart statt Reparatur)**
   - Eine Sitzung besteht aus einem `ibapi`-Client ohne automatische Wiederverbindung (`max_reconnect_attempts(0)`) und einem `stream()` für die feste conId.
   - Ablauf: verbinden (Hilfsthread, Frist 10 s) → `stream()` → Snapshot bis `End` (Frist 30 s) → live.
   - Die Schleife liest mit Fristen:
     - das Abo per `next_timeout` (250 ms)
     - globale Meldungen per `try_next`
     - Befehle aus dem Fenster über einen Kanal
   - Lebenszeichen: alle 10 s `server_time()` (`accounts/sync.rs:33`) mit Frist 5 s.
   - Jeder dieser Auslöser führt zum selben Neustart:
     - Socket weg oder Lebenszeichen ausgeblieben
     - Abo endet ohne eigenen Abbruch
     - Fehler auf dem Abo: 162 außer „abgebrochen“ und „keine Daten“, 502, 504, 10182
     - Snapshot-Frist abgelaufen
     - 1101, oder 1102 nach einem 1100
     - Farm meldet sich zurück (2104, 2106, 2107, 2108) nach einer gestörten Farm
   - Neustart:
     - Sitzung beenden: Trennen in einem abgelösten Thread, ohne darauf zu warten.
     - Warten 2 s, dann 5, 15 und 30 s; mindestens 15 s seit der letzten identischen Abfrage.
     - Neue Sitzung.
     - Auslöser während der Wartezeit fließen in diesen einen Neustart ein.
   - Nur Hinweis, kein Neustart:
     - 2157/2158 (Sec-Def-Farm), weil die conId feststeht
     - 2103/2105 setzen „veraltet“, bis die Farm zurückkommt
   - Kein automatischer Neustart: keine Berechtigung, Kontrakt unbekannt, Client-ID belegt (der Nutzer muss handeln). Bei 10197 (andere Sitzung aktiv) gibt es einen neuen Versuch alle 60 s.
   - Ereignisse gehen über `EventLoopProxy` ans Fenster; eine Sitzungsnummer verwirft Ereignisse alter Sitzungen.
   - Schließen: Abo abbrechen und im abgelösten Thread trennen; das Programm wartet nicht darauf.
2. **Zusammenführung in `kw-core`**
   - Der Snapshot jeder Sitzung wird geprüft und ersetzt den überlappenden Bereich nach Zeitstempel. So füllt der erste Snapshot nach einem Neustart die Lücke.
   - Ein Update ersetzt die Kerze mit gleicher Zeit oder fügt sie sortiert ein.
   - Reicht ein Ausfall über den Anfang des Snapshots hinaus, wird die Lücke markiert.
   - Steht die Ansicht am rechten Rand, folgt sie neuen Kerzen; sonst bleibt sie stehen.
   - Fertig: Unit-Tests mit Abbruch, fehlender Kerze, korrigierter Überlappung, doppeltem Zeitstempel, Ereignis aus alter Sitzung, Ansicht am Rand und verschoben.
3. **Zustände**

   | Zustand | Wann |
   |---|---|
   | lädt | bis zum ersten `End` einer Sitzung |
   | live | ab `End`, auch wenn der Markt ruhig ist |
   | veraltet | nach 1100 oder einer gestörten Farm, bis zur Erholung |
   | getrennt, neuer Versuch in N s | zwischen zwei Sitzungen |
   | keine Daten | 162 mit „keine Daten“, mit Leerhinweis aus S2.1 |
   | keine Berechtigung | Berechtigungsfehler |
   | andere Sitzung aktiv | 10197 |
   | Kontrakt unbekannt | Kontraktfehler |
   | Client-ID belegt | `ClientIdInUse` |

   162 „abgebrochen“ nach eigenem Abbruch wird ignoriert.

   Fertig: Beweise 10 und 11. Unit-Tests der Übergänge mit Ereignisfolgen:
   - jeder Auslöser einzeln
   - mehrere Auslöser eines Ausfalls ergeben genau einen Neustart
   - Ereignis aus alter Sitzung wird verworfen
   - Schließen während eines hängenden Verbindungsversuchs

Startbefehl: `kerzen-watch SYMBOL BARSIZE [--month] [--exchange] [--host --port --client-id]`. Unter Windows mit `--host <Mac-IP> --client-id 82`.

**Abnahme je Scheibe:**
- `check-public` läuft, dann wird nach Freigabe gepusht.
- Die Windows-Sitzung holt den Stand und führt `fmt`, `clippy`, `cargo test` und `check-public` aus. Sie startet den Befehl der Scheibe und meldet Ausgabe und Screenshot.
- Der Nutzer sieht sich das Bild an.

## Projektregeln, die berührt werden
- Globale `CLAUDE.md`:
  - Entscheidungen laufen in zwei Schritten.
  - Freigaben gelten je Sitzung, also holt die Windows-Sitzung ihre eigenen ein.
  - Repo-Anlage, Push und Installationen nur nach Freigabe.
- Neue Projekt-`CLAUDE.md` (S1):
  - IB nur lesend.
  - Keine Marktdaten, Mitschnitte oder Kontonummern im Repo; `check-public` vor jedem Push.
  - Kern ohne GPU und TWS.
  - Client-IDs 81 und 82.
  - Commits nur auf Wunsch, mit Attribution.

## Tests und Prüfungen
- **`kw-core`:** Prüfregeln (NaN, ±∞, 0), Schema, Umrechnung, Zoomanker, Eingabefunktion beider Plattformen, Rechteckregeln mit Grenzen, Verdichtung pro Spalte, Achsen, Live-Zusammenführung. Unit-Tests und `proptest`, alle ohne lokale Dateien lauffähig.
- **`kw-ib`:**
  - Fehlerklassen und die Unterfälle von 162.
  - Bremse und Fristen mit eingesetzter Uhr.
  - Kontraktauswahl auf selbst gebauten Listen mit eingesetzter Uhr.
  - Abbildung künstlicher `ibapi`-Kerzen.
  - Zustandsübergänge des Workers mit Ereignisfolgen.
  - Nur-Lesen-Quelltexttest: kein `ibapi::orders`, kein `place_order`, `submit_order`, `cancel_order`, `global_cancel`, `exercise_options` und kein `order(`.
  - Abbildung echter Dateien, nur lokal und mit Hinweis übersprungen, wenn die Datei fehlt.
- **`kw-render`:** Offscreen-Pixelmasken auf Metal und DX12.
- **`check-public`:** eigene Tests mit künstlichen Treffern im Stand und in noch nicht gepushten Commits.
- **Je Scheibe auf Mac und Windows:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

## Woran wir wissen, dass es stimmt
| # | Ergebnis | Unabhängiger Beweis | Quelle | Bestanden, wenn | Wann |
|---|---|---|---|---|---|
| 1 | Kerzenwerte | Zeilenweiser Abgleich mit einer zweiten Datenquelle; Stichproben im TWS-Chart; `protoc --decode_raw` auf den Mitschnitt (Nutzlast ohne die 4 Byte Kennung) | Zweite Datenquelle (lokales Werkzeug), je Fenster die letzten ≤ 500 abgeschlossenen Kerzen. Fenster: SPY 5m und 15m, VXZ6 1m, 5m und 15m, RTYZ6 1m, 5m und 15m. SPY 1h wird nicht 1:1 verglichen, weil IB Stunden an der vollen Uhrzeit ausrichtet (erste Kerze 09:30–10:00) und die zweite Quelle am Sitzungsbeginn; SPY 1h wird gegen den TWS-Chart und gegen 15m der zweiten Quelle, auf das IB-Stundenraster zusammengefasst, geprüft. Sitzung regulär bei Aktien, voll bei Futures; Dividendenbereinigung aus, „Settlement als Close“ aus; die Einstellungen werden festgehalten | Jedes Fenster ist auf beiden Seiten vollständig belegt; jede fehlende oder zusätzliche Zeile ist aufgelistet und erklärt. Jede Abweichung > 1 Tick in O H L C braucht eine benannte Ursache (z. B. Filterung bei IB), sonst durchgefallen; ein systematisches Muster heißt durchgefallen. Drei Kerzen je Instrument im TWS-Chart (erste und letzte einer Sitzung, eine zufällige) stimmen exakt. Ein Frame je Instrument stimmt Feld für Feld mit `protoc` | S1 |
| 3 | Sitzungen und Zeit | Börsenkalender und IB-Handelszeitplan für dieselben Tage | NYSE, Cboe, CME, `historical_schedules` aus `kw-probe fetch --schedule` | SPY 5m: 30.10. erste Kerze 13:30 UTC, 2.11. 14:30 UTC, je 78 Kerzen; 27.11. 42 Kerzen, letzte 12:55 ET. VXZ6 und RTYZ6 5m: Sonntagsöffnung, Tagespause und Frühschluss am 27.11. so, wie Cboe und CME sie angeben | S1 |
| 4 | Kontraktwahl | Spezifikationen | Cboe VX, CME RTY | Mit eingesetzter Uhr: Standard-VX = VXZ6 bis zur Schlusszeit am 16.12.2026, danach VXF7, nie ein Wochen- oder Mini-Kontrakt; Standard-RTY = RTYZ6 bis zur Schlusszeit am 18.12.2026, danach RTYH7. Live: IB meldet für VXZ6 und RTYZ6 den 16.12. und den 18.12. als letzten Handelstag | S1 |
| 5 | Geometrie | Handrechnung, GPU-Rücklesen | Testvektoren mit Rechenweg | Pixelmasken exakt bei Skalierung 1, 1,5 und 2 auf Metal und DX12 | S2 |
| 6 | Bild im echten Fenster | Bildschirmaufnahme in physischen Pixeln; TWS-Chart daneben | Mac (2,0), Windows (1,5 hochkant) | Docht genau 1 px breit, Kanten ohne Zwischenfarben; gleiche Form wie im TWS-Chart für SPY, VXZ6 und RTYZ6 im selben Zeitraum | S2, S4 |
| 7 | Tempo | Bench-Modus mit Bild-für-Bild-Messung; Metal-HUD/Instruments und PresentMon | 100 000 künstliche Kerzen | p99 der Arbeitszeit ≤ 6,9 ms auf Mac und Windows. Bei dauerndem Verschieben mit Vsync ≤ 1 % verpasste Bilder bei der Bildwiederholrate des Bildschirms. In 10 s Leerlauf 0 Bilder laut externer Messung | S3, erneut nach S4 und S5 |
| 8 | Keine verlorenen Ausreißer | Direkte Reduktion der Eingabekerzen je Spalte | `proptest` | Für jede Spalte sind O H L C gleich der Reduktion ihrer sichtbaren Kerzen; mit verschobener Ansicht, abgeschnittenen Rändern und Übergängen bei s ≈ 1, 2, 4 | S3 |
| 9 | Achsen und Fadenkreuz | Rohwerte, TWS-Fadenkreuz | Testdatei, TWS | Anzeige = Rohwert mit den Stellen aus S4; Zeit = TWS nach Zeitzonen-Umrechnung | S4 |
| 10 | Live | Frische Historie, TWS-Chart | TWS | Nach 30 min Lauf zu Handelszeiten (1m, 5m, 15m; 1h über 2 h) ist die Reihe im Chart exakt gleich der Reihe, die sich aus den mitgeschnittenen Nachrichten dieses Laufs ergibt. Gegen eine anschließend frisch geholte Historie wird jede abweichende Kerze aufgelistet und mit beiden Mitschnitten belegt; eine Abweichung, die nicht von IB stammt, heißt durchgefallen. Drei Kerzen bei 1m und 5m sowie eine bei 1h stimmen ≤ 10 s nach Schluss mit dem TWS-Chart überein | S5 |
| 11 | Neustart nach Störung | TWS beenden und neu starten; Netzwerkadapter des Windows-PCs aus- und einschalten; Abspielen von Ereignisfolgen | TWS, Windows-PC, Ereignisfolgen | TWS beendet: „getrennt“ ≤ 5 s, ≤ 60 s nach TWS-Start wieder „live“. Stiller Netzabriss: „getrennt“ ≤ 15 s, ≤ 60 s nach Wiedereinschalten „live“. Mehrere Auslöser eines Ausfalls ergeben genau einen Neustart. Danach gilt die Regel aus Beweis 10. Schließen während eines hängenden Verbindungsversuchs schließt das Fenster sofort | S5 |
| 12 | Nur lesend, nichts Privates öffentlich | TWS-Einstellung „Read-Only API“; Mitschnitt der Anfragen; Prüfung der Startnachrichten; `check-public` | `IBAPI_RECORDING_DIR`, Quelle `connection/sync.rs:270` | Der Mitschnitt ist nicht leer, und alle aufgezeichneten Kennungen gehören zur Liste: Kontraktdetails, Abbruch Kontraktdetails (ab Server 215), Historie (auch Handelszeitplan), Abbruch Historie, Serverzeit (Lebenszeichen). Handshake und StartApi entsprechen der festgelegten `ibapi`-Version. `check-public` ist vor jedem Push grün | S1, S5 |

(Der frühere Beweis 2 zur Volumeneinheit ist nach S7 verschoben.)

## Risiken
- **TWS-Version:** Liegt die Serverversion unter 213, braucht es ein TWS-Update oder eine ältere `ibapi`-Version.
- **Live-Abo:** keepUpToDate belegt eventuell ein Live-Abo. Gemessen wird in der Probe, während die anderen eigenen IB-Programme laufen.
- **Zweite Datenquelle:** Für VX- oder RTY-Monatskontrakte gibt es dort vielleicht keine Daten. Dann zählen für die Futures nur der TWS-Chart und `protoc`.
- **Rollwoche:** Ab etwa 10.12. ist RTYZ6 weniger liquide; `--month 2027-03` wählt RTYH7.
- **Windows-Sitzung offline:** Dann wartet die Abnahme, oder der Nutzer führt die Befehle selbst aus.
- **Schärfe bei 1,5:** `glyphon` könnte unscharf rendern; Beweis 6 deckt das ab.

## Blocker und Restrisiken nach Prüfung
Blocker: keine. Die offenen P1-Befunde aus Runde 3 zur Live-Verbindung (Prüfprotokoll Nr. 36–39) sind durch die Nutzerentscheidung „Neustart statt Reparatur“ aufgelöst.

Restrisiken: Nach Runde 3 eingearbeitet, ohne erneute Prüfung (drei Runden sind die Obergrenze):
- Neustart-Aufbau in S5 samt Lebenszeichen und Beweis 11
- 15m-Fenster im Beweis 1 und Test der Kerzengröße
- SPY 1h gegen das IB-Stundenraster
- Beweise 10/11 gegen den eigenen Mitschnitt
- Takt über 120 s
- Fehlerbereich für `Validation`
- `Timeout` und `Occluded` getrennt
- Frist für Einmalabfragen
- feste Bench-Größe

Diese Teile sollte die Code-Prüfung von S1 und S5 besonders gegen den Plan halten.

## Offene Punkte
- Vor dem Start der Umsetzung fragen: Push zum öffentlichen Repo dauerhaft am Ende jeder Scheibe oder jedes Mal; Lizenz.
- Repo: öffentlich angelegt am 2026-11-29 als `KonvexInvestment/kerzen-watch`. Commits und PRs ohne Claude-Session-Link, Autor mit GitHub-noreply-Adresse.
- KI-Lab: Prompts und Tokenverbrauch der Arbeit gehen ins KI-Lab; die Rohdaten liegen unversioniert unter `.ki-lab-rohdaten/` (steht in der `.gitignore`).
- Bedienelemente (`egui` oder eigen): vor S6.
