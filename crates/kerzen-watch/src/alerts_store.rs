//! Speicher und Laufzeit-Auswertung für Preis- und Linien-Alarme.
//!
//! - Gespeichert in `alarme.json` im Benutzerordner neben `zeichnungen.json`
//!   ([`crate::zuletzt::dir`]), nie im Repo.
//! - War eine vorhandene `alarme.json` nicht lesbar oder defekt, bleibt die
//!   Datei unverändert (`keep_file = true`).
//! - Beobachtungen werden strikt je `(PriceSource, Symbol)` getrennt gehalten
//!   (jeder offene Chart-Stream hat über `PriceSource::Chart(pane_id)` seine
//!   eigene Baseline, getrennt von IB-Watchlist und Wochenend-Watchlist),
//!   sodass abweichende Datenströme oder Wochenend-Anker niemals gegeneinander
//!   verglichen werden.
//! - Einmalige Alarme (`!repeat`) geben ihren Platz nach Auslösung sofort
//!   wieder frei; beim Löschen einer Zeichnung geparkte Linien-Alarme kommen
//!   mit Rückgängig (`Undo`) wieder zurück.

use std::collections::BTreeMap;
use std::path::Path;

use kw_core::{
    Alert, AlertCondition, AlertGeom, AlertTarget, BarSize, PriceLine, TriggeredAlert, alert_lines,
    evaluate_alerts, resolve_target_price,
};
use serde::{Deserialize, Serialize};

use crate::drawings_store::DrawingStore;
use crate::zuletzt::dir;

pub const FILE: &str = "alarme.json";
/// Höchstens so viele aktive Alarme insgesamt.
pub const MAX_ALERTS: usize = 200;
const VERSION: u32 = 2;
const HISTORY_LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub event: TriggeredAlert,
    pub weekend: bool,
    pub min_tick: Option<f64>,
}

/// Herkunft einer Kursbeobachtung: aufeinanderfolgende Preise werden nur
/// innerhalb exakt desselben Datenstroms verglichen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PriceSource {
    /// Konkreter Chart-Stream (identifiziert über `Pane::id`, inkl. eigenem
    /// Zeitrahmen, RTH/ETH und ggf. eigenem Wochenend-Anker).
    Chart(u64),
    WeekendChart(u64),
    /// Echtzeit-Watchlist-Kursabo (`reqMktData`, nur `TickType::Last`, nie verzögert).
    IbQuote,
    /// Hyperliquid-Wochenendkurs in der Watchlist.
    WeekendQuote,
}

