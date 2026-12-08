//! Volumen und Indikatoren (Paket „Volumen und Indikatoren“), rein.
//!
//! Ein Chart (eine Zelle im Raster) hat eine Auswahl von höchstens
//! [`MAX_INDICATORS`] Indikatoren. Sie bleibt beim Wechsel von Symbol oder
//! Kerzengröße und steht je Zelle in `zuletzt.txt` ([`Indicator::word`]).
//!
//! - **Wo:** [`Place::Price`] im Chart auf der Preisskala (SMA, EMA, VWAP,
//!   Bollinger), [`Place::Volume`] als halbtransparente Balken unten in der
//!   Kerzenfläche ohne eigene Achse, [`Place::Pane`] in einer eigenen
//!   Fläche unter dem Chart mit eigener Werteachse (RSI, ATR).
//! - **Formeln wie bei TradingView**, damit die Werte vergleichbar sind:
//!   SMA über die Schlusskurse; EMA mit `α = 2 / (n + 1)`, begonnen mit der
//!   SMA der ersten `n` Schlusskurse; Bollinger als SMA ± `k` mal
//!   Standardabweichung der Grundgesamtheit (geteilt durch `n`); RSI und
//!   ATR nach Wilder (gleitender Mittelwert mit `α = 1 / n`, begonnen mit
//!   der SMA der ersten `n` Werte); VWAP über `(H + L + C) / 3` mal Volumen
//!   ab Sitzungsbeginn ([`SessionRule`]).
//! - **Inkrementell** ([`IndicatorSet::update`] mit [`Change`]): Bei einer
//!   laufenden Kerze ([`Change::LastBar`]) wird nur der letzte Wert neu
//!   gerechnet, bei einer neuen ([`Change::Appended`]) die beiden letzten.
//!   Jeder Wert hängt nur vom Stand der Kerze davor und einem Fenster von
//!   Kerzen ab; so ist das Ergebnis genau das einer vollen Rechnung.
//! - **Ohne Wert** ist `f64::NAN`: vor der Einschwingzeit, VWAP ohne
//!   Volumen in der Sitzung und VWAP bei Tages- und Wochenkerzen.

use std::fmt;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::bar::{Bar, BarSize, Change};
use crate::instrument::InstrumentKind;

/// Höchstens so viele Indikatoren je Chart.
pub const MAX_INDICATORS: usize = 8;
/// Längste Periode.
pub const MAX_PERIOD: u32 = 1000;
/// Breite der Bollinger-Bänder in Zehnteln der Standardabweichung:
/// 0,1 bis 10.
pub const MAX_BAND_TENTHS: u32 = 100;

/// Ein Indikator mit seinen Parametern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Indicator {
    /// Volumen als Balken unten in der Kerzenfläche.
    Volume,
    /// Einfacher gleitender Durchschnitt über `n` Schlusskurse.
    Sma(u32),
    /// Exponentieller gleitender Durchschnitt.
    Ema(u32),
    /// Volumengewichteter Durchschnittspreis ab Sitzungsbeginn.
    Vwap,
    /// Bollinger-Bänder: Periode und Breite in Zehnteln der
    /// Standardabweichung (`Bollinger(20, 20)` = 20 Kerzen, 2,0).
    Bollinger(u32, u32),
    /// Relative Stärke nach Wilder, 0 bis 100.
    Rsi(u32),
    /// Average True Range nach Wilder, in Preis.
    Atr(u32),
}

/// Wo ein Indikator steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Im Chart auf der Preisskala.
    Price,
    /// Unten in der Kerzenfläche, eigene unsichtbare Skala.
    Volume,
    /// Eigene Fläche unter dem Chart.
    Pane,
}

impl Indicator {
    /// Einträge des Menüs „Indikatoren“, mit Standardwerten.
    pub const MENU: [Indicator; 7] = [
        Indicator::Volume,
        Indicator::Sma(20),
        Indicator::Ema(20),
        Indicator::Vwap,
        Indicator::Bollinger(20, 20),
        Indicator::Rsi(14),
        Indicator::Atr(14),
    ];

    pub fn place(self) -> Place {
        match self {
            Indicator::Volume => Place::Volume,
            Indicator::Sma(_) | Indicator::Ema(_) | Indicator::Vwap | Indicator::Bollinger(..) => {
                Place::Price
            }
            Indicator::Rsi(_) | Indicator::Atr(_) => Place::Pane,
        }
    }

