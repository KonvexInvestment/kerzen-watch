//! Formelcharts (Funktion „Formeln“): Ticker im Eingabefeld verrechnen,
//! etwa `SPY/QQQ`, `ES-NQ`, `(AAPL+MSFT)/2` oder `GLD*10+5`
//! ([`kw_core::formula`]).
//!
//! - Je Ticker der Formel ein eigener [`Live`] mit eigenem Worker an der
//!   gemeinsamen Verbindung, unsichtbar, mit eigener Reihe, eigenem Cache,
//!   Nachladen und Neuverbinden wie jeder Chart. Den Worker legt der
//!   [`Starter`] der App an; seine Ereignisse tragen eine eigene Nummer
//!   ([`FormulaChart::owns`]).
//! - Nach jeder Änderung eines Teils rechnet [`kw_core::combine`] die
//!   gezeigte Reihe neu: eine Kerze nur zu Zeiten, an denen alle Teile eine
//!   haben (Tages- und Wochenkerzen über das Datum), die Formel getrennt auf
//!   Eröffnung, Hoch, Tief und Schluss, Hoch und Tief danach geordnet, ohne
//!   Volumen. Der Tick ([`kw_core::formula_tick`]) folgt aus Teilen und
//!   Werten, die Kerzen sind auf ihn gerundet; Zeitzone und Art kommen vom
//!   ersten Teil.
//! - Zustand: der erste Teil, der nicht „live“ ist, mit seinem Symbol.
//! - Gespeichert ([`FormulaChart::kept`]) wird die Formel erst, wenn alle
//!   Teile ihren ersten Snapshot haben; ein Tippfehler in einem Ticker
//!   ersetzt den zuletzt funktionierenden Chart nicht.
//! - Ältere Kerzen laden nur die Teile, die den Anfang der Formelreihe
//!   begrenzen ([`FormulaChart::older_requests`]); sonst lüde ein Teil mit
//!   langer Historie ohne Ende nach.
//! - Kein Wochenendhandel, keine fortlaufenden Futures, kein Mitschnitt:
//!   Futures sind der vordere Kontrakt.

use std::rc::Rc;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use kw_core::price_lines::snap;
use kw_core::{
    Bar, BarSize, Change, Formula, FormulaSymbol, InstrumentKind, Navigator, PartBars,
    change_between, combine, formula_tick,
};
use kw_ib::backfill::{OlderBars, OlderRequest};
use kw_ib::live::Status;
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker};

use crate::chart::Chart;
use crate::entry::Wish;
use crate::live::{Applied, Live};
use crate::zuletzt::{ChartSpec, formula_mark};

/// Legt den Worker für eine Anfrage an und nennt die Nummer, die seine
/// Ereignisse tragen ([`crate::app`]).
pub type Starter = Rc<dyn Fn(LiveRequest) -> Result<(u64, Worker), String>>;

/// Ein Ticker der Formel mit seinem unsichtbaren Chart.
struct Part {
    /// Nummer seines Workers.
    id: u64,
    symbol: FormulaSymbol,
    live: Live,
    chart: Chart,
    nav: Navigator,
}

impl Part {
    fn key(&self) -> String {
        match &self.symbol.exchange {
            Some(x) => format!("{}@{x}", self.symbol.symbol),
            None => self.symbol.symbol.clone(),
        }
    }
}

/// Chart einer Formel.
pub struct FormulaChart {
    formula: Formula,
    bar_size: BarSize,
    extended_hours: bool,
    parts: Vec<Part>,
    /// Die Formel, wie sie zuletzt vollständig geladen hat.
    kept: Option<ChartSpec>,
    /// Der gemerkte Chart ist fortlaufend (`fort=` in `zuletzt.txt`): ein
    /// Symbol vor der Formel, solange sie nicht geladen hat (Codex Formeln
    /// R2).
    kept_continuous: bool,
    /// Die zuletzt gerechnete Reihe vor dem Runden; der Chart zeigt sie auf
    /// seinen Tick gerundet. Damit rundet ein neuer Kurs nur die Kerzen ab
    /// der ersten geänderten ([`Self::recombine`]).
    raw: Vec<Bar>,
    /// Für die binäre Suche nach Handelstagen müssen die lokalen Daten
    /// aller Teile eindeutig und aufsteigend sein.
    ordered_days: bool,
}

impl FormulaChart {
    /// Startet je Ticker einen Worker über `starter`.
    pub fn start(
        formula: Formula,
        bar_size: BarSize,
        extended_hours: bool,
        starter: &Starter,
    ) -> Result<FormulaChart, String> {
        let mut parts = Vec::new();
        for symbol in formula.symbols() {
            parts.push(start_part(symbol, bar_size, extended_hours, starter)?);
        }
        log::info!(
            "Formel {} {}: {} Teile",
            formula.text(),
            bar_size.as_str(),
            parts.len()
        );
        Ok(FormulaChart {
            formula,
            bar_size,
            extended_hours,
            parts,
            kept: None,
            kept_continuous: false,
            raw: Vec::new(),
            ordered_days: false,
        })
    }

    /// Mit der zuletzt geladenen Formel (Start aus `zuletzt.txt`).
    pub fn with_kept(mut self, kept: Option<ChartSpec>) -> FormulaChart {
        self.kept = kept;
        self
    }

