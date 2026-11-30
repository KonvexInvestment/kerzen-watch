//! `kw-probe`: Probe gegen die echte TWS und Abruf von Testdateien (Plan S1.2, S1.6).
//!
//! - `kw-probe check --host --port --client-id [--record]`
//! - `kw-probe fetch SYMBOL BARSIZE [--month] [--exchange] [--end] [--duration] [--schedule] [--host --port --client-id] [--record]`
//!
//! Nur lesend. Jede Ausgabe (stdout, stderr, Bericht, auch Fehler der
//! Kommandozeile) läuft durch [`redact`], das Kontonummern und IPv4-Adressen
//! ersetzt; die Kontoliste aus dem Handshake wird nie gelesen. Ausgaben gehen
//! in das kerzen-watch-Repo, aus dem das Programm gebaut wurde, nach
//! `reports/`, `recordings/`, `captures/` und `fixtures/real/`; vor dem
//! Schreiben wird geprüft, dass seine `.gitignore` diese Ordner ausschließt.
//! Der Mitschnitt läuft nur mit `--record`: geerbte `IBAPI_*`-Variablen
//! werden sonst gelöscht.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use ibapi::Notice;
use ibapi::market_data::historical::{Duration as IbDuration, HistoricalBarUpdate};
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use jiff::Timestamp;
use jiff::civil::{Date, date};
use kw_core::tz::normalize_time_zone;
use kw_core::{
    BarSize, Fixture, Instrument, InstrumentKind, MarketHours, MarketStatus, SCHEMA_VERSION,
};
use kw_ib::classify::{ErrorClass, classify};
use kw_ib::ib::{
    Endpoint, HistoryRequest, IbError, SNAPSHOT_DEADLINE, SentRequests, Session,
    candidate_from_details, default_duration, resolve_candidates,
};
use kw_ib::recording::{ALLOWED_OUTGOING, recorded_requests};
use kw_ib::select::{FutureRoot, InstrumentSpec, expires_at, future_filter, select_stock};
use kw_ib::stream_check::{StreamCheck, StreamEvent, StreamLimits, Verdict};

/// Eigene Client-ID je Plattform (Plan: 81 am Mac, 82 unter Windows).
const DEFAULT_CLIENT_ID: i32 = if cfg!(windows) { 82 } else { 81 };

/// Prüftage für Beweis 3 und der Kontraktmonat, für den sie gelten.
const PROOF_DAYS: [(i16, i8, i8); 3] = [(2026, 10, 30), (2026, 11, 2), (2026, 11, 27)];
const PROOF_MONTH: &str = "2026-12";
const PROOF_SCHEDULE_END: &str = "2026-11-28T12:00:00Z";
/// Letzte Handelstage laut Cboe und CME (Beweis 4).
const PROOF_LAST_DAYS: [(&str, (i16, i8, i8)); 2] =
    [("VX", (2026, 12, 16)), ("RTY", (2026, 12, 18))];

#[derive(Parser)]
#[command(
    name = "kw-probe",
    about = "Probe gegen die TWS und Abruf von Testdateien, nur lesend"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone)]
struct Conn {
    /// Rechner mit der TWS.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// Port der TWS (Live 7496).
    #[arg(long, default_value_t = 7496)]
    port: u16,
    /// Eigene Client-ID: 81 am Mac, 82 unter Windows.
    #[arg(long, default_value_t = DEFAULT_CLIENT_ID)]
    client_id: i32,
    /// Anfragen und Antworten mitschneiden (`recordings/`, `captures/`).
    #[arg(long)]
    record: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Probe: Version, Kontrakte, Historie, Handelszeitplan, Live je Größe.
    Check {
        #[command(flatten)]
        conn: Conn,
        /// Sekunden, die jeder Stream nach dem ersten Update weiterläuft.
        #[arg(long, default_value_t = 120)]
        stream_secs: u64,
        /// Instrumente für die Streams.
        #[arg(long, value_delimiter = ',', default_value = "SPY,VX,RTY")]
        stream: Vec<String>,
        /// Keine Streams.
        #[arg(long)]
        no_stream: bool,
    },
    /// Holt eine Historie und schreibt sie als Testdatei.
    Fetch {
        /// SPY, AAPL …, VX oder RTY.
        symbol: String,
        /// 1m, 5m, 15m oder 1h.
        bar_size: BarSize,
        /// Futures-Monat JJJJ-MM; ohne Angabe der nächste nicht abgelaufene.
        #[arg(long)]
        month: Option<String>,
        /// Primärbörse bei mehrdeutigen Aktien.
        #[arg(long)]
        exchange: Option<String>,
        /// Ende in UTC, etwa 2026-11-28T00:00:00Z; ohne Angabe „jetzt“.
        #[arg(long)]
        end: Option<Timestamp>,
        /// Dauer im IB-Format, etwa „10 D“ oder „3 M“.
        #[arg(long)]
        duration: Option<String>,
        /// Handelszeitplan für denselben Zeitraum mit abrufen.
        #[arg(long)]
        schedule: bool,
        #[command(flatten)]
        conn: Conn,
    },
}

// ---------------------------------------------------------------------------
// Ausgabe

/// Ersetzt Kontonummern und jede IPv4- und IPv6-Adresse, mit derselben
/// Erkennung wie `check-public` (auch `<Konto>_datei.csv`).
fn redact(text: &str) -> String {
    check_public::tokens::redact(text, true)
}

fn say(line: impl AsRef<str>) {
    println!("{}", redact(line.as_ref()));
}

fn warn(line: impl AsRef<str>) {
    eprintln!("{}", redact(line.as_ref()));
}

/// Bericht der Probe: Zeilen plus Liste der nicht bestandenen Punkte.
#[derive(Default)]
struct Report {
    text: String,
    failures: Vec<String>,
    deferred: Vec<String>,
}

impl Report {
    fn line(&mut self, line: impl AsRef<str>) {
        let line = redact(line.as_ref());
        println!("{line}");
        self.text.push_str(&line);
        self.text.push('\n');
    }

    fn heading(&mut self, title: &str) {
        self.line("");
        self.line(format!("## {title}"));
    }

    fn fail(&mut self, what: impl Into<String>) {
        let what = what.into();
        self.line(format!("- **nicht bestanden:** {what}"));
        self.failures.push(what);
    }

    fn defer(&mut self, what: impl Into<String>) {
        self.deferred.push(what.into());
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, self.text.as_bytes())
    }
}

/// Schreibt erst in eine Nachbardatei und ersetzt das Ziel nur, wenn das
/// vollständig gelang; ein voller Datenträger lässt eine alte Datei heil.
/// `rename` ersetzt auch unter Windows eine vorhandene Datei.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| std::io::Error::other("Dateiname fehlt"))?;
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(bytes)?;
        f.sync_all()
    });
    match written.and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// Warnungen aus ibapi

