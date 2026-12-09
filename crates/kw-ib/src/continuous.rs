//! Fortlaufende Futures-Charts (Schritt 5 „durchgehende Futures“).
//!
//! Ein fortlaufender Chart zeigt den Kontrakt, den die App heute wählt
//! ([`crate::select::select_future`]), mit echten Kursen ab dem Roll auf
//! ihn; davor die Vormonate, zurückgerechnet um die Preislücken an den
//! Rolls ([`kw_core::continuous`]). Positionen, Alarme, Preislinie und
//! Live-Kerzen gelten so weiter für den aktuellen Kontrakt, und die
//! Historie reicht ohne Sprünge an den Verfällen zurück, soweit IB sie für
//! abgelaufene Kontrakte liefert.
//!
//! - **Kette** ([`Chain`]): die Kontrakte einer Wurzel inklusive
//!   abgelaufener (Kontraktsuche mit `include_expired`), nach Handelsende
//!   sortiert, mit dem Roll auf jeden ([`crate::select::FutureRules::roll`]).
//!   Fehlt ein Kontrakt im Takt der Wurzel
//!   ([`crate::select::FutureRules::cycle_months`]), beginnt dort ein neuer
//!   Block; über die Lücke wird nicht gerollt. Abgelaufene Kontrakte ändern
//!   sich nicht: Der Hub hält die Kette in `ketten.json`
//!   ([`crate::hub::Hub::chain`]) und fragt erst neu, wenn der aktuelle
//!   Kontrakt darin fehlt, je Wurzel höchstens eine Abfrage zugleich
//!   ([`chain_for`]). Löst ein Chart eine Wurzel neu auf, ist die Antwort
//!   schon die Kette ([`adopt_candidates`]).
//! - **Grenze am Roll:** je Kerzengröße der Beginn der Kerze, in die der
//!   Roll fällt ([`kw_core::continuous::RollRule::cut`], [`Chain::cut_at`]);
//!   sie gehört ganz dem neuen Kontrakt. Dieselbe Grenze gilt in Historie,
//!   Snapshot ([`from_cut`]) und Updates ([`admits`]).
//! - **Reihe:** eigener Schlüssel ([`crate::cache::SeriesKey::continuous`]),
//!   rohe Reihen bleiben unberührt. Der Stream des aktuellen Kontrakts führt
//!   nur Kerzen ab dessen Grenze; was der Cache davor hat, bleibt davor
//!   stehen ([`split_at_cut`], [`joins`]).
//! - **Nachladen** ([`load_older`], aus [`crate::backfill`]): erst ältere
//!   Kerzen des Kontrakts am Anfang der Reihe bis zu seiner Grenze, dann der
//!   Vormonat bis zur Grenze ([`Step`]), verschoben um die Summe der
//!   Versätze danach. Eine leere Seite beweist nichts über die Zeit davor:
//!   Es wird weitergeblättert, bis Kerzen kommen, der Abschnitt abgedeckt
//!   ist oder [`MAX_EMPTY_PAGES`] Seiten in Folge leer blieben.
//! - **Versatz** ([`RollOffset`]): an der letzten Kerze vor der Grenze, die
//!   beide Kontrakte haben, gesucht über wachsende Zeiträume
//!   ([`overlap_durations`]). Ohne gemeinsame Kerze gibt es keinen Versatz;
//!   dann endet die Historie am Roll, und nichts wird gemerkt. Gerechnete
//!   Versätze merkt sich der Hub ([`Offsets`]).
//! - **Ende:** kein älterer Kontrakt im Block, keine Daten mehr von IB, ein
//!   abgelaufener Kontrakt ohne Historie (TWS 166, [`FetchError::Expired`])
//!   oder Preise ≤ 0 nach der Verschiebung: [`Older::End`], wie am Anfang
//!   einer rohen Reihe. Haben beide Kontrakte vor einem Roll keine
//!   gemeinsame Kerze, endet die Historie dort ebenso, ohne erfundenen
//!   Versatz; der Roll bekommt eine Marke ohne Vergleich (`Roll H7 ?`),
//!   damit zu sehen ist, warum (Codex R3).
//! - **Marken** ([`roll_marks`]): je Roll mit bekanntem Versatz Grenze,
//!   Kontrakte, Versatz und Verschiebung, damit das Fenster sie zeichnen
//!   kann.
//! - **Aktueller Kontrakt** ([`Chain::continuous_front`]): Die App wählt
//!   den nächsten nicht abgelaufenen ([`crate::select::select_future`]),
//!   die Reihe aber rollt schon nach der Regel, Tage vor dem Verfall. Ab
//!   dem Roll zeigt der fortlaufende Chart den neuen Kontrakt, live wie
//!   beim Nachladen; sein Stream führt nur Kerzen seines Abschnitts
//!   ([`Section`]), bis zur Grenze des nächsten Rolls (Codex R3).

use std::time::Duration;

use ibapi::market_data::historical::Duration as IbDuration;
use jiff::tz::TimeZone;
use kw_core::cache::CachedSeries;
use kw_core::continuous::{ContractTag, RollMark, roll_offset, shift_bars};
use kw_core::decimal::add_decimal;
use kw_core::first_bar;
use kw_core::tz::normalize_time_zone;
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, LiveSeries, Span};
use serde::{Deserialize, Serialize};

use crate::cache::StoredChain;
use crate::classify::ErrorClass;
use crate::hub::{ChainTurn, Hub};
use crate::ib::{
    History, HistoryRequest, IbError, Session, candidate_from_details, default_duration,
    nominal_seconds,
};
use crate::select::{Candidate, FutureRoot, InstrumentSpec, expires_at, future_filter};

/// Kennung der TWS für eine Historienabfrage auf einen abgelaufenen
/// Kontrakt, für den es keine Daten mehr gibt (HMDS). Dauerhaft: Eine
/// Wiederholung ergibt dasselbe.
pub const EXPIRED_CONTRACT_CODE: i32 = 166;

/// Höchstens so viele leere Seiten in Folge blättert [`load_older`]
/// zurück; danach gilt der Anfang der Daten als erreicht.
pub const MAX_EMPTY_PAGES: usize = 10;

/// Abstand, in dem ein Chart nachsieht, ob ein anderer die Kette schon
/// geholt hat ([`chain_for`]).
pub const CHAIN_POLL: Duration = Duration::from_millis(200);

/// Ein Kontrakt der Kette.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// Ohne Handelszeiten; sie gelten nur für die nächsten Tage.
    pub instrument: Instrument,
    /// Handelsende (Unix-Sekunden), nach der Schlusszeit der Wurzel.
    pub end: i64,
    /// Roll vom vorigen Kontrakt der Kette auf diesen; `None` beim ersten
    /// eines Blocks (ältester oder nach einer Lücke im Takt).
    pub roll_in: Option<i64>,
}

/// Die Kontrakte einer Futures-Wurzel nach Handelsende, älteste zuerst.
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    root: FutureRoot,
    links: Vec<Link>,
}

/// Warum keine Kette entstand.
#[derive(Debug, Clone, PartialEq)]
pub enum ChainError {
    /// Kein Kontrakt mit letztem Handelstag passt zur Wurzel.
    Empty { received: usize },
    /// Zwei Kontrakte enden zugleich.
    SameEnd(String, String),
    /// Der Roll auf diesen Kontrakt ist nicht zu rechnen (Zeitzone der
    /// Regel unbekannt).
    BadRoll(String),
    /// Der aktuelle Kontrakt (conId) fehlt auch in der frisch gefragten
    /// Kette.
    Missing(i64),
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChainError::Empty { received } => {
                write!(f, "keine Kette ({received} Treffer vor den Filtern)")
            }
            ChainError::SameEnd(a, b) => write!(f, "{a} und {b} enden zugleich"),
            ChainError::BadRoll(c) => write!(f, "Roll auf {c} nicht zu rechnen"),
            ChainError::Missing(id) => write!(f, "conId {id} fehlt in der Kette"),
        }
    }
}

impl std::error::Error for ChainError {}

/// Monat eines Kontrakts als fortlaufende Zahl (Jahr · 12 + Monat): aus
/// dem Kontraktmonat (`JJJJMM…`), sonst aus dem letzten Handelstag.
fn month_index(i: &Instrument) -> Option<i32> {
    let from_month = i.contract_month.as_deref().and_then(|m| {
        let year: i32 = m.get(..4)?.parse().ok()?;
        let month: i32 = m.get(4..6)?.parse().ok()?;
        (1..=12).contains(&month).then_some(year * 12 + month - 1)
    });
    from_month.or_else(|| {
        i.last_trade_date
            .map(|d| i32::from(d.year()) * 12 + i32::from(d.month()) - 1)
    })
}

