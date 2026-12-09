//! Jahreseröffnungen ([`kw_core::Indicator::YearlyOpen`]) aus IB, nur
//! lesend, je Kontrakt und Jahr.
//!
//! - **Aktien und Indizes:** je Jahr die erste Tageskerze, nur regulärer
//!   Handel ([`use_rth_for`] in `1D`), eine Abfrage über das Jahr.
//! - **Futures mit Roll-Regel:** wie im fortlaufenden Tageschart
//!   ([`continuous::year_open`]): die Eröffnung des Kontrakts, der am
//!   Jahresbeginn vorn war, umgerechnet um die Versätze der Rolls bis zum
//!   gezeigten Kontrakt; Kette und Versätze aus dem Hub, sonst gefragt und
//!   gemerkt. Nur so weit zurück, wie die Kette reicht.
//! - **Eigene Eröffnung des Kontrakts** (volle Handelszeit): bei Futures,
//!   in die noch nicht gerollt wurde ([`basis_of`], nach der Roll-Uhr in
//!   `1m`: so früh, wie ein Intraday-Chart umschaltet), und bei Futures
//!   ohne Roll-Regel (etwa Anleihen und Währungen,
//!   [`continuous::root_of`] ohne Wurzel). Zwischen dem Umschalten und der
//!   Tagesgrenze des Rolls gibt es keinen Wert: Der Versatz wäre sonst zu
//!   früh gemessen.
//! - **Welche Jahre** ([`plan`]): zuerst das laufende, dann rückwärts bis
//!   zum Jahr der ersten Kerze des Charts, mindestens das Vorjahr (der
//!   Wert vor der ersten Sitzung eines Jahres). Je Schritt ein Jahr. Das
//!   laufende Jahr ohne Kerze wird nach [`RECHECK`] neu gefragt,
//!   vergangene Jahre ohne Wert nie wieder.
//! - **Gemerkt** im Hub und in `jahresstart.json`
//!   ([`Hub::commit_year_opens`]), damit die Linien beim Start sofort
//!   stehen; gezeigt nur bei passender Grundlage ([`valid_opens`]). Ändert
//!   sich die Grundlage der Kette, gelten alle Werte des Kontrakts nicht
//!   mehr. Verwirft der Hub eine Reihe des Kontrakts als geändert (etwa
//!   nach einem Split), wird jedes gemerkte Jahr nachgerechnet, das neueste
//!   zuerst. Ein Ergebnis gilt nur, wenn sich der Eintrag während der
//!   Abfragen nicht geändert hat.
//! - **Takt:** jede Abfrage einzeln im gemeinsamen Hintergrund-Takt
//!   ([`Session::background_turn_when_quiet`]), Charts gehen vor; der
//!   Vorlader ([`crate::prefetch`]) ruft [`step`], zuerst für das laufende
//!   Jahr aller Charts ([`urgency`]). Ins Log kommen keine Symbole und
//!   Preise. Nicht mit `--record`.

use std::thread;
use std::time::{Duration, Instant};

use ibapi::market_data::historical::Duration as IbDuration;
use kw_core::tz::exchange_zone;
use kw_core::{BarSize, Instrument, YearOpen, year_of, year_span};

use crate::backfill::CHAIN_WAIT;
use crate::cache::StoredYearOpens;
use crate::continuous::{self, Chain, FetchError, HubOffsets, Page, YearFound, first_daily_bar};
use crate::hub::Hub;
use crate::ib::{IbError, Session};
use crate::quotes::QUIET;
use crate::worker::use_rth_for;

/// Das laufende Jahr ohne Kerze wird nach so vielen Sekunden neu gefragt.
pub const RECHECK: i64 = 3600;
/// So lange wartet ein Schritt höchstens auf den Hintergrund-Takt je
/// Abfrage.
pub const TURN_WAIT: Duration = Duration::from_secs(60);
/// Takt des Wartens auf den Hintergrund.
const TURN_POLL: Duration = Duration::from_millis(100);

/// Grundlage, auf der die Jahreseröffnungen eines Futures gerechnet
/// werden: die der Kette, sobald ein Intraday-Chart auf ihn umschaltet
/// (Roll-Uhr in `1m`), sonst leer (eigene Eröffnung).
pub fn basis_of(chain: &Chain, front: usize, now: i64) -> String {
    match chain
        .switch_at(front, BarSize::M1)
        .is_some_and(|at| at > now)
    {
        true => String::new(),
        false => chain.basis_tag(front),
    }
}

