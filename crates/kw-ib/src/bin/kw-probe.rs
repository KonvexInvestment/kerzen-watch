//! `kw-probe`: Probe gegen die echte TWS und Abruf von Testdateien (Plan S1.2, S1.6).
//!
//! - `kw-probe check --host --port --client-id [--record]`
//! - `kw-probe fetch SYMBOL BARSIZE [--month] [--exchange] [--end] [--duration] [--schedule] [--host --port --client-id] [--record]`
//! - `kw-probe replay recordings/<lauf>/ [--against fixtures/real/<datei>.json]`
//!   (Beweis 10, ohne TWS)
//! - `kw-probe resolve SYMBOL… [--host --port --client-id]`: löst Symbole wie
//!   die App auf (Aktien, Indizes, Futures, `#<conId>` für einen festen
//!   Kontrakt) und zeigt die Kontraktdaten.
//! - `kw-probe search TEXT [--host --port --client-id]`: Tickersuche bei IB
//!   wie im Suchfeld der App, mit der conId je Treffer für `resolve`; ohne
//!   Mitschnitt.
//! - `kw-probe positions [--host --port --client-id]`: offene Positionen wie
//!   im Chart (Funktion „Optionen im Chart“), mit Basiswert und den Linien
//!   je gehaltenem Symbol; nur auf dem Bildschirm, ohne Mitschnitt. Das
//!   Konto wird nicht gelesen, nur unkenntlich gemacht unterschieden.
//! - `kw-probe option-quote '#<conId>' [--secs N] [--host --port --client-id]`:
//!   Kennzahlen einer Option wie im Chart (Paket „Options-Vorteil“): holt
//!   ihre Kontraktdetails (Art OPT, bei Misserfolg FOP), wählt die Börse wie
//!   die App und zeigt je Sekunde IV, Delta, Modellpreis, Basiswertkurs,
//!   Bid und Ask; nur auf dem Bildschirm, ohne Mitschnitt. Die Meldungen
//!   der Verbindung zählen wie im Thread der App: „veraltet“ ohne
//!   Verbindung, nach 1100 bis 1101/1102 und solange eine Kursfarm gestört
//!   ist; nach 1101 ein neues Abo. Die Konvention der IV steht in einer
//!   eigenen Zeile (gezeigt wird nur renditebasiert). Exit-Code 1, wenn bis
//!   zum Ende kein Wert kam (auch bei „kein Abo“).
//! - `kw-probe continuous ROOT BARSIZE [--segments N] [--host --port --client-id]`:
//!   fortlaufender Chart wie in der App (`kw_ib::continuous`): Kette mit
//!   abgelaufenen Kontrakten, Roll-Zeiten, Versätze und Verschiebungen,
//!   Kerzen je Abschnitt; nur auf dem Bildschirm, ohne Mitschnitt, ohne
//!   Cache.
//! - `kw-probe formula 'SPY/QQQ' BARSIZE [--duration] [--last N] [--host --port --client-id]`:
//!   Formel wie im Symbolfeld der App (`kw_core::formula`): je Ticker
//!   Auflösung und Historie wie ein Chart (Futures der vordere Kontrakt,
//!   Handelszeit nach `use_rth_for` ohne Vor-/Nachbörse), dann die
//!   gemeinsamen Kerzen, der Tick der Formel und die letzten Formelkerzen
//!   auf ihn gerundet; nur auf dem Bildschirm, ohne Mitschnitt, ohne Cache.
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
use ibapi::WireTime;
use ibapi::contracts::{ContractDetails, ContractDetailsWithLastTrade};
use ibapi::market_data::historical::{Duration as IbDuration, HistoricalDataFrame};
use ibapi::market_data::realtime::TickTypes;
use ibapi::notices::Notice;
use ibapi::subscriptions::{Subscription, SubscriptionItem};
use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use kw_core::decimal::format_fixed;
use kw_core::price_lines::snap;
use kw_core::tz::normalize_time_zone;
use kw_core::{
    Bar, BarSize, Fixture, Formula, FormulaSymbol, Holding, HoldingKind, Instrument, MarketHours,
    MarketStatus, PartBars, SCHEMA_VERSION, Series, Tick, combine, formula_tick,
};
use kw_ib::classify::{ErrorClass, classify};
use kw_ib::continuous::{self, Chain, Older, RollOffset};
use kw_ib::greeks::{OptionQuote, OptionState, RETURN_BASED};
use kw_ib::ib::{
    Endpoint, HistoryRequest, IbError, OptionDetails, PositionEvent, SNAPSHOT_DEADLINE,
    SentRequests, Session, SymbolMatch, candidate_from_details, default_duration,
    resolve_candidates,
};
use kw_ib::lines::Line;
use kw_ib::live::Notice as FeedNotice;
use kw_ib::local::{configure_recording, host_label, repo_root, write_atomic};
use kw_ib::quotes::{Feed, QuoteItem, QuoteStatus, quote_item};
use kw_ib::recording::{ALLOWED_OUTGOING, recorded_requests};
use kw_ib::replay::{
    CLOSING_FILE, Closing, Deviation, Message, Outcome, Stream, compare_with, deviations_with,
    read_run, records_volume,
};
use kw_ib::select::{FutureRoot, InstrumentSpec, expires_at, future_filter, select_stock};
use kw_ib::stream_check::{StreamCheck, StreamEvent, StreamLimits, Verdict};
use kw_ib::worker::{use_rth, use_rth_for};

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
    /// Beweis 10: baut die Reihe eines Live-Laufs (`kerzen-watch … --record`)
    /// aus dem Mitschnitt nach und vergleicht sie mit `chart.json`. Ohne TWS.
    Replay {
        /// Ordner des Laufs, recordings/<lauf>/
        dir: PathBuf,
        /// Frische Historie (kw-probe fetch) zum Vergleich; jede Abweichung
        /// wird aufgelistet.
        #[arg(long, value_name = "DATEI")]
        against: Option<PathBuf>,
    },
    /// Holt eine Historie und schreibt sie als Testdatei.
    Fetch {
        /// SPY, AAPL …, VX oder RTY.
        symbol: String,
        /// 1m, 5m, 15m, 30m, 1h, 4h, 1d oder 1w.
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
    /// Löst Symbole wie die App auf und zeigt die Kontraktdaten.
    Resolve {
        /// SPY, SPX, RUT, VIX, ES, MES, NQ, YM, M2K, VX, RTY … oder
        /// `#<conId>` für einen festen Kontrakt (Aktie, Index, Future).
        #[arg(required = true)]
        symbols: Vec<String>,
        #[command(flatten)]
        conn: Conn,
    },
    /// Offene Positionen wie im Chart, mit Basiswert und Linien; ohne
    /// Mitschnitt.
    Positions {
        #[command(flatten)]
        conn: Conn,
    },
    /// Tickersuche bei IB wie im Suchfeld der App; ohne Mitschnitt.
    Search {
        /// Anfang eines Symbols oder Wort aus dem Namen; mehrere Wörter
        /// gelten als ein Text.
        #[arg(required = true)]
        text: Vec<String>,
        #[command(flatten)]
        conn: Conn,
    },
    /// Kennzahlen einer Option wie im Chart: je Sekunde IV, Delta,
    /// Modellpreis, Basiswertkurs, Bid und Ask; ohne Mitschnitt.
    OptionQuote {
        /// `#<conId>` der Option (OPT oder FOP), etwa aus `kw-probe positions`.
        contract: String,
        /// So viele Sekunden lang.
        #[arg(long, default_value_t = 10)]
        secs: u64,
        #[command(flatten)]
        conn: Conn,
    },
    /// Fortlaufender Futures-Chart wie in der App: Kette, Rolls, Versätze,
    /// Kerzen je Abschnitt; ohne Mitschnitt.
    Continuous {
        /// ES, MES, NQ, MNQ, YM, MYM, RTY, M2K oder VX.
        root: String,
        /// 1m, 5m, 15m, 30m, 1h, 4h, 1d oder 1w.
        bar_size: BarSize,
        /// Abschnitte (Kontrakte) einschließlich des aktuellen.
        #[arg(long, default_value_t = 3)]
        segments: usize,
        #[command(flatten)]
        conn: Conn,
    },
    /// Formel aus Tickern wie im Symbolfeld der App: je Ticker Auflösung
    /// und Historie, dann die gemeinsamen Kerzen und die letzten
    /// Formelkerzen; ohne Mitschnitt.
    Formula {
        /// Formel in Anführungszeichen, etwa 'SPY/QQQ', 'ES-NQ',
        /// '(AAPL+MSFT)/2', 'GLD*10+5' oder '1/VIX'. Beginnt sie mit einem
        /// Minus, vorher `--`: `formula -- '-ES+NQ' 5m`.
        formula: String,
        /// 1m, 5m, 15m, 30m, 1h, 4h, 1d oder 1w.
        bar_size: BarSize,
        /// Dauer im IB-Format je Ticker, etwa „2 D“; ohne Angabe die der
        /// App für diese Kerzengröße.
        #[arg(long)]
        duration: Option<String>,
        /// So viele Formelkerzen vom Ende zeigen.
        #[arg(long, default_value_t = 10)]
        last: usize,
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

    /// Nur in den Bericht (ignorierter Ordner), nicht auf die Konsole: für
    /// Zeilen mit Kursen (Codex S5 R2).
    fn detail(&mut self, line: impl AsRef<str>) {
        self.text.push_str(&redact(line.as_ref()));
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
            lines.push(kw_ib::local::log_text(&format!(
                "{} {}: {}",
                record.level(),
                record.target(),
                record.args()
            )));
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
/// (ibapi meldet einen Schreibfehler nur im Log, `transport/recorder.rs`).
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
                "- Handshake und StartApi stehen nicht im Mitschnitt (ibapi connection/sync.rs).",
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

/// Ende eines Kontrakts laut IB als Text: `JJJJMMTT HH:MM:SS Zone` mit der
/// Zone, die die TWS nennt, ohne gemeldete Uhrzeit nur der Tag.
fn ib_expiry_text(row: &ContractDetailsWithLastTrade) -> String {
    let clock = |date: time::Date, t: time::Time, zone: &str| {
        let (h, m, s) = t.as_hms();
        format!(
            "{:04}{:02}{:02} {h:02}:{m:02}:{s:02} {zone}",
            date.year(),
            u8::from(date.month()),
            date.day()
        )
    };
    match &row.last_trade {
        Some(WireTime::Zoned { local, zone }) => clock(local.date(), local.time(), zone),
        Some(WireTime::Utc(t)) => clock(t.date(), t.time(), "UTC"),
        Some(WireTime::Other(text)) => text.clone(),
        None => row
            .details
            .contract
            .last_trade_date_or_contract_month
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
    }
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
    sub: Line<Subscription<HistoricalDataFrame>>,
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

fn stream_error(e: &IbError) -> StreamEvent {
    StreamEvent::Error {
        class: e.class(),
        text: e.to_string(),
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
            Ok(SubscriptionItem::Data(HistoricalDataFrame::Bars(bars))) => {
                StreamEvent::Historical { bars: bars.len() }
            }
            Ok(SubscriptionItem::Data(HistoricalDataFrame::End { .. })) => StreamEvent::End,
            Ok(SubscriptionItem::Data(HistoricalDataFrame::Update(_))) => StreamEvent::Update,
            Ok(SubscriptionItem::Notice(n)) => StreamEvent::Notice {
                code: n.code,
                text: n.message,
            },
            Ok(SubscriptionItem::Gap(gap)) => stream_error(&IbError::from_gap(gap)),
            Err(e) => stream_error(&IbError::from_api(e, "Stream")),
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
        kw_ib::local::client_id_label(conn.client_id),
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
        "- verbunden in {:.1} s, Serverversion {} (ibapi 6.3 verlangt ≥ 213)",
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
        let rows = match session.contract_details_with_last_trade(&spec) {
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
        let mut sorted: Vec<_> = rows.iter().map(|r| (ib_expiry_text(r), r)).collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let details: Vec<ContractDetails> = rows.iter().map(|r| r.details.clone()).collect();
        let mut hidden = 0;
        for (ib_text, row) in &sorted {
            let d = &row.details;
            let c = candidate_from_details(d);
            let passes = future_filter(root_kind, &c);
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
                ib_text,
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
        let use_rth = kw_ib::worker::use_rth(inst);
        for size in PROBE_SIZES {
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
        let use_rth = kw_ib::worker::use_rth(inst);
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
        let use_rth = kw_ib::worker::use_rth(inst);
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
        for size in PROBE_SIZES {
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
    // Nach der Art des aufgelösten Instruments, auch bei `#<conId>`.
    let use_rth = use_rth(&instrument);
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

/// Kerzengrößen der Probe, wie in Meilenstein 1 geprüft. Tag, Woche, 30m
/// und 4h kommen über die App; die Probe fragt sie nicht an.
const PROBE_SIZES: [BarSize; 4] = [BarSize::M1, BarSize::M5, BarSize::M15, BarSize::H1];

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
    let record = match &cli.command {
        Command::Check { conn, .. } | Command::Fetch { conn, .. } => conn.record,
        Command::Resolve { conn, .. }
        | Command::Positions { conn }
        | Command::Search { conn, .. }
        | Command::OptionQuote { conn, .. }
        | Command::Continuous { conn, .. }
        | Command::Formula { conn, .. } => {
            // Antworten der Positionen enthalten das Konto: nie mitschneiden.
            if conn.record {
                warn("--record gilt nur für check und fetch");
                return ExitCode::from(2);
            }
            false
        }
        Command::Replay { .. } => false,
    };
    #[allow(unsafe_code)]
    // SAFETY: Bis hier läuft in diesem Prozess kein weiterer Thread; der
    // Logger startet keinen.
    let rec = unsafe { configure_recording(&root, &run, record) };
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
        Command::Replay { dir, against } => run_replay(&root, &run, dir, against.as_deref()),
        Command::Resolve { symbols, conn } => run_resolve(symbols, conn),
        Command::Positions { conn } => run_positions(conn),
        Command::Search { text, conn } => run_search(text, conn),
        Command::OptionQuote {
            contract,
            secs,
            conn,
        } => run_option_quote(contract, *secs, conn),
        Command::Continuous {
            root,
            bar_size,
            segments,
            conn,
        } => run_continuous(root, *bar_size, *segments, conn),
        Command::Formula {
            formula,
            bar_size,
            duration,
            last,
            conn,
        } => run_formula(formula, *bar_size, duration.as_deref(), *last, conn),
    }
}

// ---------------------------------------------------------------------------
// Auflösen und Positionen (Funktion „Optionen im Chart“)

fn open_session(conn: &Conn) -> Option<Session> {
    match Session::open(&endpoint(conn)) {
        Ok(s) => Some(s),
        Err(e) => {
            warn(format!("Verbindung fehlgeschlagen: {e}"));
            None
        }
    }
}

fn instrument_line(i: &Instrument) -> String {
    format!(
        "{:?} {} ({}) conId {} Börse {}{} Zone {} Tick {}{}{}",
        i.kind,
        i.symbol,
        i.local_symbol,
        i.con_id,
        i.exchange,
        i.primary_exchange
            .as_deref()
            .map_or(String::new(), |p| format!("/{p}")),
        i.time_zone,
        i.min_tick,
        i.multiplier
            .map_or(String::new(), |m| format!(" Faktor {m}")),
        i.last_trade_date
            .map_or(String::new(), |d| format!(" letzter Handelstag {d}")),
    )
}

fn run_resolve(symbols: &[String], conn: &Conn) -> ExitCode {
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    let mut failed = 0;
    for symbol in symbols {
        let spec = InstrumentSpec::parse(symbol, None);
        match session.resolve(&spec, None, None) {
            Ok(i) => {
                say(format!("{symbol}: {}", instrument_line(&i)));
                let end = spec
                    .trading_end(&i)
                    .map_or(String::new(), |t| format!(", gilt bis {t}"));
                say(format!(
                    "  {}{end}",
                    if use_rth(&i) {
                        "nur reguläre Handelszeit"
                    } else {
                        "volle Handelszeit"
                    }
                ));
            }
            Err(e) => {
                failed += 1;
                warn(format!("{symbol}: {e}"));
            }
        }
    }
    session.disconnect();
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

// ---------------------------------------------------------------------------
// Fortlaufende Futures

/// Höchstens so viele Nachladeschritte; ein Abschnitt braucht je nach
/// Kerzengröße mehrere.
const CONTINUOUS_ROUNDS: usize = 60;

fn run_continuous(root: &str, bar_size: BarSize, segments: usize, conn: &Conn) -> ExitCode {
    let Some(root) = FutureRoot::from_symbol(root) else {
        warn(format!(
            "{root}: keine Futures-Wurzel ({})",
            FutureRoot::ALL.map(FutureRoot::symbol).join(", ")
        ));
        return ExitCode::from(2);
    };
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    let result = continuous_probe(&mut session, root, bar_size, segments.max(1));
    session.disconnect();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            warn(e);
            ExitCode::from(1)
        }
    }
}

/// Baut die fortlaufende Reihe wie die App, ohne Cache: Kette, aktueller
/// Kontrakt nach der Roll-Regel ([`Chain::continuous_front`]; zwischen Roll
/// und Verfall schon der nächste) in seinem Abschnitt, dann Nachladen, bis
/// `segments` Kontrakte erreicht sind oder IB nichts mehr hat.
fn continuous_probe(
    session: &mut Session,
    root: FutureRoot,
    bar_size: BarSize,
    segments: usize,
) -> Result<(), String> {
    // Eine Kontraktsuche: Sie liefert den aktuellen Kontrakt und, samt
    // abgelaufener, die Kette.
    let (raw, candidates) = session
        .resolve_with_candidates(&InstrumentSpec::Future(root), None, None)
        .map_err(|e| format!("Auflösen: {e}"))?;
    let zone = raw.time_zone.clone();
    let chain = Chain::from_candidates(root, &candidates).map_err(|e| format!("Kette: {e}"))?;
    let raw_index = chain
        .position(raw.con_id)
        .ok_or("aufgelöster Kontrakt fehlt in der Kette")?;
    let now = Timestamp::now().as_second();
    let index = chain.continuous_front(raw_index, now, bar_size);
    let front = chain.links()[index].instrument.clone();
    say(format!(
        "Kette {}: {} Kontrakte, mit abgelaufenen; aufgelöst {} (conId {}), fortlaufend aktuell {} (conId {}){}",
        root.symbol(),
        chain.len(),
        raw.local_symbol,
        raw.con_id,
        front.local_symbol,
        front.con_id,
        if index == raw_index {
            ""
        } else {
            ", schon gerollt"
        }
    ));
    for link in chain.links() {
        let i = &link.instrument;
        let roll = match (link.roll_in, chain.bar_cut(i.con_id, bar_size)) {
            (Some(r), Some(c)) => format!(
                ", Roll auf ihn {}, Kerzen {} ab {}",
                fmt_ts(r, &zone),
                bar_size.as_str(),
                fmt_ts(c, &zone)
            ),
            _ => ", beginnt einen Block (kein Vorgänger im Takt)".to_owned(),
        };
        say(format!(
            "  {:<8} conId {:<10} Ende {}{roll}{}",
            i.local_symbol,
            i.con_id,
            fmt_ts(link.end, &zone),
            if i.con_id == front.con_id {
                "  ← aktuell"
            } else if i.con_id == raw.con_id {
                "  ← aufgelöst"
            } else {
                ""
            }
        ));
    }
    let section = chain.section(index, bar_size);
    let history = session
        .history(&HistoryRequest {
            instrument: front.clone(),
            bar_size,
            use_rth: false,
            duration: default_duration(bar_size),
            end: None,
        })
        .map_err(|e| format!("Historie {}: {e}", front.local_symbol))?;
    let mut series = section.keep(history.series.bars(), history.span).0;
    say(format!(
        "{}: {} Kerzen {} im Abschnitt {} bis {} ({} abgefragt)",
        front.local_symbol,
        series.len(),
        bar_size.as_str(),
        section
            .from
            .map_or_else(|| "offen".to_owned(), |t| fmt_ts(t, &zone)),
        section
            .until
            .map_or_else(|| "offen".to_owned(), |t| fmt_ts(t, &zone)),
        history.series.bars().len()
    ));
    let mut offsets: Vec<RollOffset> = Vec::new();
    let mut marks = Vec::new();
    let mut rounds = 0;
    let stop = loop {
        if let Some(stop) = stop_before(series.is_empty(), marks.len() + 1, segments, rounds) {
            break stop;
        }
        rounds += 1;
        let Some(before) = series.first().map(|b| b.time) else {
            break Stop::Empty;
        };
        let mut fetch = continuous::session_fetch(session, bar_size);
        match continuous::load_older(&chain, index, bar_size, before, &mut offsets, &mut fetch) {
            Older::Bars { bars, marks: all } => {
                say(format!(
                    "  Schritt {rounds}: {} Kerzen vor {}{}",
                    bars.len(),
                    fmt_ts(before, &zone),
                    match all.len().saturating_sub(marks.len()) {
                        0 => String::new(),
                        n => format!(", {n} Roll überquert"),
                    }
                ));
                series.splice(0..0, bars);
                // Die Antwort nennt alle Rolls der Reihe.
                marks = all;
            }
            Older::End { marks: all } => {
                // Am Ende alle bekannten, auch ein Roll ohne Vergleich.
                if !all.is_empty() {
                    marks = all;
                }
                break Stop::End;
            }
            Older::Failed(e) => return Err(format!("Nachladen: {e}")),
        }
    };
    let summary = stop_line(stop, marks.len() + 1, segments, rounds);
    say("Rolls (älteste zuerst):");
    for m in &marks {
        say(format!(
            "  {} → {} am {}: Versatz {:+}{}, Verschiebung {:+}",
            m.from.name,
            m.to.name,
            fmt_ts(m.time, &zone),
            m.offset,
            m.compared_at.map_or_else(
                || " (ohne Überlapp, nicht verglichen)".to_owned(),
                |t| format!(" (verglichen {})", fmt_ts(t, &zone))
            ),
            m.shift
        ));
    }
    say("Kerzen je Abschnitt:");
    for (name, count, first) in sections(&series, &marks, &front.local_symbol) {
        say(format!(
            "  {name:<8} {count:>6}{}",
            first.map_or(String::new(), |t| format!(" ab {}", fmt_ts(t, &zone)))
        ));
    }
    match Series::new(bar_size, series.clone()) {
        Ok(s) => say(format!(
            "Reihe: {} Kerzen, streng steigend ohne doppelte Zeiten",
            s.bars().len()
        )),
        Err(e) => return Err(format!("Reihe ungültig: {e}")),
    }
    match stop {
        Stop::Exhausted => Err(summary),
        _ => {
            say(summary);
            Ok(())
        }
    }
}

/// Wie das Nachladen der Probe endete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// Die gewünschte Zahl Abschnitte ist geladen.
    Reached,
    /// Kein älterer Kontrakt, keine Daten oder kein messbarer Versatz.
    End,
    /// Keine Kerzen des aktuellen Kontrakts.
    Empty,
    /// [`CONTINUOUS_ROUNDS`] Schritte reichten nicht.
    Exhausted,
}

/// Ob das Nachladen vor dem nächsten Schritt endet. Ohne Kerzen des
/// aktuellen Kontrakts ist kein Abschnitt geladen, auch bei einem
/// gewünschten (Codex R2).
fn stop_before(empty: bool, loaded: usize, wanted: usize, rounds: usize) -> Option<Stop> {
    if empty {
        Some(Stop::Empty)
    } else if loaded >= wanted {
        Some(Stop::Reached)
    } else if rounds >= CONTINUOUS_ROUNDS {
        Some(Stop::Exhausted)
    } else {
        None
    }
}

/// Schlusszeile der Probe; ein Abbruch nach [`CONTINUOUS_ROUNDS`] ist
/// eigens kenntlich und kein vollständiger Lauf.
fn stop_line(stop: Stop, loaded: usize, wanted: usize, rounds: usize) -> String {
    match stop {
        Stop::Reached => format!("Ergebnis: {loaded} von {wanted} Abschnitten geladen"),
        Stop::End => format!(
            "Ergebnis: {loaded} von {wanted} Abschnitten; Ende der Historie (kein älterer Kontrakt im Takt, keine Daten oder kein gemeinsamer Handel am Roll)"
        ),
        Stop::Empty => "Ergebnis: keine Kerzen des aktuellen Kontrakts, nichts nachzuladen".into(),
        Stop::Exhausted => format!(
            "Abbruch nach {rounds} Schritten: erst {loaded} von {wanted} Abschnitten geladen, die Historie ginge weiter (kleinere Kerzen brauchen viele Seiten)"
        ),
    }
}

/// Kerzen je Kontrakt zwischen den Rolls: Name, Zahl, erste Zeit.
fn sections(
    series: &[Bar],
    marks: &[kw_core::RollMark],
    front: &str,
) -> Vec<(String, usize, Option<i64>)> {
    let mut out = Vec::new();
    let mut from = 0;
    for (i, m) in marks.iter().enumerate() {
        let to = series.partition_point(|b| b.time < m.time);
        let name = if i == 0 {
            &m.from.name
        } else {
            &marks[i - 1].to.name
        };
        out.push((
            name.clone(),
            to - from.min(to),
            series.get(from).map(|b| b.time),
        ));
        from = to;
    }
    out.push((
        front.to_owned(),
        series.len() - from.min(series.len()),
        series.get(from).map(|b| b.time),
    ));
    out
}

/// Tickersuche wie im Suchfeld der App: eine Abfrage, je Treffer eine Zeile.
fn run_search(words: &[String], conn: &Conn) -> ExitCode {
    let text = words.join(" ");
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    let result = session.matching_symbols(&text);
    session.disconnect();
    match result {
        Ok(found) => {
            say(format!("{:?}: {} Treffer", text.trim(), found.len()));
            for m in &found {
                say(format!("  {}", match_line(m)));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            warn(format!("Tickersuche: {e}"));
            ExitCode::from(1)
        }
    }
}

/// Ein Treffer der Tickersuche; mit Chart der Befehl, der ihn auflöst.
fn match_line(m: &SymbolMatch) -> String {
    let or_dash = |s: &str| {
        if s.is_empty() {
            "-".to_owned()
        } else {
            s.to_owned()
        }
    };
    let derivatives = if m.derivative_sec_types.is_empty() {
        String::new()
    } else {
        format!(" [{}]", m.derivative_sec_types.join(", "))
    };
    let chart = m.spec().map_or_else(
        || " (kein Chart)".to_owned(),
        |s| format!(" → kw-probe resolve '{}'", s.symbol()),
    );
    format!(
        "{} {} {} {} conId {} {}{derivatives}{chart}",
        or_dash(&m.sec_type),
        m.symbol,
        or_dash(&m.primary_exchange),
        or_dash(&m.currency),
        m.con_id,
        m.description,
    )
}

/// Wie lange auf das Ende der Positionsliste gewartet wird.
const POSITIONS_DEADLINE: Duration = Duration::from_secs(20);

fn run_positions(conn: &Conn) -> ExitCode {
    use kw_core::holdings::{held_symbols, position_lines};
    use kw_ib::positions::Book;
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    let sub = match session.positions() {
        Ok(s) => s,
        Err(e) => {
            warn(format!("Positionen: {e}"));
            return ExitCode::from(1);
        }
    };
    let mut book = Book::default();
    let deadline = Instant::now() + POSITIONS_DEADLINE;
    let mut complete = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match sub.next_timeout(left) {
            Some(Ok(PositionEvent::Holding { slot, holding })) => {
                book.apply(slot, holding);
            }
            Some(Ok(PositionEvent::End)) => {
                book.end();
                complete = true;
                break;
            }
            // Nur die Kennung: Der Text könnte ein Konto nennen.
            Some(Ok(PositionEvent::Notice(code))) => say(format!("TWS {code}")),
            Some(Err(e)) => {
                warn(format!("Positionen: {e}"));
                return ExitCode::from(1);
            }
            None => break,
        }
    }
    drop(sub);
    if !complete {
        warn("Positionen: keine vollständige Liste in 20 s");
        return ExitCode::from(1);
    }
    let mut holdings = book.holdings();
    say(format!(
        "{} Positionen ({})",
        holdings.len(),
        book.summary()
    ));
    for h in &mut holdings {
        if h.needs_underlying() {
            match session.option_details(h, None) {
                Ok(Some(d)) => {
                    h.underlying = d.underlying;
                    h.exchange = d.exchange;
                    if let (Some(o), Some(expiry)) = (h.option.as_mut(), d.expiry) {
                        o.expiry = expiry;
                    }
                    if !h.knows_multiplier() {
                        h.multiplier = d.multiplier.unwrap_or(0.0);
                    }
                }
                Ok(None) => {}
                Err(e) => warn(format!("{} conId {}: Basiswert: {e}", h.symbol, h.con_id)),
            }
        }
        let terms = h.option.map_or(String::new(), |o| {
            format!(" {:?} {} {}", o.right, o.strike, o.expiry)
        });
        let quote = h.option.map_or(String::new(), |_| {
            format!(
                " Börse {} → kw-probe option-quote '#{}'",
                h.exchange.as_deref().unwrap_or("–"),
                h.con_id
            )
        });
        say(format!(
            "  {:?} {} {}{terms} conId {} Einstand/Stück {} Basiswert {}{quote}",
            h.kind,
            h.symbol,
            h.quantity,
            h.con_id,
            h.unit_cost().map_or("–".to_owned(), |c| format!("{c:.4}")),
            h.underlying.map_or("–".to_owned(), |u| u.to_string()),
        ));
    }
    // Die Linien je Symbol wie im Chart, ohne Kurs (keine Abstände).
    for symbol in held_symbols(&holdings) {
        let spec = InstrumentSpec::parse(&symbol, None);
        let instrument = match session.resolve(&spec, None, None) {
            Ok(i) => i,
            Err(e) => {
                warn(format!("{symbol}: {e}"));
                continue;
            }
        };
        let today = instrument
            .exchange_time_zone()
            .map_or_else(
                || Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::UTC),
                |tz| Timestamp::now().to_zoned_datetime(tz),
            )
            .date();
        let format = kw_core::decimal::Tick::of(instrument.min_tick)
            .map_or(kw_core::PriceFormat::Decimal(2), kw_core::PriceFormat::of);
        let lines = position_lines(&instrument, &holdings, None, today, format);
        say(format!(
            "Chart {symbol} ({}, conId {}): {} Linien",
            instrument.local_symbol,
            instrument.con_id,
            lines.len()
        ));
        for l in lines {
            say(format!(
                "  {:?}{} {}",
                l.kind,
                if l.dashed { " gestrichelt" } else { "" },
                l.text
            ));
        }
    }
    session.disconnect();
    ExitCode::SUCCESS
}

/// Kontraktdetails einer Option über ihre conId: zuerst als OPT, bei
/// Misserfolg (Fehler oder leere Antwort) als FOP.
fn option_details_for(session: &mut Session, con_id: i64) -> Option<(HoldingKind, OptionDetails)> {
    for kind in [HoldingKind::Option, HoldingKind::FutureOption] {
        let probe = Holding {
            currency: "USD".into(),
            trading_class: None,
            con_id,
            kind,
            symbol: String::new(),
            quantity: 0.0,
            avg_cost: 0.0,
            multiplier: 0.0,
            option: None,
            underlying: None,
            exchange: None,
        };
        match session.option_details(&probe, None) {
            Ok(Some(d)) if d != OptionDetails::default() => return Some((kind, d)),
            Ok(_) => say(format!("{kind:?}: keine Kontraktdetails")),
            Err(e) => say(format!("{kind:?}: {e}")),
        }
    }
    None
}

/// Eine Zeile mit den Kennzahlen einer Option.
fn option_quote_line(q: &OptionQuote) -> String {
    let num =
        |v: Option<f64>, digits: usize| v.map_or("–".to_owned(), |x| format!("{x:.digits$}"));
    let iv = q
        .implied_vol
        .map_or("–".to_owned(), |v| format!("{:.1}%", v * 100.0));
    let status = match &q.status {
        QuoteStatus::Waiting => "wartet".to_owned(),
        QuoteStatus::Offline => "offline".to_owned(),
        QuoteStatus::Saved => "gespeichert".to_owned(),
        QuoteStatus::Live => "live".to_owned(),
        QuoteStatus::Failed(why) => format!("gescheitert: {why}"),
    };
    let flags = [(q.delayed, " verzögert"), (q.stale, " veraltet")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, text)| *text)
        .collect::<String>();
    format!(
        "IV {iv} Delta {} Gamma {} Theta {} Modell {} Basis {} Bid {} Ask {} Last {} {status}{flags}",
        num(q.delta, 3),
        num(q.gamma, 4),
        num(q.theta, 3),
        num(q.model_price, 2),
        num(q.underlying_price, 2),
        num(q.bid, 2),
        num(q.ask, 2),
        num(q.last, 2),
    )
}

/// Stand der Probe `option-quote`: Werte des Abos und Zustand der
/// Kursdaten wie im Thread der App ([`kw_ib::greeks`]).
#[derive(Debug, Default)]
struct OptionWatch {
    state: OptionState,
    feed: Feed,
    /// Zuletzt gemeldete Konvention der Volatilität (`tick_attribute`).
    vol_basis: Option<Option<i32>>,
}

/// Konvention der Volatilität für die Ausgabe der Probe.
fn vol_basis_text(basis: Option<i32>) -> &'static str {
    match basis {
        Some(RETURN_BASED) => "renditebasiert",
        Some(_) => "preisbasiert, IV nicht gezeigt",
        None => "ohne Angabe, renditebasiert angenommen",
    }
}

/// Exit-Code der Probe `option-quote` aus Abbruch und Endstand: Erfolg nur
/// mit Werten. „kein Abo“ ohne Wert oder gar kein Wert in der Zeit ist ein
/// Misserfolg (Codex Optionen R3).
fn option_quote_outcome(failed: bool, status: &QuoteStatus) -> Result<(), String> {
    match status {
        _ if failed => Err("Kursabo abgebrochen".into()),
        QuoteStatus::Live => Ok(()),
        QuoteStatus::Failed(why) => Err(format!("Endstand: {why}")),
        QuoteStatus::Waiting => Err("Endstand: kein Wert".into()),
        QuoteStatus::Offline | QuoteStatus::Saved => Err("Kein aktueller IB-Kurs".into()),
    }
}

impl OptionWatch {
    /// Übernimmt einen Tick des Abos. Nennt eine Berechnung mit IV eine
    /// andere Konvention als zuletzt, kommt eine Zeile dazu zurück, damit
    /// sie an der TWS zu prüfen ist.
    fn tick(&mut self, tick: &TickTypes) -> Option<String> {
        self.state.apply(tick);
        let TickTypes::OptionComputation(c) = tick else {
            return None;
        };
        c.implied_volatility?;
        if self.vol_basis == Some(c.tick_attribute) {
            return None;
        }
        self.vol_basis = Some(c.tick_attribute);
        Some(format!(
            "IV-Konvention ({:?}): {}",
            c.tick_type,
            vol_basis_text(c.tick_attribute)
        ))
    }

    /// Meldungen der Verbindung ([`Feed::notices`]); `true` bei 1101: Das
    /// Abo ist neu zu stellen, seine Werte beginnen neu.
    fn notices(&mut self, notices: &[FeedNotice]) -> bool {
        let renew = self.feed.notices(notices).renew;
        if renew {
            self.state = OptionState::default();
        }
        renew
    }

    /// Stand wie im Thread: veraltet ohne Verbindung, nach 1100 und bei
    /// gestörter Kursfarm.
    fn quote(&self, con_id: i64, connected: bool) -> OptionQuote {
        self.state.quote(con_id, !connected || self.feed.stale())
    }
}

/// Kennzahlen einer Option wie im Chart, je Sekunde eine Zeile.
fn run_option_quote(contract: &str, secs: u64, conn: &Conn) -> ExitCode {
    let InstrumentSpec::Contract(con_id) = InstrumentSpec::parse(contract, None) else {
        warn("option-quote erwartet '#<conId>' einer Option");
        return ExitCode::from(2);
    };
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    let Some((kind, details)) = option_details_for(&mut session, con_id) else {
        warn(format!(
            "conId {con_id}: keine Option (OPT oder FOP) gefunden"
        ));
        session.disconnect();
        return ExitCode::from(1);
    };
    let or_dash = |v: Option<String>| v.unwrap_or_else(|| "–".to_owned());
    say(format!(
        "conId {con_id}: {kind:?} Börse {} Basiswert {} Verfall {} Faktor {}",
        or_dash(details.exchange.clone()),
        or_dash(details.underlying.map(|u| u.to_string())),
        or_dash(details.expiry.map(|d| d.to_string())),
        or_dash(details.multiplier.map(|m| m.to_string())),
    ));
    let Some(exchange) = details.exchange else {
        warn("Kontraktdetails ohne Börse: kein Kursabo");
        session.disconnect();
        return ExitCode::from(1);
    };
    let mut sub = match session.option_market_data(con_id, kind, &exchange) {
        Ok(s) => s,
        Err(e) => {
            warn(format!("Kursabo: {e}"));
            session.disconnect();
            return ExitCode::from(1);
        }
    };
    let mut watch = OptionWatch::default();
    let started = Instant::now();
    let end = started + Duration::from_secs(secs);
    let mut next = started + Duration::from_secs(1);
    let mut failed = false;
    loop {
        // Meldungen der Verbindung, auch die vom Aufbau (schon gestörte
        // Farmen); Texte mit Kontobezug sind schon leer.
        let notices: Vec<FeedNotice> = session
            .drain_notices()
            .iter()
            .map(|n| {
                say(format!("TWS {}: {}", n.code, n.message));
                FeedNotice::new(n.code, &n.message)
            })
            .collect();
        if watch.notices(&notices) {
            say("1101: Kursabo neu");
            drop(sub);
            sub = match session.option_market_data(con_id, kind, &exchange) {
                Ok(s) => s,
                Err(e) => {
                    warn(format!("Kursabo: {e}"));
                    session.disconnect();
                    return ExitCode::from(1);
                }
            };
        }
        let connected = session.is_connected();
        let now = Instant::now();
        if now >= next {
            say(format!(
                "{:>3} s  {}",
                next.duration_since(started).as_secs(),
                option_quote_line(&watch.quote(con_id, connected))
            ));
            next += Duration::from_secs(1);
        }
        if !connected {
            warn(format!(
                "Verbindung weg: {}",
                option_quote_line(&watch.quote(con_id, connected))
            ));
            failed = true;
            break;
        }
        if now >= end {
            break;
        }
        let item = sub
            .next_timeout(next.min(end).saturating_duration_since(now))
            .map(|item| quote_item(item, "Optionskurse"));
        match item {
            Some(Ok(QuoteItem::Tick(tick))) => {
                if let Some(line) = watch.tick(&tick) {
                    say(line);
                }
            }
            Some(Ok(QuoteItem::Notice(n))) => {
                say(format!("TWS {}: {}", n.code, n.message));
                watch.state.notice(n.code);
            }
            Some(Err(e)) => {
                warn(format!("Kursabo: {e}"));
                failed = true;
                break;
            }
            None if sub.is_terminated() => {
                warn("Kursabo beendet");
                failed = true;
                break;
            }
            None => {}
        }
    }
    drop(sub);
    session.disconnect();
    match option_quote_outcome(failed, &watch.state.quote(con_id, false).status) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            warn(why);
            ExitCode::from(1)
        }
    }
}

// ---------------------------------------------------------------------------
// Formeln

/// Ein Ticker der Formel nach Auflösung und Historie.
struct FormulaPart {
    /// Ticker wie in der Formel: `SPY`, `SAP@IBIS` oder `#756733`.
    label: String,
    instrument: Instrument,
    /// Börsenzeitzone; `None`, wenn IB eine unbekannte nennt. Dann gilt
    /// UTC wie im Chart der App.
    zone: Option<TimeZone>,
    use_rth: bool,
    bars: Vec<Bar>,
    rejected: u32,
}

impl FormulaPart {
    fn new(
        symbol: &FormulaSymbol,
        instrument: Instrument,
        use_rth: bool,
        bars: Vec<Bar>,
        rejected: u32,
    ) -> FormulaPart {
        FormulaPart {
            label: symbol_label(symbol),
            zone: instrument.exchange_time_zone(),
            instrument,
            use_rth,
            bars,
            rejected,
        }
    }

    fn zone(&self) -> TimeZone {
        self.zone.clone().unwrap_or(TimeZone::UTC)
    }
}

/// Ticker in der Schreibweise der Formel.
fn symbol_label(symbol: &FormulaSymbol) -> String {
    match &symbol.exchange {
        Some(x) => format!("{}@{x}", symbol.symbol),
        None => symbol.symbol.clone(),
    }
}

/// Liest die Formel; der Fehler mit dem Text des [`kw_core::FormulaError`].
fn read_formula(text: &str) -> Result<Formula, String> {
    Formula::parse(text).map_err(|e| format!("Formel „{}“: {e}", text.trim()))
}

/// Zeit einer Kerze in `zone`: Tages- und Wochenkerzen nur mit Datum (IB
/// datiert sie auf Mitternacht), sonst mit Uhrzeit und Kürzel der Zone.
fn zoned_time(time: i64, zone: &TimeZone, dated: bool) -> String {
    let Ok(ts) = Timestamp::from_second(time) else {
        return format!("{time}?");
    };
    let at = ts.to_zoned_datetime(zone.clone());
    match dated {
        true => at.strftime("%Y-%m-%d").to_string(),
        false => at.strftime("%Y-%m-%d %H:%M %Z").to_string(),
    }
}

/// Zeile je Ticker: lokaler Name, Zone, Tick, Handelszeit, Zahl der Kerzen,
/// erste und letzte Zeit in seiner Börsenzeit.
fn part_line(part: &FormulaPart, bar_size: BarSize) -> String {
    let i = &part.instrument;
    let zone = match part.zone {
        Some(_) => i.time_zone.clone(),
        None => format!("{} unbekannt, UTC", i.time_zone),
    };
    let rejected = match part.rejected {
        0 => String::new(),
        n => format!(", {n} abgewiesen"),
    };
    let span = match (part.bars.first(), part.bars.last()) {
        (Some(first), Some(last)) => {
            let z = part.zone();
            let dated = bar_size.is_dated();
            format!(
                ", {} bis {}",
                zoned_time(first.time, &z, dated),
                zoned_time(last.time, &z, dated)
            )
        }
        _ => String::new(),
    };
    format!(
        "{}: {} conId {} Zone {zone} Tick {}, {}, {} {} {}{rejected}{span}",
        part.label,
        i.local_symbol,
        i.con_id,
        i.min_tick,
        if part.use_rth {
            "reguläre Handelszeit"
        } else {
            "volle Handelszeit"
        },
        part.bars.len(),
        candles(part.bars.len()),
        bar_size.as_str(),
    )
}

/// „Kerze“ oder „Kerzen“ nach der Zahl.
fn candles(n: usize) -> &'static str {
    match n {
        1 => "Kerze",
        _ => "Kerzen",
    }
}

