//! Beweis 10: die Reihe eines Live-Laufs aus dem Mitschnitt nachbauen und
//! mit der Reihe des Charts vergleichen (`kw-probe replay`).
//!
//! `kerzen-watch SYMBOL BARSIZE --record` schneidet jede Sitzung in einem
//! eigenen Ordner `recordings/<lauf>/<JJJJ-MM-TT-HH-MM>-<n>/` mit und legt
//! beim Schließen die Reihe des Charts als `chart.json` daneben. Die
//! Dateinummern zählen über alle Sitzungen eines Prozesses hoch (`ibapi`
//! `transport/recorder.rs:20–21`) und geben so die Reihenfolge.
//!
//! Gelesen werden nur die Antworten der Historie, alle als Protobuf:
//! `HistoricalData` (17 + 200), `HistoricalDataUpdate` (90 + 200) und
//! `HistoricalDataEnd` (108 + 200). Dekodiert wird ohne `ibapi`, mit
//! eigenen `prost`-Nachrichten nach `ibapi` `proto/protobuf.rs:984–1295`,
//! und mit denselben Fehlern wie `ibapi`
//! (`market_data/historical/common/decoders.rs:71–131, 192–238`): Fehlt
//! das Datum einer Kerze oder ist es kaputt, ist Volumen oder WAP keine
//! Zahl, fehlt die Kerze eines Updates oder ist der Zeitraum von `End`
//! nicht lesbar ([`crate::ibtime`]), scheitert die ganze Nachricht
//! ([`Message::Broken`]). Im Worker endet das Abo dann mit einem Fehler und
//! die Sitzung neu; der Nachbau übergeht deshalb alles Weitere dieser
//! Sitzung (Codex S5 R1). Eine Nachricht ohne lesbare Abfrage-Kennung
//! leitet `ibapi` gar nicht an das Abo (`messages.rs:1092`,
//! `transport/routing.rs:107`); der Nachbau übergeht sie
//! ([`Message::Unrouted`], Codex S5 R2).
//!
//! Zusammengeführt wird nach denselben Regeln wie im Fenster: Prüfregeln je
//! Kerze aus `kw-core`, der Snapshot einer Sitzung bis `End` als Reihe
//! geprüft (sonst verworfen, wie im Worker), dann [`LiveSeries`] mit dem
//! Zeitraum aus `End`. Teilsnapshots und Updates gehören zu ihrer Sitzung
//! und zur Abfrage, die in dieser Sitzung zuerst antwortete.
//!
//! Stimmt die Reihe des Charts nicht mit dem Endstand überein, aber mit dem
//! Stand nach einer früheren Nachricht, waren die übrigen Nachrichten beim
//! Schließen vielleicht noch unterwegs. Das gilt nur für höchstens
//! [`MAX_TAIL`] ändernde Updates der letzten Sitzung, die höchstens
//! [`IN_FLIGHT_SECS`] vor dem Schließen ankamen (Zeit der Datei im
//! Mitschnitt); sonst blieb der Chart stehen ([`Outcome::Stalled`]). Lässt
//! sich die Ankunft nicht belegen, bleibt es offen ([`Outcome::Undecided`],
//! Codex S5 R2).
//!
//! Grenze: Der Worker verwirft ein schon empfangenes Update, wenn eine
//! Meldung im selben Durchgang einen Neustart auslöst. Solche Meldungen
//! liest der Nachbau nicht; der nächste Snapshot überschreibt die Kerze
//! wieder. Endet ein Lauf vor diesem Snapshot, zeigt der Vergleich die
//! Kerze als Abweichung.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use jiff::civil::DateTime;
use kw_core::{Bar, BarSize, LiveSeries, Series, Span};
use prost::Message as _;

use crate::ibtime::end_timestamp;
use crate::recording::message_id;

// Klassische Kennungen; im Mitschnitt mit Protobuf-Aufschlag
// (`recording::PROTOBUF_OFFSET`), den `message_id` abzieht.
const HISTORICAL_DATA: i32 = 17;
const HISTORICAL_DATA_UPDATE: i32 = 90;
const HISTORICAL_DATA_END: i32 = 108;

/// Grenzen von `time::OffsetDateTime` (Jahre −9999 bis 9999), an denen
/// `ibapi` das Datum einer Kerze prüft.
const MIN_UNIX: i64 = -377_705_116_800;
const MAX_UNIX: i64 = 253_402_300_799;

/// Höchstens so viele Updates können beim Schließen noch unterwegs sein:
/// Der Worker liest höchstens 250 ms am Stück, die TWS schickt etwa alle
/// 5 s ein Update.
pub const MAX_TAIL: usize = 2;

/// So lange vor dem Schließen darf ein Update angekommen sein, das der
/// Chart nicht mehr zeigt: Lesescheibe 250 ms, Lebenszeichen bis 5 s, und
/// die Schließzeit in `chart.json` ist auf die Sekunde abgerundet.
pub const IN_FLIGHT_SECS: f64 = 6.0;

/// Spätere Dateizeiten als Schließen plus diese Spanne stammen nicht aus
/// dem Lauf (etwa kopierte Mitschnitte); dann gilt keine Dateizeit.
const PLAUSIBLE_AFTER_CLOSE_SECS: f64 = 60.0;