/// Grundlage nach [`basis_of`] ohne Abfrage; leer ohne Roll-Regel.
/// `None`, wenn die Kette des Futures im Hub fehlt oder den Kontrakt nicht
/// kennt: Dann muss sie geholt werden.
pub fn known_basis(hub: &Hub, instrument: &Instrument, now: i64) -> Option<String> {
    let Some(root) = continuous::root_of(instrument) else {
        return Some(String::new());
    };
    let chain = hub.chain(root)?;
    let front = chain.position(instrument.con_id)?;
    Some(basis_of(&chain, front, now))
}

/// Was als Nächstes zu tun ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// Alles da.
    Nothing,
    /// Die Kette fehlt: holen, dann die Grundlage prüfen.
    Chain,
    /// Die Grundlage hat sich geändert: alle Werte verwerfen.
    Reset,
    /// Nach einer verworfenen Reihe dieses gemerkte Jahr nachrechnen.
    Verify(i16),
    /// Alle gemerkten Jahre sind nachgerechnet: Prüfung beenden.
    Settle,
    /// Dieses Jahr fragen.
    Year(i16),
}

/// Nächster Schritt für einen Kontrakt: `basis` nach [`known_basis`],
/// `from` das Jahr der ersten Kerze des Charts, `current` das laufende Jahr
/// der Börsenzeitzone.
pub fn plan(
    stored: Option<&StoredYearOpens>,
    basis: Option<&str>,
    from: i16,
    current: i16,
    now: i64,
) -> Work {
    let Some(basis) = basis else {
        return Work::Chain;
    };
    let Some(s) = stored else {
        return Work::Year(current);
    };
    if s.basis != basis {
        return Work::Reset;
    }
    if s.verify {
        return match s.opens.iter().rev().find(|o| !s.checked.contains(&o.year)) {
            Some(o) => Work::Verify(o.year),
            None => Work::Settle,
        };
    }
    let has = |y: i16| s.opens.iter().any(|o| o.year == y);
    if !has(current)
        && !s
            .pending
            .is_some_and(|(y, at)| y == current && now - at < RECHECK)
    {
        return Work::Year(current);
    }
    let from = from.min(current.saturating_sub(1));
    (from..current)
        .rev()
        .find(|&y| !has(y) && !s.missing.contains(&y))
        .map_or(Work::Nothing, Work::Year)
}

/// Wie dringend der Kontrakt dran ist, ohne Abfrage: `0` für alles, was
/// das laufende Jahr oder die Gültigkeit betrifft, `1` für vergangene
/// Jahre, `None`, wenn nichts zu tun ist.
pub fn urgency(hub: &Hub, instrument: &Instrument, from: i16, now: i64) -> Option<u8> {
    let current = exchange_zone(&instrument.time_zone).and_then(|z| year_of(now, &z))?;
    let basis = known_basis(hub, instrument, now);
    let stored = hub.year_opens(instrument.con_id);
    match plan(stored.as_ref(), basis.as_deref(), from, current, now) {
        Work::Nothing => None,
        Work::Year(y) | Work::Verify(y) if y < current => Some(1),
        _ => Some(0),
    }
}

/// Gemerkte Jahreseröffnungen, die jetzt für den Kontrakt gelten: nur
/// wenn ihre Grundlage der nach [`known_basis`] entspricht (etwa nicht
/// mehr die eigene Eröffnung, nachdem auf den Kontrakt umgeschaltet
/// wurde). Ohne Kette im Hub keine.
pub fn valid_opens(hub: &Hub, instrument: &Instrument, now: i64) -> Vec<YearOpen> {
    let Some(stored) = hub.year_opens(instrument.con_id) else {
        return Vec::new();
    };
    match known_basis(hub, instrument, now) {
        Some(basis) if basis == stored.basis => stored.opens,
        _ => Vec::new(),
    }
}