/// `ibapi` meldet manches nur im Log: Meldungen, die `fetch()` übergeht
/// (etwa 2188, keine sekundengenauen Live-Daten), und Schreibfehler des
/// Recorders. Dieser Logger sammelt Warnungen und Fehler für den Bericht.
struct CapturedLog;

static CAPTURED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static LOGGER: CapturedLog = CapturedLog;

impl log::Log for CapturedLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata())
            && let Ok(mut lines) = CAPTURED.lock()
        {
            lines.push(format!(
                "{} {}: {}",
                record.level(),
                record.target(),
                record.args()
            ));
        }
    }

    fn flush(&self) {}
}

fn install_logger() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// Gesammelte Warnungen seit dem letzten Aufruf.
fn take_warnings() -> Vec<String> {
    CAPTURED
        .lock()
        .map(|mut lines| std::mem::take(&mut *lines))
        .unwrap_or_default()
}

fn stamp(t: Timestamp) -> String {
    t.strftime("%Y%m%dT%H%M%SZ").to_string()
}

fn host_label(host: &str) -> &str {
    if host == "127.0.0.1" || host == "localhost" || host == "::1" {
        "localhost"
    } else {
        "<LAN>"
    }
}

/// Zeit in Börsenzeit plus UTC; eine unbekannte Zone wird kenntlich gemacht.
fn fmt_ts(t: i64, tz: &str) -> String {
    let Ok(ts) = Timestamp::from_second(t) else {
        return format!("{t}?");
    };
    match jiff::tz::TimeZone::get(tz) {
        Ok(zone) => format!(
            "{} ({})",
            ts.to_zoned_datetime(zone).strftime("%Y-%m-%d %H:%M %Z"),
            ts.strftime("%H:%M UTC")
        ),
        Err(_) => format!(
            "{} (Zone {tz:?} unbekannt)",
            ts.strftime("%Y-%m-%d %H:%M UTC")
        ),
    }
}

fn to_odt(t: Timestamp) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(t.as_second()).expect("Zeitpunkt im gültigen Bereich")
}

/// Private Ausgabeordner relativ zur Repo-Wurzel.
const OUTPUT_DIRS: [&str; 4] = ["captures", "recordings", "fixtures/real", "reports"];

/// Wurzel des kerzen-watch-Repos, aus dem dieses Programm gebaut wurde
/// (`crates/kw-ib/../..`), unabhängig vom Arbeitsordner. Geprüft wird, dass
/// es wirklich dieses Repo ist und dass jeder private Ausgabeordner dort
/// liegt und von Git ausgeschlossen wird ([`check_output_dirs`]).
fn repo_root() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root
        .canonicalize()
        .map_err(|e| format!("Repo-Wurzel nicht gefunden: {e}"))?;
    let root = plain_path(root);
    check_repo_root(&root)?;
    Ok(root)
}

/// `canonicalize` liefert unter Windows `\\?\C:\…`. In solchen Pfaden
/// wandelt Windows `/` nicht in `\` um, `ibapi` hängt die Dateinamen des
/// Mitschnitts aber mit `/` an (`transport/recorder.rs:55`); ohne den Vorsatz
/// klappt das. Andere Pfade bleiben unverändert.
fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(strip_verbatim) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

/// `\\?\C:\a` → `C:\a`, `\\?\UNC\srv\share\a` → `\\srv\share\a`; sonst `None`.
fn strip_verbatim(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{rest}"));
    }
    let rest = text.strip_prefix(r"\\?\")?;
    let b = rest.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        .then(|| rest.to_owned())
}

fn check_repo_root(root: &Path) -> Result<(), String> {
    if !root.join("crates/kw-ib/src/bin/kw-probe.rs").is_file() {
        return Err(format!("{} ist kein kerzen-watch-Repo", root.display()));
    }
    check_output_dirs(root)
}

/// Vor dem ersten Schreiben: Jeder private Ausgabeordner, soweit es ihn
/// schon gibt, ist ein echter Ordner unter `root` (kein Link, auch kein
/// verlinkter Zwischenordner wie `fixtures/`), und Git schließt Dateien
/// darin aus (`git check-ignore`, also die wirksame Regel, nicht der Text
/// der `.gitignore`).
fn check_output_dirs(root: &Path) -> Result<(), String> {
    for rel in OUTPUT_DIRS {
        let mut path = root.to_path_buf();
        for part in rel.split('/') {
            path.push(part);
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(format!("{rel}/: {} ist ein Link", path.display()));
                }
                Ok(m) if !m.is_dir() => {
                    return Err(format!("{rel}/: {} ist kein Ordner", path.display()));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(format!("{rel}/: {e}")),
            }
        }
        if let Ok(real) = root.join(rel).canonicalize()
            && plain_path(real) != root.join(rel)
        {
            return Err(format!("{rel}/ zeigt aus dem Repo heraus"));
        }
        let probe = format!("{rel}/kw-probe-check");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["check-ignore", "-q", "--", &probe])
            .status()
            .map_err(|e| format!("git nicht aufrufbar, Ausschluss von {rel}/ unklar: {e}"))?;
        if !status.success() {
            return Err(format!(
                "{rel}/ ist laut git check-ignore nicht ausgeschlossen"
            ));
        }
    }
    Ok(())
}

/// Setzt oder löscht die Mitschnitt-Variablen. Muss vor dem ersten Thread laufen.
fn configure_recording(root: &Path, run: &str, record: bool) -> Option<PathBuf> {
    let rec = root.join("recordings").join(run);
    let cap = root.join("captures").join(run);
    #[allow(unsafe_code)]
    // SAFETY: Wird als erstes in `main` aufgerufen, bevor irgendein Thread
    // läuft; `ibapi` liest die Variablen erst beim Verbinden.
    unsafe {
        if record {
            std::env::set_var("IBAPI_RECORDING_DIR", &rec);
            std::env::set_var("IBAPI_RAW_CAPTURE_DIR", &cap);
        } else {
            std::env::remove_var("IBAPI_RECORDING_DIR");
            std::env::remove_var("IBAPI_RAW_CAPTURE_DIR");
        }
    }
    record.then_some(rec)
}

fn endpoint(conn: &Conn) -> Endpoint {
    Endpoint {
        host: conn.host.clone(),
        port: conn.port,
        client_id: conn.client_id,
    }
}

