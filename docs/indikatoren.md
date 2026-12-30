# Indikatorenbibliothek

Wähle die gewünschte Chartzelle und öffne **Indikatoren** in der Kopfleiste. Am Mac geht das auch mit `⌘ I`, unter Windows mit `Strg + I`. Die Bibliothek bleibt nach der Auswahl offen, sodass du mehrere Indikatoren nacheinander hinzufügen kannst.

## Zwei gleitende Durchschnitte im selben Chart

1. Tippe `sma 50` und drücke `Enter`. Die erste Linie erscheint im Chart.
2. Klicke in der SMA-Zeile auf die Zahl **50**. Gib `200` ein und wähle **Zusätzlich hinzufügen**. Mit **Übernehmen** würdest du die bestehende Linie ändern.
3. Unter **Aktiv** stehen beide Perioden einzeln. Ein Klick auf die Zeile **SMA 50** entfernt nur diese Linie. Auch das `×` in der Chartlegende entfernt genau einen Eintrag.

**Alle** und die Kategorien zeigen pro Indikatorart die erste aktive Variante oder die Standardwerte. Der Schalter am Zeilenende zeigt, ob sie im Chart ist. Laufen mehrere Varianten, steht das dabei, und der Schalter schaltet sie zusammen aus. Stehen Zahlen in der Suche, gilt die genaue Eingabe. Über den Stern merkst du dir eine Art für **Favoriten** in allen Fenstern. Die Auswahl der einzelnen Charts bleibt dabei unverändert.

### Tastatur

| Taste | In der Liste | Bei den Parametern |
| --- | --- | --- |
| `↑` und `↓` | Eintrag auswählen | Wert um einen Schritt ändern |
| `Tab` und `Umschalt + Tab` | Filter wechseln | Zum nächsten oder vorherigen Feld springen |
| `→` | Parameter öffnen, falls vorhanden | Zum nächsten Feld springen |
| `Enter` | Angezeigte Variante hinzufügen oder entfernen | Werte übernehmen |
| `Umschalt + Enter` | Stern setzen oder entfernen | Weitere Variante hinzufügen |
| `Esc` | Bibliothek schließen | Zurück zur Liste, Änderungen verwerfen |

Mit dem Mausrad, dem Trackpad oder den Pfeilen unten blätterst du durch die Liste. `Pos1` und `Ende` springen an den Anfang und das Ende der Treffer. `Entf` oder das `×` im Suchfeld leert die Suche. Mit **Standard** setzt du alle Felder des offenen Editors zurück. Erst die Bestätigung ändert den Chart.

## Verzeichnis

Die Befehle in den Tabellen enthalten die Standardwerte. Du kannst im Symbolfeld auch nur das Kürzel mit Schrägstrich eintippen, etwa `/rsi`. In der Bibliothek ist der Schrägstrich optional. Für Dezimalzahlen funktionieren Punkt und Komma, etwa `/bb 20 2,5`. Die Angaben beziehen sich auf Kerzen der aktuellen Zeiteinheit. Auch bei Heikin-Ashi rechnet die App mit den ursprünglichen Kursen.

### Trend

