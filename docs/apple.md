# kerzen-watch unterwegs

Die Mac-App liefert die Kurse. iPhone, iPad und Apple TV greifen über HTTPS im privaten Tailscale-Netz darauf zu. Die Apple Watch fragt das gekoppelte iPhone. Die Apps lesen Watchlist und Charts. Die Watchlist bearbeitest du am Mac. Auch die Alarmzentrale, die vollständige Indikatorauswahl, Mac-Zeichnungen und der Brokerzugang bleiben dort. Preislinien, Trendlinien und Messungen auf iPhone und iPad sind lokal.

**Damit unterwegs neue Kurse ankommen, muss der Mac wach und online sein.** Lass kerzen-watch im normalen Live-Modus laufen. Für aktuelle IB-Kurse muss die TWS verbunden sein. Ein gesperrter Bildschirm ist in Ordnung, ein schlafender oder ausgeschalteter Mac liefert keine neuen Daten.

Nach der ersten Kopplung kannst du im Mac-Fenster „Mobilgeräte“ **Mac wach halten** einschalten. Das ist standardmäßig aus. Die Auswahl bleibt für weitere App-Starts gespeichert. Solange die Freigabe läuft, verhindert macOS mit `caffeinate -s` am Strom den automatischen Ruhezustand. Der Bildschirm darf ausgehen. Das ändert keine Systemeinstellungen, weckt keinen schlafenden Mac und ersetzt keinen geeigneten Betrieb bei geschlossenem MacBook. Beim Beenden oder Trennen aller Geräte wird die Sperre aufgehoben. Unabhängig davon bittet die Mac-App macOS, sie bei verdecktem Fenster nicht zu drosseln, solange die Freigabe läuft oder ein Alarm eingeschaltet ist.

## Einmal einrichten