    /// Art ohne Parameter, etwa `SMA`.
    pub fn kind_name(self) -> &'static str {
        match self {
            Indicator::Volume => "Vol",
            Indicator::Sma(_) => "SMA",
            Indicator::Ema(_) => "EMA",
            Indicator::Vwap => "VWAP",
            Indicator::Bollinger(..) => "BB",
            Indicator::Rsi(_) => "RSI",
            Indicator::Atr(_) => "ATR",
        }
    }

    /// Gleiche Art, Parameter egal.
    pub fn same_kind(self, other: Indicator) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    /// Anzeige in Legende und Menü, etwa `SMA 20` oder `BB 20 2.5`.
    pub fn label(self) -> String {
        match self {
            Indicator::Volume | Indicator::Vwap => self.kind_name().to_owned(),
            Indicator::Sma(n) | Indicator::Ema(n) | Indicator::Rsi(n) | Indicator::Atr(n) => {
                format!("{} {n}", self.kind_name())
            }
            Indicator::Bollinger(n, k) => format!("BB {n} {}", tenths(k)),
        }
    }

    /// Schreibweise in `zuletzt.txt`, etwa `sma20`, `bb20-2.5`, `vol`.
    pub fn word(self) -> String {
        match self {
            Indicator::Volume => "vol".into(),
            Indicator::Vwap => "vwap".into(),
            Indicator::Sma(n) => format!("sma{n}"),
            Indicator::Ema(n) => format!("ema{n}"),
            Indicator::Rsi(n) => format!("rsi{n}"),
            Indicator::Atr(n) => format!("atr{n}"),
            Indicator::Bollinger(n, k) => format!("bb{n}-{}", tenths(k)),
        }
    }

    /// Liest ein Wort aus `zuletzt.txt` ([`Self::word`]).
    pub fn from_word(word: &str) -> Option<Indicator> {
        let word = word.trim().to_ascii_lowercase();
        if let Some(rest) = word.strip_prefix("bb") {
            let (n, k) = rest.split_once('-')?;
            return bollinger(n, Some(k));
        }
        let split = word
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(word.len());
        let (name, number) = word.split_at(split);
        build(name, (!number.is_empty()).then_some(number))
    }

    /// Liest eine getippte Eingabe wie `sma 50`, `sma50`, `ema`, `bb 20 2.5`
    /// (auch `2,5`), `rsi 9`, `atr`, `vwap`, `vol`; Groß- und Kleinschreibung
    /// egal. Ohne Zahl gilt der Standardwert des Menüs.
    pub fn parse(text: &str) -> Option<Indicator> {
        let text = text.trim().to_ascii_lowercase();
        let mut words = text.split_whitespace();
        let first = words.next()?;
        let split = first
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(first.len());
        let (name, glued) = first.split_at(split);
        let mut numbers: Vec<&str> = Vec::new();
        if !glued.is_empty() {
            numbers.push(glued);
        }
        numbers.extend(words);
        match name {
            "bb" | "boll" | "bollinger" => {
                if numbers.len() > 2 {
                    return None;
                }
                let n = numbers.first().copied().unwrap_or("20");
                bollinger(n, numbers.get(1).copied())
            }
            _ => {
                if numbers.len() > 1 {
                    return None;
                }
                build(name, numbers.first().copied())
            }
        }
    }
}

impl fmt::Display for Indicator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

/// Zehntel als Zahl ohne unnötige Stellen: `20` → `2`, `25` → `2.5`.
fn tenths(k: u32) -> String {
    if k.is_multiple_of(10) {
        format!("{}", k / 10)
    } else {
        format!("{}.{}", k / 10, k % 10)
    }
}

fn period(text: &str, min: u32) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = text.parse().ok()?;
    (min..=MAX_PERIOD).contains(&n).then_some(n)
}

