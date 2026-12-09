//! Fortlaufende Futures-Reihe (Schritt 5 „durchgehende Futures“), rein.
//!
//! Ein Futures-Kontrakt ist nur einige Wochen oder Monate der vordere. Eine
//! fortlaufende Reihe setzt die Kontrakte einer Wurzel aneinander: Jeder
//! gilt vom Roll auf ihn bis zum Roll auf den nächsten ([`RollRule`]). Am
//! Roll liegen alter und neuer Kontrakt meist nicht auf demselben Preis.
//! Damit die Reihe dort nicht springt, verschiebt die additive Rückrechnung
//! ([`back_adjust`]) alle Kerzen vor einem Roll um die Preislücke an ihm:
//!
//! - **Versatz am Roll** ([`roll_offset`]) = Schluss des neuen Kontrakts
//!   minus Schluss des alten in derselben Kerze, und zwar der letzten vor dem
//!   Roll, die beide haben. Fehlt dem neuen die Kerze direkt vor dem Roll,
//!   zählt die nächstliegende gemeinsame davor. Haben beide vor dem Roll
//!   keine gemeinsame Kerze, ist der Versatz 0, und die Marke nennt keine
//!   verglichene Kerze ([`RollMark::compared_at`]).
//! - **Verschiebung** einer Kerze = Summe der Versätze aller Rolls nach
//!   ihr. Der jüngste Kontrakt bleibt unverschoben, mit echten Kursen; das
//!   Volumen bleibt bei allen Kerzen.
//! - **Zuschnitt:** Kerzen des alten Kontrakts ab dem Roll fallen weg,
//!   Kerzen des neuen vor dem Roll ebenso. Eine Kerze gehört zum Roll, wenn
//!   sie zu seiner Zeit oder danach beginnt. So steht jede Zeit höchstens
//!   einmal in der Reihe.
//! - **Grenze je Kerzengröße** ([`RollRule::cut`]): Die Kerze, in die der
//!   Roll fällt, gehört ganz dem neuen Kontrakt; der alte liefert nur
//!   Kerzen, die vor ihrem Beginn enden. Als „Roll“ der Kerzen gilt deshalb
//!   der Beginn dieser Kerze, in Historie, Snapshot und Updates gleich.
//! - **Grenze:** Jeder Preis muss nach der Verschiebung positiv bleiben
//!   ([`Bar::validate`]). Sonst fallen die jüngste Kerze, bei der das nicht
//!   gilt, und alle älteren weg ([`Adjusted::cut`]); die Reihe bleibt ohne
//!   Lücke.

use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::bar::{Bar, BarSize};
use crate::decimal::add_decimal;

const DAY_SECONDS: i64 = 86_400;

/// Regel, wann eine Wurzel vom auslaufenden auf den nächsten Kontrakt
/// rollt.
///
/// Der Roll von Kontrakt k−1 auf k liegt am Beginn der Sitzung, in die der
/// Zeitpunkt `lead_days` Kalendertage vor dem Handelsende von k−1 fällt.
/// Sitzungen beginnen täglich um `session_open` in der Zone `zone`. Die
/// Kalendertage zählen in dieser Zone, eine Zeitumstellung dazwischen
/// verschiebt die Uhrzeit also nicht.
///
/// Beispiel Aktienindex-Futures der CME (Handelsende Freitag 09:30 New
/// York, Sitzungen ab 17:00 Chicago, 8 Kalendertage): 8 Tage vor Freitag
/// 08:30 Chicago ist Donnerstag 08:30; dessen Sitzung beginnt am Mittwoch
/// um 17:00. Der Roll liegt am Beginn der Donnerstagssitzung der Woche vor
/// dem Verfall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollRule {
    /// Kalendertage vor dem Handelsende des auslaufenden Kontrakts.
    pub lead_days: i32,
    /// IANA-Name der Zone, in der Sitzungsbeginn und Kalendertage gelten.
    pub zone: &'static str,
    /// Beginn jeder Sitzung in Sekunden nach Mitternacht der Zone.
    pub session_open: i32,
}

impl RollRule {
    /// Roll vom Kontrakt mit Handelsende `old_end` (Unix-Sekunden) auf den
    /// nächsten, als Unix-Sekunden; `None` bei unbekannter Zone oder einer
    /// Zeit außerhalb des Bereichs von `jiff`.
    pub fn roll_time(&self, old_end: i64) -> Option<i64> {
        let zone = TimeZone::get(self.zone).ok()?;
        let local = zone.to_datetime(Timestamp::from_second(old_end).ok()?);
        let day = local
            .date()
            .checked_sub(jiff::Span::new().try_days(i64::from(self.lead_days)).ok()?)
            .ok()?;
        let clock = i32::from(local.hour()) * 3600
            + i32::from(local.minute()) * 60
            + i32::from(local.second());
        let start = if clock >= self.session_open {
            day
        } else {
            day.yesterday().ok()?
        };
        let open = Time::new(
            i8::try_from(self.session_open / 3600).ok()?,
            i8::try_from(self.session_open / 60 % 60).ok()?,
            i8::try_from(self.session_open % 60).ok()?,
            0,
        )
        .ok()?;
        zone.to_timestamp(start.to_datetime(open))
            .ok()
            .map(|t| t.as_second())
    }