impl PriceSource {
    pub fn weekend(self) -> bool {
        matches!(self, Self::WeekendChart(_) | Self::WeekendQuote)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileSchema {
    version: u32,
    alerts: Vec<Alert>,
    #[serde(default)]
    history: Vec<HistoryEntry>,
}

/// Schlüssel wie in `drawings_store`: `SPY`, `SPY@ARCA`, `#756733` oder `_OFFLINE`.
fn valid_key(key: &str) -> bool {
    key == "_OFFLINE"
        || kw_ib::select::parse_con_id(key).is_some()
        || (!key.is_empty()
            && key.split('@').count() <= 2
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '@'))
}

fn normalize_key(key: &str) -> String {
    if key == "_OFFLINE" {
        "_OFFLINE".to_owned()
    } else {
        key.to_ascii_uppercase()
    }
}

/// Alle Alarme über alle Symbole samt letzter Beobachtung `(Zeit, Kurs)` je
/// `(Quelle, Symbol)`.
#[derive(Debug, Clone, Default)]
pub struct AlertStore {
    history: Vec<HistoryEntry>,
    alerts: Vec<Alert>,
    /// Im Speicher geparkte Zeichnungs-Alarme, deren Zeichnung in derselben
    /// Sitzung gelöscht wurde — kommen bei `Undo` automatisch wieder mit.
    suspended_drawing_alerts: Vec<Alert>,
    next_id: u64,
    last_obs: BTreeMap<(PriceSource, String), (i64, f64)>,
    /// Ab wann der Alarm (nach ID) an seiner heutigen Linie hängt
    /// ([`Self::rebase`]).
    since: BTreeMap<u64, i64>,
    keep_file: bool,
}

impl AlertStore {
    /// Liest JSON-Text; ungültige oder bereits erledigte Einmal-Einträge fallen
    /// weg und IDs werden eindeutig vergeben.
    pub fn parse_json(text: &str) -> Result<AlertStore, String> {
        let parsed: FileSchema =
            serde_json::from_str(text).map_err(|e| format!("alarme.json ungültig: {e}"))?;
        if !matches!(parsed.version, 1 | VERSION) {
            return Err(format!(
                "alarme.json hat nicht unterstützte Version {} (erwartet {VERSION})",
                parsed.version
            ));
        }
        let mut store = AlertStore {
            next_id: 1,
            ..AlertStore::default()
        };
        store.history = parsed
            .history
            .into_iter()
            .filter(|h| valid_key(&h.event.symbol) && h.event.symbol != "_OFFLINE")
            .take(HISTORY_LIMIT)
            .collect();
        let mut max_id = 0u64;
        for mut a in parsed.alerts {
            if a.symbol == "_OFFLINE" || (parsed.version == 1 && !a.enabled && !a.repeat) {
                continue;
            }
            a.symbol = normalize_key(&a.symbol);
            if !valid_key(&a.symbol) || !a.is_valid() {
                continue;
            }
            if store.alerts.len() >= MAX_ALERTS {
                break;
            }
            if a.id == 0 || store.alerts.iter().any(|x| x.id == a.id) {
                max_id = max_id.saturating_add(1);
                a.id = max_id;
            } else {
                max_id = max_id.max(a.id);
            }
            store.alerts.push(a);
        }
        store.next_id = max_id.saturating_add(1).max(1);
        Ok(store)
    }

