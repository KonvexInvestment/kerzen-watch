# kerzen-watch

Eine native Chart-App in Rust mit eigener Kerzen-Engine auf wgpu. Die Daten kommen über die API von Interactive Brokers (TWS), und zwar nur lesend.

**Stand:** Meilenstein 1 ist fertig. kerzen-watch zeigt Charts live von der TWS und startet ohne Terminal.
- Plan für Meilenstein 1: [docs/plans/2026-11-29-kerzen-watch-m1-plan.md](docs/plans/2026-11-29-kerzen-watch-m1-plan.md)
- Prüfprotokoll der drei Prüfrunden mit Codex und Gemini: [docs/plans/2026-11-29-kerzen-watch-m1-review-log.md](docs/plans/2026-11-29-kerzen-watch-m1-review-log.md)

## Meilenstein 1: „Ein Chart, der stimmt“

- Läuft auf macOS und Windows.
- Zeigt US-Aktien und ETFs in der regulären Handelszeit sowie VX- und RTY-Futures in der vollen Handelszeit, mit Kerzen von 1 Minute, 5 Minuten, 15 Minuten und 1 Stunde. Seitdem kamen Indizes, weitere Futures, längere Kerzen und die eigenen Positionen im Chart dazu (siehe „Benutzen“).
- Bietet Verschieben, Zoomen, Achsen, Fadenkreuz und Live-Kurse.
- Jeder Schritt wird von außen geprüft: gegen eine zweite Datenquelle, den TWS-Chart, die Börsenkalender, von Hand nachgerechnete Pixel und eine Messung des Bildtakts.

Gebaut wird in fünf Scheiben, von klein nach groß:
1. Daten holen
2. erstes Fenster
3. Bewegen
4. Achsen und Fadenkreuz
5. Live

## Benutzen