    /// Grenze der Kerzen der Größe `bar_size` am Roll `roll`: Beginn der
    /// Kerze, in die der Roll fällt. Kerzen ab hier gehören zum neuen
    /// Kontrakt, ganz; der alte liefert nur Kerzen davor. `bars_zone` ist
    /// die Zone, in der die Kerzen liegen (Börsenzeit des Kontrakts).
    ///
    /// - Bis 4h: Mit jeder Sitzungsöffnung beginnt eine neue Kerze (eine
    ///   4h-Kerze der Futures beginnt um 17:00 Chicago, nicht auf dem Raster
    ///   ab Mitternacht). Das Raster läuft daher ab der letzten Öffnung
    ///   `session_open` in der Zone der Regel; ein Roll zur Öffnung, wie
    ///   ihn [`Self::roll_time`] liefert, ist in jeder Größe selbst die
    ///   Grenze.
    /// - Tag: Eine Tageskerze trägt ihren Handelstag (Mitternacht in
    ///   `bars_zone`). Eine Sitzung, die zu `session_open` oder später
    ///   beginnt, gehört zum nächsten Kalendertag. Grenze ist der Handelstag
    ///   der Sitzung, in die der Roll fällt.
    /// - Woche: Montag dieses Handelstags; die Woche des Rolls gehört ganz
    ///   dem neuen Kontrakt.
    ///
    /// `None` bei unbekannter Zone der Regel oder einer Zeit außerhalb des
    /// Bereichs von `jiff`.
    pub fn cut(&self, roll: i64, bar_size: BarSize, bars_zone: &TimeZone) -> Option<i64> {
        let ts = Timestamp::from_second(roll).ok()?;
        let clock_of = |zone: &TimeZone| {
            let local = zone.to_datetime(ts);
            let clock = i64::from(local.hour()) * 3600
                + i64::from(local.minute()) * 60
                + i64::from(local.second());
            (local.date(), clock)
        };
        let (date, clock) = clock_of(&TimeZone::get(self.zone).ok()?);
        if !bar_size.is_dated() {
            let since_open = (clock - i64::from(self.session_open)).rem_euclid(DAY_SECONDS);
            return Some(roll - since_open % bar_size.seconds());
        }
        let mut day = if clock >= i64::from(self.session_open) {
            date.tomorrow().ok()?
        } else {
            date
        };
        if bar_size == BarSize::W1 {
            let back = i64::from(day.weekday().to_monday_zero_offset());
            day = day
                .checked_sub(jiff::Span::new().try_days(back).ok()?)
                .ok()?;
        }
        bars_zone
            .to_timestamp(day.to_datetime(Time::midnight()))
            .ok()
            .map(|t| t.as_second())
    }
}

/// Ab wann ein laufender Stream der fortlaufenden Reihe in `bar_size` den
/// neuen Kontrakt zeigen muss: sobald sich die erste Kerze ab der Grenze
/// `cut` ([`RollRule::cut`]) des Rolls `roll` bildet. Später kämen Kerzen
/// des alten Kontrakts mit Zeiten ab der Grenze in die Reihe, die beim
/// Nachladen dem neuen gehören (Codex R3).
///
/// - Bis 4h: Die Kerze an der Grenze bildet sich ab der Grenze; sie liegt
///   nicht nach dem Roll.
/// - Tag: Die Kerze des Handelstags (Mitternacht danach) bildet sich ab
///   der Sitzungsöffnung davor, dem Roll.
/// - Woche: Die Woche (Montag) bildet sich ab der Sitzung am Sonntagabend;
///   gewechselt wird einen Kalendertag vor der Grenze, wenn kein Handel
///   ist.
pub fn switch_at(roll: i64, cut: i64, bar_size: BarSize) -> i64 {
    match bar_size {
        BarSize::W1 => roll.min(cut - DAY_SECONDS),
        _ => roll.min(cut),
    }
}

/// Ein Kontrakt in einer fortlaufenden Reihe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractTag {
    pub con_id: i64,
    /// Name bei IB mit Monat, etwa `ESZ6`.
    pub name: String,
}

/// Rohe Kerzen eines Kontrakts für [`back_adjust`].
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub contract: ContractTag,
    /// Kerzen mit echten Kursen, streng steigend; auch solche außerhalb des
    /// eigenen Abschnitts (sie dienen dem Vergleich am Roll).
    pub bars: Vec<Bar>,
    /// Roll auf das nächste Segment (Unix-Sekunden); beim jüngsten `None`.
    pub roll: Option<i64>,
}

