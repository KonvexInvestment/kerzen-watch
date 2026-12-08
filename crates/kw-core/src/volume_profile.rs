//! Volumenprofil eines Kerzenbereichs ([`Indicator::VolumeProfile`]), rein.
//!
//! - **Zeilen:** Der Bereich vom kleinsten Tief bis zum größten Hoch der
//!   Kerzen wird in gleich hohe Zeilen geteilt, von unten gezählt. Eine
//!   Zeile umfasst ihre untere Kante, nicht die obere; die oberste auch das
//!   größte Hoch.
//! - **Verteilung:** Das Volumen jeder Kerze verteilt sich gleichmäßig über
//!   ihre Spanne von Tief bis Hoch; jede Zeile bekommt den Anteil, um den
//!   sie die Spanne überlappt. Eine Kerze ohne Spanne (Tief gleich Hoch)
//!   gibt ihr ganzes Volumen der Zeile ihres Preises. Gerechnet wird in
//!   Zeilen ab dem Tief des Bereichs: Die Kanten sind dort ganze Zahlen,
//!   jede ganz überdeckte Zeile bekommt genau denselben Anteil, und ein
//!   Preis, der bis auf Rundung auf einer Kante liegt, zählt genau auf ihr,
//!   also zur Zeile darüber (Codex Analyse R1). Als Rundung gilt eine
//!   Abweichung bis [`PRICE_NOISE`] des Preises, mindestens [`EDGE_SNAP`]
//!   Zeilen (Codex Analyse R2).
//! - **Kontrollpunkt:** die Zeile mit dem größten Volumen; bei Gleichstand
//!   die nähere zur Mitte des Bereichs, dann die untere.
//! - **Wertbereich:** ab dem Kontrollpunkt so lange je Schritt die größere
//!   der beiden Nachbarzeilen (unter und über dem bisherigen Bereich) dazu,
//!   bis er [`VALUE_AREA_SHARE`] des Volumens hat; bei gleichem Volumen
//!   beide, am Rand die eine, die bleibt.
//! - **Gleichstand:** Volumen, die sich um höchstens [`VOLUME_NOISE`] des
//!   ganzen Volumens unterscheiden, gelten als gleich; ebenso erreicht der
//!   Wertbereich sein Ziel bis auf diese Rundung. Die Anteile aus
//!   Dezimalpreisen sind nur bis auf wenige Stellen der letzten Binärziffer
//!   genau (Codex Analyse R2 und R3).
//! - **Ohne Volumen** (etwa Indizes) oder ohne Preisspanne gibt es kein
//!   Profil.
//!
//! [`Indicator::VolumeProfile`]: crate::indicators::Indicator::VolumeProfile

use std::sync::Mutex;

use crate::bar::Bar;

/// Anteil des Volumens im Wertbereich.
pub const VALUE_AREA_SHARE: f64 = 0.7;
/// Ein Preis, der höchstens so viele Zeilen neben einer Kante liegt, liegt
/// auf ihr: Rundung der Dezimalpreise, keine echte Lage.
pub const EDGE_SNAP: f64 = 1e-9;
/// Abweichung als Anteil des Preises, die noch als Rundung eines
/// Dezimalpreises gilt (etwa 4500 Stellen der letzten Binärziffer; echte
/// Ticks sind um Größenordnungen gröber).
pub const PRICE_NOISE: f64 = 1e-12;
/// Höchstens so viele Zeilen gelten als Rundung, auch bei sehr schmalen
/// Bereichen hoher Preise.
pub const MAX_SNAP: f64 = 1e-3;
/// Rundung des Volumens als Anteil des ganzen Volumens: Zeilen, die sich
/// höchstens so weit unterscheiden, sind gleich, und so weit darf die Summe
/// des Wertbereichs unter dem Ziel liegen. Die Anteile aus Dezimalpreisen
/// weichen um etwa Preis / Spanne der Kerze · 2⁻⁵² ab, bei Spannen von einem
/// Tick also um höchstens etwa 1e-10; echte Unterschiede, die kleiner als
/// 1e-9 des Volumens sind, ändern nichts Sichtbares.
pub const VOLUME_NOISE: f64 = 1e-9;