- **macOS:** `scripts/mac-app.sh` baut das Programm und legt es nach „Programme“. Danach startet es per Doppelklick, aus Spotlight oder dem Dock.
- **Windows:** `powershell -ExecutionPolicy Bypass -File scripts\windows-verknuepfung.ps1` legt Verknüpfungen im Startmenü und auf dem Desktop an. Liegt die TWS auf einem anderen Rechner, einmal mit `--host` starten (siehe unten); die Adresse bleibt gespeichert.
- **Im Fenster:**
  - Die Kopfleiste oben im Fenster vereint Symbolsuche, Kerzengrößen (`1m 5m 15m 30m 1h 4h 1D 1W`), den `ETH`-Schalter für Vor-/Nachbörse bei US-Aktien, Indikatoren, Layout-Wahl (`1×1` … `4×4`), Watchlist-Schalter und Einstellungen an einer festen Stelle.
  - Ein Klick ins Symbolfeld links oben (oder einfach lostippen) öffnet die Suche: Symbol (`SPY`, `SPX`, `VX`, `ES`), Kerzengröße (`1`, `5`, `15`, `30`, `60`, `240`, `1d`, `1w`), Raster (`2x2`), Watchlist-Gruppe (`#Name`) oder Indikator (`/sma 50`) eingeben und Enter drücken.
    - Aktien und ETFs: jedes US-Symbol, standardmäßig in der regulären Handelszeit (`RTH`), mit `ETH` (Kopfleiste oder Einstellungen) auf Intraday-Zeiträumen (`1m`–`4h`) samt Vor- und Nachbörse (dezent hinterlegt, `· ETH` in der Legende).
    - Indizes: `SPX`, `XSP`, `NDX`, `RUT`, `VIX`, in der regulären Handelszeit.
    - Futures: `VX`, `RTY`, `ES`, `MES`, `NQ`, `MNQ`, `YM`, `MYM`, `M2K`, in der vollen Handelszeit. Genommen wird der vordere Kontrakt. `ES` ist damit der Future, nicht die gleichnamige Aktie.
  - Tageskerzen sind nach dem Börsentag datiert, bei Futures nach dem Tag, an dem die Sitzung endet. Wochenkerzen stehen auf dem Montag ihrer Woche. Als Schluss gilt bei Futures das Settlement, sobald IB es liefert; das kann Stunden nach Handelsschluss sein. Liegt es außerhalb von Hoch und Tief des Handels, reicht der Docht bis dorthin.
  - Tickersuche: Beim Tippen eines Symbols fragt das Programm IB nach passenden Kontrakten. Bis zu acht Treffer erscheinen im Dropdown unter dem Symbolfeld, mit Art, Börse und Name — klickbar mit der Maus oder per ↓/↑ + Enter. Ohne Auswahl öffnet Enter das Symbol wie getippt. Aktien öffnen an ihrer Primärbörse; Futures und Indizes, die das Programm nicht als Symbol kennt, öffnen über ihre Kontraktnummer.
  - `#` und eine Kontraktnummer (conId) öffnet genau diesen Kontrakt, etwa `#756733`. So gehen auch spätere Futures-Monate und Futures außerhalb der Liste oben.
  - Mitschnitte mit `--record` gehen nur mit 1m bis 4h.
  - Escape bricht eine Eingabe ab.
  - Verschieben und Zoomen gehen mit Touchpad, Mausrad und Ziehen. Zwischen der letzten Kerze und der Preisachse bleibt ein fester kleiner Abstand, der mit jeder neuen Kerze automatisch mitwandert. Ist die letzte Kerze nach links aus dem Bild geschoben, erscheint unten rechts der Sprungknopf `»` (oder Taste `Ende`) für die Rückkehr zum aktuellen Kurs.
  - **Live-Preislinie & Kerzen-Countdown:** Eine gestrichelte Linie in Kerzenfarbe markiert den letzten Kurs samt Preis-Badge auf der Preisachse; bei laufenden Intraday-Kerzen (Live oder Wochenende) läuft darunter sekundengenau die Restzeit (`MM:SS` bzw. `H:MM:SS`) anhand der echten IB-Handelszeiten (`MarketHours`, inkl. XETRA-Schluss oder verkürzten Feiertagen) — bei geschlossenem Markt, Tages-/Wochenkerzen oder verdecktem Fenster ohne jede CPU-Last.
  - **Sitzungsgrenzen & Levels:** Optionale senkrechte gestrichelte Trennlinien markieren jeden Sitzungswechsel im Intraday-Chart; ebenso lassen sich automatische Schlüssel-Niveaus (`PDH`/`PDL`/`PDC` des Vortages sowie `PMH`/`PML` bei US-Aktien mit ETH bzw. `ONH`/`ONL` bei US-Futures) zuschalten.
  - **Preis- und Linien-Alarme & Rechtsklick-Kontextmenü:** Ein Rechtsklick im Chart oder auf der Preisachse öffnet ein Kontextmenü für Preis-Alarme (`Alt + A`), Linien-Alarme auf Horizontalen, Trendlinien und Strahlen, schnelle Horizontale Linien sowie Skalen- und Anzeige-Schalter (`Auto`, `Log`, `ETH`, Gitterlinien, Sitzungsgrenzen, Levels, Positionen). Alarme werden in `alarme.json` gespeichert, bei echten Kurskreuzungen über offene Charts und die Watchlist (inkl. Wochenendhandel) ausgewertet und per klickbarem In-App-Toast sowie optionaler System-Mitteilung mit Ton gemeldet (macOS über `osascript`, Windows als Toast über die mitgelieferte Windows PowerShell). Symbole mit aktivem Alarm bekommen auch ohne Watchlist-Zeile und ohne offenen Chart ein Kursabo, am Wochenende auch implizite Kurse (höchstens 20, die ältesten zuerst, im ruhigen Takt nach dem Verbinden, unsichtbar in der Leiste); ein Alarm-Symbol über der Grenze oder ohne IB-Echtzeitkurs (kein Abo, nur verzögert) meldet sich mit einem Hinweis, der nie eine Alarm-Meldung verdrängt. Ein neues Abo (nach einer Unterbrechung oder beim Wechsel des vorderen Futures-Kontrakts) beginnt ohne alten Vergleichskurs. Alarme auf Trendlinien und Strahlen brauchen einen offenen Chart in der Kerzengröße, in der sie angelegt wurden. Die Alarm-Meldung endet links der Preisachse und kürzt lange Notizen.
  - **Preisskala & Gitterlinien:** Ziehen (oder Mausrad, Touchpad und Pinch) auf der Preisachse streckt oder staucht die Kerzen vertikal (nach oben größer, nach unten kleiner). Im manuellen Modus verschiebt Ziehen in der Kerzenfläche zusätzlich senkrecht; ein Doppelklick auf die Preisachse oder ein Klick auf „Auto“ unten rechts stellt die automatische Anpassung wieder her. Daneben schaltet „Log“ die logarithmische Preisskala je Chart um (gespeichert in `zuletzt.txt`). Dezente Gitterlinien lassen sich in den Einstellungen ein- und ausschalten.
  - Ein weiteres Fenster öffnet Befehl + N (Windows: Strg + N), mit demselben Chart (im Raster dem aktiven). Darin ein anderes Symbol tippen. Befehl + W bzw. Strg + W schließt ein Fenster.
  - Alle Fenster teilen sich eine Verbindung zur TWS; Fenster mit demselben Chart auch die Abfrage.
