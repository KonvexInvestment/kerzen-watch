//! Schreibweise der Preise (Paket „ZN-Preisformat“).
//!
//! Dezimal mit festen Stellen ([`format_fixed`]) für alles außer
//! US-Anleihe-Futures. Deren Tick ist 1/32, 1/64, 1/128 oder 1/256 Punkt
//! (ZB und UB, ZN und TN, ZF, ZT); dezimal hätte er bis zu acht Stellen
//! (`112.515625`). Sie stehen wie an der Börse in Punkten und
//! Zweiunddreißigsteln: `112'16.5` ist 112 Punkte und 16,5/32. Die
//! Zweiunddreißigstel haben immer zwei Ziffern, Teile davon folgen als
//! Dezimalbruch (`.25`, `.5`, `.75`, bei 1/256 auch `.125` usw.). Wahl
//! Bennett (2026-12-03): Zweiunddreißigstel mit Punkt.

use crate::decimal::{MAX_DECIMALS, Tick, format_fixed};

/// Schreibweise der Preise eines Instruments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceFormat {
    /// Dezimal mit genau so vielen Nachkommastellen.
    Decimal(u32),
    /// Punkte und Zweiunddreißigstel; `parts` Teile je Zweiunddreißigstel
    /// (1, 2, 4 oder 8), so fein wie der Tick.
    ThirtySeconds { parts: u32 },
}

/// Größte Zahl von Teilen, die noch exakt als ganze Zahl in einem `f64`
/// zählt; darüber gilt die Dezimalschreibweise.
const EXACT_LIMIT: f64 = 9_007_199_254_740_992.0;

impl PriceFormat {
    /// Schreibweise mit der Genauigkeit des Ticks: Zweiunddreißigstel für
    /// die Ticks der Anleihe-Futures, sonst dezimal mit den Stellen des
    /// Ticks, höchstens [`MAX_DECIMALS`].
    pub fn of(tick: Tick) -> PriceFormat {
        Self::with_decimals(Some(tick), tick.decimals().min(MAX_DECIMALS))
    }

    /// Wie [`Self::of`], dezimal aber mit `decimals` Stellen (Preisachse,
    /// Werte einer Kerze); ohne Tick immer dezimal.
    pub fn with_decimals(tick: Option<Tick>, decimals: u32) -> PriceFormat {
        match tick.and_then(thirty_second_parts) {
            Some(parts) => PriceFormat::ThirtySeconds { parts },
            None => PriceFormat::Decimal(decimals),
        }
    }

    /// Teile eines Punkts in dieser Schreibweise (`None` dezimal).
    fn per_point(&self) -> Option<f64> {
        match *self {
            PriceFormat::Decimal(_) => None,
            PriceFormat::ThirtySeconds { parts } => Some(f64::from(32 * parts)),
        }
    }

    /// Text eines Preises, auf die Schreibweise gerundet; nie `-0`.
    /// Für Preise auf dem Raster der Ansicht: Achse und Fadenkreuz.
    pub fn text(&self, price: f64) -> String {
        match *self {
            PriceFormat::Decimal(d) => format_fixed(price, d),
            PriceFormat::ThirtySeconds { parts } => thirty_seconds(price, parts),
        }
    }

    /// Text eines gemeldeten oder errechneten Preises (Kurs der Watchlist,
    /// Einstand, Breakeven): in Zweiunddreißigsteln nur, wenn er genau auf
    /// einem Teil liegt; sonst dezimal mit den Stellen des Ticks, damit
    /// er nicht als ein anderer Preis erscheint (Codex ZN R1).
    pub fn exact_text(&self, price: f64) -> String {
        match *self {
            PriceFormat::ThirtySeconds { parts } if !self.is_exact(price) => {
                format_fixed(price, fallback_decimals(parts))
            }
            _ => self.text(price),
        }
    }

