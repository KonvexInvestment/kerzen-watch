//! kerzen-watch: Kerzen-Chart in einem nativen Fenster.
//!
//! - S2: `kerzen-watch --file fixtures/real/<datei>.json` zeigt die letzten
//!   Kerzen einer Testdatei.
//! - S3: Verschieben und Zoomen im Fenster; `kerzen-watch --bench` misst
//!   offscreen (nur im Release-Build); `--synthetic --auto-pan 10` verschiebt
//!   im echten Fenster für die Messung des Bildtakts.
//! - S4: Preisachse, Zeitachse in Börsenzeit und Fadenkreuz im selben Fenster.
//! - S5: `kerzen-watch SYMBOL BARSIZE [--month] [--exchange] [--host --port
//!   --client-id] [--record]` zeigt den Chart live von der TWS, nur lesend.
//! - Alltag: `kerzen-watch` ohne Argumente (Doppelklick auf das Programm)
//!   zeigt den zuletzt gezeigten Live-Chart ([`zuletzt`]); im Fenster
//!   wechseln Symbol und Kerzengröße per Tastatur ([`entry`]). Unter
//!   Windows öffnet das Programm kein Konsolenfenster; aus einer Konsole
//!   gestartet, schreibt es in diese.
//! - Mehrere Charts: Ohne Argumente kommen alle zuletzt offenen Fenster
//!   zurück; Befehl + N bzw. Strg + N öffnet ein weiteres. Alle teilen sich
//!   eine TWS-Verbindung mit der Client-ID des Systems. Mit `--record` gibt
//!   es nur ein Fenster: Der Mitschnitt gilt einem Chart.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod alerts_store;
mod app;
mod bench;
mod bench_start;
mod bench_switch;
#[cfg(test)]
mod beweis9;
mod chart;
mod datenlinien;
mod drawings_store;
mod einstellungen;
mod entry;
mod formula_chart;
mod frame;
mod input;
mod lines;
mod live;
mod logger;
#[cfg(target_os = "macos")]
mod mobile;
#[cfg(target_os = "macos")]
mod nap;
mod notify;
mod pace;
mod pane;
mod research;
#[cfg(test)]
mod snapshot;
mod timing;
mod watchlist;
mod zuletzt;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use jiff::Timestamp;
use kw_core::BarSize;
use kw_ib::hub::Hub;
use kw_ib::ib::Endpoint;
use kw_ib::local::{configure_recording, host_label, redact, repo_root};
use kw_ib::select::{InstrumentSpec, parse_month};
use kw_ib::worker::LiveRequest;
use winit::event_loop::{ControlFlow, EventLoop};

use crate::app::{App, LiveSetup, UserEvent};
use crate::chart::Chart;
use crate::live::Live;
use crate::zuletzt::{ChartSpec, Saved, Zuletzt};

/// Client-ID je System (Projektregel): 81 am Mac, 82 unter Windows.
const DEFAULT_CLIENT_ID: i32 = if cfg!(windows) { 82 } else { 81 };

