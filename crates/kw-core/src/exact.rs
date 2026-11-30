//! Exakte Zeilen für die Ansicht (Plan S2.1).
//!
//! Die Zeile eines Preises ist `⌊(hi − p) · Höhe / (hi − lo)⌋` über den
//! reellen Zahlen, die die `f64`-Werte genau darstellen. Die Kommarechnung
//! trifft das fast immer. Liegt ihr Ergebnis aber sehr nahe an einer ganzen
//! Zahl, wird mit ganzen Zahlen nachgeprüft. Jeder endliche `f64`-Wert ist
//! `m · 2^e` mit ganzem `m` (`|m| < 2⁵³`) und `e ≥ −1074`. Damit lässt sich
//! das Vorzeichen von `hi · (Höhe − k) − p · Höhe + lo · k` exakt bestimmen,
//! nach Angleichen der Exponenten in einer festen Zahl von 64-Bit-Wörtern.

use std::cmp::Ordering;

/// Wörter für eine Summe aus drei Gliedern: Exponentenabstand bis
/// 971 + 1074 = 2045 Bit, Glied bis 117 Bit, Übertrag 2 Bit, also unter
/// 2176 Bit = 34 Wörter.
const WORDS: usize = 36;

/// Exakt wird gerechnet, solange die wahre Zeile betragsmäßig unter 2⁵⁰
/// liegt. Die Kommazahl weicht dort um weniger als 1 ab; geprüft wird
/// deshalb bis 2⁵⁰ + 2. Weiter draußen liegt die Zeile weit außerhalb jeder
/// Fläche (Höhe ≤ 2³²); dort stimmt die Seite, die genaue Zeile ist ohne
/// Belang.
const EXACT_LIMIT: f64 = (1u64 << 50) as f64 + 2.0;

/// Fehlerschranke der Kommarechnung `((hi − p) · Höhe) / (hi − lo)`: drei
/// Rundungen mit je höchstens 2⁻⁵³ relativ, dazu höchstens 2⁻¹⁰⁷⁵ absolut
/// beim Unterlauf. Mit Reserve: 2⁻⁴⁹ relativ und 2⁻¹⁰⁰⁰ absolut. Der
/// Halbierungsweg für Werte nahe `f64::MAX` hat eine Rundung mehr und
/// bleibt auch darunter.
const TOL_REL: f64 = 1.0 / (1u64 << 49) as f64;
const TOL_ABS: f64 = f64::from_bits(23u64 << 52); // 2^(23 − 1023)

/// `m · 2^e` einer endlichen Zahl, `m` mit Vorzeichen.
fn split(x: f64) -> (i64, i32) {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = (bits & ((1u64 << 52) - 1)) as i64;
    let (m, e) = if exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1i64 << 52), exp - 1075)
    };
    if bits >> 63 == 1 { (-m, e) } else { (m, e) }
}

/// Addiert `v · 2^shift` auf eine Zahl aus Wörtern (niedrigstes zuerst).
fn add_shifted(acc: &mut [u64; WORDS], v: u128, shift: u32) {
    let (idx, bit) = ((shift / 64) as usize, shift % 64);
    let (lo, hi) = (v as u64, (v >> 64) as u64);
    let words = if bit == 0 {
        [lo, hi, 0]
    } else {
        [
            lo << bit,
            (hi << bit) | (lo >> (64 - bit)),
            hi >> (64 - bit),
        ]
    };
    let mut i = idx;
    let mut carry = 0u64;
    for w in words {
        let (s1, c1) = acc[i].overflowing_add(w);
        let (s2, c2) = s1.overflowing_add(carry);
        acc[i] = s2;
        carry = u64::from(c1 || c2);
        i += 1;
    }
    while carry != 0 {
        let (s, c) = acc[i].overflowing_add(carry);
        acc[i] = s;
        carry = u64::from(c);
        i += 1;
    }
}