    /// `price` lässt sich ohne Rundung schreiben. Dezimal immer (die
    /// Stellen wählt der Aufrufer), in Zweiunddreißigsteln nur Vielfache
    /// eines Teils.
    pub fn is_exact(&self, price: f64) -> bool {
        match self.per_point() {
            None => true,
            Some(per_point) => {
                let n = price * per_point;
                n.is_finite() && n.abs() < EXACT_LIMIT && n.fract() == 0.0
            }
        }
    }

    /// Zeichen des Texts eines Preises mit diesem Betrag, ohne
    /// Vorzeichen. Jenseits der exakten Zählung so lang wie der Ersatz in
    /// Dezimalschreibweise (Codex ZN R1).
    pub fn chars(&self, magnitude: f64) -> usize {
        let m = magnitude.abs().min(f64::MAX);
        let int = format_fixed(m.trunc(), 0).len();
        let decimal = |d: u32| if d == 0 { int } else { int + 1 + d as usize };
        match *self {
            PriceFormat::Decimal(d) => decimal(d),
            PriceFormat::ThirtySeconds { parts } => {
                if (m * f64::from(32 * parts)).round() < EXACT_LIMIT {
                    int + 3 + fraction_chars(parts)
                } else {
                    decimal(fallback_decimals(parts))
                }
            }
        }
    }
}

/// Stellen des Ticks 1/(32 · parts) in Dezimalschreibweise: 5 bis 8.
fn fallback_decimals(parts: u32) -> u32 {
    5 + parts.max(1).trailing_zeros()
}

/// Teile je Zweiunddreißigstel, wenn der Tick genau 1/32, 1/64, 1/128 oder
/// 1/256 ist. `2^−k` ist `5^k · 10^−k`; so steht der Tick exakt in
/// [`Tick`].
pub fn thirty_second_parts(tick: Tick) -> Option<u32> {
    let k = tick.decimals();
    ((5..=8).contains(&k) && tick.units() == 5u128.pow(k)).then(|| 1 << (k - 5))
}

/// Zeichen nach den zwei Ziffern der Zweiunddreißigstel: Punkt und
/// längster Bruch (`.5`, `.25`, `.125`); ohne Teile keine.
fn fraction_chars(parts: u32) -> usize {
    match parts {
        0 | 1 => 0,
        p => 1 + p.trailing_zeros() as usize,
    }
}