/// Volumen je Preiszeile eines Kerzenbereichs.
#[derive(Debug, Clone, PartialEq)]
pub struct VolumeProfile {
    /// Untere Kante der untersten Zeile: das kleinste Tief.
    pub low: f64,
    /// Obere Kante der obersten Zeile: das größte Hoch.
    pub high: f64,
    /// Volumen je Zeile, von unten nach oben.
    pub volumes: Vec<f64>,
    /// Zeile mit dem größten Volumen (Kontrollpunkt).
    pub control: usize,
    /// Unterste und oberste Zeile des Wertbereichs, beide eingeschlossen.
    pub value_area: (usize, usize),
}

impl VolumeProfile {
    /// Zahl der Zeilen.
    pub fn rows(&self) -> usize {
        self.volumes.len()
    }

    /// Untere und obere Preiskante der Zeile `row`.
    pub fn row_edges(&self, row: usize) -> (f64, f64) {
        (
            edge(self.low, self.high, self.rows(), row),
            edge(self.low, self.high, self.rows(), row + 1),
        )
    }

    /// Preis in der Mitte des Kontrollpunkts.
    pub fn control_price(&self) -> f64 {
        let (lo, hi) = self.row_edges(self.control);
        lo + (hi - lo) / 2.0
    }

    /// `true`, wenn die Zeile im Wertbereich liegt.
    pub fn in_value_area(&self, row: usize) -> bool {
        (self.value_area.0..=self.value_area.1).contains(&row)
    }

    /// Volumen aller Zeilen.
    pub fn total(&self) -> f64 {
        self.volumes.iter().sum()
    }

    /// Größtes Volumen einer Zeile (das des Kontrollpunkts).
    pub fn max_volume(&self) -> f64 {
        self.volumes[self.control]
    }
}

/// Kante `k` (0 bis `rows`) zwischen `low` und `high`; die oberste ist genau
/// `high`.
fn edge(low: f64, high: f64, rows: usize, k: usize) -> f64 {
    if k >= rows {
        high
    } else {
        low + (high - low) * (k as f64 / rows as f64)
    }
}

/// Rundung in Zeilen für den Bereich `low` bis `high`: [`PRICE_NOISE`] des
/// größten Preises, umgerechnet in Zeilen, mindestens [`EDGE_SNAP`] und
/// höchstens [`MAX_SNAP`].
fn snap_rows(low: f64, high: f64, rows: usize) -> f64 {
    let row_height = (high - low) / rows as f64;
    let noise = low.abs().max(high.abs()) * PRICE_NOISE / row_height;
    if noise.is_finite() {
        noise.clamp(EDGE_SNAP, MAX_SNAP)
    } else {
        MAX_SNAP
    }
}

/// Lage eines Preises in Zeilen ab `low` (`0` bis `rows`); liegt sie bis
/// auf [`snap_rows`] an einer Kante, genau auf dieser.
fn unit(price: f64, low: f64, high: f64, rows: usize) -> f64 {
    let u = (price - low) / (high - low) * rows as f64;
    let k = u.round();
    if (u - k).abs() <= snap_rows(low, high, rows) {
        k
    } else {
        u
    }
}

/// Zeile zu einer Lage in Zeilen: die, deren untere Kante nicht über ihr
/// liegt, begrenzt auf `0..rows`.
fn row_at(u: f64, rows: usize) -> usize {
    (u.floor().max(0.0) as usize).min(rows - 1)
}

/// Kerze mit Volumen und gültiger Spanne (Tief nicht über Hoch).
fn counts(bar: &Bar) -> bool {
    bar.volume > 0.0
        && bar.volume.is_finite()
        && bar.low.is_finite()
        && bar.high.is_finite()
        && bar.low <= bar.high
}