    /// Der gemerkte Chart ([`Self::with_kept`]) ist fortlaufend.
    pub fn with_kept_continuous(mut self, on: bool) -> FormulaChart {
        self.kept_continuous = on;
        self
    }

    /// Fortlaufend zum Speichern: nur ein gemerktes Symbol vor der Formel.
    pub fn saved_continuous(&self) -> bool {
        self.kept_continuous
    }

    pub fn formula(&self) -> &Formula {
        &self.formula
    }

    pub fn bar_size(&self) -> BarSize {
        self.bar_size
    }

    /// Vor-/Nachbörse (`ETH`) gewünscht.
    pub fn extended_hours(&self) -> bool {
        self.extended_hours
    }

    /// Vor-/Nachbörse gilt gerade für einen Teil (Intraday-Aktie) in der
    /// Zone des Charts (der des ersten Teils): Tönung und Vorbörsen-Niveaus
    /// wie beim Einzelchart. Bei `ES/SPY` (Zone Chicago) nicht, denn die
    /// Zeiten der Aktie stünden dort eine Stunde verschoben (Codex Formeln
    /// R2).
    pub fn is_stock_eth_active(&self) -> bool {
        let Some(zone) = self.parts.first().map(|p| &p.chart.time_zone) else {
            return false;
        };
        self.parts
            .iter()
            .any(|p| p.live.is_stock_eth_active() && p.chart.time_zone == *zone)
    }

    /// Bis wann die Kerzen aller Ticker den Handel abdecken
    /// ([`Live::covered_until`]).
    pub fn covered_until(&self, now: i64) -> Option<i64> {
        let parts = self.parts.iter().map(|p| p.live.covered_until(now));
        parts.min().flatten()
    }

    /// `true`, wenn die Ereignisse des Workers `id` hierher gehören.
    pub fn owns(&self, id: u64) -> bool {
        self.parts.iter().any(|p| p.id == id)
    }

    /// Ticker in der Schreibweise der Watchlist.
    pub fn part_keys(&self) -> Vec<String> {
        self.parts.iter().map(Part::key).collect()
    }

    /// Was die Zelle zeigen soll.
    pub fn chart_spec(&self) -> ChartSpec {
        ChartSpec {
            symbol: formula_mark(&self.formula),
            exchange: None,
            bar_size: self.bar_size,
        }
    }

    /// Die Formel, wie sie zuletzt vollständig geladen hat.
    pub fn kept(&self) -> Option<&ChartSpec> {
        self.kept.as_ref()
    }

    /// Name in Kopfleiste und Raster: die Formel.
    pub fn name(&self) -> &str {
        self.formula.text()
    }

    fn label(&self) -> String {
        format!("{} {}", self.formula.text(), self.bar_size.as_str())
    }

    /// Zustand: „live“, wenn alle Teile live sind, sonst der des ersten
    /// anderen, bei mehreren Teilen mit seinem Symbol.
    fn status_text(&self) -> Option<String> {
        let p = self
            .parts
            .iter()
            .find(|p| p.live.status() != Status::Live)?;
        if p.live.disconnected() {
            return Some("Interactive Brokers nicht verbunden".into());
        }
        let text = p.live.status().text();
        Some(match self.parts.len() > 1 {
            true => format!("{}: {text}", p.key()),
            false => text,
        })
    }

    pub fn title(&self) -> String {
        let status = self.status_text().unwrap_or_else(|| Status::Live.text());
        format!("kerzen-watch – {} – {status}", self.label())
    }

    /// Text im Bild: der Zustand, außer bei „live“.
    pub fn overlay_text(&self) -> Option<String> {
        self.status_text()
    }

    /// Leerer Chart vor den ersten Kerzen.
    pub fn empty_chart(&self) -> Chart {
        Chart {
            title: self.title(),
            bars: Vec::new(),
            min_tick: 0.01,
            time_zone: TimeZone::UTC,
            bar_size: self.bar_size,
            kind: InstrumentKind::Stock,
        }
    }

    /// Ereignis des Workers `id`: in seinen Teil, dann die Formelreihe neu.
    pub fn apply(
        &mut self,
        id: u64,
        event: LiveEvent,
        chart: &mut Chart,
        nav: &mut Navigator,
    ) -> Applied {
        let Some(k) = self.parts.iter().position(|p| p.id == id) else {
            return Applied::default();
        };
        let p = &mut self.parts[k];
        let applied = p.live.apply(event, &mut p.chart, &mut p.nav);
        let hint = applied.data.map(|c| (k, c));
        self.after_part(applied, hint, chart, nav)
    }

    /// Nach einer Änderung eines Teils (`hint`: welcher und wie): Titel,
    /// Reihe und Speicherstand.
    fn after_part(
        &mut self,
        applied: Applied,
        hint: Option<(usize, Change)>,
        chart: &mut Chart,
        nav: &mut Navigator,
    ) -> Applied {
        let mut out = Applied {
            frame: applied.frame,
            ..Applied::default()
        };
        let title = self.title();
        if chart.title != title {
            chart.title = title;
            out.title = true;
            out.frame = true;
        }
        if applied.data.is_some() {
            out.data = self.recombine(chart, nav, hint);
            out.frame |= out.data.is_some();
        }
        let spec = self.chart_spec();
        if self.parts.iter().all(|p| p.live.has_snapshot()) && self.kept.as_ref() != Some(&spec) {
            self.kept = Some(spec);
            self.kept_continuous = false;
            out.kept = true;
        }
        out
    }

