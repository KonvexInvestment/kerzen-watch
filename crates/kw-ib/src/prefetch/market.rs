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

/// Nur für veraltete Reihen, die noch auf ihre Hintergrundabfrage warten.
/// Der Hub erhöht die Revision auch bei Backfills und beim Verwerfen.
#[derive(Clone, Copy)]
struct Waiting {
    key: SeriesKey,
    epoch: u64,
    revision: u64,
    saved_at: Option<i64>,
}

impl Waiting {
    fn read(hub: &Hub, key: SeriesKey, epoch: u64, previous: Option<Self>) -> Option<Self> {
        if let Some(w) = previous
            && w.key == key
            && w.epoch == epoch
            && w.revision == hub.series_revision(&key)
        {
            return Some(w);
        }
        let (_, saved_at, epoch, revision) = hub.series_tail(&key)?;
        Some(Self {
            key,
            epoch,
            revision,
            saved_at,
        })
    }
}

#[derive(Default)]
pub(super) struct Queue {
    list: Vec<Listed>,
    next: usize,
    needs: Needs,
    served: HashMap<(String, SeriesKey), (u64, Instant)>,
    reload: HashSet<SeriesKey>,
    /// Zwei Zeitstempel je Zeile (Tag und Intraday), unabhängig von der Länge der Historie.
    waiting: Vec<Option<Waiting>>,
}
impl Queue {
    pub fn set(&mut self, list: Vec<Listed>, needs: Needs) {
        self.served
            .retain(|(symbol, _), _| list.iter().any(|l| &l.key == symbol));
        self.waiting = vec![None; 2 * list.len()];
        self.list = list;
        self.needs = needs;
    }
    pub fn idle(&self) -> bool {
        self.list.is_empty() || self.needs == Needs::default()
    }

    /// Freie Cachetreffer bündeln. Höchstens eine IB-Historienabfrage pro
    /// Durchlauf, keine eigenen Verbindungen und keine zusätzlichen Kursabos.
    pub fn step(&mut self, hub: &Hub, session: &mut Session, send: &impl Fn(Update)) -> bool {
        self.scan(hub, send, |inst, key, force| {
            session
                .background_turn_when_quiet(QUIET)
                .then(|| refresh_history(hub, session, inst.clone(), key, force))
        })
    }

