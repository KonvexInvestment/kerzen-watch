//! kerzen-watch: Kerzen-Chart in einem nativen Fenster.
//!
//! - S2: `kerzen-watch --file fixtures/real/<datei>.json` zeigt die letzten
//!   Kerzen einer Testdatei.
//! - S3: Verschieben und Zoomen im Fenster; `kerzen-watch --bench` misst
//!   offscreen (nur im Release-Build); `--synthetic --auto-pan 10` verschiebt
//!   im echten Fenster für die Messung des Bildtakts.

mod app;
mod bench;
mod chart;
mod frame;
mod input;
mod logger;
mod pace;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use winit::event_loop::{ControlFlow, EventLoop};

use crate::app::{App, UserEvent};
use crate::chart::Chart;

/// Kerzen-Chart aus einer Testdatei.
#[derive(Debug, Parser)]
#[command(name = "kerzen-watch", version)]
struct Cli {
    /// Testdatei im Schema von kw-probe fetch
    #[arg(long, value_name = "DATEI", required_unless_present_any = ["lizenzen", "bench", "synthetic"])]
    file: Option<PathBuf>,
    /// 100 000 künstliche Kerzen wie im Bench statt einer Testdatei
    #[arg(long, conflicts_with_all = ["file", "lizenzen", "bench"])]
    synthetic: bool,
    /// Nach dem Start so viele Sekunden in jedem Bild verschieben (Messung des Bildtakts)
    #[arg(long, value_name = "SEKUNDEN", conflicts_with_all = ["lizenzen", "bench"])]
    auto_pan: Option<u64>,
    /// Lizenz der mitgelieferten Schrift (Fira Mono, SIL OFL 1.1) ausgeben
    #[arg(long)]
    lizenzen: bool,
    /// Bench (Beweis 7): 100 000 künstliche Kerzen offscreen, nur im Release-Build
    #[arg(long, conflicts_with_all = ["file", "lizenzen"])]
    bench: bool,
    /// Schritte des Bench-Skripts (1 bis 1 000 000); gemessen werden die,
    /// die die Ansicht ändern
    #[arg(long, default_value_t = 3000, requires = "bench")]
    bench_frames: usize,
    /// Zielgröße im Bench statt der des Systems, etwa 2880x5120
    #[arg(long, value_name = "BxH", value_parser = parse_size, requires = "bench")]
    bench_size: Option<(u32, u32)>,
    /// Skalierung im Bench statt der des Systems
    #[arg(long, requires = "bench")]
    bench_scale: Option<f64>,
}

/// `BxH` in Pixeln, beide größer als 0.
fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("{s:?}: erwartet BxH, etwa 2880x5120"))?;
    let w: u32 = w.parse().map_err(|_| format!("Breite {w:?} ungültig"))?;
    let h: u32 = h.parse().map_err(|_| format!("Höhe {h:?} ungültig"))?;
    if w == 0 || h == 0 {
        return Err("Breite und Höhe müssen größer als 0 sein".into());
    }
    Ok((w, h))
}

fn run_bench(cli: &Cli) -> ExitCode {
    if cfg!(debug_assertions) {
        eprintln!(
            "kerzen-watch: Bench nur im Release-Build: cargo run --release -p kerzen-watch -- --bench"
        );
        return ExitCode::from(2);
    }
    let mut config = bench::BenchConfig::for_this_system(cli.bench_frames);
    if let Some((w, h)) = cli.bench_size {
        (config.width, config.height) = (w, h);
    }
    if let Some(scale) = cli.bench_scale {
        let (lo, hi) = kw_core::nav::SCALE_RANGE;
        if !(lo..=hi).contains(&scale) {
            eprintln!("kerzen-watch: Skalierung {scale} ungültig, erlaubt {lo} bis {hi}");
            return ExitCode::from(2);
        }
        config.scale = scale;
    }
    match bench::run(config) {
        Ok(report) => {
            println!("{}", report.text());
            if report.passed() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("kerzen-watch: Bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    logger::install();
    let cli = Cli::parse();
    if cli.lizenzen {
        println!(
            "kerzen-watch: MIT oder Apache-2.0.\n\nMitgelieferte Schrift Fira Mono:\n\n{}",
            kw_render::text::FONT_LICENSE
        );
        return ExitCode::SUCCESS;
    }
    if cli.bench {
        return run_bench(&cli);
    }
    let chart = if cli.synthetic {
        Chart {
            title: format!("kerzen-watch – {} künstliche Kerzen", bench::BARS),
            bars: bench::synthetic_bars(bench::BARS),
            min_tick: 0.25,
        }
    } else {
        let Some(file) = cli.file else {
            return ExitCode::from(2);
        };
        match Chart::load(&file) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("kerzen-watch: {e}");
                return ExitCode::from(2);
            }
        }
    };
    log::info!("{}: {} Kerzen", chart.title, chart.bars.len());
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("kerzen-watch: Ereignisschleife nicht verfügbar: {e}");
            return ExitCode::FAILURE;
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new(chart, event_loop.create_proxy());
    if let Some(seconds) = cli.auto_pan {
        app = app.with_auto_pan(std::time::Duration::from_secs(seconds));
    }
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("kerzen-watch: Ereignisschleife: {e}");
        return ExitCode::FAILURE;
    }
    match app.failure() {
        Some(message) => {
            eprintln!("kerzen-watch: {message}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}
