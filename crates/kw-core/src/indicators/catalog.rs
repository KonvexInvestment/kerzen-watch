//! Gemeinsamer Katalog für die Bibliothek, die Eingabe mit `/`, die Legende
//! und die Auswahl je Zelle in `zuletzt.txt`. Jeder Parameter wird auf allen
//! Wegen mit denselben Grenzen und derselben Genauigkeit gelesen.

use super::{
    DEFAULT_MACD, DEFAULT_PIVOTS, DEFAULT_PROFILE_ROWS, Indicator, MAX_BAND_TENTHS, MAX_PERIOD,
    MAX_PIVOT_BARS, MAX_PROFILE_ROWS, MIN_PROFILE_ROWS, Place, yearly_open,
};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Trend,
    Momentum,
    Volatility,
    Volume,
    Levels,
}

impl Category {
    pub const ALL: [Self; 5] = [
        Self::Trend,
        Self::Momentum,
        Self::Volatility,
        Self::Volume,
        Self::Levels,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Trend => "Trend",
            Self::Momentum => "Momentum",
            Self::Volatility => "Volatilität",
            Self::Volume => "Volumen",
            Self::Levels => "Kursmarken",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct IndicatorInfo {
    /// Stabiles Kürzel für Befehle und gespeicherte Einstellungen.
    pub code: &'static str,
    pub short: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub description: &'static str,
    pub aliases: &'static [&'static str],
}

/// Ganzzahlige Schritte, auch für Dezimalzahlen. So bleibt der Wert
/// nach beliebig vielen Klicks auf Plus und Minus ohne Rundungsfehler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parameter {
    pub name: &'static str,
    pub value: u32,
    pub min: u32,
    pub max: u32,
    pub(crate) decimals: u32,
}

impl Parameter {
    pub fn format(&self, n: u32) -> String {
        let unit = 10u32.pow(self.decimals);
        if n.is_multiple_of(unit) {
            (n / unit).to_string()
        } else {
            let places = self.decimals as usize;
            format!("{}.{:0places$}", n / unit, n % unit)
                .trim_end_matches('0')
                .to_owned()
        }
    }

    pub fn parse(&self, text: &str) -> Option<u32> {
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let value = if self.decimals == 0 {
            if text.is_empty() || !digits(text) {
                return None;
            }
            text.parse().ok()?
        } else {
            let (whole, frac) = text.split_once(['.', ',']).unwrap_or((text, ""));
            if whole.is_empty()
                || whole.len() > 3
                || !digits(whole)
                || frac.len() > self.decimals as usize
                || !digits(frac)
            {
                return None;
            }
            whole.parse::<u32>().ok()? * 10u32.pow(self.decimals)
                + frac.parse::<u32>().unwrap_or(0) * 10u32.pow(self.decimals - frac.len() as u32)
        };
        (self.min..=self.max).contains(&value).then_some(value)
    }
}

impl Indicator {
    /// Reihenfolge der Bibliothek. Der Einstieg zeigt die gebräuchlichsten
    /// Studien zusammen, der Filter die einzelnen Kategorien.
    pub const MENU: [Self; 34] = [
        Self::Volume,
        Self::Sma(20),
        Self::Ema(20),
        Self::Vwap,
        Self::Bollinger(20, 20),
        Self::Rsi(14),
        Self::Atr(14),
        Self::Macd(DEFAULT_MACD.0, DEFAULT_MACD.1, DEFAULT_MACD.2),
        Self::VolumeProfile(DEFAULT_PROFILE_ROWS),
        Self::Pivots(DEFAULT_PIVOTS.0, DEFAULT_PIVOTS.1),
        Self::TdSequential,
        Self::YearlyOpen,
        Self::Wma(20),
        Self::Hma(20),
        Self::Dema(20),
        Self::Supertrend(10, 30),
        Self::Adx(14),
        Self::Ichimoku(9, 26, 52, 26),
        Self::ParabolicSar(2, 20),
        Self::Donchian(20),
        Self::Keltner(20, 10, 20),
        Self::StdDev(20),
        Self::Stochastic(14, 3, 3),
        Self::StochRsi(14, 14, 3, 3),
        Self::Cci(20),
        Self::Roc(12),
        Self::Momentum(10),
        Self::WilliamsR(14),
        Self::Vwma(20),
        Self::Obv,
        Self::Mfi(14),
        Self::Cmf(20),
        Self::AdLine,
        Self::RelativeVolume(20),
    ];

