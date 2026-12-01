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
//! eigenen `prost`-Nachrichten nach `ibapi` `proto/protobuf.rs:984–1295`
//! und `:3125`; das Datum einer Kerze sind Unix-Sekunden als Text
//! (`market_data/historical/mod.rs:122–137`).
//!
//! Zusammengeführt wird nach denselben Regeln wie im Fenster: Prüfregeln
//! je Kerze aus `kw-core`, der Snapshot einer Sitzung bis `End` als Reihe
//! geprüft (sonst verworfen, wie im Worker), dann [`LiveSeries`]. Stimmt
//! die Reihe des Charts nicht mit dem Endstand überein, aber mit dem Stand
//! nach einer früheren Nachricht, waren die übrigen Nachrichten beim
//! Schließen noch unterwegs; das wird mit Zahl und Art ausgewiesen.

use std::path::{Path, PathBuf};

use kw_core::{Bar, BarSize, LiveSeries, Series};
use prost::Message as _;

use crate::recording::message_id;

// Klassische Kennungen; im Mitschnitt mit Protobuf-Aufschlag
// (`recording::PROTOBUF_OFFSET`), den `message_id` abzieht.
const HISTORICAL_DATA: i32 = 17;
const HISTORICAL_DATA_UPDATE: i32 = 90;
const HISTORICAL_DATA_END: i32 = 108;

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
}

/// Kerze nach den Prüfregeln; `None`, wenn sie eine verletzt (fehlende
/// Felder sind 0 wie in `ibapi`, Tageskerzen haben nur ein Datum).
fn bar_of(p: &ProtoBar) -> Option<Bar> {
    let date = p.date.as_deref()?.trim();
    if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bar = Bar {
        time: date.parse().ok()?,
        open: p.open.unwrap_or_default(),
        high: p.high.unwrap_or_default(),
        low: p.low.unwrap_or_default(),
        close: p.close.unwrap_or_default(),
    };
    bar.validate().is_ok().then_some(bar)
}

/// Eine Antwort der Historie; Kerzen, die eine Prüfregel verletzen, sind `None`.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Data { req_id: i32, bars: Vec<Option<Bar>> },
    Update { req_id: i32, bar: Option<Bar> },
    End { req_id: i32 },
}

impl Message {
    /// Aus einer Antwortdatei; `Ok(None)` für andere Nachrichten.
    pub fn decode(bytes: &[u8]) -> Result<Option<Message>, String> {
        let Some((id, true)) = message_id(bytes) else {
            return Ok(None);
        };
        let body = &bytes[4..];
        let err = |e: prost::DecodeError| format!("Nachricht {id}: {e}");
        Ok(Some(match id {
            HISTORICAL_DATA => {
                let m = ProtoData::decode(body).map_err(err)?;
                Message::Data {
                    req_id: m.req_id.unwrap_or_default(),
                    bars: m.bars.iter().map(bar_of).collect(),
                }
            }
            HISTORICAL_DATA_UPDATE => {
                let m = ProtoUpdate::decode(body).map_err(err)?;
                Message::Update {
                    req_id: m.req_id.unwrap_or_default(),
                    bar: m.bar.as_ref().and_then(bar_of),
                }
            }
            HISTORICAL_DATA_END => {
                let m = ProtoEnd::decode(body).map_err(err)?;
                Message::End {
                    req_id: m.req_id.unwrap_or_default(),
                }
            }
            _ => return Ok(None),
        }))
    }
}

