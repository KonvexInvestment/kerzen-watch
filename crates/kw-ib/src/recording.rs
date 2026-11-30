//! Auswertung des `ibapi`-Mitschnitts (Beweis 12).
//!
//! `IBAPI_RECORDING_DIR` schreibt je Verbindung einen Ordner
//! `<DIR>/<JJJJ-MM-TT-HH-MM>-<n>/` mit Dateien `NNNN-request.msg` und
//! `NNNN-response.msg` (`ibapi` `transport/recorder.rs:51–120`). Eine
//! Anfrage beginnt mit 4 Byte Nachrichtenkennung (Big-Endian); bei
//! Protobuf-Nachrichten ist das die Kennung plus 200 (`messages.rs:24`,
//! `:820–824`). Handshake und StartApi umgehen den Mitschnitt
//! (`connection/sync.rs:270`).
//!
//! Achtung: Die Antwortdateien enthalten `ManagedAccounts`, also die
//! Kontonummer. Mitschnitte bleiben deshalb auf dem Rechner, der sie
//! erzeugt hat (`recordings/` steht in der `.gitignore`).

use std::path::{Path, PathBuf};

/// Abstand der Protobuf-Kennungen zu den klassischen Kennungen.
pub const PROTOBUF_OFFSET: i32 = 200;

/// Ausgehende Nachrichten, die kerzen-watch senden darf
/// (`OutgoingMessages`, `ibapi` `messages.rs:408–579`).
pub const ALLOWED_OUTGOING: [(i32, &str); 6] = [
    (9, "RequestContractData"),
    (106, "CancelContractData"),
    (20, "RequestHistoricalData (auch Handelszeitplan)"),
    (25, "CancelHistoricalData"),
    (49, "RequestCurrentTime"),
    (105, "RequestCurrentTimeInMillis"),
];

/// Eine aufgezeichnete Anfrage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    pub file: PathBuf,
    /// Klassische Kennung (ohne Protobuf-Aufschlag); `None`, wenn die Datei
    /// keine 4 Byte Kennung hat. Das zählt als nicht erlaubt.
    pub message_id: Option<i32>,
    pub protobuf: bool,
}

impl RecordedRequest {
    pub fn allowed(&self) -> bool {
        self.message_id
            .is_some_and(|m| ALLOWED_OUTGOING.iter().any(|(id, _)| *id == m))
    }

    pub fn name(&self) -> &'static str {
        match self.message_id {
            None => "unlesbar",
            Some(m) => ALLOWED_OUTGOING
                .iter()
                .find(|(id, _)| *id == m)
                .map(|(_, n)| *n)
                .unwrap_or("nicht erlaubt"),
        }
    }
}

/// Liest die Kennung aus den ersten 4 Byte einer Anfrage.
pub fn message_id(bytes: &[u8]) -> Option<(i32, bool)> {
    let head: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    let raw = i32::from_be_bytes(head);
    if raw > PROTOBUF_OFFSET {
        Some((raw - PROTOBUF_OFFSET, true))
    } else {
        Some((raw, false))
    }
}

/// Alle Anfragen unter `dir` (rekursiv), nach Dateiname sortiert.
pub fn recorded_requests(dir: &Path) -> std::io::Result<Vec<RecordedRequest>> {
    let mut files = Vec::new();
    collect(dir, &mut files)?;
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let bytes = std::fs::read(&file)?;
        let (message_id, protobuf) = match message_id(&bytes) {
            Some((id, protobuf)) => (Some(id), protobuf),
            None => (None, false),
        };
        out.push(RecordedRequest {
            file,
            message_id,
            protobuf,
        });
    }
    Ok(out)
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with("-request.msg"))
        {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protobuf_and_classic_ids() {
        assert_eq!(message_id(&[0, 0, 0, 220, 1, 2]), Some((20, true)));
        assert_eq!(message_id(&[0, 0, 1, 50]), Some((106, true))); // 306
        assert_eq!(message_id(&[0, 0, 0, 49]), Some((49, false)));
        assert_eq!(message_id(&[0, 0]), None);
    }

    #[test]
    fn reads_only_request_files_and_checks_list() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("2026-11-30-07-00-1");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("0001-request.msg"), [0, 0, 0, 209, 8, 1]).unwrap();
        std::fs::write(sub.join("0002-response.msg"), [0, 0, 0, 215]).unwrap();
        std::fs::write(sub.join("0003-request.msg"), [0, 0, 0, 220]).unwrap();
        // 3 = PlaceOrder (+200), darf nie vorkommen
        std::fs::write(sub.join("0004-request.msg"), [0, 0, 0, 203]).unwrap();
        // Zu kurz für eine Kennung: zählt als nicht erlaubt, nicht als übersprungen
        std::fs::write(sub.join("0005-request.msg"), [0, 0, 1]).unwrap();
        let got = recorded_requests(dir.path()).unwrap();
        let ids: Vec<(Option<i32>, bool)> =
            got.iter().map(|r| (r.message_id, r.allowed())).collect();
        assert_eq!(
            ids,
            [
                (Some(9), true),
                (Some(20), true),
                (Some(3), false),
                (None, false)
            ]
        );
        assert_eq!(got[2].name(), "nicht erlaubt");
        assert_eq!(got[3].name(), "unlesbar");
    }
}