- **Raster:** Ein Fenster zeigt bis zu 4 × 4 Charts nebeneinander.
  - Der Layout-Schalter in der Kopfleiste (z. B. `1×1`) öffnet ein grafisches Menü mit den Vorwahlen `1×1`, `2×1`, `1×2`, `2×2`, `3×2`, `3×3`, `4×3` und `4×4` (Spalten × Zeilen); ein Klick wählt eine. Getippt geht jede Größe bis 4 × 4, etwa `3x2` und Enter.
  - Jeder Chart hat eigene Achsen, Fadenkreuz, Zeichnungen, Positionen und seinen Zustand. Links oben steht sein Ticker samt Kerzengröße (z. B. `SPY · 5m`), mit Fadenkreuz vor dessen Werten.
  - Im Layout-Menü lassen sich drei Raster-Synchronisationen getrennt schalten: **Zeitraum** (auch direkt über `alle` in der Kopfleiste; wechselt die Kerzengröße aller Zellen), **Symbol** (wechselt das Symbol aller Zellen und behält deren Kerzengrößen) und **Fadenkreuz** (standardmäßig an; zeigt in allen anderen Zellen die senkrechte Linie, Zeit und OHLC-/Indikatorwerte zur selben Zeit).
  - Linien der Positionen stehen im Raster schlicht: nur Stückzahl, Art und Strike wie `-1 P 85`; Breakevens nur gestrichelt mit dem Preis an der Achse.
  - Ein Klick macht einen Chart aktiv; bei mehreren hat er einen hellen Rahmen. Watchlist, ↑/↓, `+`/`-`, Tippen und der Fenstertitel gelten dem aktiven Chart.
  - Neue Charts nehmen die nächsten Symbole der Watchlist, die im Fenster noch fehlen, in der Kerzengröße des aktiven (bei aktivem Symbol-Sync dasselbe Symbol). Ein kleineres Raster schließt die hinteren Charts.
  - Das Fenster wächst, bis jeder Chart seine Mindestgröße hat und die Watchlist daneben passt, soweit der Bildschirm reicht.
  - Höchstens 32 Charts über alle Fenster, damit die Abfragen bei IB unter deren Grenze bleiben.
  - Raster, Charts, Log-Skalen und Synchronisations-Schalter jedes Fensters kommen beim nächsten Start wieder.
- **Einstellungen:** Befehl + Komma (Windows: Strg + Komma) oder ein Klick auf das Einstellungen-Symbol ganz rechts in der Kopfleiste öffnet ein kleines Menü mitten im Fenster.
  - Farben: „Standard“ (dunkelblaugrau) oder „Schwarz (OLED)“ mit echtem Schwarz als Hintergrund. Ein Klick gilt sofort für alle Fenster.
  - Anzeige & Handel: **Wochenendhandel** (Hyperliquid ein/aus), **Vor-/Nachbörse (ETH)** für US-Aktien (`1m`–`4h`), **Gitterlinien**, **Sitzungsgrenzen**, **Levels** (Vortag `PDH`/`PDL`/`PDC`, Vorbörse `PMH`/`PML`, Nacht `ONH`/`ONL`), **Positionen** und **Alarm-Ton & Mitteilung** (System-Mitteilung mit Ton ein/aus).
  - Esc, `×` oder ein Klick daneben schließt das Menü.
  - Gespeichert in `einstellungen.txt` im Benutzerordner, neben `zuletzt.txt`.
