//! Log nach stderr. Eigene Module ab `info`, fremde (wgpu, naga, winit) ab
//! `warn`; `KW_LOG=debug` oder `KW_LOG=trace` hebt beides an.

use log::{Level, LevelFilter, Log, Metadata, Record};

struct Stderr {
    own: LevelFilter,
    other: LevelFilter,
}

const OWN: [&str; 3] = ["kerzen_watch", "kw_render", "kw_core"];

fn is_own(target: &str) -> bool {
    OWN.iter()
        .any(|m| target == *m || target.starts_with(&format!("{m}::")))
}

impl Log for Stderr {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        let limit = if is_own(m.target()) {
            self.own
        } else {
            self.other
        };
        m.level() <= limit
    }

    fn log(&self, r: &Record<'_>) {
        if self.enabled(r.metadata()) {
            let tag = match r.level() {
                Level::Error => "Fehler",
                Level::Warn => "Warnung",
                Level::Info => "Info",
                Level::Debug => "Debug",
                Level::Trace => "Spur",
            };
            eprintln!("kerzen-watch {tag} [{}]: {}", r.target(), r.args());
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
    let logger = Box::leak(Box::new(Stderr { own, other }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(own.max(other));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_modules_are_recognised() {
        assert!(is_own("kerzen_watch"));
        assert!(is_own("kw_render::gpu"));
        assert!(!is_own("kw_renderer"));
        assert!(!is_own("wgpu_core::device"));
    }
}