/// Volumenprofil der Kerzen `bars` mit `rows` Zeilen; `None` ohne Zeilen,
/// ohne Preisspanne oder ohne Volumen.
pub fn volume_profile(bars: &[Bar], rows: u32) -> Option<VolumeProfile> {
    let n = usize::try_from(rows).ok().filter(|&n| n > 0)?;
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in bars.iter().filter(|b| counts(b)) {
        low = low.min(bar.low);
        high = high.max(bar.high);
    }
    if !(low.is_finite() && high.is_finite() && high > low) {
        return None;
    }
    let mut volumes = vec![0.0; n];
    for bar in bars.iter().filter(|b| counts(b)) {
        let v = bar.volume;
        let (u0, u1) = (unit(bar.low, low, high, n), unit(bar.high, low, high, n));
        let width = u1 - u0;
        if width <= 0.0 {
            volumes[row_at(u1, n)] += v;
            continue;
        }
        let (first, last) = (row_at(u0, n), row_at(u1, n));
        for (j, slot) in volumes.iter_mut().enumerate().take(last + 1).skip(first) {
            // Ganz überdeckte Zeilen: genau 1, ihr Anteil also gleich.
            let overlap = u1.min((j + 1) as f64) - u0.max(j as f64);
            if overlap > 0.0 {
                *slot += v * (overlap / width);
            }
        }
    }
    let total: f64 = volumes.iter().sum();
    if !(total > 0.0 && total.is_finite()) {
        return None;
    }
    let noise = VOLUME_NOISE * total;
    let control = control_row(&volumes, noise);
    let value_area = value_area(&volumes, control, total, noise);
    Some(VolumeProfile {
        low,
        high,
        volumes,
        control,
        value_area,
    })
}

/// Zeile mit dem größten Volumen; bei Gleichstand (bis auf `noise`) die
/// nähere zur Mitte, dann die untere.
fn control_row(volumes: &[f64], noise: f64) -> usize {
    let n = volumes.len();
    let top = volumes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // Abstand zur Mitte in halben Zeilen: |2·j − (n − 1)|. Erst alle
    // Zeilen, die bis auf die Rundung das größte Volumen haben, dann unter
    // ihnen die mittlere, dann die untere.
    (0..n)
        .filter(|&j| volumes[j] >= top - noise)
        .min_by_key(|&j| ((2 * j).abs_diff(n - 1), j))
        .unwrap_or(0)
}

/// Wertbereich um `control` mit mindestens [`VALUE_AREA_SHARE`] von
/// `total`: je Schritt die größere Nachbarzeile, bei Gleichstand (bis auf
/// `noise`) beide.
fn value_area(volumes: &[f64], control: usize, total: f64, noise: f64) -> (usize, usize) {
    // Ziel abzüglich der Rundung: Neun Zeilen zu 0,9 von zehn ergeben in
    // anderer Reihenfolge summiert 6,3 und 6,300000000000001.
    let target = VALUE_AREA_SHARE * total - noise;
    let (mut lo, mut hi) = (control, control);
    let mut sum = volumes[control];
    while sum < target {
        let below = lo.checked_sub(1).map(|j| volumes[j]);
        let above = volumes.get(hi + 1).copied();
        match (below, above) {
            (Some(b), Some(a)) if a > b + noise => {
                hi += 1;
                sum += a;
            }
            (Some(b), Some(a)) if b > a + noise => {
                lo -= 1;
                sum += b;
            }
            (Some(b), Some(a)) => {
                lo -= 1;
                hi += 1;
                sum += a + b;
            }
            (Some(b), None) => {
                lo -= 1;
                sum += b;
            }
            (None, Some(a)) => {
                hi += 1;
                sum += a;
            }
            (None, None) => break,
        }
    }
    (lo, hi)
}

/// Wofür ein Profil gerechnet wurde: sichtbare Kerzen `start..end` mit
/// den Zeiten ihrer ersten und letzten Kerze, und die Zahl der Zeilen. Die
/// Länge der Reihe gehört nicht dazu: Eine neue Kerze hinter dem Bereich
/// ändert sein Profil nicht (Codex Analyse R2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileKey {
    pub start: usize,
    pub end: usize,
    pub first_time: i64,
    pub last_time: i64,
    pub rows: u32,
}

impl ProfileKey {
    /// Schlüssel für die Kerzen `range` aus `bars`.
    pub fn of(bars: &[Bar], range: std::ops::Range<usize>, rows: u32) -> ProfileKey {
        let time = |i: Option<usize>| i.and_then(|i| bars.get(i)).map_or(0, |b| b.time);
        ProfileKey {
            start: range.start,
            end: range.end,
            first_time: time(Some(range.start)),
            last_time: time(range.end.checked_sub(1)),
            rows,
        }
    }
}

