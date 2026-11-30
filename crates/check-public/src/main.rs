//! Aufruf: `cargo run -p check-public -- [--all-history] [--rev REV] [--repo PFAD] [--remote NAME]`
//!
//! `--remote` (Vorgabe `origin`) nennt das öffentliche Remote: Commits, die
//! von dessen Zweigen erreichbar sind, gelten als schon veröffentlicht.
//!
//! Endet mit Code 0, wenn nichts gefunden wurde, mit 1 bei Befunden und mit
//! 2 bei einem Fehler im Aufruf oder in `git`.

use std::path::PathBuf;
use std::process::ExitCode;

use check_public::{Options, run};

fn usage() -> ExitCode {
    eprintln!("Aufruf: check-public [--all-history] [--rev REV] [--repo PFAD] [--remote NAME]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut opts = Options::new(".");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--all-history" => opts.all_history = true,
            "--rev" => match args.next() {
                Some(rev) => opts.rev = rev,
                None => return usage(),
            },
            "--repo" => match args.next() {
                Some(repo) => opts.repo = PathBuf::from(repo),
                None => return usage(),
            },
            "--remote" => match args.next() {
                Some(remote) => opts.remote = remote,
                None => return usage(),
            },
            "-h" | "--help" => {
                usage();
                return ExitCode::SUCCESS;
            }
            _ => return usage(),
        }
    }

    match run(&opts) {
        Ok(report) => {
            for finding in &report.findings {
                println!("{finding}");
            }
            let summary = format!(
                "check-public: {} Dateien im Stand, {} Commits mit {} Dateiinhalten geprüft",
                report.files_checked, report.commits_checked, report.blobs_checked
            );
            if report.findings.is_empty() {
                println!("{summary}: grün");
                ExitCode::SUCCESS
            } else {
                println!("{summary}: {} Befunde", report.findings.len());
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("check-public: {e}");
            ExitCode::from(2)
        }
    }
}