/// Beweis 12: alle aufgezeichneten Kennungen erlaubt, und die Zahl der
/// Anfragen mit Kennung 9 und 20 gleich der Zahl, die die Sitzung gesendet
/// hat, die Zahl der Abbrüche (25) gleich `cancels`, den Streams, die wir
/// selbst beendet haben. So fällt ein Mitschnitt auf, dem Dateien fehlen
/// (ibapi meldet einen Schreibfehler nur im Log, `transport/recorder.rs:73`).
fn report_recording(report: &mut Report, rec: &Path, sent: SentRequests, cancels: usize) {
    report.heading("Mitschnitt der Anfragen (Beweis 12)");
    match recorded_requests(rec) {
        Ok(reqs) if reqs.is_empty() => report.fail("Mitschnitt ist leer"),
        Ok(reqs) => {
            let count = |id: i32| reqs.iter().filter(|r| r.message_id == Some(id)).count();
            for (id, expected) in [
                (9, sent.contract_details as usize),
                (20, sent.historical as usize),
                (25, cancels),
            ] {
                let got = count(id);
                if got != expected {
                    report.fail(format!(
                        "Mitschnitt unvollständig: Kennung {id} gesendet {expected}, aufgezeichnet {got}"
                    ));
                }
            }
            for (id, name) in ALLOWED_OUTGOING {
                let n = reqs.iter().filter(|r| r.message_id == Some(id)).count();
                if n > 0 {
                    report.line(format!("- {id} {name}: {n}"));
                }
            }
            let bad: Vec<_> = reqs.iter().filter(|r| !r.allowed()).collect();
            for r in &bad {
                let name = r.file.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                report.fail(format!(
                    "Kennung {:?} ({}) in {name}",
                    r.message_id,
                    r.name()
                ));
            }
            report.line(format!(
                "- {} Anfragen, {}",
                reqs.len(),
                if bad.is_empty() {
                    "alle Kennungen erlaubt"
                } else {
                    "nicht erlaubte Kennungen"
                }
            ));
            report.line(
                "- Handshake und StartApi stehen nicht im Mitschnitt (ibapi connection/sync.rs:270).",
            );
        }
        Err(e) => report.fail(format!("Mitschnitt nicht lesbar: {e}")),
    }
}

/// „20261216 08:00:00 US/Central“ → Zeitpunkt; die Zone ist der ganze Rest
/// (auch „Central Standard Time“).
fn parse_ib_expiry(text: &str) -> Option<Timestamp> {
    let (d, rest) = text.trim().split_once(char::is_whitespace)?;
    let (t, z) = rest.trim_start().split_once(char::is_whitespace)?;
    let z = z.trim();
    if d.len() != 8 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let day = Date::new(
        d[..4].parse().ok()?,
        d[4..6].parse().ok()?,
        d[6..8].parse().ok()?,
    )
    .ok()?;
    let time: jiff::civil::Time = t.parse().ok()?;
    let zone = jiff::tz::TimeZone::get(&normalize_time_zone(z)?).ok()?;
    day.to_datetime(time)
        .to_zoned_datetime(zone)
        .ok()
        .map(|z| z.timestamp())
}

/// Stimmt die Schlusszeit, die IB meldet, mit der Tabelle überein? IB meldet
/// `JJJJMMTT HH:MM:SS Zone` oder nur `JJJJMMTT`; im zweiten Fall zählt der Tag.
fn expiry_agrees(ib_text: &str, last_day: Option<Date>, table_end: Option<Timestamp>) -> bool {
    match parse_ib_expiry(ib_text) {
        Some(ib_end) => Some(ib_end) == table_end,
        None => {
            let d = ib_text.trim();
            d.len() == 8
                && d.bytes().all(|b| b.is_ascii_digit())
                && last_day.is_some_and(|day| day.strftime("%Y%m%d").to_string() == d)
                && table_end.is_some()
        }
    }
}

// ---------------------------------------------------------------------------
// check

struct ProbeStream {
    label: String,
    sub: Subscription<HistoricalBarUpdate>,
    /// Handelszeiten des Instruments, für den Börsenstatus beim Lesen.
    hours: MarketHours,
    check: StreamCheck,
}

/// Meldungen, die eine laufende Beobachtung entwerten.
fn is_disruption(class: ErrorClass) -> bool {
    matches!(class, ErrorClass::Connection | ErrorClass::CompetingSession)
}

/// Liest die globalen Meldungen, hebt sie für den Bericht auf und bricht bei
/// einer Störung der Verbindung alle offenen Beobachtungen ab.
fn watch_notices(session: &Session, seen: &mut Vec<Notice>, streams: &mut [ProbeStream]) {
    for n in session.drain_notices() {
        let class = classify(n.code, &n.message);
        if is_disruption(class) {
            for p in streams.iter_mut().filter(|p| !p.check.is_done()) {
                p.check
                    .interrupt(format!("Störung {class:?}: [{}] {}", n.code, n.message));
                p.sub.cancel();
            }
        }
        seen.push(n);
    }
}

/// Liest alle Ereignisse, die gerade anliegen, und prüft die Fristen.
fn poll(p: &mut ProbeStream) {
    if p.check.is_done() {
        return;
    }
    p.check.reading(Instant::now());
    match p.hours.status(Timestamp::now()) {
        MarketStatus::Open => p.check.market_open = true,
        MarketStatus::Closed => p.check.market_open = false,
        MarketStatus::Unknown => p
            .check
            .interrupt("Handelszeiten von IB reichen nicht bis jetzt"),
    }
    while let Some(item) = p.sub.try_next() {
        let now = Instant::now();
        let event = match item {
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::Historical(h))) => {
                StreamEvent::Historical { bars: h.bars.len() }
            }
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::End { .. })) => StreamEvent::End,
            Ok(SubscriptionItem::Data(HistoricalBarUpdate::Update(_))) => StreamEvent::Update,
            Ok(SubscriptionItem::Notice(n)) => StreamEvent::Notice {
                code: n.code,
                text: n.message,
            },
            Err(e) => {
                let e = IbError::from_api(e, "Stream");
                StreamEvent::Error {
                    class: e.class(),
                    text: e.to_string(),
                }
            }
        };
        p.check.on_event(now, event);
        if p.check.is_done() {
            break;
        }
    }
    if !p.check.is_done() && p.sub.is_terminated() {
        p.check.on_event(Instant::now(), StreamEvent::Terminated);
    }
    p.check.tick(Instant::now());
    if p.check.is_done() {
        p.sub.cancel();
    }
}

struct CheckArgs<'a> {
    stream_secs: u64,
    stream_symbols: &'a [String],
    no_stream: bool,
}

