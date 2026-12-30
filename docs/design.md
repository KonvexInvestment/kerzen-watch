# Gestaltung von kerzen-watch

Gilt für Mac, Windows, iPhone, iPad, Apple Watch, Apple TV und Widget. Die Werte stehen in `crates/kw-render/src/color.rs` (`Palette`), `crates/kw-core/src/ui.rs` und `apple/Viewer/Design.swift` (`Ink`, `Space`). Das Kurswidget hat dieselben Werte als `CardInk` in `apple/Drive/CourseCard.swift`, weil es den Ordner Viewer nicht enthält. Neue Ansichten verwenden diese Rollen, keine eigenen Farbwerte.

## Leitgedanke

**Auf dem Schwarz leuchtet nur der Kurs.** Kerzen, Kurse und Änderungen tragen Farbe. Alles andere ist Text in drei Graustufen auf dem Grund.

1. **Ein Grund.** Im Schwarz liegen Chart, Leisten, Menüs und Dialoge auf `#000000`. Bereiche trennt ein Abstand oder eine Haarlinie, nicht ein zweites Schwarz.
2. **Auswahl ist grau, Fokus ist blau.** Gewählte Reiter, Zeilen und Werkzeuge haben eine graue Fläche und hellen Text. Der Akzent gehört dem Fokus, eingeschalteten Schaltern, Links und der einen Hauptaktion einer Ansicht.
3. **Ruhe vor Rahmen.** Schaltflächen haben im Ruhezustand keine Fläche. Listen liegen direkt auf dem Grund. Karten gibt es nur, wo ein Inhalt für sich steht.
4. **Einmal reicht.** Jede Angabe und jede Aktion steht je Ansicht an einer Stelle.
5. **Klartext.** Beschriftungen sagen, was passiert. Fachkürzel stehen höchstens als Zusatz.

## Farben

| Rolle | Schwarz | Standard (Mac, Windows) | Hell (iPhone, iPad) | Verwendung |
| --- | --- | --- | --- | --- |
| Grund | `#000000` | `#0E1014` | `#FFFFFF` | Chart und Ansichten |
| Leisten | `#000000` | `#13161B` | `#FFFFFF` | Kopf-, Werkzeug- und Watchlist-Leiste |
| Menüs | `#000000` | `#171A20` | System | Menüs, Dialoge, Hinweise |
| Fläche | `#121316` | – | `#F3F4F6` | Bedienelemente und Karten der Apple-Apps |
| Haarlinie | `#1F2126` | `#262A31` | `#DFE2E7` | Trennung von Bereichen und Zeilen |
| Kante | `#34373D` | `#353B45` | – | Menüs, Dialoge, Eingabefelder |
| Hover | `#16181B` | `#20242B` | – | Zeiger über Zeile oder Schaltfläche |
| Auswahl | `#24272C` | `#2B3039` | `#E6E9EE` | gewählter Reiter, aktive Zeile |
| Text stark | `#F5F6F8` | `#F1F3F6` | `#111318` | Kurse, Titel, Auswahl |
| Text | `#9AA0A9` | `#A3A9B4` | `#59616D` | Beschriftungen, Achsen |
| Text zurück | `#6B7079` | `#727985` | `#858C97` | Hinweise, Tastenkürzel, Gesperrtes |
| Akzent | `#8BB1FF` | `#8BB1FF` | `#1F5FD0` | Fokus, Schalter an, Links, Hauptaktion |
| Steigt | `#33D3AA` | `#33D3AA` | `#00755A` | Kerzen und Änderungen |
| Fällt | `#FF687F` | `#FF687F` | `#BC2447` | Kerzen und Änderungen |
| Warnung | `#FFB74D` | `#FFB74D` | `#944B00` | veraltet, verzögert, offline |

Text erreicht auf jedem Grund mindestens 4,5 : 1, zurückgenommener Text 3 : 1. Der Test `text_is_readable_on_every_ground` prüft das für Mac und Windows. Eine Richtung zeigt neben der Farbe immer auch das Vorzeichen.

## Schrift

- **Apple:** Systemschrift ohne gerundete Variante. Kurse und Zahlen stehen in Tabellenziffern (`monospacedDigit`). Gewichte: `semibold` für Kurs und Titel, `medium` für Bedienelemente, `regular` für den Rest.
- **Mac und Windows:** Inter für Bedienung und Namen (`Face::Title`, `Body`, `Button`, `Caption`, `Tool`), Fira Mono für Preise, Achsen und Eingaben (`Face::Mono`).
- Je Ansicht höchstens drei Größen. Der Kurs ist die größte.

## Maße

- Abstände in Vielfachen von 4: 4, 8, 12, 16, 24.
- Radien auf dem Mac: Bedienelement 7, Zeile 6, Menü 12. Apple: Bedienelement 10, Karte 14.
- Trefferflächen: mindestens 44 pt auf iPhone und iPad, 40 pt auf der Watch.

## Bausteine

| Baustein | Mac und Windows | Apple |
| --- | --- | --- |
| Schaltfläche | `ui::button` mit `Control::{Quiet, Selected, Primary, Danger, Disabled}` | Text oder Symbol ohne Rahmen, Auswahl mit `Ink.selected` |
| Eingabefeld | `ui::field` | `panel(radius: Space.controlRadius)` |
| Menü, Dialog | `ui::popup`, Zeilen mit `ui::menu_row` | Systemmenü, Sheet auf `Ink.base` |
| Schalter | `ui::switch` | `Toggle` |
| Kursänderung | Text in Kursfarbe, ohne Kasten | Text in Kursfarbe, ohne Kasten |

## Sprache

- Kurze, vollständige Wörter: „Vor- und Nachbörse“, „Vortageshoch“, „Verzögert“.
- Eine Aktion heißt überall gleich: „Alarm anlegen“ führt zu „Alarm angelegt“.
- Leere Ansichten sagen, wie sie sich füllen. Fehler sagen, was zu tun ist.
- Satzschreibung, keine Großbuchstaben als Gestaltung, keine Punktketten aus mehr als zwei Angaben.