/// Trägt das Ergebnis für `year` ein: gefunden, im laufenden Jahr noch
/// offen, in einem vergangenen dauerhaft ohne Wert.
pub fn record(s: &mut StoredYearOpens, year: i16, found: Option<YearOpen>, current: i16, now: i64) {
    s.opens.retain(|o| o.year != year);
    s.missing.retain(|&y| y != year);
    match found {
        Some(o) => {
            s.opens.push(o);
            s.opens.sort_by_key(|o| o.year);
            if s.pending.is_some_and(|(y, _)| y == year) {
                s.pending = None;
            }
        }
        None if year >= current => s.pending = Some((year, now)),
        None => {
            s.missing.push(year);
            s.missing.sort_unstable();
        }
    }
}

/// Ein Schritt für einen Kontrakt nach [`plan`]; `Ok(true)`, wenn sich
/// gezeigte Werte geändert haben. `Err` heißt: später erneut.
pub fn step(
    hub: &Hub,
    session: &mut Session,
    instrument: &Instrument,
    from: i16,
    now: i64,
) -> Result<bool, String> {
    let zone = exchange_zone(&instrument.time_zone)
        .ok_or_else(|| format!("Zeitzone {} unbekannt", instrument.time_zone))?;
    let current = year_of(now, &zone).ok_or("Jahr außerhalb des Bereichs")?;
    let until = Instant::now() + TURN_WAIT;
    let chain = match continuous::root_of(instrument) {
        Some(root) => Some((root, chain_of(hub, session, root, instrument, until)?)),
        None => None,
    };
    let front = match &chain {
        Some((_, c)) => Some(
            c.position(instrument.con_id)
                .ok_or("Kontrakt fehlt in der Kette")?,
        ),
        None => None,
    };
    let basis = match (&chain, front) {
        (Some((_, c)), Some(f)) => basis_of(c, f, now),
        _ => String::new(),
    };
    let stored = hub.year_opens(instrument.con_id);
    let work = plan(stored.as_ref(), Some(&basis), from, current, now);
    let fresh = || StoredYearOpens {
        con_id: instrument.con_id,
        basis: basis.clone(),
        ..StoredYearOpens::default()
    };
    let mut fetch = paced_fetch(session, use_rth_for(instrument, BarSize::D1, false), until);
    let mut compute = |year: i16| -> Result<Option<YearOpen>, String> {
        let span = year_span(year, &zone).ok_or("Jahr außerhalb des Bereichs")?;
        let found = match (&chain, front, basis.is_empty()) {
            (Some((root, c)), Some(f), false) => {
                let mut offsets = HubOffsets { hub, root: *root };
                continuous::year_open(c, f, span, now, &mut offsets, &mut fetch)?
            }
            _ => match first_daily_bar(instrument, span, now, &mut fetch) {
                Ok(Some(bar)) => YearFound::Open {
                    time: bar.time,
                    open: bar.open,
                },
                Ok(None) | Err(FetchError::Expired) => YearFound::Missing,
                Err(e) => return Err(e.to_string()),
            },
        };
        Ok(match found {
            YearFound::Open { time, open } => Some(YearOpen { year, time, open }),
            YearFound::Missing => None,
        })
    };
    let before = stored.as_ref();
    let shown = |s: &StoredYearOpens| before.map_or(&[][..], |b| &b.opens[..]) != &s.opens[..];
    match work {
        Work::Nothing | Work::Chain => Ok(false),
        Work::Reset => {
            log::info!("Jahreseröffnung: neue Grundlage, Werte verworfen");
            let s = fresh();
            let changed = shown(&s);
            Ok(hub.commit_year_opens(before, s) && changed)
        }
        Work::Settle => {
            let Some(mut s) = stored.clone() else {
                return Ok(false);
            };
            s.verify = false;
            s.checked.clear();
            hub.commit_year_opens(before, s);
            Ok(false)
        }
        Work::Verify(year) => {
            let Some(mut s) = stored.clone() else {
                return Ok(false);
            };
            let again = compute(year)?;
            if s.opens.iter().find(|o| o.year == year) != again.as_ref() {
                log::info!("Jahreseröffnung: Wert nach Prüfung geändert");
            }
            record(&mut s, year, again, current, now);
            s.checked.push(year);
            let changed = shown(&s);
            Ok(hub.commit_year_opens(before, s) && changed)
        }
        Work::Year(year) => {
            let found = compute(year)?;
            let mut s = stored.clone().unwrap_or_else(fresh);
            record(&mut s, year, found, current, now);
            let changed = shown(&s);
            Ok(hub.commit_year_opens(before, s) && changed)
        }
    }
}