fn run_check(
    root: &Path,
    run: &str,
    rec: Option<PathBuf>,
    conn: &Conn,
    args: &CheckArgs<'_>,
) -> ExitCode {
    let started = Timestamp::now();
    let mut report = Report::default();
    report.line(format!("# kw-probe check {run}"));
    report.line(format!(
        "- Ziel: {} Port {} Client-ID {}; Mitschnitt: {}",
        host_label(&conn.host),
        conn.port,
        conn.client_id,
        if rec.is_some() { "ja" } else { "nein" }
    ));
    let report_path = root.join("reports").join(format!("{run}-check.md"));

    let t0 = Instant::now();
    let mut session = match Session::open(&endpoint(conn)) {
        Ok(s) => s,
        Err(e) => {
            report.fail(format!(
                "Verbindung nach {:.1} s: {e}",
                t0.elapsed().as_secs_f64()
            ));
            if let Err(e) = report.save(&report_path) {
                warn(format!("Bericht nicht gespeichert: {e}"));
            }
            return ExitCode::from(1);
        }
    };
    report.line(format!(
        "- verbunden in {:.1} s, Serverversion {} (ibapi 5.8 verlangt ≥ 213)",
        t0.elapsed().as_secs_f64(),
        session.server_version()
    ));

    let mut resolved: Vec<(String, Instrument)> = Vec::new();
    let mut extra: Vec<(String, Instrument)> = Vec::new();
    let mut proof: Vec<(String, Instrument)> = Vec::new();
    let mut notices: Vec<Notice> = Vec::new();
    check_futures(&mut session, &mut report, &mut resolved, &mut proof);
    check_stocks(
        &mut session,
        &mut report,
        &mut resolved,
        &mut extra,
        &mut proof,
    );
    check_history(&mut session, &mut report, &resolved);
    check_proof_schedules(&mut session, &mut report, &proof);
    let mut cancels = 0;
    if !args.no_stream {
        let candidates: Vec<_> = resolved.iter().chain(&extra).cloned().collect();
        cancels = check_streams(&mut session, &mut report, &candidates, args, &mut notices);
    }
    watch_notices(&session, &mut notices, &mut []);

    report.heading("Globale Meldungen (Notice-Strom)");
    for n in &notices {
        let class = classify(n.code, &n.message);
        report.line(format!("- [{}] {class:?}: {}", n.code, n.message));
        if is_disruption(class) {
            report
                .failures
                .push(format!("Störung {class:?} während der Probe: [{}]", n.code));
        }
    }

    let sent = session.sent();
    drop(session);
    if let Some(rec) = &rec {
        // Dem Recorder einen Moment geben, die letzten Dateien zu schreiben.
        std::thread::sleep(Duration::from_millis(500));
        report_recording(&mut report, rec, sent, cancels);
    }

    let warnings = take_warnings();
    if !warnings.is_empty() {
        report.heading("Warnungen aus dem ibapi-Log");
        for w in warnings {
            report.line(format!("- {w}"));
        }
    }

    report.heading("Ergebnis");
    for d in report.deferred.clone() {
        report.line(format!("- verschoben: {d}"));
    }
    if report.failures.is_empty() {
        report.line("- bestanden");
    } else {
        for f in report.failures.clone() {
            report.line(format!("- nicht bestanden: {f}"));
        }
    }
    report.line(format!(
        "- Dauer: {:.0} s",
        Timestamp::now().duration_since(started).as_secs_f64()
    ));
    let saved = report.save(&report_path);
    match &saved {
        Ok(()) => say(format!("\nBericht: {}", report_path.display())),
        Err(e) => warn(format!("Bericht nicht gespeichert: {e}")),
    }
    if report.failures.is_empty() && saved.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn check_futures(
    session: &mut Session,
    report: &mut Report,
    resolved: &mut Vec<(String, Instrument)>,
    proof: &mut Vec<(String, Instrument)>,
) {
    for root_kind in [FutureRoot::Vx, FutureRoot::Rty] {
        let label = if root_kind == FutureRoot::Vx {
            "VX"
        } else {
            "RTY"
        };
        let rules = root_kind.rules();
        let spec = InstrumentSpec::Future(root_kind);
        report.heading(&format!(
            "Kandidaten {} FUT {}",
            rules.query_symbol, rules.exchange
        ));
        let details = match session.contract_details(&spec) {
            Ok(d) => d,
            Err(e) => {
                report.fail(format!("{label}: Kontraktsuche: {e}"));
                continue;
            }
        };
        // Die Suche schließt abgelaufene Kontrakte ein; gezeigt werden die,
        // die zum Bezugszeitpunkt von Beweis 3 noch liefen.
        let proof_ref: Timestamp = PROOF_SCHEDULE_END.parse().expect("fester Zeitpunkt");
        report.line("| lokales Symbol | conId | Klasse | Mult | contract_month | Ende laut IB | Ende laut Tabelle | minTick | Zone | Filter |");
        report.line("|---|---|---|---|---|---|---|---|---|---|");
        let mut sorted = details.clone();
        sorted.sort_by(|a, b| {
            a.contract
                .last_trade_date_or_contract_month
                .cmp(&b.contract.last_trade_date_or_contract_month)
        });
        let mut hidden = 0;
        for d in &sorted {
            let c = candidate_from_details(d);
            let passes = future_filter(root_kind, &c);
            let ib_text = &d.contract.last_trade_date_or_contract_month;
            let table_end = c
                .last_trade_date
                .and_then(|day| expires_at(day, rules.close).ok());
            if table_end.is_some_and(|t| t <= proof_ref) {
                hidden += 1;
                continue;
            }
            report.line(format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                c.local_symbol,
                c.con_id,
                c.trading_class,
                c.multiplier,
                c.contract_month,
                d.contract.last_trade_date_or_contract_month,
                table_end
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "-".into()),
                d.min_tick,
                d.time_zone_id,
                if passes { "passt" } else { "-" }
            ));
            if passes && !expiry_agrees(ib_text, c.last_trade_date, table_end) {
                report.fail(format!(
                    "{}: Schlusszeit laut IB {ib_text:?} weicht von der Tabelle {table_end:?} ab",
                    c.local_symbol
                ));
            }
        }
        if hidden > 0 {
            report.line(format!(
                "- {hidden} vor {PROOF_SCHEDULE_END} abgelaufene Kontrakte nicht gezeigt"
            ));
        }
        let candidates: Vec<_> = details.iter().map(candidate_from_details).collect();
        // Uhr erst unmittelbar vor der Wahl lesen.
        match resolve_candidates(&spec, &candidates, None, Timestamp::now()) {
            Ok(inst) => {
                report.line(format!(
                    "- Standardwahl jetzt: {} conId {} letzter Tag {:?}, Zone {}",
                    inst.local_symbol, inst.con_id, inst.last_trade_date, inst.time_zone
                ));
                resolved.push((label.into(), inst));
            }
            Err(e) => report.fail(format!("{label}: Standardwahl: {e}")),
        }
        match resolve_candidates(&spec, &candidates, Some(PROOF_MONTH), proof_ref) {
            Ok(inst) => {
                // Beweis 4: letzter Handelstag laut IB gleich Cboe bzw. CME
                if let Some((_, (y, m, d))) = PROOF_LAST_DAYS.iter().find(|(l, _)| *l == label) {
                    let want = date(*y, *m, *d);
                    if inst.last_trade_date == Some(want) {
                        report.line(format!(
                            "- Beweis 4: {} letzter Handelstag {want} laut IB, wie Cboe/CME",
                            inst.local_symbol
                        ));
                    } else {
                        report.fail(format!(
                            "{}: letzter Handelstag laut IB {:?}, erwartet {want}",
                            inst.local_symbol, inst.last_trade_date
                        ));
                    }
                }
                proof.push((label.into(), inst));
            }
            Err(e) => report.fail(format!("{label}: Kontrakt {PROOF_MONTH} für Beweis 3: {e}")),
        }
    }
}

