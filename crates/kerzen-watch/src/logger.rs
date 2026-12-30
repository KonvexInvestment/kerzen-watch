//! Log nach stderr. Eigene Module ab `info`, fremde (wgpu, naga, winit) ab
//! `warn`; `KW_LOG=debug` oder `KW_LOG=trace` hebt beides an, außer bei
//! `ibapi`: Es bleibt bei `warn`, weil es auf tieferen Stufen rohe
//! Nachrichten der TWS schreibt. Jede Zeile läuft durch
//! [`kw_ib::local::log_text`]: Meldungen der TWS können Kontonummern oder
//! Adressen enthalten (Codex und Gemini S5 R1), Warnungen von `ibapi` auch
//! rohe Antworten (Codex S5 R2).
//!
//! Ist stderr kein Terminal (Start per Doppelklick), gehen die Zeilen
//! zusätzlich nach `kerzen-watch.log` im Ordner von [`crate::zuletzt`],
//! neu je Start; das Log des vorigen Starts bleibt als
//! `kerzen-watch.vorher.log`. Ein Absturz steht mit Ort und Aufrufen darin.

use std::fs::File;
use std::io::{IsTerminal, Write};
use std::panic::PanicHookInfo;
use std::path::Path;
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

pub const LOG_FILE: &str = "kerzen-watch.log";
/// Log des vorigen Starts.
const PREVIOUS_LOG_FILE: &str = "kerzen-watch.vorher.log";

/// Version samt Stand; `scripts/mac-app.sh` setzt `KW_BUILD`.
pub const VERSION: &str = match option_env!("KW_BUILD") {
    Some(build) => build,
    None => env!("CARGO_PKG_VERSION"),
};

struct Stderr {
    own: LevelFilter,
    other: LevelFilter,
    file: Option<Mutex<File>>,
}

const OWN: [&str; 5] = ["kerzen_watch", "kw_render", "kw_core", "kw_ib", "kw_hl"];

fn is_module(target: &str, module: &str) -> bool {
    target == module || target.starts_with(&format!("{module}::"))
}

fn is_own(target: &str) -> bool {
    OWN.iter().any(|m| is_module(target, m))
}

impl Stderr {
    fn limit(&self, target: &str) -> LevelFilter {
        if is_own(target) {
            self.own
        } else if is_module(target, "ibapi") {
            self.other.min(LevelFilter::Warn)
        } else {
            self.other
        }
    }
}

/// Eine Zeile, wie sie nach stderr geht.
fn line(level: Level, target: &str, text: &str) -> String {
    let tag = match level {
        Level::Error => "Fehler",
        Level::Warn => "Warnung",
        Level::Info => "Info",
        Level::Debug => "Debug",
        Level::Trace => "Spur",
    };
    kw_ib::local::log_text(&format!("kerzen-watch {tag} [{target}]: {text}"))
}

impl Log for Stderr {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        m.level() <= self.limit(m.target())
    }

    fn log(&self, r: &Record<'_>) {
        if self.enabled(r.metadata()) {
            let text = line(r.level(), r.target(), &r.args().to_string());
            // Ein geschlossenes stderr darf keinen Thread beenden (Codex
            // Alltag R1): kein `eprintln!`, das bei Fehlern abbricht.
            let _ = writeln!(std::io::stderr(), "{text}");
            if let Some(file) = &self.file
                && let Ok(mut f) = file.lock()
            {
                let _ = writeln!(f, "{} {text}", jiff::Timestamp::now().strftime("%H:%M:%S"));
            }
        }
    }

    fn flush(&self) {}
}

/// Installiert den Logger einmal je Prozess.
pub fn install() {
    let (own, other) = match std::env::var("KW_LOG").as_deref() {
        Ok("trace") => (LevelFilter::Trace, LevelFilter::Debug),
        Ok("debug") => (LevelFilter::Debug, LevelFilter::Info),
        _ => (LevelFilter::Info, LevelFilter::Warn),
    };
    let file = if std::io::stderr().is_terminal() {
        None
    } else {
        crate::zuletzt::dir().and_then(|d| {
            std::fs::create_dir_all(&d).ok()?;
            open_log(&d).ok().map(Mutex::new)
        })
    };
    let logger = Box::leak(Box::new(Stderr { own, other, file }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(own.max(other));
        std::panic::set_hook(Box::new(|info| {
            let calls = std::backtrace::Backtrace::force_capture();
            log::error!("{}", crash_text(info, &calls.to_string()));
        }));
    }
}

/// Legt das Log neu an und behält das des vorigen Starts: Nach einem Absturz
/// steht der Grund sonst nur bis zum nächsten Start da. Lässt es sich nicht
/// umbenennen, geht es in derselben Datei weiter.
fn open_log(dir: &Path) -> std::io::Result<File> {
    let path = dir.join(LOG_FILE);
    let _ = std::fs::rename(&path, dir.join(PREVIOUS_LOG_FILE));
    File::options().create(true).append(true).open(path)
}

/// Absturz eines Threads: Name, Ort, Meldung und Aufrufe.
fn crash_text(info: &PanicHookInfo<'_>, calls: &str) -> String {
    let thread = std::thread::current();
    let place = info
        .location()
        .map_or_else(|| "unbekannt".to_owned(), ToString::to_string);
    let message = info.payload_as_str().unwrap_or("ohne Meldung");
    format!(
        "Absturz im Thread {:?} bei {place}: {message}\n{calls}",
        thread.name().unwrap_or("ohne Namen")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_modules_are_recognised() {
        assert!(is_own("kerzen_watch"));
        assert!(is_own("kw_render::gpu"));
        assert!(is_own("kw_ib::worker"));
        assert!(is_own("kw_hl::worker"));
        assert!(!is_own("kw_renderer"));
        assert!(!is_own("wgpu_core::device"));
    }

    #[test]
    fn the_log_of_the_previous_start_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        for text in ["eins", "zwei", "drei"] {
            open_log(dir.path())
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }
        let read = |name| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read(LOG_FILE), "drei");
        assert_eq!(read(PREVIOUS_LOG_FILE), "zwei");
        // Umbenennen scheitert (hier an einem Ordner): nichts geht verloren.
        std::fs::remove_file(dir.path().join(PREVIOUS_LOG_FILE)).unwrap();
        std::fs::create_dir_all(dir.path().join(PREVIOUS_LOG_FILE).join("x")).unwrap();
        open_log(dir.path()).unwrap().write_all(b" vier").unwrap();
        assert_eq!(read(LOG_FILE), "drei vier");
    }

    #[test]
    fn ibapi_stays_at_warn() {
        let s = Stderr {
            own: LevelFilter::Trace,
            other: LevelFilter::Debug,
            file: None,
        };
        assert_eq!(s.limit("ibapi::transport::sync"), LevelFilter::Warn);
        assert_eq!(s.limit("wgpu_core"), LevelFilter::Debug);
        assert_eq!(s.limit("kw_ib::worker"), LevelFilter::Trace);
    }

    #[test]
    fn lines_are_redacted() {
        let acct = format!("{}{}", "DU", "1234567");
        let ip = ["192", "168", "1", "20"].join(".");
        let text = format!("Meldung [2100] Konto {acct} von {ip}:7496");
        assert_eq!(
            line(Level::Info, "kw_ib::worker", &text),
            "kerzen-watch Info [kw_ib::worker]: Meldung [2100] Konto <Konto> von <IP>:7496"
        );
    }
}
