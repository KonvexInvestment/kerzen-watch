//! Start-Bench (Funktion „Schneller“):
//! `cargo run --release -p kerzen-watch -- --bench-start [--bench-fenster N] [--bench-kerzen K]`.
//!
//! Misst ohne Fenster und ohne TWS die Schritte, die beim Start bis zum
//! ersten Bild mit Kerzen laufen, jeden für sich:
//!
//! - GPU: Instanz, Adapter, Gerät.
//! - Schriftmaße ([`kw_render::metrics`]).
//! - Je Fenster ein Renderer, so wie die App sie anlegt.
//! - Cache: Ein künstlicher Cache in einem eigenen Ordner mit einem
//!   Kontrakt und je Fenster einer Reihe von K Kerzen. Gemessen wird vom
//!   Start des Workers bis zu den Kerzen in [`Live`] mit Achsen, wie im
//!   Fenster. Die TWS-Adresse ist ein geschlossener Port: Die Kerzen aus
//!   dem Cache kommen vor der Verbindung.
//! - Erstes Bild je Fenster offscreen in der Größe des Systems, mit Warten
//!   auf die GPU.
//!
//! Für einen kalten Start den Bench mehrmals als eigenen Prozess laufen
//! lassen; ein Lauf allein misst schon den ersten Aufbau im Prozess.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kw_core::cache::CachedSeries;
use kw_core::{Bar, BarSize, ChartLayout, Instrument, InstrumentKind, Navigator, chart_scene};
use kw_ib::cache::{DiskCache, SeriesKey, StoredInstrument, spec_key};
use kw_ib::hub::Hub;
use kw_ib::ib::Endpoint;
use kw_ib::select::InstrumentSpec;
use kw_ib::worker::{LiveEvent, LiveRequest, Worker, use_rth};
use kw_render::{Headless, Offscreen, Palette, Renderer, TARGET_FORMAT};

use crate::bench::{BenchConfig, layout_for};
use crate::chart::Axes;
use crate::live::Live;
use crate::timing;

/// Ein gemessener Schritt.
#[derive(Debug, Clone)]
pub struct Phase {
    pub name: String,
    pub took: Duration,
}

/// Ergebnis eines Laufs.
#[derive(Debug, Clone)]
pub struct Report {
    pub phases: Vec<Phase>,
    pub windows: usize,
    pub bars: usize,
    pub size: (u32, u32),
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = format!(
            "kerzen-watch Start-Bench\n{} Fenster, je {} Kerzen aus dem Cache, Bild {} × {} px\n",
            self.windows, self.bars, self.size.0, self.size.1
        );
        let mut sum = Duration::ZERO;
        for p in &self.phases {
            sum += p.took;
            out.push_str(&format!("{}: {}\n", p.name, timing::ms(p.took)));
        }
        out.push_str(&format!("Summe: {}\n", timing::ms(sum)));
        out
    }
}

/// Künstliche Stunden-Kerzen ab einem festen Zeitpunkt.
fn bars(count: usize) -> Vec<Bar> {
    let start = 1_700_000_000_i64 - 1_700_000_000 % 3600;
    (0..count)
        .map(|i| {
            let base = 100.0 + (i as f64 * 0.1).sin() * 5.0;
            Bar {
                time: start + i as i64 * 3600,
                open: base,
                high: base + 1.0,
                low: base - 1.0,
                close: base + 0.5,
                volume: 0.0,
            }
        })
        .collect()
}

fn instrument(con_id: i64, symbol: &str) -> Instrument {
    Instrument {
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
    }
}

/// Legt den künstlichen Cache an: je Fenster ein Kontrakt `BENCHn` mit
/// einer Reihe von `count` Kerzen.
fn seed(dir: &std::path::Path, windows: usize, count: usize) -> Result<Vec<String>, String> {
    let disk = DiskCache::new(dir.to_path_buf());
    let until = jiff::Timestamp::now().as_second() + 86_400;
    let mut stored = Vec::new();
    let mut symbols = Vec::new();
    for w in 0..windows {
        let symbol = format!("BENCH{w}");
        let i = instrument(1 + w as i64, &symbol);
        let key = SeriesKey {
            con_id: i.con_id,
            bar_size: BarSize::H1,
            use_rth: use_rth(&i),
            continuous: false,
        };
        let series = CachedSeries::new(BarSize::H1, bars(count), i64::MAX)
            .map_err(|e| format!("Reihe: {e}"))?;
        if !disk.save_series(&key, &series) {
            return Err("Reihe nicht gespeichert".into());
        }
        stored.push(StoredInstrument {
            spec: spec_key(&InstrumentSpec::parse(&symbol, None)),
            month: None,
            until,
            instrument: i,
        });
        symbols.push(symbol);
    }
    disk.save_instruments(&stored);
    Ok(symbols)
}