    pub fn place(self) -> Place {
        use Indicator::*;
        match self {
            Volume => Place::Volume,
            Sma(_) | Ema(_) | Vwap | Bollinger(..) | VolumeProfile(_) | Pivots(..)
            | TdSequential | YearlyOpen | Wma(_) | Hma(_) | Dema(_) | Supertrend(..)
            | Donchian(_) | Keltner(..) | Vwma(_) | Ichimoku(..) | ParabolicSar(..) => Place::Price,
            Rsi(_) | Atr(_) | Macd(..) | Adx(_) | StdDev(_) | Stochastic(..) | StochRsi(..)
            | Cci(_) | Roc(_) | Momentum(_) | WilliamsR(_) | Obv | Mfi(_) | Cmf(_) | AdLine
            | RelativeVolume(_) => Place::Pane,
        }
    }

    /// Die Beschreibung benennt auch die Reihenfolge mehrerer Linien.
    #[rustfmt::skip]
    pub fn info(self) -> IndicatorInfo {
        use Category::{Levels, Trend, Volatility};
        use Indicator::*;
        let item = |code, short, title, category, description, aliases: &'static [&'static str]| {
            IndicatorInfo { code, short, title, category, description, aliases }
        };
        match self {
            Volume => item("vol", "Vol", "Volumen", Category::Volume,
                "Gehandelte Stücke oder Kontrakte je Kerze", &["volume", "volumen"]),
            Sma(_) => item("sma", "SMA", "Einfacher gleitender Durchschnitt", Trend,
                "Alle Schlusskurse im Zeitraum zählen gleich viel", &["ma"]),
            Ema(_) => item("ema", "EMA", "Exponentieller Durchschnitt", Trend,
                "Jüngere Schlusskurse zählen stärker", &[]),
            Vwap => item("vwap", "VWAP", "Volumengewichteter Durchschnittspreis", Category::Volume,
                "Ab Sitzungsbeginn, nur bei Intraday-Kerzen", &[]),
            Bollinger(..) => item("bb", "BB", "Bollinger-Bänder", Volatility,
                "SMA mit zwei Bändern im Abstand der Standardabweichung", &["boll", "bollinger"]),
            Rsi(_) => item("rsi", "RSI", "Relative Strength Index", Category::Momentum,
                "Relative Stärke nach Wilder mit Marken bei 30 und 70", &[]),
            Atr(_) => item("atr", "ATR", "Average True Range", Volatility,
                "Mittlere Handelsspanne nach Wilder inklusive Kurslücken", &[]),
            Macd(..) => item("macd", "MACD", "Moving Average Convergence Divergence", Category::Momentum,
                "Differenz zweier EMA, Signallinie und Histogramm", &[]),
            VolumeProfile(_) => item("vp", "VP", "Volumenprofil", Category::Volume,
                "Volumen je Preis im sichtbaren Bereich", &["profil", "volumenprofil"]),
            Pivots(..) => item("piv", "Pivots", "Pivot-Hochs und -Tiefs", Levels,
                "Lokale Hochs und Tiefs nach Bestätigung von rechts", &["pivot", "pivots"]),
            TdSequential => item("td", "TD Seq", "TD Sequential", Levels,
                "Setup bis 9, Countdown bis 13 und TDST-Linien", &["tdseq", "tdsequential"]),
            YearlyOpen => item("yo", yearly_open::YEAR_OPEN_TAG, "Jahreseröffnungen", Levels,
                "Erster regulärer Eröffnungskurs je Jahr, nur live", &["jahr"]),
            Wma(_) => item("wma", "WMA", "Linear gewichteter Durchschnitt", Trend,
                "Das Gewicht steigt mit jeder neueren Kerze um eins", &[]),
            Hma(_) => item("hma", "HMA", "Hull Moving Average", Trend,
                "Glättet die Differenz aus zwei gewichteten Mitteln", &["hull"]),
            Dema(_) => item("dema", "DEMA", "Doppelter exponentieller Durchschnitt", Trend,
                "Doppelte EMA abzüglich der EMA dieser Linie", &[]),
            Supertrend(..) => item("st", "Supertrend", "Supertrend", Trend,
                "Folgt dem Kurs im ATR-Abstand bis zum Schluss jenseits der Linie", &["supertrend"]),
            Adx(_) => item("adx", "ADX", "Average Directional Index", Trend,
                "Trendstärke nach Wilder mit den Richtungen +DI und −DI", &["dmi"]),
            Ichimoku(..) => item("ichi", "Ichimoku", "Ichimoku Kinkō Hyō", Trend,
                "Tenkan, Kijun, vorlaufende Wolke und Chikou", &["ichimoku", "kumo", "cloud", "senkou"]),
            ParabolicSar(..) => item("sar", "PSAR", "Parabolic SAR", Trend,
                "Punkte unter oder über den Kerzen nach Wilder", &["psar", "parabolic"]),
            Donchian(_) => item("dc", "DC", "Donchian-Kanal", Volatility,
                "Hoch, Tief und Mitte inklusive der aktuellen Kerze", &["donchian"]),
            Keltner(..) => item("kc", "KC", "Keltner-Kanal", Volatility,
                "EMA mit oberem und unterem Band im Abstand der ATR", &["keltner"]),
            StdDev(_) => item("std", "StdDev", "Standardabweichung", Volatility,
                "Streuung der Schlusskurse um ihren Mittelwert", &["stddev", "stdev"]),
            Stochastic(..) => item("stoch", "Stoch", "Stochastik", Category::Momentum,
                "Lage des Schlusskurses in der Spanne als %K und %D", &["stochastic", "stochastik"]),
            StochRsi(..) => item("stochrsi", "StochRSI", "Stochastischer RSI", Category::Momentum,
                "Lage des RSI in seiner eigenen Spanne als %K und %D", &["srsi"]),
            Cci(_) => item("cci", "CCI", "Commodity Channel Index", Category::Momentum,
                "Abstand des typischen Preises von seinem Mittelwert", &[]),
            Roc(_) => item("roc", "ROC", "Rate of Change", Category::Momentum,
                "Prozentuale Kursänderung über die gewählte Periode", &[]),
            Momentum(_) => item("mom", "Mom", "Momentum", Category::Momentum,
                "Absolute Kursdifferenz über die gewählte Periode", &["momentum"]),
            WilliamsR(_) => item("wr", "W%R", "Williams %R", Category::Momentum,
                "Lage des Schlusskurses zwischen −100 und 0", &["willr", "williams", "w%r"]),
            Vwma(_) => item("vwma", "VWMA", "Volumengewichteter Durchschnitt", Category::Volume,
                "Gewichtet jeden Schlusskurs mit dem gehandelten Volumen", &[]),
            Obv => item("obv", "OBV", "On-Balance Volume", Category::Volume,
                "Zählt Volumen je nach Kursrichtung positiv oder negativ", &[]),
            Mfi(_) => item("mfi", "MFI", "Money Flow Index", Category::Volume,
                "Verhältnis positiver und negativer Geldflüsse", &[]),
            Cmf(_) => item("cmf", "CMF", "Chaikin Money Flow", Category::Volume,
                "Volumengewichtete Lage des Schlusskurses in jeder Kerze", &["chaikin"]),
            AdLine => item("adl", "A/D", "Accumulation / Distribution", Category::Volume,
                "Kumuliert den Geldfluss nach Chaikin", &["ad"]),
            RelativeVolume(_) => item("rvol", "RVOL", "Relatives Volumen", Category::Volume,
                "Vielfaches des mittleren Volumens der vorigen Kerzen", &["relvol"]),
        }
    }

    pub fn same_kind(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    /// Weitere Suchbegriffe, die keine Befehle sind.
    pub(crate) fn search_terms(self) -> &'static str {
        use Indicator::*;
        match self {
            Sma(_) => "simple moving average",
            Ema(_) => "exponential moving average exponentieller gleitender Durchschnitt",
            Wma(_) => "weighted moving average gewichteter gleitender Durchschnitt",
            Hma(_) => "Hull gleitender Durchschnitt",
            Dema(_) => "double exponential moving average",
            Vwma(_) => "volume weighted moving average gleitender Durchschnitt",
            Vwap => "volume weighted average price",
            VolumeProfile(_) => "volume profile visible range",
            RelativeVolume(_) => "relative volume",
            Bollinger(..) => "bollinger bands",
            Keltner(..) | Donchian(_) => "channel",
            StdDev(_) => "standard deviation",
            Adx(_) => "directional movement index",
            Ichimoku(..) => "ichimoku kinko hyo",
            ParabolicSar(..) => "stop and reverse",
            Supertrend(..) => "ATR Trendlinie",
            Stochastic(..) => "stochastic oscillator",
            StochRsi(..) => "stochastic RSI",
            Pivots(..) => "pivot high low",
            YearlyOpen => "yearly open jahresbeginn",
            _ => "",
        }
    }

    pub(crate) fn catalog_index(self) -> usize {
        Self::MENU
            .iter()
            .position(|i| i.same_kind(self))
            .expect("Art im Katalog")
    }

    pub fn kind_name(self) -> &'static str {
        self.info().short
    }

    pub fn standard(self) -> Self {
        Self::MENU[self.catalog_index()]
    }

    pub fn parameters(self) -> Vec<Parameter> {
        use Indicator::*;
        let integer = |name, value, min, max| Parameter {
            name,
            value,
            min,
            max,
            decimals: 0,
        };
        let period = |name, value| integer(name, value, 1, MAX_PERIOD);
        let factor = |value| Parameter {
            name: "Faktor",
            value,
            min: 1,
            max: MAX_BAND_TENTHS,
            decimals: 1,
        };
        match self {
            Volume | Vwap | TdSequential | YearlyOpen | Obv | AdLine => vec![],
            Sma(n) | Ema(n) | Rsi(n) | Atr(n) | Wma(n) | Dema(n) | Adx(n) | Donchian(n)
            | StdDev(n) | Cci(n) | Roc(n) | Momentum(n) | WilliamsR(n) | Vwma(n) | Mfi(n)
            | Cmf(n) | RelativeVolume(n) => vec![period("Periode", n)],
            Ichimoku(t, k, b, d) => vec![
                period("Tenkan", t),
                period("Kijun", k),
                period("Senkou B", b),
                period("Versatz", d),
            ],
            ParabolicSar(a, b) => vec![
                Parameter {
                    decimals: 2,
                    ..integer("Schritt", a, 1, 100)
                },
                Parameter {
                    decimals: 2,
                    ..integer("Maximum", b, 1, 100)
                },
            ],
            Hma(n) => vec![integer("Periode", n, 2, MAX_PERIOD)],
            VolumeProfile(n) => vec![integer(
                "Preiszeilen",
                n,
                MIN_PROFILE_ROWS,
                MAX_PROFILE_ROWS,
            )],
            Pivots(l, r) => vec![
                integer("Links", l, 1, MAX_PIVOT_BARS),
                integer("Rechts", r, 1, MAX_PIVOT_BARS),
            ],
            Bollinger(n, k) => vec![integer("Periode", n, 2, MAX_PERIOD), factor(k)],
            Supertrend(n, k) => vec![period("ATR", n), factor(k)],
            Macd(f, s, t) => vec![
                period("Schnell", f),
                integer("Langsam", s, 2, MAX_PERIOD),
                period("Signal", t),
            ],
            Keltner(e, a, k) => vec![period("EMA", e), period("ATR", a), factor(k)],
            Stochastic(n, k, d) => vec![period("Spanne", n), period("%K", k), period("%D", d)],
            StochRsi(r, n, k, d) => vec![
                period("RSI", r),
                period("Spanne", n),
                period("%K", k),
                period("%D", d),
            ],
        }
    }

    /// Alle Felder als eigene Texte, auch bei mehrstelligen Perioden.
    pub fn arguments(self) -> Vec<String> {
        self.parameters()
            .iter()
            .map(|p| p.format(p.value))
            .collect()
    }

    /// Liest genau die Felder des Editors. Eine ungültige Kombination wie
    /// schnell ≥ langsam beim MACD ergibt keinen Indikator.
    pub fn configured(self, args: &[impl AsRef<str>]) -> Option<Self> {
        use Indicator::*;
        let fields = self.parameters();
        if args.len() != fields.len() {
            return None;
        }
        let mut values = [0; 4];
        for (i, (field, arg)) in fields.iter().zip(args).enumerate() {
            values[i] = field.parse(arg.as_ref())?;
        }
        let [a, b, c, d] = values;
        Some(match self {
            Volume | Vwap | TdSequential | YearlyOpen | Obv | AdLine => self,
            Sma(_) => Sma(a),
            Ema(_) => Ema(a),
            Rsi(_) => Rsi(a),
            Atr(_) => Atr(a),
            Wma(_) => Wma(a),
            Hma(_) => Hma(a),
            Dema(_) => Dema(a),
            Adx(_) => Adx(a),
            Ichimoku(..) => Ichimoku(a, b, c, d),
            ParabolicSar(..) if a <= b => ParabolicSar(a, b),
            ParabolicSar(..) => return None,
            Donchian(_) => Donchian(a),
            StdDev(_) => StdDev(a),
            Cci(_) => Cci(a),
            Roc(_) => Roc(a),
            Momentum(_) => Momentum(a),
            WilliamsR(_) => WilliamsR(a),
            Vwma(_) => Vwma(a),
            Mfi(_) => Mfi(a),
            Cmf(_) => Cmf(a),
            RelativeVolume(_) => RelativeVolume(a),
            VolumeProfile(_) => VolumeProfile(a),
            Pivots(..) => Pivots(a, b),
            Bollinger(..) => Bollinger(a, b),
            Supertrend(..) => Supertrend(a, b),
            Macd(..) if a < b => Macd(a, b, c),
            Macd(..) => return None,
            Keltner(..) => Keltner(a, b, c),
            Stochastic(..) => Stochastic(a, b, c),
            StochRsi(..) => StochRsi(a, b, c, d),
        })
    }

    pub fn label(self) -> String {
        let mut text = self.kind_name().to_owned();
        for arg in self.arguments() {
            text.push(' ');
            text.push_str(&arg);
        }
        text
    }

    /// Stabiles Format ohne Leerzeichen und Kommas, etwa `bb20-2.5`.
    pub fn word(self) -> String {
        format!("{}{}", self.info().code, self.arguments().join("-"))
    }

    pub fn command(self) -> String {
        let mut text = format!("/{}", self.info().code);
        for arg in self.arguments() {
            text.push(' ');
            text.push_str(&arg);
        }
        text
    }

    fn named(name: &str) -> Option<Self> {
        Self::MENU.into_iter().find(|i| {
            let info = i.info();
            name == info.code || info.aliases.contains(&name)
        })
    }

    pub fn from_word(word: &str) -> Option<Self> {
        let word = word.trim().to_ascii_lowercase();
        let (name, numbers) = split_number(&word);
        let kind = Self::named(name)?;
        if numbers.is_empty() {
            return (kind.parameters().len() <= 1).then_some(kind);
        }
        kind.configured(&numbers.split('-').collect::<Vec<_>>())
    }

    /// Mit oder ohne Leerzeichen vor der ersten Zahl. Bei Pivots gilt eine
    /// einzelne Zahl für beide Seiten. Beim MACD braucht es beide EMA-Perioden.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        let mut words = text.split_whitespace();
        let (name, glued) = split_number(words.next()?);
        let kind = Self::named(name)?;
        let mut args = Vec::new();
        if !glued.is_empty() {
            args.push(glued);
        }
        args.extend(words);
        if args.is_empty() {
            return Some(kind);
        }
        if args.len() == 1 {
            match kind {
                Self::Macd(..) => return None,
                Self::Pivots(..) => args.push(args[0]),
                _ => {}
            }
        }
        let defaults = kind.arguments();
        args.extend(defaults.iter().skip(args.len()).map(String::as_str));
        kind.configured(&args)
    }
}

fn split_number(word: &str) -> (&str, &str) {
    word.split_at(
        word.find(|c: char| c.is_ascii_digit())
            .unwrap_or(word.len()),
    )
}

impl fmt::Display for Indicator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}