/// Nur Feld 1 (Abfrage-Kennung), wie `ibapi` `ProtoIdEnvelope`
/// (`messages.rs:893`); andere Felder werden übersprungen.
#[derive(Clone, Copy, PartialEq, prost::Message)]
struct ProtoIdEnvelope {
    #[prost(int32, optional, tag = "1")]
    id: Option<i32>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProtoBar {
    #[prost(string, optional, tag = "1")]
    date: Option<String>,
    #[prost(double, optional, tag = "2")]
    open: Option<f64>,
    #[prost(double, optional, tag = "3")]
    high: Option<f64>,
    #[prost(double, optional, tag = "4")]
    low: Option<f64>,
    #[prost(double, optional, tag = "5")]
    close: Option<f64>,
    #[prost(string, optional, tag = "6")]
    volume: Option<String>,
    #[prost(string, optional, tag = "7")]
    wap: Option<String>,
    #[prost(int32, optional, tag = "8")]
    bar_count: Option<i32>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProtoData {
    #[prost(int32, optional, tag = "1")]
    req_id: Option<i32>,
    #[prost(message, repeated, tag = "2")]
    bars: Vec<ProtoBar>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProtoUpdate {
    #[prost(int32, optional, tag = "1")]
    req_id: Option<i32>,
    #[prost(message, optional, tag = "2")]
    bar: Option<ProtoBar>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProtoEnd {
    #[prost(int32, optional, tag = "1")]
    req_id: Option<i32>,
    #[prost(string, optional, tag = "2")]
    start: Option<String>,
    #[prost(string, optional, tag = "3")]
    end: Option<String>,
}

/// Dezimalfeld wie `ibapi` `parse_decimal_or_zero`: fehlt oder leer ist
/// in Ordnung, sonst muss es eine Zahl sein.
fn decimal(text: Option<&str>, what: &str) -> Result<(), String> {
    match text.filter(|t| !t.is_empty()) {
        None => Ok(()),
        Some(t) => t
            .parse::<f64>()
            .map(|_| ())
            .map_err(|e| format!("{what} {t:?}: {e}")),
    }
}

/// `JJJJMMTT` und `HH:MM:SS` als Ortszeit; streng wie die Formate in `ibapi`.
fn civil(date: &str, time: &str) -> Result<DateTime, String> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let t = time.as_bytes();
    if date.len() != 8
        || !digits(date)
        || t.len() != 8
        || t[2] != b':'
        || t[5] != b':'
        || !digits(&time[..2])
        || !digits(&time[3..5])
        || !digits(&time[6..])
    {
        return Err(format!("Zeit {date:?} {time:?} unlesbar"));
    }
    let n = |s: &str| s.parse::<i8>().unwrap_or(-1);
    DateTime::new(
        date[..4].parse().unwrap_or(-1),
        n(&date[4..6]),
        n(&date[6..]),
        n(&time[..2]),
        n(&time[3..5]),
        n(&time[6..]),
        0,
    )
    .map_err(|e| format!("Zeit {date:?} {time:?}: {e}"))
}

/// Kerze wie `ibapi` `decode_historical_data_bar`; ein Fehler beendet dort
/// das Abo. `Ok(None)`: gelesen, aber nur ein Datum (Tageskerze) oder eine
/// Prüfregel verletzt; `map_bars` weist sie ab (fehlende Preise sind 0).
fn bar_of(p: &ProtoBar) -> Result<Option<Bar>, String> {
    let date = p.date.as_deref().ok_or("Kerze ohne Datum")?.trim();
    let day = date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit());
    let time = if day {
        civil(date, "00:00:00")?;
        None
    } else {
        let t: i64 = date.parse().map_err(|e| format!("Datum {date:?}: {e}"))?;
        if !(MIN_UNIX..=MAX_UNIX).contains(&t) {
            return Err(format!("Datum {date:?} außerhalb des Bereichs"));
        }
        Some(t)
    };
    decimal(p.volume.as_deref(), "Volumen")?;
    decimal(p.wap.as_deref(), "WAP")?;
    let Some(time) = time else { return Ok(None) };
    let bar = Bar {
        time,
        open: p.open.unwrap_or_default(),
        high: p.high.unwrap_or_default(),
        low: p.low.unwrap_or_default(),
        close: p.close.unwrap_or_default(),
    };
    Ok(bar.validate().is_ok().then_some(bar))
}

/// Eine Antwort der Historie; Kerzen, die eine Prüfregel verletzen, sind `None`.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Data {
        req_id: i32,
        bars: Vec<Option<Bar>>,
    },
    Update {
        req_id: i32,
        bar: Option<Bar>,
    },
    End {
        req_id: i32,
        span: Span,
    },
    /// Antwort, an der `ibapi` scheitert: Das Abo endet mit einem Fehler.
    Broken {
        req_id: i32,
        why: String,
    },
    /// Antwort ohne lesbare Abfrage-Kennung: `ibapi` leitet sie nicht an
    /// das Abo, der Worker sieht sie nie.
    Unrouted {
        why: String,
    },
}

impl Message {
    /// Aus einer Antwortdatei; `None` für andere Nachrichten.
    pub fn decode(bytes: &[u8]) -> Option<Message> {
        let Some((id, true)) = message_id(bytes) else {
            return None;
        };
        if ![HISTORICAL_DATA, HISTORICAL_DATA_UPDATE, HISTORICAL_DATA_END].contains(&id) {
            return None;
        }
        let body = &bytes[4..];
        // Erst die Kennung wie `ibapi`; ohne sie erreicht die Nachricht das
        // Abo nicht.
        let req_id = match ProtoIdEnvelope::decode(body) {
            Ok(ProtoIdEnvelope { id: Some(req_id) }) => req_id,
            Ok(_) => {
                return Some(Message::Unrouted {
                    why: format!("Nachricht {id} ohne Abfrage-Kennung"),
                });
            }
            Err(e) => {
                return Some(Message::Unrouted {
                    why: format!("Nachricht {id}: {e}"),
                });
            }
        };
        let broken = |why: String| Message::Broken {
            req_id,
            why: format!("Nachricht {id}: {why}"),
        };
        Some(match id {
            HISTORICAL_DATA => match ProtoData::decode(body) {
                Err(e) => broken(e.to_string()),
                Ok(m) => match m.bars.iter().map(bar_of).collect::<Result<Vec<_>, _>>() {
                    Ok(bars) => Message::Data { req_id, bars },
                    Err(e) => broken(e),
                },
            },
            HISTORICAL_DATA_UPDATE => match ProtoUpdate::decode(body) {
                Err(e) => broken(e.to_string()),
                Ok(m) => match m.bar.as_ref().map(bar_of) {
                    None => broken("Update ohne Kerze".into()),
                    Some(Err(e)) => broken(e),
                    Some(Ok(bar)) => Message::Update { req_id, bar },
                },
            },
            _ => match ProtoEnd::decode(body) {
                Err(e) => broken(e.to_string()),
                Ok(m) => {
                    let from = end_timestamp(m.start.as_deref().unwrap_or(""));
                    let to = end_timestamp(m.end.as_deref().unwrap_or(""));
                    match (from, to) {
                        (Ok(from), Ok(to)) => Message::End {
                            req_id,
                            span: Span { from, to },
                        },
                        (Err(e), _) | (_, Err(e)) => broken(e),
                    }
                }
            },
        })
    }

