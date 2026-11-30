//! Dezimalzahlen für Achsen und Fadenkreuz (Plan S4).
//!
//! IB liefert Preise als Text; gelesen wird der nächstgelegene `f64`. Die
//! „Stellen“ eines solchen Werts sind die Nachkommastellen seiner kürzesten
//! Dezimaldarstellung, die beim Lesen wieder genau diesen `f64` ergibt
//! (Rusts `Display`, nie mit Exponent). So zeigt die Anzeige den Rohwert
//! statt des Rauschens der Binärdarstellung: `0.1` bleibt `0.1`.
//!
//! Beschriftungen der Preisachse entstehen exakt aus ganzen Zahlen
//! ([`scaled`]); ihr Wert als `f64` ist der gelesene Text, also derselbe
//! `f64`, den eine Kerze mit diesem Preis hätte.

/// Höchstens so viele Nachkommastellen zeigt die Anzeige von O H L C
/// (Plan S4.4).
pub const MAX_DECIMALS: u32 = 8;

/// Höchstens so viele Nachkommastellen hat ein Tick. Die Preisachse zeigt
/// die Stellen des Ticks, auch über [`MAX_DECIMALS`] hinaus (Codex S4 R1);
/// mehr Stellen trägt ein `f64` ohnehin nicht.
pub const MAX_TICK_DECIMALS: u32 = 16;

/// Größte Zahl der Einheiten eines Ticks. Darüber bleibt die Preisachse
/// leer; so passt jede Rechnung mit einem Rest modulo `units` in `u128`.
const MAX_TICK_UNITS: u128 = 1 << 120;

/// Nachkommastellen der kürzesten Darstellung von `x`; 0 für ganze Zahlen.
/// Für nicht endliche Werte 0.
pub fn shortest_decimals(x: f64) -> u32 {
    if !x.is_finite() {
        return 0;
    }
    let s = x.to_string();
    s.split_once('.')
        .map_or(0, |(_, frac)| u32::try_from(frac.len()).unwrap_or(u32::MAX))
}

/// `x` mit genau `decimals` Nachkommastellen. Reicht die kürzeste
/// Darstellung, wird sie nur mit Nullen aufgefüllt, der Rohwert bleibt also
/// Ziffer für Ziffer erhalten; sonst wird korrekt gerundet.
pub fn format_fixed(x: f64, decimals: u32) -> String {
    if !x.is_finite() {
        return x.to_string();
    }
    let have = shortest_decimals(x);
    if have > decimals {
        return format!("{x:.prec$}", prec = decimals as usize);
    }
    let mut s = x.to_string();
    if decimals > 0 {
        if have == 0 {
            s.push('.');
        }
        s.extend(std::iter::repeat_n('0', (decimals - have) as usize));
    }
    s
}

/// Ein Tick als `units · 10^−decimals`, exakt aus seiner kürzesten
/// Darstellung. Nur über [`Tick::of`] zu bauen, also immer `units ≥ 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    units: u128,
    decimals: u32,
}

impl Tick {
    /// `None`, wenn `tick` nicht endlich und positiv ist, mehr als
    /// [`MAX_TICK_DECIMALS`] Stellen hat oder mehr als 2¹²⁰ Einheiten. Die
    /// Instrumentprüfung weist solche Ticks beim Laden ab.
    pub fn of(tick: f64) -> Option<Tick> {
        if !(tick.is_finite() && tick > 0.0) {
            return None;
        }
        let decimals = shortest_decimals(tick);
        if decimals > MAX_TICK_DECIMALS {
            return None;
        }
        let digits: String = tick.to_string().chars().filter(|c| *c != '.').collect();
        let units: u128 = digits.parse().ok()?;
        (units > 0 && units <= MAX_TICK_UNITS).then_some(Tick { units, decimals })
    }

    /// Einheiten von `10^−decimals`, mindestens 1.
    pub fn units(&self) -> u128 {
        self.units
    }