    /// Die Reihen sind nach Zeit sortiert, aber zwei Zeitstempel können
    /// zum selben lokalen Tag gehören. Dann bleibt es beim vollen Abgleich.
    fn tail_start(&mut self, hint: Option<(usize, Change)>) -> Option<TailStart> {
        let Some((k, Change::LastBar | Change::Appended)) = hint else {
            self.ordered_days = self.bar_size.is_dated()
                && self
                    .parts
                    .iter()
                    .all(|p| days_in_order(&p.chart.bars, &p.chart.time_zone));
            return None;
        };
        let part = &self.parts.get(k)?.chart;
        let bars = &part.bars;
        let last_two = &bars[bars.len().saturating_sub(2)..];
        if !self.bar_size.is_dated() {
            return Some(TailStart::Time(last_two.first()?.time));
        }
        // Nur eine neue Kerze kann die Reihenfolge am Ende ändern.
        self.ordered_days &= days_in_order(last_two, &part.time_zone);
        if !self.ordered_days {
            return None;
        }
        Some(TailStart::Day(day_of(bars.last()?.time, &part.time_zone)?))
    }

    /// Rechnet die Formelreihe aus den Teilen neu; die Art der Änderung,
    /// `None` ohne Änderung.
    ///
    /// - Ein neuer Kurs oder eine neue Kerze eines Teils (`hint`) rechnet
    ///   intraday ab der vorletzten Kerze dieses Teils, bei Tages- und
    ///   Wochenkerzen ab dem betroffenen Handelstag in jeder Börsenzeitzone.
    /// - Der Tick folgt jedes Mal aus der ganzen Reihe (Median in linearer
    ///   Zeit), damit dieselben Kerzen immer gleich aussehen.
    /// - Gerundet und verglichen wird nur das neu gerechnete Ende; ändert
    ///   sich der Tick, Zone oder Art, alles.
    fn recombine(
        &mut self,
        chart: &mut Chart,
        nav: &mut Navigator,
        hint: Option<(usize, Change)>,
    ) -> Option<Change> {
        let zone = self.parts.first()?.chart.time_zone.clone();
        let kind = self.parts.first()?.chart.kind;
        // Der Chart zeigt genau die letzte Rechnung.
        let shown =
            chart.bars.len() == self.raw.len() && zone == chart.time_zone && kind == chart.kind;
        let from = self
            .tail_start(hint)
            .filter(|_| shown && !self.raw.is_empty());
        let parts: Vec<PartBars<'_>> = self
            .parts
            .iter()
            .map(|p| {
                let skip = from.map_or(0, |t| t.skip(&p.chart.bars, &p.chart.time_zone));
                PartBars {
                    bars: &p.chart.bars[skip..],
                    zone: &p.chart.time_zone,
                }
            })
            .collect();
        let tail = combine(&self.formula, &parts, self.bar_size, &zone);
        let cut = from.map_or(0, |t| t.skip(&self.raw, &zone));
        self.raw.truncate(cut);
        self.raw.extend(tail);
        let ticks: Vec<f64> = self
            .parts
            .iter()
            .filter_map(|p| p.live.instrument().map(|i| i.min_tick))
            .collect();
        let tick = formula_tick(&ticks, &self.raw);
        let full = !shown || tick != chart.min_tick;
        let start = if full { 0 } else { cut };
        // Auf den Tick gerundet: Kerzenwerte, Fadenkreuz und Preislinie
        // zeigen so dessen Stellen statt aller Stellen der Rechnung.
        let snapped: Vec<Bar> = self.raw[start..]
            .iter()
            .map(|b| snap_bar(b, tick))
            .collect();
        let change = match full {
            true => Change::Full,
            false => change_between(&chart.bars[start..], &snapped)?,
        };
        let mark = nav.mark(&chart.bars);
        chart.bars.truncate(start);
        chart.bars.extend(snapped);
        chart.time_zone = zone;
        chart.kind = kind;
        if tick != chart.min_tick {
            chart.min_tick = tick;
            nav.set_min_tick(&chart.bars, tick);
        }
        nav.restore(&chart.bars, mark);
        Some(change)
    }

    /// Andere Kerzengröße für alle Teile; der leere neue Chart.
    pub fn switch_size(&mut self, bar_size: BarSize) -> Option<Chart> {
        if bar_size == self.bar_size {
            return None;
        }
        for p in &mut self.parts {
            if let Some(chart) = p.live.switch(Wish::BarSize(bar_size)) {
                p.nav = Navigator::new(chart.min_tick);
                p.chart = chart;
            }
        }
        self.bar_size = bar_size;
        self.raw.clear();
        Some(self.empty_chart())
    }