/// Kerzen-Chart live von der TWS, aus einer Testdatei oder künstlich. Ohne
/// Argumente der zuletzt gezeigte Live-Chart; im Fenster Symbol oder
/// Kerzengröße (1, 5, 15, 30, 60, 240, 1d, 1w) tippen und Enter oder oben
/// links anklicken.
#[derive(Debug, Parser)]
#[command(name = "kerzen-watch", version)]
#[command(group(clap::ArgGroup::new("quelle").args(["file", "synthetic"])))]
struct Cli {
    /// Live: Symbol, etwa SPY, VX oder RTY
    #[arg(
        value_name = "SYMBOL",
        requires = "bar_size",
        conflicts_with_all = ["file", "synthetic", "lizenzen", "bench", "auto_pan"]
    )]
    symbol: Option<String>,
    /// Live: Kerzengröße 1m, 5m, 15m, 30m, 1h, 4h, 1d oder 1w
    #[arg(value_name = "BARSIZE", requires = "symbol")]
    bar_size: Option<BarSize>,
    /// Live, Futures: Kontraktmonat JJJJ-MM; ohne Angabe der nächste nicht abgelaufene
    #[arg(long, value_name = "JJJJ-MM", requires = "symbol", value_parser = check_month)]
    month: Option<String>,
    /// Live: Primärbörse bei mehrdeutigen Aktien
    #[arg(long, requires = "symbol")]
    exchange: Option<String>,
    /// Live: Adresse der TWS [Standard: die zuletzt genutzte, sonst 127.0.0.1]
    #[arg(long, requires = "symbol")]
    host: Option<String>,
    /// Live: Port der TWS [Standard: der zuletzt genutzte, sonst 7496]
    #[arg(long, requires = "symbol")]
    port: Option<u16>,
    /// Live: eigene Client-ID [Standard: 81 am Mac, 82 unter Windows]
    #[arg(long, requires = "symbol")]
    client_id: Option<i32>,
    /// Live: jede Sitzung unter recordings/<lauf>/ mitschneiden, beim
    /// Schließen die Reihe des Charts als chart.json dazu (Beweise 10 und 12)
    #[arg(long, requires = "symbol")]
    record: bool,
    /// Testdatei im Schema von kw-probe fetch
    #[arg(long, value_name = "DATEI")]
    file: Option<PathBuf>,
    /// 100 000 künstliche Kerzen wie im Bench statt einer Testdatei
    #[arg(long, conflicts_with_all = ["file", "lizenzen", "bench"])]
    synthetic: bool,
    /// Nach dem Start so viele Sekunden in jedem Bild verschieben (Messung des Bildtakts)
    #[arg(
        long,
        value_name = "SEKUNDEN",
        requires = "quelle",
        conflicts_with_all = ["lizenzen", "bench"]
    )]
    auto_pan: Option<u64>,
    /// Lizenzen der Schriften (Fira Mono und Inter, SIL OFL 1.1) ausgeben
    #[arg(long)]
    lizenzen: bool,
    /// Bench (Beweis 7): 100 000 künstliche Kerzen offscreen, nur im Release-Build
    #[arg(long, conflicts_with_all = ["file", "lizenzen"])]
    bench: bool,
    /// Schritte des Bench-Skripts (1 bis 1 000 000); gemessen werden die,
    /// die die Ansicht ändern [Standard: 3000]
    #[arg(
        long,
        default_value_t = 3000,
        hide_default_value = true,
        requires = "bench"
    )]
    bench_frames: usize,
    /// Zielgröße im Bench statt der des Systems, etwa 2880x5120
    #[arg(long, value_name = "BxH", value_parser = parse_size, requires = "bench")]
    bench_size: Option<(u32, u32)>,
    /// Skalierung im Bench statt der des Systems
    #[arg(long, requires = "bench")]
    bench_scale: Option<f64>,
    /// Start-Bench ohne Fenster und TWS: GPU, Renderer, Cache und erstes Bild je Schritt
    #[arg(
        long,
        conflicts_with_all = ["symbol", "file", "synthetic", "lizenzen", "bench", "auto_pan"]
    )]
    bench_start: bool,
    /// Start-Bench: Zahl der Fenster
    #[arg(long, default_value_t = 3, requires = "bench_start")]
    bench_fenster: usize,
    /// Start-Bench: Kerzen je Reihe im Cache
    #[arg(long, default_value_t = 1500, requires = "bench_start")]
    bench_kerzen: usize,
    /// Wechsel-Bench an der TWS ohne Fenster: Start und Wechsel nach Skript,
    /// etwa "SPY 5m, QQQ, RTY, SPY, 1h, 5m"; "älter" lädt ältere Kerzen
    /// (die App darf nicht laufen)
    #[arg(
        long,
        value_name = "SKRIPT",
        conflicts_with_all = ["symbol", "file", "synthetic", "lizenzen", "bench", "auto_pan"]
    )]
    bench_wechsel: Option<String>,
    /// Wechsel-Bench: Cache-Ordner [Standard: ein neuer leerer, am Ende gelöscht]
    #[arg(long, value_name = "ORDNER", requires = "bench_wechsel")]
    bench_cache: Option<PathBuf>,
    /// Wechsel-Bench: so oft die Wechsel wiederholen (die erste Runde mit Start)
    #[arg(long, default_value_t = 2, requires = "bench_wechsel")]
    bench_runden: usize,
    /// Wechsel-Bench: Abstand der Wechsel in ms statt jeweils bis „live“
    #[arg(long, value_name = "MS", requires = "bench_wechsel")]
    bench_takt: Option<u64>,
    /// Wechsel-Bench: Kurse und Vorladen wie in der App, Symbole des Skripts als Watchlist
    #[arg(long, requires = "bench_wechsel")]
    bench_vorladen: bool,
}