/// Vorzeichen von `Σ xᵢ · nᵢ`, exakt; `xᵢ` endlich, `|nᵢ| < 2⁶⁴`.
pub(crate) fn sign_of_sum(terms: [(f64, i128); 3]) -> Ordering {
    // |m| < 2⁵³ und |n| < 2⁶⁴: das Produkt passt in i128.
    let parts = terms.map(|(x, n)| {
        let (m, e) = split(x);
        (i128::from(m) * n, e)
    });
    let Some(base) = parts.iter().filter(|p| p.0 != 0).map(|p| p.1).min() else {
        return Ordering::Equal;
    };
    let mut pos = [0u64; WORDS];
    let mut neg = [0u64; WORDS];
    for (c, e) in parts {
        let acc = match c.cmp(&0) {
            Ordering::Greater => &mut pos,
            Ordering::Less => &mut neg,
            Ordering::Equal => continue,
        };
        // e − base ≤ 971 + 1074, passt in u32.
        add_shifted(acc, c.unsigned_abs(), (e - base) as u32);
    }
    for i in (0..WORDS).rev() {
        match pos[i].cmp(&neg[i]) {
            Ordering::Equal => continue,
            o => return o,
        }
    }
    Ordering::Equal
}

/// `(hi − p) · Höhe ≥ k · (hi − lo)`, exakt.
fn at_or_below(hi: f64, lo: f64, p: f64, height: u32, k: i64) -> bool {
    let (h, k) = (i128::from(height), i128::from(k));
    sign_of_sum([(hi, h - k), (p, -h), (lo, k)]) != Ordering::Less
}

/// `⌊x · n⌋` exakt und ob `x · n` ganz ist, für `0 ≤ x < 2`.
pub(crate) fn floor_times(x: f64, n: i64) -> (i128, bool) {
    let (m, e) = split(x);
    // |m| < 2⁵³ und |n| < 2⁶³: passt in i128.
    let t = i128::from(m) * i128::from(n);
    if e >= 0 {
        // Nur bei x ≥ 2⁵³, außerhalb der Vorbedingung.
        return (t.saturating_mul(1i128 << e.min(126)), true);
    }
    let s = e.unsigned_abs();
    if s >= 127 {
        return (if t >= 0 { 0 } else { -1 }, t == 0);
    }
    (t >> s, t & ((1i128 << s) - 1) == 0)
}