    /// Vor-/Nachbörse (`ETH`) für alle Teile; der leere neue Chart, wenn ein
    /// Teil neu lädt.
    pub fn set_extended_hours(&mut self, on: bool) -> Option<Chart> {
        if self.extended_hours == on {
            return None;
        }
        self.extended_hours = on;
        let mut reloaded = false;
        for p in &mut self.parts {
            if let Some(chart) = p.live.set_extended_hours(on) {
                p.nav = Navigator::new(chart.min_tick);
                p.chart = chart;
                reloaded = true;
            }
        }
        if reloaded {
            self.raw.clear();
        }
        reloaded.then(|| self.empty_chart())
    }

    /// Anfragen nach älteren Kerzen, wenn die Ansicht nah am Anfang ist
    /// oder es noch keine gemeinsame Kerze gibt: nur für die Teile mit dem
    /// spätesten Beginn (Tages- und Wochenkerzen nach Datum), denn sie
    /// begrenzen den Anfang der Formelreihe, auch wenn die erste gemeinsame
    /// Kerze noch später liegt (Codex Formeln R1). Erst, wenn jeder Teil
    /// Kerzen hat; jede Anfrage trägt die Nummer ihres Teils.
    pub fn older_requests(&mut self, near_start: bool, chart: &Chart) -> Vec<OlderRequest> {
        if !(near_start || chart.bars.is_empty())
            || self.parts.iter().any(|p| p.live.series().is_empty())
        {
            return Vec::new();
        }
        let dated = self.bar_size.is_dated();
        // Stelle einer Zeit eines Teils: bei Tages- und Wochenkerzen das
        // Datum in seiner Zone, sonst die Zeit.
        let at = |p: &Part, time: i64| -> (Option<jiff::civil::Date>, i64) {
            match dated {
                true => (day_of(time, &p.chart.time_zone), 0),
                false => (None, time),
            }
        };
        let begins: Vec<_> = self
            .parts
            .iter()
            .map(|p| p.live.series().first().map(|b| at(p, b.time)))
            .collect();
        let Some(latest) = begins.iter().flatten().max().copied() else {
            return Vec::new();
        };
        // Ohne gemeinsame Kerze nur, solange die Teile sich zeitlich nicht
        // überschneiden: Liegen sie übereinander und ergibt die Formel doch
        // nichts (etwa `1/(SPY-SPY)` ohne Wert), bringen ältere Kerzen keine
        // (Codex Formeln R2).
        if chart.bars.is_empty() {
            let earliest_end = self
                .parts
                .iter()
                .filter_map(|p| p.live.series().last().map(|b| at(p, b.time)))
                .min();
            if earliest_end.is_some_and(|end| latest <= end) {
                return Vec::new();
            }
        }
        let mut out = Vec::new();
        for (p, b) in self.parts.iter_mut().zip(begins) {
            if b == Some(latest)
                && let Some(r) = p.live.older_request(p.id, true)
            {
                out.push(r);
            }
        }
        out
    }

    /// Antwort auf eine Anfrage nach älteren Kerzen eines Teils.
    pub fn older(&mut self, answer: OlderBars, chart: &mut Chart, nav: &mut Navigator) -> Applied {
        let Some(p) = self.parts.iter_mut().find(|p| p.id == answer.chart) else {
            return Applied::default();
        };
        let applied = p.live.older(answer, &mut p.chart, &mut p.nav);
        self.after_part(applied, None, chart, nav)
    }

    /// Hält alle Worker an.
    pub fn stop(&mut self) {
        for p in &mut self.parts {
            p.live.stop();
        }
    }
}

/// Eine Kerze auf den Tick gerundet.
fn snap_bar(b: &Bar, tick: f64) -> Bar {
    Bar {
        open: snap(b.open, tick),
        high: snap(b.high, tick),
        low: snap(b.low, tick),
        close: snap(b.close, tick),
        ..*b
    }
}

/// Dieselbe Schnittstelle für die Eingabereihen und die bisherige Rechnung.
#[derive(Clone, Copy)]
enum TailStart {
    Time(i64),
    Day(Date),
}

impl TailStart {
    fn skip(self, bars: &[Bar], zone: &TimeZone) -> usize {
        match self {
            Self::Time(t) => bars.partition_point(|b| b.time < t),
            Self::Day(d) => bars.partition_point(|b| day_of(b.time, zone) < Some(d)),
        }
    }
}

fn days_in_order(bars: &[Bar], zone: &TimeZone) -> bool {
    let mut previous = None;
    for b in bars {
        let Some(day) = day_of(b.time, zone) else {
            return false;
        };
        if previous.is_some_and(|prev| prev >= day) {
            return false;
        }
        previous = Some(day);
    }
    true
}

/// Datum einer Zeit in `zone`.
fn day_of(time: i64, zone: &TimeZone) -> Option<jiff::civil::Date> {
    let at = jiff::Timestamp::from_second(time).ok()?;
    Some(zone.to_datetime(at).date())
}