/// `112'16.5`: Punkte, Apostroph, Zweiunddreißigstel mit zwei Ziffern,
/// Teil als Dezimalbruch ohne Endnullen. Jenseits der exakten Zählung
/// (oder nicht endlich) dezimal mit den Stellen von 1/(32 · parts).
fn thirty_seconds(price: f64, parts: u32) -> String {
    let parts = parts.max(1);
    let per_point = 32 * u128::from(parts);
    let n = (price.abs() * per_point as f64).round();
    if !(n.is_finite() && n < EXACT_LIMIT) {
        return format_fixed(price, fallback_decimals(parts));
    }
    let n = n as u128;
    let sign = if price < 0.0 && n > 0 { "-" } else { "" };
    let (points, rest) = (n / per_point, n % per_point);
    let (whole, part) = (rest / u128::from(parts), rest % u128::from(parts));
    let fraction = if part == 0 {
        String::new()
    } else {
        // parts teilt 1000 (1, 2, 4, 8): drei Ziffern, Endnullen weg.
        let digits = format!("{:03}", part * (1000 / u128::from(parts)));
        format!(".{}", digits.trim_end_matches('0'))
    };
    format!("{sign}{points}'{whole:02}{fraction}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(t: f64) -> Tick {
        Tick::of(t).unwrap()
    }

    #[test]
    fn bond_ticks_are_thirty_seconds_and_others_decimal() {
        assert_eq!(thirty_second_parts(tick(1.0 / 32.0)), Some(1));
        assert_eq!(thirty_second_parts(tick(1.0 / 64.0)), Some(2));
        assert_eq!(thirty_second_parts(tick(1.0 / 128.0)), Some(4));
        assert_eq!(thirty_second_parts(tick(1.0 / 256.0)), Some(8));
        for t in [0.25, 0.01, 0.05, 0.1, 0.5, 0.0625, 0.00005, 1.0 / 512.0] {
            assert_eq!(thirty_second_parts(tick(t)), None, "{t}");
        }
        assert_eq!(
            PriceFormat::of(tick(0.015625)),
            PriceFormat::ThirtySeconds { parts: 2 }
        );
        assert_eq!(PriceFormat::of(tick(0.25)), PriceFormat::Decimal(2));
        assert_eq!(PriceFormat::with_decimals(None, 3), PriceFormat::Decimal(3));
    }

    #[test]
    fn prices_in_thirty_seconds() {
        let zn = PriceFormat::ThirtySeconds { parts: 2 };
        assert_eq!(zn.text(112.515625), "112'16.5");
        assert_eq!(zn.text(112.5), "112'16");
        assert_eq!(zn.text(112.0), "112'00");
        assert_eq!(zn.text(112.03125), "112'01");
        assert_eq!(zn.text(111.984375), "111'31.5");
        // Auf den Tick gerundet, mit Übertrag in den Punkt.
        assert_eq!(zn.text(111.999), "112'00");
        assert_eq!(zn.text(0.0), "0'00");
        assert_eq!(zn.text(-0.001), "0'00");
        assert_eq!(zn.text(-0.5), "-0'16");
        let zb = PriceFormat::ThirtySeconds { parts: 1 };
        assert_eq!(zb.text(118.96875), "118'31");
        let zf = PriceFormat::ThirtySeconds { parts: 4 };
        assert_eq!(zf.text(108.0078125), "108'00.25");
        assert_eq!(zf.text(108.0234375), "108'00.75");
        let zt = PriceFormat::ThirtySeconds { parts: 8 };
        assert_eq!(zt.text(103.00390625), "103'00.125");
        assert_eq!(zt.text(103.01171875), "103'00.375");
        assert_eq!(zt.text(103.015625), "103'00.5");
        // Dezimal wie bisher.
        assert_eq!(PriceFormat::Decimal(2).text(4500.123), "4500.12");
    }

    #[test]
    fn text_length_matches_the_counted_characters() {
        for (parts, price) in [
            (1, 118.96875),
            (2, 112.515625),
            (4, 108.0078125),
            (8, 103.00390625),
        ] {
            let f = PriceFormat::ThirtySeconds { parts };
            assert_eq!(f.text(price).len(), f.chars(price), "{parts}");
        }
        assert_eq!(PriceFormat::Decimal(2).chars(4500.0), "4500.12".len());
        assert_eq!(PriceFormat::Decimal(0).chars(4500.0), "4500".len());
        // Jenseits der exakten Zählung der Ersatz in Dezimalschreibweise.
        let zb = PriceFormat::ThirtySeconds { parts: 1 };
        assert_eq!(zb.text(1e18), "1000000000000000000.00000");
        assert_eq!(zb.chars(1e18), zb.text(1e18).len());
    }

    #[test]
    fn reported_prices_off_the_grid_stay_decimal() {
        let zn = PriceFormat::ThirtySeconds { parts: 2 };
        // Durchschnitt aus 112'16 und 112'16.5: kein Teil, also dezimal.
        assert_eq!(zn.exact_text(112.5078125), "112.507813");
        assert_eq!(zn.exact_text(112.515625), "112'16.5");
        assert_eq!(PriceFormat::Decimal(2).exact_text(4500.123), "4500.12");
    }

    #[test]
    fn only_multiples_of_a_part_are_exact() {
        let zn = PriceFormat::ThirtySeconds { parts: 2 };
        assert!(zn.is_exact(112.515625));
        assert!(!zn.is_exact(112.51));
        assert!(!zn.is_exact(f64::NAN));
        assert!(PriceFormat::Decimal(2).is_exact(112.51));
    }

    #[test]
    fn beyond_exact_counting_it_falls_back_to_decimals() {
        let zn = PriceFormat::ThirtySeconds { parts: 2 };
        assert_eq!(zn.text(1e300), format_fixed(1e300, 6));
        assert_eq!(zn.text(f64::NAN), format_fixed(f64::NAN, 6));
    }
}