/// Kontraktmonat `JJJJ-MM`, geprüft wie in `kw-probe`; weitergegeben wird
/// der Text, wie er kam.
fn check_month(s: &str) -> Result<String, String> {
    parse_month(s).map_err(|e| e.to_string())?;
    Ok(s.to_owned())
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
            "{}",
            error_line(
                "Bench nur im Release-Build: cargo run --release -p kerzen-watch -- --bench"
            )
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
            eprintln!(
                "{}",
                error_line(&format!(
                    "Skalierung {scale} ungültig, erlaubt {lo} bis {hi}"
                ))
            );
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
            eprintln!("{}", error_line(&format!("Bench: {e}")));
            ExitCode::FAILURE
        }
    }
}

fn run_bench_switch(cli: &Cli, script: &str) -> ExitCode {
    let steps = match bench_switch::parse_script(script) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}", error_line(&e));
            return ExitCode::from(2);
        }
    };
    let last = Zuletzt::load();
    let config = bench_switch::Config {
        endpoint: Endpoint {
            host: last.host,
            port: last.port,
            client_id: DEFAULT_CLIENT_ID,
        },
        cache: cli.bench_cache.clone(),
        rounds: cli.bench_runden,
        pace: cli.bench_takt.map(Duration::from_millis),
        prefetch: cli.bench_vorladen,
    };
    match bench_switch::run(config, &steps) {
        Ok(report) => {
            println!("{}", report.text());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", error_line(&format!("Wechsel-Bench: {e}")));
            ExitCode::FAILURE
        }
    }
}

/// Live-Charts des Starts: einer von der Kommandozeile, sonst (ohne Datei
/// und künstliche Reihe) die zuletzt offenen. Adresse und Port der TWS
/// kommen ohne Angabe vom letzten Mal.
fn live_target(cli: &Cli, last: &Zuletzt) -> Option<Zuletzt> {
    if let (Some(symbol), Some(bar_size)) = (&cli.symbol, cli.bar_size) {
        return Some(Zuletzt {
            host: cli.host.clone().unwrap_or_else(|| last.host.clone()),
            port: cli.port.unwrap_or(last.port),
            windows: vec![Saved {
                chart: cli_chart(symbol, cli.exchange.as_deref(), bar_size),
                ..Saved::default()
            }],
        });
    }
    (cli.file.is_none() && !cli.synthetic).then(|| last.clone())
}

/// Chart von der Kommandozeile: eine Formel wie `SPY/QQQ` (auch mit
/// Kennzeichen `=`) in ihrer Normalform mit Kennzeichen, sonst das Symbol.
fn cli_chart(symbol: &str, exchange: Option<&str>, bar_size: BarSize) -> ChartSpec {
    if exchange.is_none()
        && let Some(entry::Wish::Listed {
            symbol,
            exchange: Some(x),
        }) = entry::parse(symbol)
    {
        return ChartSpec {
            symbol,
            exchange: Some(x),
            bar_size,
        };
    }
    match cli_formula(symbol).and_then(Result::ok) {
        Some(f) if exchange.is_none() => ChartSpec {
            symbol: zuletzt::formula_mark(&f),
            exchange: None,
            bar_size,
        },
        _ => ChartSpec {
            symbol: symbol.to_ascii_uppercase(),
            exchange: exchange.map(str::to_ascii_uppercase),
            bar_size,
        },
    }
}