fn start_part(
    symbol: &FormulaSymbol,
    bar_size: BarSize,
    extended_hours: bool,
    starter: &Starter,
) -> Result<Part, String> {
    let spec = InstrumentSpec::parse(&symbol.symbol, symbol.exchange.as_deref());
    let mut live = Live::new(&symbol.symbol, bar_size, None)
        .with_request(spec.clone(), None)
        .with_extended_hours(extended_hours);
    let request = LiveRequest {
        spec,
        month: None,
        bar_size,
        extended_hours,
        continuous: false,
    };
    let (id, worker) = starter(request)?;
    live.set_worker(worker);
    let chart = live.empty_chart();
    Ok(Part {
        id,
        symbol: symbol.clone(),
        nav: Navigator::new(chart.min_tick),
        live,
        chart,
    })
}

/// Teile ohne Worker für Tests: Ereignisse gehen direkt in
/// [`FormulaChart::apply`].
#[cfg(test)]
pub fn offline(formula: Formula, bar_size: BarSize, first_id: u64) -> FormulaChart {
    let parts = formula
        .symbols()
        .iter()
        .enumerate()
        .map(|(k, symbol)| {
            let spec = InstrumentSpec::parse(&symbol.symbol, symbol.exchange.as_deref());
            let live = Live::new(&symbol.symbol, bar_size, None).with_request(spec, None);
            let chart = live.empty_chart();
            Part {
                id: first_id + k as u64,
                symbol: symbol.clone(),
                nav: Navigator::new(chart.min_tick),
                live,
                chart,
            }
        })
        .collect();
    FormulaChart {
        formula,
        bar_size,
        extended_hours: false,
        parts,
        kept: None,
        kept_continuous: false,
        raw: Vec::new(),
        ordered_days: false,
    }
}