    /// Nachkommastellen des Ticks.
    pub fn decimals(&self) -> u32 {
        self.decimals
    }

    /// Wert als nächstgelegener `f64`.
    pub fn value(&self) -> f64 {
        format!("{}e-{}", self.units, self.decimals)
            .parse()
            .unwrap_or(f64::INFINITY)
    }

    /// Nur Primfaktoren 2 und 5: Dann gibt es Schritte `{1, 2, 5} · 10^k`,
    /// die ganzzahlige Vielfache des Ticks sind.
    pub fn is_decimal_friendly(&self) -> bool {
        let mut m = self.units;
        while m.is_multiple_of(2) {
            m /= 2;
        }
        while m.is_multiple_of(5) {
            m /= 5;
        }
        m == 1
    }

    /// `c · 10^e` ist ein Vielfaches von `units`.
    pub fn divides(&self, c: u128, e: u32) -> bool {
        let m = self.units;
        // r < m ≤ 2¹²⁰, also r · 10 < 2¹²⁴: kein Überlauf.
        let mut r = c % m;
        for _ in 0..e {
            if r == 0 {
                return true;
            }
            r = r * 10 % m;
        }
        r == 0
    }
}

/// Text von `n · 10^exp` mit genau `decimals` Nachkommastellen, exakt.
/// Verlangt `decimals ≥ −exp`; sonst wird `decimals` entsprechend erhöht.
pub fn scaled(n: i128, exp: i32, decimals: u32) -> String {
    let decimals = decimals.max(exp.min(0).unsigned_abs());
    if n == 0 {
        // Sonst stünden die Nullen des Exponenten vorn: „000.00“ (Codex S4 R1).
        return format_fixed(0.0, decimals);
    }
    // n · 10^exp · 10^decimals ist ganz: n gefolgt von exp + decimals Nullen.
    let shift = (i64::from(exp) + i64::from(decimals)) as usize;
    let mut digits = n.unsigned_abs().to_string();
    digits.extend(std::iter::repeat_n('0', shift));
    let decimals = decimals as usize;
    if decimals > 0 {
        if digits.len() <= decimals {
            let pad = decimals + 1 - digits.len();
            digits.insert_str(0, &"0".repeat(pad));
        }
        digits.insert(digits.len() - decimals, '.');
    }
    if n < 0 {
        digits.insert(0, '-');
    }
    digits
}