/// `⌊(hi − p) · Höhe / (hi − lo)⌋` über den reellen Zahlen. `approx` ist die
/// Kommarechnung derselben Größe. Exakt, solange die wahre Zeile betragsmäßig
/// unter 2⁵⁰ liegt; weiter
/// draußen `⌊approx⌋` gesättigt, mit richtiger Seite. Ohne endliche Werte
/// mit `hi > lo` ebenfalls `⌊approx⌋` (NaN ergibt 0).
pub(crate) fn floor_row(hi: f64, lo: f64, p: f64, height: u32, approx: f64) -> i64 {
    let valid = hi.is_finite() && lo.is_finite() && p.is_finite() && hi > lo;
    // `is_nan` zuerst: NaN fällt so nicht durch den Vergleich.
    if !valid || approx.is_nan() || approx.abs() >= EXACT_LIMIT {
        // `as` sättigt und macht NaN zu 0.
        return approx.floor() as i64;
    }
    let r = approx.floor();
    let f = approx - r;
    let tol = approx.abs() * TOL_REL + TOL_ABS;
    let r = r as i64;
    if f > tol && 1.0 - f > tol {
        return r;
    }
    // Der Fehler ist kleiner als 1: die wahre Zeile ist r − 1, r oder r + 1,
    // nämlich das größte k mit (hi − p) · Höhe ≥ k · (hi − lo).
    for k in [r + 1, r] {
        if at_or_below(hi, lo, p, height, k) {
            return k;
        }
    }
    r - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pow2(e: i32) -> f64 {
        2f64.powi(e)
    }

    #[test]
    fn tolerance_constant_is_two_to_the_minus_1000() {
        assert_eq!(TOL_ABS, pow2(-1000));
        assert_eq!(TOL_REL, pow2(-49));
    }

    #[test]
    fn split_is_exact() {
        for x in [
            1.0,
            -1.5,
            0.1,
            f64::MAX,
            -f64::MAX,
            5e-324,
            f64::MIN_POSITIVE,
            1e16,
        ] {
            let (m, e) = split(x);
            assert_eq!(
                m as f64 * pow2(e.max(-1022)) * pow2((e + 1022).min(0)),
                x,
                "{x}"
            );
        }
        assert_eq!(split(0.0), (0, -1074));
    }

    #[test]
    fn sign_across_the_whole_exponent_range() {
        let big = pow2(1000);
        let tiny = 5e-324;
        assert_eq!(
            sign_of_sum([(big, 1), (tiny, 1), (big, -1)]),
            Ordering::Greater
        );
        assert_eq!(
            sign_of_sum([(big, 1), (tiny, -1), (big, -1)]),
            Ordering::Less
        );
        assert_eq!(
            sign_of_sum([(big, 3), (tiny, 0), (big, -3)]),
            Ordering::Equal
        );
        assert_eq!(
            sign_of_sum([(1.0, 3), (0.5, -6), (0.0, 5)]),
            Ordering::Equal
        );
        assert_eq!(
            sign_of_sum([
                (f64::MAX, i128::from(u64::MAX)),
                (-f64::MAX, i128::from(u64::MAX)),
                (tiny, 1)
            ]),
            Ordering::Greater
        );
        assert_eq!(
            sign_of_sum([(0.0, 1), (0.0, -1), (-0.0, 7)]),
            Ordering::Equal
        );
    }

    #[test]
    fn rows_at_the_extremes_are_exact() {
        // hi = 2¹⁰⁰⁰, lo = −2¹⁰⁰⁰, Höhe 700: p = 0 liegt genau auf Zeile 350.
        let (hi, lo) = (pow2(1000), -pow2(1000));
        let approx = |p: f64| (hi - p) * 700.0 / (hi - lo);
        assert_eq!(floor_row(hi, lo, 0.0, 700, approx(0.0)), 350);
        // Ein Hauch darüber gehört in die Zeile darüber, ein Hauch darunter bleibt.
        assert_eq!(floor_row(hi, lo, 5e-324, 700, approx(5e-324)), 349);
        assert_eq!(floor_row(hi, lo, -5e-324, 700, approx(-5e-324)), 350);
        // Rand der Fläche: hi auf Zeile 0, lo auf Zeile 700 (unter der Fläche).
        assert_eq!(floor_row(hi, lo, hi, 700, approx(hi)), 0);
        assert_eq!(floor_row(hi, lo, lo, 700, approx(lo)), 700);
    }

    #[test]
    fn floor_times_is_exact() {
        assert_eq!(floor_times(0.5, 7), (3, false));
        assert_eq!(floor_times(0.5, 8), (4, true));
        assert_eq!(floor_times(0.0, 8), (0, true));
        assert_eq!(floor_times(pow2(-54), 524_288), (0, false));
        assert_eq!(floor_times(5e-324, i64::MAX), (0, false));
        assert_eq!(floor_times(1.5, -3), (-5, false));
        assert_eq!(
            floor_times(1.0f64.next_down(), 1 << 53),
            ((1 << 53) - 1, true)
        );
    }

    #[test]
    fn row_just_below_the_cutoff_is_exact() {
        // Codex S2-R3 Nr. 5: hi = 2⁵⁰, lo = 2⁵⁰ − 1, p = 2⁻¹⁰, Höhe 1:
        // wahr 2⁵⁰ − 2⁻¹⁰, Kommazahl 2⁵⁰.
        let (hi, lo, p) = (pow2(50), pow2(50) - 1.0, pow2(-10));
        let approx = (hi - p) * 1.0 / (hi - lo);
        assert_eq!(approx, pow2(50));
        assert_eq!(floor_row(hi, lo, p, 1, approx), (1i64 << 50) - 1);
    }

    #[test]
    fn non_finite_or_far_rows_fall_back_to_the_approximation() {
        assert_eq!(floor_row(1.0, 0.0, f64::NAN, 10, f64::NAN), 0);
        assert_eq!(floor_row(1.0, 0.0, -1e300, 10, 1e301), i64::MAX);
        assert_eq!(floor_row(1.0, 0.0, 1e300, 10, -1e301), i64::MIN);
        assert_eq!(floor_row(0.0, 1.0, 0.5, 10, 5.0), 5);
    }
}