- **Wochenendhandel:** Nach Handelsschluss am Freitagabend (US-Futures ab Fr 16:00 CT bis So 17:00 CT; US-Aktien, ETFs und Indizes ab Fr 16:00 ET bis Mo 09:30 ET) ergänzt das Programm passende Charts und Watchlist-Zeilen live über die öffentliche Hyperliquid-API (inkl. HIP-3-Märkte wie `xyz:SP500`, `xyz:XYZ100`, `xyz:GOLD`, `xyz:CL`, `xyz:NVDA` sowie Haupt-DEX wie `BTC` für ETF-Proxys wie `IBIT`).
  - Weil Perpetuals anders notieren als Futures oder ETFs, bleibt die Basis bzw. der Umrechnungsfaktor zum letzten IB-Freitagsschluss erhalten: `P_impl(t) = P_IB · (P_HL(t) / P_HL(t_Freitag))` (bei reziproken FX-Futures wie `6J` gegen `xyz:JPY` entsprechend umgekehrt).
  - Wochenendkerzen sind im Chart durch eine dezente Hintergrundtönung, eine senkrechte Trennlinie am Übergang und den Hinweis „Wochenende · <Coin>“ gekennzeichnet; in der Watchlist markiert ein `~` vor dem Preis den impliziten Kurs.
  - Fehlt für eine Watchlist- oder Depot-Zeile mit aktivem Hyperliquid-Pendant noch der IB-Freitagsschluss im Cache, frischt der IB-Vorlader ihn am Wochenende selbstständig im Hintergrund-Takt auf (eigene Watchlist-Gruppen zuerst), sodass Symbole nicht einzeln angeklickt werden müssen.
  - Instrumente ohne aktives Hyperliquid-Pendant (z. B. `RTY`, `YM`, `VX`, Anleihe-Futures) zeigen weiter unverändert den IB-Freitagsschluss.
  - Wochenenddaten berühren den IB-Cache und Mitschnitte (`--record`) nicht; sobald IB nach dem Wochenende wieder Daten liefert, verschwindet die Überlagerung automatisch. Unter der Woche bleibt die Hyperliquid-Verbindung komplett inaktiv.