/// Port, auf dem niemand hört.
fn closed_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

pub fn run(windows: usize, count: usize) -> Result<Report, String> {
    let config = BenchConfig::for_this_system(1);
    let mut phases = Vec::new();
    let mut time = |name: String, t0: Instant| {
        phases.push(Phase {
            name,
            took: t0.elapsed(),
        });
    };
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "kerzen-watch-start-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let symbols = seed(&dir, windows, count);
    let result = (|| -> Result<(), String> {
        let symbols = symbols?;
        let t0 = Instant::now();
        let gpu = Headless::new().map_err(|e| format!("GPU: {e}"))?;
        time("GPU (Instanz, Adapter, Gerät)".into(), t0);
        let t0 = Instant::now();
        let metrics = kw_render::metrics();
        time("Schriftmaße".into(), t0);
        let mut renderers = Vec::new();
        for w in 0..windows {
            let t0 = Instant::now();
            renderers.push(Renderer::new(
                &gpu.device,
                &gpu.queue,
                TARGET_FORMAT,
                Palette::default(),
            ));
            time(format!("Renderer Fenster {}", w + 1), t0);
        }
        // Cache bis in die Reihe, alle Fenster zusammen wie beim Start.
        let hub = Arc::new(
            Hub::new(Endpoint {
                host: "127.0.0.1".into(),
                port: closed_port()?,
                client_id: 81,
            })
            .with_cache(dir.clone()),
        );
        let t0 = Instant::now();
        let mut charts = Vec::new();
        for symbol in &symbols {
            let spec = InstrumentSpec::parse(symbol, None);
            let (tx, rx) = mpsc::channel();
            let worker = Worker::start(
                hub.clone(),
                LiveRequest {
                    spec: spec.clone(),
                    month: None,
                    bar_size: BarSize::H1,
                    extended_hours: false,
                    continuous: false,
                },
                move |e| tx.send(e).is_ok(),
            )
            .map_err(|e| e.to_string())?;
            let mut live = Live::new(symbol, BarSize::H1, None)
                .with_request(spec, None)
                .with_clock(t0);
            live.set_worker(worker);
            let chart = live.empty_chart();
            let axes = Axes::new(&chart, metrics);
            charts.push((live, chart, Navigator::new(0.01), axes, rx));
        }
        for (live, chart, nav, axes, rx) in &mut charts {
            let deadline = t0 + Duration::from_secs(10);
            while live.stopwatch().cached.is_none() {
                let wait = deadline.saturating_duration_since(Instant::now());
                let event: LiveEvent = rx
                    .recv_timeout(wait)
                    .map_err(|_| "keine Kerzen aus dem Cache".to_owned())?;
                let applied = live.apply(event, chart, nav);
                if let Some(change) = applied.data {
                    axes.update(chart, change);
                }
            }
        }
        time(format!("Cache bis in die Reihe, {windows} Fenster"), t0);
        for (w, ((live, chart, nav, axes, _), renderer)) in
            charts.iter_mut().zip(&mut renderers).enumerate()
        {
            let t0 = Instant::now();
            let target = Offscreen::new(&gpu.device, config.width, config.height, TARGET_FORMAT);
            let layout: ChartLayout = layout_for(&config, axes);
            let view = nav.layout(&chart.bars, layout.plot, config.scale);
            let scene = chart_scene(&chart.bars, &view, &layout, axes.decor(), nav.cursor());
            renderer
                .prepare(
                    &gpu.device,
                    &gpu.queue,
                    config.width,
                    config.height,
                    config.scale,
                    &scene,
                )
                .map_err(|e| format!("Text: {e}"))?;
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("start"),
                });
            renderer
                .render(&mut encoder, target.view())
                .map_err(|e| format!("Text: {e}"))?;
            let index = gpu.queue.submit(Some(encoder.finish()));
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(index),
                    timeout: Some(Duration::from_secs(10)),
                })
                .map_err(|e| format!("GPU: {e}"))?;
            renderer.after_frame();
            time(format!("Erstes Bild Fenster {}", w + 1), t0);
            live.stop();
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result?;
    Ok(Report {
        phases,
        windows,
        bars: count,
        size: (config.width, config.height),
    })
}