/// Zeitzone, die alle Kontrakte mit Angabe teilen (nach
/// [`normalize_time_zone`]); `None`, wenn keiner eine bekannte hat oder sie
/// sich widersprechen.
fn shared_time_zone(candidates: &[&Candidate]) -> Option<String> {
    let mut zones = candidates
        .iter()
        .filter(|c| !c.time_zone.trim().is_empty())
        .map(|c| normalize_time_zone(&c.time_zone));
    let first = zones.next()??;
    zones
        .all(|z| z.as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// Ob `next` im Takt der Wurzel direkt auf `prev` folgt.
fn follows(prev: &Instrument, next: &Instrument, cycle_months: i32) -> bool {
    match (month_index(prev), month_index(next)) {
        (Some(a), Some(b)) => b - a <= cycle_months,
        _ => false,
    }
}

impl Chain {
    /// Kette aus den Treffern einer Kontraktsuche der Wurzel: Filter wie bei
    /// der Wahl ([`future_filter`]); Kontrakte ohne letzten Handelstag oder
    /// mit unbekannter Zeitzone fehlen.
    ///
    /// Abgelaufene Kontrakte meldet die TWS ohne Zeitzone (live 2026-12-09:
    /// ESZ4 bis ESU6 mit leerem `timeZoneId`, die laufenden mit
    /// `US/Central`). Ein Kontrakt ohne Angabe übernimmt die Zeitzone der
    /// übrigen Kontrakte der Wurzel, die alle an derselben Börse handeln,
    /// wenn diese sich einig sind ([`shared_time_zone`]). Ein Name, den
    /// [`normalize_time_zone`] nicht kennt, bleibt ein Ausschluss.
    pub fn from_candidates(
        root: FutureRoot,
        candidates: &[Candidate],
    ) -> Result<Chain, ChainError> {
        let ours: Vec<&Candidate> = candidates
            .iter()
            .filter(|c| future_filter(root, c))
            .collect();
        let shared = shared_time_zone(&ours);
        let instruments: Vec<Instrument> = ours
            .into_iter()
            .filter_map(|c| {
                let mut i = c.to_instrument(InstrumentKind::Future);
                i.time_zone = if i.time_zone.trim().is_empty() {
                    shared.clone()?
                } else {
                    normalize_time_zone(&i.time_zone)?
                };
                Some(i)
            })
            .collect();
        Chain::from_instruments(root, instruments).map_err(|e| match e {
            ChainError::Empty { .. } => ChainError::Empty {
                received: candidates.len(),
            },
            other => other,
        })
    }

    /// Kette aus Instrumenten der Wurzel `root`, in beliebiger Folge; je
    /// conId zählt das erste. Folgt ein Kontrakt nicht im Takt der Wurzel
    /// auf den vorigen, beginnt mit ihm ein neuer Block ohne Roll.
    pub fn from_instruments(
        root: FutureRoot,
        instruments: Vec<Instrument>,
    ) -> Result<Chain, ChainError> {
        let rules = root.rules();
        let received = instruments.len();
        let mut items: Vec<(i64, Instrument)> = Vec::new();
        for mut i in instruments {
            let Some(end) = i
                .last_trade_date
                .and_then(|d| expires_at(d, rules.close).ok())
            else {
                continue;
            };
            if items.iter().any(|(_, x)| x.con_id == i.con_id) {
                continue;
            }
            i.liquid_hours = None;
            i.trading_hours = None;
            items.push((end.as_second(), i));
        }
        if items.is_empty() {
            return Err(ChainError::Empty { received });
        }
        items.sort_by_key(|(end, i)| (*end, i.con_id));
        if let Some(w) = items.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(ChainError::SameEnd(
                w[0].1.local_symbol.clone(),
                w[1].1.local_symbol.clone(),
            ));
        }
        // Der Roll hängt nur am Handelsende des Vorgängers und wächst mit
        // ihm; er liegt vor diesem Ende und so vor dem eigenen.
        let mut links: Vec<Link> = Vec::with_capacity(items.len());
        for (end, instrument) in items {
            let roll_in = match links.last() {
                Some(prev) if follows(&prev.instrument, &instrument, rules.cycle_months) => Some(
                    rules
                        .roll
                        .roll_time(prev.end)
                        .ok_or_else(|| ChainError::BadRoll(instrument.local_symbol.clone()))?,
                ),
                _ => None,
            };
            links.push(Link {
                instrument,
                end,
                roll_in,
            });
        }
        Ok(Chain { root, links })
    }

    /// Diese Kette mit den Kontrakten von `newer`; bei gleicher conId gilt
    /// `newer`. Kontrakte, die IB nicht mehr meldet, bleiben; fehlt
    /// zwischen beiden ein Kontrakt, trennt die Lücke zwei Blöcke.
    pub fn merged(&self, newer: &Chain) -> Result<Chain, ChainError> {
        let mut instruments: Vec<Instrument> =
            newer.links.iter().map(|l| l.instrument.clone()).collect();
        instruments.extend(
            self.links
                .iter()
                .filter(|l| newer.position(l.instrument.con_id).is_none())
                .map(|l| l.instrument.clone()),
        );
        Chain::from_instruments(self.root, instruments)
    }

    pub fn root(&self) -> FutureRoot {
        self.root
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    /// Stelle des Kontrakts mit der conId `con_id`.
    pub fn position(&self, con_id: i64) -> Option<usize> {
        self.links
            .iter()
            .position(|l| l.instrument.con_id == con_id)
    }

    /// Roll auf den Kontrakt `con_id` nach der Regel der Wurzel. `None`,
    /// wenn er fehlt oder seinen Block beginnt.
    pub fn roll_start(&self, con_id: i64) -> Option<i64> {
        self.links.get(self.position(con_id)?)?.roll_in
    }

    /// Grenze am Roll auf den Kontrakt `index` in Kerzen der Größe
    /// `bar_size` ([`kw_core::continuous::RollRule::cut`]): seine erste
    /// Kerzenzeit in der fortlaufenden Reihe. `None` beim ersten eines
    /// Blocks.
    pub fn cut_at(&self, index: usize, bar_size: BarSize) -> Option<i64> {
        let link = self.links.get(index)?;
        let roll = link.roll_in?;
        let rule = self.root.rules().roll;
        let zone = link
            .instrument
            .exchange_time_zone()
            .or_else(|| TimeZone::get(rule.zone).ok());
        Some(
            zone.and_then(|z| rule.cut(roll, bar_size, &z))
                .unwrap_or(roll),
        )
    }

    /// Wie [`Self::cut_at`] für den Kontrakt `con_id`: Ab hier zeigt ihn
    /// der fortlaufende Chart.
    pub fn bar_cut(&self, con_id: i64, bar_size: BarSize) -> Option<i64> {
        self.cut_at(self.position(con_id)?, bar_size)
    }

    /// Kontrakt `index` für Marken und Log.
    pub fn tag(&self, index: usize) -> ContractTag {
        let i = &self.links[index].instrument;
        ContractTag {
            con_id: i.con_id,
            name: i.local_symbol.clone(),
        }
    }

    /// Beginn des Abschnitts von `index`: seine Grenze. Dem ersten eines
    /// Blocks fehlt der Kontrakt davor; sein Abschnitt gilt so lang wie der
    /// Abstand der Handelsenden zum nächsten. `None`, wenn auch der nächste
    /// fehlt.
    fn window_start(&self, index: usize, bar_size: BarSize) -> Option<i64> {
        let link = self.links.get(index)?;
        if link.roll_in.is_some() {
            return self.cut_at(index, bar_size);
        }
        let next = self.links.get(index + 1)?;
        Some(self.cut_at(index + 1, bar_size)? - (next.end - link.end))
    }

    /// Ab wann der fortlaufende Chart in `bar_size` den Kontrakt `index`
    /// zeigt ([`kw_core::continuous::switch_at`]); `None` beim ersten eines
    /// Blocks.
    pub fn switch_at(&self, index: usize, bar_size: BarSize) -> Option<i64> {
        let roll = self.links.get(index)?.roll_in?;
        let cut = self.cut_at(index, bar_size)?;
        Some(kw_core::continuous::switch_at(roll, cut, bar_size))
    }

    /// Aktueller Kontrakt des fortlaufenden Charts zur Zeit `now`: vom
    /// Kontrakt `from` aus, den die App wählt
    /// ([`crate::select::select_future`], der nächste nicht abgelaufene),
    /// so weit vor, wie Rolls in `bar_size` schon gelten. Zwischen Roll und
    /// Verfall ist das der nächste Kontrakt (Codex R3).
    pub fn continuous_front(&self, from: usize, now: i64, bar_size: BarSize) -> usize {
        let mut index = from;
        while self
            .switch_at(index + 1, bar_size)
            .is_some_and(|at| at <= now)
        {
            index += 1;
        }
        index
    }

    /// Abschnitt des Kontrakts `index` als aktueller der fortlaufenden
    /// Reihe in `bar_size`: ab seiner Grenze (beim ersten eines Blocks ab
    /// dem Beginn seines Abschnitts, wie beim Nachladen, Codex R3) bis vor
    /// die Grenze des nächsten Rolls.
    pub fn section(&self, index: usize, bar_size: BarSize) -> Section {
        Section {
            from: self.window_start(index, bar_size),
            until: self.cut_at(index + 1, bar_size),
        }
    }

    /// Kennung der Grundlage ([`Self::basis`]) der fortlaufenden Reihe mit
    /// dem aktuellen Kontrakt `index`: conIds und Rolls seines Blocks. Der
    /// Kerzencache trägt sie mit; passt sie nicht mehr, gilt er nicht
    /// (Codex R3).
    pub fn basis_tag(&self, index: usize) -> String {
        self.basis(index)
            .iter()
            .map(|(id, roll)| match roll {
                Some(r) => format!("{id}:{r}"),
                None => format!("{id}:-"),
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Ob der Versatz `o` zu dieser Kette passt: Nachbarn im selben Block,
    /// gemessen an der Grenze, die der Roll heute hat (Codex R3).
    pub fn fits(&self, o: &RollOffset) -> bool {
        self.position(o.to).is_some_and(|j| {
            j > 0
                && self.links[j - 1].instrument.con_id == o.from
                && o.cut.is_some()
                && self.cut_at(j, o.bar_size) == o.cut
        })
    }

    /// Erster Kontrakt des Blocks, zu dem `front` gehört.
    fn block_start(&self, front: usize) -> usize {
        (0..=front)
            .rev()
            .find(|&i| self.links[i].roll_in.is_none())
            .unwrap_or(0)
    }

    /// Grundlage der fortlaufenden Reihe mit dem aktuellen Kontrakt
    /// `index`: die Kontrakte seines Blocks bis zu ihm mit ihren Rolls.
    fn basis(&self, index: usize) -> Vec<(i64, Option<i64>)> {
        self.links[self.block_start(index)..=index]
            .iter()
            .map(|l| (l.instrument.con_id, l.roll_in))
            .collect()
    }

    /// Kontrakte, deren fortlaufende Reihe in dieser Kette eine andere
    /// Grundlage hat als in `old` ([`Self::basis`]): ein Vorgänger kam
    /// dazu oder fiel weg, ein Roll liegt anders. Ihre gespeicherten Reihen
    /// gelten nicht mehr; sie könnten rohe Kerzen von vor einem nun
    /// bekannten Roll enthalten (Codex R2). Nur Kontrakte beider Ketten;
    /// ein neuer hat noch keine Reihe.
    pub fn rebased(&self, old: &Chain) -> Vec<Instrument> {
        self.links
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let j = old.position(l.instrument.con_id)?;
                (old.basis(j) != self.basis(i)).then(|| l.instrument.clone())
            })
            .collect()
    }

    /// Nächster Schritt des Nachladens vor `before` (Zeit der ersten Kerze
    /// der Reihe), wenn der Kontrakt `front` der aktuelle ist. Über den
    /// Anfang seines Blocks geht es nicht hinaus.
    pub fn next_step(&self, front: usize, before: i64, bar_size: BarSize) -> Step {
        if front >= self.links.len() {
            return Step::End;
        }
        let low = self.block_start(front);
        let Some(index) = (low..=front)
            .rev()
            .find(|&i| self.window_start(i, bar_size).is_none_or(|s| s <= before))
        else {
            return Step::End;
        };
        match self.window_start(index, bar_size) {
            None => Step::Same {
                index,
                end: before,
                from: None,
            },
            Some(start) if before > start => Step::Same {
                index,
                end: before,
                from: Some(start),
            },
            Some(_) => self.cross_into(index, bar_size),
        }
    }

    /// Den Roll in den Kontrakt `index` überqueren; beim ersten eines
    /// Blocks [`Step::End`].
    pub fn cross_into(&self, index: usize, bar_size: BarSize) -> Step {
        match (index.checked_sub(1), self.cut_at(index, bar_size)) {
            (Some(older), Some(cut)) => Step::Cross {
                older,
                newer: index,
                cut,
                from: self.window_start(older, bar_size),
            },
            _ => Step::End,
        }
    }

    /// Für die Platte, mit den gemessenen Versätzen aus `offsets`; ein Roll
    /// ohne Vergleich bleibt nur im Speicher.
    pub fn stored(&self, offsets: &[RollOffset], id: u64) -> StoredChain {
        StoredChain {
            root: self.root.symbol().to_owned(),
            contracts: self.links.iter().map(|l| l.instrument.clone()).collect(),
            offsets: offsets
                .iter()
                .filter(|o| o.compared_at.is_some())
                .cloned()
                .collect(),
            id: Some(id),
        }
    }

    /// Von der Platte; `None` bei unbekannter Wurzel oder ohne Kette.
    /// Versätze, die nicht zur Kette passen ([`Self::fits`]), fallen weg.
    pub fn from_stored(stored: &StoredChain) -> Option<(Chain, Vec<RollOffset>)> {
        let root = FutureRoot::from_symbol(&stored.root)?;
        let chain = Chain::from_instruments(root, stored.contracts.clone()).ok()?;
        let offsets = stored
            .offsets
            .iter()
            .filter(|o| chain.fits(o))
            .cloned()
            .collect();
        Some((chain, offsets))
    }
}

/// Abschnitt des aktuellen Kontrakts in seiner fortlaufenden Reihe
/// ([`Chain::section`]): seine Kerzen ab `from` und vor `until`. Davor
/// liegen die zurückgerechneten Vormonate; ab `until` gehört die Reihe dem
/// nächsten Kontrakt, dessen Stream übernimmt. `None`: keine Grenze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Section {
    pub from: Option<i64>,
    pub until: Option<i64>,
}

impl Section {
    /// Ob eine Kerze des Kontrakts in den Abschnitt gehört.
    pub fn admits(&self, bar: &Bar) -> bool {
        self.from.is_none_or(|f| bar.time >= f) && self.until.is_none_or(|u| bar.time < u)
    }

    /// Kerzen eines Snapshots im Abschnitt; der Zeitraum beginnt frühestens
    /// an `from`.
    pub fn keep(&self, bars: &[Bar], span: Span) -> (Vec<Bar>, Span) {
        let (mut kept, span) = match self.from {
            Some(cut) => from_cut(bars, span, cut),
            None => (bars.to_vec(), span),
        };
        if let Some(until) = self.until {
            kept.retain(|b| b.time < until);
        }
        (kept, span)
    }

    /// Teilt den Cache: der zurückgerechnete Teil vor `from` und der Teil
    /// des Kontrakts im Abschnitt ([`split_at_cut`]); Kerzen ab `until`
    /// fallen weg.
    pub fn split(&self, cached: &CachedSeries) -> (Vec<Bar>, Option<CachedSeries>) {
        let (older, own) = match self.from {
            Some(cut) => split_at_cut(cached, cut),
            None => (Vec::new(), Some(cached.clone())),
        };
        let own = match (own, self.until) {
            (Some(own), Some(until)) if own.bars().last().is_some_and(|b| b.time >= until) => {
                let kept: Vec<Bar> = own
                    .bars()
                    .iter()
                    .copied()
                    .filter(|b| b.time < until)
                    .collect();
                if kept.is_empty() {
                    None
                } else {
                    CachedSeries::new(own.bar_size(), kept, own.verified().min(until - 1))
                        .ok()
                        .map(|c| c.with_saved_at(own.saved_at()))
                }
            }
            (own, _) => own,
        };
        (older, own)
    }
}

/// Wurzel eines Futures, wenn der fortlaufende Chart für ihn gilt
/// ([`FutureRoot::matching`]).
pub fn root_of(instrument: &Instrument) -> Option<FutureRoot> {
    if instrument.kind != InstrumentKind::Future {
        return None;
    }
    FutureRoot::matching(
        &instrument.currency,
        &instrument.exchange,
        &instrument.trading_class,
        instrument.multiplier,
    )
}

/// Warum die Kette fehlt.
#[derive(Debug)]
pub enum ChainFailure {
    /// Abfrage gescheitert.
    Ib(IbError),
    /// Antwort unbrauchbar.
    Chain(ChainError),
    /// Wechsel, Schließen oder Frist beim Warten.
    Aborted,
}

impl std::fmt::Display for ChainFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChainFailure::Ib(e) => write!(f, "Kette: {e}"),
            ChainFailure::Chain(e) => write!(f, "Kette: {e}"),
            ChainFailure::Aborted => write!(f, "Kette: Warten abgebrochen"),
        }
    }
}

impl std::error::Error for ChainFailure {}

/// Fragt die Kette bei IB: Kontraktsuche der Wurzel mit abgelaufenen
/// Kontrakten ([`Session::contract_details`] setzt bei Futures
/// `include_expired`), über die Spur der Kontraktsuche der Bremse.
pub fn fetch_chain(session: &mut Session, root: FutureRoot) -> Result<Chain, ChainFailure> {
    let details = session
        .contract_details(&InstrumentSpec::Future(root))
        .map_err(ChainFailure::Ib)?;
    let candidates: Vec<Candidate> = details.iter().map(candidate_from_details).collect();
    Chain::from_candidates(root, &candidates).map_err(ChainFailure::Chain)
}

/// Übernimmt die Kandidaten einer Auflösung der Wurzel `root` als Kette
/// in den Hub ([`Hub::store_chain`]); die Kontraktsuche fragt Futures schon
/// samt abgelaufener. `None`, wenn daraus keine Kette wird.
pub fn adopt_candidates(hub: &Hub, root: FutureRoot, candidates: &[Candidate]) -> Option<Chain> {
    match Chain::from_candidates(root, candidates) {
        Ok(chain) => Some(hub.store_chain(chain)),
        Err(e) => {
            log::info!("Kette {} aus der Auflösung: {e}", root.symbol());
            None
        }
    }
}

/// Ergebnis von [`await_chain`].
#[derive(Debug, Clone, PartialEq)]
pub enum Awaited {
    /// Die Kette mit dem Kontrakt liegt im Hub.
    Found(Chain),
    /// Dieser Aufrufer fragt; er gibt die Wurzel danach frei
    /// ([`Hub::release_chain`]).
    Claimed,
    /// `wait` gab `false` zurück.
    Aborted,
}

/// Wartet, bis die Kette der Wurzel `root` mit dem Kontrakt `con_id` im
/// Hub liegt oder niemand anderes sie gerade fragt; je Wurzel fragt nur
/// einer, Nachsehen und Anspruch unter einer Sperre ([`Hub::claim_chain`]). `wait(d)` wartet `d` und gibt `false` zum
/// Abbruch zurück.
pub fn await_chain(
    hub: &Hub,
    root: FutureRoot,
    con_id: i64,
    wait: &mut dyn FnMut(Duration) -> bool,
) -> Awaited {
    loop {
        match hub.claim_chain(root, con_id) {
            ChainTurn::Known(chain) => return Awaited::Found(chain),
            ChainTurn::Mine => return Awaited::Claimed,
            ChainTurn::Busy if !wait(CHAIN_POLL) => return Awaited::Aborted,
            ChainTurn::Busy => {}
        }
    }
}

/// Kette mit dem Kontrakt `con_id` aus dem Hub; fehlt er dort (erster
/// Start, neuer Kontrakt nach einem Verfall), wird sie neu gefragt, nach
/// der Bremse ([`Session::wait_before_resolve`], abgewartet mit `wait`), und
/// mit der gemerkten zusammengeführt ([`Hub::store_chain`]). Fragt schon ein
/// anderer, wird auf ihn gewartet ([`await_chain`]).
pub fn chain_for(
    hub: &Hub,
    session: &mut Session,
    root: FutureRoot,
    con_id: i64,
    wait: &mut dyn FnMut(Duration) -> bool,
) -> Result<Chain, ChainFailure> {
    chain_for_paced(hub, session, root, con_id, wait, &mut |_| true)
}

