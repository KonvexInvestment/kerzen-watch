//! Live-Chart im Fenster (Plan S5): Startbefehl
//! `kerzen-watch SYMBOL BARSIZE [--month] [--exchange] [--host --port --client-id] [--record]`.
//!
//! Den Thread, der mit der TWS spricht, hält [`kw_ib::worker::Worker`]; seine
//! Ereignisse kommen über den `EventLoopProxy` an und werden hier in die
//! Reihe ([`LiveSeries`]), die Ansicht und den Zustand übernommen:
//! - Ein Snapshot ersetzt seinen Zeitraum, ein Update die Kerze mit
//!   gleicher Zeit; Daten einer alten Sitzung verwirft die Reihe.
//! - Cache (Funktion „Leistung“): Kerzen aus dem Cache
//!   ([`LiveEvent::Cached`]) zeigt der Chart sofort, bis der erste Snapshot
//!   sie ergänzt; sie zählen nicht als geladen ([`Live::kept`]). Der Chart
//!   merkt sich die Epoche seiner Daten ([`kw_ib::Hub::epoch`]); ein
//!   Snapshot einer anderen (Cache verworfen, etwa nach einem Split)
//!   ersetzt die ganze Reihe.
//! - Stand die letzte Kerze im Bild, folgt die Ansicht neuen Kerzen; sonst
//!   bleibt sie stehen ([`Navigator::mark`], [`Navigator::restore`]).
//! - Der Zustand steht im Fenstertitel und, außer bei „live“, im Bild. Bei
//!   „keine Daten“ ist die Fläche leer (Leerhinweis), die Reihe bleibt für
//!   `chart.json` erhalten (Codex S5 R1).
//! - Mit `--record` schneidet `ibapi` jede Sitzung unter
//!   `recordings/<lauf>/` mit; beim Schließen kommt die Reihe des Charts als
//!   `chart.json` (Schema von `kw-probe fetch`) dazu, für Beweis 10, und
//!   der Zustand beim Schließen samt Zeit auf die Millisekunde
//!   (`schluss.txt`, [`kw_ib::replay::Closing`], Codex S5 R3).
//!   Schließen hält erst den Worker an und friert die Reihe ein
//!   ([`Live::stop`]); gespeichert wird nach dem Ende der Ereignisschleife,
//!   damit das Fenster nicht auf die Platte wartet ([`Live::close`]).
//! - Wechsel im Fenster ([`Live::switch`]): Symbol oder Kerzengröße über
//!   dieselbe Verbindung. Der Chart beginnt leer; bis der Worker den
//!   Wechsel bestätigt ([`LiveEvent::Switched`]), gehören alle Ereignisse
//!   noch zur alten Anfrage und werden verworfen. Mit `--record` gibt es
//!   keinen Wechsel: Ein Mitschnitt gilt einem Chart.
//! - Fortlaufende Futures ([`kw_ib::continuous`]): Je Zelle lässt sich bei
//!   einer Futures-Wurzel ohne Monat die fortlaufende Reihe über die Rolls
//!   wählen ([`Live::set_continuous`], Schalter „fortl.“). Titel und Name
//!   heißen dann `ES fortl.`; [`LiveEvent::Instrument`] nennt weiter den
//!   aktuellen Kontrakt. Die gemeldete Reihe ([`LiveEvent::Series`]) geht
//!   jeder Anfrage nach älteren Kerzen mit; ohne sie lädt der fortlaufende
//!   Chart nichts nach. Die Rolls ([`LiveEvent::Rolls`],
//!   [`OlderBars::rolls`]) ersetzen jeweils die ganze Liste. Ältere Kerzen
//!   gelten nur in der Epoche, für die sie geladen wurden
//!   ([`OlderBars::epoch`]). Endet die Reihe vor der ersten Kerze des
//!   aktuellen Kontrakts, ist ihr Ende nur Historie ([`Live::own_last`]):
//!   keine Preislinie und keine Alarm-Basis daraus (Codex R3).
//! - Gespeichert wird je Fenster der Chart, der zuletzt geladen hat
//!   ([`Live::kept`]): Erst mit dem ersten Snapshot eines Starts oder
//!   Wechsels gilt er, damit ein Tippfehler den letzten funktionierenden
//!   Chart nicht ersetzt (Codex Alltag R1). Das Speichern selbst macht die
//!   App für alle Fenster zusammen ([`Applied::kept`]).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kw_core::RollMark;
use kw_core::weekend::{MatchKind, compose_bars};
use kw_core::{
    Bar, BarSize, Edit, Fixture, Instrument, InstrumentKind, LiveSeries, Navigator, SCHEMA_VERSION,
};
use kw_hl::worker::{ChartWatch, QuoteRef, WeekendEvent, WeekendInfo};
use kw_ib::backfill::{OlderBars, OlderOutcome, OlderRequest};
use kw_ib::cache::SeriesKey;
use kw_ib::ib::default_duration;
use kw_ib::live::Status;
use kw_ib::replay::{CLOSING_FILE, Closing};
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, Switch, Worker, use_rth_for};

use crate::chart::{Change, Chart};
use crate::entry::Wish;
use crate::timing::{self, Stopwatch};
use crate::zuletzt::ChartSpec;

/// Was ein Ereignis geändert hat.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// Der Fenstertitel ist neu.
    pub title: bool,
    /// Reihe, Tick oder Zeitzone sind neu: Achsen nachführen.
    pub data: Option<Change>,
    /// Ein neues Bild ist nötig.
    pub frame: bool,
    /// Der Chart zum Speichern ([`Live::kept`]) ist neu.
    pub kept: bool,
}

/// Zustand des Live-Charts.
pub struct Live {
    /// Symbol und Kerzengröße im Titel; nach dem Auflösen das lokale Symbol.
    label: String,
    series: LiveSeries,
    status: Status,
    /// Bleibt beim automatischen Wiederverbinden bis zur Antwort sichtbar.
    disconnected: bool,
    instrument: Option<Instrument>,
    /// Kerzen, die eine Prüfregel verletzten: in übernommenen Snapshots
    /// und in Updates, die der Worker abwies.
    rejected: u64,
    /// Lücken der Reihe ([`LiveSeries::gaps`]), nach jeder Änderung.
    gaps: Vec<i64>,
    /// Epoche der gezeigten Reihe; `None`, solange sie leer ist.
    epoch: Option<u64>,
    worker: Option<Worker>,
    /// Ordner des Mitschnitts (`--record`).
    record: Option<PathBuf>,
    /// Nach [`Self::stop`]: Die Reihe nimmt nichts mehr an. Die Zeit ist
    /// die Schließzeit in `chart.json`; sie gilt für Beweis 10, auch wenn
    /// das Speichern erst nach der Ereignisschleife kommt (Codex S5 R2).
    stopped: Option<Timestamp>,
    /// Was der Worker zeigen soll, für den nächsten Wechsel.
    spec: InstrumentSpec,
    month: Option<String>,
    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen (`1m`–`4h`);
    /// bei `--record` immer `false`.
    extended_hours: bool,
    /// Nummer des letzten Wechsels.
    generation: u64,
    /// Bis der Worker diesen Wechsel bestätigt, wird alles verworfen.
    awaiting: Option<u64>,
    /// Der Chart, der zuletzt geladen hat, zum Speichern; gesetzt mit dem
    /// ersten Snapshot des Starts bzw. Wechsels.
    kept: Option<ChartSpec>,
    /// Messung des Starts (ab Programmstart) bzw. des letzten Wechsels
    /// (ab dem Befehl) für Log und Wechsel-Bench (Funktion „Schneller“).
    clock: Stopwatch,
    /// Nachladen älterer Kerzen (Funktion „Schneller“).
    older: Older,
    /// Zeitpunkt (Unix-Sekunden), bis zu dem IB-Daten diese Reihe abdecken
    /// (Snapshot/Update oder `CachedSeries::saved_at`).
    ib_covered_at: Option<i64>,
    /// Implizite Wochenendkerzen aus Hyperliquid; bleiben strikt getrennt von
    /// `series`, damit IB-Cache und `--record` rein bleiben.
    weekend_bars: Vec<Bar>,
    weekend_info: Option<WeekendInfo>,
    /// Zeit der ersten sichtbaren Wochenendkerze in `chart.bars`.
    weekend_from: Option<i64>,
    /// IB-Echtzeitkurs aus dem Kursabo, unabhängig vom ETH-Kerzenfilter.
    premarket: Option<f64>,
    /// Fortlaufende Reihe gewünscht (Schalter „fortl.“ der Zelle); gilt nur
    /// für eine Futures-Wurzel ohne Monat und nie mit `--record`
    /// ([`Self::continuous`]).
    continuous: bool,
    /// Reihe, die der Worker für den laufenden Start bzw. Wechsel gemeldet
    /// hat ([`LiveEvent::Series`]); `None` bis dahin.
    series_key: Option<SeriesKey>,
    /// Rolls der fortlaufenden Reihe, älteste zuerst; leer sonst.
    rolls: Vec<RollMark>,
    /// Fortlaufend: Ab hier sind die Kerzen die des aktuellen Kontrakts
    /// ([`LiveEvent::Series`]); davor zurückgerechnete Historie.
    own_from: Option<i64>,
    /// Ob der Chart zum Speichern ([`Self::kept`]) fortlaufend geladen hat.
    kept_continuous: bool,
}

/// Nach einem Fehler beim Nachladen älterer Kerzen erst so viel später
/// wieder fragen.
pub const OLDER_RETRY: Duration = Duration::from_secs(10);

/// Beim Durchklicken der Watchlist keine Historie für kurz angezeigte Charts laden.
const HISTORY_DELAY: Duration = Duration::from_secs(1);

/// Stand des Nachladens älterer Kerzen; gilt für die gezeigte Reihe und
/// beginnt mit ihr neu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Older {
    /// Eine Anfrage läuft, für Kerzen vor dieser Zeit.
    pending: Option<i64>,
    /// Vor dieser Zeit gibt es keine Kerzen mehr.
    end: Option<i64>,
    /// Nach einem Fehler erst ab dann wieder.
    retry: Option<Instant>,
    /// Nächste automatische Seite. Beim Scrollen gilt nur die Fehlerpause.
    auto_at: Option<Instant>,
    failures: u8,
}

impl Older {
    fn ready(&mut self) {
        self.failures = 0;
        self.retry = None;
        self.auto_at = Some(Instant::now() + HISTORY_DELAY);
    }

    fn failed(&mut self) {
        self.failures = self.failures.saturating_add(1);
        self.retry = Some(Instant::now() + OLDER_RETRY * (1 << (self.failures.min(4) - 1)));
        // Nach wiederholtem Fehler erst beim Scrollen oder nach dem
        // nächsten Snapshot weiter. Ein Fehler ist kein Historienende.
        self.auto_at = self.retry.filter(|_| self.failures < 3);
    }
}

/// Woher ein Ereignis Kerzen bringt, für die Stoppuhr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Cache,
    Tws,
}

/// Symbol einer Anfrage für Titel und `zuletzt.txt`.
pub fn spec_symbol(spec: &InstrumentSpec) -> String {
    spec.symbol()
}

/// Ob `spec` mit `month` eine fortlaufende Reihe haben kann: eine
/// Futures-Wurzel ohne Monat (nicht `#conId`, keine Monatsangabe).
pub fn fits_continuous(spec: &InstrumentSpec, month: Option<&str>) -> bool {
    matches!(spec, InstrumentSpec::Future(_)) && month.is_none()
}

impl Live {
    pub fn new(symbol: &str, bar_size: BarSize, record: Option<PathBuf>) -> Live {
        let spec = InstrumentSpec::parse(symbol, None);
        Live {
            label: format!("{symbol} {}", bar_size.as_str()),
            series: LiveSeries::new(bar_size),
            status: Status::Loading,
            disconnected: false,
            instrument: None,
            rejected: 0,
            gaps: Vec::new(),
            epoch: None,
            worker: None,
            record,
            stopped: None,
            spec,
            month: None,
            extended_hours: false,
            generation: 0,
            awaiting: None,
            kept: None,
            clock: Stopwatch::new(timing::start()),
            older: Older::default(),
            ib_covered_at: None,
            weekend_bars: Vec::new(),
            weekend_info: None,
            weekend_from: None,
            premarket: None,
            continuous: false,
            series_key: None,
            rolls: Vec::new(),
            own_from: None,
            kept_continuous: false,
        }
    }

    /// Fortlaufende Reihe gewünscht (Start aus `zuletzt.txt`); gilt nur,
    /// wo [`Self::continuous`] sie erlaubt.
    pub fn with_continuous(mut self, on: bool) -> Live {
        self.continuous = on && fits_continuous(&self.spec, self.month.as_deref());
        self.refresh_label();
        self
    }

    /// `true`, wenn der Chart die fortlaufende Reihe anfragt: gewünscht,
    /// Futures-Wurzel ohne Monat, kein Mitschnitt.
    pub fn continuous(&self) -> bool {
        self.continuous
            && self.record.is_none()
            && fits_continuous(&self.spec, self.month.as_deref())
    }

    /// Schalter „fortl.“ in der Kopfleiste: `Some(an)`, wenn der Chart
    /// wechseln kann und eine Futures-Wurzel ohne Monat zeigt.
    pub fn continuous_toggle(&self) -> Option<bool> {
        (self.can_switch() && fits_continuous(&self.spec, self.month.as_deref()))
            .then_some(self.continuous)
    }

    /// Schaltet die fortlaufende Reihe um und startet den Stream neu; der
    /// leere neue Chart, oder `None`, wenn sich nichts ändert.
    pub fn set_continuous(&mut self, on: bool) -> Option<Chart> {
        if self.continuous_toggle().is_none_or(|now| now == on) {
            return None;
        }
        self.continuous = on;
        let (spec, month, bar_size) = (
            self.spec.clone(),
            self.month.clone(),
            self.series.bar_size(),
        );
        self.reset_for_switch(spec, month, bar_size)
    }

    /// Die fortlaufende Reihe ist angefragt und nicht abgelehnt: Der Worker
    /// hat noch keine Reihe gemeldet oder die fortlaufende.
    fn continuous_shown(&self) -> bool {
        self.continuous() && self.series_key.is_none_or(|k| k.continuous)
    }