/// Windows: Ohne Konsolenfenster gebaut; aus einer Konsole gestartet,
/// schreibt das Programm in diese.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    #[allow(unsafe_code)]
    // SAFETY: AttachConsole hat keine Vorbedingungen. Ohne Konsole des
    // Elternprozesses scheitert es, und die Ausgabe bleibt stumm.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() -> ExitCode {
    timing::start();
    #[cfg(windows)]
    attach_console();
    logger::install();
    log::info!("Version {}", logger::VERSION);
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(code) => return code,
    };
    if cli.lizenzen {
        println!(
            "kerzen-watch: MIT oder Apache-2.0.\n\nMitgelieferte Schrift Fira Mono:\n\n{}\nInter:\n\n{}",
            kw_render::text::FONT_LICENSE,
            kw_render::text::INTER_LICENSE
        );
        return ExitCode::SUCCESS;
    }
    if cli.bench {
        return run_bench(&cli);
    }
    if cli.bench_start {
        return match bench_start::run(cli.bench_fenster.max(1), cli.bench_kerzen.max(2)) {
            Ok(report) => {
                println!("{}", report.text());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{}", error_line(&format!("Start-Bench: {e}")));
                ExitCode::FAILURE
            }
        };
    }
    if let Some(script) = &cli.bench_wechsel {
        return run_bench_switch(&cli, script);
    }
    // Vor jedem weiteren Thread: Mitschnitt einrichten oder geerbte
    // Variablen löschen.
    let record = match setup_recording(cli.record) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{}", error_line(&e.to_string()));
            return ExitCode::from(2);
        }
    };
    let target = live_target(&cli, &Zuletzt::load());
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!(
                "{}",
                error_line(&format!("Ereignisschleife nicht verfügbar: {e}"))
            );
            return ExitCode::FAILURE;
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let loaded_settings = einstellungen::load();
    let mut app = App::new(event_loop.create_proxy()).with_settings(loaded_settings);
    // Lebt bis zum Programmende und schreibt dann den letzten Stand.
    if let Some(mut t) = target {
        let endpoint = Endpoint {
            host: t.host.clone(),
            port: t.port,
            client_id: cli.client_id.unwrap_or(DEFAULT_CLIENT_ID),
        };
        log::info!(
            "Live: TWS {}:{}, Client-ID {}, {} Fenster",
            host_label(&endpoint.host),
            endpoint.port,
            kw_ib::local::client_id_label(endpoint.client_id),
            if record.is_some() { 1 } else { t.windows.len() }
        );
        // Mit Mitschnitt verbindet jeder Neustart neu wie in S5: Der
        // Nachbau zählt eine Sitzung je Verbindung (Codex Mehrere Charts R1).
        // Ohne Mitschnitt mit Cache im Benutzerordner; mit Mitschnitt fragt
        // jeder Chart voll ab wie bisher.
        let hub = if record.is_some() {
            Hub::new(endpoint).exclusive()
        } else {
            match zuletzt::cache_dir() {
                Some(dir) => {
                    log::info!("Cache im Benutzerordner");
                    Hub::new(endpoint).with_cache(dir)
                }
                None => {
                    log::warn!("Kein Benutzerordner, ohne Cache");
                    Hub::new(endpoint)
                }
            }
        };
        app = app.with_live_setup(LiveSetup {
            hub: Arc::new(hub),
            host: t.host.clone(),
            port: t.port,
        });
        let recording = record.is_some();
        // Ein Mitschnitt gilt einem Chart.
        if record.is_some() {
            t.windows.truncate(1);
        }
        // Von der Kommandozeile gilt der Chart erst mit seinem ersten
        // Snapshot als gespeichert; gespeicherte Fenster bleiben es auch
        // ohne TWS.
        let from_cli = cli.symbol.is_some();
        let mut record = record;
        for w in t.windows {
            // Höchstens `MAX_CHARTS` Charts über alle Fenster.
            if app.charts() + app::spec_streams(&w.chart.symbol) > app::MAX_CHARTS {
                log::warn!(
                    "Höchstens {} Charts, weitere Fenster bleiben zu",
                    app::MAX_CHARTS
                );
                break;
            }
            // Eine gespeicherte Formel (Funktion „Formeln“); nie beim
            // Mitschnitt.
            let added = if !recording && zuletzt::marked_formula(&w.chart.symbol).is_some() {
                // Von der Kommandozeile gilt sie erst, wenn alle Ticker
                // geladen haben (Codex Formeln R1).
                app.add_formula(
                    &w.chart,
                    (!from_cli).then(|| w.chart.clone()),
                    w.frame,
                    w.list,
                )
            } else {
                let spec = InstrumentSpec::parse(&w.chart.symbol, w.chart.exchange.as_deref());
                let month = cli.month.clone().filter(|_| from_cli);
                let extended_hours = !recording && loaded_settings.extended_hours;
                let live = Live::new(&w.chart.symbol, w.chart.bar_size, record.take())
                    .with_request(spec.clone(), month.clone())
                    .with_extended_hours(extended_hours)
                    .with_continuous(w.continuous_panes.contains(&0))
                    .with_kept((!from_cli).then(|| w.chart.clone()));
                let request = LiveRequest {
                    spec,
                    month,
                    bar_size: w.chart.bar_size,
                    extended_hours,
                    continuous: live.continuous(),
                };
                app.add_live(live, request, w.frame, w.list)
            };
            if let Err(e) = added {
                eprintln!("{}", error_line(&e));
                return ExitCode::FAILURE;
            }
            // Ein Mitschnitt gilt einem Chart: kein Raster.
            if !recording && let Err(e) = app.restore_raster(&w) {
                eprintln!("{}", error_line(&e));
                return ExitCode::FAILURE;
            }
            app.restore_log_panes(&w.log_panes);
            app.restore_indicators(&w.indicators);
            app.restore_chart_styles(&w.styles);
        }
        // Watchlist mit Kursen; nicht beim Mitschnitt, der einem Chart gilt
        // und dort auch keinen Wechsel kennt.
        if !recording {
            let list = watchlist::Watchlist::load();
            log::info!("Watchlist: {} Symbole", list.items().len());
            app = app
                .with_watchlist(list)
                .with_drawings(drawings_store::DrawingStore::load())
                .with_alerts(alerts_store::AlertStore::load());
            #[cfg(target_os = "macos")]
            app.restore_mobile();
            if let Some(dir) = zuletzt::dir() {
                match datenlinien::Journal::start(&dir) {
                    Ok(j) => app.journal = Some(j),
                    Err(e) => log::warn!("Datenlinien ohne Tagesbuch: {e}"),
                }
            }
            if let Err(e) = app.start_quotes() {
                log::error!("{e}");
            }
        }
    } else {
        let chart = if cli.synthetic {
            Chart::synthetic()
        } else {
            let Some(file) = cli.file else {
                return ExitCode::from(2);
            };
            match Chart::load(&file) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{}", error_line(&e.to_string()));
                    return ExitCode::from(2);
                }
            }
        };
        log::info!("{}: {} Kerzen", chart.title, chart.bars.len());
        app.add_chart(chart, cli.auto_pan.map(Duration::from_secs));
    }
    let ran = event_loop.run_app(&mut app);
    // Lief schon beim Ende der Schleife, außer sie scheiterte beim Start.
    // Schließen wartet nicht auf den Worker; bei --record kommt die Reihe dazu.
    let saved = app.close_live();
    if let Err(e) = ran {
        eprintln!("{}", error_line(&format!("Ereignisschleife: {e}")));
        return ExitCode::FAILURE;
    }
    if let Err(e) = saved {
        eprintln!("{}", error_line(&e));
        return ExitCode::FAILURE;
    }
    match app.failure() {
        Some(message) => {
            eprintln!("{}", error_line(message));
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}

/// `--record`: Ordner `recordings/<lauf>/` unter der Repo-Wurzel, geprüft
/// wie in `kw-probe` (ausgeschlossen von Git, kein Link). Ohne `--record`
/// werden geerbte Mitschnitt-Variablen gelöscht.
/// Fehlerzeile für stderr, geschwärzt: Pfade, Zonennamen oder Meldungen
/// können Adressen oder Kontonummern enthalten (Codex S5 R2).
fn error_line(text: &str) -> String {
    redact(&format!("kerzen-watch: {text}"))
}

/// Liest die Kommandozeile. Fehlermeldungen von clap wiederholen die
/// Eingabe (etwa eine Adresse bei `--host`) und laufen deshalb durch
/// [`redact`]; Hilfe und Version gehen nach stdout.
fn parse_cli() -> Result<Cli, ExitCode> {
    Cli::try_parse().and_then(checked).map_err(|e| {
        let text = redact(&e.render().to_string());
        if e.use_stderr() {
            eprint!("{text}");
        } else {
            print!("{text}");
        }
        ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(2))
    })
}