/// Wie [`chain_for`]; `turn` wartet nach dem Anspruch und der Bremse direkt
/// vor der eigenen Abfrage (etwa auf den Hintergrund-Takt) und gibt `false`
/// zum Abbruch zurück. Wer auf die Kette eines anderen wartet, braucht
/// keinen.
pub fn chain_for_paced(
    hub: &Hub,
    session: &mut Session,
    root: FutureRoot,
    con_id: i64,
    wait: &mut dyn FnMut(Duration) -> bool,
    turn: &mut dyn FnMut(&Session) -> bool,
) -> Result<Chain, ChainFailure> {
    match await_chain(hub, root, con_id, wait) {
        Awaited::Found(chain) => return Ok(chain),
        Awaited::Aborted => return Err(ChainFailure::Aborted),
        Awaited::Claimed => {}
    }
    let fetched =
        if wait(session.wait_before_resolve(&InstrumentSpec::Future(root))) && turn(session) {
            fetch_chain(session, root).map(|fresh| hub.store_chain(fresh))
        } else {
            Err(ChainFailure::Aborted)
        };
    hub.release_chain(root);
    let chain = fetched?;
    if chain.position(con_id).is_none() {
        return Err(ChainFailure::Chain(ChainError::Missing(con_id)));
    }
    Ok(chain)
}

/// Eine Seite Historie für [`load_older`].
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Kerzen aufsteigend, vor dem angefragten Ende.
    pub bars: Vec<Bar>,
    /// Beginn des abgefragten Zeitraums laut IB; `None`, wenn IB keinen
    /// meldet (keine Daten).
    pub from: Option<i64>,
}

/// Warum eine Seite fehlt.
#[derive(Debug, Clone)]
pub enum FetchError {
    /// IB hat für den abgelaufenen Kontrakt keine Historie mehr
    /// ([`EXPIRED_CONTRACT_CODE`]); dauerhaft.
    Expired,
    Ib(IbError),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Expired => write!(f, "abgelaufener Kontrakt ohne Historie"),
            FetchError::Ib(e) => e.fmt(f),
        }
    }
}

/// Antwort der TWS als Seite: „keine Daten“ ist eine leere Seite, 166 ein
/// dauerhaftes Ende, alles andere ein Fehler. Beginn der Seite ist der von
/// IB gemeldete, sonst `asked_from`, der Beginn der tatsächlich gestellten
/// Abfrage (nach einem Zeitablauf der kürzeren, Codex R2).
pub fn page_of(
    answer: Result<History, IbError>,
    asked_from: Option<i64>,
) -> Result<Page, FetchError> {
    match answer {
        Ok(h) => Ok(Page {
            from: if h.span.from != 0 || !h.series.bars().is_empty() {
                Some(h.span.from)
            } else {
                asked_from
            },
            bars: h.series.bars().to_vec(),
        }),
        Err(IbError::Tws { code, .. }) if code == EXPIRED_CONTRACT_CODE => Err(FetchError::Expired),
        Err(e) if e.class() == Some(ErrorClass::NoData) => Ok(Page {
            bars: Vec::new(),
            from: asked_from,
        }),
        Err(e) => Err(FetchError::Ib(e)),
    }
}

/// Beginn einer Abfrage über `duration` bis `end` nach ihrer Nennlänge
/// ([`nominal_seconds`]).
pub fn asked_from(end: i64, duration: IbDuration) -> Option<i64> {
    nominal_seconds(duration).map(|d| end - d)
}

/// Historie für [`load_older`] über eine Sitzung: volle Handelszeit
/// (Futures), festes Ende, nach einem Zeitablauf kürzer, wenn das wirklich
/// kürzer ist ([`Session::history_or_shorter`]). Abgelaufene Kontrakte
/// fragt [`Session::history`] mit `include_expired`, weil das Ende fest ist.
pub fn session_fetch(
    session: &mut Session,
    bar_size: BarSize,
) -> impl FnMut(&Instrument, i64, IbDuration) -> Result<Page, FetchError> + '_ {
    session_fetch_with(session, bar_size, false)
}

/// Wie [`session_fetch`], mit Wahl der Handelszeit (`use_rth`: nur
/// regulärer Handel, für Aktien und Indizes).
pub fn session_fetch_with(
    session: &mut Session,
    bar_size: BarSize,
    use_rth: bool,
) -> impl FnMut(&Instrument, i64, IbDuration) -> Result<Page, FetchError> + '_ {
    move |instrument, end, duration| {
        fetch_page(session, instrument, bar_size, use_rth, end, duration)
    }
}

/// Eine Seite Historie bis `end` über `duration` (nur lesend), wie
/// [`session_fetch_with`] sie fragt.
pub fn fetch_page(
    session: &mut Session,
    instrument: &Instrument,
    bar_size: BarSize,
    use_rth: bool,
    end: i64,
    duration: IbDuration,
) -> Result<Page, FetchError> {
    let at = time::OffsetDateTime::from_unix_timestamp(end)
        .map_err(|_| FetchError::Ib(IbError::Data(format!("Zeit {end} außerhalb des Bereichs"))))?;
    let request = HistoryRequest {
        instrument: instrument.clone(),
        bar_size,
        use_rth,
        duration,
        end: Some(at),
    };
    let (asked, answer) = session.history_or_shorter_asked(&request);
    page_of(answer, asked_from(end, asked))
}

/// Schritt des Nachladens ([`Chain::next_step`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Ältere Kerzen des Kontrakts `index` vor `end`, nur ab `from` (Beginn
    /// seines Abschnitts).
    Same {
        index: usize,
        end: i64,
        from: Option<i64>,
    },
    /// Die Grenze `cut` von `older` auf `newer` überqueren: Kerzen von
    /// `older` vor ihr, ab `from`, und der Versatz am Roll.
    Cross {
        older: usize,
        newer: usize,
        cut: i64,
        from: Option<i64>,
    },
    /// Es gibt keinen älteren Kontrakt im Block.
    End,
}

/// Versatz an einem Roll in einer Kerzengröße: Schluss des neuen minus
/// Schluss des alten in der letzten gemeinsamen Kerze vor der Grenze
/// ([`kw_core::continuous::roll_offset`]). Er hängt an den beiden
/// Kontrakten und an der Grenze, an der er gemessen wurde: Verschiebt ein
/// aufgefrischter Verfall den Roll, gilt er nicht mehr (Codex R3). So gilt
/// er auch nach dem nächsten Roll der App weiter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollOffset {
    /// conId des alten Kontrakts.
    pub from: i64,
    /// conId des neuen Kontrakts.
    pub to: i64,
    pub bar_size: BarSize,
    pub offset: f64,
    /// Zeit der verglichenen Kerze; `None`: Die Kontrakte haben vor der
    /// Grenze keine gemeinsame Kerze, die Historie endet hier. Das gilt nur
    /// im Speicher ([`Chain::stored`]).
    pub compared_at: Option<i64>,
    /// Grenze in `bar_size`, an der gemessen wurde; fehlt bei älteren
    /// Dateien, die damit nicht mehr gelten.
    #[serde(default)]
    pub cut: Option<i64>,
}

/// Wo gerechnete Versätze liegen: im Hub ([`HubOffsets`]), im Test eine
/// Liste.
pub trait Offsets {
    /// Versatz am Roll von `from` auf `to` in `bar_size`, gemessen an der
    /// Grenze `cut`.
    fn offset(&self, from: i64, to: i64, bar_size: BarSize, cut: i64) -> Option<RollOffset>;
    fn remember(&mut self, offset: RollOffset);
}

impl Offsets for Vec<RollOffset> {
    fn offset(&self, from: i64, to: i64, bar_size: BarSize, cut: i64) -> Option<RollOffset> {
        self.iter()
            .find(|o| o.from == from && o.to == to && o.bar_size == bar_size && o.cut == Some(cut))
            .cloned()
    }

    fn remember(&mut self, offset: RollOffset) {
        self.retain(|o| {
            !(o.from == offset.from && o.to == offset.to && o.bar_size == offset.bar_size)
        });
        self.push(offset);
    }
}

/// Versätze der Wurzel `root` im Hub, auch auf der Platte.
pub struct HubOffsets<'a> {
    pub hub: &'a Hub,
    pub root: FutureRoot,
}

impl Offsets for HubOffsets<'_> {
    fn offset(&self, from: i64, to: i64, bar_size: BarSize, cut: i64) -> Option<RollOffset> {
        self.hub.roll_offset(self.root, from, to, bar_size, cut)
    }

    fn remember(&mut self, offset: RollOffset) {
        self.hub.store_roll_offset(self.root, offset);
    }
}

/// Zeiträume vor der Grenze, in denen nacheinander die letzte gemeinsame
/// Kerze beider Kontrakte gesucht wird: erst die letzte Sitzung samt
/// Wochenende, dann weiter, falls dort kein gemeinsamer Handel war. Bei 1m
/// kürzer, weil lange Minutenabfragen IB-Grenzen treffen.
pub fn overlap_durations(bar_size: BarSize) -> Vec<IbDuration> {
    match bar_size {
        BarSize::M1 => vec![IbDuration::days(2), IbDuration::days(5)],
        BarSize::D1 => vec![IbDuration::days(10), IbDuration::months(2)],
        BarSize::W1 => vec![IbDuration::weeks(4), IbDuration::months(6)],
        _ => vec![IbDuration::days(2), IbDuration::days(10)],
    }
}

/// Historie eines Kontrakts bis vor `end` (Unix-Sekunden) über die Dauer.
pub type Fetch<'a> = dyn FnMut(&Instrument, i64, IbDuration) -> Result<Page, FetchError> + 'a;

/// Ergebnis von [`load_older`].
#[derive(Debug, Clone, PartialEq)]
pub enum Older {
    /// Zurückgerechnete Kerzen vor `before`, aufsteigend, und alle
    /// bekannten Rolls nach der ersten von ihnen, älteste zuerst; sie
    /// ersetzen die bisherige Liste.
    Bars {
        bars: Vec<Bar>,
        marks: Vec<RollMark>,
    },
    /// Kein älterer Kontrakt im Block, keine Daten von IB, kein messbarer
    /// Versatz, oder die Rückrechnung ergäbe Preise ≤ 0. `marks`: alle
    /// bekannten Rolls der Reihe wie bei [`Older::Bars`], am Ende ohne
    /// gemeinsame Kerze mit dessen Marke ohne Vergleich (Codex R3).
    End {
        marks: Vec<RollMark>,
    },
    Failed(String),
}

fn within(bars: &[Bar], from: Option<i64>, end: i64) -> Vec<Bar> {
    bars.iter()
        .copied()
        .filter(|b| b.time < end && from.is_none_or(|f| b.time >= f))
        .collect()
}

/// Ergebnis von [`page_back`].
enum Paged {
    /// Die jüngsten Kerzen im Abschnitt.
    Bars(Vec<Bar>),
    /// Bis zum Beginn des Abschnitts keine Kerzen.
    Covered,
    /// [`MAX_EMPTY_PAGES`] leere Seiten in Folge.
    Silent,
    Expired,
    Failed(String),
}

/// Jüngste Kerzen von `instrument` in `[from, end)`. Eine leere Seite
/// beweist nichts über die Zeit davor: Weitergeblättert wird ab ihrem
/// Beginn (laut IB, sonst nach der Dauer), bis Kerzen kommen, `from`
/// abgedeckt ist oder [`MAX_EMPTY_PAGES`] Seiten leer blieben.
fn page_back(
    fetch: &mut Fetch<'_>,
    instrument: &Instrument,
    end: i64,
    from: Option<i64>,
    duration: IbDuration,
) -> Paged {
    let step = nominal_seconds(duration).unwrap_or(86_400).max(1);
    let mut until = end;
    for _ in 0..MAX_EMPTY_PAGES {
        let page = match fetch(instrument, until, duration) {
            Ok(p) => p,
            Err(FetchError::Expired) => return Paged::Expired,
            Err(FetchError::Ib(e)) => return Paged::Failed(e.to_string()),
        };
        let own = within(&page.bars, from, until);
        if !own.is_empty() {
            return Paged::Bars(own);
        }
        let start = page
            .from
            .filter(|f| *f < until)
            .unwrap_or(until - step)
            .min(page.bars.first().map_or(i64::MAX, |b| b.time));
        if from.is_some_and(|f| start <= f) {
            return Paged::Covered;
        }
        until = start;
    }
    Paged::Silent
}

/// Warum ein Versatz fehlt.
enum Miss {
    /// Kein gemeinsamer Handel vor der Grenze oder keine Daten: Die
    /// Historie endet hier.
    Unavailable(String),
    Failed(String),
}

/// Warum [`older_bars`] keine Kerzen liefert.
enum Stop {
    End,
    Failed(String),
}

impl From<Miss> for Stop {
    fn from(m: Miss) -> Stop {
        match m {
            Miss::Unavailable(why) => {
                log::info!("Fortlaufend: Ende, {why}");
                Stop::End
            }
            Miss::Failed(e) => Stop::Failed(e),
        }
    }
}

/// Versatz am Roll in den Kontrakt `newer` (von `newer - 1`), aus dem
/// Speicher oder gemessen an der letzten gemeinsamen Kerze vor der Grenze,
/// gesucht über [`overlap_durations`]. Nur ein gemessener wird gemerkt.
fn offset_into(
    chain: &Chain,
    newer: usize,
    bar_size: BarSize,
    offsets: &mut dyn Offsets,
    fetch: &mut Fetch<'_>,
) -> Result<RollOffset, Miss> {
    let (old, new) = (&chain.links[newer - 1], &chain.links[newer]);
    let names = || {
        format!(
            "{} → {}",
            old.instrument.local_symbol, new.instrument.local_symbol
        )
    };
    let cut = chain
        .cut_at(newer, bar_size)
        .ok_or_else(|| Miss::Unavailable(format!("kein Roll {}", names())))?;
    let (from, to) = (old.instrument.con_id, new.instrument.con_id);
    if let Some(o) = offsets.offset(from, to, bar_size, cut) {
        return match o.compared_at {
            Some(_) => Ok(o),
            None => Err(Miss::Unavailable(format!(
                "kein gemeinsamer Handel vor dem Roll {} (gemerkt)",
                names()
            ))),
        };
    }
    let mut bars = |i: &Instrument, d: IbDuration| match fetch(i, cut, d) {
        Ok(p) => Ok(p.bars),
        Err(FetchError::Expired) => Err(Miss::Unavailable(format!(
            "keine Historie am Roll {}",
            names()
        ))),
        Err(FetchError::Ib(e)) => Err(Miss::Failed(e.to_string())),
    };
    for duration in overlap_durations(bar_size) {
        let a = bars(&old.instrument, duration)?;
        let b = bars(&new.instrument, duration)?;
        if let (Some(compared_at), offset) = roll_offset(&a, &b, cut) {
            let o = RollOffset {
                from,
                to,
                bar_size,
                offset,
                compared_at: Some(compared_at),
                cut: Some(cut),
            };
            offsets.remember(o.clone());
            return Ok(o);
        }
    }
    // Beide antworteten, aber ohne gemeinsame Kerze: kein Versatz, die
    // Historie endet hier. Gemerkt (nur im Speicher), damit die Marke
    // ohne Vergleich zeigt, warum (Codex R3).
    offsets.remember(RollOffset {
        from,
        to,
        bar_size,
        offset: 0.0,
        compared_at: None,
        cut: Some(cut),
    });
    Err(Miss::Unavailable(format!(
        "kein gemeinsamer Handel vor dem Roll {}",
        names()
    )))
}