    fn req_id(&self) -> Option<i32> {
        match self {
            Message::Data { req_id, .. }
            | Message::Update { req_id, .. }
            | Message::End { req_id, .. }
            | Message::Broken { req_id, .. } => Some(*req_id),
            Message::Unrouted { .. } => None,
        }
    }
}

/// Eine Antwort samt Herkunft.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// Laufende Nummer aus dem Dateinamen.
    pub seq: u64,
    /// Sitzung, ab 1, in der Reihenfolge der Ordner.
    pub session: u64,
    /// Ankunft: Änderungszeit der Datei in Unix-Sekunden; `ibapi` schreibt
    /// sie beim Empfang (`connection/sync.rs:240`).
    pub at: Option<f64>,
    pub message: Message,
}

/// Liest alle Antworten der Historie eines Laufs, nach Nummer sortiert.
/// Jeder Unterordner ist eine Sitzung; ihre Reihenfolge ergibt sich aus der
/// kleinsten Nummer darin.
pub fn read_run(dir: &Path) -> Result<Vec<Recorded>, String> {
    let read = |d: &Path| std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()));
    let mut sessions: Vec<(u64, Vec<(u64, PathBuf)>)> = Vec::new();
    for entry in read(dir)? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        for f in read(&path)? {
            let file = f.map_err(|e| e.to_string())?.path();
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if let Some(seq) = name
                .strip_suffix("-response.msg")
                .or_else(|| name.strip_suffix("-request.msg"))
                .and_then(|n| n.parse::<u64>().ok())
            {
                files.push((seq, file));
            }
        }
        if let Some(first) = files.iter().map(|(s, _)| *s).min() {
            sessions.push((first, files));
        }
    }
    sessions.sort_by_key(|(first, _)| *first);
    let mut out = Vec::new();
    for (k, (_, files)) in sessions.into_iter().enumerate() {
        for (seq, file) in files {
            if !file.to_string_lossy().ends_with("-response.msg") {
                continue;
            }
            let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            if let Some(message) = Message::decode(&bytes) {
                let at = std::fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64());
                out.push(Recorded {
                    seq,
                    session: k as u64 + 1,
                    at,
                    message,
                });
            }
        }
    }
    out.sort_by_key(|r| r.seq);
    Ok(out)
}

/// Zählung eines Nachbaus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub sessions: u64,
    pub snapshots: u64,
    /// Snapshots, die als Reihe ungültig waren und verworfen wurden.
    pub bad_snapshots: u64,
    pub updates: u64,
    /// Kerzen, die eine Prüfregel verletzten (in übernommenen Snapshots
    /// und in Updates).
    pub rejected: u64,
    /// Nachrichten, an denen `ibapi` scheitert ([`Message::Broken`]).
    pub broken: u64,
    /// Nachrichten, die `ibapi` keinem Abo zuordnet ([`Message::Unrouted`]).
    pub unrouted: u64,
    /// Nachrichten nach dem Ende ihrer Sitzung (Fehler oder ungültiger
    /// Snapshot) oder zu einer anderen Abfrage.
    pub skipped: u64,
}

/// Herkunft einer Kerze: Nachricht (Nummer) und Sitzung, die sie gesetzt hat.
pub type Sources = HashMap<i64, (u64, u64)>;

/// Ergebnis eines Nachbaus.
#[derive(Debug, Clone)]
pub struct Replay {
    pub series: LiveSeries,
    pub counts: Counts,
    /// Je Kerze der Reihe die Nachricht, die sie zuletzt gesetzt hat; bei
    /// Snapshots die Datennachricht, nicht `End` (Codex S5 R2).
    pub source: Sources,
}