- **Watchlist:** Rechts in jedem Fenster steht die Watchlist mit letztem Kurs und Änderung zum Vortag, in Gruppen.
  - Ein Klick auf eine Zeile oder ↑/↓ wechselt den Chart des Fensters; die Kerzengröße bleibt. ↑/↓ überspringt Überschriften und eingeklappte Gruppen.
  - Ein Klick auf eine Überschrift klappt die Gruppe ein (►) oder aus (▼).
  - `#` und ein Name, dann Enter, wählt die Gruppe, in die `+` aufnimmt, etwa `#Ideen` oder `#Global Tech`; gibt es sie nicht, wird sie angelegt. Bei mehreren Gruppen markiert ein grauer Balken links die gewählte.
  - `+` (oder der `+`-Knopf oben rechts in der Watchlist) nimmt den Chart des Fensters in die gewählte Gruppe auf, `-` entfernt ihn dort (steht er dort nicht, aus der ersten Gruppe mit ihm). Ein Symbol darf in mehreren Gruppen stehen. Eine leere Gruppe verschwindet, solange es eine andere gibt.
  - **Depot:** Ganz oben steht von selbst die Gruppe „Depot“ mit den Basiswerten der offenen Positionen, mit Kurs und Tagesänderung wie jede Zeile. Ein Klick öffnet genau den Kontrakt der Position, bei Optionen auf Futures also den Monat, auf den sie laufen, auch bei Währungen oder Anleihen. Solche Zeilen tragen den Namen des Kontrakts mit Monat, etwa `ESZ6`. Positionen, deren Kontrakt die TWS nicht kennt, etwa nach einer Kapitalmaßnahme, fehlen im Depot. Damit der Start die TWS nicht auf einmal belastet, holt das Programm Kurse nur fürs Depot, Angaben der Optionen und vorgeladene Kerzen erst 30 Sekunden nach dem Verbinden und dann höchstens alle 2,5 Sekunden eine; die Gruppe füllt sich also in den ersten Minuten nach und nach.
  - Befehl + L (Windows: Strg + L) oder der Watchlist-Schalter in der Kopfleiste blendet die Leiste ein und aus.
  - Die Liste gilt für alle Fenster und steht in `watchlist.txt` neben den gespeicherten Fenstern, ein Symbol je Zeile. `[Name]` beginnt eine Gruppe, dahinter `zu` für eingeklappt und `aktiv` für die gewählte. Eine Datei ohne Gruppen bleibt gültig; ihre Symbole bilden die Gruppe „Watchlist“. Beim ersten Start enthält sie SPY, RTY und VX. Höchstens 50 verschiedene Symbole, denn jedes belegt bei IB eine Kurszeile.
  - Lange Listen blättert das Mausrad oder das Touchpad über der Leiste.
  - Fehlt bei IB das Kursabo für ein Symbol, steht „kein Abo“ in der Zeile; verzögerte Kurse sind mit „verz.“ markiert. Ohne Verbindung oder bei einer Störung der Kursdaten sind die Kurse gedimmt.
- **Positionen:** Offene Positionen aus der TWS stehen als waagrechte Linien im Chart ihres Basiswerts.
  - Optionen: eine Linie am Strike mit Stückzahl, Verfall, Resttagen und Abstand zum letzten Kurs, etwa `-2 P 540 · 19.12. · 17 T · -4.2%`. Verkaufte Puts sind orange, verkaufte Calls violett, gekaufte Optionen hellblau.
  - Verkaufte Optionen haben dazu eine gestrichelte Linie am Breakeven (Strike minus bzw. plus erhaltene Prämie). Steht eine gekaufte Option gleicher Art und gleichen Verfalls im selben Chart (Spread, Butterfly), fehlt sie, denn der Breakeven eines einzelnen Beins führt dort in die Irre.
  - Kennzahlen der Optionen: Liefert die TWS Kennzahlen zur Option, steht hinter dem Text das Delta, der Abstand des Strikes zum Kurs in Standardabweichungen bis zum Verfall und der Gewinn oder Verlust der Position zum aktuellen Preis, etwa `… · Δ -0.18 · 1.4σ · GuV +230`. Der Preis ist die Mitte aus Geld und Brief, sonst der Modellpreis der TWS, sonst der letzte Kurs. Kennzahlen aus verzögerten Kursen beginnen mit `verz.` (`verz. Δ -0.18 · …`), so bleibt der Hinweis auch in schmalen Charts bei den Zahlen. Die Kennzahlen kommen über ein eigenes, rein lesendes Kursabo je Option (höchstens 40, im ruhigen Takt nach dem Verbinden), nur für Optionen, deren Basiswert gerade ein offener Chart zeigt (über alle Fenster und Zellen); wechselt ein Chart, zieht die Liste nach.
  - Erwartete Bewegung: Für die zwei nächsten Verfälle der Optionen im Chart stehen gestrichelte Linien bei Kurs ± Kurs · IV · √(Tage/365), etwa `+1σ 18.12. · ±20.45` und `−1σ 18.12.`, mit der IV der Option nahe am Kurs; aus verzögerter IV mit `verz.` an beiden Linien, im Raster fehlen solche Bänder. Dazu markiert eine senkrechte gestrichelte Linie jeden Verfall in der Zukunft der Zeitachse (`Verfall 18.12.`), gezählt in Handelstagen bzw. Kerzen des IB-Rasters; unter einem Tag nur bei Aktienoptionen (Verfall zum regulären Schluss), weil die Abrechnung von Index- und Futures-Optionen morgens oder abends sein kann.
  - Auszahlungsprofil: Ein schmaler Streifen links an der Preisachse zeigt für jede Preishöhe den Gewinn (nach rechts) oder Verlust (nach links) aller Positionen des Charts am Verfall. Die Skala reicht über die Ansicht und alle Strikes. Nur mit mindestens einer Option, wenn alle Optionen des Charts am selben, noch nicht vergangenen Tag verfallen (sonst fehlte der Zeitwert späterer Optionen), mehrere Optionen dieselbe Handelsklasse haben (gleiche Abrechnung), Aktienoptionen die übliche Lieferung von 100 Aktien (Multiplikator 100, Klasse wie das Symbol), jede Position bewertet werden kann und keine noch ungeklärte Option zum Chart gehören könnte.
  - Aktien, Indizes und Futures: eine Linie am Einstand, etwa `+100 @ 551.20`.
  - Optionen auf Futures stehen im Chart genau des Kontrakts, auf den sie laufen; zeigt der Chart einen anderen Monat, fehlen sie dort. Diesen Chart öffnet ein Klick auf die Zeile in der Gruppe „Depot“. VIX-Optionen stehen im VIX-Chart und im VX-Future mit demselben Verfall.
  - Liegt eine Linie außerhalb der Ansicht, steht ihr Text mit ▲ oder ▼ am oberen bzw. unteren Rand.
  - Symbole mit Position haben in der Watchlist einen orangen Punkt.
  - Die Positionen werden nur gelesen. Die Kontonummer wird nirgends gespeichert, angezeigt oder ins Log geschrieben.
  - Der Schalter **Positionen** (Einstellungen oder Rechtsklick im Chart, `positionen=an|aus` in `einstellungen.txt`, Vorgabe an) blendet in allen Charts Positionslinien, Kennzahlen, erwartete Bewegung, Verfallsmarken und Auszahlungsprofil aus und beendet die Kursabos der Kennzahlen; eigene Linien, Zeichnungen, Alarme, Levels und die Gruppe „Depot“ bleiben.