/// Verschiebung des Kontrakts `index`, wenn `front` der aktuelle ist:
/// Summe der Versätze aller Rolls danach, vom jüngsten her gezählt wie in
/// [`roll_marks`], damit jede Rechnung dieselbe Zahl ergibt.
fn shift_of(
    chain: &Chain,
    front: usize,
    index: usize,
    bar_size: BarSize,
    offsets: &mut dyn Offsets,
    fetch: &mut Fetch<'_>,
) -> Result<f64, Miss> {
    let mut shift = 0.0;
    for newer in (index + 1..=front).rev() {
        shift = add_decimal(
            shift,
            offset_into(chain, newer, bar_size, offsets, fetch)?.offset,
        );
    }
    Ok(shift)
}

const DAY_SECONDS: i64 = 86_400;

/// Die erste Tageskerze eines Kontrakts in `[lo, hi)` ([`first_bar`]),
/// gefragt mit einer Seite über den ganzen Zeitraum, nicht über `now`
/// hinaus. Meldet IB einen späteren Beginn als gefragt (eine kürzere
/// Abfrage nach einem Zeitablauf), ist das kein Ergebnis.
pub fn first_daily_bar(
    instrument: &Instrument,
    (lo, hi): (i64, i64),
    now: i64,
    fetch: &mut Fetch<'_>,
) -> Result<Option<Bar>, FetchError> {
    let end = hi.min(now);
    if end <= lo.saturating_sub(DAY_SECONDS) {
        return Ok(None);
    }
    let days = (end - lo) / DAY_SECONDS + 2;
    let duration = match i32::try_from(days) {
        Ok(d) if d <= 365 => IbDuration::days(d),
        _ => IbDuration::years(i32::try_from(days / 365 + 1).unwrap_or(i32::MAX)),
    };
    let page = fetch(instrument, end, duration)?;
    // Erst die Abdeckung: Eine kürzere Antwort (nach einem Zeitablauf)
    // kennt die ersten Tage nicht, ihre erste Kerze wäre zu spät.
    if page.from.is_some_and(|from| from > lo) {
        return Err(FetchError::Ib(IbError::Data(
            "Antwort beginnt später als gefragt".into(),
        )));
    }
    Ok(first_bar(&page.bars, (lo, hi)).copied())
}

/// Ergebnis von [`year_open`] für ein Jahr.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum YearFound {
    /// Zeit der ersten Tageskerze und ihre Eröffnung im Preisraum von
    /// `front`.
    Open { time: i64, open: f64 },
    /// Dauerhaft keine: keine Tageskerze im Jahr, keine Historie mehr, die
    /// Kette reicht nicht bis zum Jahresbeginn oder der umgerechnete Wert
    /// wäre nicht positiv.
    Missing,
}

/// Jahreseröffnung im Preisraum des Kontrakts `front`, wie im fortlaufenden
/// Tageschart: die erste Tageskerze in `year` (`[Beginn, Beginn des
/// nächsten)`) aus dem Kontrakt, dessen Abschnitt sie enthält (Grenzen wie
/// beim Nachladen, [`Chain::window_start`] und [`Chain::cut_at`] in `1D`),
/// verschoben um die Versätze aller Rolls bis `front` ([`shift_of`],
/// gemessen oder aus `offsets`). Beginnt der Abschnitt des ältesten
/// Kontrakts im Block nach dem Jahresbeginn, reicht die Kette nicht so
/// weit. Wie [`kw_core::continuous::shift_bars`] gilt nur eine Kerze, die
/// umgerechnet gültig bleibt.
///
/// Die Tagesgrenze des Rolls in `front` muss vor `now` liegen, sonst wäre
/// der Versatz zu früh gemessen und gemerkt: dann `Err` (später erneut).
pub fn year_open(
    chain: &Chain,
    front: usize,
    year: (i64, i64),
    now: i64,
    offsets: &mut dyn Offsets,
    fetch: &mut Fetch<'_>,
) -> Result<YearFound, String> {
    let bar_size = BarSize::D1;
    if chain.links.get(front).is_none() {
        return Err(format!("Stelle {front} fehlt in der Kette"));
    }
    if chain.cut_at(front, bar_size).is_some_and(|cut| cut > now) {
        return Err("Roll noch nicht über die Tagesgrenze".into());
    }
    let block = (0..=front)
        .rev()
        .find(|&i| chain.links[i].roll_in.is_none())
        .unwrap_or(0);
    let block_start = chain.window_start(block, bar_size).unwrap_or(i64::MIN);
    if year.0 < block_start {
        return Ok(YearFound::Missing);
    }
    for i in block..=front {
        let start = match i == block {
            true => block_start,
            false => chain.cut_at(i, bar_size).unwrap_or(i64::MIN),
        };
        let end = match i == front {
            true => i64::MAX,
            false => chain.cut_at(i + 1, bar_size).unwrap_or(i64::MAX),
        };
        let (lo, hi) = (year.0.max(start), year.1.min(end));
        if lo >= hi {
            continue;
        }
        let instrument = &chain.links[i].instrument;
        let bar = match first_daily_bar(instrument, (lo, hi), now, fetch) {
            Ok(Some(bar)) => bar,
            Ok(None) => continue,
            Err(FetchError::Expired) => return Ok(YearFound::Missing),
            Err(e) => return Err(e.to_string()),
        };
        let shift = match shift_of(chain, front, i, bar_size, offsets, fetch) {
            Ok(shift) => shift,
            Err(Miss::Unavailable(_)) => return Ok(YearFound::Missing),
            Err(Miss::Failed(e)) => return Err(e),
        };
        let (shifted, cut) = kw_core::continuous::shift_bars(&[bar], shift);
        return Ok(match (shifted.first(), cut) {
            (Some(b), 0) => YearFound::Open {
                time: b.time,
                open: b.open,
            },
            _ => YearFound::Missing,
        });
    }
    Ok(YearFound::Missing)
}

/// Lädt die zurückgerechneten Kerzen vor `before` (Zeit der ersten Kerze
/// der fortlaufenden Reihe), wenn `front` der aktuelle Kontrakt ist:
/// - Liegt `before` nach der Grenze des Kontrakts, in dessen Abschnitt es
///   fällt, kommen erst seine älteren Kerzen bis zur Grenze, verschoben wie
///   der ganze Abschnitt; leere Seiten werden übersprungen ([`page_back`]).
/// - Sonst wird die Grenze überquert: Kerzen des Vormonats bis vor sie
///   (volle Länge, [`default_duration`]), verschoben um den Versatz am Roll
///   und alle späteren.
/// - Fehlt der Versatz eines späteren Rolls (etwa nach Verlust der
///   Kettendatei), wird er gemessen.
///
/// Die Marken der Antwort sind alle bekannten Rolls nach ihrer ersten
/// Kerze, älteste zuerst, auch neu gemessene späterer Rolls; sie ersetzen
/// die bisherige Liste (Codex R2).
pub fn load_older(
    chain: &Chain,
    front: usize,
    bar_size: BarSize,
    before: i64,
    offsets: &mut dyn Offsets,
    fetch: &mut Fetch<'_>,
) -> Older {
    let mut noted = Noted {
        inner: offsets,
        seen: Vec::new(),
    };
    let bars = match older_bars(chain, front, bar_size, before, &mut noted, fetch) {
        Ok(bars) if !bars.is_empty() => bars,
        Ok(_) | Err(Stop::End) => {
            return Older::End {
                marks: roll_marks(chain, front, bar_size, &noted),
            };
        }
        Err(Stop::Failed(e)) => return Older::Failed(e),
    };
    let first = bars[0].time;
    let marks = roll_marks(chain, front, bar_size, &noted)
        .into_iter()
        .filter(|m| m.time > first)
        .collect();
    Older::Bars { bars, marks }
}

/// Versätze aus einem Speicher samt der in diesem Aufruf gemessenen: Die
/// Marken gelten auch, wenn der Speicher sie nicht hält.
struct Noted<'a> {
    inner: &'a mut dyn Offsets,
    seen: Vec<RollOffset>,
}

impl Offsets for Noted<'_> {
    fn offset(&self, from: i64, to: i64, bar_size: BarSize, cut: i64) -> Option<RollOffset> {
        self.seen
            .offset(from, to, bar_size, cut)
            .or_else(|| self.inner.offset(from, to, bar_size, cut))
    }

    fn remember(&mut self, offset: RollOffset) {
        self.seen.remember(offset.clone());
        self.inner.remember(offset);
    }
}

/// Kerzen für [`load_older`]; `Err` mit dem Ende oder Fehler.
fn older_bars(
    chain: &Chain,
    front: usize,
    bar_size: BarSize,
    before: i64,
    offsets: &mut dyn Offsets,
    fetch: &mut Fetch<'_>,
) -> Result<Vec<Bar>, Stop> {
    let step = match chain.next_step(front, before, bar_size) {
        Step::Same { index, end, from } => {
            let instrument = &chain.links[index].instrument;
            match page_back(fetch, instrument, end, from, default_duration(bar_size)) {
                Paged::Bars(own) => {
                    let shift = shift_of(chain, front, index, bar_size, offsets, fetch)?;
                    return Ok(shift_bars(&own, shift).0);
                }
                // Der Abschnitt ist bis zu seiner Grenze geladen.
                Paged::Covered => chain.cross_into(index, bar_size),
                Paged::Silent | Paged::Expired => return Err(Stop::End),
                Paged::Failed(e) => return Err(Stop::Failed(e)),
            }
        }
        other => other,
    };
    let Step::Cross {
        older, cut, from, ..
    } = step
    else {
        return Err(Stop::End);
    };
    let old = match page_back(
        fetch,
        &chain.links[older].instrument,
        cut,
        from,
        default_duration(bar_size),
    ) {
        Paged::Bars(b) => b,
        Paged::Covered | Paged::Silent | Paged::Expired => return Err(Stop::End),
        Paged::Failed(e) => return Err(Stop::Failed(e)),
    };
    // Alle Rolls ab `newer` bis zum aktuellen; so auch der überquerte.
    let shift = shift_of(chain, front, older, bar_size, offsets, fetch)?;
    Ok(shift_bars(&old, shift).0)
}

/// Marken aller Rolls vor dem aktuellen Kontrakt `front`, deren Versatz
/// bekannt ist, vom jüngsten zurück bis zum ersten ohne oder bis zum Anfang
/// des Blocks; älteste zuerst. Zeit ist die Grenze in `bar_size`. Ein Roll
/// ohne gemeinsame Kerze beendet die Historie: Seine Marke hat keinen
/// Vergleich und keinen Versatz, ältere folgen nicht (Codex R3).
pub fn roll_marks(
    chain: &Chain,
    front: usize,
    bar_size: BarSize,
    offsets: &dyn Offsets,
) -> Vec<RollMark> {
    let mut marks = Vec::new();
    let mut shift = 0.0;
    for newer in (1..=front.min(chain.len().saturating_sub(1))).rev() {
        let (old, new) = (&chain.links[newer - 1], &chain.links[newer]);
        let Some(time) = chain.cut_at(newer, bar_size) else {
            break;
        };
        let Some(o) = offsets.offset(old.instrument.con_id, new.instrument.con_id, bar_size, time)
        else {
            break;
        };
        let matched = o.compared_at.is_some();
        if matched {
            shift = add_decimal(shift, o.offset);
        }
        marks.push(RollMark {
            time,
            from: chain.tag(newer - 1),
            to: chain.tag(newer),
            offset: if matched { o.offset } else { 0.0 },
            compared_at: o.compared_at,
            shift,
        });
        if !matched {
            break;
        }
    }
    marks.reverse();
    marks
}

/// Ob ein Update in die fortlaufende Reihe mit Grenze `cut` gehört: Kerzen
/// davor gehören zum Vormonat ([`Chain::bar_cut`]).
pub fn admits(cut: Option<i64>, bar: &Bar) -> bool {
    cut.is_none_or(|c| bar.time >= c)
}

/// Kerzen eines Snapshots des aktuellen Kontrakts ab seiner Grenze `cut`
/// ([`Chain::bar_cut`]): Davor gehört die Reihe dem Vormonat. Der Zeitraum
/// beginnt frühestens an der Grenze.
pub fn from_cut(bars: &[Bar], span: Span, cut: i64) -> (Vec<Bar>, Span) {
    let start = bars.partition_point(|b| b.time < cut);
    let from = span.from.max(cut).min(span.to);
    (bars[start..].to_vec(), Span { from, to: span.to })
}

/// Teilt den Cache einer fortlaufenden Reihe an der Grenze `cut` des
/// aktuellen Kontrakts: der zurückgerechnete Teil davor und der Teil des
/// aktuellen Kontrakts, den der Stream fortführt (mit Grenze der bestätigten
/// Kerzen und Abfragezeit); dieser `None`, wenn leer.
pub fn split_at_cut(cached: &CachedSeries, cut: i64) -> (Vec<Bar>, Option<CachedSeries>) {
    let at = cached.bars().partition_point(|b| b.time < cut);
    let (older, own) = cached.bars().split_at(at);
    let own = if own.is_empty() {
        None
    } else {
        CachedSeries::new(cached.bar_size(), own.to_vec(), cached.verified())
            .ok()
            .map(|c| c.with_saved_at(cached.saved_at()))
    };
    (older.to_vec(), own)
}

/// Ob der zurückgerechnete Teil aus dem Cache vor die Antwort des Streams
/// passt: nach einer Abfrage ab dem Cache immer (`merged`, der Cache war
/// lückenlos), nach einer vollen nur, wenn sie bis zur Grenze `cut`
/// zurückreicht (`asked_from`, Anfang des Zeitraums laut IB). Sonst bliebe
/// eine Lücke; der Teil fällt weg wie ältere Kerzen einer rohen Reihe, und
/// das Nachladen holt ihn neu.
pub fn joins(merged: bool, asked_from: i64, cut: i64) -> bool {
    merged || asked_from <= cut
}