/// Breite wie `2`, `2.5` oder `2,5` in Zehnteln, höchstens eine
/// Nachkommastelle.
fn band(text: &str) -> Option<u32> {
    let text = text.replace(',', ".");
    let (whole, frac) = match text.split_once('.') {
        Some((w, f)) => (w, f),
        None => (text.as_str(), ""),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(frac) || frac.len() > 1 || whole.len() > 3 {
        return None;
    }
    let k = whole.parse::<u32>().ok()? * 10 + frac.parse::<u32>().unwrap_or(0);
    (1..=MAX_BAND_TENTHS).contains(&k).then_some(k)
}

fn bollinger(n: &str, k: Option<&str>) -> Option<Indicator> {
    let n = period(n, 2)?;
    let k = match k {
        Some(k) => band(k)?,
        None => 20,
    };
    Some(Indicator::Bollinger(n, k))
}

fn build(name: &str, number: Option<&str>) -> Option<Indicator> {
    let with = |default: u32, make: fn(u32) -> Indicator| match number {
        Some(n) => period(n, 1).map(make),
        None => Some(make(default)),
    };
    match name {
        "vol" | "volume" | "volumen" => number.is_none().then_some(Indicator::Volume),
        "vwap" => number.is_none().then_some(Indicator::Vwap),
        "sma" | "ma" => with(20, Indicator::Sma),
        "ema" => with(20, Indicator::Ema),
        "rsi" => with(14, Indicator::Rsi),
        "atr" => with(14, Indicator::Atr),
        _ => None,
    }
}

/// Liest eine Liste aus `zuletzt.txt` wie `sma20,vol,rsi14`; `-` ist die
/// leere Auswahl. Unlesbare Wörter fallen weg, doppelte auch; höchstens
/// [`MAX_INDICATORS`].
pub fn parse_list(text: &str) -> Vec<Indicator> {
    let mut out: Vec<Indicator> = Vec::new();
    if text.trim() == "-" {
        return out;
    }
    for w in text.split(',') {
        if let Some(i) = Indicator::from_word(w)
            && !out.contains(&i)
            && out.len() < MAX_INDICATORS
        {
            out.push(i);
        }
    }
    out
}

/// Schreibweise einer Auswahl für `zuletzt.txt` ([`parse_list`]).
pub fn list_word(list: &[Indicator]) -> String {
    if list.is_empty() {
        return "-".into();
    }
    list.iter().map(|i| i.word()).collect::<Vec<_>>().join(",")
}

/// Auswahl für einen neuen Chart und für Zellen ohne gespeicherte Auswahl:
/// das Volumen.
pub fn default_list() -> Vec<Indicator> {
    vec![Indicator::Volume]
}

/// Getippter Indikator: gibt es ihn schon, fällt er weg, sonst kommt er
/// dazu, solange Platz ist. `true`, wenn sich die Auswahl geändert hat.
pub fn toggle(list: &mut Vec<Indicator>, indicator: Indicator) -> bool {
    if let Some(i) = list.iter().position(|x| *x == indicator) {
        list.remove(i);
        return true;
    }
    if list.len() >= MAX_INDICATORS {
        return false;
    }
    list.push(indicator);
    true
}

/// Klick auf einen Eintrag des Menüs: Gibt es die Art schon (mit
/// beliebigen Parametern), fallen alle dieser Art weg, sonst kommt der
/// Standard des Menüs dazu.
pub fn toggle_kind(list: &mut Vec<Indicator>, entry: Indicator) -> bool {
    if list.iter().any(|x| x.same_kind(entry)) {
        list.retain(|x| !x.same_kind(entry));
        return true;
    }
    toggle(list, entry)
}

/// Grenze der Sitzungen für VWAP.
///
/// Futures beginnen ihre Sitzung um 17:00 in Chicago (Globex, wie
/// TradingView); alles andere zählt je Kalendertag in der Börsenzeitzone
/// (Aktien und Indizes zeigen nur die reguläre Zeit). VWAP gibt es nur bei
/// Kerzen unter einem Tag.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRule {
    /// Zeitzone der Sitzungsgrenze.
    pub zone: TimeZone,
    /// Beginn der Sitzung in Sekunden nach Mitternacht dieser Zone.
    pub start: i32,
    /// `false` bei Tages- und Wochenkerzen: VWAP ohne Wert.
    pub intraday: bool,
}

/// Beginn der Futures-Sitzung in Chicago: 17:00.
pub const FUTURES_SESSION_START: i32 = 17 * 3600;

impl SessionRule {
    pub fn new(kind: InstrumentKind, exchange_zone: TimeZone, bar_size: BarSize) -> SessionRule {
        let intraday = !bar_size.is_dated();
        match kind {
            InstrumentKind::Future => SessionRule {
                zone: crate::tz::exchange_zone("US/Central").unwrap_or(exchange_zone),
                start: FUTURES_SESSION_START,
                intraday,
            },
            InstrumentKind::Stock | InstrumentKind::Index => SessionRule {
                zone: exchange_zone,
                start: 0,
                intraday,
            },
        }
    }

