//! kerzen-watch: Kerzen-Chart in einem nativen Fenster.
//!
//! S2: `kerzen-watch --file fixtures/real/<datei>.json` zeigt die letzten
//! Kerzen einer Testdatei.

mod app;
mod chart;
mod frame;
mod logger;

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
    #[arg(long, value_name = "DATEI", required_unless_present = "lizenzen")]
    file: Option<PathBuf>,
    /// Lizenz der mitgelieferten Schrift (Fira Mono, SIL OFL 1.1) ausgeben
    #[arg(long)]
    lizenzen: bool,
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
    let Some(file) = cli.file else {
        return ExitCode::from(2);
    };
    let chart = match Chart::load(&file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("kerzen-watch: {e}");
            return ExitCode::from(2);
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