/// Ein Roll der geladenen Reihe, zum Zeichnen und zum Weiterrechnen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollMark {
    /// Zeitpunkt des Rolls: Kerzen ab hier gehören zu `to`.
    pub time: i64,
    pub from: ContractTag,
    pub to: ContractTag,
    /// Schluss von `to` minus Schluss von `from` in der verglichenen Kerze;
    /// 0 ohne gemeinsame Kerze.
    pub offset: f64,
    /// Zeit der verglichenen Kerze; `None`: Vor dem Roll gibt es keine
    /// Kerze, die beide Kontrakte haben, der Versatz ist 0.
    pub compared_at: Option<i64>,
    /// Verschiebung aller Kerzen vor dem Roll: dieser Versatz plus die aller
    /// späteren Rolls.
    pub shift: f64,
}

impl RollMark {
    /// `false`, wenn der Versatz mangels gemeinsamer Kerze 0 gesetzt ist.
    pub fn matched(&self) -> bool {
        self.compared_at.is_some()
    }
}

/// Ergebnis von [`back_adjust`].
#[derive(Debug, Clone, PartialEq)]
pub struct Adjusted {
    /// Die fortlaufende Reihe, streng steigend.
    pub bars: Vec<Bar>,
    /// Ein Eintrag je Roll, älteste zuerst.
    pub marks: Vec<RollMark>,
    /// Zahl der Kerzen, die wegfielen, weil ein Preis nach der Verschiebung
    /// nicht positiv wäre (samt allen älteren).
    pub cut: usize,
}

/// Warum [`back_adjust`] die Eingabe ablehnt.
#[derive(Debug, Clone, PartialEq)]
pub enum AdjustError {
    /// Segment `index` ist nicht das jüngste und hat keinen Roll.
    MissingRoll { index: usize },
    /// Der Roll von Segment `index` liegt nicht nach dem des vorigen.
    RollOrder { index: usize },
    /// Die Kerzen von Segment `index` steigen nicht streng.
    Unordered { index: usize },
    /// Eine Kerze von Segment `index` verletzt eine Prüfregel.
    InvalidBar { index: usize },
}

impl std::fmt::Display for AdjustError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdjustError::MissingRoll { index } => write!(f, "Segment {index} ohne Roll"),
            AdjustError::RollOrder { index } => {
                write!(f, "Roll von Segment {index} liegt nicht nach dem vorigen")
            }
            AdjustError::Unordered { index } => {
                write!(f, "Kerzen von Segment {index} steigen nicht streng")
            }
            AdjustError::InvalidBar { index } => {
                write!(f, "Segment {index} enthält eine ungültige Kerze")
            }
        }
    }
}

impl std::error::Error for AdjustError {}

/// Versatz am Roll `roll` zwischen dem alten Kontrakt (`old`) und dem
/// neuen (`new`), beide streng steigend: Zeit der letzten Kerze vor dem
/// Roll, die beide haben, und Schluss des neuen minus Schluss des alten
/// darin. Ohne gemeinsame Kerze `(None, 0.0)`.
pub fn roll_offset(old: &[Bar], new: &[Bar], roll: i64) -> (Option<i64>, f64) {
    let end = old.partition_point(|b| b.time < roll);
    for b in old[..end].iter().rev() {
        if let Ok(j) = new.binary_search_by_key(&b.time, |x| x.time) {
            return (Some(b.time), add_decimal(new[j].close, -b.close));
        }
    }
    (None, 0.0)
}

/// Kerze um `shift` verschoben, je Preis als Dezimalsumme
/// ([`add_decimal`]). Wäre die gerundete Kerze ungültig, die einfache
/// Summe aber nicht (ein Feld mit Rundungsrest wird nicht gerundet, die
/// anderen schon), gilt für alle vier Preise die einfache Summe: Sie hält
/// die Reihenfolge von Hoch, Tief, Eröffnung und Schluss.
fn shifted(b: &Bar, shift: f64) -> Bar {
    if shift == 0.0 {
        return *b;
    }
    let rounded = Bar {
        open: add_decimal(b.open, shift),
        high: add_decimal(b.high, shift),
        low: add_decimal(b.low, shift),
        close: add_decimal(b.close, shift),
        ..*b
    };
    let plain = Bar {
        open: b.open + shift,
        high: b.high + shift,
        low: b.low + shift,
        close: b.close + shift,
        ..*b
    };
    if rounded.validate().is_err() && plain.validate().is_ok() {
        plain
    } else {
        rounded
    }
}

/// Lässt die Kerzen nach der jüngsten ungültigen stehen; Zahl der
/// weggefallenen.
fn keep_valid_tail(bars: &mut Vec<Bar>) -> usize {
    match bars.iter().rposition(|b| b.validate().is_err()) {
        Some(i) => {
            bars.drain(..=i);
            i + 1
        }
        None => 0,
    }
}

/// Verschiebt alle Preise von `bars` um `shift`, das Volumen bleibt.
/// Ergebnis wie bei [`back_adjust`]: was positiv bleibt, und die Zahl der
/// weggefallenen Kerzen ([`Adjusted::cut`]).
pub fn shift_bars(bars: &[Bar], shift: f64) -> (Vec<Bar>, usize) {
    let mut out: Vec<Bar> = bars.iter().map(|b| shifted(b, shift)).collect();
    let cut = keep_valid_tail(&mut out);
    (out, cut)
}

