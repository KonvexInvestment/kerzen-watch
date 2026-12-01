//! Lokale Ordner und Mitschnitt (Plan, Invariante „nichts Privates im
//! Repo“), gemeinsam für `kw-probe` und das Fenster.
//!
//! Ausgaben mit Marktdaten oder Kontonummern gehen nur in die privaten
//! Ordner unter der Repo-Wurzel ([`OUTPUT_DIRS`]). Vor dem ersten Schreiben
//! wird geprüft, dass es dieses Repo ist und dass Git jeden dieser Ordner
//! wirklich ausschließt.

use std::path::{Path, PathBuf};

/// Private Ausgabeordner relativ zur Repo-Wurzel.
pub const OUTPUT_DIRS: [&str; 4] = ["captures", "recordings", "fixtures/real", "reports"];

/// Wurzel des kerzen-watch-Repos, aus dem dieses Programm gebaut wurde
/// (`crates/kw-ib/../..`), unabhängig vom Arbeitsordner. Geprüft wird, dass
/// es wirklich dieses Repo ist und dass jeder private Ausgabeordner dort
/// liegt und von Git ausgeschlossen wird ([`check_output_dirs`]).
pub fn repo_root() -> Result<PathBuf, String> {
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
pub fn plain_path(path: PathBuf) -> PathBuf {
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
pub fn check_output_dirs(root: &Path) -> Result<(), String> {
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

/// Ersetzt Kontonummern und jede IPv4- und IPv6-Adresse, mit derselben
/// Erkennung wie `check-public`. Für jede Ausgabe, die Meldungen der TWS
/// oder Eingaben enthalten kann (Log, Fehler der Kommandozeile).
pub fn redact(text: &str) -> String {
    check_public::tokens::redact(text, true)
}

/// Text einer Logzeile für die Ausgabe: `ibapi` hängt an manche Warnungen
/// die rohe Antwort an (`{message:?}`, etwa `notice.rs:279`,
/// `transport/sync.rs:757`). Deren Protobuf-Bytes stehen als Zahlenliste da,
/// an der [`redact`] eine Kontonummer nicht erkennt. Ab der rohen Antwort
/// fällt der Text deshalb weg; der Rest läuft durch [`redact`] (Codex S5
/// R2).
pub fn log_text(text: &str) -> String {
    const RAW: [&str; 2] = ["ResponseMessage", "raw_bytes"];
    let cut = RAW.iter().filter_map(|m| text.find(m)).min();
    match cut {
        Some(at) => redact(&format!("{}<Antwort ausgelassen>", &text[..at])),
        None => redact(text),
    }
}

/// Adresse der TWS für Log und Bericht: `localhost` oder `<LAN>`, nie die
/// IP selbst (Invariante „nichts Privates im Repo“, Ausgaben landen oft in
/// Berichten).
pub fn host_label(host: &str) -> &'static str {
    if host == "127.0.0.1" || host == "localhost" || host == "::1" {
        "localhost"
    } else {
        "<LAN>"
    }
}

/// Client-ID für Ausgaben: die eigenen (81 am Mac, 82 unter Windows) wie
/// sie sind, andere als Platzhalter, denn sie gehören anderen Programmen
/// (Codex S5 R3).
pub fn client_id_label(id: i32) -> String {
    if id == 81 || id == 82 {
        id.to_string()
    } else {
        "<andere>".into()
    }
}

/// Setzt oder löscht die Mitschnitt-Variablen von `ibapi`
/// (`IBAPI_RECORDING_DIR` nach `recordings/<run>/`, `IBAPI_RAW_CAPTURE_DIR`
/// nach `captures/<run>/`). Ohne `record` werden geerbte Variablen
/// gelöscht, damit nichts ungewollt mitgeschnitten wird.
///
/// # Safety
///
/// Ändert die Umgebung des Prozesses (`std::env::set_var`). Der Aufrufer
/// muss sicherstellen, dass dabei kein anderer Thread läuft, also als
/// Erstes in `main`. `ibapi` liest die Variablen erst beim Verbinden.
#[allow(unsafe_code)]
pub unsafe fn configure_recording(root: &Path, run: &str, record: bool) -> Option<PathBuf> {
    let rec = root.join("recordings").join(run);
    let cap = root.join("captures").join(run);
    // SAFETY: siehe oben, die Bedingung trägt der Aufrufer.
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

/// Schreibt erst in eine Nachbardatei und ersetzt das Ziel nur, wenn das
/// vollständig gelang; ein voller Datenträger lässt eine alte Datei heil.
/// `rename` ersetzt auch unter Windows eine vorhandene Datei.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_responses_are_cut_from_log_lines() {
        // So sähe `warn!("could not route message {item:?}")` aus; das Konto
        // steht als Bytes darin.
        let bytes: Vec<String> = format!("{}{}", "DU", "1234567")
            .bytes()
            .map(|b| b.to_string())
            .collect();
        let text = format!(
            "could not route message Response(ResponseMessage {{ i: 0, fields: [], raw_bytes: Some([10, {}]) }})",
            bytes.join(", ")
        );
        let out = log_text(&text);
        assert_eq!(
            out,
            "could not route message Response(<Antwort ausgelassen>"
        );
        let ip = ["192", "168", "1", "20"].join(".");
        assert_eq!(log_text(&format!("an {ip}")), "an <IP>");
        assert_eq!(
            log_text("[2104] Market data farm connection is OK:usfarm"),
            "[2104] Market data farm connection is OK:usfarm"
        );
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
        assert_eq!(strip_verbatim("/Volumes/Daten/Repos"), None);
        assert_eq!(strip_verbatim(r"C:\Repos"), None);
    }

    #[test]
    fn only_own_client_ids_are_shown() {
        assert_eq!(client_id_label(81), "81");
        assert_eq!(client_id_label(82), "82");
        assert_eq!(client_id_label(7), "<andere>");
        assert_eq!(client_id_label(0), "<andere>");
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
}