/// Zwischenspeicher für das zuletzt gezeichnete Profil eines Indikators.
/// Bewegungen des Fadenkreuzes und der Takt des Countdowns zeichnen nur
/// neu; gerechnet wird erst bei einem anderen Ausschnitt, einer anderen
/// Zeilenzahl oder wenn die Auswahl ([`crate::indicators::IndicatorSet`])
/// meldet, dass sich Kerzen im Bereich geändert haben ([`Self::clear_from`],
/// bei vollem Ersatz [`Self::clear`]).
///
/// Zählt nicht für Gleichheit; eine Kopie nimmt den Inhalt mit.
#[derive(Default)]
pub struct ProfileCache(Mutex<Option<(ProfileKey, Option<VolumeProfile>)>>);

impl ProfileCache {
    /// Das Profil zu `key`: aus dem Speicher, sonst mit `compute` gerechnet
    /// und gemerkt (auch „kein Profil“).
    pub fn get_or_compute(
        &self,
        key: ProfileKey,
        compute: impl FnOnce() -> Option<VolumeProfile>,
    ) -> Option<VolumeProfile> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, profile)) = slot.as_ref()
            && *k == key
        {
            return profile.clone();
        }
        let profile = compute();
        *slot = Some((key, profile.clone()));
        profile
    }

    /// Vergisst das gemerkte Profil (die Kerzen haben sich geändert).
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Vergisst das gemerkte Profil nur, wenn sein Bereich Kerzen ab
    /// `index` enthält (geändert oder neu); eines weiter vorn in der
    /// Historie bleibt.
    pub fn clear_from(&self, index: usize) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|(key, _)| key.end > index) {
            *slot = None;
        }
    }

    /// `true`, wenn ein Profil gemerkt ist.
    pub fn is_filled(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

impl Clone for ProfileCache {
    fn clone(&self) -> ProfileCache {
        ProfileCache(Mutex::new(
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        ))
    }
}

impl PartialEq for ProfileCache {
    fn eq(&self, _: &ProfileCache) -> bool {
        true
    }
}

impl std::fmt::Debug for ProfileCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProfileCache")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Erfundene Kerze; Eröffnung gleich Tief, Schluss gleich Hoch.
    fn bar(low: f64, high: f64, volume: f64) -> Bar {
        let bar = Bar {
            time: 1_800_000_000,
            open: low,
            high,
            low,
            close: high,
            volume,
        };
        bar.validate().unwrap();
        bar
    }

    #[test]
    fn volume_spreads_evenly_over_the_rows_a_bar_covers() {
        // Bereich 100 bis 108, vier Zeilen zu je 2: [100, 102), [102, 104),
        // [104, 106), [106, 108].
        // Kerze A 100 bis 108, Volumen 800: je Zeile 200.
        // Kerze B 101 bis 105, Volumen 400 (Spanne 4): Zeile 0 ein Viertel
        //   (101 bis 102) = 100, Zeile 1 die Hälfte = 200, Zeile 2 ein
        //   Viertel = 100.
        // Kerze C 103 bis 104, Volumen 60: ganz in Zeile 1.
        // Summe: 300, 460, 300, 200.
        let bars = [
            bar(100.0, 108.0, 800.0),
            bar(101.0, 105.0, 400.0),
            bar(103.0, 104.0, 60.0),
        ];
        let p = volume_profile(&bars, 4).unwrap();
        assert_eq!((p.low, p.high), (100.0, 108.0));
        assert_eq!(p.volumes, [300.0, 460.0, 300.0, 200.0]);
        assert_eq!(p.total(), 1260.0);
        assert_eq!(p.rows(), 4);
        assert_eq!(p.row_edges(0), (100.0, 102.0));
        assert_eq!(p.row_edges(3), (106.0, 108.0));
        // Kontrollpunkt Zeile 1, Mitte 103.
        assert_eq!(p.control, 1);
        assert_eq!(p.control_price(), 103.0);
        assert_eq!(p.max_volume(), 460.0);
    }

    #[test]
    fn bars_without_a_range_go_to_the_row_of_their_price() {
        // Bereich 10 bis 14 aus der ersten Kerze, zwei Zeilen [10, 12) und
        // [12, 14]. Kerzen ohne Spanne bei 11 (Zeile 0), genau auf der
        // Kante 12 (obere Zeile) und bei 14 (oberste Zeile).
        let bars = [
            bar(10.0, 14.0, 100.0),
            bar(11.0, 11.0, 7.0),
            bar(12.0, 12.0, 30.0),
            bar(14.0, 14.0, 5.0),
        ];
        let p = volume_profile(&bars, 2).unwrap();
        assert_eq!(p.volumes, [57.0, 85.0]);
    }

    #[test]
    fn fully_covered_rows_get_exactly_the_same_share() {
        // Eine Kerze 100 bis 101, Volumen 100, fünf Zeilen: je genau 20.
        // Gleichstand überall, der Kontrollpunkt liegt in der Mitte bei
        // 100,50, der Wertbereich wächst gleichmäßig nach beiden Seiten
        // (20, dann 60, dann 100). Codex Analyse R1.
        let p = volume_profile(&[bar(100.0, 101.0, 100.0)], 5).unwrap();
        assert_eq!(p.volumes, [20.0; 5]);
        assert_eq!(p.control, 2);
        assert!(
            (p.control_price() - 100.5).abs() < 1e-9,
            "{}",
            p.control_price()
        );
        assert_eq!(p.value_area, (0, 4));
        // Dasselbe mit Dezimalpreisen und mehr Zeilen: alle gleich.
        for rows in [3, 7, 10, 24] {
            let p = volume_profile(&[bar(4123.25, 4127.75, 900.0)], rows).unwrap();
            let first = p.volumes[0];
            assert!(
                p.volumes.iter().all(|&v| v == first),
                "{rows}: {:?}",
                p.volumes
            );
            assert_eq!(p.control, (rows as usize - 1) / 2);
        }
    }

    #[test]
    fn prices_on_an_edge_belong_to_the_row_above() {
        // Bereich 100,01 bis 100,03, zwei Zeilen; die Kante 100,02 ist als
        // Dezimalzahl nicht genau. Kerze 100,02 bis 100,03 liegt ganz oben,
        // eine Kerze ohne Spanne bei 100,02 auch. Codex Analyse R1.
        let bars = [
            bar(100.01, 100.03, 100.0),
            bar(100.02, 100.03, 40.0),
            bar(100.02, 100.02, 10.0),
            bar(100.01, 100.02, 6.0),
        ];
        let p = volume_profile(&bars, 2).unwrap();
        assert_eq!(p.volumes, [56.0, 100.0]);
        assert_eq!(unit(100.02, 100.01, 100.03, 2), 1.0);
        assert_eq!(row_at(unit(100.02, 100.01, 100.03, 2), 2), 1);
        // Ein Preis knapp unter der Kante bleibt unten.
        assert_eq!(row_at(unit(100.0199, 100.01, 100.03, 2), 2), 0);
    }

    #[test]
    fn edges_of_narrow_ranges_at_high_prices_belong_to_the_row_above() {
        // /vp 200 über 6000,06 bis 6000,08: Die Kante von Zeile 100 ist
        // 6000,07; ohne Toleranz im Preisraum läge sie bei 99,9999999955
        // Zeilen. Eine Kerze ohne Spanne dort gehört in Zeile 100 (Codex
        // Analyse R2).
        let (low, high) = (6000.06, 6000.08);
        assert!((unit(6000.07, low, high, 200) - 100.0).abs() < 1e-12);
        let p = volume_profile(&[bar(low, high, 200.0), bar(6000.07, 6000.07, 10.0)], 200).unwrap();
        assert!((p.row_edges(100).0 - 6000.07).abs() < 1e-9);
        assert_eq!(p.volumes[99], 1.0);
        assert_eq!(p.volumes[100], 11.0);
        // Jede Kante, die ein ganzes Vielfaches des Ticks ist, landet als
        // Dezimalpreis in der Zeile darüber, für kleine und große Preise.
        for (low, ticks, tick, places) in [
            (6000.06, 200u32, 0.0001, 4usize),
            (1.005, 200, 0.0001, 4),
            (45123.5, 200, 0.5, 1),
            (0.00012, 200, 0.00001, 5),
            (100.01, 2, 0.01, 2),
        ] {
            let high: f64 = format!("{:.places$}", low + f64::from(ticks) * tick)
                .parse()
                .unwrap();
            for rows in (1..=ticks).filter(|r| ticks % r == 0) {
                let n = rows as usize;
                for k in 1..n {
                    let price: f64 = format!(
                        "{:.places$}",
                        low + (k as f64) * f64::from(ticks / rows) * tick
                    )
                    .parse()
                    .unwrap();
                    assert_eq!(
                        row_at(unit(price, low, high, n), n),
                        k,
                        "{low}..{high}, {rows} Zeilen, Kante {k} = {price}"
                    );
                }
            }
        }
        // Ein Preis einen Tick unter der Kante bleibt unten.
        assert_eq!(row_at(unit(6000.0699, low, high, 200), 200), 99);
    }

    #[test]
    fn the_value_area_tolerates_rounded_sums() {
        // Eine Kerze über den ganzen Bereich, Volumen 9, zehn Zeilen: je
        // 0,9. Ziel 70 % = 6,3; sieben Zeilen um den Kontrollpunkt reichen,
        // auch wenn die Summe der zehn zuerst 6,300000000000001 ergibt
        // (Codex Analyse R2).
        let p = volume_profile(&[bar(100.0, 110.0, 9.0)], 10).unwrap();
        assert!(p.volumes.iter().all(|&v| v == p.volumes[0]));
        assert_eq!(p.control, 4);
        assert_eq!(p.value_area, (1, 7));
        let inside: f64 = p.volumes[1..=7].iter().sum();
        assert!((inside / p.total() - 0.7).abs() < 1e-12);
        assert_eq!(value_area(&[0.9; 10], 4, 9.0, VOLUME_NOISE * 9.0), (1, 7));
    }

    #[test]
    fn rounded_ties_follow_the_tie_rules() {
        // /vp 2: Kerze 100,00 bis 100,05 mit 200 und 100,01 bis 100,04 mit
        // 300 geben jeder Zeile 250, gerechnet bis auf Rundung
        // (249,99999999992892 und 250,00000000007105). Gleichstand: Der
        // Kontrollpunkt ist nach der Regel die untere Zeile (Codex Analyse
        // R3).
        let p =
            volume_profile(&[bar(100.0, 100.05, 200.0), bar(100.01, 100.04, 300.0)], 2).unwrap();
        assert!(p.volumes.iter().all(|v| (v - 250.0).abs() < 1e-9));
        assert_ne!(p.volumes[0], p.volumes[1]);
        assert_eq!(p.control, 0);
        assert_eq!(p.value_area, (0, 1));
        // Symmetrisch aus Dezimalpreisen, drei Zeilen: rund 300, 500, 300.
        // Die Nachbarn des Kontrollpunkts sind gleich, also kommen beide
        // dazu, nicht nur der bis auf Rundung größere.
        let p = volume_profile(
            &[
                bar(100.0, 100.06, 600.0),
                bar(100.01, 100.05, 400.0),
                bar(100.02, 100.04, 100.0),
            ],
            3,
        )
        .unwrap();
        assert_ne!(p.volumes[0], p.volumes[2]);
        assert!((p.volumes[0] - p.volumes[2]).abs() < 1e-9);
        assert_eq!(p.control, 1);
        assert_eq!(p.value_area, (0, 2));
        // Ebenso bei hohen Preisen, fünf Zeilen um 6000,05: rund 300, 500,
        // 600, 500, 300; Kontrollpunkt in der Mitte, der Wertbereich nimmt
        // beide Nachbarn auf einmal.
        let p = volume_profile(
            &[
                bar(6000.0, 6000.1, 1000.0),
                bar(6000.01, 6000.09, 800.0),
                bar(6000.03, 6000.07, 400.0),
            ],
            5,
        )
        .unwrap();
        assert_ne!(p.volumes[1], p.volumes[3]);
        assert_eq!(p.control, 2);
        assert_eq!(p.value_area, (1, 3));
        // Echte Unterschiede bleiben welche.
        assert_eq!(control_row(&[250.0, 250.001], VOLUME_NOISE * 500.001), 1);
        assert_eq!(
            value_area(&[299.99, 500.0, 300.0], 1, 1099.99, VOLUME_NOISE * 1099.99),
            (1, 2)
        );
        // Gleichstand bis auf die Rundung: die mittlere, dann die untere.
        let noise = VOLUME_NOISE * 1100.0;
        assert_eq!(control_row(&[300.0, 500.0 + 1e-8, 499.9999999], noise), 1);
        assert_eq!(control_row(&[500.0 + 1e-8, 100.0, 500.0], noise), 0);
        assert_eq!(
            value_area(&[300.0 + 1e-9, 500.0, 300.0], 1, 1100.0, noise),
            (0, 2)
        );
    }

    #[test]
    fn the_cache_forgets_only_profiles_that_reach_changed_bars() {
        let bars = [bar(100.0, 104.0, 40.0), bar(101.0, 102.0, 10.0)];
        let cache = ProfileCache::default();
        let fill = |range: std::ops::Range<usize>| {
            cache.get_or_compute(ProfileKey::of(&bars, range.clone(), 4), || {
                volume_profile(&bars[range], 4)
            });
        };
        // Bereich 0..1 endet vor Kerze 1: bleibt, wenn sich Kerze 1 ändert.
        fill(0..1);
        cache.clear_from(1);
        assert!(cache.is_filled());
        // Bereich 0..2 enthält sie: weg.
        fill(0..2);
        cache.clear_from(1);
        assert!(!cache.is_filled());
        fill(0..2);
        cache.clear_from(0);
        assert!(!cache.is_filled());
    }

    #[test]
    fn the_cache_keeps_a_profile_until_the_key_changes_or_it_is_cleared() {
        let bars = [bar(100.0, 104.0, 40.0), bar(101.0, 102.0, 10.0)];
        let cache = ProfileCache::default();
        let key = ProfileKey::of(&bars, 0..2, 4);
        assert_eq!(key.first_time, bars[0].time);
        let runs = std::cell::Cell::new(0);
        let get = |key: ProfileKey| {
            cache.get_or_compute(key, || {
                runs.set(runs.get() + 1);
                volume_profile(&bars, key.rows)
            })
        };
        let first = get(key);
        assert_eq!(get(key), first);
        assert_eq!(runs.get(), 1);
        // Andere Zeilenzahl, anderer Ausschnitt: neu gerechnet.
        assert_eq!(get(ProfileKey { rows: 8, ..key }).unwrap().rows(), 8);
        assert_eq!(runs.get(), 2);
        get(ProfileKey::of(&bars, 1..2, 8));
        assert_eq!(runs.get(), 3);
        // Nach `clear` ebenso; „kein Profil“ wird auch gemerkt.
        assert!(cache.is_filled());
        cache.clear();
        assert!(!cache.is_filled());
        let empty = ProfileKey::of(&bars, 0..0, 4);
        assert_eq!(cache.get_or_compute(empty, || None), None);
        assert_eq!(cache.get_or_compute(empty, || panic!("gemerkt")), None);
        // Kopien nehmen den Inhalt mit und zählen als gleich.
        let copy = cache.clone();
        assert!(copy.is_filled() && copy == ProfileCache::default());
    }

    #[test]
    fn rows_cover_the_range_of_the_bars_with_volume() {
        // Eine Kerze ohne Volumen zählt nicht, auch nicht für den Bereich.
        let bars = [bar(50.0, 52.0, 0.0), bar(100.0, 104.0, 40.0)];
        let p = volume_profile(&bars, 4).unwrap();
        assert_eq!((p.low, p.high), (100.0, 104.0));
        assert_eq!(p.volumes, [10.0, 10.0, 10.0, 10.0]);
    }

    #[test]
    fn without_volume_or_range_there_is_no_profile() {
        // Index ohne Volumen.
        let index = [bar(100.0, 104.0, 0.0), bar(101.0, 106.0, 0.0)];
        assert_eq!(volume_profile(&index, 24), None);
        // Keine Kerzen, keine Zeilen.
        assert_eq!(volume_profile(&[], 24), None);
        assert_eq!(volume_profile(&[bar(1.0, 2.0, 5.0)], 0), None);
        // Alle Kerzen auf einem Preis: keine Spanne.
        let flat = [bar(100.0, 100.0, 10.0), bar(100.0, 100.0, 20.0)];
        assert_eq!(volume_profile(&flat, 24), None);
    }

    #[test]
    fn the_control_point_breaks_ties_toward_the_middle() {
        assert_eq!(control_row(&[1.0, 5.0, 2.0, 5.0, 1.0, 1.0], 0.0), 3);
        // Mitte bei 2,5: Zeilen 1 und 4 sind gleich weit weg, die untere
        // gewinnt.
        assert_eq!(control_row(&[0.0, 4.0, 1.0, 1.0, 4.0, 0.0], 0.0), 1);
        assert_eq!(control_row(&[3.0, 3.0, 3.0], 0.0), 1);
        assert_eq!(control_row(&[9.0], 0.0), 0);
        // Ohne Gleichstand die größte.
        assert_eq!(control_row(&[1.0, 2.0, 3.0, 9.0], 0.0), 3);
    }

    #[test]
    fn the_value_area_grows_by_the_larger_neighbour() {
        // Zeilen 5, 10, 20, 40, 15, 10 (Summe 100, Ziel 70). Kontrollpunkt
        // Zeile 3 (40). Nachbarn 20 (unten) und 15 (oben): 20 dazu, 60.
        // Dann 10 (unten) und 15 (oben): 15 dazu, 75 ≥ 70. Bereich 2 bis 4.
        let volumes = [5.0, 10.0, 20.0, 40.0, 15.0, 10.0];
        assert_eq!(value_area(&volumes, 3, 100.0, 0.0), (2, 4));
        // Bei Gleichstand beide: 10, 20, 40, 20, 10 (Summe 100): 40, dann
        // 20 und 20 zusammen, 80.
        assert_eq!(
            value_area(&[10.0, 20.0, 40.0, 20.0, 10.0], 2, 100.0, 0.0),
            (1, 3)
        );
        // Am Rand nur nach innen: 50, 30, 10, 10 (Summe 100): 50, 80.
        assert_eq!(value_area(&[50.0, 30.0, 10.0, 10.0], 0, 100.0, 0.0), (0, 1));
        // Genau 70 reicht.
        assert_eq!(value_area(&[30.0, 70.0], 1, 100.0, 0.0), (1, 1));
        // Bis an beide Ränder, wenn das Volumen gleich verteilt ist: 20,
        // dann je zwei mal 20 dazu, 60 und 100.
        assert_eq!(value_area(&[20.0; 5], 2, 100.0, 0.0), (0, 4));
        // Gleich verteilt mit Kontrollpunkt neben der Mitte: 25, dann 25
        // und 25 zusammen, 75.
        assert_eq!(value_area(&[25.0; 4], 1, 100.0, 0.0), (0, 2));
    }

    #[test]
    fn a_full_profile_has_its_value_area() {
        let p = volume_profile(
            &[
                bar(100.0, 108.0, 800.0),
                bar(101.0, 105.0, 400.0),
                bar(103.0, 104.0, 60.0),
            ],
            4,
        )
        .unwrap();
        // 300, 460, 300, 200 (Summe 1260, Ziel 882): 460, dann 300 und 300
        // gleich, beide: 1060. Zeilen 0 bis 2.
        assert_eq!(p.value_area, (0, 2));
        assert!(p.in_value_area(0) && p.in_value_area(2) && !p.in_value_area(3));
    }

    #[test]
    fn shares_add_up_to_the_volume() {
        // Kerzen über viele Zeilen mit krummen Grenzen: die Summe der
        // Zeilen ist das Volumen aller Kerzen, bis auf Rundung.
        let bars: Vec<Bar> = (0..200)
            .map(|i| {
                let low = 4000.0 + f64::from(i % 37) * 0.25;
                let high = low + f64::from(i % 11) * 0.75;
                bar(low, high, f64::from(100 + i * 13 % 900))
            })
            .collect();
        let expected: f64 = bars.iter().map(|b| b.volume).sum();
        for rows in [2, 7, 24, 200] {
            let p = volume_profile(&bars, rows).unwrap();
            assert_eq!(p.rows(), rows as usize);
            assert!(
                (p.total() - expected).abs() <= 1e-9 * expected,
                "{rows}: {} statt {expected}",
                p.total()
            );
            assert!(p.volumes.iter().all(|&v| v >= 0.0));
            let (lo, hi) = p.value_area;
            assert!(lo <= p.control && p.control <= hi);
            let inside: f64 = p.volumes[lo..=hi].iter().sum();
            assert!(inside >= VALUE_AREA_SHARE * p.total() * (1.0 - 1e-12));
        }
    }
}