/// Kette mit dem Kontrakt aus dem Hub, sonst gefragt
/// ([`continuous::chain_for_paced`]), die eigene Abfrage erst nach einem
/// Hintergrund-Takt.
fn chain_of(
    hub: &Hub,
    session: &mut Session,
    root: crate::select::FutureRoot,
    instrument: &Instrument,
    until: Instant,
) -> Result<Chain, String> {
    if let Some(chain) = hub
        .chain(root)
        .filter(|c| c.position(instrument.con_id).is_some())
    {
        return Ok(chain);
    }
    let deadline = Instant::now() + CHAIN_WAIT;
    let mut wait = |d: Duration| {
        if Instant::now() + d > deadline {
            return false;
        }
        thread::sleep(d);
        true
    };
    let mut turn = |s: &Session| wait_turn(s, until);
    continuous::chain_for_paced(hub, session, root, instrument.con_id, &mut wait, &mut turn)
        .map_err(|e| e.to_string())
}

/// Wartet auf den gemeinsamen Hintergrund-Takt (Ruhe und Abstand), höchstens
/// bis `until` und solange die Verbindung steht.
fn wait_turn(session: &Session, until: Instant) -> bool {
    loop {
        if !session.is_connected() {
            return false;
        }
        if session.background_turn_when_quiet(QUIET) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(TURN_POLL);
    }
}