/// Setzt den zurückgerechneten Teil `older` aus dem Cache vor die Antwort
/// des Streams `series` mit Zeitraum `span` (nur, wenn er anschließt,
/// [`joins`]). Hat die Antwort ab der Grenze keine Kerzen des aktuellen
/// Kontrakts, wird die Reihe aus `older` gebildet, bestätigt bis zum Ende
/// von `span`; eine leere Reihe überschriebe sonst die Historie im Cache
/// (Codex R2). Ergebnis: Zahl der übernommenen Kerzen; keine davon zu
/// übernehmen ist ein Fehler.
pub fn put_older(
    series: &mut LiveSeries,
    span: &mut Span,
    older: Vec<Bar>,
) -> Result<usize, String> {
    let wanted = older.len();
    let Some(from) = older.first().map(|b| b.time) else {
        return Ok(0);
    };
    let taken = if series.bars().is_empty() {
        let to = span.to.max(from);
        series
            .snapshot(series.session(), Span { from, to }, older)
            .map_err(|e| e.to_string())?;
        series.bars().len()
    } else {
        series.prepend(older).map_err(|e| e.to_string())?
    };
    if taken == 0 {
        return Err(format!("keine von {wanted} Kerzen passte vor die Reihe"));
    }
    if let Some(first) = series.bars().first() {
        span.from = span.from.min(first.time);
    }
    Ok(taken)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ib::Endpoint;
    use jiff::Timestamp;
    use jiff::civil::{Date, Time, date};
    use kw_core::Series;

    const DAY: i64 = 86_400;

    fn at(s: &str) -> i64 {
        s.parse::<Timestamp>().unwrap().as_second()
    }

    fn chicago() -> TimeZone {
        TimeZone::get("America/Chicago").unwrap()
    }

    fn midnight(d: Date) -> i64 {
        chicago()
            .to_timestamp(d.to_datetime(Time::midnight()))
            .unwrap()
            .as_second()
    }

    pub(crate) fn es(local: &str, month: &str, last: Date, con_id: i64) -> Candidate {
        Candidate {
            con_id,
            sec_type: "FUT".into(),
            symbol: "ES".into(),
            local_symbol: local.into(),
            exchange: "CME".into(),
            primary_exchange: String::new(),
            currency: "USD".into(),
            trading_class: "ES".into(),
            multiplier: "50".into(),
            contract_month: month.into(),
            last_trade_date: Some(last),
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn vx(local: &str, month: &str, last: Date, con_id: i64) -> Candidate {
        Candidate {
            symbol: "VIX".into(),
            exchange: "CFE".into(),
            trading_class: "VX".into(),
            multiplier: "1000".into(),
            min_tick: 0.05,
            ..es(local, month, last, con_id)
        }
    }

    /// Erfundene Antwort der Kontraktsuche: sechs Quartale, durcheinander,
    /// dazu ein Micro und derselbe Kontrakt doppelt.
    fn es_candidates() -> Vec<Candidate> {
        vec![
            es("ESH7", "202703", date(2027, 3, 19), 16),
            es("ESZ5", "202512", date(2025, 12, 19), 11),
            es("ESU6", "202609", date(2026, 9, 18), 14),
            es("ESH6", "202603", date(2026, 3, 20), 12),
            es("ESZ6", "202612", date(2026, 12, 18), 15),
            es("ESM6", "202606", date(2026, 6, 19), 13),
            es("ESM6", "202606", date(2026, 6, 19), 13),
            Candidate {
                trading_class: "MES".into(),
                multiplier: "5".into(),
                ..es("MESZ6", "202612", date(2026, 12, 18), 99)
            },
        ]
    }

    pub(crate) fn es_chain() -> Chain {
        Chain::from_candidates(FutureRoot::Es, &es_candidates()).unwrap()
    }

    fn hub() -> Hub {
        Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        })
    }

    #[test]
    fn the_chain_is_sorted_by_end_with_rolls_from_the_rule() {
        let chain = es_chain();
        let names: Vec<&str> = chain
            .links()
            .iter()
            .map(|l| l.instrument.local_symbol.as_str())
            .collect();
        assert_eq!(names, ["ESZ5", "ESH6", "ESM6", "ESU6", "ESZ6", "ESH7"]);
        assert_eq!(chain.links()[0].roll_in, None);
        // Auf ESH6: 8 Kalendertage vor dem Ende von ESZ5 (19.12.2025 09:30
        // New York), Beginn der Donnerstagssitzung: Mittwoch 10.12. 17:00
        // Chicago.
        assert_eq!(chain.roll_start(12), Some(at("2025-12-10T23:00:00Z")));
        assert_eq!(chain.roll_start(15), Some(at("2026-09-09T22:00:00Z")));
        assert_eq!(chain.links()[1].end, at("2026-03-20T13:30:00Z"));
        assert_eq!(chain.roll_start(99), None, "Micro fehlt");
        // Grenzen je Kerzengröße: Stunde am Roll, Tag Donnerstag, Woche
        // Montag der Rollwoche.
        assert_eq!(chain.bar_cut(15, BarSize::H1), chain.roll_start(15));
        assert_eq!(
            chain.bar_cut(15, BarSize::D1),
            Some(midnight(date(2026, 9, 10)))
        );
        assert_eq!(
            chain.bar_cut(15, BarSize::W1),
            Some(midnight(date(2026, 9, 7)))
        );
        assert_eq!(chain.bar_cut(11, BarSize::H1), None, "ältester");
        // Zeitzone wie beim Auflösen, ohne Handelszeiten.
        assert_eq!(chain.links()[0].instrument.time_zone, "America/Chicago");
        // Der aktuelle Kontrakt der App ist in der Kette.
        let now = at("2026-12-08T15:00:00Z");
        let chosen = crate::select::select_future(
            FutureRoot::Es,
            &es_candidates(),
            None,
            Timestamp::from_second(now).unwrap(),
        )
        .unwrap();
        assert_eq!(chain.position(chosen.con_id), Some(4));
        assert_eq!(chain.tag(4).name, "ESZ6");
    }

    #[test]
    fn between_roll_and_expiry_the_continuous_chart_shows_the_next_contract() {
        // Codex R3: Die App wählt ESZ6 bis zu dessen Verfall (18.12.2026);
        // gerollt wird am Mittwoch 9.12. 17:00 Chicago. Ab dann zeigt der
        // fortlaufende Chart ESH7, live wie beim Nachladen.
        let chain = es_chain();
        let z6 = chain.position(15).unwrap();
        let roll = chain.roll_start(16).unwrap();
        assert_eq!(roll, at("2026-12-09T23:00:00Z"));
        for size in [BarSize::M1, BarSize::H1, BarSize::H4, BarSize::D1] {
            assert_eq!(chain.continuous_front(z6, roll - 1, size), z6, "{size:?}");
            assert_eq!(chain.continuous_front(z6, roll, size), z6 + 1, "{size:?}");
        }
        // Wochenkerzen: Die Rollwoche (Montag 7.12.) gehört ESH7; gewechselt
        // wird vor der Sitzung am Sonntag 6.12.
        let sunday = midnight(date(2026, 12, 6));
        assert_eq!(chain.switch_at(z6 + 1, BarSize::W1), Some(sunday));
        assert_eq!(chain.continuous_front(z6, sunday - 1, BarSize::W1), z6);
        assert_eq!(chain.continuous_front(z6, sunday, BarSize::W1), z6 + 1);
        // Kein Kontrakt danach: bleibt.
        assert_eq!(
            chain.continuous_front(5, at("2027-06-01T00:00:00Z"), BarSize::H1),
            5
        );
        // Ältere Wahl (etwa ein gemerkter Kontrakt): mehrere Rolls weiter.
        assert_eq!(chain.continuous_front(2, roll, BarSize::H1), 5);
        assert_eq!(chain.switch_at(0, BarSize::H1), None, "Anfang des Blocks");
    }

    #[test]
    fn the_stream_of_a_contract_ends_at_the_cut_of_the_next_roll() {
        // Codex R3: Kerzen ab der Grenze des nächsten Rolls gehören dem
        // nächsten Kontrakt; der Stream des alten führt sie nicht.
        let chain = es_chain();
        let z6 = chain.position(15).unwrap();
        let section = chain.section(z6, BarSize::H1);
        let (from, until) = (
            chain.bar_cut(15, BarSize::H1),
            chain.bar_cut(16, BarSize::H1),
        );
        assert_eq!(section, Section { from, until });
        let (from, until) = (from.unwrap(), until.unwrap());
        let hour = |t: i64| Bar {
            time: t,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 1.0,
        };
        let bars: Vec<Bar> = [from - 3600, from, until - 3600, until, until + 3600]
            .into_iter()
            .map(hour)
            .collect();
        let admitted: Vec<bool> = bars.iter().map(|b| section.admits(b)).collect();
        assert_eq!(admitted, [false, true, true, false, false]);
        let span = Span {
            from: from - 7200,
            to: until + 7200,
        };
        let (kept, kept_span) = section.keep(&bars, span);
        assert_eq!(kept, bars[1..3]);
        assert_eq!(kept_span.from, from);
        // Aus dem Cache: der Teil davor, der eigene bis vor die Grenze.
        let cached = CachedSeries::new(BarSize::H1, bars.clone(), until + 3600)
            .unwrap()
            .with_saved_at(Some(9));
        let (older, own) = section.split(&cached);
        assert_eq!(older, bars[..1]);
        let own = own.unwrap();
        assert_eq!(own.bars(), &bars[1..3]);
        assert_eq!((own.verified(), own.saved_at()), (until - 1, Some(9)));
        // Der letzte Kontrakt hat kein Ende.
        assert_eq!(chain.section(5, BarSize::H1).until, None);
    }

    #[test]
    fn a_contract_after_a_gap_starts_its_series_where_loading_back_stops() {
        // Codex R3: ESZ6 beginnt nach einer Lücke einen Block. Ohne Grenze
        // brächte ein langer Snapshot seine ganze rohe Historie; das
        // Nachladen hält am Beginn seines Abschnitts. Beide gleich.
        let chain = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESH6", "202603", date(2026, 3, 20), 12),
                es("ESZ6", "202612", date(2026, 12, 18), 15),
                es("ESH7", "202703", date(2027, 3, 19), 16),
            ],
        )
        .unwrap();
        let z6 = chain.position(15).unwrap();
        assert_eq!(chain.roll_start(15), None, "beginnt einen Block");
        let section = chain.section(z6, BarSize::D1);
        let start = section.from.unwrap();
        assert_eq!(Some(start), chain.window_start(z6, BarSize::D1));
        assert_eq!(chain.next_step(z6, start, BarSize::D1), Step::End);
        let days: Vec<Bar> = (0..400)
            .map(|d| day_bar(start - 200 * DAY + d * DAY, 50.0))
            .collect();
        let span = Span {
            from: days[0].time,
            to: days[399].time + DAY,
        };
        let (kept, kept_span) = section.keep(&days, span);
        assert_eq!(kept[0].time, start);
        assert_eq!(kept_span.from, start);
        assert!(kept.iter().all(|b| b.time < section.until.unwrap()));
    }

    #[test]
    fn an_offset_belongs_to_the_cut_it_was_measured_at() {
        // Codex R3: Verschiebt ein aufgefrischter Verfall den Roll zwischen
        // denselben Kontrakten, gilt die alte Messung nicht mehr.
        let chain = es_chain();
        let cut = chain.bar_cut(15, BarSize::H1).unwrap();
        let measured = RollOffset {
            from: 14,
            to: 15,
            bar_size: BarSize::H1,
            offset: 3.0,
            compared_at: Some(cut - 3600),
            cut: Some(cut),
        };
        assert!(chain.fits(&measured));
        let offsets = vec![measured.clone()];
        assert!(offsets.offset(14, 15, BarSize::H1, cut).is_some());
        assert!(offsets.offset(14, 15, BarSize::H1, cut + 86_400).is_none());
        // ESU6 endet einen Tag später: anderer Roll, andere Grenze.
        let moved = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESU6", "202609", date(2026, 9, 19), 14),
                es("ESZ6", "202612", date(2026, 12, 18), 15),
            ],
        )
        .unwrap();
        assert_ne!(moved.bar_cut(15, BarSize::H1), Some(cut));
        assert!(!moved.fits(&measured));
        assert!(roll_marks(&moved, 1, BarSize::H1, &offsets).is_empty());
        // Ältere Datei ohne Grenze: gilt nicht.
        assert!(!chain.fits(&RollOffset {
            cut: None,
            ..measured.clone()
        }));
        // Nicht Nachbarn in der Kette: gilt nicht.
        assert!(!chain.fits(&RollOffset {
            from: 13,
            ..measured
        }));
    }

    #[test]
    fn the_basis_tag_changes_with_every_contract_or_roll_of_the_block() {
        let chain = es_chain();
        let z6 = chain.position(15).unwrap();
        let tag = chain.basis_tag(z6);
        assert_eq!(tag.split(',').count(), 5, "ESZ5 bis ESZ6");
        assert!(tag.starts_with("11:-,12:"));
        // Ohne ESZ5 beginnt der Block mit ESH6: andere Grundlage.
        let shorter = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESH6", "202603", date(2026, 3, 20), 12),
                es("ESM6", "202606", date(2026, 6, 19), 13),
                es("ESU6", "202609", date(2026, 9, 18), 14),
                es("ESZ6", "202612", date(2026, 12, 18), 15),
            ],
        )
        .unwrap();
        assert_ne!(shorter.basis_tag(3), tag);
        // Ein späterer Kontrakt ändert sie nicht.
        let merged = shorter.merged(&chain).unwrap();
        assert_eq!(merged.basis_tag(merged.position(15).unwrap()), tag);
    }

    #[test]
    fn a_merged_chain_keeps_contracts_ib_no_longer_reports() {
        let old = es_chain();
        // IB meldet abgelaufene Kontrakte nur eine Weile; neu ist ESM7.
        let fresh = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESZ6", "202612", date(2026, 12, 18), 15),
                es("ESH7", "202703", date(2027, 3, 19), 16),
                es("ESM7", "202706", date(2027, 6, 18), 17),
            ],
        )
        .unwrap();
        let merged = old.merged(&fresh).unwrap();
        assert_eq!(merged.len(), 7);
        assert_eq!(merged.position(11), Some(0));
        assert_eq!(merged.position(17), Some(6));
        assert!(merged.links()[1..].iter().all(|l| l.roll_in.is_some()));
        // Über die Platte und zurück; nur gemessene Versätze, die an der
        // heutigen Grenze gemessen sind (Codex R3).
        let cut = merged.bar_cut(15, BarSize::H1);
        let measured = RollOffset {
            from: 14,
            to: 15,
            bar_size: BarSize::H1,
            offset: 12.5,
            compared_at: Some(1),
            cut,
        };
        let offsets = vec![
            measured.clone(),
            RollOffset {
                to: 16,
                ..measured.clone()
            },
            RollOffset {
                from: 15,
                to: 16,
                compared_at: None,
                cut: merged.bar_cut(16, BarSize::H1),
                ..measured.clone()
            },
            RollOffset {
                cut: cut.map(|c| c - 3600),
                bar_size: BarSize::M5,
                ..measured.clone()
            },
        ];
        let stored = merged.stored(&offsets, 7);
        assert_eq!(stored.root, "ES");
        assert_eq!(stored.id, Some(7));
        assert_eq!(stored.offsets.len(), 3, "ohne Vergleich nur im Speicher");
        assert_eq!(Chain::from_stored(&stored), Some((merged, vec![measured])));
    }

    #[test]
    fn a_gap_in_the_contract_cycle_starts_a_new_block() {
        // Gemerkt bis ESH6; nach langer Pause meldet IB erst ab ESZ6. M6 und
        // U6 fehlen: ESZ6 darf nicht von ESH6 rollen.
        let stored = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESZ5", "202512", date(2025, 12, 19), 11),
                es("ESH6", "202603", date(2026, 3, 20), 12),
            ],
        )
        .unwrap();
        let fresh = Chain::from_candidates(
            FutureRoot::Es,
            &[
                es("ESZ6", "202612", date(2026, 12, 18), 15),
                es("ESH7", "202703", date(2027, 3, 19), 16),
            ],
        )
        .unwrap();
        let chain = stored.merged(&fresh).unwrap();
        assert_eq!(chain.len(), 4);
        let rolls: Vec<bool> = chain.links().iter().map(|l| l.roll_in.is_some()).collect();
        assert_eq!(rolls, [false, true, false, true]);
        // Nachladen von ESH7 aus: über den Roll auf ESH7 zurück bis zum
        // geschätzten Anfang von ESZ6, dann Ende statt ESH6.
        let front = 3;
        let cut = chain.cut_at(3, BarSize::D1).unwrap();
        assert!(matches!(
            chain.next_step(front, cut, BarSize::D1),
            Step::Cross {
                older: 2,
                newer: 3,
                ..
            }
        ));
        let start_z6 = chain.window_start(2, BarSize::D1).unwrap();
        assert_eq!(
            chain.next_step(front, start_z6, BarSize::D1),
            Step::End,
            "Anfang des Blocks"
        );
        assert_eq!(chain.cross_into(2, BarSize::D1), Step::End);
        assert_eq!(
            roll_marks(
                &chain,
                3,
                BarSize::D1,
                &vec![
                    RollOffset {
                        from: 15,
                        to: 16,
                        bar_size: BarSize::D1,
                        offset: 1.0,
                        compared_at: Some(0),
                        cut: Some(cut),
                    },
                    RollOffset {
                        from: 12,
                        to: 15,
                        bar_size: BarSize::D1,
                        offset: 1.0,
                        compared_at: Some(0),
                        cut: Some(cut),
                    },
                ]
            )
            .len(),
            1,
            "keine Marke über die Lücke"
        );
        // VX rollt jeden Monat; ein fehlender Monat trennt.
        let vx_chain = Chain::from_candidates(
            FutureRoot::Vx,
            &[
                vx("VXX6", "202611", date(2026, 11, 18), 1),
                vx("VXZ6", "202612", date(2026, 12, 16), 2),
                vx("VXG7", "202702", date(2027, 2, 17), 3),
            ],
        )
        .unwrap();
        let rolls: Vec<bool> = vx_chain
            .links()
            .iter()
            .map(|l| l.roll_in.is_some())
            .collect();
        assert_eq!(rolls, [false, true, false]);
    }

    /// Live 2026-12-09: Die TWS meldet abgelaufene Kontrakte ohne
    /// Zeitzone. Sie gehören trotzdem in die Kette, mit der Zeitzone der
    /// laufenden; ohne einige Angabe der übrigen fehlen sie wie bisher.
    #[test]
    fn expired_contracts_without_a_time_zone_take_the_roots() {
        let mut answer = es_candidates();
        for c in &mut answer {
            if c.last_trade_date < Some(date(2026, 12, 1)) {
                c.time_zone = String::new();
            }
        }
        let chain = Chain::from_candidates(FutureRoot::Es, &answer).unwrap();
        let names: Vec<&str> = chain
            .links()
            .iter()
            .map(|l| l.instrument.local_symbol.as_str())
            .collect();
        assert_eq!(names, ["ESZ5", "ESH6", "ESM6", "ESU6", "ESZ6", "ESH7"]);
        assert!(
            chain
                .links()
                .iter()
                .all(|l| l.instrument.time_zone == "America/Chicago"),
            "{:?}",
            chain
                .links()
                .iter()
                .map(|l| &l.instrument.time_zone)
                .collect::<Vec<_>>()
        );
        assert_eq!(chain, es_chain());

        // Widersprechen sich die übrigen, bleibt ein Kontrakt ohne Angabe
        // draußen; ein unbekannter Name ebenso.
        let mut split = answer.clone();
        for c in &mut split {
            if c.local_symbol == "ESH7" {
                c.time_zone = "US/Eastern".into();
            }
        }
        let chain = Chain::from_candidates(FutureRoot::Es, &split).unwrap();
        let names: Vec<&str> = chain
            .links()
            .iter()
            .map(|l| l.instrument.local_symbol.as_str())
            .collect();
        assert_eq!(names, ["ESZ6", "ESH7"]);
        let mut unknown = es_candidates();
        for c in &mut unknown {
            if c.local_symbol == "ESZ5" {
                c.time_zone = "Mars/Olympus".into();
            }
        }
        let chain = Chain::from_candidates(FutureRoot::Es, &unknown).unwrap();
        assert!(
            chain
                .links()
                .iter()
                .all(|l| l.instrument.local_symbol != "ESZ5")
        );

        // Keiner mit Angabe: keine Kette.
        let mut none = es_candidates();
        for c in &mut none {
            c.time_zone = String::new();
        }
        assert_eq!(
            Chain::from_candidates(FutureRoot::Es, &none),
            Err(ChainError::Empty { received: 8 })
        );
    }

    #[test]
    fn a_chain_needs_contracts_and_distinct_ends() {
        assert_eq!(
            Chain::from_candidates(FutureRoot::Nq, &es_candidates()),
            Err(ChainError::Empty { received: 8 })
        );
        let mut twins = es_candidates();
        twins.push(es("ESZ6X", "202612", date(2026, 12, 18), 77));
        assert!(matches!(
            Chain::from_candidates(FutureRoot::Es, &twins),
            Err(ChainError::SameEnd(..))
        ));
        // Ohne letzten Handelstag kein Platz in der Kette.
        let mut undated = es_candidates();
        for c in &mut undated {
            c.last_trade_date = None;
        }
        assert_eq!(
            Chain::from_candidates(FutureRoot::Es, &undated),
            Err(ChainError::Empty { received: 8 })
        );
    }

    #[test]
    fn steps_walk_back_through_sections_and_rolls() {
        let chain = es_chain();
        let front = 4;
        let h = BarSize::H1;
        let cut_z6 = chain.cut_at(4, h).unwrap();
        let cut_u6 = chain.cut_at(3, h).unwrap();
        // Im Abschnitt des aktuellen Kontrakts: erst seine älteren Kerzen.
        let before = cut_z6 + 20 * DAY;
        assert_eq!(
            chain.next_step(front, before, h),
            Step::Same {
                index: 4,
                end: before,
                from: Some(cut_z6)
            }
        );
        // An der Grenze: Vormonat bis vor sie.
        assert_eq!(
            chain.next_step(front, cut_z6, h),
            Step::Cross {
                older: 3,
                newer: 4,
                cut: cut_z6,
                from: Some(cut_u6)
            }
        );
        // Mitten in einem älteren Abschnitt.
        assert_eq!(
            chain.next_step(front, cut_u6 + 3600, h),
            Step::Same {
                index: 3,
                end: cut_u6 + 3600,
                from: Some(cut_u6)
            }
        );
        // Der älteste gilt so lang wie der Abstand zum nächsten Ende; davor
        // ist Schluss.
        let cut_h6 = chain.cut_at(1, h).unwrap();
        let oldest_from = cut_h6 - (chain.links()[1].end - chain.links()[0].end);
        assert_eq!(
            chain.next_step(front, cut_h6, h),
            Step::Cross {
                older: 0,
                newer: 1,
                cut: cut_h6,
                from: Some(oldest_from)
            }
        );
        assert_eq!(chain.next_step(front, oldest_from, h), Step::End);
        assert_eq!(chain.next_step(front, oldest_from - DAY, h), Step::End);
        assert_eq!(chain.cross_into(0, h), Step::End);
        // Spätere Kontrakte als der aktuelle zählen nicht.
        let late = chain.cut_at(5, h).unwrap() + DAY;
        assert_eq!(
            chain.next_step(front, late, h),
            Step::Same {
                index: 4,
                end: late,
                from: Some(cut_z6)
            }
        );
        assert_eq!(chain.next_step(9, cut_z6, h), Step::End);
        // Eine Kette aus einem Kontrakt: nur er, ohne Grenze.
        let single = Chain::from_candidates(
            FutureRoot::Es,
            &[es("ESZ6", "202612", date(2026, 12, 18), 15)],
        )
        .unwrap();
        assert_eq!(
            single.next_step(0, 1000, h),
            Step::Same {
                index: 0,
                end: 1000,
                from: None
            }
        );
    }

    /// Erfundene Historie: Kerzen um Mitternacht Chicago, je Tag oder je
    /// Montag; der Kontrakt an Stelle k liegt 20·k über einem gemeinsamen
    /// Verlauf, der je Tag um 1 steigt. Zurückgerechnet muss jede Kerze auf
    /// dem Verlauf plus 20·(Stelle des aktuellen) liegen. Eine Abfrage
    /// liefert die Kerzen in `[Ende − Dauer, Ende)` und diesen Beginn.
    struct World {
        chain: Chain,
        weekly: bool,
        /// Für diese conIds hat IB nichts („keine Daten“).
        empty: Vec<i64>,
        /// Für diese conIds meldet IB 166.
        expired: Vec<i64>,
        /// Für diese conId scheitert die Abfrage.
        failing: Option<i64>,
        /// Keine Kerzen dieses Kontrakts in `[von, bis)`.
        holes: Vec<(i64, i64, i64)>,
        calls: Vec<(i64, i64, String)>,
        now: i64,
    }

    const T0: i64 = 1_735_711_200; // 1.1.2025 00:00 Chicago (CST)

    fn price(k: usize, t: i64) -> f64 {
        5000.0 + ((t - T0) / DAY) as f64 + 20.0 * k as f64
    }

    fn day_bar(t: i64, close: f64) -> Bar {
        Bar {
            time: t,
            open: close,
            high: close + 2.0,
            low: close - 2.0,
            close,
            volume: 7.0,
        }
    }

    impl World {
        fn new(now: i64) -> World {
            World {
                chain: es_chain(),
                weekly: false,
                empty: Vec::new(),
                expired: Vec::new(),
                failing: None,
                holes: Vec::new(),
                calls: Vec::new(),
                now,
            }
        }

        fn times(&self) -> Vec<i64> {
            let mut d = date(2025, 1, 1);
            let mut out = Vec::new();
            loop {
                let t = midnight(d);
                if t > self.now {
                    return out;
                }
                if !self.weekly || d.weekday() == jiff::civil::Weekday::Monday {
                    out.push(t);
                }
                d = d.tomorrow().unwrap();
            }
        }

        /// Alle Kerzen eines Kontrakts: ab gut einem Jahr vor seinem Ende
        /// bis zu seinem Ende oder jetzt.
        fn bars(&self, k: usize) -> Vec<Bar> {
            let link = &self.chain.links()[k];
            let id = link.instrument.con_id;
            self.times()
                .into_iter()
                .filter(|&t| t >= link.end - 400 * DAY && t <= link.end)
                .filter(|&t| {
                    !self
                        .holes
                        .iter()
                        .any(|&(c, a, b)| c == id && (a..b).contains(&t))
                })
                .map(|t| day_bar(t, price(k, t)))
                .collect()
        }

        fn fetch(&mut self, i: &Instrument, end: i64, d: IbDuration) -> Result<Page, FetchError> {
            self.calls.push((i.con_id, end, d.to_string()));
            if self.failing == Some(i.con_id) {
                return Err(FetchError::Ib(IbError::Timeout("Historie")));
            }
            if self.expired.contains(&i.con_id) {
                return Err(FetchError::Expired);
            }
            if self.empty.contains(&i.con_id) {
                return Ok(Page {
                    bars: Vec::new(),
                    from: None,
                });
            }
            let start = end - nominal_seconds(d).unwrap();
            let k = self.chain.position(i.con_id).unwrap();
            Ok(Page {
                bars: self
                    .bars(k)
                    .into_iter()
                    .filter(|b| b.time >= start && b.time < end)
                    .collect(),
                from: Some(start),
            })
        }
    }

    /// Lädt wie die App: Start ab der Grenze des aktuellen Kontrakts, dann
    /// so lange älter, bis Schluss ist.
    fn assemble(
        world: &mut World,
        bar_size: BarSize,
        offsets: &mut Vec<RollOffset>,
    ) -> (Vec<Bar>, Vec<RollMark>, Older) {
        let front = 4;
        let chain = world.chain.clone();
        let cut = chain.bar_cut(15, bar_size).unwrap();
        let span = Span {
            from: cut - 30 * DAY,
            to: world.now,
        };
        let (mut series, span) = from_cut(&world.bars(front), span, cut);
        assert_eq!(span.from, cut);
        let mut marks: Vec<RollMark> = Vec::new();
        for _ in 0..40 {
            let before = series[0].time;
            let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
            match load_older(&chain, front, bar_size, before, offsets, &mut f) {
                Older::Bars { bars, marks: m } => {
                    assert!(bars.iter().all(|b| b.time < before));
                    series.splice(0..0, bars);
                    // Die Marken der Antwort ersetzen die bisherigen.
                    marks = m;
                }
                other => return (series, marks, other),
            }
        }
        panic!("Nachladen endet nicht");
    }

    #[test]
    fn the_year_opens_like_the_continuous_daily_chart() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let now = world.now;
        let mut offsets: Vec<RollOffset> = Vec::new();
        let year = |y: i16| (midnight(date(y, 1, 1)), midnight(date(y + 1, 1, 1)));
        let jan = |y: i16| year(y).0;
        let open = |k: usize, t: i64| YearFound::Open {
            time: t,
            open: price(k, t),
        };
        // 2026: am 1. Januar ist ESH6 vorn (Stelle 1); verschoben um die
        // drei Rolls bis ESZ6 liegt die Eröffnung auf dessen Verlauf.
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = year_open(&chain, 4, year(2026), now, &mut offsets, &mut f).unwrap();
        assert_eq!(got, open(4, jan(2026)));
        assert_eq!(price(1, jan(2026)) + 60.0, price(4, jan(2026)));
        // Gefragt wird der Abschnitt von ESH6 im Jahr, bis zu seinem Roll.
        assert_eq!(world.calls[0].0, chain.links()[1].instrument.con_id);
        assert_eq!(world.calls[0].1, chain.cut_at(2, BarSize::D1).unwrap());
        assert_eq!(offsets.len(), 3);
        // Für einen früheren Kontrakt als `front` gilt dessen Preisraum.
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = year_open(&chain, 2, year(2026), now, &mut offsets, &mut f).unwrap();
        assert_eq!(got, open(2, jan(2026)));
        // 2025 begann vor dem Abschnitt des ältesten Kontrakts (ESZ5 erst
        // ab Herbst): Die Kette reicht nicht, ohne Abfrage.
        world.calls.clear();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = year_open(&chain, 4, year(2025), now, &mut offsets, &mut f).unwrap();
        assert_eq!(got, YearFound::Missing);
        assert!(world.calls.is_empty());
    }

    #[test]
    fn a_shorter_answer_gives_no_first_bar_of_the_year() {
        let lo = midnight(date(2026, 1, 1));
        let hi = midnight(date(2027, 1, 1));
        let now = at("2026-12-08T15:00:00Z");
        let march = midnight(date(2026, 3, 2));
        let bar = Bar {
            time: march,
            open: 101.0,
            high: 102.0,
            low: 100.0,
            close: 101.5,
            volume: 0.0,
        };
        let instrument = es_chain().links()[4].instrument.clone();
        // Nach einem Zeitablauf kürzer gefragt: ab Mitte Februar.
        let mut short = |_: &Instrument, _: i64, _: IbDuration| -> Result<Page, FetchError> {
            Ok(Page {
                bars: vec![bar],
                from: Some(midnight(date(2026, 2, 15))),
            })
        };
        assert!(first_daily_bar(&instrument, (lo, hi), now, &mut short).is_err());
        // Voll gefragt: Der Börsengang im März ist die erste Kerze.
        let mut full = |_: &Instrument, end: i64, d: IbDuration| -> Result<Page, FetchError> {
            assert_eq!(end, now);
            Ok(Page {
                bars: vec![bar],
                from: asked_from(end, d),
            })
        };
        assert_eq!(
            first_daily_bar(&instrument, (lo, hi), now, &mut full).unwrap(),
            Some(bar)
        );
    }

    #[test]
    fn a_year_open_needs_bars_history_a_past_roll_and_a_positive_price() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let now = world.now;
        let mut offsets: Vec<RollOffset> = Vec::new();
        let y27 = (midnight(date(2027, 1, 1)), midnight(date(2028, 1, 1)));
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert_eq!(
            year_open(&chain, 4, y27, now, &mut offsets, &mut f),
            Ok(YearFound::Missing)
        );
        assert!(world.calls.is_empty(), "nichts nach jetzt gefragt");
        // Ein Kontrakt, dessen Roll noch kommt, misst keinen Versatz.
        let y26 = (midnight(date(2026, 1, 1)), y27.0);
        let early = at("2026-08-01T15:00:00Z");
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert!(year_open(&chain, 4, y26, early, &mut offsets, &mut f).is_err());
        assert!(world.calls.is_empty() && offsets.is_empty());
        // Ohne Historie des Kontrakts am Jahresbeginn: dauerhaft keine.
        world.expired.push(chain.links()[1].instrument.con_id);
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert_eq!(
            year_open(&chain, 4, y26, now, &mut offsets, &mut f),
            Ok(YearFound::Missing)
        );
        // Ein Zeitablauf ist kein Ergebnis.
        world.expired.clear();
        world.failing = Some(chain.links()[1].instrument.con_id);
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert!(year_open(&chain, 4, y26, now, &mut offsets, &mut f).is_err());
        // Ein Versatz, der die Kerze unter null schiebt, gilt nicht.
        world.failing = None;
        let cut = chain.cut_at(2, BarSize::D1).unwrap();
        let mut low = vec![RollOffset {
            from: chain.links()[1].instrument.con_id,
            to: chain.links()[2].instrument.con_id,
            bar_size: BarSize::D1,
            offset: -1.0e6,
            compared_at: Some(cut - DAY),
            cut: Some(cut),
        }];
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert_eq!(
            year_open(&chain, 2, y26, now, &mut low, &mut f),
            Ok(YearFound::Missing)
        );
    }

    #[test]
    fn loading_back_crosses_every_roll_without_a_jump() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let mut offsets = Vec::new();
        let (series, marks, end) = assemble(&mut world, BarSize::D1, &mut offsets);
        assert_eq!(
            end,
            Older::End {
                marks: marks.clone()
            },
            "am Ende alle bekannten Rolls"
        );
        assert!(
            Series::new(BarSize::D1, series.clone()).is_ok(),
            "streng steigend"
        );
        // Jede Kerze auf dem Verlauf des aktuellen Kontrakts (Stelle 4).
        for b in &series {
            assert_eq!(b.close, price(4, b.time), "bei {}", b.time);
            assert_eq!(b.volume, 7.0);
        }
        // Kein Tag fehlt.
        let days = world.times();
        let first = days.iter().position(|&t| t == series[0].time).unwrap();
        assert_eq!(
            series.iter().map(|b| b.time).collect::<Vec<_>>(),
            days[first..]
        );
        // Vier Rolls, je Versatz 20, Verschiebung vom jüngsten her.
        let names: Vec<(String, String)> = marks
            .iter()
            .map(|m| (m.from.name.clone(), m.to.name.clone()))
            .collect();
        assert_eq!(
            names,
            [
                ("ESZ5", "ESH6"),
                ("ESH6", "ESM6"),
                ("ESM6", "ESU6"),
                ("ESU6", "ESZ6")
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        assert!(marks.iter().all(|m| m.offset == 20.0 && m.matched()));
        let shifts: Vec<f64> = marks.iter().map(|m| m.shift).collect();
        assert_eq!(shifts, [80.0, 60.0, 40.0, 20.0]);
        // Grenze Donnerstag; verglichen wird der Mittwoch davor.
        let cut = world.chain.bar_cut(15, BarSize::D1).unwrap();
        assert_eq!(marks[3].time, cut);
        assert_eq!(marks[3].compared_at, Some(midnight(date(2026, 9, 9))));
        // Die Reihe beginnt mit dem geschätzten Abschnitt des ältesten.
        let start = world.chain.window_start(0, BarSize::D1).unwrap();
        assert!(series[0].time >= start && series[0].time < start + DAY);
        // Dieselben Marken aus den gemerkten Versätzen.
        assert_eq!(roll_marks(&world.chain, 4, BarSize::D1, &offsets), marks);
        assert_eq!(offsets.len(), 4);
    }

    #[test]
    fn weekly_bars_give_the_roll_week_to_the_new_contract() {
        // Codex R1: Eine Wochenkerze trägt den Montag. Die Woche, in die der
        // Roll am Mittwoch fällt, gehört ganz dem neuen Kontrakt; der alte
        // endet mit der Woche davor. Keine Woche fehlt.
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        world.weekly = true;
        let mut offsets = Vec::new();
        let (series, marks, end) = assemble(&mut world, BarSize::W1, &mut offsets);
        assert!(matches!(end, Older::End { .. }), "{end:?}");
        let weeks = world.times();
        let first = weeks.iter().position(|&t| t == series[0].time).unwrap();
        assert_eq!(
            series.iter().map(|b| b.time).collect::<Vec<_>>(),
            weeks[first..]
        );
        assert!(series.iter().all(|b| b.close == price(4, b.time)));
        assert_eq!(marks.len(), 4);
        let cut = world.chain.bar_cut(15, BarSize::W1).unwrap();
        assert_eq!(cut, midnight(date(2026, 9, 7)), "Montag der Rollwoche");
        assert_eq!(marks[3].time, cut);
        assert_eq!(marks[3].compared_at, Some(midnight(date(2026, 8, 31))));
        // Der alte wurde nur bis zum Montag der Rollwoche gefragt.
        assert!(world.calls.iter().any(|c| c.0 == 14 && c.1 == cut));
        assert!(!world.calls.iter().any(|c| c.0 == 14 && c.1 > cut));
        // VX kurz nach dem Mittwochsverfall: Die laufende Woche begann vor
        // dem Roll am Montag und gehört trotzdem dem neuen; Snapshot und
        // Update nehmen sie gleich.
        let vx_chain = Chain::from_candidates(
            FutureRoot::Vx,
            &[
                vx("VXZ6", "202612", date(2026, 12, 16), 1),
                vx("VXF7", "202701", date(2027, 1, 20), 2),
            ],
        )
        .unwrap();
        let cut = vx_chain.bar_cut(2, BarSize::W1).unwrap();
        let week = day_bar(midnight(date(2026, 12, 14)), 20.0);
        assert_eq!(cut, week.time);
        assert!(admits(Some(cut), &week));
        let (kept, _) = from_cut(
            &[week],
            Span {
                from: week.time - 7 * DAY,
                to: week.time + DAY,
            },
            cut,
        );
        assert_eq!(kept, [week]);
    }

    #[test]
    fn requests_follow_the_plan_across_a_roll() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let cut = chain.bar_cut(15, BarSize::D1).unwrap();
        // Erste Kerze des aktuellen Kontrakts: Donnerstag der Grenze.
        let before = cut;
        let mut offsets = Vec::new();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::D1, before, &mut offsets, &mut f);
        let Older::Bars { bars, marks } = got else {
            panic!("{got:?}")
        };
        assert_eq!(marks.len(), 1);
        assert!(bars.iter().all(|b| b.time < cut));
        assert_eq!(
            world.calls,
            [
                // Vormonat bis zur Grenze, dann der Vergleich beider.
                (14, cut, "5 Y".to_owned()),
                (14, cut, "10 D".to_owned()),
                (15, cut, "10 D".to_owned()),
            ]
        );
        // Mit gemerktem Versatz kein Vergleich mehr.
        world.calls.clear();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        load_older(&chain, 4, BarSize::D1, cut, &mut offsets, &mut f);
        assert_eq!(world.calls, [(14, cut, "5 Y".to_owned())]);
        // Liegt `before` nach der Grenze, erst die eigenen älteren Kerzen.
        world.calls.clear();
        let later = cut + 3 * DAY;
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::D1, later, &mut offsets, &mut f);
        let Older::Bars { bars, marks } = got else {
            panic!("{got:?}")
        };
        assert!(marks.is_empty());
        assert_eq!(bars.first().unwrap().time, cut);
        assert_eq!(world.calls, [(15, later, "5 Y".to_owned())]);
    }

    #[test]
    fn an_empty_page_does_not_skip_the_rest_of_a_section() {
        // Codex R1: 1m-Seiten über zwei Tage. Vor `before` liegt eine Woche
        // ohne Handel, der Roll aber Wochen früher: weiterblättern, nicht
        // zum Vormonat springen.
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let cut = chain.bar_cut(15, BarSize::M1).unwrap();
        let before = midnight(date(2026, 11, 2));
        world.holes = vec![(15, before - 7 * DAY, before)];
        let mut offsets = Vec::new();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::M1, before, &mut offsets, &mut f);
        let Older::Bars { bars, marks } = got else {
            panic!("{got:?}")
        };
        assert!(marks.is_empty(), "kein Roll überquert");
        assert!(
            bars.iter()
                .all(|b| b.time >= cut && b.time < before - 7 * DAY)
        );
        assert!(bars.iter().all(|b| b.close == price(4, b.time)));
        let ends: Vec<i64> = world.calls.iter().map(|c| c.1).collect();
        assert_eq!(
            ends,
            [before, before - 2 * DAY, before - 4 * DAY, before - 6 * DAY]
        );
        assert!(world.calls.iter().all(|c| c.0 == 15 && c.2 == "2 D"));
        // Reicht die Lücke bis zur Grenze, geht es über den Roll.
        world.calls.clear();
        let near = cut + 5 * DAY;
        world.holes = vec![(15, cut, near)];
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::M1, near, &mut offsets, &mut f);
        let Older::Bars { marks, .. } = got else {
            panic!("{got:?}")
        };
        assert_eq!(marks.len(), 1);
        // Bleiben zu viele Seiten in Folge leer, gilt der Anfang als
        // erreicht.
        world.calls.clear();
        let before = midnight(date(2026, 12, 7));
        world.holes = vec![(15, before - 30 * DAY, before)];
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        // Am Ende alle bekannten Rolls, hier der eben überquerte.
        let got = load_older(&chain, 4, BarSize::M1, before, &mut offsets, &mut f);
        assert!(
            matches!(&got, Older::End { marks } if marks.len() == 1),
            "{got:?}"
        );
        assert_eq!(world.calls.len(), MAX_EMPTY_PAGES);
    }

    #[test]
    fn a_missing_overlap_widens_the_search_and_is_never_stored_as_zero() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let cut = chain.bar_cut(15, BarSize::D1).unwrap();
        // ESZ6 hat in den zwölf Tagen vor der Grenze nicht gehandelt.
        world.holes = vec![(15, cut - 12 * DAY, cut)];
        let mut offsets = Vec::new();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::D1, cut, &mut offsets, &mut f);
        let Older::Bars { bars, marks } = got else {
            panic!("{got:?}")
        };
        assert!(bars.iter().all(|b| b.close == price(4, b.time)));
        assert_eq!(marks[0].compared_at, Some(cut - 13 * DAY));
        assert_eq!(
            world.calls[1..],
            [
                (14, cut, "10 D".to_owned()),
                (15, cut, "10 D".to_owned()),
                (14, cut, "2 M".to_owned()),
                (15, cut, "2 M".to_owned()),
            ]
        );
        assert_eq!(
            offsets.offset(14, 15, BarSize::D1, cut).unwrap().offset,
            20.0
        );
        // Ganz ohne gemeinsamen Handel: Ende am Roll, ohne erfundenen
        // Versatz und ohne verschobene Kerzen, aber mit der Marke ohne
        // Vergleich (Codex R3). Gemerkt nur als „nicht vergleichbar“.
        world.holes = vec![(15, cut - 200 * DAY, cut)];
        let mut none = Vec::new();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let got = load_older(&chain, 4, BarSize::D1, cut, &mut none, &mut f);
        let Older::End { marks } = got else {
            panic!("{got:?}")
        };
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].time, cut);
        assert_eq!((marks[0].from.con_id, marks[0].to.con_id), (14, 15));
        assert_eq!(marks[0].compared_at, None);
        assert_eq!((marks[0].offset, marks[0].shift), (0.0, 0.0));
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].compared_at, None);
        assert!(
            chain.stored(&none, 1).offsets.is_empty(),
            "nie auf die Platte"
        );
        // Ein zweiter Anlauf fragt IB nicht noch einmal.
        let asked = world.calls.len();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        let again = load_older(&chain, 4, BarSize::D1, cut, &mut none, &mut f);
        assert_eq!(again, Older::End { marks });
        assert_eq!(world.calls.len(), asked + 1, "nur die Seite des Vormonats");
    }

    #[test]
    fn a_missing_later_offset_is_computed_from_both_contracts() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        let chain = world.chain.clone();
        let d = BarSize::D1;
        let (cm6, cu6, cz6) = (
            chain.bar_cut(13, d).unwrap(),
            chain.bar_cut(14, d).unwrap(),
            chain.bar_cut(15, d).unwrap(),
        );
        // Die Reihe aus dem Cache reicht schon in den Abschnitt von ESM6;
        // der Versatz U6→Z6 ist gemerkt, M6→U6 nicht (etwa nach Verlust der
        // Kettendatei).
        let mut offsets = vec![RollOffset {
            from: 14,
            to: 15,
            bar_size: d,
            offset: 20.0,
            compared_at: Some(1),
            cut: Some(cz6),
        }];
        let before = cm6 + 30 * DAY;
        let mut f = |i: &Instrument, end: i64, dur: IbDuration| world.fetch(i, end, dur);
        let got = load_older(&chain, 4, d, before, &mut offsets, &mut f);
        let Older::Bars { bars, marks } = got else {
            panic!("{got:?}")
        };
        // Die Marken nennen auch den neu gemessenen Roll M6→U6; die Liste
        // ersetzt die beim Start gemeldete (Codex R2).
        let named: Vec<_> = marks
            .iter()
            .map(|m| (m.from.con_id, m.to.con_id, m.time, m.offset, m.shift))
            .collect();
        assert_eq!(
            named,
            [(13, 14, cu6, 20.0, 40.0), (14, 15, cz6, 20.0, 20.0)]
        );
        assert!(bars.iter().all(|b| b.time >= cm6 && b.time < before));
        assert!(bars.iter().all(|b| b.close == price(4, b.time)));
        assert!(world.calls.iter().all(|c| c.1 != cz6));
        assert_eq!(
            world.calls,
            [
                (13, before, "5 Y".to_owned()),
                (13, cu6, "10 D".to_owned()),
                (14, cu6, "10 D".to_owned())
            ]
        );
        assert_eq!(offsets.offset(13, 14, d, cu6).unwrap().offset, 20.0);
        // Hält der Speicher nichts (Kette fehlt im Hub), gelten die in
        // diesem Aufruf gemessenen Versätze trotzdem für die Marken.
        struct Forgetful;
        impl Offsets for Forgetful {
            fn offset(&self, _: i64, _: i64, _: BarSize, _: i64) -> Option<RollOffset> {
                None
            }
            fn remember(&mut self, _: RollOffset) {}
        }
        let mut f = |i: &Instrument, end: i64, dur: IbDuration| world.fetch(i, end, dur);
        let Older::Bars { marks, .. } = load_older(&chain, 4, d, before, &mut Forgetful, &mut f)
        else {
            panic!()
        };
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].shift, 40.0);
    }

    #[test]
    fn without_data_from_ib_loading_ends_cleanly() {
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        // Für ESH6 und älter hat IB nichts mehr.
        world.empty = vec![11, 12];
        let mut offsets = Vec::new();
        let (series, marks, end) = assemble(&mut world, BarSize::D1, &mut offsets);
        assert!(matches!(end, Older::End { .. }), "{end:?}");
        assert_eq!(marks.len(), 2, "M6→U6 und U6→Z6");
        assert_eq!(
            series[0].time,
            world.chain.bar_cut(13, BarSize::D1).unwrap()
        );
        // 166 für ESM6 ist ein dauerhaftes Ende, kein Fehler.
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        world.expired = vec![13];
        let mut offsets = Vec::new();
        let (series, marks, end) = assemble(&mut world, BarSize::D1, &mut offsets);
        assert!(matches!(end, Older::End { .. }), "{end:?}");
        assert_eq!(marks.len(), 1);
        assert_eq!(
            series[0].time,
            world.chain.bar_cut(14, BarSize::D1).unwrap()
        );
        // Eine gescheiterte Abfrage ist kein Ende: Das Fenster fragt später.
        let mut world = World::new(at("2026-12-08T15:00:00Z"));
        world.failing = Some(14);
        let chain = world.chain.clone();
        let cut = chain.bar_cut(15, BarSize::D1).unwrap();
        let mut f = |i: &Instrument, end: i64, d: IbDuration| world.fetch(i, end, d);
        assert!(matches!(
            load_older(
                &chain,
                4,
                BarSize::D1,
                cut,
                &mut Vec::<RollOffset>::new(),
                &mut f
            ),
            Older::Failed(_)
        ));
    }

    #[test]
    fn answers_of_the_tws_become_pages() {
        let bars = vec![day_bar(T0, 10.0), day_bar(T0 + DAY, 11.0)];
        let history = History {
            series: Series::new(BarSize::D1, bars.clone()).unwrap(),
            span: Span {
                from: T0 - DAY,
                to: T0 + 2 * DAY,
            },
            rejected: 0,
        };
        assert_eq!(
            page_of(Ok(history), Some(T0 - 9 * DAY)).unwrap(),
            Page {
                bars,
                from: Some(T0 - DAY)
            }
        );
        let tws = |code, class| IbError::Tws {
            code,
            message: "erfunden".into(),
            class,
        };
        assert!(matches!(
            page_of(Err(tws(EXPIRED_CONTRACT_CODE, ErrorClass::Other)), None),
            Err(FetchError::Expired)
        ));
        // Keine Daten nach einer Wiederholung mit 4 D statt 10 D: Die Seite
        // beginnt 4 D vor dem Ende, nicht 10 D (Codex R2).
        let end = T0 + 20 * DAY;
        let asked = asked_from(end, IbDuration::days(4));
        assert_eq!(asked, Some(end - 4 * DAY));
        assert_eq!(
            page_of(Err(tws(162, ErrorClass::NoData)), asked).unwrap(),
            Page {
                bars: Vec::new(),
                from: Some(end - 4 * DAY)
            }
        );
        let silent = History {
            series: Series::new(BarSize::D1, Vec::new()).unwrap(),
            span: Span { from: 0, to: 0 },
            rejected: 0,
        };
        assert_eq!(page_of(Ok(silent), asked).unwrap().from, asked);
        assert!(matches!(
            page_of(Err(IbError::Timeout("Historie")), asked),
            Err(FetchError::Ib(IbError::Timeout(_)))
        ));
        assert!(matches!(
            page_of(Err(tws(162, ErrorClass::Pacing)), asked),
            Err(FetchError::Ib(_))
        ));
        // Das Blättern folgt diesem Beginn: Nach der leeren 4-D-Seite geht
        // es ab ihr weiter, keine sechs Tage werden übersprungen.
        let chain = es_chain();
        let instrument = chain.links()[4].instrument.clone();
        let mut ends = Vec::new();
        let mut f = |_: &Instrument, end: i64, _: IbDuration| {
            ends.push(end);
            let from = asked_from(end, IbDuration::days(4));
            if ends.len() == 1 {
                return page_of(Err(tws(162, ErrorClass::NoData)), from);
            }
            Ok(Page {
                bars: vec![day_bar(end - DAY, 1.0)],
                from,
            })
        };
        let got = page_back(&mut f, &instrument, end, None, IbDuration::days(10));
        assert!(matches!(got, Paged::Bars(ref b) if b.len() == 1));
        assert_eq!(ends, [end, end - 4 * DAY]);
    }

    #[test]
    fn marks_stop_at_the_first_unknown_offset() {
        let chain = es_chain();
        let o = |from, to, offset| RollOffset {
            from,
            to,
            bar_size: BarSize::H1,
            offset,
            compared_at: Some(0),
            cut: chain.bar_cut(to, BarSize::H1),
        };
        let offsets = vec![
            o(14, 15, 2.5),
            o(12, 13, 4.0),
            o(13, 14, -1.0),
            o(11, 12, 9.0),
        ];
        let marks = roll_marks(&chain, 4, BarSize::H1, &offsets);
        let shifts: Vec<f64> = marks.iter().map(|m| m.shift).collect();
        assert_eq!(shifts, [14.5, 5.5, 1.5, 2.5]);
        assert_eq!(marks[3].time, chain.bar_cut(15, BarSize::H1).unwrap());
        // Andere Kerzengröße: nichts bekannt.
        assert!(roll_marks(&chain, 4, BarSize::D1, &offsets).is_empty());
        // Fehlt M6→U6, enden die Marken davor.
        let gap = vec![o(14, 15, 2.5), o(12, 13, 4.0)];
        assert_eq!(roll_marks(&chain, 4, BarSize::H1, &gap).len(), 1);
        assert_eq!(roll_marks(&chain, 0, BarSize::H1, &offsets), []);
    }

    #[test]
    fn the_stream_keeps_only_the_current_contract_from_its_cut() {
        let cut = 1_000 * DAY;
        let bars: Vec<Bar> = (990..1010).map(|d| day_bar(d * DAY, 100.0)).collect();
        let (kept, span) = from_cut(
            &bars,
            Span {
                from: 980 * DAY,
                to: 1010 * DAY,
            },
            cut,
        );
        assert_eq!(kept.len(), 10);
        assert_eq!(kept[0].time, cut);
        assert_eq!(span.from, cut);
        // Ein Zeitraum ganz nach der Grenze bleibt.
        let (_, span) = from_cut(
            &bars,
            Span {
                from: 1005 * DAY,
                to: 1010 * DAY,
            },
            cut,
        );
        assert_eq!(span.from, 1005 * DAY);
        // Updates nach derselben Regel.
        assert!(admits(Some(cut), &bars[10]));
        assert!(!admits(Some(cut), &bars[9]));
        assert!(admits(None, &bars[0]));
        // Cache: davor der zurückgerechnete Teil, ab der Grenze der Stream.
        let cached = CachedSeries::new(BarSize::D1, bars.clone(), 1005 * DAY)
            .unwrap()
            .with_saved_at(Some(7));
        let (older, own) = split_at_cut(&cached, cut);
        assert_eq!(older, bars[..10]);
        let own = own.unwrap();
        assert_eq!(own.bars(), &bars[10..]);
        assert_eq!((own.verified(), own.saved_at()), (1005 * DAY, Some(7)));
        let (older, own) = split_at_cut(&cached, 2_000 * DAY);
        assert_eq!((older.len(), own), (20, None));
        // Der Teil davor passt nach einer Abfrage ab Cache, nach einer vollen
        // nur, wenn sie bis zur Grenze reicht.
        assert!(joins(true, cut + DAY, cut));
        assert!(joins(false, cut, cut));
        assert!(!joins(false, cut + 1, cut));
        // Der Teil davor kommt vor die Antwort.
        let now = 1010 * DAY;
        let answer = |bars: &[Bar]| {
            let mut series = LiveSeries::new(BarSize::D1);
            series
                .snapshot(1, Span { from: cut, to: now }, bars.to_vec())
                .unwrap();
            (series, Span { from: cut, to: now })
        };
        let (mut series, mut span) = answer(&bars[10..]);
        assert_eq!(
            put_older(&mut series, &mut span, bars[..10].to_vec()),
            Ok(10)
        );
        assert_eq!(series.bars(), &bars[..]);
        assert_eq!(
            span,
            Span {
                from: 990 * DAY,
                to: now
            }
        );
        // Eine Antwort ohne Kerzen ab der Grenze: die Reihe aus dem Teil
        // davor, nicht leer (Codex R2).
        let (mut series, mut span) = answer(&[]);
        assert_eq!(
            put_older(&mut series, &mut span, bars[..10].to_vec()),
            Ok(10)
        );
        assert_eq!(series.bars(), &bars[..10]);
        assert_eq!(
            span,
            Span {
                from: 990 * DAY,
                to: now
            }
        );
        assert!(series.holes().is_empty());
        // Nichts davor: nichts zu tun. Passt nichts davor, ist das kein
        // Erfolg.
        let (mut series, mut span) = answer(&bars[10..]);
        assert_eq!(put_older(&mut series, &mut span, Vec::new()), Ok(0));
        assert!(put_older(&mut series, &mut span, bars[15..].to_vec()).is_err());
        assert_eq!(series.bars(), &bars[10..]);
    }

    #[test]
    fn only_one_caller_asks_for_a_chain() {
        let hub = hub();
        let chain = es_chain();
        let mut never = |_: Duration| -> bool { panic!("kein Warten") };
        // Niemand fragt: Dieser Aufrufer fragt.
        assert_eq!(
            await_chain(&hub, FutureRoot::Es, 15, &mut never),
            Awaited::Claimed
        );
        // Ein zweiter wartet, bis die Kette da ist.
        let mut waits = 0;
        let mut wait = |_: Duration| {
            waits += 1;
            if waits == 2 {
                hub.store_chain(chain.clone());
            }
            true
        };
        assert_eq!(
            await_chain(&hub, FutureRoot::Es, 15, &mut wait),
            Awaited::Found(chain.clone())
        );
        assert_eq!(waits, 2);
        // Ein neuer Kontrakt fehlt der Kette: Der erste fragt noch, also
        // warten; ein Abbruch endet das Warten.
        assert_eq!(
            await_chain(&hub, FutureRoot::Es, 17, &mut |_| false),
            Awaited::Aborted
        );
        hub.release_chain(FutureRoot::Es);
        assert_eq!(
            await_chain(&hub, FutureRoot::Es, 17, &mut never),
            Awaited::Claimed
        );
        // Die Auflösung liefert die Kette gleich mit.
        let other = Hub::new(Endpoint {
            host: "127.0.0.1".into(),
            port: 9,
            client_id: 81,
        });
        assert_eq!(
            adopt_candidates(&other, FutureRoot::Es, &es_candidates()),
            Some(chain.clone())
        );
        assert_eq!(other.chain(FutureRoot::Es), Some(chain));
        assert_eq!(
            adopt_candidates(&other, FutureRoot::Nq, &es_candidates()),
            None
        );
    }
}