/// Baut die Reihe nach. `each` sieht den Stand nach jedem übernommenen
/// Snapshot und Update (Index in `messages`), samt Herkunft der Kerzen und
/// ob sich die Reihe geändert hat. Auch unveränderte Stände zählen: Ein
/// leerer Snapshot oder ein gleiches Update ist ein Stand, den der Chart
/// zeigen kann (Gemini S5 R2).
pub fn replay(
    bar_size: BarSize,
    messages: &[Recorded],
    mut each: impl FnMut(usize, &LiveSeries, &Sources, bool),
) -> Replay {
    let mut series = LiveSeries::new(bar_size);
    let mut counts = Counts::default();
    // Je Sitzung: Abfrage, gesammelte Kerzen samt Nachricht und die
    // abgewiesenen.
    let mut stream: HashMap<u64, i32> = HashMap::new();
    let mut pending: HashMap<u64, (Vec<(Bar, u64)>, u64)> = HashMap::new();
    let mut ended: HashSet<u64> = HashSet::new();
    let mut source = Sources::new();
    for (i, r) in messages.iter().enumerate() {
        let s = r.session;
        counts.sessions = counts.sessions.max(s);
        if matches!(r.message, Message::Unrouted { .. }) {
            counts.unrouted += 1;
            continue;
        }
        let foreign = r
            .message
            .req_id()
            .is_some_and(|id| *stream.entry(s).or_insert(id) != id);
        if ended.contains(&s) || foreign {
            counts.skipped += 1;
            continue;
        }
        // `None`: kein neuer Stand (Teilsnapshot, Fehler, abgewiesen).
        let changed = match &r.message {
            Message::Data { bars, .. } => {
                let (kept, rejected) = pending.entry(s).or_default();
                for b in bars {
                    match b {
                        Some(b) => kept.push((*b, r.seq)),
                        None => *rejected += 1,
                    }
                }
                None
            }
            Message::End { span, .. } => {
                let (bars, rejected) = pending.remove(&s).unwrap_or_default();
                let from: HashMap<i64, u64> = bars.iter().map(|(b, seq)| (b.time, *seq)).collect();
                let accepted = Series::new(bar_size, bars.into_iter().map(|(b, _)| b).collect())
                    .ok()
                    .and_then(|snap| {
                        let bars = snap.bars().to_vec();
                        series
                            .snapshot(s, *span, bars.clone())
                            .ok()
                            .map(|c| (c, bars))
                    });
                match accepted {
                    Some((changed, bars)) => {
                        // Wie im Fenster: Snapshot und Abgewiesene zählen
                        // nur, wenn die Reihe den Snapshot übernimmt.
                        counts.snapshots += 1;
                        counts.rejected += rejected;
                        let kept = series.bars();
                        source.retain(|t, _| kept.binary_search_by_key(t, |b| b.time).is_ok());
                        for b in &bars {
                            source.insert(b.time, (from[&b.time], s));
                        }
                        Some(changed)
                    }
                    None => {
                        // Als Reihe ungültig oder Zeitraum verkehrt: Der
                        // Worker beginnt neu (Codex S5 R2).
                        counts.bad_snapshots += 1;
                        ended.insert(s);
                        None
                    }
                }
            }
            Message::Update { bar, .. } => {
                counts.updates += 1;
                match bar {
                    Some(b) => match series.update(s, *b) {
                        Ok(changed) => {
                            if changed {
                                source.insert(b.time, (r.seq, s));
                            }
                            Some(changed)
                        }
                        Err(_) => None,
                    },
                    None => {
                        // Wie im Fenster nur für die Sitzung des Snapshots
                        // (Gemini S5 R2).
                        if s == series.session() {
                            counts.rejected += 1;
                        }
                        None
                    }
                }
            }
            Message::Broken { .. } => {
                counts.broken += 1;
                ended.insert(s);
                pending.remove(&s);
                None
            }
            Message::Unrouted { .. } => None,
        };
        if let Some(changed) = changed {
            each(i, &series, &source, changed);
        }
    }
    Replay {
        series,
        counts,
        source,
    }
}

/// Unterschied an einer Zeit: Kerze links und rechts, eine davon kann fehlen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deviation {
    pub time: i64,
    pub left: Option<Bar>,
    pub right: Option<Bar>,
}

/// Jede Zeit, an der sich zwei Reihen unterscheiden, aufsteigend.
pub fn deviations(left: &[Bar], right: &[Bar]) -> Vec<Deviation> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < left.len() || j < right.len() {
        let (l, r) = (left.get(i), right.get(j));
        match (l, r) {
            (Some(a), Some(b)) if a.time == b.time => {
                if a != b {
                    out.push(Deviation {
                        time: a.time,
                        left: Some(*a),
                        right: Some(*b),
                    });
                }
                i += 1;
                j += 1;
            }
            (Some(a), b) if b.is_none_or(|b| a.time < b.time) => {
                out.push(Deviation {
                    time: a.time,
                    left: Some(*a),
                    right: None,
                });
                i += 1;
            }
            (_, Some(b)) => {
                out.push(Deviation {
                    time: b.time,
                    left: None,
                    right: Some(*b),
                });
                j += 1;
            }
            (_, None) => break,
        }
    }
    out
}

/// Ergebnis des Vergleichs von Chart und Mitschnitt.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Chart gleich dem Endstand des Nachbaus.
    Exact,
    /// Chart gleich dem Stand nach Nachricht `after` (Index); danach
    /// änderten nur noch höchstens [`MAX_TAIL`] Updates der letzten Sitzung
    /// die Reihe, und sie kamen kurz vor dem Schließen an.
    Prefix { after: usize, tail: Vec<Recorded> },
    /// Chart gleich einem früheren Stand, aber danach kam mehr oder früher,
    /// als beim Schließen unterwegs sein kann: Der Chart blieb stehen.
    Stalled { after: usize, tail: Vec<Recorded> },
    /// Wie `Prefix`, aber die Ankunftszeiten fehlen oder stammen nicht aus
    /// dem Lauf: offen.
    Undecided { after: usize, tail: Vec<Recorded> },
    /// Keine Übereinstimmung; jede Abweichung gegen den Endstand.
    Differs(Vec<Deviation>),
}

/// Konnte `tail` beim Schließen zur Zeit `closed_at` (Unix-Sekunden,
/// abgerundet) unterwegs sein? `None`: nicht zu entscheiden.
fn in_flight(tail: &[Recorded], last_session: u64, closed_at: Option<f64>) -> Option<bool> {
    let shape = tail.len() <= MAX_TAIL
        && tail
            .iter()
            .all(|r| r.session == last_session && matches!(r.message, Message::Update { .. }));
    if !shape {
        return Some(false);
    }
    let closed = closed_at?;
    let times = tail.iter().map(|r| r.at).collect::<Option<Vec<f64>>>()?;
    Some(times.iter().all(|&t| t >= closed - IN_FLIGHT_SECS))
}

/// Dateizeiten, die zum Lauf passen: alle vorhanden, die erste vor dem
/// Schließen, keine lange danach.
fn plausible_times(messages: &[Recorded], closed_at: i64) -> Option<f64> {
    let closed = closed_at as f64;
    let times = messages
        .iter()
        .map(|r| r.at)
        .collect::<Option<Vec<f64>>>()?;
    let first = times.iter().copied().fold(f64::INFINITY, f64::min);
    let last = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (first <= closed + 1.0 && last <= closed + PLAUSIBLE_AFTER_CLOSE_SECS).then_some(closed)
}