/// SPY geht in Historie, Beweis 3 und die Standard-Streams; AAPL nur in die
/// Kontraktprüfung und auf Wunsch (`--stream AAPL`) in die Streams.
fn check_stocks(
    session: &mut Session,
    report: &mut Report,
    resolved: &mut Vec<(String, Instrument)>,
    extra: &mut Vec<(String, Instrument)>,
    proof: &mut Vec<(String, Instrument)>,
) {
    for symbol in ["SPY", "AAPL"] {
        report.heading(&format!("Aktie {symbol}"));
        let spec = InstrumentSpec::parse(symbol, None);
        match session.contract_details(&spec) {
            Ok(details) => {
                let candidates: Vec<_> = details.iter().map(candidate_from_details).collect();
                for c in &candidates {
                    report.line(format!(
                        "- {} Zone {} minTick {}",
                        c.describe(),
                        c.time_zone,
                        c.min_tick
                    ));
                }
                if let Err(e) = select_stock(&candidates, None) {
                    report.fail(format!("{symbol}: Wahl: {e}"));
                    continue;
                }
                match resolve_candidates(&spec, &candidates, None, Timestamp::now()) {
                    Ok(inst) => {
                        report.line(format!(
                            "- gewählt: conId {}, Zone {}",
                            inst.con_id, inst.time_zone
                        ));
                        if symbol == "SPY" {
                            proof.push((symbol.into(), inst.clone()));
                            resolved.push((symbol.into(), inst));
                        } else {
                            extra.push((symbol.into(), inst));
                        }
                    }
                    Err(e) => report.fail(format!("{symbol}: {e}")),
                }
            }
            Err(e) => report.fail(format!("{symbol}: Kontraktsuche: {e}")),
        }
    }
}

fn check_history(session: &mut Session, report: &mut Report, resolved: &[(String, Instrument)]) {
    report.heading("Historie je Kerzengröße (TRADES)");
    report.line("| Instrument | Größe | Dauer | Kerzen | abgewiesen | erste | letzte | Zeit |");
    report.line("|---|---|---|---|---|---|---|---|");
    take_warnings();
    let mut notes = Vec::new();
    for (label, inst) in resolved {
        let use_rth = inst.kind == InstrumentKind::Stock;
        for size in BarSize::ALL {
            let req = HistoryRequest {
                instrument: inst.clone(),
                bar_size: size,
                use_rth,
                duration: default_duration(size),
                end: None,
            };
            let t = Instant::now();
            match session.history(&req) {
                Ok(h) => {
                    let bars = h.series.bars();
                    report.line(format!(
                        "| {label} {} | {size} | {} | {} | {} | {} | {} | {:.1} s |",
                        inst.local_symbol,
                        req.duration,
                        bars.len(),
                        h.rejected,
                        bars.first()
                            .map(|b| fmt_ts(b.time, &inst.time_zone))
                            .unwrap_or_default(),
                        bars.last()
                            .map(|b| fmt_ts(b.time, &inst.time_zone))
                            .unwrap_or_default(),
                        t.elapsed().as_secs_f64()
                    ));
                    if bars.is_empty() {
                        report.fail(format!("{label} {size}: keine Kerzen"));
                    }
                }
                Err(e) => report.fail(format!("{label} {size}: {e}")),
            }
            // `fetch()` übergeht Meldungen wie 2188 und schreibt sie nur ins Log.
            for w in take_warnings() {
                notes.push(format!("- {label} {size}: {w}"));
            }
        }
    }
    if !notes.is_empty() {
        report.line("");
        report.line("Meldungen zu den Abrufen (aus dem ibapi-Log):");
        for n in notes {
            report.line(n);
        }
    }
}

fn check_proof_schedules(
    session: &mut Session,
    report: &mut Report,
    proof: &[(String, Instrument)],
) {
    report.heading(&format!(
        "Handelszeitplan (historical_schedules) für die Prüftage, Kontrakte {PROOF_MONTH}"
    ));
    let days: Vec<Date> = PROOF_DAYS.iter().map(|&(y, m, d)| date(y, m, d)).collect();
    let end = to_odt(PROOF_SCHEDULE_END.parse().expect("fester Zeitpunkt"));
    for (label, inst) in proof {
        let use_rth = inst.kind == InstrumentKind::Stock;
        match session.schedule(inst, use_rth, IbDuration::days(31), Some(end)) {
            Ok(s) => {
                report.line(format!(
                    "- {label} {} (Zone {}, {} Sitzungen):",
                    inst.local_symbol,
                    s.time_zone,
                    s.sessions.len()
                ));
                for day in &days {
                    let hits: Vec<_> = s.sessions.iter().filter(|x| x.ref_date == *day).collect();
                    if hits.is_empty() {
                        report.fail(format!("{label}: keine Sitzung für {day}"));
                    }
                    for x in hits {
                        report.line(format!(
                            "  - {}: {} bis {}",
                            x.ref_date,
                            fmt_ts(x.start, &inst.time_zone),
                            fmt_ts(x.end, &inst.time_zone)
                        ));
                    }
                }
            }
            Err(e) => report.fail(format!("{label}: Handelszeitplan: {e}")),
        }
    }
}