    /// JSON-Text (ohne flüchtige `_OFFLINE`-Alarme und ohne geparkte Alarme).
    pub fn to_json(&self) -> String {
        let persistent: Vec<Alert> = self
            .alerts
            .iter()
            .filter(|a| a.symbol != "_OFFLINE")
            .cloned()
            .collect();
        let schema = FileSchema {
            version: VERSION,
            alerts: persistent,
            history: self.history.clone(),
        };
        serde_json::to_string_pretty(&schema).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn load_from(dir: &Path) -> AlertStore {
        let path = dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => match AlertStore::parse_json(&text) {
                Ok(store) => store,
                Err(e) => {
                    log::warn!("{FILE}: {e}; Datei bleibt unverändert");
                    AlertStore {
                        keep_file: true,
                        next_id: 1,
                        ..AlertStore::default()
                    }
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AlertStore {
                next_id: 1,
                ..AlertStore::default()
            },
            Err(e) => {
                log::warn!("{FILE}: nicht lesbar ({e}); Datei bleibt unverändert");
                AlertStore {
                    keep_file: true,
                    next_id: 1,
                    ..AlertStore::default()
                }
            }
        }
    }

    pub fn load() -> AlertStore {
        match dir() {
            Some(d) => AlertStore::load_from(&d),
            None => AlertStore {
                next_id: 1,
                ..AlertStore::default()
            },
        }
    }

    pub fn save_to(&self, dir: &Path) -> std::io::Result<()> {
        if self.keep_file {
            return Ok(());
        }
        std::fs::create_dir_all(dir)?;
        kw_ib::local::write_atomic(&dir.join(FILE), self.to_json().as_bytes())
    }

    pub fn save(&self) {
        if self.keep_file {
            return;
        }
        if let Some(d) = dir()
            && let Err(e) = self.save_to(&d)
        {
            log::warn!("{FILE} nicht geschrieben: {e}");
        }
    }

    /// Legt einen neuen Preis-Alarm an; `None`, wenn ungültig oder Limit erreicht.
    pub fn add_price_alert(
        &mut self,
        symbol: &str,
        price: f64,
        condition: AlertCondition,
        repeat: bool,
        note: String,
    ) -> Option<u64> {
        self.add_price_draft(Alert {
            id: 0,
            symbol: symbol.to_owned(),
            target: AlertTarget::Price(price),
            condition,
            repeat,
            weekend: true,
            enabled: true,
            note,
            last_triggered: None,
        })
    }

    pub fn add_price_draft(&mut self, mut draft: Alert) -> Option<u64> {
        draft.id = self.next_id.max(1);
        draft.symbol = normalize_key(&draft.symbol);
        if !matches!(draft.target, AlertTarget::Price(_))
            || !draft.is_valid()
            || !valid_key(&draft.symbol)
            || self.alerts.len() >= MAX_ALERTS
        {
            return None;
        }
        let id = draft.id;
        self.next_id = id.saturating_add(1);
        self.alerts.push(draft);
        Some(id)
    }

    /// Legt einen Linien-Alarm auf eine Zeichnung an, gebunden an die
    /// Ursprungs-Geometrie (`log_scale`, `bar_size`). Bei Horizontalen Linien
    /// sollte `bar_size = None` sein (überall gültig).
    #[allow(clippy::too_many_arguments)]
    pub fn add_drawing_alert(
        &mut self,
        symbol: &str,
        drawing_id: u64,
        log_scale: bool,
        bar_size: Option<BarSize>,
        condition: AlertCondition,
        repeat: bool,
        note: String,
    ) -> Option<u64> {
        let key = normalize_key(symbol);
        if !valid_key(&key) || drawing_id == 0 {
            return None;
        }
        if let Some(existing) = self.find_drawing_alert(&key, drawing_id) {
            return Some(existing);
        }
        if self.alerts.len() >= MAX_ALERTS {
            return None;
        }
        self.suspended_drawing_alerts.retain(|a| {
            !(a.symbol == key
                && matches!(a.target, AlertTarget::Drawing { drawing_id: did, .. } if did == drawing_id))
        });
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        self.alerts.push(Alert {
            id,
            symbol: key,
            target: AlertTarget::Drawing {
                drawing_id,
                log_scale,
                bar_size,
            },
            condition,
            repeat,
            weekend: true,
            enabled: true,
            note,
            last_triggered: None,
        });
        Some(id)
    }

    pub fn all(&self) -> &[Alert] {
        &self.alerts
    }

    pub fn history(&self) -> &[HistoryEntry] {
        &self.history
    }

    pub fn record(
        &mut self,
        fired: &[TriggeredAlert],
        source: PriceSource,
        tick: Option<kw_core::Tick>,
    ) {
        for event in fired.iter().rev().filter(|e| e.symbol != "_OFFLINE") {
            self.history.insert(
                0,
                HistoryEntry {
                    event: event.clone(),
                    weekend: source.weekend(),
                    min_tick: tick.map(|t| t.value()),
                },
            );
        }
        self.history.truncate(HISTORY_LIMIT);
    }

    pub fn read_only(&self) -> bool {
        self.keep_file
    }

    /// Die beim Öffnen des Editors gelesene Version darf nicht inzwischen
    /// ausgelöst, entfernt oder in einem anderen Fenster verändert worden sein.
    pub fn replace(&mut self, original: &Alert, updated: Alert) -> bool {
        let Some(slot) = self.alerts.iter_mut().find(|a| *a == original) else {
            return false;
        };
        if !updated.is_valid() || updated.id != original.id || updated.symbol != original.symbol {
            return false;
        }
        *slot = updated;
        true
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.suspended_drawing_alerts.retain(|a| a.id != id);
        let before = self.alerts.len();
        self.alerts.retain(|a| a.id != id);
        self.alerts.len() != before
    }

    /// Löscht die bestätigten Alarme `ids` von `symbol`. Seit der Rückfrage
    /// angelegte bleiben; ist keiner mehr übrig, verfallen auch die mit
    /// ihrer Zeichnung geparkten.
    pub fn clear_symbol(&mut self, symbol: &str, ids: &[u64]) -> usize {
        let key = normalize_key(symbol);
        let before = self.alerts.len();
        self.alerts
            .retain(|a| a.symbol != key || !ids.contains(&a.id));
        if !self.alerts.iter().any(|a| a.symbol == key) {
            self.suspended_drawing_alerts.retain(|a| a.symbol != key);
        }
        before - self.alerts.len()
    }

    /// Abgleich beim Start: entfernt verwaiste Zeichnungs-Alarme dauerhaft,
    /// bevor `DrawingStore` neue IDs vergibt. Wenn `zeichnungen.json` unlesbar
    /// war (`keep_file`), bleiben gespeicherte Zeichnungs-Alarme unangetastet.
    pub fn prune_missing_drawings(&mut self, drawings: &DrawingStore) -> bool {
        if drawings.keep_file() {
            return false;
        }
        let before = self.alerts.len();
        self.alerts.retain(|a| match a.target {
            AlertTarget::Price(_) => true,
            AlertTarget::Drawing { drawing_id, .. } => {
                drawings.find(&a.symbol, drawing_id).is_some()
            }
        });
        self.alerts.len() != before
    }

    /// Abgleich nach Zeichen-Änderungen (Löschen, `Undo`, `Redo`): entfernt
    /// Alarme gelöschter Zeichnungen aus den aktiven Alarmen (und parkt sie für
    /// ein anschließendes `Undo`) und stellt geparkte Alarme wieder her, sobald
    /// ihre Zeichnung per `Undo`/`Redo` zurückkehrt.
    pub fn sync_drawings(&mut self, drawings: &DrawingStore) -> bool {
        if drawings.keep_file() {
            return false;
        }
        let mut changed = false;
        let mut keep = Vec::with_capacity(self.alerts.len());
        for a in self.alerts.drain(..) {
            match a.target {
                AlertTarget::Drawing { drawing_id, .. }
                    if drawings.find(&a.symbol, drawing_id).is_none() =>
                {
                    if !self.suspended_drawing_alerts.iter().any(|s| s.id == a.id) {
                        self.suspended_drawing_alerts.push(a);
                    }
                    changed = true;
                }
                _ => keep.push(a),
            }
        }
        self.alerts = keep;

        let mut still_suspended = Vec::with_capacity(self.suspended_drawing_alerts.len());
        for a in self.suspended_drawing_alerts.drain(..) {
            if let AlertTarget::Drawing { drawing_id, .. } = a.target
                && drawings.find(&a.symbol, drawing_id).is_some()
                && !self.alerts.iter().any(|x| {
                    x.symbol == a.symbol
                        && matches!(x.target, AlertTarget::Drawing { drawing_id: did, .. } if did == drawing_id)
                })
                && self.alerts.len() < MAX_ALERTS
            {
                self.alerts.push(a);
                changed = true;
            } else {
                still_suspended.push(a);
            }
        }
        self.suspended_drawing_alerts = still_suspended;
        changed
    }

    /// Aktiver Preis-Alarm für `symbol` innerhalb `tol` um `price`.
    pub fn find_price_alert_near(&self, symbol: &str, price: f64, tol: f64) -> Option<u64> {
        let key = normalize_key(symbol);
        self.alerts
            .iter()
            .filter(|a| a.enabled && a.symbol == key)
            .filter_map(|a| match a.target {
                AlertTarget::Price(p) => {
                    let dist = (p - price).abs();
                    (dist <= tol).then_some((dist, a.id))
                }
                AlertTarget::Drawing { .. } => None,
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// Auch ein pausierter Alarm belegt seine Zeichnung. Alarm auf der Zeichnung `drawing_id` von `symbol`.
    pub fn find_drawing_alert(&self, symbol: &str, drawing_id: u64) -> Option<u64> {
        let key = normalize_key(symbol);
        self.alerts
            .iter()
            .find(|a| {
                a.symbol == key
                    && matches!(a.target, AlertTarget::Drawing { drawing_id: did, .. } if did == drawing_id)
            })
            .map(|a| a.id)
    }

    /// Kennungen aller Alarme für `symbol`, auch der pausierten.
    pub fn symbol_ids(&self, symbol: &str) -> Vec<u64> {
        let key = normalize_key(symbol);
        let own = self.alerts.iter().filter(|a| a.symbol == key);
        own.map(|a| a.id).collect()
    }

    /// Zahl der aktiven Alarme für `symbol`.
    #[cfg(test)]
    pub fn active_count(&self, symbol: &str) -> usize {
        let key = normalize_key(symbol);
        self.alerts
            .iter()
            .filter(|a| a.enabled && a.symbol == key)
            .count()
    }

    /// Symbole mit mindestens einem aktiven Alarm, ohne Doppelte (für die
    /// Kursabos auch ohne Watchlist-Zeile). Reihenfolge nach dem ältesten
    /// Alarm je Symbol (kleinste Kennung): Ein neues Symbol hinter der Grenze
    /// [`crate::app::MAX_ALERT_QUOTES`] verdrängt so kein schon überwachtes
    /// (Codex Abschluss R1).
    pub fn watched_symbols(&self) -> Vec<String> {
        let mut first: Vec<(u64, String)> = Vec::new();
        for a in self
            .alerts
            .iter()
            .filter(|a| a.enabled && a.symbol != "_OFFLINE")
        {
            match first
                .iter_mut()
                .find(|(_, s)| s.eq_ignore_ascii_case(&a.symbol))
            {
                Some(entry) => entry.0 = entry.0.min(a.id),
                None => first.push((a.id, a.symbol.clone())),
            }
        }
        first.sort_by_key(|(id, _)| *id);
        first.into_iter().map(|(_, s)| s).collect()
    }

    /// Vergisst die letzte Beobachtung von `symbol` aus `source`, etwa wenn
    /// sein Kursabo endet: Ein späteres Abo beginnt mit einer neuen Basis,
    /// statt die Lücke als Kreuzung zu werten (Codex Abschluss R1).
    pub fn forget(&mut self, source: PriceSource, symbol: &str) {
        self.last_obs.remove(&(source, normalize_key(symbol)));
    }

    /// Gesamtzahl der belegten Alarm-Slots (für Tests).
    #[cfg(test)]
    pub fn total_count(&self) -> usize {
        self.alerts.len()
    }

    /// Setzt die Basis-Beobachtung für `(source, symbol)` nur, falls für diese
    /// Quelle noch kein Kurs bekannt ist.
    pub fn seed_source_if_unset(
        &mut self,
        source: PriceSource,
        symbol: &str,
        at_secs: i64,
        price: f64,
    ) {
        if !price.is_finite() {
            return;
        }
        let key = normalize_key(symbol);
        self.last_obs
            .entry((source, key))
            .or_insert((at_secs, price));
    }

    /// Setzt die Basis-Beobachtung für `(source, symbol)` neu (z. B. nach einem
    /// Ersatz-Snapshot bei Reconnect oder Symbolwechsel), ohne die Lücke davor
    /// als Kreuzung auszuwerten.
    pub fn reset_source(&mut self, source: PriceSource, symbol: &str, at_secs: i64, price: f64) {
        if !price.is_finite() {
            return;
        }
        let key = normalize_key(symbol);
        self.last_obs.insert((source, key), (at_secs, price));
    }

    /// Der Alarm vergleicht erst ab `at_secs`: Lag der letzte Kurs davor,
    /// zählt er so, als stünde er zu dieser Zeit noch. Sonst löste eine
    /// eben angelegte oder verlängerte Linie aus, weil sie den Kurs schon
    /// vorher überquert hätte.
    pub fn rebase(&mut self, id: u64, at_secs: i64) {
        let alerts = &self.alerts;
        self.since.retain(|i, _| alerts.iter().any(|a| a.id == *i));
        self.since.insert(id, at_secs);
    }

    /// Löscht alle gemerkten Beobachtungen einer Quelle (z. B. geschlossene
    /// Zelle, gewechselter Chart oder Ende des Wochenendfensters).
    pub fn clear_source(&mut self, source: PriceSource) {
        self.last_obs.retain(|(src, _), _| *src != source &&
            !matches!((source, *src), (PriceSource::Chart(a), PriceSource::WeekendChart(b)) if a == b));
    }

    /// Wertet eine neue Live-Beobachtung für `(source, symbol)` aus.
    ///
    /// - Liegt für `(source, symbol)` noch keine Basis vor, wird sie zunächst
    ///   nur gesetzt (kein Fehlalarm beim Start).
    /// - Ist `allow_unchanged == false` (Batch-Watchlist-Snapshots), lösen
    ///   unverändert wiederholte Kurse weder Auswertung noch Zeitstempel-Fortschritt aus.
    /// - Bei `allow_unchanged == true` (akzeptiertes Chart-Update) werden auch
    ///   unveränderte Schlusskurse gegen zeitlich wandernde Trendlinien/Strahlen geprüft.
    /// - Einmalige Alarme (`!repeat`) werden nach Auslösung sofort entfernt und
    ///   geben ihren Platz wieder frei.
    #[allow(clippy::too_many_arguments)]
    pub fn on_observation(
        &mut self,
        source: PriceSource,
        symbol: &str,
        at_secs: i64,
        cur_price: f64,
        allow_unchanged: bool,
        drawings: &DrawingStore,
        geoms: &[AlertGeom<'_>],
    ) -> Vec<TriggeredAlert> {
        if !cur_price.is_finite() {
            return Vec::new();
        }
        if matches!(source, PriceSource::IbQuote | PriceSource::WeekendQuote) && cur_price <= 0.0 {
            return Vec::new();
        }
        let key = normalize_key(symbol);
        let obs_key = (source, key.clone());
        let Some(&(prev_time, prev_price)) = self.last_obs.get(&obs_key) else {
            self.last_obs.insert(obs_key, (at_secs, cur_price));
            return Vec::new();
        };
        let price_same = (cur_price - prev_price).abs() == 0.0;
        if price_same && (!allow_unchanged || at_secs <= prev_time) {
            return Vec::new();
        }
        let next_time = at_secs.max(prev_time);
        self.last_obs.insert(obs_key, (next_time, cur_price));
        let mut fired = Vec::new();
        // Ist ein Einmalalarm ausgelöst, fällt genau dieser Eintrag weg.
        // Pausierte Einmalalarme anderer Symbole bleiben erhalten.
        self.alerts.retain_mut(|a| {
            if !a.enabled || a.symbol != key || (source.weekend() && !a.weekend) {
                return true;
            }
            let since = self.since.get(&a.id).copied().unwrap_or(prev_time);
            fired.extend(evaluate_alerts(
                std::slice::from_mut(a),
                &key,
                prev_time.max(since).min(next_time),
                prev_price,
                next_time,
                cur_price,
                drawings.get(&key),
                geoms,
            ));
            a.enabled
        });
        fired
    }

    /// Waagrechte Alarm-Linien für die Darstellung im Chart von `symbol`.
    pub fn lines_for(
        &self,
        symbol: &str,
        drawings: &DrawingStore,
        at_secs: i64,
        geoms: &[AlertGeom<'_>],
    ) -> Vec<PriceLine> {
        let key = normalize_key(symbol);
        alert_lines(&self.alerts, &key, drawings.get(&key), at_secs, geoms)
    }

    /// Zielpreis eines bestimmten Alarms zum Zeitpunkt `at_secs`.
    pub fn target_price(
        &self,
        id: u64,
        drawings: &DrawingStore,
        at_secs: i64,
        geoms: &[AlertGeom<'_>],
    ) -> Option<f64> {
        let a = self.alerts.iter().find(|a| a.id == id)?;
        resolve_target_price(&a.target, drawings.get(&a.symbol), at_secs, geoms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{DrawingColor, DrawingShape, LineStyle, StrokeWidth};

    #[test]
    fn round_trip_persists_valid_alerts_and_skips_offline() {
        let mut store = AlertStore::default();
        store.add_price_alert(
            "spy",
            510.25,
            AlertCondition::Crossing,
            false,
            "Ausbruch".into(),
        );
        store.add_price_alert(
            "_OFFLINE",
            100.0,
            AlertCondition::Crossing,
            false,
            String::new(),
        );
        let json = store.to_json();
        let loaded = AlertStore::parse_json(&json).unwrap();
        assert_eq!(loaded.active_count("SPY"), 1);
        assert_eq!(loaded.active_count("_OFFLINE"), 0);
    }

    #[test]
    fn one_shot_alert_releases_slot_after_firing() {
        let drawings = DrawingStore::default();
        let mut store = AlertStore::default();
        for i in 0..(MAX_ALERTS + 5) {
            let target = 500.0 + i as f64;
            let id = store
                .add_price_alert(
                    "SPY",
                    target,
                    AlertCondition::CrossingUp,
                    false,
                    String::new(),
                )
                .expect("Slot nach Auslösung wieder frei");
            store.reset_source(PriceSource::Chart(1), "SPY", 1000, target - 1.0);
            let fired = store.on_observation(
                PriceSource::Chart(1),
                "SPY",
                1005,
                target + 0.5,
                true,
                &drawings,
                &[],
            );
            assert_eq!(fired.len(), 1);
            assert_eq!(fired[0].alert_id, id);
            assert_eq!(store.total_count(), 0);
        }
    }

    #[test]
    fn panes_and_sources_are_strictly_isolated_and_reset_on_replacement_snapshot() {
        let drawings = DrawingStore::default();
        let mut store = AlertStore::default();
        store.add_price_alert(
            "AAPL",
            105.0,
            AlertCondition::CrossingDown,
            false,
            String::new(),
        );
        // Zwei Charts desselben Symbols (z. B. ETH-Wochenend-Anker bei 110 vs.
        // RTH-Tages-Wochenend-Anker bei 100): getrennte Pane-IDs kreuzen nie!
        store.reset_source(PriceSource::Chart(1), "AAPL", 1000, 110.0);
        store.reset_source(PriceSource::Chart(2), "AAPL", 1000, 100.0);
        assert!(
            store
                .on_observation(
                    PriceSource::Chart(2),
                    "AAPL",
                    1002,
                    101.0,
                    true,
                    &drawings,
                    &[],
                )
                .is_empty(),
            "zwei verschiedene Chart-Streams dürfen keine Scheinkreuzung auslösen"
        );
        assert_eq!(store.active_count("AAPL"), 1);

        // Ersatz-Snapshot nach Reconnect (99 -> Lücke -> Snapshot 110 -> Update 109)
        // darf einen Aufwärts-Alarm bei 100 nicht bei fallendem Update auslösen!
        store.clear_symbol("AAPL", &store.symbol_ids("AAPL"));
        store.add_price_alert(
            "AAPL",
            100.0,
            AlertCondition::CrossingUp,
            false,
            String::new(),
        );
        store.reset_source(PriceSource::Chart(1), "AAPL", 2000, 99.0);
        store.reset_source(PriceSource::Chart(1), "AAPL", 2500, 110.0);
        assert!(
            store
                .on_observation(
                    PriceSource::Chart(1),
                    "AAPL",
                    2505,
                    109.0,
                    true,
                    &drawings,
                    &[],
                )
                .is_empty(),
            "Ersatz-Snapshot setzt Baseline neu, sodass 110 -> 109 keinen Aufwärts-Alarm auslöst"
        );
        assert_eq!(store.active_count("AAPL"), 1);
    }

    #[test]
    fn sync_drawings_restores_linked_alert_on_undo() {
        let mut drawings = DrawingStore::default();
        let did = drawings
            .add(
                "ES",
                DrawingShape::HorizontalLine { price: 6000.0 },
                DrawingColor::Blue,
                LineStyle::Solid,
                StrokeWidth::Thin,
            )
            .unwrap();
        let mut alerts = AlertStore::default();
        alerts
            .add_drawing_alert(
                "ES",
                did,
                false,
                None,
                AlertCondition::Crossing,
                false,
                String::new(),
            )
            .unwrap();
        assert_eq!(alerts.find_drawing_alert("ES", did), Some(1));

        // Löschen parkt den Alarm, Undo bringt Zeichnung + Alarm zurück.
        drawings.remove("ES", did);
        assert!(alerts.sync_drawings(&drawings));
        assert_eq!(alerts.active_count("ES"), 0);

        assert!(drawings.undo());
        assert!(alerts.sync_drawings(&drawings));
        assert_eq!(alerts.find_drawing_alert("ES", did), Some(1));
        assert_eq!(alerts.active_count("ES"), 1);
    }
}

#[cfg(test)]
mod center_tests {
    use super::*;
    use kw_core::{DrawingColor, DrawingShape, LineStyle, StrokeWidth};
    fn cross(store: &mut AlertStore, src: PriceSource) -> Vec<TriggeredAlert> {
        store.reset_source(src, "ABC", 50, 90.);
        store.on_observation(src, "ABC", 55, 110., false, &DrawingStore::default(), &[])
    }
    #[test]
    fn legacy_weekend_defaults_and_paused_oneshots_survive_other_triggers() {
        let mut s = AlertStore::parse_json(
            r#"{"version":1,"alerts":[
            {"id":1,"symbol":"ABC","target":{"Price":100.0}},
            {"id":2,"symbol":"ABC","target":{"Price":101.0}},
            {"id":3,"symbol":"ABC","target":{"Price":102.0}}]}"#,
        )
        .unwrap();
        assert!(s.all().iter().all(|a| a.weekend));
        s.alerts[0].enabled = false;
        s.alerts[1].weekend = false;
        let fired = cross(&mut s, PriceSource::WeekendChart(1));
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].alert_id, 3);
        s.record(&fired, PriceSource::WeekendChart(1), None);
        assert!(cross(&mut s, PriceSource::WeekendQuote).is_empty());
        let mut reloaded = AlertStore::parse_json(&s.to_json()).unwrap();
        assert_eq!(reloaded.all(), s.all());
        assert_eq!(reloaded.watched_symbols(), ["ABC"]);
        assert!(reloaded.history()[0].weekend);
        assert_eq!(reloaded.history()[0].event, fired[0]);
        assert_eq!(cross(&mut reloaded, PriceSource::IbQuote)[0].alert_id, 2);
        assert_eq!(reloaded.all().len(), 1);
        assert!(reloaded.watched_symbols().is_empty());
    }
    #[test]
    fn history_keeps_every_hit_and_bounds_its_size() {
        let mut store = AlertStore::default();
        for p in [99., 100., 101.] {
            store
                .add_price_alert("ABC", p, AlertCondition::Crossing, false, "Notiz".into())
                .unwrap();
        }
        let src = PriceSource::IbQuote;
        let events = cross(&mut store, src);
        store.record(&events, src, None);
        assert_eq!(
            store
                .history()
                .iter()
                .map(|h| h.event.alert_id)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
        for _ in 0..HISTORY_LIMIT {
            store.record(&events, src, None);
        }
        assert_eq!(store.history().len(), HISTORY_LIMIT);
        assert_eq!(store.history()[0].event.note, "Notiz");
        assert!(!store.history()[0].weekend);
    }

    #[test]
    fn a_line_extended_past_the_price_does_not_fire_afterwards() {
        let bars: Vec<kw_core::Bar> = (0..10)
            .map(|i| kw_core::Bar {
                time: 1000 + 200 * i,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect();
        let geoms = [AlertGeom {
            bars: &bars,
            bar_seconds: 200,
            zone: &jiff::tz::TimeZone::UTC,
            weekend: None,
        }];
        let at = |time, price| kw_core::DrawAnchor { time, price };
        let mut drawings = DrawingStore::default();
        let shape = DrawingShape::Ray {
            a: at(1000, 98.0),
            b: at(1200, 99.0),
        };
        let style = (
            DrawingColor::default(),
            LineStyle::default(),
            StrokeWidth::default(),
        );
        let did = drawings
            .add("SPY", shape, style.0, style.1, style.2)
            .unwrap();
        // Letzter Kurs 100 bei t = 1200 (Linie 99); um 1800 liegt sie bei 102.
        for (rebased, fires) in [(false, 1), (true, 0)] {
            let mut alerts = AlertStore::default();
            alerts.reset_source(PriceSource::IbQuote, "SPY", 1200, 100.0);
            let id = alerts
                .add_drawing_alert(
                    "SPY",
                    did,
                    false,
                    None,
                    AlertCondition::Crossing,
                    false,
                    String::new(),
                )
                .unwrap();
            if rebased {
                alerts.rebase(id, 1800);
            }
            let mut see = |t, p| {
                let source = PriceSource::IbQuote;
                alerts.on_observation(source, "SPY", t, p, false, &drawings, &geoms)
            };
            assert_eq!(see(1810, 100.01).len(), fires);
            // Eine echte Kreuzung danach löst aus.
            if rebased {
                assert_eq!(see(1820, 103.0).len(), 1);
            }
        }
    }
}