    /// Rolls der gezeigten fortlaufenden Reihe, älteste zuerst.
    pub fn rolls(&self) -> &[RollMark] {
        if self.continuous_shown() {
            &self.rolls
        } else {
            &[]
        }
    }

    /// Text in Titel und Zelle: `ES fortl. 5m` bei der fortlaufenden Reihe,
    /// sonst der aufgelöste Kontrakt (`ESZ6 5m`) oder bis dahin das Symbol.
    fn refresh_label(&mut self) {
        let size = self.series.bar_size().as_str();
        self.label = if self.continuous_shown() {
            format!("{} fortl. {size}", spec_symbol(&self.spec))
        } else if self.spec.is_early() {
            format!("{}@EARLY {size}", spec_symbol(&self.spec))
        } else if let Some(i) = &self.instrument {
            format!("{} {size}", i.local_symbol)
        } else {
            format!("{} {size}", spec_symbol(&self.spec))
        };
    }

    /// Anfrage des Starts (Primärbörse, Kontraktmonat) für spätere Wechsel
    /// der Kerzengröße.
    pub fn with_request(mut self, spec: InstrumentSpec, month: Option<String>) -> Live {
        self.spec = spec;
        self.month = month;
        self.continuous &= fits_continuous(&self.spec, self.month.as_deref());
        self.refresh_label();
        self
    }

    /// Vor-/Nachbörse (`ETH`) für US-Aktien auf Intraday-Zeiträumen; bei
    /// Mitschnitten (`--record`) stets aus.
    pub fn with_extended_hours(mut self, extended_hours: bool) -> Live {
        self.extended_hours = extended_hours && self.record.is_none();
        self
    }

    /// Effektive ETH-Einstellung dieses Live-Charts.
    pub fn extended_hours(&self) -> bool {
        self.extended_hours && self.record.is_none()
    }

    /// `true`, wenn dieser Chart gerade eine US-Intraday-Aktienreihe mit ETH zeigt.
    pub fn is_stock_eth_active(&self) -> bool {
        self.extended_hours()
            && !self.series.bar_size().is_dated()
            && self
                .instrument
                .as_ref()
                .is_some_and(Instrument::supports_us_eth)
    }

    /// Ende des laufenden Wochenendfensters, wenn gerade Hyperliquid-Kerzen
    /// angezeigt werden (für die Begrenzung des Kerzen-Countdowns).
    pub fn weekend_end(&self) -> Option<i64> {
        self.weekend_from
            .and_then(|_| self.weekend_info.as_ref().map(|i| i.window.end))
    }

    /// `true`, sobald ein gültiger IB-Snapshot vorliegt (auch unmittelbar vor
    /// dem anschließenden `Status::Live`, sodass Alarme sofort geseeded werden).
    pub fn has_snapshot(&self) -> bool {
        self.stopped.is_none()
            && self.awaiting.is_none()
            && self.status != Status::NoData
            && self.series.session() > 0
    }

    /// `true`, wenn `session` zur aktuell aktiven Live-Reihe gehört.
    pub fn matches_session(&self, session: u64) -> bool {
        session > 0 && self.series.session() == session
    }

    /// Laufende Wechsel-Generation dieses Charts (für Wochenend-Updates).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// `true`, wenn die Quelle der aktuell angezeigten letzten Kerze frisch ist
    /// (bei aktiver Wochenendüberlagerung ausschließlich Hyperliquid, sonst der
    /// laufende IB-Live-Stream).
    pub fn is_live_or_weekend(&self) -> bool {
        if self.stopped.is_some() || self.awaiting.is_some() || self.status == Status::NoData {
            return false;
        }
        if self.weekend_from.is_some() {
            self.weekend_info.as_ref().is_some_and(|i| !i.stale)
        } else {
            self.status == Status::Live && self.series.session() > 0
        }
    }

    /// Chart zum Speichern, bis der erste Snapshot einen eigenen setzt:
    /// beim Start aus `zuletzt.txt` und bei einem neuen Fenster dessen
    /// Vorlage, damit ein Fenster ohne TWS nicht verloren geht.
    pub fn with_kept(mut self, kept: Option<ChartSpec>) -> Live {
        self.kept = kept;
        self.kept_continuous = self.continuous();
        self
    }

    /// Der gemerkte Chart ([`Self::with_kept`]) ist fortlaufend, etwa ein
    /// Symbol vor einer Formel, die nicht geladen hat (Codex Formeln R2).
    pub fn with_kept_continuous(mut self, on: bool) -> Live {
        self.kept_continuous = on;
        self
    }

    /// Ob der Chart zum Speichern ([`Self::kept`]) fortlaufend ist: der
    /// Modus, mit dem er geladen hat, nicht der einer neueren Anfrage, die
    /// (noch) nicht lud (Codex R3).
    pub fn saved_continuous(&self) -> bool {
        if self.kept.is_some() {
            self.kept_continuous
        } else {
            self.continuous()
        }
    }

    /// `true`, wenn die letzte Kerze der Reihe vom aktuellen Kontrakt ist.
    /// Bei einer fortlaufenden Reihe, deren Kontrakt noch keine Kerze hat,
    /// ist sie zurückgerechnete Historie: Preislinie und Alarm-Basis warten
    /// auf die erste eigene (Codex R3).
    pub fn own_last(&self) -> bool {
        match (self.series_key, self.own_from) {
            (Some(key), Some(from)) if key.continuous => {
                self.series.bars().last().is_some_and(|b| b.time >= from)
            }
            _ => true,
        }
    }

    /// Der Chart, der zuletzt geladen hat (oder die Vorlage, bis dahin).
    pub fn kept(&self) -> Option<&ChartSpec> {
        self.kept.as_ref()
    }

    /// Was der Worker gerade zeigen soll.
    pub fn chart_spec(&self) -> ChartSpec {
        ChartSpec {
            symbol: spec_symbol(&self.spec),
            exchange: match &self.spec {
                InstrumentSpec::Stock { exchange, .. } => exchange.clone(),
                InstrumentSpec::Future(_)
                | InstrumentSpec::Index(_)
                | InstrumentSpec::Contract(_) => None,
            },
            bar_size: self.series.bar_size(),
        }
    }

    /// Anfrage für ein neues Fenster mit demselben Chart.
    pub fn request(&self) -> (InstrumentSpec, Option<String>, BarSize) {
        (
            self.spec.clone(),
            self.month.clone(),
            self.series.bar_size(),
        )
    }