    /// `refresh` liefert `None`, solange die Freigabe für eine Abfrage fehlt.
    fn scan(
        &mut self,
        hub: &Hub,
        send: &impl Fn(Update),
        mut refresh: impl FnMut(&Instrument, SeriesKey, bool) -> Option<RefreshOutcome>,
    ) -> bool {
        if self.idle() {
            return false;
        }
        let now = Instant::now();
        let wall = Timestamp::now().as_second();
        let mut used = false;
        let mut tried = false;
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
            // Die erste fällige Reihe immer neu prüfen. Bei den übrigen
            // würde eine Liste mit mehr als RAM_SERIES Reihen sonst in
            // jeder Runde erneut alle Dateien aus dem Speicher verdrängen.
            let prior = self.waiting[index].take().filter(|_| tried);
            let tail = if active {
                None
            } else {
                Waiting::read(hub, key, epoch, prior)
            };
            let fresh = tail
                .and_then(|w| w.saved_at)
                .is_some_and(|ts| ts <= wall && wall.saturating_sub(ts) < interval);
            let mut ok = fresh || active;
            if !ok {
                tried = true;
                let outcome = if used {
                    None
                } else {
                    refresh(&inst, key, self.reload.contains(&key))
                };
                let Some(outcome) = outcome else {
                    self.waiting[index] = tail;
                    continue;
                };
                used = true;
                self.next = index + 1;
                self.reload.remove(&key);
                match outcome {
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

    fn setup(n: usize, counts: [usize; 2]) -> (tempfile::TempDir, Hub, Queue) {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(crate::ib::Endpoint {
            host: "localhost".into(),
            port: 1,
            client_id: 81,
        })
        .with_cache(dir.path().to_owned());
        let mut list = Vec::new();
        for i in 1..=n {
            let mut inst = crate::cache::tests::instrument();
            inst.con_id = i as i64;
            inst.symbol = format!("K{i}");
            let spec = InstrumentSpec::parse(&inst.symbol, None);
            hub.remember(&spec, None, &inst);
            for (size, count) in [BarSize::D1, BarSize::M5].into_iter().zip(counts) {
                let bars: Vec<_> = (0..count)
                    .map(|j| {
                        let p = 101. + ((j * 13) % 1097) as f64 / 100.;
                        Bar {
                            time: 1_600_000_000 + j as i64 * size.seconds(),
                            open: p,
                            high: p + 1.,
                            low: p - 1.,
                            close: p + 0.2,
                            volume: 10000. + j as f64,
                        }
                    })
                    .collect();
                let stale = CachedSeries::new(size, bars, 0)
                    .unwrap()
                    .with_saved_at(Some(1_600_000_000));
                assert!(hub.store_series(&Hub::series_key(&inst, size), stale));
            }
            list.push(Listed {
                key: inst.symbol,
                spec,
                background: false,
            });
        }
        let mut queue = Queue::default();
        queue.set(
            list,
            Needs {
                daily: true,
                intraday: true,
            },
        );
        (dir, hub, queue)
    }

    #[test]
    fn waiting_rows_do_not_evict_the_whole_cache_every_turn() {
        let (dir, hub, mut queue) = setup(crate::hub::RAM_SERIES / 2 + 1, [1, 1]);
        let blocked = |q: &mut Queue| {
            assert!(!q.scan(&hub, &|_| panic!("veraltete Reihe"), |_, _, _| None));
        };
        blocked(&mut queue);
        // Die zuletzt geladene Reihe steht noch im Speicher. Ein erneuter
        // Durchlauf über alle Dateien würde sie verdrängen.
        let key = queue.waiting.last().unwrap().unwrap().key;
        crate::cache::DiskCache::new(dir.path().to_owned()).remove_series(&key);
        blocked(&mut queue);
        assert!(hub.cached_series(&key).is_some());
        queue.set(Vec::new(), Needs::default());
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn fresh_writes_are_delivered_behind_a_failed_request() {
        let (_dir, hub, mut queue) = setup(2, [1, 1]);
        assert!(!queue.scan(&hub, &|_| unreachable!(), |_, _, _| None));
        let key = queue.waiting[3].unwrap().key;
        let (cached, _) = hub.cached_series(&key).unwrap();
        let fresh = cached.with_saved_at(Some(Timestamp::now().as_second()));
        assert!(hub.store_series(&key, fresh.clone()));
        let sent = std::cell::RefCell::new(Vec::new());
        let send = |update: Update| {
            sent.borrow_mut()
                .push((update.series, update.epoch, update.data))
        };
        assert!(queue.scan(&hub, &send, |_, _, _| Some(RefreshOutcome::Failed)));
        assert_eq!(sent.borrow().len(), 2);
        let expected = Data::Session(vec![fresh.bars()[0].close]);
        assert_eq!(sent.borrow()[1], (key, 0, expected.clone()));
        // Die Epoche übersteuert auch die Sperrfrist einer bedienten Zeile.
        assert!(
            hub.invalidate_series(&key, 0, hub.series_revision(&key))
                .is_some()
        );
        assert!(hub.store_series(&key, fresh));
        assert!(!queue.scan(&hub, &send, |_, _, _| None));
        assert_eq!(sent.borrow()[2], (key, 1, expected));
    }

    #[test]
    fn full_retry_keeps_its_turn_after_skips_and_a_denied_request() {
        let (_dir, hub, mut queue) = setup(1, [1, 1]);
        let mut asked = vec![];
        for result in [
            Some(RefreshOutcome::NeedFull),
            Some(RefreshOutcome::Skipped),
            None,
            Some(RefreshOutcome::Failed),
        ] {
            let used = queue.scan(&hub, &|_| {}, |_, key, force| {
                asked.push((key.bar_size, force));
                result
            });
            assert_eq!(used, result.is_some());
        }
        use BarSize::{D1, M5};
        assert_eq!(
            asked,
            [
                (D1, false),
                (M5, false),
                (D1, true),
                (M5, false),
                (D1, true)
            ]
        );
    }

    #[test]
    #[ignore = "Laufzeitmessung mit synthetischen Cache-Dateien im Release-Build"]
    fn bench_market_waiting() {
        for reuse in [false, true] {
            let (_dir, hub, mut queue) = setup(50, [1260, 546]);
            let mut times = Vec::new();
            for _ in 0..12 {
                if !reuse {
                    // Vergleichslauf: Zeitstempel jeder wartenden Reihe erneut lesen.
                    queue.waiting.fill(None);
                }
                let start = Instant::now();
                assert!(queue.scan(&hub, &|_| {}, |_, key, _| {
                    // Wie bei Verbindungsabbruch nach dem Lesen der Basisreihe.
                    assert!(std::hint::black_box(hub.cached_series_versioned(&key)).is_some());
                    Some(RefreshOutcome::Failed)
                }));
                times.push(start.elapsed());
            }
            let cold = times.remove(0);
            times.sort_unstable();
            println!(
                "50 Symbole × 2 Reihen, Wiederverwendung {reuse}, erster Durchlauf {cold:?}, Median der folgenden 11 {:?}",
                times[5]
            );
        }
    }
}