- **Anleihe-Futures:** US-Anleihe-Futures (ZB, UB, ZN, TN, ZF, ZT) stehen wie an der Börse in Punkten und Zweiunddreißigsteln: `112'16.5` heißt 112 Punkte und 16,5/32.
  - Das gilt überall: Watchlist, Preisachse, Fadenkreuz, Werte der Kerze, Positionslinien mit Strike und eigene Linien.
  - Die Preisachse läuft in Schritten von Zweiunddreißigsteln, etwa 112'08, 112'16, 112'24.
  - Alle anderen Instrumente bleiben dezimal.
- **Durchgehende Futures:** Bei einer Futures-Wurzel ohne Monat (`ES`, `NQ`, `RTY`, `VX` …) schaltet „fortl.“ in der Kopfleiste (an der Stelle von `ETH`) den Chart auf die fortlaufende Reihe über die Rolls. Der aktuelle Kontrakt steht mit echten Kursen ab seinem Roll; davor folgen die Vormonate, verschoben um die Preislücke am jeweiligen Roll (Schluss des neuen minus Schluss des alten Kontrakts in der letzten gemeinsamen Kerze davor). So springt die Reihe an den Verfällen nicht, und die Historie reicht zurück, soweit IB Kerzen abgelaufener Kontrakte liefert.
  - Jeder Roll ist eine dezente senkrechte gestrichelte Linie an der Grenze der Kerze, ab der der neue Kontrakt gilt, mit kurzer Beschriftung oben, etwa `Roll H7`. Fehlt vor einem Roll eine gemeinsame Kerze zum Vergleich, endet die Historie dort: Davor wird nichts angehängt, die Linie steht blasser am Anfang der Reihe, und die Beschriftung trägt ein Fragezeichen (`Roll H7 ?`).
  - Gerollt wird nach der Regel der Wurzel, Tage vor dem Verfall. Ab dem Roll zeigt der fortlaufende Chart schon den nächsten Kontrakt, auch wenn der alte noch handelt; läuft der Chart über den Roll, wechselt er von selbst.
  - Titel und Chart heißen dann `ES fortl.`; Preislinie, Live-Kerzen, Positionen und Alarme gelten dem aktuellen Kontrakt. Hat er noch keine Kerze (etwa kurz nach dem Roll), zeigt der Chart die Historie ohne Preislinie, und Alarme warten auf seine erste Kerze.
  - Der Schalter gilt je Chart bzw. Zelle, bleibt beim Wechsel der Kerzengröße und beim Wechsel auf eine andere Futures-Wurzel und kommt mit `zuletzt.txt` wieder. Bei Aktien, Indizes, einem festen Monat (`--month`) oder `#conId` fehlt er, ebenso mit `--record`. Im schmalen Fenster weicht er wie `ETH`.
  - Prüfen an der TWS ohne Fenster: `cargo run -p kw-ib --bin kw-probe -- continuous ES 1h [--segments 3]` lädt die Reihe wie die App und nennt Kette, Rolls und Versätze (nur Bildschirm). Bilder ohne Fenster und TWS mit erfundener Reihe: `cargo test -p kerzen-watch -- --ignored --nocapture snapshot_futures` nach `captures/futures/`.