    /// Nummer der Sitzung, zu der eine Kerze mit Beginn `time` gehört: der
    /// Tag (seit 1970) des Ortsdatums von `time − start` in der Zone. Zwei
    /// Kerzen gehören zur selben Sitzung, wenn ihre Nummern gleich sind.
    /// `None` bei einer Zeit außerhalb des Bereichs von `jiff`.
    pub fn session_key(&self, time: i64) -> Option<i64> {
        let t = Timestamp::from_second(time.checked_sub(i64::from(self.start))?).ok()?;
        let date = self.zone.to_datetime(t).date();
        let epoch = jiff::civil::date(1970, 1, 1);
        Some(i64::from((date - epoch).get_days()))
    }
}

/// Werte eines Indikators je Kerze, gleich lang wie die Reihe;
/// `f64::NAN`, wo keiner ist.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub indicator: Indicator,
    /// SMA, EMA, VWAP, RSI, ATR: eine Linie; Bollinger: Mitte, oben, unten;
    /// Volumen: keine (gezeichnet wird [`Bar::volume`]).
    pub lines: Vec<Vec<f64>>,
}

/// Auswahl eines Charts mit ihren Werten.
#[derive(Debug, Clone)]
pub struct IndicatorSet {
    rule: SessionRule,
    outputs: Vec<Output>,
    /// Länge der Reihe der letzten Rechnung.
    len: usize,
    // Weitere Zustände je Indikator (etwa Durchschnitte von Gewinn und
    // Verlust beim RSI) ergänzt die Rechnung.
}

impl IndicatorSet {
    /// Auswahl ohne Kerzen; Werte kommen mit [`Self::update`].
    pub fn new(list: &[Indicator], rule: SessionRule) -> IndicatorSet {
        IndicatorSet {
            rule,
            outputs: list
                .iter()
                .map(|&indicator| Output {
                    indicator,
                    lines: Vec::new(),
                })
                .collect(),
            len: 0,
        }
    }

    /// Die Auswahl in ihrer Reihenfolge.
    pub fn list(&self) -> Vec<Indicator> {
        self.outputs.iter().map(|o| o.indicator).collect()
    }

    pub fn rule(&self) -> &SessionRule {
        &self.rule
    }

    /// Werte je Indikator, in der Reihenfolge der Auswahl.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Neue Auswahl: Indikatoren, die bleiben, behalten ihre Werte; neue
    /// werden über die ganze Reihe gerechnet.
    pub fn set_list(&mut self, list: &[Indicator], bars: &[Bar]) {
        let _ = (list, bars);
        unimplemented!("Rechnung folgt (kw-kern)")
    }

    /// Neue Sitzungsregel (anderes Instrument oder andere Kerzengröße):
    /// VWAP neu, wenn sie sich ändert.
    pub fn set_rule(&mut self, rule: SessionRule, bars: &[Bar]) {
        let _ = (rule, bars);
        unimplemented!("Rechnung folgt (kw-kern)")
    }

