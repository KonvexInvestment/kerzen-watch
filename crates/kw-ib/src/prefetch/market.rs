//! Zusatzdaten für die Marktübersicht. Nur der bestehende Vorlader liest
//! den Cache und nutzt die gemeinsame Hintergrundfreigabe für Nachfragen.
use super::*;
use crate::quotes::Listed;
use jiff::{ToSpan, civil::Date};
use kw_core::{Bar, BarContext, chart::intraday_trading_date};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Needs {
    pub daily: bool,
    pub intraday: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub key: String,
    pub series: SeriesKey,
    pub epoch: u64,
    pub data: Data,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    /// Schluss vor einer Woche, einem Monat und einem Jahr, Hoch über 52 Wochen.
    Daily([Option<f64>; 4]),
    Session(Vec<f64>),
}

fn daily(bars: &[Bar], tz: &TimeZone) -> [Option<f64>; 4] {
    let date = |b: &Bar| {
        Timestamp::from_second(b.time)
            .ok()
            .map(|ts| tz.to_datetime(ts).date())
    };
    let Some(end) = bars.last().and_then(date) else {
        return [None; 4];
    };
    let prior = |target: Option<Date>| {
        let d = target?;
        let i = bars.partition_point(|b| date(b).is_some_and(|t| t <= d));
        let b = bars.get(i.checked_sub(1)?)?;
        // Kein Vergleich über eine Datenlücke oder mit einer zu kurzen Reihe.
        (date(b)? >= d.checked_sub(7.days()).ok()? && b.close > 0.).then_some(b.close)
    };
    let year_start = end.checked_sub(52.weeks()).ok();
    let high = prior(year_start).and_then(|_| {
        let start = bars.partition_point(|b| date(b) <= year_start);
        bars[start..]
            .iter()
            .map(|b| b.high)
            .reduce(f64::max)
            .filter(|h| *h > 0.)
    });
    [
        prior(end.checked_sub(7.days()).ok()),
        prior(end.checked_sub(1.month()).ok()),
        prior(end.checked_sub(1.year()).ok()),
        high,
    ]
}

fn values(inst: &Instrument, size: BarSize, bars: &[Bar]) -> Option<Data> {
    let zone = inst.exchange_time_zone()?;
    if size == BarSize::D1 {
        return Some(Data::Daily(daily(bars, &zone)));
    }
    let ctx = BarContext {
        bar_size: size,
        kind: inst.kind,
        currency: &inst.currency,
        zone: &zone,
        extended_hours: false,
        weekend_from: None,
        weekend_end: None,
        hours: inst.hours_for(false),
    };
    let session = intraday_trading_date(bars.last()?.time, &ctx)?;
    let mut closes: Vec<_> = bars
        .iter()
        .rev()
        .take_while(|b| intraday_trading_date(b.time, &ctx) == Some(session))
        .map(|b| b.close)
        .collect();
    closes.reverse();
    Some(Data::Session(closes))
}

#[derive(Default)]
pub(super) struct Queue {
    list: Vec<Listed>,
    next: usize,
    needs: Needs,
    served: HashMap<(String, SeriesKey), (u64, Instant)>,
    reload: HashSet<SeriesKey>,
}
impl Queue {
    pub fn set(&mut self, list: Vec<Listed>, needs: Needs) {
        self.served
            .retain(|(symbol, _), _| list.iter().any(|l| &l.key == symbol));
        self.list = list;
        self.needs = needs;
    }
    pub fn idle(&self) -> bool {
        self.list.is_empty() || self.needs == Needs::default()
    }

    /// Freie Cachetreffer bündeln. Höchstens eine IB-Historienabfrage pro
    /// Durchlauf, keine eigenen Verbindungen und keine zusätzlichen Kursabos.
    pub fn step(&mut self, hub: &Hub, session: &mut Session, send: &impl Fn(Update)) -> bool {
        if self.idle() {
            return false;
        }
        let now = Instant::now();
        let wall = Timestamp::now().as_second();
        let mut used = false;
        // Nach jeder Abfrage beim nächsten Paar aus Symbol und Kerzengröße
        // fortsetzen. Wiederholte Fehler am Anfang dürfen nicht die letzten
        // Zeilen verdrängen.
        let jobs = 2 * self.list.len();
        let start = self.next % jobs;
        for offset in 0..jobs {
            let index = (start + offset) % jobs;
            let l = &self.list[index / 2];
            let (size, wanted, interval) = if index.is_multiple_of(2) {
                (BarSize::D1, self.needs.daily, 3600)
            } else {
                (BarSize::M5, self.needs.intraday, 300)
            };
            if !wanted {
                continue;
            }
            let Some(inst) = hub.instrument_in_memory(&l.spec, None) else {
                continue;
            };
            let key = Hub::series_key(&inst, size);
            let id = (l.key.clone(), key);
            let epoch = hub.epoch(&key);
            if self
                .served
                .get(&id)
                .is_some_and(|(ep, until)| *ep == epoch && *until > now)
            {
                continue;
            }
            let active = hub.streaming(&key);
            let saved = hub.series_tail(&key).and_then(|(_, at, ..)| at);
            let fresh = saved.is_some_and(|ts| ts <= wall && wall.saturating_sub(ts) < interval);
            let mut ok = fresh || active;
            if !ok {
                if used || !session.background_turn_when_quiet(QUIET) {
                    continue;
                }
                used = true;
                self.next = index + 1;
                let force = self.reload.remove(&key);
                match refresh_history(hub, session, inst.clone(), key, force) {
                    RefreshOutcome::NeedFull => {
                        self.reload.insert(key);
                        continue;
                    }
                    RefreshOutcome::Stored => ok = true,
                    RefreshOutcome::Skipped => continue,
                    RefreshOutcome::Failed => {}
                }
            }
            let cached = ok.then(|| hub.cached_series(&key)).flatten();
            let data = cached
                .as_ref()
                .and_then(|(series, _)| values(&inst, size, series.bars()));
            let until = if data.is_some() {
                Duration::from_secs(interval as u64)
            } else {
                Duration::from_secs(60)
            };
            let epoch = cached.as_ref().map_or_else(|| hub.epoch(&key), |(_, e)| *e);
            self.served.insert(id, (epoch, now + until));
            let data = data.unwrap_or_else(|| {
                if size == BarSize::D1 {
                    Data::Daily([None; 4])
                } else {
                    Data::Session(Vec::new())
                }
            });
            send(Update {
                key: l.key.clone(),
                series: key,
                epoch,
                data,
            });
        }
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_lengths_and_weekends_use_the_last_available_close() {
        let bars: Vec<Bar> = (0..=370)
            .map(|d| {
                let p = 100. + f64::from(d);
                Bar {
                    time: i64::from(d) * 86400,
                    open: p,
                    high: p + 1.,
                    low: p,
                    close: p,
                    volume: 0.,
                }
            })
            .filter(|b| b.time != 363 * 86400)
            .collect();
        assert_eq!(
            daily(&bars, &TimeZone::UTC),
            [Some(462.), Some(439.), Some(105.), Some(471.)]
        );
        assert_eq!(
            daily(&bars[360..], &TimeZone::UTC),
            [Some(462.), None, None, None]
        );
    }
}