fn check_streams(
    session: &mut Session,
    report: &mut Report,
    resolved: &[(String, Instrument)],
    args: &CheckArgs<'_>,
    notices: &mut Vec<Notice>,
) -> usize {
    report.heading("Live: stream() je Größe (keepUpToDate)");
    let limits = StreamLimits {
        snapshot: SNAPSHOT_DEADLINE,
        first_update_wait: Duration::from_secs(30),
        after_first_update: Duration::from_secs(args.stream_secs),
        max_read_gap: Duration::from_secs(2),
    };
    // Handelszeiten je Instrument aus den Kontraktdetails; der Börsenstatus
    // wird bei jedem Lesen daraus neu bestimmt (ProbeStream::hours).
    let mut targets = Vec::new();
    for want in args.stream_symbols {
        let Some((label, inst)) = resolved.iter().find(|(l, _)| l.eq_ignore_ascii_case(want))
        else {
            report.fail(format!("{want}: nicht aufgelöst, kein Stream"));
            continue;
        };
        let use_rth = inst.kind == InstrumentKind::Stock;
        match session.hours(inst, use_rth) {
            Ok(h) => match h.status(Timestamp::now()) {
                MarketStatus::Unknown => {
                    report.fail(format!("{label}: Handelszeiten reichen nicht bis jetzt"));
                }
                status => {
                    report.line(format!(
                        "- {label}: Börse {} laut Handelszeiten der Kontraktdetails",
                        if status == MarketStatus::Open {
                            "offen"
                        } else {
                            "zu"
                        }
                    ));
                    targets.push((label.clone(), inst.clone(), use_rth, h));
                }
            },
            Err(e) => report.fail(format!("{label}: Handelszeiten: {e}")),
        }
    }
    let duration = IbDuration::days(1);
    let mut streams: Vec<ProbeStream> = Vec::new();
    for (label, inst, use_rth, hours) in &targets {
        for size in BarSize::ALL {
            let tag = format!("{label} {} {size}", inst.local_symbol);
            // Während die Bremse wartet, laufend die offenen Abos lesen.
            let key = Session::stream_key(inst, size, *use_rth, duration);
            while !session.wait_before(&key).is_zero() {
                watch_notices(session, notices, &mut streams);
                streams.iter_mut().for_each(poll);
                std::thread::sleep(Duration::from_millis(20));
            }
            match session.stream(inst, size, *use_rth, duration) {
                Ok(sub) => streams.push(ProbeStream {
                    label: tag,
                    sub,
                    hours: hours.clone(),
                    check: StreamCheck::new(
                        Instant::now(),
                        hours.status(Timestamp::now()) == MarketStatus::Open,
                        limits,
                    ),
                }),
                Err(e) => report.fail(format!("{tag}: Start: {e}")),
            }
            watch_notices(session, notices, &mut streams);
            streams.iter_mut().for_each(poll);
        }
    }
    let hard_stop = Instant::now()
        + limits.snapshot
        + limits.first_update_wait
        + limits.after_first_update
        + Duration::from_secs(30);
    while streams.iter().any(|p| !p.check.is_done()) && Instant::now() < hard_stop {
        watch_notices(session, notices, &mut streams);
        streams.iter_mut().for_each(poll);
        std::thread::sleep(Duration::from_millis(20));
    }
    report.line(
        "| Stream | Historical | End nach Historical | Updates | Abstände min/median/max | Ergebnis |",
    );
    report.line("|---|---|---|---|---|---|");
    for p in &streams {
        p.sub.cancel();
        let mut gaps = p.check.gaps();
        gaps.sort_by(f64::total_cmp);
        let gap_text = if gaps.is_empty() {
            "-".to_owned()
        } else {
            format!(
                "{:.1} / {:.1} / {:.1} s",
                gaps[0],
                gaps[gaps.len() / 2],
                gaps[gaps.len() - 1]
            )
        };
        let (result, outcome) = match p.check.verdict() {
            Some(Verdict::Passed) => ("bestanden".to_owned(), None),
            Some(Verdict::Deferred(why)) => (format!("bis End bestanden; {why}"), None),
            Some(Verdict::Failed(why)) => (format!("nicht bestanden: {why}"), Some(why.clone())),
            None => (
                "nicht bestanden: Gesamtfrist".to_owned(),
                Some("Gesamtfrist".to_owned()),
            ),
        };
        report.line(format!(
            "| {} | {} | {} | {} | {} | {} |",
            p.label,
            p.check
                .historical
                .map(|(_, n)| format!("{n} Kerzen"))
                .unwrap_or_else(|| "-".into()),
            match (p.check.historical, p.check.end) {
                (Some((h, _)), Some(e)) => format!("{:.1} s", e.duration_since(h).as_secs_f64()),
                _ => "-".into(),
            },
            p.check.updates.len(),
            gap_text,
            result
        ));
        for n in &p.check.notices {
            report.line(format!("  - Meldung: {n}"));
        }
        if let Some(Verdict::Deferred(why)) = p.check.verdict() {
            report.defer(format!("{}: {why}", p.label));
        }
        if let Some(why) = outcome {
            report.failures.push(format!("{}: {why}", p.label));
        }
    }
    // Jeden Stream, den die Gegenseite nicht beendet hat, haben wir mit
    // `cancel()` beendet; ibapi schreibt dafür genau ein Cancel (25).
    streams.iter().filter(|p| !p.check.ended_by_server).count()
}

// ---------------------------------------------------------------------------
// fetch

struct FetchArgs<'a> {
    symbol: &'a str,
    bar_size: BarSize,
    month: Option<&'a str>,
    exchange: Option<&'a str>,
    end: Option<Timestamp>,
    duration: Option<&'a str>,
    schedule: bool,
}