/// Tageskerzen, jede Abfrage nach einem eigenen Hintergrund-Takt.
fn paced_fetch(
    session: &mut Session,
    use_rth: bool,
    until: Instant,
) -> impl FnMut(&Instrument, i64, IbDuration) -> Result<Page, FetchError> + '_ {
    move |instrument, end, duration| {
        if !wait_turn(session, until) {
            return Err(FetchError::Ib(IbError::Data(
                "kein Hintergrund-Takt".into(),
            )));
        }
        continuous::fetch_page(session, instrument, BarSize::D1, use_rth, end, duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::continuous::tests::es_chain;

    fn open(year: i16) -> YearOpen {
        YearOpen {
            year,
            time: 0,
            open: 100.0 + f64::from(year - 2000),
        }
    }

    fn stored(basis: &str, years: &[i16]) -> StoredYearOpens {
        StoredYearOpens {
            con_id: 1,
            basis: basis.into(),
            opens: years.iter().map(|&y| open(y)).collect(),
            ..StoredYearOpens::default()
        }
    }

    #[test]
    fn the_current_year_comes_first_then_back_to_the_chart_start() {
        let now = 1_800_000_000;
        assert_eq!(plan(None, Some("a"), 2027, 2027, now), Work::Year(2027));
        assert_eq!(plan(None, None, 2027, 2027, now), Work::Chain);
        let mut s = stored("a", &[2027]);
        // Mindestens das Vorjahr, auch wenn der Chart erst heuer beginnt.
        assert_eq!(plan(Some(&s), Some("a"), 2027, 2027, now), Work::Year(2026));
        record(&mut s, 2026, Some(open(2026)), 2027, now);
        assert_eq!(plan(Some(&s), Some("a"), 2027, 2027, now), Work::Nothing);
        // Reicht der Chart weiter zurück, rückwärts Jahr für Jahr.
        assert_eq!(plan(Some(&s), Some("a"), 2024, 2027, now), Work::Year(2025));
        record(&mut s, 2025, None, 2027, now);
        assert_eq!(s.missing, [2025]);
        assert_eq!(plan(Some(&s), Some("a"), 2024, 2027, now), Work::Year(2024));
        record(&mut s, 2024, Some(open(2024)), 2027, now);
        assert_eq!(plan(Some(&s), Some("a"), 2024, 2027, now), Work::Nothing);
        assert_eq!(
            s.opens.iter().map(|o| o.year).collect::<Vec<_>>(),
            [2024, 2026, 2027]
        );
        // Ohne Kette: erst sie holen; andere Grundlage: alles neu.
        assert_eq!(plan(Some(&s), None, 2024, 2027, now), Work::Chain);
        assert_eq!(plan(Some(&s), Some("b"), 2024, 2027, now), Work::Reset);
    }

    #[test]
    fn a_year_without_its_first_session_is_asked_again_hourly() {
        let now = 1_800_000_000;
        let mut s = stored("", &[2026]);
        // 1. Januar 2027: noch keine Kerze.
        assert_eq!(plan(Some(&s), Some(""), 2027, 2027, now), Work::Year(2027));
        record(&mut s, 2027, None, 2027, now);
        assert_eq!(s.pending, Some((2027, now)));
        assert!(
            s.missing.is_empty(),
            "das laufende Jahr ist nie dauerhaft leer"
        );
        assert_eq!(
            plan(Some(&s), Some(""), 2027, 2027, now + RECHECK - 1),
            Work::Nothing
        );
        assert_eq!(
            plan(Some(&s), Some(""), 2027, 2027, now + RECHECK),
            Work::Year(2027)
        );
        record(&mut s, 2027, Some(open(2027)), 2027, now + RECHECK);
        assert_eq!(s.pending, None);
        assert_eq!(s.opens.last(), Some(&open(2027)));
    }

    #[test]
    fn a_dropped_series_makes_every_stored_year_be_checked_again() {
        let now = 1_800_000_000;
        let mut s = stored("", &[2025, 2026, 2027]);
        s.verify = true;
        let next = |s: &StoredYearOpens| plan(Some(s), Some(""), 2025, 2027, now);
        assert_eq!(next(&s), Work::Verify(2027));
        s.checked.push(2027);
        assert_eq!(next(&s), Work::Verify(2026));
        // Ein geänderter Wert ersetzt nur sein Jahr.
        let changed = YearOpen {
            open: 55.5,
            ..open(2026)
        };
        record(&mut s, 2026, Some(changed), 2027, now);
        s.checked.push(2026);
        assert_eq!(next(&s), Work::Verify(2025));
        s.checked.push(2025);
        assert_eq!(next(&s), Work::Settle);
        assert_eq!(s.opens.len(), 3);
        assert_eq!(s.opens[1], changed);
        // Ohne gemerkte Werte gibt es nichts nachzurechnen.
        let mut empty = stored("", &[]);
        empty.verify = true;
        assert_eq!(next(&empty), Work::Settle);
    }

    #[test]
    fn stored_opens_show_only_on_the_basis_that_holds_now() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(crate::ib::Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        })
        .with_cache(dir.path().to_path_buf());
        let chain = hub.store_chain(es_chain());
        let front = chain.links()[4].instrument.clone();
        assert_eq!(continuous::root_of(&front), Some(chain.root()));
        let at = chain.switch_at(4, BarSize::M1).unwrap();
        // Vor dem Roll gemerkt: die eigene Eröffnung (leere Grundlage).
        let own = StoredYearOpens {
            con_id: front.con_id,
            opens: vec![open(2026)],
            ..StoredYearOpens::default()
        };
        assert!(hub.commit_year_opens(None, own));
        assert_eq!(valid_opens(&hub, &front, at - 1), [open(2026)]);
        // Nach dem Umschalten gilt sie nicht mehr, auch ohne Verbindung.
        assert!(valid_opens(&hub, &front, at).is_empty());
        assert_eq!(urgency(&hub, &front, 2026, at), Some(0));
        // Ein Kontrakt ohne Kette im Hub zeigt nichts, bis sie geholt ist.
        let mut other = front.clone();
        other.con_id = 999;
        let stored = StoredYearOpens {
            con_id: 999,
            opens: vec![open(2026)],
            ..StoredYearOpens::default()
        };
        assert!(hub.commit_year_opens(None, stored));
        assert!(valid_opens(&hub, &other, at - 1).is_empty());
    }

    #[test]
    fn a_contract_opens_on_its_own_until_an_intraday_chart_switches_to_it() {
        let chain = es_chain();
        let at = chain.switch_at(4, BarSize::M1).unwrap();
        assert_eq!(basis_of(&chain, 4, at - 1), "");
        assert_eq!(basis_of(&chain, 4, at), chain.basis_tag(4));
        assert!(!chain.basis_tag(4).is_empty());
        // Umgeschaltet wird vor der Tagesgrenze des Rolls.
        assert!(at <= chain.cut_at(4, BarSize::D1).unwrap());
    }
}