/// Kerzen eines Teils (für Tests).
#[cfg(test)]
pub fn part_bars(f: &FormulaChart, k: usize) -> &[Bar] {
    &f.parts[k].chart.bars
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::Pane;
    use kw_core::{Bar, Instrument, PlotRect, Span, TextMetrics};

    const T0: i64 = 1_800_000_000;
    const STEP: i64 = 300;

    fn metrics() -> TextMetrics {
        TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        }
    }

    fn stock(con_id: i64, symbol: &str) -> LiveEvent {
        LiveEvent::Instrument(Box::new(Instrument {
            con_id,
            kind: InstrumentKind::Stock,
            symbol: symbol.into(),
            local_symbol: symbol.into(),
            exchange: "SMART".into(),
            primary_exchange: Some("ARCA".into()),
            trading_class: symbol.into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }))
    }

    fn bar(i: i64, close: f64) -> Bar {
        Bar {
            time: T0 + STEP * i,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 10.0,
        }
    }

    /// Kerzen `from..to` mit Schluss `close`.
    fn snapshot(from: i64, to: i64, close: f64) -> LiveEvent {
        LiveEvent::Snapshot {
            session: 1,
            span: Span {
                from: T0 + STEP * from,
                to: T0 + STEP * to,
            },
            bars: (from..to).map(|i| bar(i, close)).collect(),
            rejected: 0,
            epoch: 0,
        }
    }

    fn pane_with(text: &str) -> Pane {
        let f = offline(Formula::parse(text).unwrap(), BarSize::M5, 10);
        let mut pane = Pane::new(1, f.empty_chart(), None, metrics());
        pane.formula = Some(f);
        pane
    }

    fn dated_pane(text: &str, size: BarSize) -> Pane {
        let f = offline(Formula::parse(text).unwrap(), size, 10);
        let mut pane = Pane::new(1, f.empty_chart(), None, metrics());
        pane.formula = Some(f);
        pane.event_from(10, stock(1, "AAA"));
        let LiveEvent::Instrument(mut b) = stock(2, "BBB") else {
            unreachable!()
        };
        b.time_zone = "Europe/Berlin".into();
        pane.event_from(11, LiveEvent::Instrument(b));
        pane
    }

    fn dated_bar(id: u64, day: jiff::civil::Date, price: f64) -> Bar {
        let zone = if id == 10 {
            "US/Eastern"
        } else {
            "Europe/Berlin"
        };
        let time = kw_core::tz::exchange_zone(zone)
            .unwrap()
            .to_timestamp(day.at(0, 0, 0, 0))
            .unwrap()
            .as_second();
        Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 100.0,
        }
    }

    fn dated_snapshot(bars: Vec<Bar>, session: u64) -> LiveEvent {
        LiveEvent::Snapshot {
            session,
            span: Span {
                from: bars[0].time,
                to: bars.last().unwrap().time + 1,
            },
            bars,
            rejected: 0,
            epoch: 0,
        }
    }

    #[test]
    fn dated_updates_follow_local_days_across_dst_and_gaps() {
        // Montags in New York und Berlin. Im März wechseln beide Börsen
        // an verschiedenen Wochenenden auf Sommerzeit.
        let at = |id, day, value| dated_bar(id, jiff::civil::date(2026, 3, day), value);
        for size in [BarSize::D1, BarSize::W1] {
            let mut pane = dated_pane("AAA/BBB", size);
            for (id, price) in [(10, 125.0), (11, 100.0)] {
                let bars = vec![at(id, 2, price), at(id, 9, price)];
                pane.event_from(id, dated_snapshot(bars, 1));
            }
            for (id, day, value, len) in [
                (10, 9, 126., 2),
                (11, 9, 105., 2),
                (10, 16, 130., 2),
                (10, 23, 135., 2),
                (11, 23, 110., 3),
                (11, 16, 107., 4), // nachgereicht
                (10, 2, 123., 4),  // ältere Korrektur
                (11, 30, 115., 4),
                (10, 30, 137., 5),
                (11, 30, 116., 5),
            ] {
                let bar = at(id, day, value);
                pane.event_from(id, LiveEvent::Update { session: 1, bar });
                assert_eq!(pane.chart.bars.len(), len);
                assert_eq!(pane.chart.bars, full_recombine(&pane));
            }
            assert_eq!(pane.chart.bars[4].time, at(10, 30, 137.).time);
        }
    }

    #[test]
    fn dated_updates_recompute_tick_and_omit_undefined_values() {
        let mut pane = dated_pane("AAA/(BBB-100)", BarSize::D1);
        let at = |id, day, value| dated_bar(id, jiff::civil::date(2026, 3, day), value);
        for (id, price) in [(10, 1.23456), (11, 101.)] {
            let bars = vec![at(id, 2, price), at(id, 3, price)];
            pane.event_from(id, dated_snapshot(bars, 1));
        }
        let first = pane.chart.bars[0];
        for (price, len, tick) in [(100.05, 2, 0.001), (100., 1, 0.0001), (101., 2, 0.0001)] {
            let bar = at(11, 3, price);
            pane.event_from(11, LiveEvent::Update { session: 1, bar });
            assert_eq!(pane.chart.bars, full_recombine(&pane));
            assert_eq!(pane.chart.bars.len(), len);
            assert_eq!(pane.chart.min_tick, tick);
            assert_eq!(pane.chart.bars[0] == first, tick == 0.0001);
        }

        // Zweite Uhrzeit am selben Datum, neuer Snapshot, verspätetes
        // Update aus der alten Sitzung, danach die neue laufende Kerze.
        let mut duplicate = at(11, 3, 110.);
        duplicate.time += 3600;
        for event in [
            LiveEvent::Update {
                session: 1,
                bar: duplicate,
            },
            dated_snapshot(vec![at(11, 2, 103.), at(11, 3, 102.)], 2),
            LiveEvent::Update {
                session: 1,
                bar: at(11, 3, 109.),
            },
            LiveEvent::Update {
                session: 2,
                bar: at(11, 3, 104.),
            },
        ] {
            pane.event_from(11, event);
            assert_eq!(pane.chart.bars, full_recombine(&pane));
        }
    }

    /// Optimiert, ohne Netzwerk. Zeit pro Update inklusive Achsen und Indikatoren.
    #[test]
    #[ignore = "Laufzeitmessung mit --release --ignored --nocapture"]
    fn bench_10wh_live_formula() {
        use std::{hint::black_box, time::Instant};
        for (size, n) in [
            (BarSize::D1, 252),
            (BarSize::D1, 1260),
            (BarSize::D1, 5040),
            (BarSize::D1, 12_600),
            (BarSize::W1, 1040),
        ] {
            let mut pane = dated_pane("AAA/BBB", size);
            let mut day = jiff::civil::date(2026, 12, 21);
            let mut days = Vec::with_capacity(n);
            while days.len() < n {
                let weekday = day.weekday().to_monday_zero_offset();
                if weekday == 0 || (size == BarSize::D1 && weekday < 5) {
                    days.push(day);
                }
                day = day.yesterday().unwrap();
            }
            for (id, start) in [(10, 125.), (11, 100.)] {
                let bars = days
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(i, &d)| dated_bar(id, d, start + (i as f64 * 0.073).sin() * 3.))
                    .collect();
                pane.event_from(id, dated_snapshot(bars, 1));
            }
            assert_eq!(pane.chart.bars.len(), n);
            let mut samples = Vec::with_capacity(61);
            for i in 0..68 {
                let bar = dated_bar(10, days[0], 125.0 + f64::from(i % 2) * 0.1);
                let update = LiveEvent::Update { session: 1, bar };
                let start = Instant::now();
                let changed = black_box(pane.event_from(10, black_box(update)));
                let ns = start.elapsed().as_nanos();
                assert!(changed.frame);
                if i >= 7 {
                    samples.push(ns);
                }
            }
            assert_eq!(pane.chart.bars, full_recombine(&pane));
            samples.sort_unstable();
            println!(
                "{} {n} Kerzen: Median {} ns, p90 {} ns",
                size.as_str(),
                samples[30],
                samples[54]
            );
        }
    }

    #[test]
    fn a_ratio_follows_its_parts_and_is_kept_once_all_have_loaded() {
        let mut pane = pane_with("spy/qqq");
        assert_eq!(pane.display_name(), "SPY/QQQ");
        assert_eq!(pane.drawing_key().as_deref(), Some("=SPY/QQQ"));
        assert_eq!(pane.alert_key(), None, "keine Alarme auf Formeln");
        assert!(pane.owns(10) && pane.owns(11) && pane.owns(1) && !pane.owns(12));
        assert_eq!(pane.streams(), 2);

        pane.event_from(10, stock(1, "SPY"));
        let first = pane.event_from(10, snapshot(0, 5, 500.0));
        assert!(pane.chart.bars.is_empty(), "QQQ fehlt noch");
        assert!(!first.kept);
        assert!(pane.kept().is_none());
        assert_eq!(part_bars(pane.formula.as_ref().unwrap(), 0).len(), 5);

        pane.event_from(11, stock(2, "QQQ"));
        let second = pane.event_from(11, snapshot(1, 6, 400.0));
        assert!(second.kept && second.frame);
        // Nur gemeinsame Kerzen: 1 bis 4.
        let times: Vec<i64> = pane.chart.bars.iter().map(|b| b.time).collect();
        assert_eq!(times, (1..5).map(|i| T0 + STEP * i).collect::<Vec<_>>());
        let last = pane.chart.bars.last().unwrap();
        assert!((last.close - 1.25).abs() < 1e-12);
        // Hoch und Tief geordnet, ohne Volumen.
        assert!(last.high >= last.open.max(last.close));
        assert!(last.low <= last.open.min(last.close));
        assert_eq!(last.volume, 0.0);
        assert!(pane.chart.min_tick <= 0.0001);
        // Je Wert gerechnet, dann geordnet und auf den Tick gerundet: Tief
        // durch Tief 499/399 = 1.250626… ist das Hoch, 1.2506.
        assert_eq!(last.high, 1.2506);
        assert_eq!(last.low, 1.2494);
        assert_eq!(pane.kept().unwrap().symbol, "=SPY/QQQ");
        assert_eq!(pane.current_item().unwrap().key(), "SPY/QQQ");
        assert!(pane.chart.title.contains("SPY/QQQ 5m"));

        // Eine neue Kerze von SPY: die gemeinsame Kerze 5 kommt dazu.
        pane.event_from(
            10,
            LiveEvent::Update {
                session: 1,
                bar: bar(5, 600.0),
            },
        );
        let last = pane.chart.bars.last().unwrap();
        assert_eq!(last.time, T0 + STEP * 5);
        assert!((last.close - 1.5).abs() < 1e-12);
        // Nur die laufende Kerze ändert sich: gleich wie neu gerechnet.
        for close in [601.37, 598.11, 603.5] {
            pane.event_from(
                10,
                LiveEvent::Update {
                    session: 1,
                    bar: bar(5, close),
                },
            );
            assert_eq!(pane.chart.bars, full_recombine(&pane));
        }

        // Ereignisse fremder Worker ändern nichts.
        let before = pane.chart.bars.clone();
        let none = pane.event_from(99, snapshot(0, 3, 1.0));
        assert!(!none.frame && !none.kept);
        assert_eq!(pane.chart.bars, before);
    }

    /// Die Formelreihe ohne frühere Rechnung, auf den Tick des Charts.
    fn full_recombine(pane: &Pane) -> Vec<Bar> {
        let f = pane.formula.as_ref().unwrap();
        let parts: Vec<PartBars<'_>> = f
            .parts
            .iter()
            .map(|p| PartBars {
                bars: &p.chart.bars,
                zone: &p.chart.time_zone,
            })
            .collect();
        let raw = combine(&f.formula, &parts, f.bar_size, &pane.chart.time_zone);
        assert_eq!(f.raw, raw, "Ungerundete Rechnung");
        let ticks: Vec<f64> = f
            .parts
            .iter()
            .filter_map(|p| p.live.instrument().map(|i| i.min_tick))
            .collect();
        let tick = formula_tick(&ticks, &raw);
        assert_eq!(tick, pane.chart.min_tick, "Tick wie neu gerechnet");
        raw.into_iter()
            .map(|b| Bar {
                open: snap(b.open, tick),
                high: snap(b.high, tick),
                low: snap(b.low, tick),
                close: snap(b.close, tick),
                ..b
            })
            .collect()
    }

    #[test]
    fn a_spread_below_zero_has_no_log_scale() {
        let cell = PlotRect {
            x0: 0,
            y0: 0,
            width: 900,
            height: 500,
        };
        let mut pane = pane_with("A-B");
        pane.set_log_scale_initial(true);
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 5, 100.0));
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(0, 5, 150.0));
        assert!((pane.chart.bars[0].close + 50.0).abs() < 1e-12);
        assert!(!pane.positive());
        assert!(!pane.log_scale(), "zurück auf die lineare Skala");
        assert!(!pane.set_log_scale(cell, 1.0, true));
        assert!(!pane.log_scale());
        // Kein Knopf: Bild, Treffer und Tooltip prüfen dasselbe; „Auto“
        // füllt dann die ganze Ecke (Codex Formeln R2).
        assert!(!pane.shows_log(true));
        let buttons = pane
            .layout(cell, 1.0)
            .scale_buttons(true, pane.shows_log(true));
        assert!(buttons.log.is_none() && buttons.auto.is_some());
        assert!(pane_with("A/B").shows_log(true), "ohne Kerzen noch da");
    }

    #[test]
    fn only_parts_that_limit_the_start_load_older_bars() {
        let mut pane = pane_with("A/B");
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 60, 100.0));
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(20, 60, 50.0));
        assert_eq!(pane.chart.bars.first().unwrap().time, T0 + STEP * 20);
        let chart = pane.chart.clone();
        let f = pane.formula.as_mut().unwrap();
        let asked = f.older_requests(true, &chart);
        assert_eq!(asked.len(), 1, "nur B begrenzt den Anfang");
        assert_eq!(asked[0].chart, 11);
        assert_eq!(asked[0].before, T0 + STEP * 20);
        assert!(f.older_requests(true, &chart).is_empty(), "läuft schon");
        assert!(f.older_requests(false, &chart).is_empty());

        // Ohne gemeinsame Kerze lädt der Teil, der später beginnt, auch wenn
        // die Ansicht nicht am Anfang ist (Codex Formeln R1).
        let mut pane = pane_with("A/B");
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 10, 100.0));
        let chart = pane.chart.clone();
        let f = pane.formula.as_mut().unwrap();
        assert!(f.older_requests(true, &chart).is_empty(), "B fehlt noch");
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(30, 40, 50.0));
        assert!(pane.chart.bars.is_empty());
        let chart = pane.chart.clone();
        let f = pane.formula.as_mut().unwrap();
        let asked = f.older_requests(false, &chart);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].chart, 11);
        assert_eq!(asked[0].before, T0 + STEP * 30);
    }

    #[test]
    fn the_last_loaded_chart_stays_kept_until_the_formula_has_loaded() {
        // Wechsel von SPY auf eine Formel mit Tippfehler: Gespeichert bleibt
        // SPY, bis alle Ticker geladen haben (Codex Formeln R1).
        let spy = ChartSpec {
            symbol: "SPY".into(),
            exchange: None,
            bar_size: BarSize::M5,
        };
        let f = offline(Formula::parse("A/BX").unwrap(), BarSize::M5, 10)
            .with_kept(Some(spy.clone()))
            .with_kept_continuous(true);
        let mut pane = Pane::new(1, f.empty_chart(), None, metrics());
        pane.formula = Some(f);
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 5, 100.0));
        assert_eq!(pane.kept(), Some(&spy));
        assert!(pane.saved_continuous(), "SPY war fortlaufend gemerkt");
        pane.event_from(11, stock(2, "BX"));
        let loaded = pane.event_from(11, snapshot(0, 5, 50.0));
        assert!(loaded.kept);
        assert_eq!(pane.kept().unwrap().symbol, "=A/BX");
        assert!(!pane.saved_continuous());
    }

    #[test]
    fn a_formula_without_values_does_not_load_older_bars() {
        // `A/(A-A)` hat zu jeder Zeit beider Teile keinen Wert: Ältere
        // Kerzen brächten keine (Codex Formeln R2).
        let mut pane = pane_with("A/(B-B)");
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 10, 100.0));
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(5, 10, 50.0));
        assert!(pane.chart.bars.is_empty());
        let chart = pane.chart.clone();
        let f = pane.formula.as_mut().unwrap();
        assert!(f.older_requests(true, &chart).is_empty());
        assert!(f.older_requests(false, &chart).is_empty());
    }

    #[test]
    fn a_new_bar_of_either_part_matches_a_full_recombine() {
        let mut pane = pane_with("A-B*2");
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 20, 100.0));
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(0, 20, 30.0));
        assert_eq!(pane.chart.bars.len(), 20);
        // B bekommt Kerze 20, A noch nicht: keine neue gemeinsame Kerze.
        pane.event_from(
            11,
            LiveEvent::Update {
                session: 1,
                bar: bar(20, 31.0),
            },
        );
        assert_eq!(pane.chart.bars.len(), 20);
        assert_eq!(pane.chart.bars, full_recombine(&pane));
        // Dann A: Kerze 20 ist gemeinsam; danach laufende Kurse beider.
        for (id, close) in [(10, 101.0), (10, 99.5), (11, 29.75), (10, 100.25)] {
            pane.event_from(
                id,
                LiveEvent::Update {
                    session: 1,
                    bar: bar(20, close),
                },
            );
            assert_eq!(pane.chart.bars, full_recombine(&pane), "{id} {close}");
        }
        assert_eq!(pane.chart.bars.len(), 21);
        // Ein Spread um null: Der Tick folgt der ganzen Reihe.
        pane.event_from(
            11,
            LiveEvent::Update {
                session: 1,
                bar: bar(21, 50.0),
            },
        );
        pane.event_from(
            10,
            LiveEvent::Update {
                session: 1,
                bar: bar(21, 100.0),
            },
        );
        assert_eq!(pane.chart.bars, full_recombine(&pane));
        assert_eq!(pane.chart.bars.last().unwrap().close, 0.0);
    }

    #[test]
    fn a_new_bar_size_applies_to_the_formula() {
        let mut pane = pane_with("A/B");
        pane.event_from(10, stock(1, "A"));
        pane.event_from(10, snapshot(0, 5, 100.0));
        pane.event_from(11, stock(2, "B"));
        pane.event_from(11, snapshot(0, 5, 50.0));
        assert!(!pane.chart.bars.is_empty());
        // Ohne Worker wechselt kein Teil; die Formel nimmt die Größe an.
        let f = pane.formula.as_mut().unwrap();
        let chart = f.switch_size(BarSize::H1).unwrap();
        assert!(chart.bars.is_empty());
        assert_eq!(f.bar_size(), BarSize::H1);
        assert!(f.switch_size(BarSize::H1).is_none());
        assert_eq!(f.chart_spec().bar_size, BarSize::H1);
    }
}