/// Prüfungen über die Regeln von clap hinaus: Mitgeschnitten werden nur
/// Kerzen mit Uhrzeit (1m bis 4h). Tages- und Wochenkerzen tragen bei IB
/// nur ein Datum, das der Nachbau von Beweis 10 nicht in eine Zeit umrechnet
/// (Codex Laufzeiten R1).
///
/// Eine Formel muss lesbar sein und geht nicht mit `--record`, `--month`
/// und `--exchange`: Futures in ihr sind der vordere Kontrakt, die Börse
/// steht je Ticker in ihr (Codex Formeln R2).
fn checked(cli: Cli) -> Result<Cli, clap::Error> {
    if cli.record && cli.bar_size.is_some_and(BarSize::is_dated) {
        return Err(Cli::command().error(
            ErrorKind::ArgumentConflict,
            "--record geht nur mit 1m bis 4h, nicht mit Tages- oder Wochenkerzen",
        ));
    }
    if let Some(formula) = cli.symbol.as_deref().and_then(cli_formula) {
        if let Err(e) = formula {
            return Err(Cli::command().error(ErrorKind::InvalidValue, format!("Formel: {e}")));
        }
        let conflict = if cli.record {
            Some("--record geht nicht mit einer Formel")
        } else if cli.month.is_some() {
            Some("--month geht nicht mit einer Formel: Futures in ihr sind der vordere Kontrakt")
        } else if cli.exchange.is_some() {
            Some(
                "--exchange geht nicht mit einer Formel: die Börse steht je Ticker in ihr (SPY@ARCA/QQQ)",
            )
        } else {
            None
        };
        if let Some(text) = conflict {
            return Err(Cli::command().error(ErrorKind::ArgumentConflict, text));
        }
    }
    Ok(cli)
}