/// Additive Rückrechnung über `segments` in zeitlicher Folge, älteste
/// zuerst; der jüngste Abschnitt bleibt unverschoben. Regeln im Kopf des
/// Moduls.
pub fn back_adjust(segments: &[Segment]) -> Result<Adjusted, AdjustError> {
    back_adjust_onto(segments, 0.0)
}

/// Wie [`back_adjust`], aber der jüngste Abschnitt ist schon um `base`
/// verschoben, etwa weil hinter ihm weitere Rolls liegen, die eine frühere
/// Rechnung schon kennt (Nachladen eines Monats nach dem anderen). Jede
/// Verschiebung und jede [`RollMark::shift`] enthält `base`.
pub fn back_adjust_onto(segments: &[Segment], base: f64) -> Result<Adjusted, AdjustError> {
    let n = segments.len();
    for (index, s) in segments.iter().enumerate() {
        if s.bars.windows(2).any(|w| w[1].time <= w[0].time) {
            return Err(AdjustError::Unordered { index });
        }
        if s.bars.iter().any(|b| b.validate().is_err()) {
            return Err(AdjustError::InvalidBar { index });
        }
        if index + 1 < n && s.roll.is_none() {
            return Err(AdjustError::MissingRoll { index });
        }
    }
    let rolls: Vec<i64> = segments[..n.saturating_sub(1)]
        .iter()
        .filter_map(|s| s.roll)
        .collect();
    if let Some(i) = rolls.windows(2).position(|w| w[1] <= w[0]) {
        return Err(AdjustError::RollOrder { index: i + 1 });
    }
    let offsets: Vec<(Option<i64>, f64)> = rolls
        .iter()
        .enumerate()
        .map(|(i, &roll)| roll_offset(&segments[i].bars, &segments[i + 1].bars, roll))
        .collect();
    let mut shifts = vec![base; n];
    for i in (0..rolls.len()).rev() {
        shifts[i] = add_decimal(shifts[i + 1], offsets[i].1);
    }
    let mut bars = Vec::new();
    for (i, s) in segments.iter().enumerate() {
        let lower = i.checked_sub(1).map(|p| rolls[p]);
        let upper = rolls.get(i).copied();
        bars.extend(
            s.bars
                .iter()
                .filter(|b| lower.is_none_or(|l| b.time >= l) && upper.is_none_or(|u| b.time < u))
                .map(|b| shifted(b, shifts[i])),
        );
    }
    let mut marks: Vec<RollMark> = rolls
        .iter()
        .enumerate()
        .map(|(i, &time)| RollMark {
            time,
            from: segments[i].contract.clone(),
            to: segments[i + 1].contract.clone(),
            offset: offsets[i].1,
            compared_at: offsets[i].0,
            shift: shifts[i],
        })
        .collect();
    let cut = keep_valid_tail(&mut bars);
    if cut > 0 {
        // Eine Marke braucht eine Kerze vor sich.
        match bars.first() {
            Some(first) => marks.retain(|m| m.time > first.time),
            None => marks.clear(),
        }
    }
    Ok(Adjusted { bars, marks, cut })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::Series;

    const H: i64 = 3600;
    const D: i64 = 86_400;

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 10.0,
        }
    }

    fn tag(id: i64, name: &str) -> ContractTag {
        ContractTag {
            con_id: id,
            name: name.into(),
        }
    }

    /// Stundenkerzen von `from` bis vor `to`, Schluss `level` plus Stunde.
    fn hours(from: i64, to: i64, level: f64) -> Vec<Bar> {
        (from..to)
            .step_by(H as usize)
            .map(|t| bar(t, level + ((t - from) / H) as f64))
            .collect()
    }

    fn seg(id: i64, name: &str, bars: Vec<Bar>, roll: Option<i64>) -> Segment {
        Segment {
            contract: tag(id, name),
            bars,
            roll,
        }
    }

    fn at(s: &str) -> i64 {
        s.parse::<Timestamp>().unwrap().as_second()
    }

    const CME: RollRule = RollRule {
        lead_days: 8,
        zone: "America/Chicago",
        session_open: 17 * 3600,
    };

    #[test]
    fn cme_equity_rolls_at_the_thursday_session_of_the_week_before_expiry() {
        // ESZ5 endet Freitag 19.12.2025 09:30 New York = 14:30 UTC. Roll:
        // Mittwoch 10.12.2025 17:00 Chicago (CST) = 23:00 UTC.
        assert_eq!(
            CME.roll_time(at("2025-12-19T14:30:00Z")),
            Some(at("2025-12-10T23:00:00Z"))
        );
        // ESH7 endet Freitag 19.3.2027 09:30 New York (EDT) = 13:30 UTC;
        // die Sommerzeit begann am 14.3. Acht Kalendertage davor ist
        // Donnerstag 11.3. (CST): Roll Mittwoch 10.3. 17:00 CST = 23:00 UTC.
        assert_eq!(
            CME.roll_time(at("2027-03-19T13:30:00Z")),
            Some(at("2027-03-10T23:00:00Z"))
        );
        // Im Sommer: ESU6 endet Freitag 18.9.2026 09:30 New York = 13:30
        // UTC; Roll Mittwoch 9.9.2026 17:00 CDT = 22:00 UTC.
        assert_eq!(
            CME.roll_time(at("2026-09-18T13:30:00Z")),
            Some(at("2026-09-09T22:00:00Z"))
        );
    }

    #[test]
    fn the_stream_switches_when_the_first_bar_of_the_new_contract_forms() {
        let chicago = TimeZone::get("America/Chicago").unwrap();
        // Roll Mittwoch 9.9.2026 17:00 CDT (22:00 UTC).
        let roll = at("2026-09-09T22:00:00Z");
        let cut = |size| CME.cut(roll, size, &chicago).unwrap();
        // Bis 4h: an der Grenze, die hier der Roll ist.
        for size in [BarSize::M1, BarSize::M5, BarSize::H1, BarSize::H4] {
            assert_eq!(switch_at(roll, cut(size), size), roll, "{size:?}");
        }
        // Tag: Die Kerze vom Donnerstag (Grenze Mitternacht) bildet sich ab
        // Mittwoch 17:00.
        assert_eq!(cut(BarSize::D1), at("2026-09-10T05:00:00Z"));
        assert_eq!(switch_at(roll, cut(BarSize::D1), BarSize::D1), roll);
        // Woche: Grenze Montag 7.9., gewechselt Sonntag 6.9. 00:00, vor der
        // Sitzung am Sonntagabend.
        assert_eq!(cut(BarSize::W1), at("2026-09-07T05:00:00Z"));
        assert_eq!(
            switch_at(roll, cut(BarSize::W1), BarSize::W1),
            at("2026-09-06T05:00:00Z")
        );
        // Liegt die Grenze einer Stundenkerze vor dem Roll (Roll nicht zur
        // vollen Stunde), gilt die Grenze.
        assert_eq!(switch_at(roll + 1800, roll, BarSize::H1), roll);
    }

    #[test]
    fn vx_rolls_one_day_before_at_the_session_open() {
        let vx = RollRule {
            lead_days: 1,
            ..CME
        };
        // VXZ6 endet Mittwoch 16.12.2026 08:00 Chicago = 14:00 UTC; ein Tag
        // davor ist Dienstag 08:00, dessen Sitzung Montag 17:00 CST beginnt.
        assert_eq!(
            vx.roll_time(at("2026-12-16T14:00:00Z")),
            Some(at("2026-12-14T23:00:00Z"))
        );
        // Endet ein Kontrakt genau zum Sitzungsbeginn, zählt dieser Tag.
        assert_eq!(
            vx.roll_time(at("2026-12-16T23:00:00Z")),
            Some(at("2026-12-15T23:00:00Z"))
        );
        let broken = RollRule {
            zone: "Mars/Olympus",
            ..vx
        };
        assert_eq!(broken.roll_time(at("2026-12-16T14:00:00Z")), None);
    }

    #[test]
    fn the_bar_holding_the_roll_belongs_to_the_new_contract() {
        let chicago = TimeZone::get("America/Chicago").unwrap();
        // Roll Mittwoch 9.9.2026 17:00 CDT (22:00 UTC), Beginn der
        // Donnerstagssitzung.
        let roll = at("2026-09-09T22:00:00Z");
        for size in [
            BarSize::M1,
            BarSize::M5,
            BarSize::M15,
            BarSize::M30,
            BarSize::H1,
        ] {
            assert_eq!(CME.cut(roll, size, &chicago), Some(roll), "{size}");
        }
        // 4h: Mit der Öffnung um 17:00 beginnt eine Kerze (nicht 16:00 aus
        // dem Raster ab Mitternacht, dann ist der Markt zu).
        assert_eq!(CME.cut(roll, BarSize::H4, &chicago), Some(roll));
        // Läge ein Roll mitten in der Sitzung, zählt das Raster ab der
        // Öffnung: 19:30 CDT liegt in der 4h-Kerze ab 17:00, der 1h-Kerze
        // ab 19:00.
        let inside = at("2026-09-10T00:30:00Z");
        assert_eq!(CME.cut(inside, BarSize::H4, &chicago), Some(roll));
        assert_eq!(
            CME.cut(inside, BarSize::H1, &chicago),
            Some(at("2026-09-10T00:00:00Z"))
        );
        // Tag: Handelstag Donnerstag, Mitternacht Chicago.
        assert_eq!(
            CME.cut(roll, BarSize::D1, &chicago),
            Some(at("2026-09-10T05:00:00Z"))
        );
        // Woche: Montag der Rollwoche; Donnerstag und Freitag fehlen nicht.
        assert_eq!(
            CME.cut(roll, BarSize::W1, &chicago),
            Some(at("2026-09-07T05:00:00Z"))
        );
        // VX: Roll Montag 14.12.2026 17:00 CST (Dienstagssitzung); die Woche
        // beginnt am selben Montag, der Tag am Dienstag.
        let vx = RollRule {
            lead_days: 1,
            ..CME
        };
        let roll = at("2026-12-14T23:00:00Z");
        assert_eq!(
            vx.cut(roll, BarSize::W1, &chicago),
            Some(at("2026-12-14T06:00:00Z"))
        );
        assert_eq!(
            vx.cut(roll, BarSize::D1, &chicago),
            Some(at("2026-12-15T06:00:00Z"))
        );
        // Ein Roll vor dem Sitzungsbeginn zählt zum selben Tag.
        assert_eq!(
            vx.cut(at("2026-12-14T20:00:00Z"), BarSize::D1, &chicago),
            Some(at("2026-12-14T06:00:00Z"))
        );
        let broken = RollRule {
            zone: "Mars/Olympus",
            ..vx
        };
        assert_eq!(broken.cut(roll, BarSize::D1, &chicago), None);
        assert_eq!(broken.cut(roll, BarSize::H1, &chicago), None);
    }

    #[test]
    fn one_roll_shifts_the_older_contract_by_the_gap() {
        let roll = 100 * H;
        // Alt: 90 h bis 110 h, Schluss um 100; neu: 95 h bis 120 h, um 112.
        let old = hours(90 * H, 110 * H, 100.0);
        let new = hours(95 * H, 120 * H, 112.0);
        let a = back_adjust(&[
            seg(1, "ESZ5", old.clone(), Some(roll)),
            seg(2, "ESH6", new.clone(), None),
        ])
        .unwrap();
        // Letzte gemeinsame Kerze vor dem Roll: 99 h. Alt 109, neu 116.
        assert_eq!(a.marks.len(), 1);
        let m = &a.marks[0];
        assert_eq!(m.time, roll);
        assert_eq!((m.from.con_id, m.to.con_id), (1, 2));
        assert_eq!(m.compared_at, Some(99 * H));
        assert_eq!(m.offset, 116.0 - 109.0);
        assert_eq!(m.shift, 7.0);
        assert!(m.matched());
        // Alt bis vor dem Roll, verschoben; neu ab dem Roll, echt.
        let (before, after): (Vec<&Bar>, Vec<&Bar>) = a.bars.iter().partition(|b| b.time < roll);
        assert_eq!(before.len(), 10);
        assert_eq!(after.len(), 20);
        assert_eq!(before.last().unwrap().close, 109.0 + 7.0);
        assert_eq!(before.last().unwrap().low, 108.0 + 7.0);
        assert_eq!(before[0].volume, 10.0, "Volumen bleibt");
        assert_eq!(*after[0], new[5], "neuer Kontrakt unverändert");
        assert_eq!(a.cut, 0);
        assert!(Series::new(BarSize::H1, a.bars).is_ok());
    }

    #[test]
    fn three_rolls_add_up_from_the_newest() {
        // Je 10 Stundenkerzen um den Roll; der neue liegt 2, 3, 5 höher.
        let rolls = [100 * H, 200 * H, 300 * H];
        let a = hours(80 * H, 110 * H, 100.0);
        let b = hours(90 * H, 210 * H, 100.0 + 10.0 + 2.0);
        let c = hours(190 * H, 310 * H, 100.0 + 110.0 + 2.0 + 3.0);
        let d = hours(290 * H, 320 * H, 100.0 + 210.0 + 2.0 + 3.0 + 5.0);
        let out = back_adjust(&[
            seg(1, "A", a.clone(), Some(rolls[0])),
            seg(2, "B", b, Some(rolls[1])),
            seg(3, "C", c, Some(rolls[2])),
            seg(4, "D", d.clone(), None),
        ])
        .unwrap();
        let offsets: Vec<f64> = out.marks.iter().map(|m| m.offset).collect();
        let shifts: Vec<f64> = out.marks.iter().map(|m| m.shift).collect();
        assert_eq!(offsets, [2.0, 3.0, 5.0]);
        assert_eq!(shifts, [10.0, 8.0, 5.0]);
        // A ist um alle drei verschoben, D gar nicht.
        assert_eq!(out.bars[0], shifted(&a[0], 10.0));
        assert_eq!(*out.bars.last().unwrap(), *d.last().unwrap());
        // Ohne Sprung: Jede Kerze liegt eins über der vorigen.
        for w in out.bars.windows(2) {
            assert_eq!(w[1].time - w[0].time, H);
            assert_eq!(w[1].close - w[0].close, 1.0, "bei {}", w[1].time);
        }
        // Mit Grundverschiebung des jüngsten (Nachladen) zählt sie überall.
        let onto = back_adjust_onto(
            &[
                seg(1, "A", a.clone(), Some(rolls[0])),
                seg(2, "B", hours(90 * H, 110 * H, 112.0), None),
            ],
            8.0,
        )
        .unwrap();
        assert_eq!(onto.marks[0].shift, 10.0);
        assert_eq!(onto.bars[0], shifted(&a[0], 10.0));
    }

    /// Erfundene Kurse mit Tick 0.05, deren Differenz in `f64` Reste
    /// trägt (`31.15 - 28.7` ist `2.4499999999999993`): Versatz,
    /// Verschiebung und verschobene Kurse bleiben auf dem Dezimalraster,
    /// sonst zeigt das Fadenkreuz Rundungsreste.
    #[test]
    fn shifted_prices_carry_no_rounding_residue() {
        let vx = |time: i64, close: f64| Bar {
            time,
            open: close,
            high: add_decimal(close, 0.35),
            low: add_decimal(close, -0.15),
            close,
            volume: 10.0,
        };
        let rolls = [10 * D, 20 * D];
        let a: Vec<Bar> = (0..10).map(|i| vx(i * D, 28.7)).collect();
        let b: Vec<Bar> = (5..20).map(|i| vx(i * D, 31.15)).collect();
        let c: Vec<Bar> = (15..25).map(|i| vx(i * D, 30.6)).collect();
        let out = back_adjust(&[
            seg(1, "A", a, Some(rolls[0])),
            seg(2, "B", b, Some(rolls[1])),
            seg(3, "C", c, None),
        ])
        .unwrap();
        let offsets: Vec<f64> = out.marks.iter().map(|m| m.offset).collect();
        let shifts: Vec<f64> = out.marks.iter().map(|m| m.shift).collect();
        assert_eq!(offsets, [2.45, -0.55]);
        assert_eq!(shifts, [1.9, -0.55]);
        for b in &out.bars {
            for v in [b.open, b.high, b.low, b.close] {
                assert!(
                    crate::decimal::shortest_decimals(v) <= 2,
                    "{v} bei {}",
                    b.time
                );
            }
        }
        assert_eq!(out.bars[0].close, 30.6);
    }

    /// Rundet die Dezimalsumme eine gültige Kerze ungültig (ein Feld mit
    /// Rundungsrest behält die `f64`-Summe, die übrigen werden gerundet),
    /// gilt für die ganze Kerze die `f64`-Summe, die die Reihenfolge hält;
    /// sonst fiele sie samt aller älteren weg (Codex Abgelaufene R1).
    #[test]
    fn shifting_keeps_a_bar_with_mixed_precision_valid() {
        let noisy = Bar {
            time: 0,
            open: 0.1,
            // Der nächste `f64` über 0.1: `0.10000000000000002`.
            high: f64::from_bits(0.1f64.to_bits() + 1),
            low: 0.1,
            close: 0.1,
            volume: 1.0,
        };
        assert!(noisy.high > noisy.open && noisy.validate().is_ok());
        let older = Bar { time: -D, ..noisy };
        let (out, cut) = shift_bars(&[older, noisy], 0.7);
        assert_eq!(cut, 0);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|b| b.validate().is_ok()));
        // Saubere Kerzen werden weiter gerundet.
        let (clean, _) = shift_bars(&[bar(0, 28.7)], 1.9);
        assert_eq!(clean[0].close, 30.6);
    }

    #[test]
    fn a_gap_before_the_roll_uses_the_nearest_common_bar() {
        let roll = 100 * H;
        let old = hours(90 * H, 100 * H, 100.0);
        // Dem neuen fehlen die letzten drei Stunden vor dem Roll.
        let mut new = hours(90 * H, 105 * H, 200.0);
        new.retain(|b| !(97 * H..100 * H).contains(&b.time));
        let a = back_adjust(&[seg(1, "A", old, Some(roll)), seg(2, "B", new, None)]).unwrap();
        // Gemeinsam zuletzt 96 h: alt 106, neu 206.
        assert_eq!(a.marks[0].compared_at, Some(96 * H));
        assert_eq!(a.marks[0].offset, 100.0);
        // Die Lücke im alten bleibt eine Lücke, nichts doppelt.
        assert_eq!(a.bars.len(), 10 + 5);
        assert!(Series::new(BarSize::H1, a.bars).is_ok());
    }

    #[test]
    fn without_overlap_there_is_no_offset_and_the_mark_says_so() {
        let roll = 100 * H;
        let old = hours(80 * H, 90 * H, 100.0);
        let new = hours(100 * H, 110 * H, 150.0);
        let a =
            back_adjust(&[seg(1, "A", old.clone(), Some(roll)), seg(2, "B", new, None)]).unwrap();
        assert_eq!(a.marks[0].compared_at, None);
        assert!(!a.marks[0].matched());
        assert_eq!(a.marks[0].offset, 0.0);
        assert_eq!(a.marks[0].shift, 0.0);
        assert_eq!(&a.bars[..10], &old[..]);
        // Gemeinsame Kerzen erst nach dem Roll zählen nicht.
        let late = hours(100 * H, 110 * H, 100.0);
        assert_eq!(roll_offset(&late, &late, roll), (None, 0.0));
    }

    #[test]
    fn daily_bars_compare_the_last_day_before_the_roll() {
        // Tageskerzen auf Mitternacht Chicago; Roll Mittwoch 10.12.2025
        // 17:00 Chicago. Die Mittwochskerze gehört noch zum alten Kontrakt,
        // die Donnerstagskerze schon zum neuen.
        let midnight = |d: i8| at(&format!("2025-12-{d:02}T06:00:00Z"));
        let roll = CME.roll_time(at("2025-12-19T14:30:00Z")).unwrap();
        let old: Vec<Bar> = (1..=19)
            .map(|d| bar(midnight(d), 6000.0 + f64::from(d)))
            .collect();
        let new: Vec<Bar> = (1..=22)
            .map(|d| bar(midnight(d), 6050.0 + f64::from(d)))
            .collect();
        let a = back_adjust(&[seg(1, "ESZ5", old, Some(roll)), seg(2, "ESH6", new, None)]).unwrap();
        assert_eq!(a.marks[0].compared_at, Some(midnight(10)));
        assert_eq!(a.marks[0].offset, 50.0);
        let days: Vec<i64> = a.bars.iter().map(|b| b.time).collect();
        assert_eq!(days, (1..=22).map(midnight).collect::<Vec<_>>());
        assert_eq!(a.bars[9].close, 6010.0 + 50.0, "Mittwoch: alt, verschoben");
        assert_eq!(a.bars[10].close, 6061.0, "Donnerstag: neu, echt");
        assert!(Series::new(BarSize::D1, a.bars).is_ok());
    }

    #[test]
    fn output_is_strictly_increasing_whatever_the_overlap() {
        // Starke Überlappung, auch Kerzen des neuen weit vor dem Roll und
        // des alten weit danach.
        let rolls = [50 * D, 140 * D];
        let a = (0..100).map(|d| bar(d * D, 100.0)).collect();
        let b = (10..200).map(|d| bar(d * D, 101.0)).collect();
        let c = (100..220).map(|d| bar(d * D, 103.0)).collect();
        let out = back_adjust(&[
            seg(1, "A", a, Some(rolls[0])),
            seg(2, "B", b, Some(rolls[1])),
            seg(3, "C", c, None),
        ])
        .unwrap();
        assert_eq!(out.bars.len(), 220);
        assert!(out.bars.windows(2).all(|w| w[1].time > w[0].time));
        assert!(out.bars.iter().all(|b| b.close == 103.0));
    }

    #[test]
    fn bad_input_is_refused() {
        let ok = hours(0, 10 * H, 100.0);
        assert_eq!(
            back_adjust(&[seg(1, "A", ok.clone(), None), seg(2, "B", ok.clone(), None)]),
            Err(AdjustError::MissingRoll { index: 0 })
        );
        assert_eq!(
            back_adjust(&[
                seg(1, "A", ok.clone(), Some(5 * H)),
                seg(2, "B", ok.clone(), Some(5 * H)),
                seg(3, "C", ok.clone(), None),
            ]),
            Err(AdjustError::RollOrder { index: 1 })
        );
        let mut twice = ok.clone();
        twice.push(twice[9]);
        assert_eq!(
            back_adjust(&[seg(1, "A", twice, None)]),
            Err(AdjustError::Unordered { index: 0 })
        );
        let mut bad = ok.clone();
        bad[3].low = -1.0;
        assert_eq!(
            back_adjust(&[seg(1, "A", ok.clone(), Some(5 * H)), seg(2, "B", bad, None)]),
            Err(AdjustError::InvalidBar { index: 1 })
        );
        // Nichts ist auch eine Reihe; ein einziges Segment bleibt, wie es ist.
        assert_eq!(back_adjust(&[]).unwrap().bars, []);
        assert_eq!(
            back_adjust(&[seg(1, "A", ok.clone(), None)]).unwrap().bars,
            ok
        );
    }

    #[test]
    fn prices_that_would_turn_negative_end_the_series() {
        // Der neue liegt 150 tiefer: Der alte würde negativ.
        let roll = 100 * H;
        let mut old = hours(90 * H, 100 * H, 140.0);
        old[8].low = 100.0;
        let new = hours(90 * H, 110 * H, 0.0)
            .into_iter()
            .map(|b| Bar {
                open: b.open + 2.0,
                high: b.high + 2.0,
                low: b.low + 2.0,
                close: b.close + 2.0,
                ..b
            })
            .collect();
        let a = back_adjust(&[seg(1, "A", old, Some(roll)), seg(2, "B", new, None)]).unwrap();
        // Versatz (2 + 9) − (140 + 9) = −138: Nur Kerzen mit Tief über 138
        // bleiben; die Kerze bei 98 h (Tief 100) und alle älteren fallen weg.
        assert_eq!(a.cut, 9);
        assert_eq!(a.bars.first().unwrap().time, 99 * H);
        assert_eq!(a.marks.len(), 1, "eine Kerze steht noch davor");
        let (kept, cut) = shift_bars(&hours(0, 3 * H, 10.0), -10.5);
        assert_eq!((kept.len(), cut), (1, 2));
        let (kept, cut) = shift_bars(&hours(0, 3 * H, 10.0), -50.0);
        assert_eq!((kept.len(), cut), (0, 3));
    }
}