    /// Nach einer Änderung der Kerzen: [`Change::LastBar`] rechnet den
    /// letzten Wert, [`Change::Appended`] die beiden letzten, alles andere
    /// (oder eine Länge, die nicht passt) die ganze Reihe.
    pub fn update(&mut self, bars: &[Bar], change: Change) {
        let _ = (bars, change, self.len);
        unimplemented!("Rechnung folgt (kw-kern)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_and_words_round_trip() {
        let cases = [
            ("sma 50", Indicator::Sma(50), "sma50", "SMA 50"),
            ("SMA50", Indicator::Sma(50), "sma50", "SMA 50"),
            ("ma", Indicator::Sma(20), "sma20", "SMA 20"),
            ("ema 9", Indicator::Ema(9), "ema9", "EMA 9"),
            ("ema", Indicator::Ema(20), "ema20", "EMA 20"),
            ("vwap", Indicator::Vwap, "vwap", "VWAP"),
            ("Vol", Indicator::Volume, "vol", "Vol"),
            ("volumen", Indicator::Volume, "vol", "Vol"),
            ("bb", Indicator::Bollinger(20, 20), "bb20-2", "BB 20 2"),
            (
                "bb 20 2.5",
                Indicator::Bollinger(20, 25),
                "bb20-2.5",
                "BB 20 2.5",
            ),
            (
                "bb20 2,5",
                Indicator::Bollinger(20, 25),
                "bb20-2.5",
                "BB 20 2.5",
            ),
            (
                "bollinger 10",
                Indicator::Bollinger(10, 20),
                "bb10-2",
                "BB 10 2",
            ),
            ("rsi", Indicator::Rsi(14), "rsi14", "RSI 14"),
            ("rsi 9", Indicator::Rsi(9), "rsi9", "RSI 9"),
            ("atr 14", Indicator::Atr(14), "atr14", "ATR 14"),
        ];
        for (typed, indicator, word, label) in cases {
            assert_eq!(Indicator::parse(typed), Some(indicator), "{typed}");
            assert_eq!(indicator.word(), word);
            assert_eq!(indicator.label(), label);
            assert_eq!(Indicator::from_word(word), Some(indicator), "{word}");
        }
    }

    #[test]
    fn bad_input_is_nothing() {
        for typed in [
            "",
            "sma 0",
            "sma -5",
            "sma 1001",
            "sma 20 30",
            "vwap 5",
            "vol 3",
            "bb 1",
            "bb 20 0",
            "bb 20 10.5",
            "bb 20 2.55",
            "bb 20 2 3",
            "rsi x",
            "foo",
            "spy",
            "sma 2.5",
        ] {
            assert_eq!(Indicator::parse(typed), None, "{typed}");
        }
        for word in ["", "bb20", "bb-2", "rsi0", "xyz9", "vol5"] {
            assert_eq!(Indicator::from_word(word), None, "{word}");
        }
    }

    #[test]
    fn lists_are_read_and_written_without_doubles() {
        let list = parse_list("sma20,vol,foo,sma20,rsi14,bb20-2.5");
        assert_eq!(
            list,
            [
                Indicator::Sma(20),
                Indicator::Volume,
                Indicator::Rsi(14),
                Indicator::Bollinger(20, 25)
            ]
        );
        assert_eq!(list_word(&list), "sma20,vol,rsi14,bb20-2.5");
        assert_eq!(parse_list("-"), []);
        assert_eq!(list_word(&[]), "-");
        let many = (1..=20).map(|n| format!("sma{n}")).collect::<Vec<_>>();
        assert_eq!(parse_list(&many.join(",")).len(), MAX_INDICATORS);
    }

    #[test]
    fn typing_toggles_one_and_the_menu_toggles_a_kind() {
        let mut list = default_list();
        assert!(toggle(&mut list, Indicator::Sma(50)));
        assert!(toggle(&mut list, Indicator::Sma(200)));
        assert_eq!(
            list,
            [Indicator::Volume, Indicator::Sma(50), Indicator::Sma(200)]
        );
        assert!(toggle(&mut list, Indicator::Sma(50)));
        assert_eq!(list, [Indicator::Volume, Indicator::Sma(200)]);
        // Menü: SMA ist da (200) → alle SMA weg; dann wieder der Standard.
        assert!(toggle_kind(&mut list, Indicator::Sma(20)));
        assert_eq!(list, [Indicator::Volume]);
        assert!(toggle_kind(&mut list, Indicator::Sma(20)));
        assert_eq!(list, [Indicator::Volume, Indicator::Sma(20)]);
        let mut full: Vec<Indicator> = (1..=8).map(Indicator::Ema).collect();
        assert!(!toggle(&mut full, Indicator::Rsi(14)), "voll");
    }

    #[test]
    fn futures_sessions_start_at_five_in_chicago() {
        let chicago = crate::tz::exchange_zone("US/Central").unwrap();
        let rule = SessionRule::new(InstrumentKind::Future, chicago.clone(), BarSize::M5);
        let at = |y, m, d, h, min| {
            chicago
                .to_timestamp(jiff::civil::date(y, m, d).at(h, min, 0, 0))
                .unwrap()
                .as_second()
        };
        // Montag 16:55 gehört zur Sitzung, die Sonntag 17:00 begann; Montag
        // 17:00 beginnt die nächste.
        let sunday = rule.session_key(at(2026, 12, 6, 17, 0));
        assert_eq!(rule.session_key(at(2026, 12, 7, 16, 55)), sunday);
        assert_ne!(rule.session_key(at(2026, 12, 7, 17, 0)), sunday);
        assert_eq!(
            rule.session_key(at(2026, 12, 7, 17, 0)),
            rule.session_key(at(2026, 12, 8, 8, 30))
        );
        // Aktien: Kalendertag in New York.
        let ny = crate::tz::exchange_zone("US/Eastern").unwrap();
        let stock = SessionRule::new(InstrumentKind::Stock, ny.clone(), BarSize::M1);
        let t = |d, h| {
            ny.to_timestamp(jiff::civil::date(2026, 12, d).at(h, 0, 0, 0))
                .unwrap()
                .as_second()
        };
        assert_eq!(stock.session_key(t(7, 9)), stock.session_key(t(7, 15)));
        assert_ne!(stock.session_key(t(7, 15)), stock.session_key(t(8, 9)));
        assert!(!SessionRule::new(InstrumentKind::Stock, ny, BarSize::D1).intraday);
    }
}