/// Eine Formel von der Kommandozeile, mit Kennzeichen `=` oder ohne;
/// `None`, wenn der Text keine sein will.
fn cli_formula(symbol: &str) -> Option<Result<kw_core::Formula, kw_core::FormulaError>> {
    let text = symbol.strip_prefix(zuletzt::FORMULA_MARK);
    match text {
        Some(text) => Some(kw_core::Formula::parse(text)),
        None => kw_core::Formula::looks_like(symbol).then(|| kw_core::Formula::parse(symbol)),
    }
}

fn setup_recording(record: bool) -> Result<Option<PathBuf>, String> {
    let root = if record { repo_root()? } else { PathBuf::new() };
    // Eindeutig je Lauf, auch bei zwei Starts in derselben Sekunde.
    let run = format!(
        "{}-{}",
        Timestamp::now().strftime("%Y%m%dT%H%M%SZ"),
        std::process::id()
    );
    #[allow(unsafe_code)]
    // SAFETY: Läuft in `main` vor dem ersten weiteren Thread (Ereignisschleife,
    // Worker); der Logger startet keinen.
    let dir = unsafe { configure_recording(&root, &run, record) };
    if let Some(dir) = &dir {
        log::info!("Mitschnitt nach {}", dir.display());
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("kerzen-watch").chain(args.iter().copied()))
            .and_then(checked)
    }

    #[test]
    fn live_takes_symbol_bar_size_and_connection() {
        let cli = parse(&[
            "VX",
            "5m",
            "--month",
            "2026-12",
            "--host",
            "tws.example",
            "--port",
            "7497",
            "--client-id",
            "82",
            "--record",
        ])
        .unwrap();
        assert_eq!(cli.symbol.as_deref(), Some("VX"));
        assert_eq!(cli.bar_size, Some(BarSize::M5));
        assert_eq!(cli.month.as_deref(), Some("2026-12"));
        assert_eq!(cli.host.as_deref(), Some("tws.example"));
        assert_eq!(
            (cli.port, cli.client_id, cli.record),
            (Some(7497), Some(82), true)
        );
        let plain = parse(&["SPY", "1h"]).unwrap();
        assert_eq!(
            (plain.host, plain.port, plain.client_id),
            (None, None, None)
        );
    }

    #[test]
    fn live_arguments_are_checked() {
        // Ohne Kerzengröße, mit falschem Monat, zusammen mit Datei oder Bench.
        for args in [
            &["SPY"][..],
            &["SPY", "2m"],
            &["VX", "5m", "--month", "2026-13"],
            &["SPY", "5m", "--file", "a.json"],
            &["SPY", "5m", "--bench"],
            &["SPY", "5m", "--synthetic"],
            &["SPY", "5m", "--auto-pan", "10"],
            // Verbindungsangaben nur live.
            &["--file", "a.json", "--host", "127.0.0.1"],
            &["--synthetic", "--record"],
            // Mitschnitt nur mit Uhrzeit (Codex Laufzeiten R1).
            &["SPY", "1d", "--record"],
            &["SPY", "1w", "--record"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        assert!(parse(&["--file", "a.json"]).is_ok());
        assert!(parse(&["SPY", "4h", "--record"]).is_ok());
        assert!(parse(&["SPY", "1d"]).is_ok());
        // Die Messung braucht eine Datei oder die künstliche Reihe, nicht
        // den letzten Live-Chart (Codex Alltag R1).
        assert!(parse(&["--auto-pan", "10"]).is_err());
        assert!(parse(&["--synthetic", "--auto-pan", "10"]).is_ok());
    }

    #[test]
    fn a_formula_from_the_command_line_gets_its_mark() {
        let symbol = |s: &str, x: Option<&str>| cli_chart(s, x, BarSize::M5).symbol;
        assert_eq!(symbol("spy/qqq", None), "=SPY/QQQ");
        assert_eq!(symbol("=es-nq", None), "=ES-NQ");
        assert_eq!(symbol("spy", None), "SPY");
        assert_eq!(symbol("spy", Some("arca")), "SPY");
    }

    #[test]
    fn a_formula_from_the_command_line_must_be_readable_and_alone() {
        assert!(parse(&["SPY/QQQ", "5m"]).is_ok());
        assert!(parse(&["=ES-NQ", "1h"]).is_ok());
        // Unlesbar, mit Mitschnitt, Monat oder Börse: abgelehnt, bevor
        // etwas verbindet (Codex Formeln R2).
        for args in [
            &["SPY/", "5m"][..],
            &["=SPY", "5m"],
            &["SPY/QQQ", "5m", "--record"],
            &["ES-NQ", "5m", "--month", "2026-12"],
            &["SPY/QQQ", "5m", "--exchange", "ARCA"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        // Ein Symbol mit Monat bleibt, wie es war.
        assert!(parse(&["ES", "5m", "--month", "2026-12"]).is_ok());
    }

    #[test]
    fn without_arguments_the_last_charts_come_back() {
        let saved = |symbol: &str| Saved {
            chart: ChartSpec {
                symbol: symbol.into(),
                exchange: None,
                bar_size: BarSize::M15,
            },
            ..Saved::default()
        };
        let last = Zuletzt {
            host: "tws.example".into(),
            port: 7497,
            windows: vec![saved("VX"), saved("RTY")],
        };
        assert_eq!(live_target(&parse(&[]).unwrap(), &last), Some(last.clone()));
        // Symbol von der Kommandozeile, Verbindung vom letzten Mal.
        let t = live_target(&parse(&["spy", "1m", "--exchange", "arca"]).unwrap(), &last).unwrap();
        assert_eq!(t.windows.len(), 1);
        let c = &t.windows[0].chart;
        assert_eq!(
            (c.symbol.as_str(), c.exchange.as_deref(), c.bar_size),
            ("SPY", Some("ARCA"), BarSize::M1)
        );
        assert_eq!((t.host.as_str(), t.port), ("tws.example", 7497));
        let t = live_target(
            &parse(&["RTY", "5m", "--host", "127.0.0.1"]).unwrap(),
            &last,
        )
        .unwrap();
        assert_eq!((t.host.as_str(), t.port), ("127.0.0.1", 7497));
        assert_eq!(
            live_target(&parse(&["--file", "a.json"]).unwrap(), &last),
            None
        );
        assert_eq!(live_target(&parse(&["--synthetic"]).unwrap(), &last), None);
    }

    #[test]
    fn the_default_client_id_follows_the_system() {
        let expected = if cfg!(windows) { 82 } else { 81 };
        assert_eq!(DEFAULT_CLIENT_ID, expected);
    }

    #[test]
    fn cli_errors_and_error_lines_do_not_echo_private_input() {
        // Gemini S5 R2: wie in kw-probe auch hier geprüft.
        let acct = format!("{}{}", "DU", "1234567");
        let ip = ["192", "168", "1", "20"].join(".");
        for args in [
            vec!["kerzen-watch", "SPY", acct.as_str()],
            vec!["kerzen-watch", "SPY", "5m", "--port", ip.as_str()],
        ] {
            let err = Cli::try_parse_from(&args).err().unwrap();
            let text = redact(&err.render().to_string());
            assert!(!text.contains(&acct) && !text.contains(&ip), "{text}");
        }
        let line = error_line(&format!("Zeitzone {acct} unbekannt, Ordner //{ip}/kw"));
        assert_eq!(
            line,
            "kerzen-watch: Zeitzone <Konto> unbekannt, Ordner //<IP>/kw"
        );
    }
}