/// Dezimaltext als ganze Zahl in Einheiten von `10^−decimals`; nur für
/// Prüfungen. `None`, wenn der Text mehr Stellen hat oder nicht lesbar ist.
pub fn parse_units(text: &str, decimals: u32) -> Option<i128> {
    let (neg, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty() || frac.len() > decimals as usize {
        return None;
    }
    if !(int.bytes().all(|b| b.is_ascii_digit()) && frac.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let mut digits = String::with_capacity(int.len() + decimals as usize);
    digits.push_str(int);
    digits.push_str(frac);
    digits.extend(std::iter::repeat_n('0', decimals as usize - frac.len()));
    let v: i128 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortest_decimals_follow_the_round_trip_text() {
        assert_eq!(shortest_decimals(4500.25), 2);
        assert_eq!(shortest_decimals(0.1), 1);
        assert_eq!(shortest_decimals(100.0), 0);
        assert_eq!(shortest_decimals(1e-7), 7);
        assert_eq!(shortest_decimals(1e21), 0);
        assert_eq!(shortest_decimals(0.1 + 0.2), 17);
        assert_eq!(shortest_decimals(f64::NAN), 0);
    }

    #[test]
    fn fixed_text_keeps_the_raw_digits() {
        assert_eq!(format_fixed(4500.5, 2), "4500.50");
        assert_eq!(format_fixed(100.0, 0), "100");
        assert_eq!(format_fixed(100.0, 2), "100.00");
        assert_eq!(format_fixed(17.05, 2), "17.05");
        assert_eq!(format_fixed(0.1 + 0.2, 8), "0.30000000");
        assert_eq!(format_fixed(0.125, 2), "0.12");
        assert_eq!(format_fixed(1e-7, 8), "0.00000010");
        // Jeder Text mit ausreichend Stellen ergibt beim Lesen den Wert.
        for x in [
            0.01,
            0.05,
            4500.25,
            17.15,
            2450.3,
            612.37,
            1e-8,
            123456789.12345678,
        ] {
            let d = shortest_decimals(x).max(2);
            assert_eq!(format_fixed(x, d).parse::<f64>().unwrap(), x, "{x}");
        }
    }

    #[test]
    fn ticks_are_exact_decimals() {
        let t = |units, decimals| Some(Tick { units, decimals });
        assert_eq!(Tick::of(0.01), t(1, 2));
        assert_eq!(Tick::of(0.25), t(25, 2));
        assert_eq!(Tick::of(0.05), t(5, 2));
        assert_eq!(Tick::of(0.1), t(1, 1));
        assert_eq!(Tick::of(1.0), t(1, 0));
        assert_eq!(Tick::of(5.0), t(5, 0));
        assert_eq!(Tick::of(0.03125), t(3125, 5));
        assert_eq!(Tick::of(1e-9), t(1, 9));
        assert_eq!(Tick::of(1e-16), t(1, 16));
        assert_eq!(Tick::of(1e-17), None);
        assert_eq!(Tick::of(1e40), None);
        assert_eq!(Tick::of(0.0), None);
        assert_eq!(Tick::of(-0.01), None);
        assert_eq!(Tick::of(f64::NAN), None);
        assert!(Tick::of(0.25).unwrap().is_decimal_friendly());
        assert!(Tick::of(0.03125).unwrap().is_decimal_friendly());
        assert!(!Tick::of(0.03).unwrap().is_decimal_friendly());
    }

    #[test]
    fn divisibility_of_steps() {
        let quarter = Tick::of(0.25).unwrap(); // 25 · 10⁻²
        assert!(!quarter.divides(2, 1)); // 0,2
        assert!(quarter.divides(5, 1)); // 0,5
        assert!(quarter.divides(1, 2)); // 1
        assert!(!quarter.divides(1, 1)); // 0,1
        let three = Tick::of(0.03).unwrap();
        assert!((0..40).all(|e| [1, 2, 5].iter().all(|&c| !three.divides(c, e))));
        assert!(three.divides(3, 0));
    }

    #[test]
    fn scaled_text_is_exact() {
        assert_eq!(scaled(12345, -2, 2), "123.45");
        assert_eq!(scaled(5, -3, 3), "0.005");
        assert_eq!(scaled(-5, -3, 3), "-0.005");
        assert_eq!(scaled(2, 3, 0), "2000");
        assert_eq!(scaled(2, 3, 2), "2000.00");
        assert_eq!(scaled(0, -2, 2), "0.00");
        assert_eq!(scaled(0, 2, 2), "0.00");
        assert_eq!(scaled(0, 3, 0), "0");
        assert_eq!(scaled(5, -1, 2), "0.50");
        assert_eq!(scaled(45001, -1, 2), "4500.10");
        // Zu wenige Stellen verlangt: so viele wie nötig.
        assert_eq!(scaled(5, -3, 1), "0.005");
    }

    #[test]
    fn units_parse_back() {
        assert_eq!(parse_units("4500.25", 2), Some(450_025));
        assert_eq!(parse_units("4500.5", 2), Some(450_050));
        assert_eq!(parse_units("-0.05", 2), Some(-5));
        assert_eq!(parse_units("12", 0), Some(12));
        assert_eq!(parse_units("0.125", 2), None);
        assert_eq!(parse_units("1e5", 2), None);
        assert_eq!(parse_units(".5", 2), None);
    }
}