- **Zeichentools:** Links im Fenster steht die vertikale Werkzeugleiste mit Tooltips beim Überfahren:
  - Werkzeuge: Fadenkreuz (`Esc`), Trendlinie (`Alt + T`), Strahl (`Alt + R`), Horizontale Linie (`Alt + H` oder schnell per `Alt + Klick`), Vertikale Linie (`Alt + V`), Rechteck / Zone (`Alt + B`), Parallelkanal (`Alt + C`), Fibonacci-Retracement (`Alt + F`) und flüchtiges Messwerkzeug (`Alt + M` für Preis-, Prozent-, Kerzen- und Zeitspanne).
  - Zweipunkt-Werkzeuge unterstützen sowohl Klick–Klick als auch Ziehen–Loslassen; `Shift` richtet Trendlinien, Strahlen und Kanäle an 0°/45°/90° aus.
  - Hilfsschalter unten in der Leiste: **Magnet** (rastet Anker an Kerzen-OHLC ein), **Zeichenmodus halten** (bleibt nach dem Zeichnen im gewählten Werkzeug), **Zeichnungen ein-/ausblenden** und **Löschen** (entfernt die markierte Zeichnung oder, ohne Auswahl, alle Zeichnungen des aktuellen Charts).
  - Ein Klick auf eine bestehende Zeichnung markiert sie und zeigt ihre Ankerpunkte sowie eine schwebende Kontextleiste oben im Chart für Farbe (6 Farben), Linienart (durchgezogen/gestrichelt), Linienstärke (dünn/mittel) und Löschen. Ziehen an einem Anker ändert Form oder Größe, Ziehen am Körper verschiebt die ganze Zeichnung.
  - `Entf` oder Rücktaste löscht die markierte Zeichnung (bzw. die unter der Maus), `Esc` oder Rechtsklick bricht laufende Entwürfe ab und kehrt zum Fadenkreuz zurück. `Befehl + Z` / `Strg + Z` macht die letzte Zeichenänderung rückgängig, `Befehl + Shift + Z` / `Strg + Y` / `Strg + Shift + Z` stellt sie wieder her.
  - Zeichnungen sind über Zeit und Preis verankert, gelten je Symbol über alle Kerzengrößen und Fenster hinweg und werden in `zeichnungen.json` im Benutzerordner gespeichert. Vorhandene Linien aus `linien.txt` werden beim ersten Start automatisch übernommen.