/// Eine Antwort samt Herkunft.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// Laufende Nummer aus dem Dateinamen.
    pub seq: u64,
    /// Sitzung, ab 1, in der Reihenfolge der Ordner.
    pub session: u64,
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
            let message =
                Message::decode(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
            if let Some(message) = message {
                out.push(Recorded {
                    seq,
                    session: k as u64 + 1,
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
    /// Kerzen, die eine Prüfregel verletzten.
    pub rejected: u64,
}

/// Baut die Reihe nach. `each` sieht den Stand nach jeder Nachricht, die
/// ihn geändert hat (Index in `messages`).
pub fn replay(
    bar_size: BarSize,
    messages: &[Recorded],
    mut each: impl FnMut(usize, &LiveSeries),
) -> (LiveSeries, Counts) {
    let mut series = LiveSeries::new(bar_size);
    let mut counts = Counts::default();
    let mut pending: Vec<Bar> = Vec::new();
    let mut current: Option<(u64, i32)> = None;
    for (i, r) in messages.iter().enumerate() {
        counts.sessions = counts.sessions.max(r.session);
        let changed = match &r.message {
            Message::Data { req_id, bars } => {
                if current != Some((r.session, *req_id)) {
                    pending.clear();
                    current = Some((r.session, *req_id));
                }
                for b in bars {
                    match b {
                        Some(b) => pending.push(*b),
                        None => counts.rejected += 1,
                    }
                }
                false
            }
            Message::End { req_id } => {
                let bars = if current == Some((r.session, *req_id)) {
                    std::mem::take(&mut pending)
                } else {
                    Vec::new()
                };
                current = None;
                match Series::new(bar_size, bars) {
                    Ok(s) => {
                        counts.snapshots += 1;
                        series
                            .snapshot(r.session, s.bars().to_vec())
                            .unwrap_or(false)
                    }
                    Err(_) => {
                        counts.bad_snapshots += 1;
                        false
                    }
                }
            }
            Message::Update { bar, .. } => {
                counts.updates += 1;
                match bar {
                    Some(b) => series.update(r.session, *b).unwrap_or(false),
                    None => {
                        counts.rejected += 1;
                        false
                    }
                }
            }
        };
        if changed {
            each(i, &series);
        }
    }
    (series, counts)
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
    /// Chart gleich dem Stand nach Nachricht `after` (Index); die Nachrichten
    /// danach (`tail`) kamen beim Schließen nicht mehr an.
    Prefix { after: usize, tail: Vec<Recorded> },
    /// Keine Übereinstimmung; jede Abweichung gegen den Endstand.
    Differs(Vec<Deviation>),
}

/// Vergleicht die Reihe des Charts mit dem Nachbau aus `messages`.
pub fn compare(bar_size: BarSize, chart: &[Bar], messages: &[Recorded]) -> (Outcome, Counts) {
    let mut last_equal = None;
    let (series, counts) = replay(bar_size, messages, |i, s| {
        if s.bars() == chart {
            last_equal = Some(i);
        }
    });
    let verdict = if series.bars() == chart {
        Outcome::Exact
    } else if let Some(after) = last_equal {
        Outcome::Prefix {
            after,
            tail: messages[after + 1..].to_vec(),
        }
    } else {
        Outcome::Differs(deviations(chart, series.bars()))
    };
    (verdict, counts)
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
        }
    }

    fn bar(time: i64, close: f64) -> Bar {
        bar_of(&pbar(time, close)).unwrap()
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
            message,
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

    const END: Message = Message::End { req_id: 7 };

    #[test]
    fn frames_decode_like_ibapi() {
        let body = ProtoData {
            req_id: Some(7),
            bars: vec![
                pbar(300, 10.5),
                // Tageskerze, fehlender Preis, Datum kaputt: abgewiesen.
                ProtoBar {
                    date: Some("20261201".into()),
                    ..pbar(0, 10.0)
                },
                ProtoBar {
                    open: None,
                    ..pbar(600, 10.0)
                },
                ProtoBar {
                    date: Some("x".into()),
                    ..pbar(0, 10.0)
                },
            ],
        }
        .encode_to_vec();
        assert_eq!(
            Message::decode(&frame(HISTORICAL_DATA, body)).unwrap(),
            Some(Message::Data {
                req_id: 7,
                bars: vec![Some(bar(300, 10.5)), None, None, None],
            })
        );
        let body = ProtoUpdate {
            req_id: Some(7),
            bar: Some(pbar(600, 10.25)),
        }
        .encode_to_vec();
        assert_eq!(
            Message::decode(&frame(HISTORICAL_DATA_UPDATE, body)).unwrap(),
            Some(update(600, 10.25))
        );
        let body = ProtoEnd { req_id: Some(7) }.encode_to_vec();
        assert_eq!(
            Message::decode(&frame(HISTORICAL_DATA_END, body)).unwrap(),
            Some(END)
        );
        // Andere Nachrichten und Text werden übergangen; Müll ist ein Fehler.
        assert_eq!(Message::decode(&frame(4, vec![1, 2])).unwrap(), None);
        assert_eq!(Message::decode(b"4|2|x").unwrap(), None);
        assert!(Message::decode(&frame(HISTORICAL_DATA, vec![0xff, 0xff])).is_err());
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
        let end = ProtoEnd { req_id: Some(7) }.encode_to_vec();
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
            rec(3, 1, END),
            rec(4, 1, update(600, 10.5)),
            rec(5, 1, update(900, 10.25)),
            // Sitzung 2: ungültiger Snapshot (doppelte Zeit) wird verworfen.
            rec(6, 2, data(&[(600, 10.0), (600, 10.0)])),
            rec(7, 2, END),
            // Sitzung 3 ersetzt die Überlappung; danach zählt Sitzung 1 nicht.
            rec(8, 3, data(&[(900, 10.75), (1200, 11.0)])),
            rec(9, 3, END),
            rec(10, 1, update(1500, 10.0)),
        ];
        let (series, counts) = replay(BarSize::M5, &run, |_, _| {});
        assert_eq!(
            series.bars(),
            [
                bar(300, 10.0),
                bar(600, 10.5),
                bar(900, 10.75),
                bar(1200, 11.0)
            ]
        );
        assert_eq!(
            counts,
            Counts {
                sessions: 3,
                snapshots: 2,
                bad_snapshots: 1,
                // Alle Update-Nachrichten, auch die verworfenen.
                updates: 4,
                rejected: 0,
            }
        );
    }

    #[test]
    fn compare_finds_exact_prefix_and_differences() {
        let run = vec![
            rec(1, 1, data(&[(300, 10.0), (600, 10.0)])),
            rec(2, 1, END),
            rec(3, 1, update(600, 10.5)),
            rec(4, 1, update(900, 10.25)),
        ];
        let full = [bar(300, 10.0), bar(600, 10.5), bar(900, 10.25)];
        assert_eq!(compare(BarSize::M5, &full, &run).0, Outcome::Exact);
        // Das letzte Update kam beim Schließen nicht mehr an.
        let early = [bar(300, 10.0), bar(600, 10.5)];
        assert_eq!(
            compare(BarSize::M5, &early, &run).0,
            Outcome::Prefix {
                after: 2,
                tail: run[3..].to_vec(),
            }
        );
        let wrong = [bar(300, 10.0), bar(600, 10.75), bar(1200, 10.0)];
        assert_eq!(
            compare(BarSize::M5, &wrong, &run).0,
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

    /// Echte Mitschnitte unter `recordings/` (nur lokal): jede Antwort der
    /// Historie lässt sich dekodieren, und fast jede Kerze besteht die
    /// Prüfregeln. Ausgegeben werden nur Zählungen.
    /// `cargo test -p kw-ib --lib -- --ignored real_recordings --nocapture`
    #[test]
    #[ignore]
    fn real_recordings_decode() {
        let root = crate::local::repo_root().unwrap().join("recordings");
        let mut runs = 0;
        for run in std::fs::read_dir(&root).unwrap() {
            let run = run.unwrap().path();
            if !run.is_dir() {
                continue;
            }
            let messages = read_run(&run).unwrap();
            let (mut bars, mut bad, mut ends, mut updates) = (0, 0, 0, 0);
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
                }
            }
            println!(
                "{}: {} Antworten, {bars} Kerzen, {updates} Updates, {ends} Enden, {bad} abgewiesen",
                run.file_name().unwrap().to_string_lossy(),
                messages.len()
            );
            assert!(bad * 100 <= bars + updates, "zu viele abgewiesen");
            runs += 1;
        }
        assert!(runs > 0, "keine Mitschnitte");
    }
}