/// Vergleicht die Reihe des Charts mit dem Nachbau aus `messages`;
/// `closed_at` ist die Schließzeit aus `chart.json`. Bei einem früheren
/// Stand trägt das Ergebnis die Herkunft der Kerzen in diesem Stand.
pub fn compare(
    bar_size: BarSize,
    chart: &[Bar],
    messages: &[Recorded],
    closed_at: i64,
) -> (Outcome, Replay) {
    let mut last_equal: Option<(usize, Sources)> = None;
    let mut changes = Vec::new();
    let mut replay = replay(bar_size, messages, |i, s, source, changed| {
        if changed {
            changes.push(i);
        }
        if s.bars() == chart {
            last_equal = Some((i, source.clone()));
        }
    });
    let last_session = messages.iter().map(|r| r.session).max().unwrap_or(0);
    let verdict = if replay.series.bars() == chart {
        Outcome::Exact
    } else if let Some((after, source)) = last_equal {
        // Nur Nachrichten, die die Reihe danach noch änderten (Codex S5 R2:
        // gleiche Updates verlängern den Rest nicht).
        let tail: Vec<Recorded> = changes
            .iter()
            .filter(|&&i| i > after)
            .map(|&i| messages[i].clone())
            .collect();
        replay.source = source;
        match in_flight(&tail, last_session, plausible_times(messages, closed_at)) {
            Some(true) => Outcome::Prefix { after, tail },
            Some(false) => Outcome::Stalled { after, tail },
            None => Outcome::Undecided { after, tail },
        }
    } else {
        Outcome::Differs(deviations(chart, replay.series.bars()))
    };
    (verdict, replay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::PROTOBUF_OFFSET;

    fn pbar(time: i64, close: f64) -> ProtoBar {
        ProtoBar {
            date: Some(time.to_string()),
            open: Some(10.0),
            high: Some(11.0),
            low: Some(9.0),
            close: Some(close),
            volume: Some("100".into()),
            wap: Some("10.1".into()),
            bar_count: Some(3),
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        bar_of(&pbar(time, close)).unwrap().unwrap()
    }

    /// Protobuf-Nachricht wie im Mitschnitt: Kennung plus Aufschlag, dann Inhalt.
    fn frame(id: i32, body: Vec<u8>) -> Vec<u8> {
        let mut out = (id + PROTOBUF_OFFSET).to_be_bytes().to_vec();
        out.extend(body);
        out
    }

    fn rec(seq: u64, session: u64, message: Message) -> Recorded {
        Recorded {
            seq,
            session,
            at: None,
            message,
        }
    }

    /// Wie [`rec`], angekommen bei Unix-Sekunde `at`.
    fn rec_at(seq: u64, session: u64, at: f64, message: Message) -> Recorded {
        Recorded {
            at: Some(at),
            ..rec(seq, session, message)
        }
    }

    fn data(bars: &[(i64, f64)]) -> Message {
        Message::Data {
            req_id: 7,
            bars: bars.iter().map(|&(t, c)| Some(bar(t, c))).collect(),
        }
    }

    fn update(t: i64, c: f64) -> Message {
        Message::Update {
            req_id: 7,
            bar: Some(bar(t, c)),
        }
    }

    /// Ende eines Snapshots, dessen Zeitraum genau seine Kerzen deckt.
    fn end(from: i64, to: i64) -> Message {
        Message::End {
            req_id: 7,
            span: Span { from, to },
        }
    }

    fn decode_data(bars: Vec<ProtoBar>) -> Message {
        let body = ProtoData {
            req_id: Some(7),
            bars,
        }
        .encode_to_vec();
        Message::decode(&frame(HISTORICAL_DATA, body)).unwrap()
    }

    #[test]
    fn frames_decode_like_ibapi() {
        // Tageskerze und fehlender Preis: gelesen, aber abgewiesen.
        assert_eq!(
            decode_data(vec![
                pbar(300, 10.5),
                ProtoBar {
                    date: Some("20261201".into()),
                    ..pbar(0, 10.0)
                },
                ProtoBar {
                    open: None,
                    volume: None,
                    wap: Some(String::new()),
                    ..pbar(600, 10.0)
                },
            ]),
            Message::Data {
                req_id: 7,
                bars: vec![Some(bar(300, 10.5)), None, None],
            }
        );
        let body = ProtoUpdate {
            req_id: Some(7),
            bar: Some(pbar(600, 10.25)),
        }
        .encode_to_vec();
        assert_eq!(
            Message::decode(&frame(HISTORICAL_DATA_UPDATE, body)),
            Some(update(600, 10.25))
        );
        let body = ProtoEnd {
            req_id: Some(7),
            start: Some("20261130 14:30:00 US/Eastern".into()),
            end: Some("20261201-15:00:05".into()),
        }
        .encode_to_vec();
        assert_eq!(
            Message::decode(&frame(HISTORICAL_DATA_END, body)),
            Some(Message::End {
                req_id: 7,
                // 14:30 New York = 19:30 UTC.
                span: Span {
                    from: 1_796_067_000,
                    to: 1_796_137_205,
                },
            })
        );
        // Mitschnitte zeigen „US/Central“; dieselbe Zeit.
        let body = ProtoEnd {
            req_id: Some(7),
            start: Some("20261130 13:30:00 US/Central".into()),
            end: Some("20261201-15:00:05".into()),
        }
        .encode_to_vec();
        assert!(matches!(
            Message::decode(&frame(HISTORICAL_DATA_END, body)),
            Some(Message::End {
                span: Span {
                    from: 1_796_067_000,
                    ..
                },
                ..
            })
        ));
        // Andere Nachrichten und Text werden übergangen.
        assert_eq!(Message::decode(&frame(4, vec![1, 2])), None);
        assert_eq!(Message::decode(b"4|2|x"), None);
    }

    #[test]
    fn a_frame_that_ibapi_rejects_is_broken() {
        // Codex S5 R1: Eine kaputte Kerze lässt die ganze Nachricht scheitern.
        let broken = |m: Message| matches!(m, Message::Broken { req_id: 7, .. });
        for bad in [
            ProtoBar {
                date: Some("x".into()),
                ..pbar(0, 10.0)
            },
            ProtoBar {
                date: None,
                ..pbar(0, 10.0)
            },
            ProtoBar {
                date: Some("20261399".into()),
                ..pbar(0, 10.0)
            },
            ProtoBar {
                date: Some(i64::MAX.to_string()),
                ..pbar(0, 10.0)
            },
            ProtoBar {
                volume: Some("viel".into()),
                ..pbar(300, 10.0)
            },
            ProtoBar {
                wap: Some("1,5".into()),
                ..pbar(300, 10.0)
            },
        ] {
            let m = decode_data(vec![pbar(0, 10.0), bad.clone()]);
            assert!(broken(m.clone()), "{bad:?} → {m:?}");
        }
        let update = ProtoUpdate {
            req_id: Some(7),
            bar: None,
        }
        .encode_to_vec();
        assert!(broken(
            Message::decode(&frame(HISTORICAL_DATA_UPDATE, update)).unwrap()
        ));
        for (start, stop) in [
            (None, Some("20261201-15:00:05")),
            (Some("20261201 15:00:05"), Some("20261201-15:00:05")),
            (
                Some("20261201 15:00:05 Mars/Olympus"),
                Some("20261201-15:00:05"),
            ),
            (Some("20261201-15:00:05"), Some("20261201-25:00:05")),
            (Some("20261201-15:00:05"), Some("2026121-15:00:05")),
        ] {
            let body = ProtoEnd {
                req_id: Some(7),
                start: start.map(Into::into),
                end: stop.map(Into::into),
            }
            .encode_to_vec();
            assert!(
                broken(Message::decode(&frame(HISTORICAL_DATA_END, body)).unwrap()),
                "{start:?} {stop:?}"
            );
        }
        // Kennung lesbar, Kerze darin kaputt: `ibapi` leitet die Nachricht
        // an das Abo, dort scheitert sie.
        let mut body = ProtoIdEnvelope { id: Some(7) }.encode_to_vec();
        body.extend([0x12, 0x02, 0xff, 0xff]);
        assert!(broken(
            Message::decode(&frame(HISTORICAL_DATA, body)).unwrap()
        ));
    }

    #[test]
    fn a_frame_without_a_readable_request_id_is_unrouted() {
        // Codex S5 R2: `ibapi` leitet sie nicht an das Abo.
        let unrouted = |m: Option<Message>| matches!(m, Some(Message::Unrouted { .. }));
        assert!(unrouted(Message::decode(&frame(
            HISTORICAL_DATA,
            vec![0xff, 0xff]
        ))));
        let body = ProtoData {
            req_id: None,
            bars: vec![pbar(300, 10.0)],
        }
        .encode_to_vec();
        assert!(unrouted(Message::decode(&frame(HISTORICAL_DATA, body))));
        let body = ProtoUpdate {
            req_id: None,
            bar: Some(pbar(300, 10.0)),
        }
        .encode_to_vec();
        assert!(unrouted(Message::decode(&frame(
            HISTORICAL_DATA_UPDATE,
            body
        ))));
        // Im Nachbau ändert sie nichts und beendet keine Sitzung.
        let run = vec![
            rec(1, 1, Message::Unrouted { why: "x".into() }),
            rec(2, 1, data(&[(300, 10.0)])),
            rec(3, 1, end(300, 300)),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!(r.series.bars(), [bar(300, 10.0)]);
        assert_eq!((r.counts.unrouted, r.counts.skipped), (1, 0));
    }

    #[test]
    fn a_run_is_read_in_order_across_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (
            dir.path().join("2026-12-01-14-30-1"),
            dir.path().join("2026-12-01-14-29-0"),
        );
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        let end = ProtoEnd {
            req_id: Some(7),
            start: Some("20261201-14:00:00".into()),
            end: Some("20261201-14:30:00".into()),
        }
        .encode_to_vec();
        let data = ProtoData {
            req_id: Some(7),
            bars: vec![pbar(300, 10.0)],
        }
        .encode_to_vec();
        // Ordner b ist die erste Sitzung (kleinste Nummer).
        std::fs::write(b.join("0001-request.msg"), frame(20, vec![])).unwrap();
        std::fs::write(
            b.join("0002-response.msg"),
            frame(HISTORICAL_DATA, data.clone()),
        )
        .unwrap();
        std::fs::write(
            b.join("0003-response.msg"),
            frame(HISTORICAL_DATA_END, end.clone()),
        )
        .unwrap();
        std::fs::write(a.join("0010-response.msg"), frame(HISTORICAL_DATA, data)).unwrap();
        std::fs::write(a.join("0011-response.msg"), frame(HISTORICAL_DATA_END, end)).unwrap();
        std::fs::write(dir.path().join("chart.json"), "{}").unwrap();
        let run = read_run(dir.path()).unwrap();
        let seen: Vec<(u64, u64)> = run.iter().map(|r| (r.seq, r.session)).collect();
        assert_eq!(seen, [(2, 1), (3, 1), (10, 2), (11, 2)]);
    }

    #[test]
    fn replay_follows_the_rules_of_the_window() {
        let run = vec![
            // Update vor dem Snapshot der Sitzung: verworfen.
            rec(1, 1, update(300, 9.0)),
            rec(2, 1, data(&[(300, 10.0), (600, 10.0)])),
            rec(3, 1, end(300, 600)),
            rec(4, 1, update(600, 10.5)),
            rec(5, 1, update(900, 10.25)),
            // Sitzung 2: ungültiger Snapshot (doppelte Zeit) wird verworfen,
            // danach zählt nichts mehr aus Sitzung 2.
            rec(6, 2, data(&[(600, 10.0), (600, 10.0)])),
            rec(7, 2, end(600, 600)),
            rec(8, 2, update(1500, 10.0)),
            // Sitzung 3 ersetzt ihren Zeitraum; danach zählt Sitzung 1 nicht.
            rec(9, 3, data(&[(900, 10.75), (1200, 11.0)])),
            rec(10, 3, end(900, 1200)),
            rec(11, 1, update(1500, 10.0)),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!(
            r.series.bars(),
            [
                bar(300, 10.0),
                bar(600, 10.5),
                bar(900, 10.75),
                bar(1200, 11.0)
            ]
        );
        assert_eq!(
            r.counts,
            Counts {
                sessions: 3,
                snapshots: 2,
                bad_snapshots: 1,
                // Alle gelesenen Update-Nachrichten, auch die verworfenen.
                updates: 4,
                rejected: 0,
                broken: 0,
                unrouted: 0,
                skipped: 1,
            }
        );
        // Belege: Kerze 600 aus dem Update Nummer 4, 900 aus der
        // Datennachricht 9 (nicht aus dem Ende, Codex S5 R2); die Kerze 1500
        // ersetzte Sitzung 3, ihr Beleg ist weg.
        assert_eq!(r.source[&600], (4, 1));
        assert_eq!(r.source[&900], (9, 3));
        assert!(!r.source.contains_key(&1500));
    }

    #[test]
    fn a_snapshot_with_a_reversed_span_ends_its_session() {
        // Codex S5 R2: Der Worker beginnt dann neu; der Nachbau zählt den
        // Snapshot nicht und übergeht den Rest der Sitzung.
        let run = vec![
            rec(1, 1, data(&[(300, 10.0)])),
            rec(2, 1, end(300, 300)),
            rec(3, 2, data(&[(300, 10.5)])),
            rec(4, 2, end(600, 300)),
            rec(5, 2, update(300, 10.75)),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!(r.series.bars(), [bar(300, 10.0)]);
        assert_eq!(
            (r.counts.snapshots, r.counts.bad_snapshots, r.counts.skipped),
            (1, 1, 1)
        );
    }

    #[test]
    fn sessions_and_requests_keep_their_own_pending_bars() {
        // Codex und Gemini S5 R1: Ein spätes Ende der alten Sitzung zwischen
        // Daten und Ende der neuen löscht deren Snapshot nicht.
        let run = vec![
            rec(1, 1, data(&[(300, 10.0)])),
            rec(2, 2, data(&[(300, 10.5), (600, 10.5)])),
            rec(3, 1, end(300, 300)),
            rec(4, 2, end(300, 600)),
            // Antwort zu einer anderen Abfrage in Sitzung 2: übergangen.
            rec(
                5,
                2,
                Message::Update {
                    req_id: 9,
                    bar: Some(bar(900, 10.5)),
                },
            ),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!(r.series.bars(), [bar(300, 10.5), bar(600, 10.5)]);
        assert_eq!(r.counts.skipped, 1);
    }

    #[test]
    fn a_broken_frame_ends_its_session() {
        let run = vec![
            rec(1, 1, data(&[(300, 10.0)])),
            rec(2, 1, end(300, 300)),
            rec(
                3,
                1,
                Message::Broken {
                    req_id: 7,
                    why: "kaputt".into(),
                },
            ),
            rec(4, 1, update(300, 10.5)),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!(r.series.bars(), [bar(300, 10.0)]);
        assert_eq!((r.counts.broken, r.counts.skipped), (1, 1));
    }

    #[test]
    fn compare_finds_exact_prefix_and_differences() {
        let run = vec![
            rec(1, 1, data(&[(300, 10.0), (600, 10.0)])),
            rec(2, 1, end(300, 600)),
            rec(3, 1, update(600, 10.5)),
            rec(4, 1, update(900, 10.25)),
        ];
        let full = [bar(300, 10.0), bar(600, 10.5), bar(900, 10.25)];
        assert_eq!(compare(BarSize::M5, &full, &run, 0).0, Outcome::Exact);
        // Das letzte Update kam beim Schließen nicht mehr an. Ohne
        // Ankunftszeiten bleibt das offen.
        let early = [bar(300, 10.0), bar(600, 10.5)];
        assert_eq!(
            compare(BarSize::M5, &early, &run, 0).0,
            Outcome::Undecided {
                after: 2,
                tail: run[3..].to_vec(),
            }
        );
        let wrong = [bar(300, 10.0), bar(600, 10.75), bar(1200, 10.0)];
        assert_eq!(
            compare(BarSize::M5, &wrong, &run, 0).0,
            Outcome::Differs(vec![
                Deviation {
                    time: 600,
                    left: Some(bar(600, 10.75)),
                    right: Some(bar(600, 10.5)),
                },
                Deviation {
                    time: 900,
                    left: None,
                    right: Some(bar(900, 10.25)),
                },
                Deviation {
                    time: 1200,
                    left: Some(bar(1200, 10.0)),
                    right: None,
                },
            ])
        );
    }

    #[test]
    fn the_tail_must_have_arrived_just_before_closing() {
        // Codex S5 R2: Ankunft aus der Dateizeit; gleiche Updates zählen
        // nicht zum Rest.
        let at = |k: u64| 1000.0 + k as f64;
        let mut run = vec![
            rec_at(1, 1, at(1), data(&[(300, 10.0), (600, 10.0)])),
            rec_at(2, 1, at(2), end(300, 600)),
            rec_at(3, 1, at(3), update(600, 10.5)),
        ];
        for k in 4..8 {
            run.push(rec_at(k, 1, at(k), update(600, 10.5)));
        }
        run.push(rec_at(8, 1, at(8), update(900, 10.25)));
        let early = [bar(300, 10.0), bar(600, 10.5)];
        // Geschlossen 2 s nach dem letzten Update: unterwegs. Der gleiche
        // Stand reicht bis zum letzten gleichen Update (Nachricht 7).
        assert_eq!(
            compare(BarSize::M5, &early, &run, 1010).0,
            Outcome::Prefix {
                after: 6,
                tail: run[7..].to_vec(),
            }
        );
        // Eine Stunde später geschlossen: Der Chart blieb stehen.
        assert!(matches!(
            compare(BarSize::M5, &early, &run, 1008 + 3600).0,
            Outcome::Stalled { after: 6, .. }
        ));
        // Dateizeiten nach dem Schließen (kopierter Mitschnitt): offen.
        assert!(matches!(
            compare(BarSize::M5, &early, &run, 900).0,
            Outcome::Undecided { after: 6, .. }
        ));
        // Die Herkunft gilt für den Stand des Charts: 600 aus Nachricht 3.
        let (_, r) = compare(BarSize::M5, &early, &run, 1010);
        assert_eq!(r.source[&600], (3, 1));
        assert!(!r.source.contains_key(&900));
    }

    #[test]
    fn unchanged_states_count_as_states_of_the_chart() {
        // Gemini S5 R2: Ein leerer Snapshot oder ein Neustart mit gleichen
        // Kerzen ist ein Stand, den der Chart zeigen kann.
        let run = vec![
            rec_at(1, 1, 1000.0, data(&[])),
            rec_at(2, 1, 1001.0, end(300, 600)),
            rec_at(3, 1, 1002.0, update(300, 10.25)),
        ];
        assert_eq!(
            compare(BarSize::M5, &[], &run, 1003).0,
            Outcome::Prefix {
                after: 1,
                tail: run[2..].to_vec(),
            }
        );
        let run = vec![
            rec_at(1, 1, 1000.0, data(&[(300, 10.0)])),
            rec_at(2, 1, 1001.0, end(300, 300)),
            rec_at(3, 2, 1010.0, data(&[(300, 10.0)])),
            rec_at(4, 2, 1011.0, end(300, 300)),
            rec_at(5, 2, 1012.0, update(300, 10.25)),
        ];
        assert_eq!(
            compare(BarSize::M5, &[bar(300, 10.0)], &run, 1013).0,
            Outcome::Prefix {
                after: 3,
                tail: run[4..].to_vec(),
            }
        );
    }

    #[test]
    fn a_rejected_update_counts_only_in_the_session_of_the_snapshot() {
        let run = vec![
            rec(
                1,
                1,
                Message::Update {
                    req_id: 7,
                    bar: None,
                },
            ),
            rec(2, 1, data(&[(300, 10.0)])),
            rec(3, 1, end(300, 300)),
            rec(
                4,
                1,
                Message::Update {
                    req_id: 7,
                    bar: None,
                },
            ),
            rec(
                5,
                2,
                Message::Update {
                    req_id: 7,
                    bar: None,
                },
            ),
        ];
        let r = replay(BarSize::M5, &run, |_, _, _, _| {});
        assert_eq!((r.counts.rejected, r.counts.updates), (1, 3));
    }

    #[test]
    fn a_chart_that_stopped_early_is_stalled() {
        // Codex und Gemini S5 R1: Ein Chart, der nach dem Snapshot stehen
        // blieb, gilt nicht als „beim Schließen unterwegs“.
        let mut run = vec![rec(1, 1, data(&[(300, 10.0)])), rec(2, 1, end(300, 300))];
        for k in 0..5 {
            run.push(rec(3 + k, 1, update(300 + 300 * k as i64, 10.25)));
        }
        let frozen = [bar(300, 10.0)];
        assert!(matches!(
            compare(BarSize::M5, &frozen, &run, 0).0,
            Outcome::Stalled { after: 1, .. }
        ));
        // Auch ein ausstehendes Ende einer neuen Sitzung ist zu viel.
        let run = vec![
            rec(1, 1, data(&[(300, 10.0)])),
            rec(2, 1, end(300, 300)),
            rec(3, 2, data(&[(300, 10.5)])),
            rec(4, 2, end(300, 300)),
        ];
        assert!(matches!(
            compare(BarSize::M5, &frozen, &run, 0).0,
            Outcome::Stalled { .. }
        ));
    }

    /// Echte Mitschnitte unter `recordings/` (nur lokal): jede Antwort der
    /// Historie lässt sich dekodieren, und fast jede Kerze besteht die
    /// Prüfregeln. Ausgegeben werden nur Zählungen.
    /// `cargo test -p kw-ib --lib -- --ignored real_recordings --nocapture`
    #[test]
    #[ignore]
    fn real_recordings_decode() {
        let root = crate::local::repo_root().unwrap().join("recordings");
        let mut runs = 0;
        let mut total = (0, 0, 0);
        for run in std::fs::read_dir(&root).unwrap() {
            let run = run.unwrap().path();
            if !run.is_dir() {
                continue;
            }
            let messages = read_run(&run).unwrap();
            let (mut bars, mut bad, mut ends, mut updates, mut broken, mut unrouted) =
                (0, 0, 0, 0, 0, 0);
            for r in &messages {
                match &r.message {
                    Message::Data { bars: b, .. } => {
                        bars += b.len();
                        bad += b.iter().filter(|x| x.is_none()).count();
                    }
                    Message::Update { bar, .. } => {
                        updates += 1;
                        bad += usize::from(bar.is_none());
                    }
                    Message::End { .. } => ends += 1,
                    Message::Broken { .. } => broken += 1,
                    Message::Unrouted { .. } => unrouted += 1,
                }
            }
            println!(
                "{}: {} Antworten, {bars} Kerzen, {updates} Updates, {ends} Enden, {bad} abgewiesen, {broken} gescheitert, {unrouted} ohne Abfrage",
                run.file_name().unwrap().to_string_lossy(),
                messages.len()
            );
            assert_eq!((broken, unrouted), (0, 0), "gescheiterte Nachrichten");
            assert!(bad * 100 <= bars + updates, "zu viele abgewiesen");
            runs += 1;
            total.0 += bars;
            total.1 += ends;
            total.2 += updates;
        }
        // Codex S5 R2: Ohne gelesene Kerzen, Enden und Updates wäre der Test
        // auch grün, wenn das Dekodieren nichts erkennt.
        assert!(runs > 0, "keine Mitschnitte");
        assert!(total.0 > 0 && total.1 > 0 && total.2 > 0, "{total:?}");
    }
}