| Indikator | Befehl | Anzeige und Berechnung |
| --- | --- | --- |
| SMA | `/sma 20` | Einfaches Mittel der letzten 20 Schlusskurse im Chart. |
| EMA | `/ema 20` | Exponentiell gewichtetes Mittel ab dem ersten Schlusskurs. |
| WMA | `/wma 20` | Linear steigende Gewichte von 1 für den ältesten bis 20 für den neuesten Schlusskurs. |
| HMA | `/hma 20` | [Hull-Durchschnitt](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/hull-moving-average-hma) aus gewichteten Durchschnitten. Halbe Periode und Quadratwurzel der Periode werden auf ganze Kerzen gerundet. |
| DEMA | `/dema 20` | Zweimal die EMA minus die EMA dieser Durchschnittslinie. |
| Supertrend | `/st 10 3` | [Trendlinie](https://tradingcompendium.com/en/technical-indicators/supertrend-indicator) mit ATR-Periode und Faktor. Sie beginnt oben und wechselt die Seite, wenn der Schlusskurs die laufende Grenze überschreitet oder unterschreitet. |
| ADX und DMI | `/adx 14` | [Trendstärke nach Wilder](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-indicators/average-directional-index-adx) mit +DI und −DI in einem eigenen Bereich. Bei 14 Perioden stehen die Richtungslinien nach 14 Kursänderungen und der ADX nach 27 zur Verfügung. |
| Ichimoku | `/ichi 9 26 52 26` | [Tenkan, Kijun, Senkou B und Versatz](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/ichimoku-cloud). Die Wolke zwischen Senkou A und B steht 26 Kerzen weiter rechts, die Schlusskurslinie Chikou 26 weiter links. Die Legende folgt der angezeigten Position. |
| Parabolic SAR | `/sar 0.02 0.2` | [Punkte über oder unter den Kerzen](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/parabolic-sar). Der erste Wert setzt Start und Schritt der Beschleunigung, der zweite die Obergrenze. Die ersten beiden Schlusskurse bestimmen die Startrichtung. |

### Momentum

Alle acht Indikatoren erscheinen unter dem Chart.

| Indikator | Befehl | Bedeutung |
| --- | --- | --- |
| RSI | `/rsi 14` | Relative Stärke nach Wilder mit Hilfslinien bei 30 und 70. |
| MACD | `/macd 12 26 9` | Schnelle EMA minus langsame EMA. Der dritte Wert glättet die Signallinie. Das Histogramm zeigt den Abstand von MACD und Signal. |
| Stochastik | `/stoch 14 3 3` | [Spanne, Glättung von %K und Periode für %D](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-indicators/stochastic-oscillator-fast-slow-and-full). %K beruht auf der Lage des Schlusskurses zwischen Tief und Hoch. |
| StochRSI | `/stochrsi 14 14 3 3` | RSI-Periode, Spanne der RSI-Werte, Glättung von %K und Periode für %D. Skala von 0 bis 100. |
| CCI | `/cci 20` | [Abweichung des typischen Preises](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-indicators/commodity-channel-index-cci) von seinem Mittel. Die Hilfslinien liegen bei −100 und +100. |
| Rate of Change | `/roc 12` | Prozentuale Änderung gegenüber dem Schlusskurs vor 12 Kerzen. Bei einem Ausgangskurs von null bleibt der Wert leer. |
| Momentum | `/mom 10` | Differenz zum Schlusskurs vor 10 Kerzen in Preiseinheiten. |
| Williams %R | `/wr 14` | Position des Schlusskurses in der Hoch-Tief-Spanne auf einer Skala von −100 bis 0. |

### Volatilität

| Indikator | Befehl | Anzeige und Berechnung |
| --- | --- | --- |
| Bollinger-Bänder | `/bb 20 2` | SMA und zwei Bänder im Abstand des angegebenen Vielfachen der Standardabweichung. |
| Average True Range | `/atr 14` | Nach Wilder geglättete Handelsspanne einschließlich Kurslücken, separat unter dem Chart. |
| Donchian-Kanal | `/dc 20` | Mitte, höchstes Hoch und tiefstes Tief der letzten 20 Kerzen einschließlich der laufenden Kerze. |
| Keltner-Kanal | `/kc 20 10 2` | [Mittlere EMA mit zwei ATR-Bändern](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/keltner-channels). Die Werte bestimmen EMA-Periode, ATR-Periode und Faktor. |
| Standardabweichung | `/std 20` | Streuung der Schlusskurse im eigenen Bereich. Wie für Bollinger wird die Varianz durch die Anzahl der Kerzen geteilt. |

### Volumen

| Indikator | Befehl | Anzeige und Berechnung |
| --- | --- | --- |
| Volumen | `/vol` | Balken je Kerze unten in der Kursfläche. Bei neuen Charts eingeschaltet. |
| VWAP | `/vwap` | Volumengewichteter typischer Preis seit Sitzungsbeginn. Die Sitzung beginnt für Aktien und Indizes um Mitternacht in Börsenzeit und für Futures um 17 Uhr in Chicago. Nur intraday. |
| Volumenprofil | `/vp 24` | Volumen der sichtbaren Kerzen auf 24 Preiszeilen am rechten Chartrand verteilt. |
| VWMA | `/vwma 20` | Volumengewichtetes Mittel der Schlusskurse über ein rollierendes Fenster. |
| On-Balance Volume | `/obv` | Beginnt bei null. Steigende Schlusskurse addieren das Volumen, fallende ziehen es ab. |
| Money Flow Index | `/mfi 14` | [Verhältnis positiver und negativer Geldflüsse](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-indicators/money-flow-index-mfi). Bei negativen Preisen verwendet die App den Betrag des typischen Preises für die Gewichtung. |
| Chaikin Money Flow | `/cmf 20` | [Volumengewichtete Lage des Schlusskurses](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-indicators/chaikin-money-flow-cmf) in jeder Kerze. Eine Kerze ohne Spanne trägt keinen gerichteten Geldfluss bei. |
| Accumulation/Distribution | `/adl` | Laufende Summe des Geldflusses nach Chaikin. |
| Relatives Volumen | `/rvol 20` | Volumen der aktuellen Kerze im Verhältnis zum Durchschnitt der **vorigen** 20 Kerzen. |

OBV, MFI, CMF, A/D und RVOL erhalten eigene Bereiche. Fehlen im sichtbaren Abschnitt Volumendaten, weist die Legende darauf hin. Ein bereits berechneter VWAP kann seinen Stand aus dem bisherigen Sitzungsverlauf behalten.

### Kursmarken

| Indikator | Befehl | Anzeige im Chart |
| --- | --- | --- |
| Pivot-Hochs und -Tiefs | `/piv 10 10` | Kerzen links und rechts zur Bestätigung eines lokalen Extremums. Die Marke steht erst nach den rechten Kerzen fest. |
| TD Sequential | `/td` | Setup, Countdown und TDST-Linien an den Kerzen. |
| Jahreseröffnungen | `/yo` | Eröffnung der ersten Tageskerze pro Jahr aus der Live-Datenquelle. |

## Anzeige und Speicherung

- Die Legende zeigt die Werte am Fadenkreuz in der Farbe der jeweiligen Kurve. Ohne Fadenkreuz gilt die letzte Kerze. Beim MACD folgen auf den Wert der Hauptlinie die Signallinie und das Histogramm.
- Pro Chart sind bis zu acht Einträge möglich. Das Volumen und jede zusätzliche Variante zählen jeweils als ein Eintrag. Varianten derselben Art teilen sich ihren Bereich.
- Bei wenig Platz zeigt der Chart die separaten Bereiche in der Reihenfolge der Auswahl. Die übrigen Werte stehen in der Legende. Ziehe das Fenster höher, um weitere Bereiche zu sehen.
- Vor dem ersten vollständigen Berechnungsfenster kann eine Linie fehlen. Die Stochastik und Williams %R bleiben auch bei einer Spanne von null leer. Der typische Preis ist das Mittel aus Hoch, Tief und Schluss.
- Die Auswahl bleibt bei einem Wechsel von Symbol oder Kerzengröße erhalten. Die App speichert sie für jede Live-Chartzelle in `zuletzt.txt` und die gemeinsamen Favoriten in `einstellungen.txt`.