- **Darstellung:** Das Feld links neben „Indikatoren“ wählt je Chart Kerzen, Balken (Docht mit Strichen für Eröffnung links und Schluss rechts), Linie (Schlusskurse), Fläche (Linie mit Füllung bis zum unteren Rand) oder Heikin-Ashi (Schluss = Mittel aus Eröffnung, Hoch, Tief und Schluss; Eröffnung = Mittel aus voriger Eröffnung und vorigem Schluss dieser Reihe; Hoch und Tief schließen beide ein). Fadenkreuz-Werte, Preislinie, Alarme und Indikatoren rechnen immer mit den echten Kerzen. Im schmalen Fenster bleibt die aktive Kerzengröße in der Kopfleiste sichtbar.
- **Volumen und Indikatoren:** Unten in der Kerzenfläche steht das Volumen als halbtransparente Balken in der Farbe ihrer Kerze, ohne eigene Achse; der höchste sichtbare Balken füllt ein Fünftel der Höhe.
  - Im Chart: SMA, EMA, VWAP ab Sitzungsbeginn (Aktien ab Mitternacht Börsenzeit, Futures ab 17:00 Chicago; nur bei Kerzen unter einem Tag) und Bollinger-Bänder. In eigenen Flächen unter dem Chart: RSI (0 bis 100, Linien bei 30 und 70) und ATR. Alle RSI teilen sich eine Fläche, alle ATR eine.
  - Formeln: SMA über die Schlusskurse, EMA ab dem ersten Schlusskurs, Bollinger mit der Standardabweichung über `n`, RSI und ATR nach Wilder. Bei jeder Kerze rechnet das Programm nur die letzten Werte neu.
  - Pivots (`/pivots 10 10`, mit einer Zahl links und rechts gleich, Standard 10 und 10): Ein Hoch ist ein Pivot, wenn es mindestens so hoch ist wie die Hochs der Kerzen links davon und höher als die rechts davon; bei gleich hohen zählt das letzte. Tiefs ebenso nach unten. Der Preis steht über dem Hoch bzw. unter dem Tief. Der Preis steht genau wie gemeldet, wie im Fadenkreuz. Wo er Kerzen, einen anderen Preis, die Legende oder einen anderen Kasten verdecken würde, etwa weit herausgezoomt, steht nur ein kleiner Punkt. Bestätigt ist ein Pivot erst, wenn rechts davon genug Kerzen stehen; die jüngsten Kerzen haben deshalb nie einen.
  - Das Feld „Indikatoren“ in der Kopfleiste öffnet ein Menü: Ein Klick schaltet eine Art mit Standardwerten ein (SMA/EMA 20, Bollinger 20 und 2, RSI/ATR 14) oder alle dieser Art aus. Eigene Werte gehen getippt mit `/` davor, etwa `/sma 50`, `/ema 9`, `/bb 20 2.5`, `/rsi 2`, `/atr`, `/vwap`, `/vol`; dieselbe Eingabe noch einmal entfernt den Indikator wieder.
  - Links oben steht je Indikator eine Zeile mit Namen und Wert an der Kerze unter dem Fadenkreuz (sonst der letzten); das `×` dahinter entfernt ihn. Das Fadenkreuz wirkt auch in den Flächen unter dem Chart.
  - Höchstens acht Indikatoren je Chart. Ist ein Chart zu klein für die Flächen, fallen sie weg; RSI und ATR stehen dann nur in der Legende.
  - Die Wahl gehört zum Chart bzw. zur Zelle im Raster und bleibt beim Wechsel von Symbol und Kerzengröße. Sie kommt mit `zuletzt.txt` beim nächsten Start wieder. Neue Charts zeigen nur das Volumen.
  - Der Kerzen-Cache speichert das Volumen mit; ältere Caches werden einmal verworfen und neu geladen. Wochenendkerzen von Hyperliquid haben kein Volumen.
- **Start:** Das Programm öffnet die zuletzt offenen Fenster mit ihrem Chart, an ihrer Stelle und in ihrer Größe. Beim ersten Start zeigt es SPY 5m.
- **Cache:** Kerzen und aufgelöste Kontrakte liegen im Ordner `cache` neben den gespeicherten Fenstern. Beim Start und bei jedem Wechsel steht der zuletzt gesehene Chart sofort da; von der TWS kommt nur, was seitdem fehlt. Weicht eine ältere Kerze ab, etwa nach einem Split, lädt der Chart neu. Der Ordner darf jederzeit gelöscht werden. Mitschnitte mit `--record` nutzen keinen Cache.
- **Terminal:** `cargo run --release -p kerzen-watch -- [SYMBOL BARSIZE] [--host H --port P]`.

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