fn run_fetch(root: &Path, rec: Option<PathBuf>, args: &FetchArgs<'_>, conn: &Conn) -> ExitCode {
    let duration = match args.duration {
        Some(text) => match text.parse::<IbDuration>() {
            Ok(d) => d,
            Err(e) => {
                warn(format!("--duration: {e}"));
                return ExitCode::from(2);
            }
        },
        None => default_duration(args.bar_size),
    };
    let spec = InstrumentSpec::parse(args.symbol, args.exchange);
    let mut session = match Session::open(&endpoint(conn)) {
        Ok(s) => s,
        Err(e) => {
            warn(format!("Verbindung fehlgeschlagen: {e}"));
            return ExitCode::from(1);
        }
    };
    // Mit --end muss der Kontrakt zu diesem Zeitpunkt noch handelbar sein.
    let instrument = match session.resolve(&spec, args.month, args.end) {
        Ok(i) => i,
        Err(e) => {
            warn(format!("Auflösung: {e}"));
            return ExitCode::from(1);
        }
    };
    let use_rth = spec.use_rth();
    let req = HistoryRequest {
        instrument: instrument.clone(),
        bar_size: args.bar_size,
        use_rth,
        duration,
        end: args.end.map(to_odt),
    };
    let fetched_at = Timestamp::now();
    let history = match session.history(&req) {
        Ok(h) => h,
        Err(e) => {
            warn(format!("Historie: {e}"));
            return ExitCode::from(1);
        }
    };
    if history.series.is_empty() {
        warn(format!(
            "keine gültigen Kerzen ({} abgewiesen), keine Datei geschrieben",
            history.rejected
        ));
        return ExitCode::from(1);
    }
    let trading_schedule = if args.schedule {
        match session.schedule(&instrument, use_rth, duration, args.end.map(to_odt)) {
            Ok(s) => Some(s),
            Err(e) => {
                warn(format!("Handelszeitplan: {e}"));
                return ExitCode::from(1);
            }
        }
    } else {
        None
    };
    let sent = session.sent();
    drop(session);

    let fixture = Fixture {
        schema_version: SCHEMA_VERSION,
        instrument: instrument.clone(),
        bar_size: args.bar_size,
        what_to_show: "TRADES".into(),
        use_rth,
        requested_end: args.end.map(|t| t.as_second()),
        duration: duration.to_string(),
        fetched_at: fetched_at.as_second(),
        rejected_bars: history.rejected,
        bars: history.series.bars().to_vec(),
        schedule: trading_schedule,
    };
    let safe: String = instrument
        .local_symbol
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = root.join("fixtures").join("real");
    let path = dir.join(format!(
        "{safe}_{}_{}.json",
        args.bar_size,
        stamp(args.end.unwrap_or(fetched_at))
    ));
    if let Err(e) = write_atomic(&path, fixture.to_json_pretty().as_bytes()) {
        warn(format!("Datei nicht geschrieben: {e}"));
        return ExitCode::from(1);
    }
    let bars = &fixture.bars;
    say(format!(
        "{} {} conId {}: {} Kerzen, {} abgewiesen, {} bis {}",
        instrument.local_symbol,
        args.bar_size,
        instrument.con_id,
        bars.len(),
        fixture.rejected_bars,
        fmt_ts(bars[0].time, &instrument.time_zone),
        fmt_ts(bars[bars.len() - 1].time, &instrument.time_zone)
    ));
    say(format!("Datei: {}", path.display()));
    for w in take_warnings() {
        warn(format!("Meldung aus dem ibapi-Log: {w}"));
    }
    if let Some(rec) = &rec {
        std::thread::sleep(Duration::from_millis(500));
        let mut report = Report::default();
        report_recording(&mut report, rec, sent, 0);
        say(format!("Mitschnitt: {}", rec.display()));
        if !report.failures.is_empty() {
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}

/// Liest die Kommandozeile. Auch Fehlermeldungen von clap, die die Eingabe
/// wiederholen, laufen durch [`redact`]; Hilfe und Version gehen nach stdout.
fn parse_cli() -> Result<Cli, ExitCode> {
    Cli::try_parse().map_err(|e| {
        let text = redact(&e.render().to_string());
        if e.use_stderr() {
            eprint!("{text}");
        } else {
            print!("{text}");
        }
        ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(2))
    })
}

fn main() -> ExitCode {
    let cli = match parse_cli() {
        Ok(cli) => cli,
        Err(code) => return code,
    };
    install_logger();
    let root = match repo_root() {
        Ok(r) => r,
        Err(e) => {
            warn(e);
            return ExitCode::from(2);
        }
    };
    // Eindeutig je Lauf, auch bei zwei Starts in derselben Sekunde.
    let run = format!("{}-{}", stamp(Timestamp::now()), std::process::id());
    let conn = match &cli.command {
        Command::Check { conn, .. } | Command::Fetch { conn, .. } => conn,
    };
    let rec = configure_recording(&root, &run, conn.record);
    match &cli.command {
        Command::Check {
            conn,
            stream_secs,
            stream,
            no_stream,
        } => run_check(
            &root,
            &run,
            rec,
            conn,
            &CheckArgs {
                stream_secs: *stream_secs,
                stream_symbols: stream,
                no_stream: *no_stream,
            },
        ),
        Command::Fetch {
            symbol,
            bar_size,
            month,
            exchange,
            end,
            duration,
            schedule,
            conn,
        } => run_fetch(
            &root,
            rec,
            &FetchArgs {
                symbol,
                bar_size: *bar_size,
                month: month.as_deref(),
                exchange: exchange.as_deref(),
                end: *end,
                duration: duration.as_deref(),
                schedule: *schedule,
            },
            conn,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_and_addresses_are_redacted() {
        let acct = format!("{}{}", "DU", "1234567");
        assert_eq!(redact(&format!("Konto {acct}.")), "Konto <Konto>.");
        let ip = ["192", "168", "1", "20"].join(".");
        assert_eq!(redact(&format!("from {ip}:7496")), "from <IP>:7496");
        assert_eq!(redact("VXZ6 conId 123456789"), "VXZ6 conId 123456789");
    }

    #[test]
    fn cli_errors_do_not_echo_private_input() {
        let acct = format!("{}{}", "DU", "1234567");
        let err = Cli::try_parse_from(["kw-probe", "fetch", "SPY", acct.as_str()])
            .err()
            .unwrap();
        let text = redact(&err.render().to_string());
        assert!(!text.contains(&acct), "{text}");
        let ip = ["192", "168", "1", "20"].join(".");
        let err = Cli::try_parse_from(["kw-probe", "check", "--port", ip.as_str()])
            .err()
            .unwrap();
        assert!(!redact(&err.render().to_string()).contains(&ip));
        // Kontonummer in einem Dateinamen mit Unterstrich, private IPv6 als Port.
        let file = format!("{}{}_export.csv", "U", "1234567");
        let err = Cli::try_parse_from(["kw-probe", "fetch", "SPY", file.as_str()])
            .err()
            .unwrap();
        let text = redact(&err.render().to_string());
        assert!(!text.contains(&file[..8]), "{text}");
        let ula = ["fd12", "3456", "", "1"].join(":");
        let err = Cli::try_parse_from(["kw-probe", "check", "--port", ula.as_str()])
            .err()
            .unwrap();
        assert!(!redact(&err.render().to_string()).contains(&ula));
    }

    fn git_in(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    /// Kleines Repo, das wie kerzen-watch aussieht, mit der gegebenen `.gitignore`.
    fn fake_repo(ignore: &str) -> tempfile::TempDir {
        let fake = tempfile::tempdir().unwrap();
        git_in(fake.path(), &["init", "-q"]);
        let bin = fake.path().join("crates/kw-ib/src/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("kw-probe.rs"), "").unwrap();
        std::fs::write(fake.path().join(".gitignore"), ignore).unwrap();
        fake
    }

    const FULL_IGNORE: &str = "captures/\nrecordings/\n**/fixtures/real/\nreports/\n";

    #[test]
    fn repo_root_is_this_repo_with_ignored_output_dirs() {
        let root = repo_root().unwrap();
        assert!(root.join("crates/kw-ib/src/bin/kw-probe.rs").is_file());
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("Cargo.toml"), "[workspace]").unwrap();
        assert!(check_repo_root(other.path()).is_err());
        // Wirksam ist, was git ausschließt, nicht der Text der .gitignore.
        let partial = fake_repo("target/\nreports/\n");
        assert!(check_repo_root(&plain_path(partial.path().canonicalize().unwrap())).is_err());
        let negated = fake_repo(&format!("{FULL_IGNORE}!recordings/\n"));
        assert!(check_repo_root(&plain_path(negated.path().canonicalize().unwrap())).is_err());
        let full = fake_repo(FULL_IGNORE);
        assert!(check_repo_root(&plain_path(full.path().canonicalize().unwrap())).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn linked_output_dirs_are_refused() {
        let elsewhere = tempfile::tempdir().unwrap();
        let repo = fake_repo(FULL_IGNORE);
        let root = plain_path(repo.path().canonicalize().unwrap());
        std::os::unix::fs::symlink(elsewhere.path(), root.join("recordings")).unwrap();
        assert!(check_output_dirs(&root).unwrap_err().contains("Link"));
        // Auch ein verlinkter Zwischenordner zählt.
        let repo = fake_repo(FULL_IGNORE);
        let root = plain_path(repo.path().canonicalize().unwrap());
        std::os::unix::fs::symlink(elsewhere.path(), root.join("fixtures")).unwrap();
        assert!(check_output_dirs(&root).is_err());
    }

    /// Unter Windows ist der übliche Link eine Verzeichnis-Verbindung
    /// (Junction); `mklink /J` braucht keine Adminrechte.
    #[cfg(windows)]
    #[test]
    fn junction_output_dirs_are_refused() {
        let junction = |target: &Path, link: &Path| {
            let ok = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "mklink /J");
        };
        let elsewhere = tempfile::tempdir().unwrap();
        let repo = fake_repo(FULL_IGNORE);
        let root = plain_path(repo.path().canonicalize().unwrap());
        junction(elsewhere.path(), &root.join("recordings"));
        assert!(check_output_dirs(&root).is_err());
        let repo = fake_repo(FULL_IGNORE);
        let root = plain_path(repo.path().canonicalize().unwrap());
        junction(elsewhere.path(), &root.join("fixtures"));
        assert!(check_output_dirs(&root).is_err());
    }

    #[test]
    fn verbatim_windows_paths_lose_their_prefix() {
        assert_eq!(
            strip_verbatim(r"\\?\C:\Repos\kerzen-watch").as_deref(),
            Some(r"C:\Repos\kerzen-watch")
        );
        assert_eq!(
            strip_verbatim(r"\\?\UNC\srv\share\kw").as_deref(),
            Some(r"\\srv\share\kw")
        );
        assert_eq!(strip_verbatim(r"\\?\Volume{1234}\kw"), None);
        assert_eq!(strip_verbatim("/Volumes/2 TB SSD/Repos"), None);
        assert_eq!(strip_verbatim(r"C:\Repos"), None);
    }

    #[test]
    fn atomic_write_replaces_only_complete_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/a.json");
        write_atomic(&path, b"eins").unwrap();
        write_atomic(&path, b"zwei").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"zwei");
        let names: Vec<_> = std::fs::read_dir(dir.path().join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.json"], "keine Reste der Zwischendatei");
        // Ein Ziel, das ein Ordner ist, schlägt fehl und lässt nichts liegen.
        std::fs::create_dir_all(dir.path().join("sub/b.json")).unwrap();
        assert!(write_atomic(&dir.path().join("sub/b.json"), b"x").is_err());
        assert_eq!(
            std::fs::read_dir(dir.path().join("sub")).unwrap().count(),
            2
        );
    }

    #[test]
    fn expiry_check_accepts_date_only_answers() {
        let day = date(2026, 12, 16);
        let end: Timestamp = "2026-12-16T14:00:00Z".parse().unwrap();
        assert!(expiry_agrees(
            "20261216 08:00:00 US/Central",
            Some(day),
            Some(end)
        ));
        assert!(!expiry_agrees(
            "20261216 09:00:00 US/Central",
            Some(day),
            Some(end)
        ));
        assert!(expiry_agrees("20261216", Some(day), Some(end)));
        assert!(!expiry_agrees("20261217", Some(day), Some(end)));
        assert!(!expiry_agrees("202612", Some(day), Some(end)));
    }

    #[test]
    fn lan_hosts_are_not_printed() {
        assert_eq!(host_label("127.0.0.1"), "localhost");
        assert_eq!(host_label("<Mac-IP>"), "<LAN>");
    }

    #[test]
    fn default_client_id_per_platform() {
        if cfg!(windows) {
            assert_eq!(DEFAULT_CLIENT_ID, 82);
        } else {
            assert_eq!(DEFAULT_CLIENT_ID, 81);
        }
    }

    #[test]
    fn ib_expiry_text_is_parsed_in_exchange_time() {
        // 16.12.2026 08:00 Chicago (CST, UTC−6) = 14:00 UTC
        assert_eq!(
            parse_ib_expiry("20261216 08:00:00 US/Central"),
            Some("2026-12-16T14:00:00Z".parse().unwrap())
        );
        // 18.12.2026 08:30 Chicago = 09:30 New York = 14:30 UTC
        assert_eq!(
            parse_ib_expiry("20261218 08:30:00 US/Central"),
            Some("2026-12-18T14:30:00Z".parse().unwrap())
        );
        // Windows-Name der Zone mit Leerzeichen
        assert_eq!(
            parse_ib_expiry("20261216 08:00:00 Central Standard Time"),
            Some("2026-12-16T14:00:00Z".parse().unwrap())
        );
        assert_eq!(parse_ib_expiry("202612"), None);
        assert_eq!(parse_ib_expiry("20261216 08:00:00 Mars/Olympus"), None);
    }

    #[test]
    fn cli_parses_plan_commands() {
        let cli = Cli::try_parse_from([
            "kw-probe",
            "check",
            "--host",
            "127.0.0.1",
            "--port",
            "7496",
            "--client-id",
            "81",
            "--record",
        ])
        .unwrap();
        assert!(
            matches!(cli.command, Command::Check { ref conn, .. } if conn.record && conn.client_id == 81)
        );
        let cli = Cli::try_parse_from([
            "kw-probe",
            "fetch",
            "VX",
            "5m",
            "--month",
            "2026-12",
            "--end",
            "2026-11-28T00:00:00Z",
            "--duration",
            "10 D",
            "--schedule",
        ])
        .unwrap();
        match cli.command {
            Command::Fetch {
                bar_size,
                month,
                end,
                duration,
                schedule,
                conn,
                ..
            } => {
                assert_eq!(bar_size, BarSize::M5);
                assert_eq!(month.as_deref(), Some("2026-12"));
                assert_eq!(end.unwrap().as_second(), 1_795_824_000);
                assert_eq!(duration.as_deref(), Some("10 D"));
                assert!(schedule);
                assert_eq!(conn.client_id, DEFAULT_CLIENT_ID);
                assert!(!conn.record);
            }
            _ => panic!(),
        }
        assert!(Cli::try_parse_from(["kw-probe", "fetch", "SPY", "1d"]).is_err());
    }
}
