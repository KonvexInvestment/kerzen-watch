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

/// Eine Zahl in Dezimalschreibweise (auch mit Exponent, wie JSON sie
/// erlaubt) als (negativ, Ziffern ohne führende Nullen, Nachkommastellen
/// ohne Endnullen): `2687.80` → (false, „26878“, 1), `1e-7` → (false, „1“,
/// 7). Null ist nie negativ. `None` für alles andere.
pub fn normalized(text: &str) -> Option<(bool, String, u32)> {
    let (neg, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (mantissa, exp) = match body.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
        None => (body, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if int.is_empty() || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut digits = format!("{int}{frac}");
    let mut scale = i64::try_from(frac.len()).ok()? - i64::from(exp);
    if scale < 0 {
        digits.extend(std::iter::repeat_n('0', usize::try_from(-scale).ok()?));
        scale = 0;
    }
    while scale > 0 && digits.ends_with('0') {
        digits.pop();
        scale -= 1;
    }
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some((false, "0".into(), 0));
    }
    Some((neg, digits.to_string(), u32::try_from(scale).ok()?))
}

/// `text` ist genau der Wert von `x`, so wie seine kürzeste Darstellung
/// ihn schreibt: Der Text hat nicht mehr Stellen, als der `f64` trägt.
/// Nur dann zeigt die Anzeige des `f64` den Text der Datei.
pub fn is_exact(text: &str, x: f64) -> bool {
    x.is_finite() && normalized(text).is_some_and(|n| Some(n) == normalized(&x.to_string()))
}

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

/// Höchstens so viele Nachkommastellen rundet [`add_decimal`].
const ADD_DECIMALS_MAX: u32 = 10;

/// `a + b` als Dezimalsumme: gerundet auf die größere Zahl von
/// Nachkommastellen der beiden ([`shortest_decimals`]), also der `f64`, der
/// dem Dezimalwert der Summe am nächsten liegt. So bleibt die Summe zweier
/// Preise auf dem Raster ihrer Ticks: `16.4 + 1.65` ist `18.05`, nicht
/// `18.049999999999997`, und die Anzeige zeigt keine Rundungsreste. Haben
/// die Summanden schon mehr als 10 Stellen (Rundungsreste) oder ist die
/// Summe nicht endlich, bleibt sie, wie `f64` sie rechnet.
pub fn add_decimal(a: f64, b: f64) -> f64 {
    let sum = a + b;
    let d = shortest_decimals(a).max(shortest_decimals(b));
    if !sum.is_finite() || d > ADD_DECIMALS_MAX {
        return sum;
    }
    let p = 10f64.powi(d as i32);
    // Ab 2⁵⁰ Einheiten trägt `sum · p` die Einheit nicht mehr sicher; dann
    // ist die Summe schon der nächste `f64` (Codex Abgelaufene R1).
    if sum.abs() * p >= 2f64.powi(50) {
        return sum;
    }
    let rounded = (sum * p).round() / p;
    if rounded.is_finite() && (rounded - sum).abs() <= 1e-9 * sum.abs().max(1.0) {
        rounded
    } else {
        sum
    }
}

/// `x` mit genau `decimals` Nachkommastellen. Reicht die kürzeste
/// Darstellung (der Rohwert), wird sie nur mit Nullen aufgefüllt und bleibt
/// Ziffer für Ziffer erhalten. Hat sie mehr Stellen, wird diese
/// Dezimaldarstellung kaufmännisch gerundet (ab 5 weg von null), nicht die
/// Binärzahl dahinter (Codex S4 R2): `10.000000085` ergibt mit 8 Stellen
/// `10.00000009`, gleich welcher `f64` dem Text am nächsten liegt.
pub fn format_fixed(x: f64, decimals: u32) -> String {
    if !x.is_finite() {
        return x.to_string();
    }
    let s = x.to_string();
    let (neg, body) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.as_str()),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let d = decimals as usize;
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(d)).collect();
    digits.extend(std::iter::repeat_n(b'0', d.saturating_sub(frac.len())));
    if frac.as_bytes().get(d).is_some_and(|&b| b >= b'5') {
        // Aufrunden mit Übertrag, notfalls eine Stelle mehr vorn.
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let int_len = digits.len() - d;
    let mut out = String::with_capacity(digits.len() + 2);
    if neg && digits.iter().any(|&b| b != b'0') {
        out.push('-');
    }
    out.push_str(std::str::from_utf8(&digits[..int_len]).unwrap_or("0"));
    if d > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&digits[int_len..]).unwrap_or(""));
    }
    out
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
    fn decimal_sums_stay_on_the_decimal_grid() {
        // Erfundene Kurse mit Tick 0.05: Differenz und Summe ohne
        // Rundungsreste (`31.15 - 28.7` ist in `f64` `2.4499999999999993`).
        assert_eq!(add_decimal(31.15, -28.7), 2.45);
        assert_eq!(shortest_decimals(add_decimal(31.15, -28.7)), 2);
        assert_eq!(add_decimal(13.4, 2.45), 15.85);
        assert_eq!(add_decimal(0.1, 0.2), 0.3);
        assert_eq!(add_decimal(2183.4, -0.1), 2183.3);
        // Binär exakte Ticks ändern sich nicht.
        assert_eq!(add_decimal(6487.25, 65.5), 6552.75);
        assert_eq!(add_decimal(-1.45, 1.45), 0.0);
        // Schon verrauschte Summanden: Summe wie `f64` sie rechnet.
        let noisy = 0.1 + 0.2;
        assert_eq!(add_decimal(noisy, 1.0), noisy + 1.0);
        assert!(add_decimal(f64::MAX, f64::MAX).is_infinite());
        // Zu viele Einheiten für eine sichere Skalierung: die Summe selbst.
        assert_eq!(
            add_decimal(1_000_000.0, 0.000_000_000_1),
            1_000_000.0 + 0.000_000_000_1
        );
        assert!(add_decimal(f64::NAN, 1.0).is_nan());
    }

    #[test]
    fn fixed_text_keeps_the_raw_digits() {
        assert_eq!(format_fixed(4500.5, 2), "4500.50");
        assert_eq!(format_fixed(100.0, 0), "100");
        assert_eq!(format_fixed(100.0, 2), "100.00");
        assert_eq!(format_fixed(17.05, 2), "17.05");
        assert_eq!(format_fixed(0.1 + 0.2, 8), "0.30000000");
        // Gerundet wird der Dezimaltext, ab 5 weg von null.
        assert_eq!(format_fixed(0.125, 2), "0.13");
        assert_eq!(format_fixed(-0.125, 2), "-0.13");
        assert_eq!(format_fixed(10.000000085, 8), "10.00000009");
        assert_eq!(format_fixed(20000000.000000264, 8), "20000000.00000026");
        assert_eq!(format_fixed(9.996, 2), "10.00");
        assert_eq!(format_fixed(-0.004, 2), "0.00");
        assert_eq!(format_fixed(-0.006, 2), "-0.01");
        assert_eq!(format_fixed(99.5, 0), "100");
        assert_eq!(format_fixed(-1.5, 1), "-1.5");
        // Zahlentexte, die genau ihr f64 sind (Codex S4 R3).
        assert!(is_exact("2687.80", 2687.8));
        assert!(is_exact("1e-7", 1e-7));
        assert!(is_exact("-0", 0.0));
        assert!(is_exact("10.000000085", 10.000000085));
        assert!(!is_exact("10.0000000849999999", 10.000000085));
        assert!(!is_exact("1.00000000000000001", 1.0));
        assert!(!is_exact("abc", 1.0));
        assert_eq!(normalized("0.0500"), Some((false, "5".into(), 2)));
        assert_eq!(normalized("-1.5E2"), Some((true, "150".into(), 0)));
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