1. **Mac vorbereiten.** Die aktuelle Mac-Version starten. Zum Selbstbauen mit Rust ab 1.98 im Projektordner `scripts/mac-app.sh` aufrufen. Das Skript ersetzt eine vorhandene App im Zielordner. Zum separaten Ablegen zuerst einen eigenen Ordner erstellen und dessen Pfad als Argument übergeben.
2. **Apple-Apps installieren.** [Kerzen.xcodeproj](../apple/Kerzen.xcodeproj) in Xcode öffnen. Unter „Signing & Capabilities“ für die Targets Kerzen, KursWidget, KerzenWatch und KerzenTV dasselbe eigene Entwicklungsteam auswählen. Falls die Kennung vergeben ist, in den Build Settings des **Projekts** den Wert `KW_BUNDLE_ID` ändern. Die Kennungen von Widget und Watch, der gemeinsame Schlüsselbund und die Zuordnung zum iPhone werden daraus abgeleitet. Danach das gewünschte Schema und das Zielgerät auswählen und mit **⌘R** installieren. [Apple erklärt die Gerätevorbereitung](https://developer.apple.com/documentation/xcode/running-your-app-in-simulator-or-on-a-device).
3. **Tailscale verbinden.** Auf Mac und Anzeigegerät mit demselben persönlichen, ungetaggten Tailscale-Konto anmelden. Das gilt auch für [Apple TV](https://tailscale.com/docs/install/appletv). Auf der Watch ist kein eigener Tailscale-Zugang nötig. Das Tailnet muss MagicDNS, [HTTPS-Zertifikate](https://tailscale.com/docs/how-to/set-up-https-certificates) und den Zugriff auf TCP-Port 8443 des Macs erlauben. Bei einem öffentlichen TLS-Zertifikat wird der DNS-Name des Macs im Zertifikatsprotokoll sichtbar. Wähle einen unkritischen Gerätenamen.
4. **Mac freigeben.** Im Live-Fenster **⌘⇧K** drücken oder **Einstellungen → Mobilgeräte verbinden …** öffnen und **Zugriff starten** wählen. Das Fenster während der Kopplung offen lassen. Die Mac-App startet ausschließlich [Tailscale Serve](https://tailscale.com/docs/features/tailscale-serve). Sie benötigt weder eine Routerfreigabe noch Funnel.
5. **Gerät koppeln.** Auf unterstützten iPhones und iPads **QR-Code scannen** wählen oder die Kamera-App verwenden. In kerzen-watch die Adresse prüfen und **Verbinden** antippen. Der Kamerazugriff in kerzen-watch ist optional. Alternativ die vollständige Mac-Adresse mit der Endung `.ts.net` und die acht Ziffern eingeben. Auf Apple TV funktioniert das mit der Fernbedienung oder der iPhone-Tastatur. Für **jedes weitere Gerät** am Mac **Neuer Code** wählen. Die Uhr übernimmt den Zugang des iPhones.
6. **Depot für einzelne Geräte freigeben.** Am Mac ab Build 7 **⌘⇧K → Depot teilen** öffnen. Bei mehreren Kopplungen öffnet sich eine Geräteliste, sie ist auch über **Geräte verwalten** erreichbar. Die Nummer des gewünschten Geräts unter **Mac-Verbindung** nachsehen, auf iPhone und iPad über das Zahnrad, auf Apple TV über das Monitorsymbol. Am Mac den Schalter der passenden Zeile einschalten. Die Watch nutzt dieselbe Freigabe wie ihr iPhone. Sobald die TWS Depotwerte liefert, steht die Gruppe oben. Neue Kopplungen erhalten zunächst die normale Watchlist. Die Freigabe bleibt beim Neustart erhalten. Zum Abschalten denselben Schalter verwenden. Auf einem gemeinsam genutzten Apple TV sehen alle, die die App öffnen, die freigegebenen Symbole und Kurse.
7. **Unterwegs prüfen.** Zum Gegencheck am iPhone WLAN ausschalten, Tailscale über Mobilfunk verbunden lassen und in der App ein anderes Intervall wählen. Die Uhrzeit neben „Stand“ muss sich aktualisieren. Danach bei Bedarf WLAN wieder einschalten.

| Gerät | Schema in Xcode | Bedienung |
| --- | --- | --- |
| iPhone ab iOS 17 | `Kerzen` | Symbol suchen, Gruppe filtern, Zeile öffnen. Im Chart tippen für OHLC, ziehen für ältere Kerzen, mit zwei Fingern zoomen. |
| iPad ab iPadOS 17 | `Kerzen` | Bei ausreichender Breite bleiben Watchlist und Chart nebeneinander. Die Seitenleiste lässt sich ausblenden. Die App läuft in einem Fenster, auch im geteilten Bildschirm. Zum Vergleichen gibt es das Raster. |
| Apple Watch ab watchOS 10 | `KerzenWatch` | Die Watch-App ist in der iPhone-App enthalten. Bei Bedarf über die Watch-App des iPhones installieren. Für neue Daten muss das gekoppelte iPhone erreichbar sein. |
| Apple TV ab tvOS 17 | `KerzenTV` | Links die Watchlist, rechts der Chart. Unter dem Chart öffnest du das Vollbild oder wählst **3×3** und **4×4** direkt an. |

## Auf dem Apple TV

- **Depot** steht in **Alle Symbole** an erster Stelle. Für eine Ansicht nur mit Depotwerten oben links **Alle Symbole → Depot** wählen. Das Raster übernimmt die Gruppe. Unter dem Monitorsymbol siehst du die Gerätenummer und ob der Mac das Depot für diesen Fernseher freigibt. Beim Einrichten prüft **Verbindung testen** die Erreichbarkeit ohne Einmalcode.
- **Suchen und merken** geht über die Lupe neben der Gruppenauswahl und den Stern neben dem Namen über dem Chart. Die Suche umfasst alle freigegebenen Gruppen. Die Favoriten auf dem Fernseher sind unabhängig vom iPhone. tvOS kann diesen lokalen Cache leeren.
- **Ablesen** öffnet ein Fadenkreuz. Links und rechts wählen die Kerze, oben und unten zoomen. **Wiedergabe/Pause** springt zur neuesten Kerze. Die Mitte des Clickpads oder **Zurück** beendet das Ablesen.
- **Einzelchart** – Drücke in der Watchlist die Mitte des Clickpads, um den Titel zu wählen. Mit **Wiedergabe/Pause** oder **Vollbild** nutzt der Chart die ganze Breite. Zoomen, Darstellung und Intervall liegen dann oben. Beim Wechsel des Titels bleibt das Intervall.
- **3×3 oder 4×4** – Wähle die Größe in der Übersicht oder im Einzelvollbild. Das Raster zeigt bis zu neun oder sechzehn Titel in der Reihenfolge der ausgewählten Mac-Gruppe. Mit den Pfeilen neben der Seitenzahl blätterst du weiter. Bei weniger Titeln nutzt das Raster größere Kacheln. Es wiederholt keine Symbole.
- **Kacheln ansehen** – Ein blauer Rahmen zeigt den Fokus. Drücke die Mitte des Clickpads für den Einzelchart. **Zurück** führt wieder zur gewählten Kachel. Beim Wechsel der Rastergröße bleibt der fokussierte Titel auf der sichtbaren Seite.
- **Nur Charts** – Drücke im Raster **Wiedergabe/Pause** oder wähle **Vollbild**, um die Leiste auszublenden. Drücke erneut **Wiedergabe/Pause** oder **Zurück**, um sie einzublenden. Mit sichtbarer Leiste führt **Zurück** zur Watchlist. Ohne Leiste und im Einzelvollbild bleibt der Bildschirmschoner aus, solange Kurse ankommen. Nach vier Stunden ohne Tastendruck, bei „Offline“ und beim Verlassen kommt er wieder.
- **Nach einem Neustart** zeigt die App wieder Raster, Seite, Gruppe, Intervall, Darstellung und Vollbild. „Von diesem Mac trennen“ löscht das.
- **Aktualisieren** – Während des Ladens zeigt die Leiste ab TV-Build 8, wie viele Charts bereits Kerzen enthalten. Auch nach dem Wechsel zum Einzelchart oder zum Home-Bildschirm lädt die App beim Zurückkehren die sichtbare Rasterseite. Der Kreispfeil fragt diese Seite erneut ab. „Stand“ mit Uhrzeit kennzeichnet einen erfolgreichen Abruf. Bei „Offline“ über das Monitorsymbol die Verbindung prüfen.
- **Alle Charts umstellen** – Oben wählst du die Gruppe, das gemeinsame Intervall von einer Minute bis zu einer Woche und die Darstellung als Kerzen oder Linie. Der Prozentsatz neben dem Kurs ist die Tagesänderung. Jede Kachel skaliert ihre Kursachse separat.

Für Kerzen im Raster brauchst du die zugehörige Mac-Version ab Build 6. Ältere Macs liefern hier nur die ausdrücklich gekennzeichneten Tagesverläufe. Ein Apple TV braucht eine eigene Kopplung und Netzwerkfreigabe. Die Depotfreigabe des iPhones wird dabei nicht übernommen.

## Auf der Apple Watch

- Über der Liste öffnet die Auswahltaste **Alle**, **Favoriten**, **Depot** und die weiteren Mac-Gruppen. Ganz oben steht **Symbol suchen**, weiter unten die Sortierung. **Aktualisieren** steht am Ende der Liste und unter jedem Chart. Die Sterne stammen vom gekoppelten iPhone.
- Tippe auf einen Titel und dann auf den Chart. Drehe die **Digital Crown** zum Zoomen, wische waagerecht für ältere Kerzen. Über das Intervall am oberen Rand kannst du direkt im Vollbild den Zeitraum wechseln. Unten links schaltest du zwischen Linie und Kerzen um, rechts kehrst du zur neuesten Kerze zurück. Das zuletzt gewählte Intervall gilt für alle Titel. Nur der zuletzt geladene Chart öffnet sofort in seinem eigenen.
- Tippe auf eine Kerze und streiche zum Ablesen über den Chart. Tippe auf die Uhrzeit unten, um Eröffnung, Hoch, Tief, Schluss und gegebenenfalls das Volumen zu sehen.
- Im Vollbild steht oben derselbe Kurs wie in der Liste. Beim Ablesen oder nach dem Wischen zu älteren Kerzen steht dort der Schluss der Kerze, mit „Schluss“ darüber. Bei einem gespeicherten Stand nennt die Zeile unter dem Chart dessen Uhrzeit.
- Mit Always-On bleiben Kurse und Charts bei gesenktem Handgelenk lesbar. Depotwerte und daraus geöffnete Charts sind dann verborgen.

## Auf dem iPhone und iPad

**Raster** in der Watchlist oder **Mehrere Charts** unter **Charts** öffnet den Vergleich. Auf dem iPhone stehen vier Felder bereit, auf dem iPad je nach Fenstergröße vier, neun oder sechzehn. Gruppe, Intervall und Darstellung gelten für die ganze Seite. Wische seitwärts oder nutze die Pfeile zum Blättern. Eine Kachel öffnet den Einzelchart. Mit **Zurück** kommst du zum Raster. Eine externe Tastatur öffnet das Raster mit **⌘G**. Steht das iPad neben dem Mac, schalte unter dem Zahnrad **Bildschirm anlassen** ein. Dann sperrt es sich nicht, solange das Raster oder ein Chart im Vollbild zu sehen ist. Das kostet Akku und ist deshalb anfangs aus.

**Watchlist** öffnet sich beim Start. Wechsle oben zwischen allen Symbolen, Favoriten, Depot und den Gruppen des Macs. Ein Wisch nach rechts oder der Stern im Chart ändert die Favoriten auf diesem Gerät. Die Watch übernimmt die Favoriten vom iPhone. Über **Wie am Mac** neben der Überschrift sortierst du die Werte innerhalb jeder Gruppe. Die Lupe durchsucht alle freigegebenen Symbole, auch wenn gerade ein Filter aktiv ist. Halte eine Zeile gedrückt, um direkt ein Intervall zu wählen. Bei gesperrtem iPhone sind Favoriten, Verlauf und Zeichnungen nicht lesbar. Wecken Watch oder Siri die App in dieser Zeit, lädt sie alles nach dem Entsperren. Die Watch behält so lange ihre bisherigen Favoriten.

**Markt** zeigt für die gewählte Gruppe, wie viele Titel gestiegen, gefallen oder unverändert sind. Wechsle zwischen Tag, Woche, Monat und Jahr. Die gleich großen Kacheln zeigen Kursänderungen je Symbol. Verzögerte, veraltete oder nicht vergleichbare Werte bleiben grau und zählen bei der Marktbreite nicht mit. Tippe auf eine Kachel, um den Chart zu öffnen.

**Charts** enthält die letzten zwölf Kombinationen aus Symbol und Intervall mit Abrufzeit. Die App speichert sie im lokalen Zwischenspeicher, und zwar beim Wechsel, beim Verlassen und sonst alle fünf Minuten. Beim Öffnen fragt sie nach neuen Daten. Halte eine Vorschau gedrückt, um sie zu entfernen, oder leere den Verlauf über den Papierkorb. Beim nächsten Abruf kann ein offener Chart wieder im Verlauf erscheinen. Die Favoriten bleiben erhalten.

### Siri und das Kurswidget in CarPlay

Ab iPhone-Build 9 öffnest du in kerzen-watch das **Zahnrad → Siri & CarPlay**. Richte Sprache und Anzeige im Stand ein. Die Schalter für Siri, Widget und Depot sind zu Beginn aus. Aktiviere sie nur für Informationen, die auch Mitfahrer hören oder sehen dürfen.

1. **Meine Auswahl** zeigt die vorgeschlagenen Titel. Falls du am Mac eine Gruppe **Auto** hast, wird sie vorgeschlagen. Sonst beginnt die Vorschau mit bis zu drei Titeln außerhalb der Depotgruppe. Du kannst bis zu zwölf Titel selbst auswählen, sortieren oder die iPhone-Favoriten einmalig übernehmen. Eine ausgewählte Mac-Gruppe folgt späteren Änderungen am Mac. Eine gelöschte oder mehrdeutige Gruppe bleibt leer.
2. **Kurse mit Siri** einschalten. **Jetzt anhören** verwendet einen frischen Abruf vom Mac und die deutsche Systemstimme. Siri selbst verwendet ihre eigene Stimme. Unter **Ansage anpassen** wählst du ein bis fünf Titel sowie Kurse, Tagesänderungen oder beides. Dort gibst du über **Aussprache anpassen** einem Kürzel einen Sprechnamen.
3. **Depot vorlesen** ist ein eigener, optionaler Schalter unter **Ansage anpassen**. Zusätzlich muss das Depot für die iPhone-Kopplung am Mac freigegeben sein. Der Befehl nennt die ersten Werte in Mac-Reihenfolge. Stückzahlen und GuV werden nicht übertragen. Auch einzelne selbst ausgewählte Titel können aus dem Depot stammen.
4. Lege unter **Widget-Titel** ein Symbol fest und aktiviere **Kurs im Blick**. Die Auswahl ist unabhängig von der Ansageliste. Das Widget zeigt das Symbol, den letzten übermittelten Kurs, eine verfügbare Tagesänderung und die Zeit des Abrufs vom Mac. Der Abrufzeitpunkt ist keine Börsenzeit. Eine fehlende Währung ergänzt die App nicht.
5. Hebe bei Bedarf die iPhone-Sperre nach dem Neustart einmal auf. Für Freisprechen muss Siri auch im gesperrten Zustand zugelassen sein. Ab iOS 26 wählst du am iPhone **Einstellungen → Allgemein → CarPlay → dein Auto → Widgets → Widgets hinzufügen → kerzen-watch**. Die Widgets liegen links vom CarPlay-Dashboard. Auf dem iPhone kannst du dasselbe kleine Widget über den Home-Bildschirm hinzufügen.

| Beispiel nach „Siri“ oder der Lenkradtaste | Ergebnis |
| --- | --- |
| Lies meine Kurse mit Kerzen Watch | Die ersten Titel der freigegebenen Auswahl |
| Kurs von Gold mit Kerzen Watch | Ein ausgewählter Titel, hier mit dem Sprechnamen „Gold“ |
| Was bewegt sich bei Kerzen Watch | Bis zu drei größte absolute Tagesbewegungen der Auswahl mit Vorzeichen |
| Lies mein Depot mit Kerzen Watch | Separate Depotansage nach ausdrücklicher Freigabe |

In **Kurzbefehle** kannst du die Aktionen auch einem eigenen Kurzbefehl wie „Börsenblick“ zuordnen. Der Ansagetext steht als Ergebnis für den nächsten Schritt bereit. Falls Siri die Antwort nur anzeigt, prüfe unter „Siri-Antworten“ die [Einstellung für gesprochene Antworten](https://support.apple.com/de-de/guide/iphone/iphc28624b81abc/ios).

**Aktualität und Datenschutz.** Siri fragt den Mac pro Aufruf ab und liest bei einem Ausfall keine gespeicherten Werte vor. Veraltete, verzögerte und geschätzte Kurse sind gekennzeichnet. Das Widget lädt in den von iOS erlaubten Zeitfenstern. Bei Touch-Bedienung fragt der Kreispfeil eine Aktualisierung an. Das Widget plant werktags von 4 bis 16 Uhr New Yorker Zeit alle 15 Minuten einen Abruf, sonst alle 30. Wenn US-Futures nicht handeln, also am Wochenende und täglich von 17 bis 18 Uhr, fragt es stündlich. Nach fünf Minuten ist der Kurs als älter markiert, nach 30 Minuten verschwindet er. Bei stündlichem Abruf bleibt er bis zum nächsten geplanten Abruf stehen. Ist der Mac nicht erreichbar, bleibt der letzte Kurs bis 30 Minuten nach seinem Abruf als „Älter“ sichtbar. Dafür liegt dieser eine Kurs mit Titel und Abrufzeit im Schlüsselbund des Geräts. Beim Abschalten, Zurücksetzen und Trennen wird er gelöscht. Beim Verlassen der App lädt das Widget neu. iOS entscheidet, wann es die Ansicht tatsächlich ersetzt. Beim Abschalten kann die zuletzt gezeichnete Ansicht noch bis zur nächsten Aktualisierung erscheinen. Am iPhone führt ein Tipp auf den Widget-Inhalt ab Build 10 auch aus einem Vollbildchart oder dem Raster direkt zu „Siri & CarPlay“. „Fertig“ bringt dich zur bisherigen Ansicht zurück. Das Widget gehört zur signierten iPhone-App und nutzt die vorhandene Kopplung im Schlüsselbund. Es legt weder Zugangsschlüssel noch die Watchlist in der Widget-Zeitleiste ab. Beim Wechsel der Kopplung sind neue Freigaben nötig.

**Bei Problemen.** Zeigt das Widget „Keine Auswahl“, prüfe „Widget-Titel“ und „Kurs im Blick“ in der iPhone-App. Bei „Mac offline“ prüfe Tailscale und den Zugriff vom iPhone auf den Mac. Bei „Titel fehlt“ wähle einen noch vorhandenen Titel. „Beide Apps aktualisieren“ heißt, dass die Antwort des Macs nicht zur App passt. „Wartet auf die TWS“ erscheint, wenn der Mac nach einem Neustart noch nicht alle Positionen hat. Falls die App einen Lesefehler im Schlüsselbund meldet, tippe zuerst auf „Einstellungen erneut laden“. Nur bei einem anhaltenden Fehler kannst du „Siri und Widget zurücksetzen“ wählen. Damit löschst du nach Bestätigung nur die Freigaben, die Auswahl und die Sprechnamen für diese Funktionen. Die Mac-Kopplung bleibt erhalten.

Die Integration verwendet Siri und ein kleines Widget. Sie benötigt kein zusätzliches CarPlay-App-Symbol und keine eigene Fahrzeugkopplung mit dem Mac. Siehe auch [Apple zu Siri im Auto](https://support.apple.com/de-de/guide/iphone/iph0aa8c80e6/ios), [Widgets in CarPlay](https://support.apple.com/de-de/guide/iphone/iphb4d6a0bbb/ios) und [Aktualisierungsgrenzen für Widgets](https://developer.apple.com/documentation/widgetkit/keeping-a-widget-up-to-date).

### Einen Chart lesen

- Tippe oben auf das Symbol, um im Chart zu einem anderen Titel zu wechseln. Die App merkt sich pro Symbol das zuletzt erfolgreich geladene Intervall, solange der Chart im Verlauf ist.
- Über die Pfeile unter dem Chart wechselst du innerhalb deiner Liste und behältst das Intervall. Auf der Tastatur funktionieren **⌘←** und **⌘→**. Die Auswahl oben ist auch im Vollbild verfügbar.
- Wähle beim Stift und Lineal **Kursänderung messen** und tippe nacheinander auf zwei Kerzen. Die Differenz bezieht sich auf ihre Schlusskurse in Tippreihenfolge. Bei positivem Startkurs erscheint auch die prozentuale Änderung. Die Zahl der Intervalle zählt die vorhandenen Kerzenabstände über Handelspausen hinweg. **Fertig** beendet die Messung.
- Für eine **Preislinie** tippe einmal auf die gewünschte Höhe. Für eine **Trendlinie** tippe auf Anfang und Ende bei zwei verschiedenen Kerzen. Das Gerät rundet auf den kleinsten Kursschritt. Die Linien gehören zum Symbol und Intervall. Im Werkzeugmenü kannst du die letzte Linie entfernen oder einzelne **Zeichnungen** löschen. Trendlinien benötigen beide Kerzen in der geladenen Historie.
- Verschiebe den Chart mit einem Finger und zoome mit zwei Fingern oder mit den Tasten − und +. Der Doppelpfeil öffnet das Vollbild. Auf dem iPad kann die Taste links oben zusätzlich die Seitenleiste ausblenden.
- Tippe auf eine Kerze, um Eröffnung, Hoch, Tief und Schluss samt Börsenzeit abzulesen. Streiche bei aktiver Markierung über die Reihe, um weitere Kerzen zu prüfen. Am rechten Rand der Bedienleiste geht es zurück zur neuesten Kerze. Doppeltippen setzt den Ausschnitt und die Vergrößerung zurück.
- Über die Schieberegler kannst du Kerzen oder Linie wählen, Volumen und Mac-Indikatoren einblenden und EMA 20, SMA 50 oder RSI 14 lokal ergänzen. Gleichnamige Mac-Indikatoren haben Vorrang. Lokal berechnete Werte stützen sich auf höchstens 360 Kerzen und können bei längerer Historie am Mac abweichen. Die Kursspanne bezieht sich auf den sichtbaren Ausschnitt.
- Unter dem Zahnrad findest du Erscheinungsbild, Sortierung, Tagesverläufe, **Bildschirm anlassen** und die Mac-Verbindung. Diese Einstellungen ändern nichts an der Mac-Ansicht. Mit einer externen Tastatur öffnet **⌘F** die Suche.

## Welche Daten erscheinen?

- Alle benutzerdefinierten Watchlist-Gruppen des Macs, auch zugeklappte, sowie die Gruppe **Am Mac geöffnet**. Identische Symbole werden in „Alle Symbole“ zusammengefasst. Zugangsdaten und Alarmnotizen bleiben am Mac.
- **Depot** übernimmt bei Freigabe die Kurszeilen aus der Mac-Watchlist. Die Liste zeigt Titel, Kurse und Tagesänderung. Stückzahlen, Einstandskurse, Gewinn und Verlust sowie Kontodaten werden nicht übertragen. Futures lassen sich nach Kontraktmonat unterscheiden. Bei Optionen steht wie am Mac der Basiswert in der Liste. Ein Titel aus dem Depot erscheint auf jedem freigegebenen Gerät nur einmal in der Standardansicht. Er bleibt in eigenen Gruppen auffindbar. Bei leerem Depot entfällt der Abschnitt. Startet der Mac ohne TWS neu, steht unter Depot „Depot wartet auf die TWS“. Gruppe, Auswahl und gespeicherte Charts bleiben, und mit der TWS geht es von selbst weiter. Entziehst du die Freigabe, löscht die App die Depot-Charts beim nächsten Abruf.
- Die acht Kerzengrößen von `1m` bis `1W`, mit bis zu 360 Kerzen, Volumen und passenden Linienindikatoren des geöffneten Mac-Charts. Für die Watch liefert der Mac bis zu 56 Kerzen ohne Studien. Die App zeigt Börsenzeiten bei den Kerzen und Ortszeit beim letzten Abruf.
- Bei gleicher Auswahl bevorzugt der Mac bereits offene Charts. Andere Intervalle lädt er über seine bestehende Verbindung, ohne das sichtbare Raster zu ändern. Für Einzelabrufe sind bis zu sechs zusätzliche Datenreihen verfügbar. Das Raster fragt nur die sichtbare Seite in einem Abruf ab und erhält bis zu 56 Kerzen je Titel. Der Mac startet die nötigen Reihen schrittweise und nutzt für Raster höchstens 16 zusätzliche Reihen. Zusammen mit den lokalen Fenstern gilt die gemeinsame Grenze von 32. Formeln zählen je Ticker. Lokale Fenster haben Vorrang. Bei Platzmangel können Kacheln leer bleiben. Nach 45 Sekunden ohne Nachfrage gibt der Mac diese Reihen wieder frei.
- Während die Ansicht aktiv ist, aktualisieren die Apps etwa alle vier Sekunden, die Watch etwa alle zehn Sekunden. „Stand“ mit Uhrzeit bezeichnet den letzten erfolgreichen Abruf. Verzögerte, fehlende oder veraltete Kurse sind gesondert markiert. Der Zeitstempel allein sagt nichts über die Handelssitzung aus.
- Bei Verbindungsverlust bleiben die letzte Liste und auf iPhone und iPad bis zu zwölf Charts im lokalen Cache, solange das System ihn behält. Watch und Apple TV behalten den letzten Chart. **Gespeichert** oder **Offline** kennzeichnet diesen Stand. Ein neuerer Listenabruf ändert das Alter des gespeicherten Charts nicht. Auf iPhone und iPad öffnet der Hinweis **Gespeicherter Stand** die Fehlerdetails.

## Zugriff verwalten

Ein Code gilt fünf Minuten, höchstens fünf Fehlversuche und genau eine erfolgreiche Kopplung. Der Mac speichert die Einstellung zum Wachhalten, den Gerätetyp ohne Namen sowie Prüfsummen der Tailscale-Identität und der zufälligen Geräteschlüssel in `~/Library/Application Support/kerzen-watch/mobil.json`. iPhone, iPad und Apple TV speichern den Schlüssel im lokalen Schlüsselbund. [WatchConnectivity](https://developer.apple.com/documentation/watchconnectivity/transferring-data-with-watch-connectivity) überträgt die angeforderten Kursdaten, eine gekürzte Liste und die dazugehörigen Favoriten. Mac-Adresse und Schlüssel bleiben auf dem iPhone.

- **Ein Gerät entfernen** geht über das Zahnrad auf iPhone und iPad oder das Monitorsymbol auf Apple TV und „Von diesem Mac trennen“. Das löscht die lokale Verbindung, die gespeicherten Kurse, persönliche Favoriten und lokale Zeichnungen. Bei einem Wechsel zu einer neuen Kopplung gilt das ebenfalls. Am Mac bleibt die alte Kopplung stehen, bis du sie dort trennst.
- **Ein verlorenes Gerät sperren** geht am Mac über **⌘⇧K → Geräte verwalten → Trennen**. Der Zugriff endet sofort, die übrigen Geräte behalten Nummer und Depotfreigabe. Beim nächsten Kontakt löscht das Gerät auch Zeichnungen, Favoriten, Verlauf und die Siri-Auswahl. Ein ausgeschaltetes Gerät behält sie bis dahin. Zum einzelnen Trennen muss der Zugriff am Mac laufen.
- **Alle Schlüssel sperren** geht über **⌘⇧K → Alle trennen** und die Bestätigung. Danach braucht jedes Gerät einen neuen Code. Auch hier löscht jedes Gerät seine lokalen Daten, sobald es den Mac wieder erreicht.
- **Höchstens 16 Geräte** sind gleichzeitig möglich. Ein getrenntes Gerät macht seinen Platz und seine Nummer frei.
- **App beenden** stoppt die private Freigabe. Nach erfolgreicher Kopplung nimmt die Mac-App sie beim nächsten normalen Live-Start wieder auf. Bei getrennter Tailscale-Verbindung versucht sie es nach 30 Sekunden erneut. Die App meldet dich nicht bei Tailscale an und schaltet es nicht eigenständig ein.

## Wenn die Verbindung fehlt

kerzen-watch verwendet im privaten Tailscale-Netz HTTPS auf TCP-Port 8443. Dafür brauchst du keine Portweiterleitung am Router. Ein getrennter Port ermöglicht eine Freigabe für genau diese App, auch wenn am Mac schon ein anderer Dienst auf Port 443 läuft. Eine [Tailscale-Netzwerkregel](https://tailscale.com/docs/reference/syntax/grants) kann den Zugriff auf einen Port beschränken, aber keine einzelnen URL-Pfade darauf auswählen.

| Anzeige | Was hilft |
| --- | --- |
| Kein Eintrag in den Einstellungen | Live-Fenster vergrößern oder **⌘⇧K** verwenden. Bei Datei- und Testcharts sowie während eines Mitschnitts ist die Freigabe deaktiviert. |
| Tailscale ist nicht verbunden | Tailscale auf beiden Geräten öffnen und das Konto prüfen. Bei der Watch zuerst die iPhone-App öffnen. |
| Zeitüberschreitung trotz erfolgreichem Tailscale-Ping | Ein Ping prüft den Zugang zu TCP-Port 8443 nicht. In der Tailscale-Verwaltung unter „Access controls“ prüfen, ob das konkrete Anzeigegerät den Mac auf `tcp:8443` erreichen darf. Bei eingeschränkten Netzen genügt eine [gezielte Freigabe](https://tailscale.com/docs/reference/syntax/grants) pro Gerät. Für die Watch zählt das iPhone als Quelle. Danach bei Bedarf am Mac einen neuen Einmalcode erzeugen. |
| Port belegt | `tailscale serve status` prüfen. Port 443 kann anderweitig verwendet werden. Die App benötigt einen freien privaten HTTPS-Port 8443 und den lokalen Loopback-Port 39181. Sie überschreibt keine fremde Regel. |
| Code ungültig | Am Mac einen neuen Code erzeugen und das Kopplungsfenster offen lassen. Führende Nullen mit eingeben. |
| Kurse da, Depot fehlt | Die eigene Gerätenummer unter **Mac-Verbindung** prüfen. Am Mac ab Build 7 unter **⌘⇧K → Depot teilen** diese Nummer freigeben und die TWS-Verbindung prüfen. In der App auf **Alle** oder **Alle Symbole** zurückschalten. |
| Mac erreichbar, Kurse fehlen | Im Mac-Fenster die TWS-Verbindung, Marktdatenrechte und den Status des Symbols prüfen. Bei belegten Chartplätzen am Mac einen Chart schließen oder ein dort bereits geöffnetes Intervall wählen. |

## Entwicklung und Tests

Das Xcode-Projekt liegt fertig im Repository. Nach Änderungen an den Targets oder Dateipfaden mit `xcodegen generate --spec apple/project.yml` erneuern. Die Apple-Icons lassen sich mit `swift scripts/app-icon.swift --apple` erzeugen.

```sh
cargo test --locked --workspace
swift test --package-path apple
scripts/check-apple.sh
```

Der letzte Befehl kompiliert die Gerätefassungen ohne Signatur. Für lokale Simulatoren gibt es einen getrennten Testserver. Im Projektordner ausführen und in Xcode die Debug-App mit dem Startargument `-LocalMacTest` aufrufen. Nur Debug-Builds im Simulator erkennen die ausgegebene Testadresse. Der Server verwendet erfundene Kurse, Port 39182 auf Loopback und ein temporäres Geräteverzeichnis. Zum Beenden die Markierungsdatei verschieben oder den Prozess stoppen. Spätestens nach 30 Minuten endet er selbst.

```sh
mkdir -p target
touch target/simulator-active
KW_SIMULATOR_TEST="$PWD/target/simulator-active" cargo test --locked -p kerzen-watch -- --ignored --nocapture mobile_simulator
```

Auf dem Apple TV übernimmt die sichtbare Rasterseite die Abfrage direkt. Bei einer vorhandenen Kopplung mit gespeicherter Watchlist öffnet das Xcode-Startargument `-tv.startGrid 4 -tv.startInterval 1d` das Tagesraster direkt. Als Größen sind 3 und 4 zulässig. Der Startparameter ändert weder die Kopplung noch die freigegebenen Gruppen. `-tv.startGrid 0` startet ohne die gemerkte Ansicht in der Übersicht.

Für eine Watch ohne gekoppelten iPhone-Simulator das Schema `KerzenWatch` im Watch-Simulator mit `-LocalWatchTest` starten. Die Debug-Vorschau enthält erfundene Depotkurse. Die zusätzlichen Startargumente `-PreviewDetail` oder `-PreviewFullChart` öffnen den Chart oder das Vollbild direkt. `-PreviewWristDown` zeigt die Ansichten wie bei gesenktem Handgelenk.

Für die Bedienprüfungen in einem weiteren Terminal den aktuellen lokalen Testcode als `TEST_RUNNER_KW_SIMULATOR_CODE` an `xcodebuild test` übergeben. Schema `Kerzen` mit iPhone- oder iPad-Simulator prüft Kopplung, Favoriten, Gesten, Raster, Messungen, Linien, Vollbild, Marktansicht und erneutes Öffnen. Schema `KerzenTV` mit tvOS-Simulator prüft die Fernbedienung, beide Rastergrößen, Fokus, Fadenkreuz, Suche, Seitenwechsel, Gruppen, Intervalle und die Rückkehr vom Home-Bildschirm zum 4×4-Tagesraster. Mit einer bestehenden Testkopplung wiederholt `TEST_RUNNER_KW_SIMULATOR_RESUME=1` gezielt zweimal den Wechsel zum Home-Bildschirm und zurück. Die erste Testkopplung des lokalen Servers erhält zusätzlich zwei simulierte Depotwerte. Schema `KerzenWatch` startet seine lokale Vorschau selbst und prüft Filter, Favoriten, Vollbild, Digital Crown und Kerzenwerte. Mit `TEST_RUNNER_KW_SIMULATOR_SHOTS=1` sichert der Test Bilder mit Testkursen im Xcode-Ergebnis. Für einen frischen Simulator jeweils den nächsten Testcode verwenden. Niemals einen echten Code als Testvariable setzen.

Der Inhalt der Markierungsdatei stellt den laufenden Testserver um: leer ist der Normalbetrieb, `depot` ergänzt mit `OMIKRON` einen Wert, der nur im Depot steht, `depot-wartet` spielt einen Mac ohne geladene Positionen, und `trennen N` trennt Gerät N. `testDepotWaitsAfterMacRestart` und `testWallWaitsForDepot` brauchen dafür den vollen Pfad der Datei als `TEST_RUNNER_KW_SIMULATOR_FLAG`; ohne ihn werden sie übersprungen.

Ab Xcode 27 prüft auf einem iOS-27-Simulator `testSpokenIntents` die Systemaufrufe und Symbolabfragen mit App Intents Testing. `testCarPlay` prüft die Einstellungen und die Ansage mit stummgeschalteter Testwiedergabe. Für den Widget-Abruf und die Sprachabfrage nach Prozessende in `testSpokenNames` den lokalen Testdienst auch ohne Startargument freischalten. Dazu nur für diese Debug-Simulation `OTHER_SWIFT_FLAGS='$(inherited) -D KW_WIDGET_TEST'` setzen. Das Widget auf dem Home-Bildschirm platzieren, in der Test-App freigeben und mit `TEST_RUNNER_KW_SIMULATOR_WIDGET=1` den separaten Test `testWidgetReload` ausführen. Nach der Freigabe und dem Abschalten des Testdienstes prüft `testSpeechOffline` mit `TEST_RUNNER_KW_SIMULATOR_OFFLINE=1` die Absage bei fehlender Verbindung. Für die Endkontrolle mit CarPlay Simulator und dem geparkten Fahrzeug zusätzlich Sprache, Sperrzustand, Mobilfunk über Tailscale, laufende Navigation und unterbrochene Mac-Verbindung prüfen.

Für den Offline-Test nach `testPersonalWorkspace` den lokalen Testserver beenden und auf demselben iPhone-Simulator `TEST_RUNNER_KW_SIMULATOR_OFFLINE=1` mit `-only-testing:PhoneTests/PhoneTests/testCachedChartsWhenMacUnavailable` verwenden. Der Test prüft den letzten Chart, das Zeitintervall und den Offline-Hinweis. Das Netzwerk der echten Geräte bleibt dabei aktiv.

**Optionaler privater HTTPS-Test** bei bereits verbundenem Tailscale und beendeter Mac-App. Der folgende Test startet kurz den realen privaten Serve-Zugang, koppelt einen Swift-Testclient mit einem temporären Schlüssel und prüft beide Datengrößen. Er verwendet ausschließlich Testkurse. Er ändert den Anmeldestatus von Tailscale nicht.

```sh
mkdir -p target
swiftc -parse-as-library -swift-version 6 apple/Shared/*.swift apple/Integration/Smoke.swift -o target/kerzen-smoke
KW_TAILNET_CLIENT="$PWD/target/kerzen-smoke" cargo test --locked -p kerzen-watch -- --ignored --nocapture mobile_tailnet
```