    /// `true`, wenn im Fenster gewechselt werden kann: Worker läuft, kein
    /// Mitschnitt. Ein beendeter Worker bestätigte keinen Wechsel mehr.
    pub fn can_switch(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.is_finished())
            && self.record.is_none()
            && self.stopped.is_none()
    }

    /// Schaltet Vor-/Nachbörse (`ETH`) um; nur wenn der Chart eine betroffene
    /// Intraday-Aktie (oder noch nicht aufgelöstes Aktiensymbol) ist, wird der
    /// Worker umgeschaltet und der leere neue Chart zurückgegeben.
    pub fn set_extended_hours(&mut self, on: bool) -> Option<Chart> {
        if self.record.is_some() || self.extended_hours == on {
            return None;
        }
        self.extended_hours = on;
        if self.spec.is_early() || !self.can_switch() || self.series.bar_size().is_dated() {
            return None;
        }
        if self
            .instrument
            .as_ref()
            .is_some_and(|i| !i.supports_us_eth())
        {
            return None;
        }
        if self.instrument.is_none()
            && matches!(
                self.spec,
                InstrumentSpec::Future(_) | InstrumentSpec::Index(_)
            )
        {
            return None;
        }
        let (spec, month, bar_size) = (
            self.spec.clone(),
            self.month.clone(),
            self.series.bar_size(),
        );
        self.reset_for_switch(spec, month, bar_size)
    }

    /// Wechselt auf eine volle Instrument-Anfrage samt optionalem Kontraktmonat
    /// (behält die eigene Kerzengröße; z. B. beim Einschalten von Symbol-Sync).
    pub fn switch_to_spec(&mut self, spec: InstrumentSpec, month: Option<String>) -> Option<Chart> {
        if !self.can_switch() {
            return None;
        }
        let bar_size = self.series.bar_size();
        self.reset_for_switch(spec, month, bar_size)
    }

    /// Wechselt Symbol oder Kerzengröße und gibt den leeren neuen Chart
    /// zurück; `None`, wenn kein Wechsel geht ([`Self::can_switch`]). Ein
    /// neues Symbol nimmt bei Futures den vorderen Kontrakt.
    pub fn switch(&mut self, wish: Wish) -> Option<Chart> {
        if !self.can_switch() {
            return None;
        }
        let (spec, month, bar_size) = match wish {
            Wish::Symbol(symbol) => (
                InstrumentSpec::parse(&symbol, None),
                None,
                self.series.bar_size(),
            ),
            Wish::BarSize(b) => (self.spec.clone(), self.month.clone(), b),
            Wish::Listed { symbol, exchange } => (
                InstrumentSpec::parse(&symbol, exchange.as_deref()),
                None,
                self.series.bar_size(),
            ),
            // Betrifft die Watchlist, nicht den Chart; eine Formel ersetzt
            // den Live-Chart ([`crate::pane::Pane::switch`]).
            Wish::Group(_) | Wish::Raster(_) | Wish::Indicator(_) | Wish::Formula(_) => {
                return None;
            }
        };
        self.reset_for_switch(spec, month, bar_size)
    }

    fn reset_for_switch(
        &mut self,
        spec: InstrumentSpec,
        month: Option<String>,
        bar_size: BarSize,
    ) -> Option<Chart> {
        self.generation += 1;
        // Die fortlaufende Reihe bleibt, solange es eine Futures-Wurzel ohne
        // Monat ist; ein anderes Ziel schaltet sie ab.
        self.continuous &= fits_continuous(&spec, month.as_deref());
        let continuous = self.continuous && self.record.is_none();
        self.worker.as_ref()?.switch(Switch {
            generation: self.generation,
            spec: spec.clone(),
            month: month.clone(),
            bar_size,
            extended_hours: self.extended_hours(),
            continuous,
        });
        self.series_key = None;
        self.own_from = None;
        self.rolls.clear();
        self.series = LiveSeries::new(bar_size);
        self.status = Status::Loading;
        self.instrument = None;
        self.premarket = None;
        self.rejected = 0;
        self.gaps.clear();
        self.epoch = None;
        self.awaiting = Some(self.generation);
        self.spec = spec;
        self.month = month;
        self.clock = Stopwatch::new(Instant::now());
        self.older = Older::default();
        self.ib_covered_at = None;
        self.clear_weekend_state();
        self.refresh_label();
        Some(self.empty_chart())
    }

    fn clear_weekend_state(&mut self) {
        self.weekend_bars.clear();
        self.weekend_info = None;
        self.weekend_from = None;
    }

    /// Baut `chart.bars` aus der reinen IB-Reihe und einer aktiven
    /// Wochenendüberlagerung zusammen. Sobald IB nach dem Wochenende eine neue
    /// Kerze liefert, verschwindet die Überlagerung von selbst.
    fn sync_display_bars(&mut self, chart: &mut Chart) {
        if self.status == Status::NoData {
            self.clear_weekend_state();
            chart.bars.clear();
            return;
        }
        if self.record.is_some() {
            self.clear_weekend_state();
            chart.bars = self.series.bars().to_vec();
            return;
        }
        let window = self.weekend_info.as_ref().map(|i| i.window);
        let (bars, from) = compose_bars(self.series.bars(), &self.weekend_bars, window);
        chart.bars = bars;
        self.weekend_from = from;
        if from.is_none()
            && let Some(info) = &self.weekend_info
            && self
                .series
                .bars()
                .last()
                .is_some_and(|b| b.time >= info.window.start)
        {
            self.weekend_bars.clear();
            self.weekend_info = None;
        }
    }

    /// Nur ein aufgelöster Live-Chart darf zusätzliche Kurse übernehmen.
    fn overlay_instrument(&self) -> Option<&Instrument> {
        if self.record.is_some()
            || self.spec.is_early()
            || self.stopped.is_some()
            || self.awaiting.is_some()
            || self.status == Status::NoData
        {
            return None;
        }
        self.instrument.as_ref()
    }

    pub fn premarket_instrument(&self) -> Option<&Instrument> {
        self.overlay_instrument().filter(|i| i.supports_us_eth())
    }

    pub fn premarket(&self) -> Option<f64> {
        self.premarket
    }

    /// Ein Quellenwechsel entfernt auch bereits gezeichnete HL-Kerzen.
    /// Spätere Änderungen der Preislinie brauchen keine neuen Indikatoren.
    pub fn set_premarket(
        &mut self,
        price: Option<f64>,
        chart: &mut Chart,
        nav: &mut Navigator,
    ) -> Applied {
        if self.premarket == price {
            return Applied::default();
        }
        let title = self.premarket.is_some() != price.is_some();
        self.premarket = price;
        if title {
            log::info!(
                "{}: IB-Vorbörse {}",
                self.label,
                if price.is_some() { "aktiv" } else { "beendet" }
            );
            if price.is_some() {
                let cleared = self.clear_weekend(chart, nav);
                if cleared.data.is_some() {
                    return cleared;
                }
            }
            chart.title = self.title();
        }
        Applied {
            title,
            frame: true,
            ..Applied::default()
        }
    }

    /// Bis wann die Kerzen von IB den Handel sicher abdecken: bei stehender
    /// Verbindung bis `now`, sonst bis zu den letzten Daten; `None` ohne
    /// Kerzen.
    pub fn covered_until(&self, now: i64) -> Option<i64> {
        if self.status == Status::Live && self.series.session() > 0 {
            return Some(now);
        }
        self.ib_covered_at
    }

    /// Beschreibung dieses Charts für den Wochenend-Worker.
    pub fn chart_watch(&self, chart: u64) -> Option<ChartWatch> {
        if self.premarket.is_some() {
            return None;
        }
        let instrument = self.overlay_instrument()?.clone();
        Some(ChartWatch {
            chart,
            generation: self.generation,
            instrument,
            bar_size: self.series.bar_size(),
            last_ib_bar: self.series.bars().last().copied(),
            ib_covered_at: self.ib_covered_at,
            ib_live: self.status == Status::Live && self.series.session() > 0,
            extended_hours: self.is_stock_eth_active(),
        })
    }

    /// `true`, wenn dieser Chart denselben vorderen Kontrakt ohne festen Monat
    /// anfragt wie `spec` (ohne Klonen).
    pub fn matches_front_spec(&self, spec: &InstrumentSpec) -> bool {
        self.month.is_none() && self.spec == *spec
    }

    /// Letzte reine IB-Kerze samt Abdeckungsnachweis für den Watchlist-Anker
    /// (`None` bei `1W`, leerer Reihe, `--record`, Wechsel oder „keine Daten“).
    pub fn quote_ref(&self) -> Option<QuoteRef> {
        if self.record.is_some()
            || self.spec.is_early()
            || self.stopped.is_some()
            || self.awaiting.is_some()
            || self.status == Status::NoData
        {
            return None;
        }
        let bar_size = self.series.bar_size();
        if bar_size == BarSize::W1 || self.is_stock_eth_active() {
            return None;
        }
        let instrument = self.instrument.clone()?;
        let bar = *self.series.bars().last()?;
        Some(QuoteRef {
            instrument,
            bar,
            bar_size,
            ib_covered_at: self.ib_covered_at,
            ib_live: self.status == Status::Live && self.series.session() > 0,
        })
    }

    /// Zeitstempel der ersten angezeigten Wochenendkerze (für die Tönung im Plot).
    pub fn weekend_from(&self) -> Option<i64> {
        self.weekend_from
    }

    /// Entfernt eine laufende Wochenendüberlagerung sofort (z. B. beim
    /// Ausschalten im Einstellungsmenü).
    pub fn clear_weekend(&mut self, chart: &mut Chart, nav: &mut Navigator) -> Applied {
        if self.weekend_info.is_none()
            && self.weekend_bars.is_empty()
            && self.weekend_from.is_none()
        {
            return Applied::default();
        }
        let mark = nav.mark(&chart.bars);
        self.clear_weekend_state();
        self.sync_display_bars(chart);
        nav.restore(&chart.bars, mark);
        chart.title = self.title();
        Applied {
            title: true,
            data: Some(Change::Full),
            frame: true,
            kept: false,
        }
    }

    /// Übernimmt ein Ereignis des Wochenend-Workers (Hyperliquid) ausschließlich
    /// in die Anzeige (`chart.bars`), niemals in `self.series`.
    pub fn apply_weekend(
        &mut self,
        event: WeekendEvent,
        chart: &mut Chart,
        nav: &mut Navigator,
    ) -> Applied {
        if self.premarket.is_some()
            || self.spec.is_early()
            || self.stopped.is_some()
            || self.record.is_some()
            || self.awaiting.is_some()
            || self.status == Status::NoData
        {
            return Applied::default();
        }
        match event {
            WeekendEvent::ChartSnapshot {
                generation,
                info,
                bars,
                ..
            } => {
                if generation != self.generation {
                    return Applied::default();
                }
                if self
                    .series
                    .bars()
                    .last()
                    .is_some_and(|b| b.time >= info.window.start)
                {
                    return Applied::default();
                }
                let mark = nav.mark(&chart.bars);
                self.weekend_info = Some(info);
                self.weekend_bars = bars;
                self.sync_display_bars(chart);
                nav.restore(&chart.bars, mark);
                chart.title = self.title();
                Applied {
                    title: true,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            WeekendEvent::ChartUpdate {
                generation,
                bar,
                stale,
                ..
            } => {
                if generation != self.generation {
                    return Applied::default();
                }
                let Some(info) = self.weekend_info.as_mut() else {
                    return Applied::default();
                };
                let window = info.window;
                let stale_changed = info.stale != stale;
                info.stale = stale;
                let Some(last_ib) = self.series.bars().last().map(|b| b.time) else {
                    return Applied::default();
                };
                if last_ib >= window.start || bar.time <= last_ib || bar.time >= window.end {
                    if stale_changed {
                        chart.title = self.title();
                        return Applied {
                            title: true,
                            data: None,
                            frame: true,
                            kept: false,
                        };
                    }
                    return Applied::default();
                }
                let mark = nav.mark(&chart.bars);
                let in_sync =
                    chart.bars.len() == self.series.bars().len() + self.weekend_bars.len();
                if let Some(last) = self.weekend_bars.last_mut()
                    && last.time == bar.time
                {
                    if *last == bar && !stale_changed {
                        return Applied::default();
                    }
                    *last = bar;
                    if in_sync && chart.bars.last().is_some_and(|b| b.time == bar.time) {
                        if let Some(tail) = chart.bars.last_mut() {
                            *tail = bar;
                        }
                        nav.restore(&chart.bars, mark);
                        if stale_changed {
                            chart.title = self.title();
                        }
                        return Applied {
                            title: stale_changed,
                            data: Some(Change::LastBar),
                            frame: true,
                            kept: false,
                        };
                    }
                } else if self.weekend_bars.last().is_none_or(|b| b.time < bar.time) {
                    let was_empty = self.weekend_from.is_none();
                    self.weekend_bars.push(bar);
                    if in_sync && chart.bars.last().is_some_and(|b| b.time < bar.time) {
                        chart.bars.push(bar);
                        self.weekend_from.get_or_insert(bar.time);
                        nav.restore(&chart.bars, mark);
                        let title = was_empty || stale_changed;
                        if title {
                            chart.title = self.title();
                        }
                        return Applied {
                            title,
                            data: Some(Change::Appended),
                            frame: true,
                            kept: false,
                        };
                    }
                } else {
                    match self
                        .weekend_bars
                        .binary_search_by_key(&bar.time, |b| b.time)
                    {
                        Ok(i) => self.weekend_bars[i] = bar,
                        Err(i) => self.weekend_bars.insert(i, bar),
                    }
                }
                self.sync_display_bars(chart);
                nav.restore(&chart.bars, mark);
                chart.title = self.title();
                Applied {
                    title: true,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            WeekendEvent::ChartClear { generation, .. } => {
                if generation != self.generation {
                    return Applied::default();
                }
                self.clear_weekend(chart, nav)
            }
            WeekendEvent::Quotes(_) | WeekendEvent::ActiveCoins(_) => Applied::default(),
        }
    }

    /// Erst nach dem ersten Snapshot. Cache allein, Mitschnitte und
    /// ausstehende oder bereits beantwortete Anfragen bleiben außen vor.
    fn older_before(&self) -> Option<i64> {
        if self.record.is_some()
            || self.stopped.is_some()
            || self.awaiting.is_some()
            || self.series.session() == 0
            || self.older.pending.is_some()
            || self.epoch.is_none()
            || (self.continuous() && self.series_key.is_none())
        {
            return None;
        }
        let before = self.series.bars().first()?.time;
        (self.older.end != Some(before)).then_some(before)
    }

    /// Tages- und Wochencharts von Aktien, ETFs und Indizes laden auch
    /// ohne Scrollen. Intraday und Futures bleiben bedarfsgesteuert.
    pub fn auto_older_at(&self) -> Option<Instant> {
        if !self.series.bar_size().is_dated()
            || !matches!(self.status, Status::Live | Status::Delayed)
            || self.instrument.as_ref()?.kind == InstrumentKind::Future
        {
            return None;
        }
        self.older_before()?;
        self.older.auto_at
    }

    /// Hinweis neben dem Chartnamen, solange die erste Kerze sichtbar ist.
    pub fn history_hint(&self, chart: &Chart, nav: &Navigator) -> Option<String> {
        if !self.series.bar_size().is_dated()
            || self.instrument.as_ref()?.kind == InstrumentKind::Future
            || !nav.view()?.drawn_range(chart.bars.len()).contains(&0)
        {
            return None;
        }
        let first = chart.bars.first()?.time;
        if self.older.end == Some(first) {
            let date = chart
                .time_zone
                .to_datetime(Timestamp::from_second(first).ok()?);
            let unit = if chart.bar_size == BarSize::W1 {
                "Woche vom "
            } else {
                ""
            };
            Some(format!("TWS ab {unit}{}", date.strftime("%d.%m.%Y")))
        } else if self.older.pending == Some(first) {
            Some("Lade Historie …".into())
        } else {
            self.older.retry.map(|_| "Historie pausiert".into())
        }
    }

    /// Ein Block vor der ersten Kerze, beim Scrollen oder im Hintergrund.
    pub fn older_request(&mut self, chart: u64, wanted: bool) -> Option<OlderRequest> {
        if !wanted || self.older.retry.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let before = self.older_before()?;
        let instrument = self.instrument.clone()?;
        let epoch = self.epoch?;
        let bar_size = self.series.bar_size();
        let use_rth = use_rth_for(&instrument, bar_size, self.extended_hours());
        self.older.pending = Some(before);
        Some(OlderRequest {
            chart,
            generation: self.generation,
            instrument,
            bar_size,
            use_rth,
            before,
            epoch,
            series: self.series_key,
        })
    }

    /// Antwort auf [`Self::older_request`]: ältere Kerzen vor die Reihe,
    /// die Ansicht bleibt bei ihren Kerzen. Eine Antwort für eine andere
    /// Reihe (Wechsel, ersetzt) gilt nicht.
    pub fn older(&mut self, answer: OlderBars, chart: &mut Chart, nav: &mut Navigator) -> Applied {
        if self.stopped.is_some()
            || answer.generation != self.generation
            || self.instrument.as_ref().map(|i| i.con_id) != Some(answer.con_id)
            || self.older.pending != Some(answer.before)
        {
            return Applied::default();
        }
        // Geladen für eine Reihe, die inzwischen verworfen ist (andere
        // Kette): nicht vor die gezeigte (Codex R3). Später neu.
        if self.epoch != Some(answer.epoch) {
            log::info!("Ältere Kerzen einer verworfenen Reihe übergangen");
            self.older.pending = None;
            self.older.failed();
            return Applied::default();
        }
        // Beginnt die Reihe inzwischen später, bliebe eine Lücke (Gemini
        // Schneller R1); mit [`Self::older_request`] wieder ab ihrem Anfang.
        if self
            .series
            .bars()
            .first()
            .is_none_or(|b| b.time > answer.before)
        {
            self.older.pending = None;
            return Applied::default();
        }
        self.older.pending = None;
        let bars = match answer.outcome {
            OlderOutcome::Bars(bars) => bars,
            OlderOutcome::End => {
                self.older.end = Some(answer.before);
                // Am Ende alle bekannten Rolls, auch der ohne Vergleich, an
                // dem die Historie endet (Codex R3).
                if self.series_key.is_some_and(|k| k.continuous)
                    && !answer.rolls.is_empty()
                    && self.rolls != answer.rolls
                {
                    self.rolls = answer.rolls;
                    return Applied {
                        frame: true,
                        ..Applied::default()
                    };
                }
                return Applied {
                    frame: self.series.bar_size().is_dated(),
                    ..Applied::default()
                };
            }
            OlderOutcome::Failed(_) => {
                self.older.failed();
                return Applied {
                    frame: self.series.bar_size().is_dated(),
                    ..Applied::default()
                };
            }
        };
        let mark = nav.mark(&chart.bars);
        match self.series.prepend(bars) {
            Ok(0) => Applied::default(),
            Ok(_) => {
                self.older.ready();
                // Die Antwort nennt alle Rolls der Reihe (Codex R2).
                if self.series_key.is_some_and(|k| k.continuous) {
                    self.rolls = answer.rolls;
                }
                self.sync_display_bars(chart);
                self.gaps = self.series.gaps();
                nav.restore(&chart.bars, mark);
                Applied {
                    title: false,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            Err(e) => {
                log::warn!("Ältere Kerzen verworfen: {e}");
                self.older.failed();
                Applied::default()
            }
        }
    }

    /// Misst den Start ab `since` statt ab Programmstart (Wechsel-Bench).
    pub fn with_clock(mut self, since: Instant) -> Live {
        self.clock = Stopwatch::new(since);
        self
    }

    /// Marken des laufenden Starts oder Wechsels.
    pub fn stopwatch(&self) -> &Stopwatch {
        &self.clock
    }

    /// Das Fenster hat ein Bild gezeichnet; mit Kerzen gilt die Marke
    /// „im Bild“ des laufenden Starts oder Wechsels.
    pub fn frame_drawn(&mut self, with_bars: bool) {
        if with_bars && let Some(t) = self.clock.mark(|c| &mut c.drawn) {
            log::info!("{}: Kerzen im Bild nach {}", self.what(), timing::ms(t));
        }
    }

    /// „Start“ oder „Wechsel n“ für das Log.
    fn what(&self) -> String {
        if self.generation == 0 {
            format!("Start {}", self.label)
        } else {
            format!("Wechsel {} {}", self.generation, self.label)
        }
    }

    /// Setzt nach einem Ereignis die Marken der Stoppuhr.
    fn time(&mut self, source: Option<Source>, confirmed: bool) {
        if confirmed && let Some(t) = self.clock.mark(|c| &mut c.switched) {
            log::info!("{}: übernommen nach {}", self.what(), timing::ms(t));
        }
        if self.awaiting.is_some() {
            return;
        }
        match source {
            Some(Source::Cache) if !self.series.bars().is_empty() => {
                if let Some(t) = self.clock.mark(|c| &mut c.cached) {
                    log::info!(
                        "{}: {} Kerzen aus dem Cache nach {}",
                        self.what(),
                        self.series.bars().len(),
                        timing::ms(t)
                    );
                }
            }
            Some(Source::Tws) if self.series.session() > 0 => {
                if let Some(t) = self.clock.mark(|c| &mut c.snapshot) {
                    log::info!(
                        "{}: Snapshot mit {} Kerzen nach {}",
                        self.what(),
                        self.series.bars().len(),
                        timing::ms(t)
                    );
                }
            }
            _ => {}
        }
        if self.status == Status::Live
            && let Some(t) = self.clock.mark(|c| &mut c.live)
        {
            log::info!("{}: live nach {}", self.what(), timing::ms(t));
        }
    }

    /// Leerer Chart, bis das Instrument aufgelöst ist. Der Tick 0,01 und
    /// UTC gelten nur bis dahin; Kerzen kommen erst danach.
    pub fn empty_chart(&self) -> Chart {
        Chart {
            title: self.title(),
            bars: Vec::new(),
            min_tick: 0.01,
            time_zone: TimeZone::UTC,
            bar_size: self.series.bar_size(),
            kind: kw_core::InstrumentKind::Stock,
        }
    }

    pub fn set_worker(&mut self, worker: Worker) {
        self.worker = Some(worker);
    }

    /// IB-Fehler, die Handeln des Nutzers verlangen und auch während einer
    /// aktiven Wochenendüberlagerung sichtbar bleiben müssen.
    fn actionable_ib_status(&self) -> Option<String> {
        if self.disconnected {
            return Some("nicht verbunden".into());
        }
        matches!(
            self.status,
            Status::NoPermission
                | Status::UnknownContract
                | Status::ClientIdInUse
                | Status::ClientIdWait { .. }
                | Status::CompetingSession { .. }
        )
        .then(|| self.status.text())
    }

    pub fn title(&self) -> String {
        if self.premarket.is_some() {
            let status = self
                .actionable_ib_status()
                .map_or_else(String::new, |s| format!(" – {s}"));
            return format!("kerzen-watch – {} – IB Vorbörse{status}", self.label);
        }
        if let Some(info) = self
            .weekend_info
            .as_ref()
            .filter(|_| self.weekend_from.is_some())
        {
            let basis = match (info.kind, info.anchor.basis_percent()) {
                (MatchKind::Direct | MatchKind::Future, Some(b)) => {
                    format!(", Basis {b:+.2}%")
                }
                _ => String::new(),
            };
            let stale = if info.stale { ", veraltet" } else { "" };
            let ib = self
                .actionable_ib_status()
                .map_or_else(String::new, |s| format!(" – IB: {s}"));
            return format!(
                "kerzen-watch – {} – Wochenende ({}{basis}{stale}){ib}",
                self.label, info.coin
            );
        }
        if self.disconnected {
            return format!(
                "kerzen-watch · {} · Interactive Brokers nicht verbunden",
                self.label
            );
        }
        format!("kerzen-watch – {} – {}", self.label, self.status.text())
    }

    /// Name des Charts ohne Kerzengröße, etwa `SPY` oder nach der
    /// Auflösung `ESZ6`: steht in jeder Zelle eines Rasters.
    pub fn name(&self) -> &str {
        self.label.rsplit_once(' ').map_or(&self.label, |(n, _)| n)
    }

    /// Text im Bild: der Zustand, außer bei „live“; am Wochenende der aktive
    /// Hyperliquid-Markt (plus handlungsbedürftige IB-Fehler).
    pub fn overlay_text(&self) -> Option<String> {
        if let Some(price) = self.premarket {
            let tick = self
                .instrument
                .as_ref()
                .and_then(|i| kw_core::Tick::of(i.min_tick));
            let text = kw_core::crosshair::price_format_exact(price, tick).text(price);
            let status = self
                .actionable_ib_status()
                .map_or_else(String::new, |s| format!(" · {s}"));
            return Some(format!("IB Vorbörse · {text}{status}"));
        }
        if let Some(info) = self
            .weekend_info
            .as_ref()
            .filter(|_| self.weekend_from.is_some())
        {
            let stale = if info.stale { " · veraltet" } else { "" };
            let ib = self
                .actionable_ib_status()
                .map_or_else(String::new, |s| format!(" · IB: {s}"));
            return Some(format!("Wochenende · {}{stale}{ib}", info.coin));
        }
        if self.disconnected {
            let Some(last) = self.series.bars().last() else {
                return Some(if self.record.is_some() {
                    "Interactive Brokers nicht verbunden".into()
                } else {
                    format!(
                        "Interactive Brokers nicht verbunden\nKeine gespeicherten Kerzen für {}",
                        self.series.bar_size().label()
                    )
                });
            };
            let zone = self
                .instrument
                .as_ref()
                .and_then(Instrument::exchange_time_zone)
                .unwrap_or(TimeZone::UTC);
            let format = if self.series.bar_size().is_dated() {
                "%d.%m.%Y"
            } else {
                "%d.%m.%Y %H:%M %Z"
            };
            let detail = Timestamp::from_second(last.time)
                .map(|t| {
                    format!(
                        "Letzte Kerze {}",
                        t.to_zoned_datetime(zone).strftime(format)
                    )
                })
                .unwrap_or_else(|_| "Gespeicherte Kurse".into());
            return Some(format!("IBKR offline\n{detail}"));
        }
        if self.status == Status::Loading && !self.series.bars().is_empty() {
            return Some("Kurse werden aktualisiert".into());
        }
        (self.status != Status::Live).then(|| self.status.text())
    }

    pub fn disconnected(&self) -> bool {
        self.disconnected
    }

    /// Für den leeren Chart darf die Watchlist einen Einzelkurs ergänzen.
    /// Sie kennt nur den vorderen Kontrakt, keinen fest gewählten Monat.
    pub fn needs_offline_price(&self) -> bool {
        self.disconnected
            && self.record.is_none()
            && self.month.is_none()
            && self.weekend_info.is_none()
            && self.series.bars().is_empty()
    }

    /// Zustand der Verbindung des Charts.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Das aufgelöste Instrument; `None` bis zur Auflösung.
    pub fn instrument(&self) -> Option<&kw_core::Instrument> {
        self.instrument.as_ref()
    }

    pub fn gaps(&self) -> &[i64] {
        &self.gaps
    }

    /// Übernimmt ein Ereignis des Workers in Chart und Ansicht, angekommen
    /// jetzt ([`Self::apply_at`]).
    pub fn apply(&mut self, event: LiveEvent, chart: &mut Chart, nav: &mut Navigator) -> Applied {
        self.apply_at(event, chart, nav, Timestamp::now().as_second())
    }

    /// Wie [`Self::apply`] für ein Ereignis, das zur Zeit `now`
    /// (Unix-Sekunden) ankam: Neue IB-Kerzen belegen bis dahin die Reihe
    /// (`ib_covered_at`, Nachweis des Wochenend-Ankers).
    pub fn apply_at(
        &mut self,
        event: LiveEvent,
        chart: &mut Chart,
        nav: &mut Navigator,
        now: i64,
    ) -> Applied {
        let source = match &event {
            LiveEvent::Cached { .. } => Some(Source::Cache),
            LiveEvent::Snapshot { .. } => Some(Source::Tws),
            _ => None,
        };
        let confirmed = matches!(
            (&event, self.awaiting),
            (LiveEvent::Switched { generation }, Some(g)) if *generation == g
        );
        let applied = self.apply_event(event, chart, nav, now);
        if self.stopped.is_none() {
            self.time(source, confirmed);
        }
        applied
    }

    fn apply_event(
        &mut self,
        event: LiveEvent,
        chart: &mut Chart,
        nav: &mut Navigator,
        now: i64,
    ) -> Applied {
        if self.stopped.is_some() {
            return Applied::default();
        }
        if let Some(generation) = self.awaiting {
            if event == (LiveEvent::Switched { generation }) {
                self.awaiting = None;
            }
            return Applied::default();
        }
        match event {
            // Ein älterer Wechsel; Ereignisse danach kamen schon.
            LiveEvent::Switched { .. } => Applied::default(),
            // Die Reihe des Starts bzw. Wechsels: Sie geht dem Nachladen
            // mit; lehnt der Worker die fortlaufende ab (Kette unbrauchbar),
            // heißt der Chart wie der Kontrakt.
            LiveEvent::Series { key, own_from } => {
                if self.series_key == Some(key) && self.own_from == own_from {
                    return Applied::default();
                }
                self.series_key = Some(key);
                self.own_from = own_from;
                if !key.continuous {
                    self.rolls.clear();
                }
                self.refresh_label();
                chart.title = self.title();
                Applied {
                    title: true,
                    frame: true,
                    ..Applied::default()
                }
            }
            // Die ganze Liste der bekannten Rolls.
            LiveEvent::Rolls(marks) => {
                if self.rolls == marks {
                    return Applied::default();
                }
                self.rolls = marks;
                Applied {
                    frame: true,
                    ..Applied::default()
                }
            }
            LiveEvent::Instrument(instrument) => {
                // Ein anderer Kontrakt (neu aufgelöst, weil die TWS den
                // gemerkten nicht mehr kannte) hat eine andere Reihe: Die
                // bisherige gilt nicht (Codex Leistung R1).
                if self
                    .instrument
                    .as_ref()
                    .is_some_and(|old| old.con_id != instrument.con_id)
                {
                    log::info!("Anderer Kontrakt, Reihe beginnt neu");
                    self.premarket = None;
                    self.series = LiveSeries::new(self.series.bar_size());
                    self.older = Older::default();
                    self.ib_covered_at = None;
                    self.clear_weekend_state();
                    chart.bars.clear();
                    self.gaps.clear();
                    self.rejected = 0;
                    self.epoch = None;
                    // Reihe und Rolls meldet der Worker für den neuen neu.
                    self.series_key = None;
                    self.own_from = None;
                    self.rolls.clear();
                }
                chart.min_tick = instrument.min_tick;
                chart.kind = instrument.kind;
                chart.time_zone = instrument.exchange_time_zone().unwrap_or_else(|| {
                    log::warn!(
                        "Zeitzone {:?} unbekannt, Zeitachse in UTC",
                        instrument.time_zone
                    );
                    TimeZone::UTC
                });
                nav.set_min_tick(&chart.bars, instrument.min_tick);
                self.instrument = Some(*instrument);
                self.refresh_label();
                chart.title = self.title();
                Applied {
                    title: true,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            LiveEvent::Status(status) => {
                if status == self.status {
                    return Applied::default();
                }
                let was_disconnected = self.disconnected;
                self.disconnected = matches!(status, Status::Disconnected { .. })
                    || (was_disconnected && status == Status::Loading);
                self.status = status;
                // Der Countdown läuft im Worker weiter. Der Hinweis bleibt
                // zwischen den Versuchen gleich und braucht kein neues Bild.
                if was_disconnected && self.disconnected {
                    return Applied::default();
                }
                // „keine Daten“: leere Fläche mit Leerhinweis (Plan S5.3).
                let clear = status == Status::NoData
                    && (!chart.bars.is_empty() || self.weekend_info.is_some());
                if clear {
                    let mark = nav.mark(&chart.bars);
                    self.ib_covered_at = None;
                    self.clear_weekend_state();
                    chart.bars.clear();
                    self.gaps.clear();
                    nav.restore(&chart.bars, mark);
                }
                chart.title = self.title();
                Applied {
                    title: true,
                    data: clear.then_some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            LiveEvent::Cached {
                bars,
                epoch,
                saved_at,
            } => {
                // Nur bis zum ersten Snapshot.
                if self.series.session() > 0 {
                    return Applied::default();
                }
                let mark = nav.mark(&chart.bars);
                match LiveSeries::seeded(self.series.bar_size(), bars) {
                    Ok(series) => {
                        self.series = series;
                        self.epoch = Some(epoch);
                        self.ib_covered_at = saved_at;
                    }
                    Err(e) => {
                        log::warn!("Cache verworfen: {e}");
                        return Applied::default();
                    }
                }
                let had_weekend = self.weekend_from.is_some();
                self.sync_display_bars(chart);
                self.gaps = self.series.gaps();
                nav.restore(&chart.bars, mark);
                let title = had_weekend != self.weekend_from.is_some();
                if title {
                    chart.title = self.title();
                }
                Applied {
                    title,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            LiveEvent::Snapshot {
                session,
                span,
                bars,
                rejected,
                epoch,
            } => {
                let mark = nav.mark(&chart.bars);
                // Der erste Snapshot enthält die ganze Reihe des Streams und
                // ersetzt, was der Cache vorab zeigte; ein späterer nur, wenn
                // die Reihe seither verworfen wurde (andere Epoche, Codex
                // Leistung R1, R2).
                let replace = self.series.session() == 0 || self.epoch != Some(epoch);
                let result = if replace && session >= self.series.session() {
                    // Neue Reihe nur aus dem Snapshot.
                    let mut fresh = LiveSeries::new(self.series.bar_size());
                    fresh.snapshot(session, span, bars).map(|_| {
                        self.series = fresh;
                        self.epoch = Some(epoch);
                        self.older = Older::default();
                        true
                    })
                } else {
                    self.series.snapshot(session, span, bars)
                };
                let mut kept = false;
                if result.is_ok() {
                    self.older.ready();
                    self.ib_covered_at = Some(now);
                    let spec = self.chart_spec();
                    let continuous = self.continuous();
                    if self.kept.as_ref() != Some(&spec) || self.kept_continuous != continuous {
                        self.kept = Some(spec);
                        self.kept_continuous = continuous;
                        kept = true;
                    }
                    self.rejected += u64::from(rejected);
                    if rejected > 0 {
                        log::warn!(
                            "Sitzung {session}: {rejected} Kerzen verletzten eine Prüfregel"
                        );
                    }
                }
                Applied {
                    kept,
                    ..self.merged(result, chart, nav, mark)
                }
            }
            LiveEvent::Rejected { session } => {
                // Wie `LiveSeries::update`: nur die Sitzung des Snapshots
                // (Gemini S5 R2).
                if session == self.series.session() && session > 0 {
                    self.rejected += 1;
                }
                Applied::default()
            }
            LiveEvent::Update { session, bar } => {
                let mark = nav.mark(&chart.bars);
                let had_weekend = self.weekend_from.is_some();
                // Die Kopie im Chart gleicht der Reihe, außer nach „keine
                // Daten“ (leere Fläche) oder bei aktiver Wochenendüberlagerung;
                // nur dann wird sie ganz neu gebaut.
                let synced = chart.bars.len() == self.series.bars().len() && !had_weekend;
                let edit = match self.series.apply_update(session, bar) {
                    Ok(Edit::Unchanged) => return Applied::default(),
                    Ok(edit) => edit,
                    Err(e) => {
                        log::warn!("Live-Daten verworfen: {e}");
                        return Applied::default();
                    }
                };
                self.ib_covered_at = Some(now);
                // Laufende Kerze ersetzt oder neue am Ende: an derselben
                // Stelle ändern statt die ganze Reihe zu kopieren.
                let last = self.series.bars().len() - 1;
                let change = match edit {
                    _ if !synced => {
                        self.sync_display_bars(chart);
                        Change::Full
                    }
                    Edit::Replaced(i) => {
                        chart.bars[i] = bar;
                        if i == last {
                            Change::LastBar
                        } else {
                            Change::Full
                        }
                    }
                    Edit::Inserted(i) => {
                        chart.bars.insert(i, bar);
                        if i == last {
                            Change::Appended
                        } else {
                            Change::Full
                        }
                    }
                    Edit::Unchanged => Change::Full,
                };
                if !self.series.holes().is_empty() {
                    self.gaps = self.series.gaps();
                }
                nav.restore(&chart.bars, mark);
                let title = had_weekend != self.weekend_from.is_some();
                if title {
                    chart.title = self.title();
                }
                Applied {
                    title,
                    data: Some(change),
                    frame: true,
                    kept: false,
                }
            }
        }
    }

    fn merged(
        &mut self,
        result: Result<bool, kw_core::Refused>,
        chart: &mut Chart,
        nav: &mut Navigator,
        mark: kw_core::ViewMark,
    ) -> Applied {
        match result {
            Ok(true) => {
                let had_weekend = self.weekend_from.is_some();
                self.sync_display_bars(chart);
                self.gaps = self.series.gaps();
                nav.restore(&chart.bars, mark);
                let title = had_weekend != self.weekend_from.is_some();
                if title {
                    chart.title = self.title();
                }
                Applied {
                    title,
                    data: Some(Change::Full),
                    frame: true,
                    kept: false,
                }
            }
            Ok(false) => Applied::default(),
            Err(e) => {
                log::warn!("Live-Daten verworfen: {e}");
                Applied::default()
            }
        }
    }

    /// Beendet den Worker ohne zu warten; danach nimmt die Reihe nichts
    /// mehr an. Für das Schließen des Fensters.
    pub fn stop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            worker.close();
        }
        self.stopped.get_or_insert_with(Timestamp::now);
    }

    /// [`Self::stop`] und bei `--record` den Zustand beim Schließen nach
    /// `schluss.txt` und die Reihe nach `chart.json`. Höchstens einmal
    /// wirksam; `Err`, wenn das Speichern scheiterte.
    pub fn close(&mut self) -> Result<(), String> {
        self.stop();
        let Some(dir) = self.record.take() else {
            return Ok(());
        };
        let closed = self.stopped.unwrap_or_else(Timestamp::now);
        let Some(fixture) = self.fixture(closed) else {
            log::warn!("Mitschnitt ohne Instrument, keine chart.json");
            return Ok(());
        };
        // Der Zustand ist seit `stop` eingefroren wie die Reihe.
        let closing = Closing {
            status: self.status.text(),
            at_ms: closed.as_millisecond(),
        };
        let path = dir.join(CLOSING_FILE);
        kw_ib::local::write_atomic(&path, closing.to_text().as_bytes()).map_err(|e| {
            format!(
                "Zustand beim Schließen nicht gespeichert ({}): {e}",
                path.display()
            )
        })?;
        save(&dir, &fixture)
    }

    /// Die Reihe des Charts im Schema von `kw-probe fetch`.
    pub fn fixture(&self, now: Timestamp) -> Option<Fixture> {
        let instrument = self.instrument.clone()?;
        let bar_size = self.series.bar_size();
        let rejected = self.rejected + self.series.rejected();
        Some(Fixture {
            schema_version: SCHEMA_VERSION,
            use_rth: use_rth_for(&instrument, bar_size, self.extended_hours()),
            instrument,
            bar_size,
            what_to_show: "TRADES".into(),
            requested_end: None,
            duration: default_duration(bar_size).to_string(),
            fetched_at: now.as_second(),
            rejected_bars: u32::try_from(rejected).unwrap_or(u32::MAX),
            bars: self.series.bars().to_vec(),
            schedule: None,
        })
    }

    /// Die Kerzen der Reihe (ohne Wochenendüberlagerung).
    pub fn series(&self) -> &[kw_core::Bar] {
        self.series.bars()
    }
}

fn save(dir: &Path, fixture: &Fixture) -> Result<(), String> {
    let path = dir.join("chart.json");
    match kw_ib::local::write_atomic(&path, fixture.to_json_pretty().as_bytes()) {
        Ok(()) => {
            log::info!(
                "Reihe des Charts gespeichert: {} Kerzen in {}",
                fixture.bars.len(),
                path.display()
            );
            Ok(())
        }
        Err(e) => Err(format!(
            "Reihe des Charts nicht gespeichert ({}): {e}",
            path.display()
        )),
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            log::error!("{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::{Bar, InstrumentKind, PlotRect, Span};

    fn instrument() -> Instrument {
        Instrument {
            con_id: 1,
            kind: InstrumentKind::Future,
            symbol: "TEST".into(),
            local_symbol: "TESTZ6".into(),
            exchange: "XCHG".into(),
            primary_exchange: None,
            trading_class: "TEST".into(),
            currency: "USD".into(),
            multiplier: Some(50.0),
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            contract_month: Some("202612".into()),
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close,
            volume: 0.0,
        }
    }

    const PLOT: PlotRect = PlotRect {
        x0: 0,
        y0: 0,
        width: 800,
        height: 400,
    };

    fn span(from: i64, to: i64) -> Span {
        Span { from, to }
    }

    fn setup() -> (Live, Chart, Navigator) {
        let live = Live::new("TEST", BarSize::M5, None);
        let chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        nav.layout(&chart.bars, PLOT, 1.0);
        (live, chart, nav)
    }

    /// Live mit Worker gegen einen Port ohne TWS; seine Ereignisse gehen
    /// ins Leere, der Test gibt sie selbst.
    fn with_worker(record: Option<PathBuf>) -> Live {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let hub = std::sync::Arc::new(kw_ib::hub::Hub::new(kw_ib::ib::Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        }));
        let request = kw_ib::worker::LiveRequest {
            spec: InstrumentSpec::parse("TEST", None),
            month: None,
            bar_size: BarSize::M5,
            extended_hours: false,
            continuous: false,
        };
        let mut live = Live::new("TEST", BarSize::M5, record);
        live.set_worker(Worker::start(hub, request, |_| true).unwrap());
        live
    }

    #[test]
    fn a_switch_starts_empty_and_drops_the_old_request() {
        let mut live = with_worker(None);
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let snapshot = |session| LiveEvent::Snapshot {
            session,
            span: span(300, 300 * 10),
            bars: (1..=10).map(|i| bar(300 * i, 10.0)).collect(),
            rejected: 0,
            epoch: 0,
        };
        live.apply(snapshot(1), &mut chart, &mut nav);
        assert_eq!(chart.bars.len(), 10);
        // Kerzengröße: gleiches Instrument, neuer leerer Chart.
        let mut chart = live.switch(Wish::BarSize(BarSize::M1)).unwrap();
        assert!(chart.bars.is_empty());
        assert_eq!(chart.title, "kerzen-watch – TEST 1m – lädt");
        assert_eq!(chart.bar_size, BarSize::M1);
        // Noch zur alten Anfrage: verworfen.
        for e in [
            snapshot(1),
            LiveEvent::Status(Status::Live),
            LiveEvent::Instrument(Box::new(instrument())),
        ] {
            assert_eq!(live.apply(e, &mut chart, &mut nav), Applied::default());
        }
        assert!(chart.bars.is_empty());
        assert_eq!(live.overlay_text().as_deref(), Some("lädt"));
        // Ein zweiter Wechsel vor der Bestätigung: erst seine zählt.
        let mut chart = live.switch(Wish::Symbol("VX".into())).unwrap();
        assert_eq!(chart.title, "kerzen-watch – VX 1m – lädt");
        let switched = |generation| LiveEvent::Switched { generation };
        live.apply(switched(1), &mut chart, &mut nav);
        live.apply(snapshot(2), &mut chart, &mut nav);
        assert!(chart.bars.is_empty());
        live.apply(switched(2), &mut chart, &mut nav);
        let a = live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert!(a.title && a.data.is_some());
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 1m – lädt");
        let bars: Vec<Bar> = (1..=10).map(|i| bar(60 * i, 10.0)).collect();
        live.apply(
            LiveEvent::Snapshot {
                session: 3,
                span: span(60, 600),
                bars,
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(chart.bars.len(), 10);
        assert_eq!(live.spec, InstrumentSpec::parse("VX", None));
    }

    #[test]
    fn offline_start_keeps_the_chart_and_hint_until_new_data_arrives() {
        let (mut live, mut chart, mut nav) = setup();
        let at = "2026-12-18T21:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_second();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let bars = vec![bar(at, 10.0)];
        live.apply(
            LiveEvent::Cached {
                bars: bars.clone(),
                epoch: 0,
                saved_at: Some(at + 300),
            },
            &mut chart,
            &mut nav,
        );
        assert!(!live.has_snapshot());
        assert!(!live.is_live_or_weekend());
        assert_eq!(live.kept(), None);
        let offline = |retry_in| LiveEvent::Status(Status::Disconnected { retry_in });
        live.apply(offline(4), &mut chart, &mut nav);
        assert!(chart.title.contains("Interactive Brokers nicht verbunden"));
        let hint = live.overlay_text().unwrap();
        assert!(hint.contains("IBKR offline"));
        assert!(!live.needs_offline_price());
        assert!(hint.contains("18.12.2026 15:00 CST"), "{hint}");
        for event in [offline(1), LiveEvent::Status(Status::Loading), offline(8)] {
            assert_eq!(live.apply(event, &mut chart, &mut nav), Applied::default());
            assert_eq!(live.overlay_text().as_deref(), Some(hint.as_str()));
            assert_eq!(chart.bars, bars);
            assert!(!live.is_live_or_weekend());
        }
        live.apply(
            LiveEvent::Snapshot {
                session: 4,
                span: span(at, at + 300),
                bars: vec![bar(at, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert!(live.is_live_or_weekend());
        assert_eq!(live.overlay_text(), None);
        assert_eq!(chart.bars, [bar(at, 10.5)]);
        live.apply(offline(2), &mut chart, &mut nav);
        assert!(!live.is_live_or_weekend());
        assert_eq!(chart.bars, [bar(at, 10.5)]);
        live.apply(
            LiveEvent::Status(Status::NoPermission),
            &mut chart,
            &mut nav,
        );
        assert_eq!(live.overlay_text().as_deref(), Some("keine Berechtigung"));
    }

    #[test]
    fn offline_without_cached_bars_names_the_missing_interval() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Status(Status::Disconnected { retry_in: 3 }),
            &mut chart,
            &mut nav,
        );
        assert!(chart.bars.is_empty());
        let text = live.overlay_text().unwrap();
        assert!(text.contains("Interactive Brokers nicht verbunden"));
        assert!(text.contains("Keine gespeicherten Kerzen für 5m"));
        assert!(live.needs_offline_price());
        live.month = Some("202703".to_owned());
        assert!(!live.needs_offline_price());
    }

    #[test]
    fn cached_bars_show_at_once_until_the_snapshot_completes_them() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        // Cache bis 1500; der Stream ergänzt ab 1200 bis 3000 und schickt
        // die ganze Reihe.
        let cached: Vec<Bar> = (1..=5).map(|i| bar(300 * i, 10.0)).collect();
        let a = live.apply(
            LiveEvent::Cached {
                bars: cached.clone(),
                epoch: 0,
                saved_at: None,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::Full));
        assert!(!a.kept, "Cache zählt nicht als geladen");
        assert_eq!(chart.bars, cached);
        assert_eq!(live.kept(), None);
        let merged: Vec<Bar> = (1..=10)
            .map(|i| bar(300 * i, if i < 4 { 10.0 } else { 11.0 }))
            .collect();
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(1200, 3000),
                bars: merged.clone(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.kept);
        assert_eq!(chart.bars, merged);
        assert_eq!(chart.bars[3].close, 11.0, "Snapshot gilt im Überlapp");
        assert!(live.gaps().is_empty());
        assert_eq!(live.series(), chart.bars);
        // Nach dem Snapshot zählt der Cache nicht mehr.
        let a = live.apply(
            LiveEvent::Cached {
                bars: cached,
                epoch: 0,
                saved_at: None,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(chart.bars.len(), 10);
    }

    #[test]
    fn a_replacing_snapshot_drops_what_the_cache_showed() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Cached {
                bars: (1..=5).map(|i| bar(300 * i, 10.0)).collect(),
                epoch: 0,
                saved_at: None,
            },
            &mut chart,
            &mut nav,
        );
        // Nach einem Split (Epoche 1): Snapshot ab 900 ersetzt alles, auch
        // 300 und 600.
        let fresh: Vec<Bar> = (3..=8).map(|i| bar(300 * i, 9.5)).collect();
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(900, 2400),
                bars: fresh.clone(),
                rejected: 0,
                epoch: 1,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::Full));
        assert_eq!(chart.bars, fresh);
        assert_eq!(live.series(), fresh);
        // Ein ersetzender Snapshot einer alten Sitzung bewirkt nichts.
        live.apply(
            LiveEvent::Snapshot {
                session: 2,
                span: span(900, 2400),
                bars: fresh.clone(),
                rejected: 0,
                epoch: 1,
            },
            &mut chart,
            &mut nav,
        );
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 300),
                bars: vec![bar(300, 1.0)],
                rejected: 0,
                epoch: 2,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, None);
        assert_eq!(chart.bars, fresh);
    }

    #[test]
    fn the_first_snapshot_replaces_the_preview_and_later_ones_keep_history() {
        // Codex Leistung R1: Was der Cache vorab zeigte, ersetzt der erste
        // Snapshot ganz; nach einem Neustart bleibt die Historie davor.
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Cached {
                bars: (1..=5).map(|i| bar(300 * i, 10.0)).collect(),
                epoch: 0,
                saved_at: None,
            },
            &mut chart,
            &mut nav,
        );
        let first: Vec<Bar> = (4..=6).map(|i| bar(300 * i, 10.5)).collect();
        let snapshot = |session, from: i64, bars: Vec<Bar>| LiveEvent::Snapshot {
            session,
            span: span(from, bars.last().unwrap().time),
            bars,
            rejected: 0,
            epoch: 0,
        };
        live.apply(snapshot(1, 1200, first.clone()), &mut chart, &mut nav);
        assert_eq!(chart.bars, first, "Vorschau ersetzt");
        // Neustart nach langer Pause: Der Snapshot beginnt später, die
        // Kerzen davor bleiben, dazwischen eine Lücke.
        let later: Vec<Bar> = (10..=12).map(|i| bar(300 * i, 10.5)).collect();
        live.apply(snapshot(2, 3000, later), &mut chart, &mut nav);
        assert_eq!(chart.bars.len(), 6);
        assert_eq!(chart.bars[0], first[0]);
        assert_eq!(live.gaps(), &[3000]);
    }

    /// Live für die Futures-Wurzel ES mit Worker gegen einen Port ohne TWS.
    fn es_with_worker(continuous: bool) -> Live {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let hub = std::sync::Arc::new(kw_ib::hub::Hub::new(kw_ib::ib::Endpoint {
            host: "127.0.0.1".into(),
            port,
            client_id: 81,
        }));
        let spec = InstrumentSpec::parse("ES", None);
        let mut live = Live::new("ES", BarSize::M5, None)
            .with_request(spec.clone(), None)
            .with_continuous(continuous);
        let request = kw_ib::worker::LiveRequest {
            spec,
            month: None,
            bar_size: BarSize::M5,
            extended_hours: false,
            continuous: live.continuous(),
        };
        live.set_worker(Worker::start(hub, request, |_| true).unwrap());
        live
    }

    fn roll(time: i64, to: &str, matched: bool) -> RollMark {
        RollMark {
            time,
            from: kw_core::ContractTag {
                con_id: 7,
                name: "ESZ5".into(),
            },
            to: kw_core::ContractTag {
                con_id: 1,
                name: to.into(),
            },
            offset: 4.0,
            compared_at: matched.then_some(time - 300),
            shift: 4.0,
        }
    }

    /// Fortlaufender ES-Chart nach dem Wechsel auf ihn, mit Instrument und
    /// gemeldeter Reihe; eigene Kerzen ab `own_from`. Gespeichert ist ES
    /// ohne den Schalter.
    fn continuous_es(own_from: i64) -> (Live, Chart, Navigator, SeriesKey) {
        let mut live = es_with_worker(false).with_kept(Some(ChartSpec {
            symbol: "ES".into(),
            exchange: None,
            bar_size: BarSize::M5,
        }));
        let mut chart = live.set_continuous(true).unwrap();
        let mut nav = Navigator::new(chart.min_tick);
        nav.layout(&chart.bars, PLOT, 1.0);
        let generation = live.generation();
        live.apply(LiveEvent::Switched { generation }, &mut chart, &mut nav);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let key = SeriesKey {
            con_id: 1,
            bar_size: BarSize::M5,
            hours: kw_ib::cache::SeriesHours::Full,
            continuous: true,
        };
        live.apply(
            LiveEvent::Series {
                key,
                own_from: Some(own_from),
            },
            &mut chart,
            &mut nav,
        );
        (live, chart, nav, key)
    }

    #[test]
    fn an_end_made_only_of_history_is_no_price_of_the_current_contract() {
        // Codex R3: Hat der aktuelle Kontrakt noch keine Kerze, endet die
        // Reihe mit der letzten zurückgerechneten des Vormonats. Sie gilt
        // nicht als Kurs, bis eine eigene kommt.
        let own_from = 300 * 400;
        let (mut live, mut chart, mut nav, _) = continuous_es(own_from);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, own_from),
                bars: (100..400).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(live.has_snapshot());
        assert!(!live.own_last(), "nur Historie");
        live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(own_from, 10.25),
            },
            &mut chart,
            &mut nav,
        );
        assert!(live.own_last(), "die erste eigene Kerze");
        // Rohe Reihen und Charts ohne Grenze: immer eigene.
        let (plain, ..) = setup();
        assert!(plain.own_last());
        live.stop();
    }

    #[test]
    fn older_bars_count_only_in_the_epoch_they_were_loaded_for() {
        // Codex R3: Ein anderer Chart fügte einen Vorgänger ein; der Hub
        // verwarf die Reihe, die Kerzen sind gegen die neue Kette gerechnet.
        let (mut live, mut chart, mut nav, _) = continuous_es(300 * 100);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, 300 * 400),
                bars: (100..=400).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 3,
            },
            &mut chart,
            &mut nav,
        );
        let r = live.older_request(1, true).unwrap();
        assert_eq!(r.epoch, 3);
        let older = |epoch, outcome| OlderBars {
            chart: 1,
            generation: r.generation,
            con_id: r.instrument.con_id,
            before: r.before,
            outcome,
            rolls: vec![roll(300 * 100, "TESTZ6", true)],
            epoch,
            took: Duration::ZERO,
        };
        let bars = || OlderOutcome::Bars((40..100).map(|i| bar(300 * i, 10.5)).collect());
        let a = live.older(older(4, bars()), &mut chart, &mut nav);
        assert_eq!(a, Applied::default());
        assert_eq!(live.series.bars().len(), 301, "nichts davor");
        assert!(live.rolls().is_empty());
        assert_eq!(live.older_request(1, true), None, "erst nach der Pause");
        live.stop();
    }

    #[test]
    fn the_end_of_the_history_brings_the_roll_without_comparison() {
        // Codex R3: Ohne gemeinsame Kerze endet die Historie am Roll; die
        // Antwort nennt ihn, ohne Versatz, damit er zu sehen ist.
        let (mut live, mut chart, mut nav, _) = continuous_es(300 * 100);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, 300 * 400),
                bars: (100..=400).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        let r = live.older_request(1, true).unwrap();
        let marks = vec![roll(300 * 100, "TESTZ6", false)];
        let a = live.older(
            OlderBars {
                chart: 1,
                generation: r.generation,
                con_id: r.instrument.con_id,
                before: r.before,
                outcome: OlderOutcome::End,
                rolls: marks.clone(),
                epoch: r.epoch,
                took: Duration::ZERO,
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.frame);
        assert_eq!(live.rolls(), &marks[..]);
        assert_eq!(live.series.bars().len(), 301, "kein Versatz erfunden");
        assert_eq!(live.older_request(1, true), None, "Anfang erreicht");
        live.stop();
    }

    #[test]
    fn the_saved_mode_is_the_one_that_loaded() {
        // Codex R3: Ein geladener fortlaufender ES-Chart wechselt auf einen
        // Ticker, der nicht lädt: gespeichert bleibt ES fortlaufend.
        let (mut live, mut chart, mut nav, _) = continuous_es(300 * 100);
        assert!(live.continuous());
        assert!(!live.saved_continuous(), "noch nicht geladen");
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, 300 * 400),
                bars: (100..=400).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.kept, "der Modus ist neu");
        assert!(live.saved_continuous());
        live.switch(Wish::Symbol("XYZQ".into())).unwrap();
        assert!(!live.continuous());
        assert_eq!(live.kept().unwrap().symbol, "ES");
        assert!(live.saved_continuous());
        live.stop();
        // Vorlage aus `zuletzt.txt`: der Modus, mit dem sie kam.
        let template = Live::new("ES", BarSize::M5, None)
            .with_request(InstrumentSpec::parse("ES", None), None)
            .with_continuous(true)
            .with_kept(Some(ChartSpec {
                symbol: "ES".into(),
                exchange: None,
                bar_size: BarSize::M5,
            }));
        assert!(template.saved_continuous());
    }

    #[test]
    fn a_futures_root_switches_to_the_continuous_series_and_keeps_its_rolls() {
        let mut live = es_with_worker(false);
        // Nur bei einer Futures-Wurzel ohne Monat; nie mit `--record`.
        assert_eq!(live.continuous_toggle(), Some(false));
        let mut chart = live.set_continuous(true).unwrap();
        let mut nav = Navigator::new(chart.min_tick);
        assert!(live.continuous());
        assert_eq!(live.continuous_toggle(), Some(true));
        assert_eq!(chart.title, "kerzen-watch – ES fortl. 5m – lädt");
        assert_eq!(live.set_continuous(true), None, "schon an");
        let generation = live.generation();
        live.apply(LiveEvent::Switched { generation }, &mut chart, &mut nav);
        // Das Instrument bleibt der aktuelle Kontrakt, der Name „fortl.“.
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert_eq!(live.name(), "ES fortl.");
        assert_eq!(live.instrument().unwrap().local_symbol, "TESTZ6");
        let key = SeriesKey {
            con_id: 1,
            bar_size: BarSize::M5,
            hours: kw_ib::cache::SeriesHours::Full,
            continuous: true,
        };
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, 300 * 400),
                bars: (100..=400).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        // Ohne gemeldete Reihe kein Nachladen.
        assert_eq!(live.older_request(1, true), None);
        let a = live.apply(
            LiveEvent::Series {
                key,
                own_from: Some(300 * 100),
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.title);
        assert_eq!(chart.title, "kerzen-watch – ES fortl. 5m – lädt");
        // Rolls: jede Meldung ersetzt die Liste.
        let first = vec![roll(300 * 200, "TESTZ6", true)];
        let a = live.apply(LiveEvent::Rolls(first.clone()), &mut chart, &mut nav);
        assert!(a.frame);
        assert_eq!(live.rolls(), &first[..]);
        let r = live.older_request(1, true).unwrap();
        assert_eq!(r.series, Some(key));
        // Die Antwort des Nachladens nennt alle Rolls der Reihe.
        let all = vec![
            roll(300 * 60, "ESZ5", false),
            roll(300 * 200, "TESTZ6", true),
        ];
        live.older(
            OlderBars {
                chart: 1,
                generation: r.generation,
                con_id: r.instrument.con_id,
                before: r.before,
                outcome: OlderOutcome::Bars((40..100).map(|i| bar(300 * i, 10.5)).collect()),
                rolls: all.clone(),
                epoch: r.epoch,
                took: Duration::ZERO,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(live.rolls(), &all[..]);
        // Ein anderer Kontrakt: Reihe und Rolls kommen neu.
        live.apply(
            LiveEvent::Instrument(Box::new(Instrument {
                con_id: 2,
                local_symbol: "TESTH7".into(),
                ..instrument()
            })),
            &mut chart,
            &mut nav,
        );
        assert!(live.rolls().is_empty());
        assert_eq!(live.series_key, None);
        // Lehnt der Worker die fortlaufende ab, heißt der Chart wie der
        // Kontrakt und zeigt keine Rolls.
        live.apply(
            LiveEvent::Series {
                key: SeriesKey {
                    continuous: false,
                    con_id: 2,
                    ..key
                },
                own_from: None,
            },
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Rolls(first.clone()), &mut chart, &mut nav);
        assert!(live.rolls().is_empty());
        assert_eq!(live.name(), "TESTH7");
        // Kerzengröße und andere Wurzel behalten den Schalter; er gilt im
        // Wechsel weiter, die Rolls beginnen leer.
        live.apply(LiveEvent::Rolls(first), &mut chart, &mut nav);
        let chart = live.switch(Wish::BarSize(BarSize::H1)).unwrap();
        assert_eq!(chart.title, "kerzen-watch – ES fortl. 1h – lädt");
        assert!(live.rolls.is_empty() && live.series_key.is_none());
        let chart = live.switch(Wish::Symbol("NQ".into())).unwrap();
        assert_eq!(chart.title, "kerzen-watch – NQ fortl. 1h – lädt");
        // Eine Aktie hat keinen Schalter und schaltet ihn ab; zurück auf
        // eine Wurzel ist der Kontrakt gemeint.
        let chart = live.switch(Wish::Symbol("SPY".into())).unwrap();
        assert_eq!(chart.title, "kerzen-watch – SPY 1h – lädt");
        assert_eq!(live.continuous_toggle(), None);
        assert!(!live.continuous());
        live.switch(Wish::Symbol("ES".into())).unwrap();
        assert_eq!(live.continuous_toggle(), Some(false));
        // Ein fester Monat oder `#conId` hat keinen.
        live.switch_to_spec(InstrumentSpec::parse("ES", None), Some("202612".into()))
            .unwrap();
        assert_eq!(live.continuous_toggle(), None);
        live.switch(Wish::Symbol("#756733".into())).unwrap();
        assert_eq!(live.continuous_toggle(), None);
        live.stop();
        // Gespeichert gestartet: gleich fortlaufend; mit `--record` nie.
        let mut started = es_with_worker(true);
        assert!(started.continuous());
        assert_eq!(started.name(), "ES fortl.");
        started.stop();
        let recorded = Live::new("ES", BarSize::M5, Some(PathBuf::from("/nirgends")))
            .with_request(InstrumentSpec::parse("ES", None), None)
            .with_continuous(true);
        assert!(!recorded.continuous());
        assert_eq!(recorded.continuous_toggle(), None);
    }

    #[test]
    fn history_retries_back_off_without_claiming_the_first_bar() {
        let mut older = Older::default();
        for delay in [10, 20, 40] {
            let now = Instant::now();
            older.failed();
            assert!(older.retry.unwrap() >= now + Duration::from_secs(delay));
            assert_eq!(older.auto_at, older.retry.filter(|_| delay < 40));
            assert_eq!(older.end, None);
        }
        older.ready();
        assert_eq!(older.failures, 0);
        assert_eq!(older.retry, None);
        assert!(older.auto_at.is_some());
    }

    #[test]
    fn older_bars_come_once_per_request_and_keep_the_view() {
        let (mut live, mut chart, mut nav) = setup();
        // Vor dem ersten Snapshot und ohne Instrument keine Anfrage.
        assert_eq!(live.older_request(1, true), None);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let bars: Vec<Bar> = (100..=400).map(|i| bar(300 * i, 10.0)).collect();
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300 * 100, 300 * 400),
                bars,
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(live.older_request(1, false), None, "nicht nah am Anfang");
        let r = live.older_request(1, true).unwrap();
        assert_eq!((r.chart, r.before, r.bar_size), (1, 300 * 100, BarSize::M5));
        assert_eq!(live.older_request(1, true), None, "eine zur Zeit");
        let answer = |before, outcome| OlderBars {
            chart: 1,
            generation: r.generation,
            con_id: r.instrument.con_id,
            before,
            outcome,
            rolls: Vec::new(),
            epoch: r.epoch,
            took: Duration::ZERO,
        };
        // Ebenso eine für den Kontrakt vor dem Verfall.
        let old_contract = OlderBars {
            con_id: r.instrument.con_id + 1,
            ..answer(r.before, OlderOutcome::End)
        };
        assert_eq!(
            live.older(old_contract, &mut chart, &mut nav),
            Applied::default()
        );
        assert_eq!(live.older.pending, Some(r.before), "die eigene steht aus");
        // Eine Antwort für einen anderen Anfang gilt nicht.
        let older: Vec<Bar> = (40..100).map(|i| bar(300 * i, 10.5)).collect();
        let stale = live.older(
            answer(300 * 50, OlderOutcome::Bars(older.clone())),
            &mut chart,
            &mut nav,
        );
        assert_eq!(stale, Applied::default());
        let last = *chart.bars.last().unwrap();
        let shown = nav.view().unwrap().drawn_range(chart.bars.len());
        let applied = live.older(
            answer(300 * 100, OlderOutcome::Bars(older)),
            &mut chart,
            &mut nav,
        );
        assert_eq!(applied.data, Some(Change::Full));
        assert_eq!(chart.bars.len(), 361);
        assert_eq!(chart.bars[0].time, 300 * 40);
        assert_eq!(*chart.bars.last().unwrap(), last);
        let now = nav.view().unwrap().drawn_range(chart.bars.len());
        assert_eq!(now.end, shown.end + 60, "dieselben Kerzen im Bild");
        // Anfang erreicht: keine Anfrage mehr für diesen Anfang.
        let r = live.older_request(1, true).unwrap();
        assert_eq!(r.before, 300 * 40);
        live.older(answer(300 * 40, OlderOutcome::End), &mut chart, &mut nav);
        assert_eq!(live.older_request(1, true), None);
        // Ein Fehler wartet ab; nach einem Wechsel beginnt alles neu.
        let mut live = with_worker(None);
        let mut chart = live.empty_chart();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(3000, 6000),
                bars: vec![bar(3000, 10.0)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        let r = live.older_request(2, true).unwrap();
        live.older(
            OlderBars {
                chart: 2,
                generation: r.generation,
                con_id: r.instrument.con_id,
                before: r.before,
                outcome: OlderOutcome::Failed("weg".into()),
                rolls: Vec::new(),
                epoch: r.epoch,
                took: Duration::ZERO,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(live.older_request(2, true), None, "erst nach der Pause");
        live.switch(Wish::Symbol("OTHER".into())).unwrap();
        assert_eq!(live.older, Older::default());
        live.stop();
    }

    #[test]
    fn a_snapshot_of_a_newer_epoch_replaces_older_history() {
        // Codex Leistung R2: Ein anderes Fenster hat die Reihe nach einem
        // Split neu geladen, während dieses neu startete. Sein nächster
        // Snapshot (Epoche 1) ersetzt die Historie von vor dem Split.
        let (mut live, mut chart, mut nav) = setup();
        let snapshot = |session, epoch, bars: Vec<Bar>| LiveEvent::Snapshot {
            session,
            span: span(bars[0].time, bars.last().unwrap().time),
            bars,
            rejected: 0,
            epoch,
        };
        let before: Vec<Bar> = (1..=6).map(|i| bar(300 * i, 10.0)).collect();
        live.apply(snapshot(1, 0, before), &mut chart, &mut nav);
        let after: Vec<Bar> = (5..=8).map(|i| bar(300 * i, 9.5)).collect();
        let a = live.apply(snapshot(2, 1, after.clone()), &mut chart, &mut nav);
        assert_eq!(a.data, Some(Change::Full));
        assert_eq!(chart.bars, after, "nichts von vor dem Split");
        // In derselben Epoche bleibt die Historie wieder.
        let later: Vec<Bar> = (8..=9).map(|i| bar(300 * i, 9.5)).collect();
        live.apply(snapshot(3, 1, later), &mut chart, &mut nav);
        assert_eq!(chart.bars.len(), 5);
        assert_eq!(chart.bars[0], after[0]);
    }

    #[test]
    fn another_contract_starts_a_new_series() {
        // Codex Leistung R1: Kennt die TWS den gemerkten Kontrakt nicht
        // mehr, kommt ein anderer mit eigener Reihe.
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 1500),
                bars: (1..=5).map(|i| bar(300 * i, 10.0)).collect(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        // Dasselbe Instrument noch einmal ändert nichts an der Reihe.
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert_eq!(chart.bars.len(), 5);
        let other = Instrument {
            con_id: 2,
            ..instrument()
        };
        let a = live.apply(LiveEvent::Instrument(Box::new(other)), &mut chart, &mut nav);
        assert_eq!(a.data, Some(Change::Full));
        assert!(chart.bars.is_empty());
        assert!(live.series().is_empty());
        let fresh: Vec<Bar> = (3..=4).map(|i| bar(300 * i, 10.0)).collect();
        live.apply(
            LiveEvent::Snapshot {
                session: 2,
                span: span(900, 1200),
                bars: fresh.clone(),
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(chart.bars, fresh);
    }

    #[test]
    fn the_kept_chart_waits_for_its_first_snapshot() {
        let saved = ChartSpec {
            symbol: "TEST".into(),
            exchange: None,
            bar_size: BarSize::M5,
        };
        let mut live = with_worker(None).with_kept(Some(saved.clone()));
        let mut chart = live.switch(Wish::Symbol("XYZ".into())).unwrap();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(LiveEvent::Switched { generation: 1 }, &mut chart, &mut nav);
        let a = live.apply(
            LiveEvent::Status(Status::UnknownContract),
            &mut chart,
            &mut nav,
        );
        assert!(!a.kept);
        assert_eq!(live.kept(), Some(&saved), "Tippfehler ersetzt nichts");
        let mut chart = live.switch(Wish::BarSize(BarSize::H1)).unwrap();
        live.apply(LiveEvent::Switched { generation: 2 }, &mut chart, &mut nav);
        let snapshot = LiveEvent::Snapshot {
            session: 1,
            span: span(3600, 3600 * 3),
            bars: (1..=3).map(|i| bar(3600 * i, 10.0)).collect(),
            rejected: 0,
            epoch: 0,
        };
        let a = live.apply(snapshot.clone(), &mut chart, &mut nav);
        assert!(a.kept && a.data.is_some());
        let expected = ChartSpec {
            symbol: "XYZ".into(),
            exchange: None,
            bar_size: BarSize::H1,
        };
        assert_eq!(live.kept(), Some(&expected));
        // Ein weiterer Snapshot desselben Charts ändert nichts.
        assert!(!live.apply(snapshot, &mut chart, &mut nav).kept);
    }

    #[test]
    fn no_switch_while_recording() {
        let rec = tempfile::tempdir().unwrap();
        let mut live = with_worker(Some(rec.path().to_path_buf()));
        assert!(!live.can_switch());
        assert_eq!(live.switch(Wish::BarSize(BarSize::M1)), None);
        live.record = None;
        assert!(live.can_switch());
        live.stop();
        assert!(!live.can_switch());
        let (no_worker, _, _) = setup();
        assert!(!no_worker.can_switch());
    }

    #[test]
    fn title_and_overlay_follow_the_status() {
        let (mut live, mut chart, mut nav) = setup();
        assert_eq!(chart.title, "kerzen-watch – TEST 5m – lädt");
        assert_eq!(live.overlay_text().as_deref(), Some("lädt"));
        let a = live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert!(a.title && a.data.is_some());
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 5m – lädt");
        assert_eq!(chart.min_tick, 0.25);
        assert_eq!(chart.time_zone, TimeZone::get("America/Chicago").unwrap());
        let a = live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert!(a.title && a.frame && a.data.is_none());
        assert_eq!(chart.title, "kerzen-watch – TESTZ6 5m – live");
        assert_eq!(live.overlay_text(), None);
        // Derselbe Zustand noch einmal ändert nichts.
        let a = live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert_eq!(a, Applied::default());
    }

    #[test]
    fn snapshot_and_updates_reach_the_chart_and_old_sessions_do_not() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        let bars: Vec<Bar> = (1..=50).map(|i| bar(300 * i, 10.0)).collect();
        let a = live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 300 * 50),
                bars,
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.data.is_some() && a.frame);
        assert_eq!(chart.bars.len(), 50);
        // Die Startansicht zeigt die letzte Kerze: Die Ansicht folgt.
        let before = nav.view().unwrap().local_column(49);
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::Appended));
        assert_eq!(chart.bars.len(), 51);
        assert_eq!(live.series(), &chart.bars[..]);
        // Die laufende Kerze ändert nur sich selbst.
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.75),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::LastBar));
        assert_eq!(live.series(), &chart.bars[..]);
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::LastBar));
        // Eine Kerze mitten in der Reihe baut die Achsen neu.
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 20, 10.25),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::Full));
        assert_eq!(live.series(), &chart.bars[..]);
        live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 20, 10.0),
            },
            &mut chart,
            &mut nav,
        );
        // Die neue letzte Kerze steht, wo die alte stand.
        assert_eq!(nav.view().unwrap().local_column(50), before);
        // Gleiches Update noch einmal: nichts zu tun.
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 51, 10.5),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        // Sitzung 2 liefert einen Snapshot; danach zählt Sitzung 1 nicht mehr.
        let bars: Vec<Bar> = (40..=52).map(|i| bar(300 * i, 10.0)).collect();
        live.apply(
            LiveEvent::Snapshot {
                session: 2,
                span: span(300 * 40, 300 * 52),
                bars,
                rejected: 1,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(chart.bars.len(), 52);
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(300 * 53, 10.0),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(chart.bars.len(), 52);
        assert_eq!(live.series(), &chart.bars[..]);
        // Ein abgewiesenes Update zählt mit (Codex S5 R1); ein abgewiesener
        // Snapshot oder ein abgewiesenes Update einer alten oder noch
        // snapshotlosen Sitzung nicht (Gemini S5 R2).
        live.apply(LiveEvent::Rejected { session: 2 }, &mut chart, &mut nav);
        live.apply(LiveEvent::Rejected { session: 1 }, &mut chart, &mut nav);
        live.apply(LiveEvent::Rejected { session: 3 }, &mut chart, &mut nav);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0)],
                rejected: 5,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        let f = live
            .fixture(Timestamp::from_second(1_800_000_000).unwrap())
            .unwrap();
        assert_eq!(f.bars, chart.bars);
        assert_eq!((f.rejected_bars, f.use_rth), (2, false));
        assert_eq!(f.duration, default_duration(BarSize::M5).to_string());
    }

    #[test]
    fn closing_writes_the_series_once_when_recording() {
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("lauf");
        let mut live = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        // Ohne Instrument keine Datei.
        let mut early = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        early.close().unwrap();
        assert!(!rec.join("chart.json").exists());
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0), bar(600, 10.25)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.close().unwrap();
        let text = std::fs::read_to_string(rec.join("chart.json")).unwrap();
        let back = Fixture::from_json(&text).unwrap();
        assert_eq!(back.bars, chart.bars);
        std::fs::remove_file(rec.join("chart.json")).unwrap();
        live.close().unwrap();
        drop(live);
        assert!(!rec.join("chart.json").exists());
    }

    #[test]
    fn no_data_empties_the_plot_and_stop_freezes_the_series() {
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0), bar(600, 10.25)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        let a = live.apply(LiveEvent::Status(Status::NoData), &mut chart, &mut nav);
        assert!(a.data.is_some() && a.title);
        assert!(chart.bars.is_empty());
        assert_eq!(live.series().len(), 2, "die Reihe bleibt für chart.json");
        live.stop();
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: bar(900, 10.0),
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(live.series().len(), 2);
    }

    #[test]
    fn a_failed_save_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        // Ein Ordner, wo die Datei hin soll: Schreiben scheitert.
        let rec = dir.path().join("lauf");
        std::fs::create_dir_all(rec.join("chart.json")).unwrap();
        let mut live = Live::new("TEST", BarSize::M5, Some(rec));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        assert!(live.close().is_err());
    }

    #[test]
    fn closing_keeps_the_state_of_the_window() {
        // Codex S5 R3: „keine Daten“ beim Schließen steht in schluss.txt.
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("lauf");
        std::fs::create_dir_all(&rec).unwrap();
        let mut live = Live::new("TEST", BarSize::M5, Some(rec.clone()));
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Status(Status::NoData), &mut chart, &mut nav);
        live.stop();
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        live.close().unwrap();
        let closing =
            Closing::parse(&std::fs::read_to_string(rec.join(CLOSING_FILE)).unwrap()).unwrap();
        assert_eq!(closing.status, "keine Daten");
        assert!(rec.join("chart.json").exists());
    }

    #[test]
    fn ib_data_proves_coverage_until_it_arrived() {
        // Nachweis für den Wochenend-Anker (`ib_covered_at >= window.start`):
        // die Ankunftszeit der IB-Kerzen, hier fest statt der Wanduhr.
        let (mut live, mut chart, mut nav) = setup();
        let covered = |live: &Live| live.chart_watch(1).and_then(|w| w.ib_covered_at);
        live.apply_at(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
            10,
        );
        assert_eq!(covered(&live), None);
        live.apply_at(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.0), bar(600, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
            5_000,
        );
        assert_eq!(covered(&live), Some(5_000));
        live.apply_at(
            LiveEvent::Update {
                session: 1,
                bar: bar(900, 11.0),
            },
            &mut chart,
            &mut nav,
            5_400,
        );
        assert_eq!(covered(&live), Some(5_400));
        // Ein anderer Kontrakt beginnt ohne Nachweis.
        let other = Instrument {
            con_id: 2,
            ..instrument()
        };
        live.apply_at(
            LiveEvent::Instrument(Box::new(other)),
            &mut chart,
            &mut nav,
            6_000,
        );
        assert_eq!(covered(&live), None);
    }

    #[test]
    fn weekend_overlay_stays_out_of_ib_series_and_drops_on_ib_reopen() {
        use kw_core::weekend::{Anchor, WeekendWindow};

        let flat = |time: i64, price: f64| Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        };
        let (mut live, mut chart, mut nav) = setup();
        live.apply(
            LiveEvent::Instrument(Box::new(instrument())),
            &mut chart,
            &mut nav,
        );
        // Freitag: zwei IB-Kerzen vor Wochenendbeginn (t = 900, 5m-Raster).
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![flat(300, 6045.0), flat(600, 6050.0)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        let window = WeekendWindow {
            start: 900,
            end: 4800,
        };
        let anchor = Anchor::new(900, 6050.0, 6000.0, false).unwrap();
        let info = WeekendInfo {
            coin: "xyz:SP500".into(),
            kind: MatchKind::Future,
            anchor,
            window,
            stale: false,
        };
        // Snapshot vom Wochenende überlagert nur chart.bars, niemals self.series.
        let a = live.apply_weekend(
            WeekendEvent::ChartSnapshot {
                chart: 1,
                generation: 0,
                info,
                bars: vec![flat(900, 6020.0), flat(1200, 5989.5)],
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.title && a.frame && a.data == Some(Change::Full));
        assert_eq!(chart.bars.len(), 4);
        assert_eq!(live.series().len(), 2, "IB-Reihe bleibt rein");
        assert_eq!(live.weekend_from(), Some(900));
        assert!(live.title().contains("Wochenende (xyz:SP500"));
        assert_eq!(
            live.overlay_text().as_deref(),
            Some("Wochenende · xyz:SP500")
        );
        // Handlungsbedürftige IB-Fehler bleiben neben dem Wochenendhinweis sichtbar.
        live.apply(
            LiveEvent::Status(Status::ClientIdInUse),
            &mut chart,
            &mut nav,
        );
        let id_err = Status::ClientIdInUse.text();
        assert!(live.title().contains(&id_err));
        assert_eq!(
            live.overlay_text().as_deref(),
            Some(format!("Wochenende · xyz:SP500 · IB: {id_err}").as_str())
        );
        live.apply(
            LiveEvent::Status(Status::NoPermission),
            &mut chart,
            &mut nav,
        );
        assert!(live.title().contains("IB: keine Berechtigung"));
        assert_eq!(
            live.overlay_text().as_deref(),
            Some("Wochenende · xyz:SP500 · IB: keine Berechtigung")
        );
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert_eq!(
            live.overlay_text().as_deref(),
            Some("Wochenende · xyz:SP500")
        );
        let fx = live.fixture(Timestamp::from_second(2000).unwrap()).unwrap();
        assert_eq!(fx.bars.len(), 2, "chart.json enthält keine Wochenendkerzen");

        // Live-Update ersetzt letzte Wochenendkerze und hängt eine neue an.
        let a = live.apply_weekend(
            WeekendEvent::ChartUpdate {
                chart: 1,
                generation: 0,
                bar: flat(1200, 5995.0),
                stale: false,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::LastBar));
        assert_eq!(chart.bars.last().unwrap().close, 5995.0);

        let a = live.apply_weekend(
            WeekendEvent::ChartUpdate {
                chart: 1,
                generation: 0,
                bar: flat(1500, 6005.0),
                stale: false,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a.data, Some(Change::Appended));
        assert_eq!(chart.bars.len(), 5);

        // Falsche Generation wird verworfen.
        let a = live.apply_weekend(
            WeekendEvent::ChartClear {
                chart: 1,
                generation: 99,
            },
            &mut chart,
            &mut nav,
        );
        assert_eq!(a, Applied::default());
        assert_eq!(chart.bars.len(), 5);

        // Sobald IB nach dem Wochenende eine Kerze >= window.start liefert,
        // verschwindet die Wochenendüberlagerung automatisch.
        let a = live.apply(
            LiveEvent::Update {
                session: 1,
                bar: flat(4800, 6010.0),
            },
            &mut chart,
            &mut nav,
        );
        assert!(a.title && a.frame);
        assert_eq!(live.weekend_from(), None);
        assert_eq!(chart.bars.len(), 3);
        assert_eq!(chart.bars.last().unwrap().time, 4800);
        assert_eq!(live.series().len(), 3);
    }

    #[test]
    fn early_label_and_watchlist_key_survive_resolution_without_hyperliquid() {
        let spec = InstrumentSpec::parse("TEST", Some("EARLY"));
        let mut live = with_worker(None).with_request(spec, None);
        assert_eq!(live.name(), "TEST@EARLY");
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        let mut stock = instrument();
        stock.kind = InstrumentKind::Stock;
        stock.exchange = "EARLY".into();
        stock.time_zone = "US/Eastern".into();
        live.apply(LiveEvent::Instrument(Box::new(stock)), &mut chart, &mut nav);
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.25), bar(600, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert_eq!(live.name(), "TEST@EARLY");
        assert_eq!(
            crate::watchlist::Item::of(&live.chart_spec()).key(),
            "TEST@EARLY"
        );
        assert!(live.chart_watch(1).is_none());
        assert!(live.quote_ref().is_none());
        assert!(live.set_extended_hours(true).is_none());
        assert!(!live.is_stock_eth_active());
        assert!(!live.older_request(1, true).unwrap().use_rth);
    }

    #[test]
    fn premarket_clears_hl_and_preserves_ib_candles_for_daily_and_intraday() {
        use kw_core::weekend::{Anchor, WeekendWindow};
        for size in [BarSize::M5, BarSize::D1] {
            for eth in [false, true] {
                let mut live = Live::new("SPY", size, None).with_extended_hours(eth);
                let mut chart = live.empty_chart();
                let mut nav = Navigator::new(chart.min_tick);
                let stock = Instrument {
                    kind: InstrumentKind::Stock,
                    time_zone: "US/Eastern".into(),
                    min_tick: 0.01,
                    ..instrument()
                };
                live.apply(LiveEvent::Instrument(Box::new(stock)), &mut chart, &mut nav);
                assert!(live.premarket_instrument().is_some());
                let prior = bar(86400, 10.25);
                live.apply(
                    LiveEvent::Snapshot {
                        session: 1,
                        span: span(86400, 86400),
                        bars: vec![prior],
                        rejected: 0,
                        epoch: 0,
                    },
                    &mut chart,
                    &mut nav,
                );
                let overlay = || WeekendEvent::ChartSnapshot {
                    chart: 1,
                    generation: 0,
                    info: WeekendInfo {
                        coin: "xyz:SP500".into(),
                        kind: MatchKind::Proxy,
                        anchor: Anchor::new(172800, 10.25, 100., false).unwrap(),
                        window: WeekendWindow {
                            start: 172800,
                            end: 345600,
                        },
                        stale: false,
                    },
                    bars: vec![bar(172800, 10.5)],
                };
                live.apply_weekend(overlay(), &mut chart, &mut nav);
                assert_eq!(live.weekend_from(), Some(172800));
                let applied = live.set_premarket(Some(10.31), &mut chart, &mut nav);
                assert_eq!(applied.data, Some(Change::Full));
                assert_eq!(live.weekend_from(), None);
                assert!(live.chart_watch(1).is_none());
                assert!(chart.title.contains("IB Vorbörse"));
                assert_eq!(live.overlay_text().as_deref(), Some("IB Vorbörse · 10.31"));
                assert_eq!(
                    live.apply_weekend(overlay(), &mut chart, &mut nav),
                    Applied::default()
                );
                assert!(
                    live.set_premarket(Some(10.32), &mut chart, &mut nav)
                        .data
                        .is_none()
                );
                assert_eq!(chart.bars, [prior]);
                assert_eq!(live.series(), [prior]);
                live.set_premarket(None, &mut chart, &mut nav);
                assert!(live.chart_watch(1).is_some());
                assert!(!chart.title.contains("IB Vorbörse"));
                assert_eq!(chart.bars, [prior]);
            }
        }
    }

    #[test]
    fn eth_toggle_switches_only_intraday_stocks_and_hides_rth_quote_ref() {
        let mut stock_inst = instrument();
        stock_inst.kind = InstrumentKind::Stock;
        stock_inst.symbol = "SPY".into();
        stock_inst.local_symbol = "SPY".into();
        stock_inst.time_zone = "US/Eastern".into();
        let mut live = with_worker(None);
        let mut chart = live.empty_chart();
        let mut nav = Navigator::new(chart.min_tick);
        live.apply(
            LiveEvent::Instrument(Box::new(stock_inst.clone())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.25), bar(600, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        live.apply(LiveEvent::Status(Status::Live), &mut chart, &mut nav);
        assert!(live.is_live_or_weekend());
        assert!(!live.is_stock_eth_active());
        assert!(live.quote_ref().is_some());

        // Intraday-Aktie schaltet auf ETH um und startet leer.
        let mut chart = live
            .set_extended_hours(true)
            .expect("Intraday-Aktie schaltet um");
        assert!(chart.bars.is_empty());
        assert!(live.extended_hours());
        // Nach Bestätigung + Instrument + Snapshot: ETH aktiv, kein RTH-Watchlist-Anker.
        live.apply(LiveEvent::Switched { generation: 1 }, &mut chart, &mut nav);
        live.apply(
            LiveEvent::Instrument(Box::new(stock_inst.clone())),
            &mut chart,
            &mut nav,
        );
        live.apply(
            LiveEvent::Snapshot {
                session: 2,
                span: span(300, 600),
                bars: vec![bar(300, 10.25), bar(600, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut chart,
            &mut nav,
        );
        assert!(live.is_stock_eth_active());
        assert!(
            live.quote_ref().is_none(),
            "ETH-Kerze darf keinen RTH-Anker liefern"
        );
        assert!(!live.older_request(1, true).unwrap().use_rth);

        // Tageskerzen und Futures wechseln bei ETH-Schalter nicht.
        let mut daily = live.switch(Wish::BarSize(BarSize::D1)).unwrap();
        live.apply(LiveEvent::Switched { generation: 2 }, &mut daily, &mut nav);
        live.apply(
            LiveEvent::Instrument(Box::new(stock_inst)),
            &mut daily,
            &mut nav,
        );
        assert!(live.set_extended_hours(false).is_none());
        assert!(!live.extended_hours());

        // Mitschnitt (--record) nimmt ETH niemals an.
        let rec = with_worker(Some(PathBuf::from("ignored")));
        assert!(!rec.with_extended_hours(true).extended_hours());

        // Nicht-US-Aktie (EUR / Europe/Berlin) wird vom ETH-Schalter ignoriert.
        let mut eur_inst = instrument();
        eur_inst.kind = InstrumentKind::Stock;
        eur_inst.symbol = "SAP".into();
        eur_inst.local_symbol = "SAP".into();
        eur_inst.currency = "EUR".into();
        eur_inst.time_zone = "Europe/Berlin".into();
        let mut eur_live = with_worker(None);
        let mut eur_chart = eur_live.empty_chart();
        eur_live.apply(
            LiveEvent::Instrument(Box::new(eur_inst)),
            &mut eur_chart,
            &mut nav,
        );
        assert!(eur_live.set_extended_hours(true).is_none());
        assert!(!eur_live.is_stock_eth_active());

        // USD-Aktie außerhalb von America/New_York (z. B. über conId an LSE)
        // darf im Wochenend-Worker kein ETH-Fenster bekommen, weil IB weiter RTH liefert.
        let mut lse_usd_inst = instrument();
        lse_usd_inst.kind = InstrumentKind::Stock;
        lse_usd_inst.symbol = "SHOP".into();
        lse_usd_inst.local_symbol = "SHOP".into();
        lse_usd_inst.currency = "USD".into();
        lse_usd_inst.time_zone = "Europe/London".into();
        let mut lse_live = with_worker(None).with_extended_hours(true);
        let mut lse_chart = lse_live.empty_chart();
        lse_live.apply(
            LiveEvent::Instrument(Box::new(lse_usd_inst)),
            &mut lse_chart,
            &mut nav,
        );
        assert!(lse_live.extended_hours());
        assert!(!lse_live.is_stock_eth_active());
        assert!(
            !lse_live
                .chart_watch(1)
                .expect("chart_watch vorhanden")
                .extended_hours,
            "nicht-NY-USD-Aktie muss RTH an kw-hl melden"
        );

        // Veraltete Wochenendüberlagerung stoppt Countdown trotz laufendem IB-Live-Status.
        let mut wk = with_worker(None);
        let mut wk_chart = wk.empty_chart();
        let mut wk_inst = instrument();
        wk_inst.kind = InstrumentKind::Future;
        wk.apply(
            LiveEvent::Instrument(Box::new(wk_inst)),
            &mut wk_chart,
            &mut nav,
        );
        wk.apply(
            LiveEvent::Snapshot {
                session: 1,
                span: span(300, 600),
                bars: vec![bar(300, 10.25), bar(600, 10.5)],
                rejected: 0,
                epoch: 0,
            },
            &mut wk_chart,
            &mut nav,
        );
        wk.apply(LiveEvent::Status(Status::Live), &mut wk_chart, &mut nav);
        assert!(wk.is_live_or_weekend());
        wk.apply_weekend(
            WeekendEvent::ChartSnapshot {
                chart: 1,
                generation: 0,
                info: WeekendInfo {
                    coin: "xyz:SP500".into(),
                    kind: MatchKind::Future,
                    anchor: kw_core::weekend::Anchor::new(900, 10.5, 10.5, false).unwrap(),
                    window: kw_core::weekend::WeekendWindow {
                        start: 900,
                        end: 3600,
                    },
                    stale: true,
                },
                bars: vec![bar(900, 10.75)],
            },
            &mut wk_chart,
            &mut nav,
        );
        assert!(wk.weekend_from().is_some());
        assert!(
            !wk.is_live_or_weekend(),
            "bei veralteter Wochenendüberlagerung darf IB-Live keinen Countdown speisen"
        );
    }
}