/// Ergebnis der Zusammenlegung für die Ausgabe.
struct FormulaOutcome {
    lines: Vec<String>,
    /// Zahl der Formelkerzen (gemeinsame Kerzen aller Ticker).
    common: usize,
}

/// Zusammenlegung wie im Formelchart der App, ohne TWS: [`combine`] in der
/// Zone des ersten Tickers, [`formula_tick`] aus den Ticks der Teile und
/// den Formelkerzen, dann die letzten `last` Kerzen mit Zeit in dieser
/// Börsenzeit und O/H/L/C auf den Tick gerundet ([`snap`]). `parts[i]`
/// gehört zu `formula.symbols()[i]`.
/// Zahl der Zeiten, an denen jeder Ticker von `formula` eine Kerze hat:
/// [`combine`] mit der Summe der Ticker, die dort immer einen Wert hat.
fn matched_times(
    formula: &Formula,
    parts: &[PartBars<'_>],
    bar_size: BarSize,
    zone: &TimeZone,
) -> usize {
    let terms: Vec<String> = formula
        .symbols()
        .iter()
        .map(|s| match &s.exchange {
            Some(x) => format!("{}@{x}", s.symbol),
            None => s.symbol.clone(),
        })
        .collect();
    match Formula::parse(&format!("{}+0", terms.join("+"))) {
        Ok(sum) if sum.symbols() == formula.symbols() => combine(&sum, parts, bar_size, zone).len(),
        _ => 0,
    }
}

fn formula_lines(
    formula: &Formula,
    bar_size: BarSize,
    parts: &[FormulaPart],
    last: usize,
) -> FormulaOutcome {
    let zones: Vec<TimeZone> = parts.iter().map(FormulaPart::zone).collect();
    let zone = zones.first().cloned().unwrap_or(TimeZone::UTC);
    let zone_name = parts.first().map_or_else(
        || "UTC".to_owned(),
        |p| match p.zone {
            Some(_) => p.instrument.time_zone.clone(),
            None => "UTC".to_owned(),
        },
    );
    let input: Vec<PartBars<'_>> = parts
        .iter()
        .zip(&zones)
        .map(|(p, zone)| PartBars {
            bars: &p.bars,
            zone,
        })
        .collect();
    let bars = combine(formula, &input, bar_size, &zone);
    let ticks: Vec<f64> = parts.iter().map(|p| p.instrument.min_tick).collect();
    let tick = formula_tick(&ticks, &bars);
    // `formula_tick` liefert immer einen Tick, den `Tick::of` annimmt.
    let decimals = Tick::of(tick).map_or(8, |t| t.decimals());
    let price = |x: f64| format_fixed(snap(x, tick), decimals);
    let mut lines = vec![format!(
        "Formel {} {}: {} gemeinsame {} in Zone {zone_name}, Tick {}",
        formula.text(),
        bar_size.as_str(),
        bars.len(),
        candles(bars.len()),
        format_fixed(tick, decimals)
    )];
    // Zeiten, an denen alle Ticker eine Kerze haben: die Summe der Ticker
    // hat dort immer einen Wert. Fehlen Formelkerzen darunter, hat die
    // Formel dort keinen (etwa Division durch null; Codex Formeln R2).
    let matched = matched_times(formula, &input, bar_size, &zone);
    if matched > bars.len() {
        lines.push(format!(
            "{} von {matched} gemeinsamen Zeiten ohne Wert der Formel (etwa Division durch null).",
            matched - bars.len()
        ));
    }
    if matched == 0 {
        lines.push(
            "keine gemeinsamen Kerzen: Die Ticker haben keine Kerze zur selben Zeit (bei Tages- und Wochenkerzen am selben Datum)."
                .to_owned(),
        );
    }
    let shown = &bars[bars.len() - last.min(bars.len())..];
    let what = match shown.len() {
        0 => None,
        1 => Some("Letzte Formelkerze".to_owned()),
        n => Some(format!("Letzte {n} Formelkerzen")),
    };
    if let Some(what) = what {
        lines.push(format!(
            "{what} (Börsenzeit {zone_name}, auf den Tick gerundet):"
        ));
    }
    let dated = bar_size.is_dated();
    for b in shown {
        lines.push(format!(
            "  {}  O {}  H {}  L {}  C {}",
            zoned_time(b.time, &zone, dated),
            price(b.open),
            price(b.high),
            price(b.low),
            price(b.close)
        ));
    }
    FormulaOutcome {
        common: bars.len(),
        lines,
    }
}

/// Ein Ticker wie ein Chart der App: Auflösung (Futures der vordere
/// Kontrakt, kein Monat, nicht fortlaufend), Handelszeit nach
/// [`use_rth_for`] ohne Vor-/Nachbörse, Historie (TRADES) über die Bremse
/// der Sitzung.
fn load_formula_part(
    session: &mut Session,
    symbol: &FormulaSymbol,
    bar_size: BarSize,
    duration: IbDuration,
) -> Result<FormulaPart, String> {
    let spec = InstrumentSpec::parse(&symbol.symbol, symbol.exchange.as_deref());
    let instrument = session
        .resolve(&spec, None, None)
        .map_err(|e| format!("Auflösung: {e}"))?;
    let use_rth = use_rth_for(&instrument, bar_size, false);
    let history = session
        .history(&HistoryRequest {
            instrument: instrument.clone(),
            bar_size,
            use_rth,
            duration,
            end: None,
        })
        .map_err(|e| format!("Historie {}: {e}", instrument.local_symbol))?;
    Ok(FormulaPart::new(
        symbol,
        instrument,
        use_rth,
        history.series.bars().to_vec(),
        history.rejected,
    ))
}

fn run_formula(
    text: &str,
    bar_size: BarSize,
    duration: Option<&str>,
    last: usize,
    conn: &Conn,
) -> ExitCode {
    let formula = match read_formula(text) {
        Ok(f) => f,
        Err(e) => {
            warn(e);
            return ExitCode::from(2);
        }
    };
    let duration = match duration {
        Some(text) => match text.parse::<IbDuration>() {
            Ok(d) => d,
            Err(e) => {
                warn(format!("--duration: {e}"));
                return ExitCode::from(2);
            }
        },
        None => default_duration(bar_size),
    };
    let Some(mut session) = open_session(conn) else {
        return ExitCode::from(1);
    };
    say(format!(
        "Formel {} {}: {} Ticker, Dauer je Ticker {duration}",
        formula.text(),
        bar_size.as_str(),
        formula.symbols().len()
    ));
    // Alle Ticker, auch nach einem Fehler: So zeigt ein Lauf jedes Problem.
    let mut parts = Vec::new();
    let mut failed = 0;
    for symbol in formula.symbols() {
        match load_formula_part(&mut session, symbol, bar_size, duration) {
            Ok(part) => {
                say(part_line(&part, bar_size));
                parts.push(part);
            }
            Err(e) => {
                failed += 1;
                warn(format!("{}: {e}", symbol_label(symbol)));
            }
        }
    }
    session.disconnect();
    for w in take_warnings() {
        warn(format!("Meldung aus dem ibapi-Log: {w}"));
    }
    if failed > 0 {
        warn(format!(
            "{failed} von {} Tickern ohne Kerzen, keine Formelreihe",
            formula.symbols().len()
        ));
        return ExitCode::from(1);
    }
    let outcome = formula_lines(&formula, bar_size, &parts, last);
    for line in &outcome.lines {
        say(line);
    }
    match outcome.common {
        0 => ExitCode::from(1),
        _ => ExitCode::SUCCESS,
    }
}

// ---------------------------------------------------------------------------
// Beweis 10

fn bar_text(b: Option<Bar>) -> String {
    match b {
        Some(b) => format!("O {} H {} L {} C {}", b.open, b.high, b.low, b.close),
        None => "fehlt".into(),
    }
}

/// Datei und ob sie Volumen enthält ([`records_volume`]).
fn load_fixture(path: &Path) -> Result<(Fixture, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let fixture = Fixture::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((fixture, records_volume(&text)))
}

/// Die Abweichungen mit Kursen stehen nur im Bericht.
fn list_deviations(report: &mut Report, devs: &[Deviation], tz: &str, left: &str, right: &str) {
    report.line(format!(
        "- {} Abweichungen, Kerzen mit Kursen nur im Bericht",
        devs.len()
    ));
    report.detail(format!("| Zeit | {left} | {right} |"));
    report.detail("|---|---|---|");
    for d in devs {
        report.detail(format!(
            "| {} | {} | {} |",
            fmt_ts(d.time, tz),
            bar_text(d.left),
            bar_text(d.right)
        ));
    }
}

/// Kurzbeschreibung einer Antwort für den Bericht.
fn message_text(m: &Message, tz: &str) -> String {
    match m {
        Message::Data { bars, .. } => format!("Daten, {} Kerzen", bars.len()),
        Message::Update { bar, .. } => {
            let t = bar.map_or("ungültig".into(), |b| fmt_ts(b.time, tz));
            format!("Update {t}")
        }
        Message::End { .. } => "Ende des Snapshots".into(),
        Message::Broken { why, .. } => format!("gescheitert: {why}"),
        Message::Unrouted { why } => format!("ohne Abfrage: {why}"),
    }
}

/// Beweis 10: Reihe des Charts (`chart.json`) gegen den Nachbau aus dem
/// Mitschnitt desselben Laufs ([`kw_ib::replay`]), wahlweise gegen eine
/// frische Historie. Dazu Beweis 12 für den Mitschnitt des Laufs. Der
/// Bericht enthält Kurse und geht nach `reports/`.
///
/// Ergebnis: bestanden (0), nicht bestanden (1) oder offen (2), wenn nur
/// Abweichungen gegen die frische Historie bleiben; ihre Herkunft belegen
/// die beiden Mitschnitte (Plan, Beweis 10).
fn run_replay(root: &Path, run: &str, dir: &Path, against: Option<&Path>) -> ExitCode {
    let mut report = Report::default();
    report.line(format!("# kw-probe replay {run}"));
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    report.line(format!("- Lauf: {}", name.as_deref().unwrap_or("?")));
    let report_path = root.join("reports").join(format!("{run}-replay.md"));
    let (chart, chart_volume) = match load_fixture(&dir.join("chart.json")) {
        Ok(c) => c,
        Err(e) => {
            report.fail(format!("Reihe des Charts nicht lesbar: {e}"));
            let _ = report.save(&report_path);
            return ExitCode::from(1);
        }
    };
    let tz = chart.instrument.time_zone.clone();
    report.line(format!(
        "- {} {}, {} Kerzen im Chart, {} Kerzen abgewiesen",
        chart.instrument.local_symbol,
        chart.bar_size.as_str(),
        chart.bars.len(),
        chart.rejected_bars
    ));

    report.heading("Chart gegen Mitschnitt (Beweis 10)");
    if chart.bars.is_empty() {
        // Codex S5 R3: Ein leerer Chart beweist nichts.
        report.fail("Chart ohne Kerzen");
    }
    // Zustand beim Schließen (Codex S5 R3): Nur „live“ kann bestehen.
    let closing = std::fs::read_to_string(dir.join(CLOSING_FILE))
        .map_err(|e| e.to_string())
        .and_then(|t| Closing::parse(&t));
    let closed_at = match &closing {
        Ok(c) => {
            report.line(format!("- Zustand beim Schließen: {}", c.status));
            if !c.is_live() {
                report.defer(format!(
                    "Fenster stand beim Schließen auf „{}“, nicht „live“",
                    c.status
                ));
            }
            c.at()
        }
        Err(e) => {
            report.defer(format!(
                "Zustand beim Schließen fehlt ({CLOSING_FILE}: {e})"
            ));
            chart.fetched_at as f64
        }
    };
    let mut source = std::collections::HashMap::new();
    match read_run(dir) {
        Err(e) => report.fail(format!("Mitschnitt nicht lesbar: {e}")),
        Ok(run) => {
            let messages = run.messages;
            if !run.missing.is_empty() {
                report.defer(format!(
                    "Mitschnitt unvollständig: {} Dateinummern fehlen",
                    run.missing.len()
                ));
            }
            match stream_mismatch(&run.streams, &chart) {
                Some(why) => report.fail(why),
                None => report.line(format!(
                    "- {} Abo-Abfragen passend zum Chart (Instrument, Kerzengröße, Handelszeit, Datenart)",
                    run.streams.len()
                )),
            }
            let (verdict, replayed) = compare_with(
                chart.bar_size,
                &chart.bars,
                !chart_volume,
                &run.streams,
                &messages,
                closed_at,
            );
            let c = replayed.counts;
            source = replayed.source;
            report.line(format!(
                "- Nachbau: {} Antworten, {} Sitzungen, {} Snapshots ({} ungültig), {} Updates, {} Kerzen abgewiesen, {} gescheitert, {} ohne Abfrage, {} übergangen",
                messages.len(),
                c.sessions,
                c.snapshots,
                c.bad_snapshots,
                c.updates,
                c.rejected,
                c.broken,
                c.unrouted,
                c.skipped
            ));
            if c.snapshots == 0 {
                report.fail("kein vollständiger Snapshot im Mitschnitt");
            }
            if c.rejected != u64::from(chart.rejected_bars) {
                report.line(format!(
                    "- Hinweis: abgewiesen im Chart {}, im Nachbau {}",
                    chart.rejected_bars, c.rejected
                ));
            }
            match verdict {
                Outcome::Exact => {
                    report.line("- gleich: die Reihe im Chart ist exakt der Endstand des Nachbaus");
                }
                Outcome::Prefix { after, tail } => {
                    report.line(format!(
                        "- gleich dem Stand nach Nachricht {} ({} von {}); danach waren beim Schließen noch {} Updates unterwegs (angekommen höchstens {} s vorher):",
                        messages[after].seq,
                        after + 1,
                        messages.len(),
                        tail.len(),
                        kw_ib::replay::IN_FLIGHT_SECS
                    ));
                    for r in &tail {
                        report.line(format!(
                            "  - Nachricht {}, Sitzung {}: {}",
                            r.seq,
                            r.session,
                            message_text(&r.message, &tz)
                        ));
                    }
                }
                Outcome::Undecided { after, tail } => {
                    report.line(format!(
                        "- gleich dem Stand nach Nachricht {}; danach änderten {} Updates die Reihe, aber ihre Ankunft ist nicht belegt (Dateizeiten fehlen oder liegen nach dem Schließen, etwa nach einem Kopieren)",
                        messages[after].seq,
                        tail.len()
                    ));
                    report.defer(
                        "Rest nach dem Stand des Charts ohne belegte Ankunft; den Mitschnitt am Ort prüfen",
                    );
                }
                Outcome::Stalled { after, tail } => {
                    report.fail(format!(
                        "Chart blieb nach Nachricht {} stehen; danach änderten {} Nachrichten die Reihe, mehr oder früher als beim Schließen unterwegs sein kann",
                        messages[after].seq,
                        tail.len()
                    ));
                    for r in tail.iter().take(10) {
                        report.line(format!(
                            "  - Nachricht {}, Sitzung {}: {}",
                            r.seq,
                            r.session,
                            message_text(&r.message, &tz)
                        ));
                    }
                }
                Outcome::Differs(devs) => {
                    report.fail(format!("{} Abweichungen gegen den Nachbau", devs.len()));
                    list_deviations(&mut report, &devs, &tz, "Chart", "Nachbau");
                }
            }
        }
    }

    report_live_requests(&mut report, dir);

    if let Some(path) = against {
        report.heading("Chart gegen frische Historie");
        match load_fixture(path) {
            Err(e) => report.fail(format!("Historie nicht lesbar: {e}")),
            Ok((fresh, fresh_volume)) => match fresh_mismatch(&chart, &fresh) {
                Some(why) => report.fail(format!("Historie passt nicht: {why}")),
                None => compare_fresh(
                    &mut report,
                    &chart,
                    &fresh,
                    !(chart_volume && fresh_volume),
                    &source,
                    path,
                ),
            },
        }
    }

    report.heading("Ergebnis");
    let open = report.deferred.clone();
    if report.failures.is_empty() && open.is_empty() {
        report.line("- bestanden");
    }
    for f in report.failures.clone() {
        report.line(format!("- nicht bestanden: {f}"));
    }
    for d in &open {
        report.line(format!("- offen: {d}"));
    }
    let saved = report.save(&report_path);
    match &saved {
        Ok(()) => say(format!("\nBericht: {}", report_path.display())),
        Err(e) => warn(format!("Bericht nicht gespeichert: {e}")),
    }
    if !report.failures.is_empty() || saved.is_err() {
        ExitCode::from(1)
    } else if !open.is_empty() {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

/// Passen die Abo-Abfragen des Laufs zum Chart? Ohne Abo oder bei einer
/// fremden Abfrage ist der Nachbau kein Beleg für diesen Chart (Codex S5
/// R3).
fn stream_mismatch(streams: &[Stream], chart: &Fixture) -> Option<String> {
    if streams.is_empty() {
        return Some("keine Abo-Abfrage (keepUpToDate) im Mitschnitt".into());
    }
    let bar_size = kw_ib::ib::ib_bar_size(chart.bar_size).to_string();
    streams.iter().find_map(|s| {
        let fits = i64::from(s.con_id) == chart.instrument.con_id
            && s.bar_size == bar_size
            && s.use_rth == chart.use_rth
            && s.what_to_show == chart.what_to_show;
        (!fits).then(|| {
            format!(
                "Abo-Abfrage {} passt nicht zum Chart: conId {}, {}, Handelszeit {}, {} statt conId {}, {}, {}, {}",
                s.seq,
                s.con_id,
                s.bar_size,
                s.use_rth,
                s.what_to_show,
                chart.instrument.con_id,
                bar_size,
                chart.use_rth,
                chart.what_to_show
            )
        })
    })
}

/// Beweis 12 für einen Live-Lauf: Der Mitschnitt hat Anfragen, und jede
/// Kennung steht in [`ALLOWED_OUTGOING`] (auch das Lebenszeichen).
fn report_live_requests(report: &mut Report, dir: &Path) {
    report.heading("Anfragen des Laufs (Beweis 12)");
    match recorded_requests(dir) {
        Err(e) => report.fail(format!("Anfragen nicht lesbar: {e}")),
        Ok(reqs) if reqs.is_empty() => report.fail("Mitschnitt ohne Anfragen"),
        Ok(reqs) => {
            for (id, name) in ALLOWED_OUTGOING {
                let n = reqs.iter().filter(|r| r.message_id == Some(id)).count();
                if n > 0 {
                    report.line(format!("- {id} {name}: {n}"));
                }
            }
            for r in reqs.iter().filter(|r| !r.allowed()) {
                let name = r.file.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                report.fail(format!(
                    "Kennung {:?} ({}) in {name}",
                    r.message_id,
                    r.name()
                ));
            }
        }
    }
}

/// Warum `fresh` nicht als frische Historie zu `chart` taugt (Codex S5
/// R2): anderes Instrument, andere Kerzen oder Daten, oder vor dem Schließen
/// des Charts geholt bzw. mit früherem Ende (dann fehlte die Live-Zeit).
fn fresh_mismatch(chart: &Fixture, fresh: &Fixture) -> Option<String> {
    let tz = chart.instrument.time_zone.as_str();
    if fresh.instrument.con_id != chart.instrument.con_id || fresh.bar_size != chart.bar_size {
        return Some(format!(
            "{} {} statt {} {}",
            fresh.instrument.local_symbol,
            fresh.bar_size.as_str(),
            chart.instrument.local_symbol,
            chart.bar_size.as_str()
        ));
    }
    if fresh.use_rth != chart.use_rth || fresh.what_to_show != chart.what_to_show {
        return Some(format!(
            "Handelszeit {} / {} statt {} / {}",
            fresh.use_rth, fresh.what_to_show, chart.use_rth, chart.what_to_show
        ));
    }
    if fresh.fetched_at < chart.fetched_at {
        return Some(format!(
            "geholt {}, vor dem Schließen des Charts {}",
            fmt_ts(fresh.fetched_at, tz),
            fmt_ts(chart.fetched_at, tz)
        ));
    }
    if let Some(end) = fresh.requested_end.filter(|&e| e < chart.fetched_at) {
        return Some(format!(
            "angefragtes Ende {} vor dem Schließen des Charts {}",
            fmt_ts(end, tz),
            fmt_ts(chart.fetched_at, tz)
        ));
    }
    None
}

/// Letzte Kerze von `bars`, die zur Zeit `close` fertig war: Ihr Intervall
/// ist vorbei, oder die nächste Kerze hatte schon begonnen. So zählt auch
/// eine verkürzte Kerze (9:30 bei 1h in der regulären Handelszeit, Codex S5
/// R2).
fn last_done(bars: &[Bar], step: i64, close: i64) -> Option<i64> {
    (0..bars.len())
        .rev()
        .find(|&k| {
            bars[k].time.checked_add(step).is_some_and(|e| e <= close)
                || bars.get(k + 1).is_some_and(|n| n.time <= close)
        })
        .map(|k| bars[k].time)
}

/// Chart gegen eine danach geholte Historie. Verglichen wird ab der ersten
/// Kerze, die beide haben, bis zur letzten Kerze, die beim Schließen des
/// Charts in einer der beiden Reihen schon fertig war (die laufende Kerze
/// darf sich danach ändern). So fällt ein Chart auf, dem das Ende fehlt
/// (Codex S5 R1), und eine Historie, der es fehlt (Codex S5 R3).
/// Jede Abweichung bleibt offen, bis die Mitschnitte ihre Herkunft belegen;
/// je Kerze steht die Nachricht des Live-Mitschnitts dabei.
fn compare_fresh(
    report: &mut Report,
    chart: &Fixture,
    fresh: &Fixture,
    prices_only: bool,
    source: &std::collections::HashMap<i64, (u64, u64)>,
    path: &Path,
) {
    let tz = chart.instrument.time_zone.as_str();
    let step = chart.bar_size.seconds();
    let first = |b: &[Bar]| b.first().map(|x| x.time);
    // Bis zur letzten fertigen Kerze beider Reihen: Fehlt der Historie
    // das Ende, fällt eine Kerze nur im Chart auf (Codex S5 R3).
    let done_at_close = last_done(&chart.bars, step, chart.fetched_at).max(last_done(
        &fresh.bars,
        step,
        chart.fetched_at,
    ));
    // Beide müssen Kerzen haben; `Option::max` hielte `None` für kleiner
    // (Gemini S5 R2).
    let start = first(&chart.bars)
        .zip(first(&fresh.bars))
        .map(|(a, b)| a.max(b));
    let (Some(from), Some(to)) = (start, done_at_close) else {
        report.fail("Chart und Historie überlappen nicht");
        return;
    };
    if from > to {
        report.fail("Chart und Historie überlappen nicht");
        return;
    }
    let within = |b: &[Bar]| -> Vec<Bar> {
        b.iter()
            .filter(|x| (from..=to).contains(&x.time))
            .copied()
            .collect()
    };
    let (a, b) = (within(&chart.bars), within(&fresh.bars));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    report.line(format!(
        "- Historie {}, geholt {}",
        name.as_deref().unwrap_or("?"),
        fmt_ts(fresh.fetched_at, tz)
    ));
    report.line(format!(
        "- Zeitraum {} bis {} (letzte fertige Kerze beim Schließen {}): {} Kerzen im Chart, {} in der Historie",
        fmt_ts(from, tz),
        fmt_ts(to, tz),
        fmt_ts(chart.fetched_at, tz),
        a.len(),
        b.len()
    ));
    let devs = deviations_with(&a, &b, prices_only);
    if devs.is_empty() {
        report.line("- keine Abweichung");
        return;
    }
    list_deviations(report, &devs, tz, "Chart", "Historie");
    report.detail("");
    report.detail("Beleg im Live-Mitschnitt je Kerze (Stand des Charts):");
    for d in &devs {
        let proof = source
            .get(&d.time)
            .map_or("keine Nachricht".into(), |(seq, s)| {
                format!("Nachricht {seq}, Sitzung {s}")
            });
        report.detail(format!("- {}: {proof}", fmt_ts(d.time, tz)));
    }
    report.defer(format!(
        "{} Abweichungen gegen die frische Historie; Herkunft mit dem Mitschnitt der Historie belegen",
        devs.len()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    // 1. Dezember 2026, 9:30 New York.
    const OPEN: i64 = 1_796_135_400;
    const H1: i64 = 3600;

    fn bar(time: i64) -> Bar {
        Bar {
            time,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.5,
            volume: 0.0,
        }
    }

    fn fixture(times: &[i64], fetched_at: i64) -> Fixture {
        Fixture {
            schema_version: SCHEMA_VERSION,
            instrument: kw_core::Instrument {
                con_id: 756_733,
                kind: kw_core::InstrumentKind::Stock,
                symbol: "SPY".into(),
                local_symbol: "SPY".into(),
                exchange: "SMART".into(),
                primary_exchange: Some("ARCA".into()),
                trading_class: "SPY".into(),
                currency: "USD".into(),
                multiplier: None,
                min_tick: 0.01,
                time_zone: "US/Eastern".into(),
                contract_month: None,
                last_trade_date: None,
                liquid_hours: None,
                trading_hours: None,
            },
            bar_size: BarSize::H1,
            what_to_show: "TRADES".into(),
            use_rth: true,
            requested_end: None,
            duration: "10 D".into(),
            fetched_at,
            rejected_bars: 0,
            bars: times.iter().map(|&t| bar(t)).collect(),
            schedule: None,
        }
    }

    #[test]
    fn a_shortened_hourly_bar_counts_as_done_once_the_next_began() {
        // Codex S5 R2: 9:30 dauert bis 10:00; um 10:15 ist sie fertig.
        let times = [OPEN, OPEN + H1 / 2, OPEN + H1 / 2 + H1];
        let bars: Vec<Bar> = times.iter().map(|&t| bar(t)).collect();
        assert_eq!(last_done(&bars, H1, OPEN + H1 / 2 + 900), Some(OPEN));
        assert_eq!(
            last_done(&bars, H1, OPEN + H1 / 2 + H1),
            Some(OPEN + H1 / 2)
        );
        assert_eq!(last_done(&bars, H1, OPEN + 600), None);
    }

    #[test]
    fn only_a_matching_later_history_is_fresh() {
        let close = OPEN + 4 * H1;
        let chart = fixture(&[OPEN], close);
        assert_eq!(fresh_mismatch(&chart, &fixture(&[OPEN], close + 60)), None);
        // Codex S5 R2: eine ältere Datei desselben Instruments.
        assert!(fresh_mismatch(&chart, &fixture(&[OPEN], close - 86_400)).is_some());
        let mut ended = fixture(&[OPEN], close + 60);
        ended.requested_end = Some(close - H1);
        assert!(fresh_mismatch(&chart, &ended).is_some());
        let mut full = fixture(&[OPEN], close + 60);
        full.use_rth = false;
        assert!(fresh_mismatch(&chart, &full).is_some());
        let mut other = fixture(&[OPEN], close + 60);
        other.instrument.con_id += 1;
        assert!(fresh_mismatch(&chart, &other).is_some());
    }

    #[test]
    fn an_empty_chart_against_a_fresh_history_fails() {
        // Gemini S5 R2: nicht „offen“, sondern nicht bestanden.
        let close = OPEN + 4 * H1;
        let mut report = Report::default();
        let fresh = fixture(&[OPEN, OPEN + H1 / 2], close + 60);
        compare_fresh(
            &mut report,
            &fixture(&[], close),
            &fresh,
            false,
            &Default::default(),
            Path::new("frisch.json"),
        );
        assert_eq!(report.failures.len(), 1, "{}", report.text);
        assert!(report.deferred.is_empty());
    }

    #[test]
    fn deviations_keep_prices_in_the_report_only() {
        // Codex S5 R2: Kurse nur im Bericht unter reports/.
        let close = OPEN + 4 * H1;
        let mut report = Report::default();
        let chart = fixture(&[OPEN, OPEN + H1 / 2], close);
        let mut fresh = fixture(&[OPEN, OPEN + H1 / 2], close + 60);
        fresh.bars[1].close = 10.75;
        compare_fresh(
            &mut report,
            &chart,
            &fresh,
            false,
            &Default::default(),
            Path::new("frisch.json"),
        );
        assert_eq!(report.deferred.len(), 1);
        assert!(report.text.contains("C 10.75"), "{}", report.text);
    }

    #[test]
    fn a_run_without_recordings_fails_with_a_report() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("recordings").join("lauf");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("chart.json"),
            fixture(&[OPEN], OPEN + H1).to_json_pretty(),
        )
        .unwrap();
        assert_eq!(
            run_replay(root.path(), "test", &dir, None),
            ExitCode::from(1)
        );
        let text = std::fs::read_to_string(root.path().join("reports/test-replay.md")).unwrap();
        assert!(text.contains("kein vollständiger Snapshot"), "{text}");
        assert!(text.contains("Mitschnitt ohne Anfragen"), "{text}");
        assert!(text.contains("keine Abo-Abfrage"), "{text}");
        assert!(text.contains("Zustand beim Schließen fehlt"), "{text}");
        // Codex S5 R3: Zustand beim Schließen nicht „live“, leerer Chart.
        std::fs::write(
            dir.join(CLOSING_FILE),
            Closing {
                status: "keine Daten".into(),
                at_ms: (OPEN + H1) * 1000,
            }
            .to_text(),
        )
        .unwrap();
        std::fs::write(
            dir.join("chart.json"),
            fixture(&[], OPEN + H1).to_json_pretty(),
        )
        .unwrap();
        assert_eq!(
            run_replay(root.path(), "test", &dir, None),
            ExitCode::from(1)
        );
        let text = std::fs::read_to_string(root.path().join("reports/test-replay.md")).unwrap();
        assert!(text.contains("„keine Daten“, nicht „live“"), "{text}");
        assert!(text.contains("Chart ohne Kerzen"), "{text}");
    }

    #[test]
    fn only_a_matching_subscription_proves_the_chart() {
        let chart = fixture(&[OPEN], OPEN + H1);
        let fits = Stream {
            seq: 3,
            session: 1,
            req_id: 7,
            con_id: i32::try_from(chart.instrument.con_id).unwrap(),
            bar_size: kw_ib::ib::ib_bar_size(chart.bar_size).to_string(),
            use_rth: chart.use_rth,
            what_to_show: chart.what_to_show.clone(),
        };
        assert_eq!(stream_mismatch(std::slice::from_ref(&fits), &chart), None);
        assert!(stream_mismatch(&[], &chart).is_some());
        for other in [
            Stream {
                bar_size: "1 min".into(),
                ..fits.clone()
            },
            Stream {
                con_id: fits.con_id + 1,
                ..fits.clone()
            },
            Stream {
                use_rth: !fits.use_rth,
                ..fits.clone()
            },
            Stream {
                what_to_show: "MIDPOINT".into(),
                ..fits.clone()
            },
        ] {
            assert!(stream_mismatch(&[fits.clone(), other], &chart).is_some());
        }
    }

    #[test]
    fn a_history_missing_the_end_shows_the_chart_candle() {
        // Codex S5 R3: Der Chart hat die fertige Kerze 10:00, die Historie
        // endet um 9:30. Die Kerze gehört in den Vergleich.
        let close = OPEN + H1 / 2 + H1 + 900;
        let mut report = Report::default();
        let chart = fixture(&[OPEN, OPEN + H1 / 2, OPEN + H1 / 2 + H1], close);
        compare_fresh(
            &mut report,
            &chart,
            &fixture(&[OPEN], close + 60),
            false,
            &Default::default(),
            Path::new("frisch.json"),
        );
        assert_eq!(report.deferred.len(), 1, "{}", report.text);
        assert!(report.failures.is_empty());
    }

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
    fn the_expiry_keeps_the_time_zone_of_the_tws() {
        // Je nach Einstellung der TWS: Zone des Kontrakts, des Nutzers, UTC.
        let row = |text: &str| ContractDetailsWithLastTrade {
            details: ContractDetails {
                time_zone_id: "US/Central".into(),
                ..Default::default()
            },
            last_trade: WireTime::parse(text),
        };
        let end: Timestamp = "2026-12-18T14:30:00Z".parse().unwrap();
        for text in [
            "20261218 08:30:00 US/Central",
            "20261218 09:30:00 America/New_York",
            "20261218-14:30:00",
        ] {
            assert!(
                expiry_agrees(
                    &ib_expiry_text(&row(text)),
                    Some(date(2026, 12, 18)),
                    Some(end)
                ),
                "{text}"
            );
        }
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
        assert!(Cli::try_parse_from(["kw-probe", "fetch", "SPY", "1d"]).is_ok());
        assert!(Cli::try_parse_from(["kw-probe", "fetch", "SPY", "2d"]).is_err());
    }

    #[test]
    fn continuous_parses_and_counts_sections() {
        let cli =
            Cli::try_parse_from(["kw-probe", "continuous", "ES", "1h", "--segments", "4"]).unwrap();
        match cli.command {
            Command::Continuous {
                root,
                bar_size,
                segments,
                conn,
            } => {
                assert_eq!(root, "ES");
                assert_eq!(bar_size, BarSize::H1);
                assert_eq!(segments, 4);
                assert!(!conn.record);
            }
            _ => panic!(),
        }
        let cli = Cli::try_parse_from(["kw-probe", "continuous", "VX", "1d"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Continuous { segments: 3, .. }
        ));
        let bar = |time| Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
        };
        let tag = |name: &str| kw_core::ContractTag {
            con_id: 1,
            name: name.into(),
        };
        let mark = |time, from, to| kw_core::RollMark {
            time,
            from: tag(from),
            to: tag(to),
            offset: 0.0,
            compared_at: None,
            shift: 0.0,
        };
        let series: Vec<Bar> = (1..=10).map(bar).collect();
        // Ein Abbruch nach der Zahl der Schritte ist kein Ende der Daten.
        let line = stop_line(Stop::Exhausted, 2, 4, CONTINUOUS_ROUNDS);
        assert!(
            line.starts_with("Abbruch nach 60 Schritten: erst 2 von 4"),
            "{line}"
        );
        assert!(stop_line(Stop::End, 2, 4, 3).contains("Ende der Historie"));
        assert_eq!(
            stop_line(Stop::Reached, 4, 4, 3),
            "Ergebnis: 4 von 4 Abschnitten geladen"
        );
        // Ein leerer Frontkontrakt ist kein geladener Abschnitt, auch bei
        // `--segments 1` (Codex R2).
        assert_eq!(stop_before(true, 1, 1, 0), Some(Stop::Empty));
        assert_eq!(stop_before(false, 1, 1, 0), Some(Stop::Reached));
        assert_eq!(stop_before(false, 1, 3, 2), None);
        assert_eq!(
            stop_before(false, 1, 3, CONTINUOUS_ROUNDS),
            Some(Stop::Exhausted)
        );
        let got = sections(&series, &[mark(4, "A", "B"), mark(8, "B", "C")], "C");
        assert_eq!(
            got,
            vec![
                ("A".to_owned(), 3, Some(1)),
                ("B".to_owned(), 4, Some(4)),
                ("C".to_owned(), 3, Some(8)),
            ]
        );
    }

    fn instrument(
        con_id: i64,
        symbol: &str,
        local: &str,
        kind: kw_core::InstrumentKind,
        tick: f64,
        zone: &str,
    ) -> Instrument {
        Instrument {
            con_id,
            kind,
            symbol: symbol.into(),
            local_symbol: local.into(),
            exchange: "SMART".into(),
            primary_exchange: None,
            trading_class: symbol.into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: tick,
            time_zone: zone.into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn ohlc(time: i64, [open, high, low, close]: [f64; 4]) -> Bar {
        Bar {
            time,
            open,
            high,
            low,
            close,
            volume: 1000.0,
        }
    }

    /// Erfundene Aktie mit regulärer Handelszeit.
    fn stock_part(
        formula: &Formula,
        i: usize,
        con_id: i64,
        zone: &str,
        bars: Vec<Bar>,
    ) -> FormulaPart {
        let symbol = &formula.symbols()[i];
        let inst = instrument(
            con_id,
            &symbol.symbol,
            &symbol.symbol,
            kw_core::InstrumentKind::Stock,
            0.01,
            zone,
        );
        FormulaPart::new(symbol, inst, true, bars, 0)
    }

    /// Mitternacht eines Tages in einer IB-Zone, wie IB Tageskerzen datiert.
    fn midnight_in(zone: &str, day: Date) -> i64 {
        let zone = kw_core::tz::exchange_zone(zone).unwrap();
        zone.to_timestamp(day.to_datetime(jiff::civil::Time::midnight()))
            .unwrap()
            .as_second()
    }

    #[test]
    fn formula_parses_its_arguments() {
        let cli = Cli::try_parse_from(["kw-probe", "formula", "SPY/QQQ", "5m"]).unwrap();
        match cli.command {
            Command::Formula {
                formula,
                bar_size,
                duration,
                last,
                conn,
            } => {
                assert_eq!(formula, "SPY/QQQ");
                assert_eq!(bar_size, BarSize::M5);
                assert_eq!(duration, None);
                assert_eq!(last, 10);
                assert_eq!(conn.client_id, DEFAULT_CLIENT_ID);
                assert_eq!(conn.port, 7496);
                assert!(!conn.record);
            }
            _ => panic!(),
        }
        let cli = Cli::try_parse_from([
            "kw-probe",
            "formula",
            "(AAPL+MSFT)/2",
            "1d",
            "--duration",
            "2 D",
            "--last",
            "3",
            "--host",
            "127.0.0.1",
            "--port",
            "7496",
            "--client-id",
            "81",
        ])
        .unwrap();
        match cli.command {
            Command::Formula {
                formula,
                bar_size,
                duration,
                last,
                conn,
            } => {
                assert_eq!(formula, "(AAPL+MSFT)/2");
                assert_eq!(bar_size, BarSize::D1);
                assert_eq!(duration.as_deref(), Some("2 D"));
                assert!(duration.unwrap().parse::<IbDuration>().is_ok());
                assert_eq!(last, 3);
                assert_eq!(conn.client_id, 81);
            }
            _ => panic!(),
        }
        // Vorangestelltes Minus nur hinter `--`, sonst hielte clap es für
        // eine Option.
        let cli = Cli::try_parse_from(["kw-probe", "formula", "--", "-ES+NQ", "5m"]).unwrap();
        let Command::Formula { formula, .. } = cli.command else {
            panic!()
        };
        let symbols: Vec<String> = read_formula(&formula)
            .unwrap()
            .symbols()
            .iter()
            .map(symbol_label)
            .collect();
        assert_eq!(symbols, ["ES", "NQ"]);
        assert!(Cli::try_parse_from(["kw-probe", "formula", "-ES+NQ", "5m"]).is_err());
        assert!(Cli::try_parse_from(["kw-probe", "formula", "SPY/QQQ"]).is_err());
        assert!(Cli::try_parse_from(["kw-probe", "formula", "SPY/QQQ", "2d"]).is_err());
        assert!(
            Cli::try_parse_from(["kw-probe", "formula", "SPY/QQQ", "5m", "--last", "-1"]).is_err()
        );
    }

    #[test]
    fn formula_errors_name_the_reason() {
        assert_eq!(
            read_formula("SPY+").err().as_deref(),
            Some("Formel „SPY+“: Formel endet zu früh")
        );
        assert_eq!(
            read_formula(" SPY ").err().as_deref(),
            Some("Formel „SPY“: keine Formel: es fehlt ein Rechenzeichen")
        );
        assert_eq!(
            read_formula("(SPY/QQQ").err().as_deref(),
            Some("Formel „(SPY/QQQ“: Klammern passen nicht zusammen")
        );
        let f = read_formula("sap@ibis / spy").unwrap();
        assert_eq!(f.text(), "SAP@IBIS/SPY");
        let labels: Vec<String> = f.symbols().iter().map(symbol_label).collect();
        assert_eq!(labels, ["SAP@IBIS", "SPY"]);
    }

    #[test]
    fn formula_lines_show_common_bars_rounded_to_the_tick() {
        let f = read_formula("SPY/QQQ").unwrap();
        let m5 = 300;
        let spy = stock_part(
            &f,
            0,
            756_733,
            "US/Eastern",
            vec![
                ohlc(OPEN, [600.0, 601.0, 599.0, 600.5]),
                ohlc(OPEN + m5, [600.5, 600.7, 600.3, 600.4]),
                ohlc(OPEN + 2 * m5, [600.5, 600.9, 600.1, 600.2]),
            ],
        );
        // QQQ ohne 9:35, dafür mit 9:45: gemeinsam sind 9:30 und 9:40.
        let qqq = stock_part(
            &f,
            1,
            320_227_571,
            "US/Eastern",
            vec![
                ohlc(OPEN, [500.0, 502.0, 498.0, 501.0]),
                ohlc(OPEN + 2 * m5, [501.0, 501.5, 500.5, 500.8]),
                ohlc(OPEN + 3 * m5, [500.8, 501.0, 500.0, 500.2]),
            ],
        );
        assert_eq!(
            part_line(&spy, BarSize::M5),
            "SPY: SPY conId 756733 Zone US/Eastern Tick 0.01, reguläre Handelszeit, \
             3 Kerzen 5m, 2026-12-01 09:30 EST bis 2026-12-01 09:40 EST"
        );
        let parts = [spy, qqq];
        let out = formula_lines(&f, BarSize::M5, &parts, 10);
        assert_eq!(out.common, 2);
        // Je Wert getrennt gerechnet, Hoch und Tief danach geordnet:
        // 600/500, 601/502, 599/498, 600.5/501 → Hoch aus dem Tief der Teile.
        assert_eq!(
            out.lines,
            [
                "Formel SPY/QQQ 5m: 2 gemeinsame Kerzen in Zone US/Eastern, Tick 0.0001",
                "Letzte 2 Formelkerzen (Börsenzeit US/Eastern, auf den Tick gerundet):",
                "  2026-12-01 09:30 EST  O 1.2000  H 1.2028  L 1.1972  C 1.1986",
                "  2026-12-01 09:40 EST  O 1.1986  H 1.1990  L 1.1982  C 1.1985",
            ]
        );
        let out = formula_lines(&f, BarSize::M5, &parts, 1);
        assert_eq!(
            out.lines[1..],
            [
                "Letzte Formelkerze (Börsenzeit US/Eastern, auf den Tick gerundet):",
                "  2026-12-01 09:40 EST  O 1.1986  H 1.1990  L 1.1982  C 1.1985",
            ]
        );
        // `--last 0`: nur die Zusammenfassung.
        let out = formula_lines(&f, BarSize::M5, &parts, 0);
        assert_eq!(out.common, 2);
        assert_eq!(out.lines.len(), 1);
    }

    #[test]
    fn formula_lines_match_daily_bars_by_date_across_zones() {
        // ES (Chicago) und SPY (New York): Tageskerzen um Mitternacht der
        // eigenen Zone, verglichen über das Datum, gezeigt in Chicago.
        let f = read_formula("ES/SPY").unwrap();
        let chicago = |d| midnight_in("US/Central", d);
        let new_york = |d| midnight_in("US/Eastern", d);
        let es_inst = instrument(
            2,
            "ES",
            "ESZ6",
            kw_core::InstrumentKind::Future,
            0.25,
            "US/Central",
        );
        let use_rth = use_rth_for(&es_inst, BarSize::D1, false);
        assert!(!use_rth, "Futures in voller Handelszeit");
        let es = FormulaPart::new(
            &f.symbols()[0],
            es_inst,
            use_rth,
            vec![
                ohlc(
                    chicago(date(2026, 11, 30)),
                    [5990.0, 6010.0, 5980.0, 6000.0],
                ),
                ohlc(chicago(date(2026, 12, 1)), [6000.0, 6060.0, 5940.0, 6030.0]),
                ohlc(chicago(date(2026, 12, 2)), [6030.0, 6100.0, 6000.0, 6090.0]),
            ],
            0,
        );
        let spy = stock_part(
            &f,
            1,
            756_733,
            "US/Eastern",
            vec![
                ohlc(new_york(date(2026, 12, 1)), [600.0, 606.0, 594.0, 603.0]),
                ohlc(new_york(date(2026, 12, 2)), [603.0, 605.0, 601.0, 604.0]),
                ohlc(new_york(date(2026, 12, 3)), [604.0, 606.0, 602.0, 605.0]),
            ],
        );
        assert_eq!(
            part_line(&es, BarSize::D1),
            "ES: ESZ6 conId 2 Zone US/Central Tick 0.25, volle Handelszeit, \
             3 Kerzen 1d, 2026-11-30 bis 2026-12-02"
        );
        let out = formula_lines(&f, BarSize::D1, &[es, spy], 10);
        assert_eq!(out.common, 2);
        assert_eq!(
            out.lines,
            [
                "Formel ES/SPY 1d: 2 gemeinsame Kerzen in Zone US/Central, Tick 0.001",
                "Letzte 2 Formelkerzen (Börsenzeit US/Central, auf den Tick gerundet):",
                "  2026-12-01  O 10.000  H 10.000  L 10.000  C 10.000",
                "  2026-12-02  O 10.000  H 10.083  L 9.983  C 10.083",
            ]
        );
    }

    #[test]
    fn formula_lines_without_common_bars_or_known_zone() {
        let f = read_formula("SPY-QQQ").unwrap();
        let spy = stock_part(
            &f,
            0,
            756_733,
            "US/Eastern",
            vec![ohlc(OPEN, [600.0, 601.0, 599.0, 600.5])],
        );
        let qqq = stock_part(
            &f,
            1,
            320_227_571,
            "US/Eastern",
            vec![ohlc(OPEN + 300, [500.0, 502.0, 498.0, 501.0])],
        );
        let out = formula_lines(&f, BarSize::M5, &[spy, qqq], 10);
        assert_eq!(out.common, 0);
        assert_eq!(
            out.lines[0],
            "Formel SPY-QQQ 5m: 0 gemeinsame Kerzen in Zone US/Eastern, Tick 0.01"
        );
        assert!(out.lines[1].starts_with("keine gemeinsamen Kerzen"));
        assert_eq!(out.lines.len(), 2);
        // Gleiche Zeiten, aber ohne Wert (1/0): nicht „keine Kerze zur
        // selben Zeit“ (Codex Formeln R2).
        let undefined = read_formula("1/(SPY-QQQ)").unwrap();
        let same = |k: usize, con_id: i64| {
            stock_part(
                &undefined,
                k,
                con_id,
                "US/Eastern",
                vec![ohlc(OPEN, [600.0, 601.0, 599.0, 600.5])],
            )
        };
        let out = formula_lines(
            &undefined,
            BarSize::M5,
            &[same(0, 756_733), same(1, 320_227_571)],
            10,
        );
        assert_eq!(out.common, 0);
        assert_eq!(
            out.lines[1],
            "1 von 1 gemeinsamen Zeiten ohne Wert der Formel (etwa Division durch null)."
        );
        assert_eq!(out.lines.len(), 2);
        // Unbekannte Zone: UTC wie im Chart der App, kenntlich gemacht.
        let odd = stock_part(
            &f,
            0,
            756_733,
            "Mars/Olympus",
            vec![ohlc(OPEN, [600.0, 601.0, 599.0, 600.5])],
        );
        assert_eq!(
            part_line(&odd, BarSize::M5),
            "SPY: SPY conId 756733 Zone Mars/Olympus unbekannt, UTC Tick 0.01, \
             reguläre Handelszeit, 1 Kerze 5m, 2026-12-01 14:30 UTC bis 2026-12-01 14:30 UTC"
        );
        let qqq = stock_part(
            &f,
            1,
            320_227_571,
            "US/Eastern",
            vec![ohlc(OPEN, [500.0, 502.0, 498.0, 501.0])],
        );
        let out = formula_lines(&f, BarSize::M5, &[odd, qqq], 10);
        assert_eq!(
            out.lines,
            [
                // 600−500, 601−502, 599−498, 600,5−501: Hoch aus dem Tief
                // von SPY; Tick aus der Größe um 100.
                "Formel SPY-QQQ 5m: 1 gemeinsame Kerze in Zone UTC, Tick 0.001",
                "Letzte Formelkerze (Börsenzeit UTC, auf den Tick gerundet):",
                "  2026-12-01 14:30 UTC  O 100.000  H 101.000  L 99.000  C 99.500",
            ]
        );
    }

    #[test]
    fn search_and_resolve_by_con_id_parse() {
        let cli = Cli::try_parse_from(["kw-probe", "search", "interactive", "brokers"]).unwrap();
        match cli.command {
            Command::Search { text, conn } => {
                assert_eq!(text.join(" "), "interactive brokers");
                assert!(!conn.record);
            }
            _ => panic!(),
        }
        assert!(Cli::try_parse_from(["kw-probe", "search"]).is_err());
        let cli = Cli::try_parse_from(["kw-probe", "resolve", "#495512563", "SPY"]).unwrap();
        match cli.command {
            Command::Resolve { symbols, .. } => {
                assert_eq!(
                    InstrumentSpec::parse(&symbols[0], None),
                    InstrumentSpec::Contract(495_512_563)
                );
            }
            _ => panic!(),
        }
        let line = match_line(&SymbolMatch {
            con_id: 42,
            symbol: "XYZ".into(),
            sec_type: "STK".into(),
            primary_exchange: "NASDAQ".into(),
            currency: "USD".into(),
            description: "XYZ INC".into(),
            derivative_sec_types: vec!["OPT".into()],
        });
        assert_eq!(
            line,
            "STK XYZ NASDAQ USD conId 42 XYZ INC [OPT] → kw-probe resolve '#42'"
        );
    }

    #[test]
    fn option_quote_parses_and_prints_one_line() {
        let cli = Cli::try_parse_from(["kw-probe", "option-quote", "#123"]).unwrap();
        match cli.command {
            Command::OptionQuote {
                contract,
                secs,
                conn,
            } => {
                assert_eq!(
                    InstrumentSpec::parse(&contract, None),
                    InstrumentSpec::Contract(123)
                );
                assert_eq!(secs, 10);
                assert!(!conn.record);
            }
            _ => panic!(),
        }
        let cli = Cli::try_parse_from(["kw-probe", "option-quote", "#123", "--secs", "3"]).unwrap();
        assert!(matches!(cli.command, Command::OptionQuote { secs: 3, .. }));
        assert!(Cli::try_parse_from(["kw-probe", "option-quote"]).is_err());
        let q = OptionQuote {
            con_id: 123,
            implied_vol: Some(0.1834),
            delta: Some(-0.2154),
            gamma: Some(0.01234),
            theta: Some(-0.4567),
            model_price: Some(2.345),
            underlying_price: Some(101.5),
            bid: Some(2.3),
            ask: None,
            last: None,
            delayed: true,
            stale: false,
            status: QuoteStatus::Live,
        };
        assert_eq!(
            option_quote_line(&q),
            "IV 18.3% Delta -0.215 Gamma 0.0123 Theta -0.457 Modell 2.35 Basis 101.50 \
             Bid 2.30 Ask – Last – live verzögert"
        );
        let waiting = OptionQuote {
            implied_vol: None,
            status: QuoteStatus::Failed("kein Abo"),
            delayed: false,
            stale: true,
            ..q
        };
        assert!(option_quote_line(&waiting).starts_with("IV – Delta"));
        assert!(option_quote_line(&waiting).ends_with("gescheitert: kein Abo veraltet"));
    }

    #[test]
    fn option_quote_fails_without_values_and_names_the_volatility_basis() {
        use ibapi::contracts::OptionComputation;
        use ibapi::contracts::tick_types::TickType;
        // Exit-Code: nur mit Werten erfolgreich.
        assert_eq!(option_quote_outcome(false, &QuoteStatus::Live), Ok(()));
        assert!(option_quote_outcome(true, &QuoteStatus::Live).is_err());
        assert_eq!(
            option_quote_outcome(false, &QuoteStatus::Failed("kein Abo")),
            Err("Endstand: kein Abo".into())
        );
        assert!(option_quote_outcome(false, &QuoteStatus::Waiting).is_err());
        assert!(option_quote_outcome(false, &QuoteStatus::Offline).is_err());
        assert!(option_quote_outcome(false, &QuoteStatus::Saved).is_err());
        // 10089 ohne je einen Wert: Endstand „kein Abo“.
        let mut w = OptionWatch::default();
        w.state.notice(10089);
        assert!(option_quote_outcome(false, &w.quote(7, true).status).is_err());
        // Konvention der IV: gemeldet beim ersten Mal und bei Wechsel.
        let computation = |basis: Option<i32>, iv: Option<f64>| {
            TickTypes::OptionComputation(OptionComputation {
                tick_type: TickType::ModelOption,
                tick_attribute: basis,
                implied_volatility: iv,
                delta: Some(0.3),
                ..Default::default()
            })
        };
        assert_eq!(
            w.tick(&computation(Some(RETURN_BASED), Some(0.2))),
            Some("IV-Konvention (ModelOption): renditebasiert".into())
        );
        assert_eq!(w.tick(&computation(Some(RETURN_BASED), Some(0.21))), None);
        assert_eq!(w.tick(&computation(Some(1), None)), None, "ohne IV");
        assert_eq!(
            w.tick(&computation(Some(1), Some(4.5))),
            Some("IV-Konvention (ModelOption): preisbasiert, IV nicht gezeigt".into())
        );
        assert_eq!(
            vol_basis_text(None),
            "ohne Angabe, renditebasiert angenommen"
        );
        // Mit Werten erfolgreich, auch nach dem Hinweis.
        assert_eq!(
            option_quote_outcome(false, &w.quote(7, true).status),
            Ok(())
        );
    }

    #[test]
    fn option_quote_reads_the_connection_like_the_thread() {
        use ibapi::contracts::tick_types::TickType;
        use ibapi::market_data::realtime::{TickAttribute, TickPrice, TickTypes};
        let bid = TickTypes::Price(TickPrice {
            tick_type: TickType::Bid,
            price: 2.0,
            attributes: TickAttribute::default(),
        });
        let line = |w: &OptionWatch, connected: bool| option_quote_line(&w.quote(7, connected));
        let farm = |code: i32, kind: &str, state: &str, name: &str| {
            FeedNotice::new(
                code,
                &format!("{kind} data farm connection is {state}:{name}"),
            )
        };
        let mut w = OptionWatch::default();
        // Schon beim Verbinden gestörte Kursfarm (Meldungen des Aufbaus).
        assert!(!w.notices(&[
            farm(2103, "Market", "broken", "usfarm"),
            farm(2106, "HMDS", "OK", "ushmds"),
        ]));
        w.state.apply(&bid);
        assert!(line(&w, true).ends_with("Last – live veraltet"));
        w.notices(&[farm(2104, "Market", "OK", "usfarm")]);
        assert!(line(&w, true).ends_with("Last – live"));
        // Eine gestörte Historienfarm betrifft die Kurse nicht.
        w.notices(&[farm(2105, "HMDS", "broken", "ushmds")]);
        assert!(line(&w, true).ends_with("Last – live"));
        // Nach dem ersten Preis: 1100 bis 1102 veraltet, ohne Verbindung auch.
        w.notices(&[FeedNotice::new(
            1100,
            "Connectivity between IB and Trader Workstation has been lost.",
        )]);
        assert!(line(&w, true).ends_with("live veraltet"));
        assert!(!w.notices(&[FeedNotice::new(1102, "restored - data maintained")]));
        assert!(line(&w, true).ends_with("Last – live"));
        assert!(line(&w, false).ends_with("live veraltet"));
        // 1101: neues Abo, die Werte beginnen neu.
        assert!(w.notices(&[
            FeedNotice::new(1100, ""),
            FeedNotice::new(1101, "restored - data lost"),
        ]));
        let q = w.quote(7, true);
        assert_eq!(
            (q.bid, &q.status, q.stale),
            (None, &QuoteStatus::Waiting, false)
        );
    }
}
