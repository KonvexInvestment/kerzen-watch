//! `check-public`: Prüfung vor jedem Push in das öffentliche Repo.
//!
//! Geprüft werden
//! - der Stand: alle versionierten und alle nicht ignorierten neuen Dateien
//!   im Arbeitsordner,
//! - jeder Commit, der noch auf keinem Remote liegt (beim ersten Push also
//!   die ganze Historie): alle Dateien seines Baums und die Commit-Nachricht.
//!
//! Regeln:
//! - kein Pfad unter den Ordnern, die nur lokal sein dürfen ([`LOCAL_DIRS`]),
//! - keine Dateien `*.bin` oder `*.msg` (Rohmitschnitte),
//! - kein Text und kein Pfad, der wie eine IB-Kontonummer aussieht oder eine
//!   private IPv4- oder IPv6-Adresse enthält ([`tokens`], dieselbe Erkennung
//!   wie in der Ausgabe von `kw-probe`); Text in UTF-16 mit BOM wird vorher
//!   gewandelt,
//! - keine Testdatei mit echten Marktdaten (ein JSON-Objekt mit den Schlüsseln
//!   `schema_version` und `fetched_at`, gleich welche Endung) außerhalb von
//!   `fixtures/synthetic/`; geprüft bei jedem Pfad, unter dem derselbe Inhalt
//!   in einem Commit vorkommt,
//! - kein Name eines fremden Chart-Produkts als Maßstab
//!   ([`FOREIGN_PRODUCTS`]): kerzen-watch baut eigenständig (Bennett,
//!   2026-12-08),
//! - Autor und Committer mit GitHub-noreply-Adresse,
//! - kein Claude-Session-Link in Commit-Nachrichten.
//!
//! „Noch nicht gepusht“ heißt: nicht von einem Zweig des Remotes
//! [`Options::remote`] (Vorgabe `origin`) erreichbar. Andere Remotes zählen
//! nicht, weil nur `origin` öffentlich ist.
//!
//! Alles läuft über das `git`-Programm, damit es auf macOS und Windows
//! gleich arbeitet.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub mod tokens;

/// Ordner, die nie ins Repo dürfen (stehen auch in der `.gitignore`).
pub const LOCAL_DIRS: [&str; 7] = [
    "target/",
    "captures/",
    "recordings/",
    "fixtures/real/",
    "reports/",
    ".ki-lab-rohdaten/",
    "lokal/",
];

/// Endungen von Rohmitschnitten.
pub const RAW_EXTENSIONS: [&str; 2] = ["bin", "msg"];

/// Ordner, in dem Testdateien mit dem Fixture-Schema liegen dürfen.
pub const SYNTHETIC_FIXTURES: &str = "fixtures/synthetic/";

/// Erlaubte Endung der Autor- und Committer-Adresse.
pub const NOREPLY_SUFFIX: &str = "@users.noreply.github.com";

/// Verbotener Text in Commit-Nachrichten.
pub const SESSION_LINK: &str = "claude.ai/code/session_";

/// Namen fremder Chart-Produkte, in Kleinbuchstaben, die weder in Dateien
/// noch in Commit-Nachrichten stehen dürfen. Zusammengesetzt, damit diese
/// Datei selbst nicht auf die Prüfung passt.
pub const FOREIGN_PRODUCTS: [&str; 3] = [
    concat!("trading", "view"),
    concat!("pine", "script"),
    concat!("pine", " script"),
];

/// Ein Befund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// `Stand` oder die Kurzform des Commits.
    pub location: String,
    /// Pfad im Repo, falls der Befund eine Datei betrifft.
    pub path: Option<String>,
    pub kind: FindingKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindingKind {
    LocalDir(&'static str),
    RawExtension(&'static str),
    /// Kontonummer-Muster; enthält nur die Zeilennummer, nie den Treffer.
    AccountPattern {
        line: usize,
    },
    /// Private IPv4- oder IPv6-Adresse; nur die Zeilennummer.
    PrivateIp {
        line: usize,
    },
    /// Name eines fremden Chart-Produkts ([`FOREIGN_PRODUCTS`]).
    ForeignProduct {
        line: usize,
    },
    /// Der Pfad selbst enthält eine Kontonummer oder private IP.
    PathPattern,
    /// JSON im Fixture-Schema mit Abrufzeit außerhalb von `fixtures/synthetic/`.
    RealFixture,
    /// Datei im Stand nicht lesbar (außer gelöscht).
    Unreadable(String),
    AuthorEmail,
    SessionLink,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.location)?;
        if let Some(path) = &self.path {
            write!(f, " {}", mask(path))?;
        }
        match &self.kind {
            FindingKind::LocalDir(dir) => write!(f, ": liegt unter {dir}"),
            FindingKind::RawExtension(ext) => write!(f, ": Rohmitschnitt *.{ext}"),
            // Den Treffer selbst nicht ausgeben, sonst steht er im Terminal-Log.
            FindingKind::AccountPattern { line } => write!(f, ":{line}: Kontonummer-Muster"),
            FindingKind::PrivateIp { line } => write!(f, ":{line}: private IP-Adresse"),
            FindingKind::ForeignProduct { line } => {
                write!(f, ":{line}: Name eines fremden Chart-Produkts")
            }
            FindingKind::PathPattern => {
                write!(f, ": Pfad enthält Kontonummer-Muster oder private IP")
            }
            FindingKind::RealFixture => write!(
                f,
                ": Testdatei mit Abrufzeit außerhalb von {SYNTHETIC_FIXTURES}"
            ),
            FindingKind::Unreadable(e) => write!(f, ": nicht lesbar ({e})"),
            FindingKind::AuthorEmail => {
                write!(f, ": Autor oder Committer ohne GitHub-noreply-Adresse")
            }
            FindingKind::SessionLink => write!(f, ": Claude-Session-Link in der Commit-Nachricht"),
        }
    }
}

/// Ergebnis eines Laufs.
#[derive(Debug, Default)]
pub struct Report {
    pub files_checked: usize,
    pub commits_checked: usize,
    pub blobs_checked: usize,
    pub findings: Vec<Finding>,
}

/// Optionen eines Laufs.
#[derive(Debug, Clone)]
pub struct Options {
    pub repo: PathBuf,
    /// Revision, die gepusht werden soll.
    pub rev: String,
    /// Ganze Historie prüfen statt nur der noch nicht gepushten Commits.
    pub all_history: bool,
    /// Remote, dessen Zweige als „schon veröffentlicht“ gelten.
    pub remote: String,
}

impl Options {
    /// Vorgaben: Arbeitsordner, `HEAD`, Remote `origin`.
    pub fn new(repo: impl Into<PathBuf>) -> Options {
        Options {
            repo: repo.into(),
            rev: "HEAD".into(),
            all_history: false,
            remote: "origin".into(),
        }
    }
}

/// Fehler beim Aufruf von `git`.
#[derive(Debug)]
pub struct GitError(pub String);

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GitError {}

/// Ersetzt Kontonummern und private IPs, damit ein Pfad gefahrlos im Log stehen kann.
pub fn mask(text: &str) -> String {
    tokens::redact(text, false)
}

/// Kontonummer oder private Adresse?
fn is_private_hit(hit: &tokens::Hit) -> bool {
    hit.kind == tokens::Kind::Account || hit.private
}

/// Prüft einen Pfad auf lokale Ordner, Rohmitschnitt-Endungen und Muster.
pub fn path_findings(path: &str) -> Vec<FindingKind> {
    let mut out = Vec::new();
    let normalized = path.replace('\\', "/");
    if tokens::scan(normalized.as_bytes())
        .iter()
        .any(is_private_hit)
    {
        out.push(FindingKind::PathPattern);
    }
    let with_slash = format!("/{normalized}");
    for dir in LOCAL_DIRS {
        if with_slash.contains(&format!("/{dir}")) {
            out.push(FindingKind::LocalDir(dir));
        }
    }
    if let Some(ext) = Path::new(&normalized).extension().and_then(|e| e.to_str()) {
        for raw in RAW_EXTENSIONS {
            if ext.eq_ignore_ascii_case(raw) {
                out.push(FindingKind::RawExtension(raw));
            }
        }
    }
    out
}

/// Text in UTF-16 mit BOM als UTF-8; alles andere unverändert.
pub fn as_scannable(content: &[u8]) -> Cow<'_, [u8]> {
    let decode = |le: bool| {
        let (pairs, _) = content[2..].as_chunks::<2>();
        let units: Vec<u16> = pairs
            .iter()
            .map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            })
            .collect();
        Cow::Owned(String::from_utf16_lossy(&units).into_bytes())
    };
    match content {
        [0xFF, 0xFE, ..] => decode(true),
        [0xFE, 0xFF, ..] => decode(false),
        _ => Cow::Borrowed(content),
    }
}

/// Inhaltsbefunde, die nicht vom Pfad abhängen: Kontonummern, private IPs,
/// Namen fremder Chart-Produkte, je Zeile höchstens einmal je Art.
pub fn content_findings(content: &[u8]) -> Vec<FindingKind> {
    let text = as_scannable(content);
    let mut accounts = Vec::new();
    let mut ips = Vec::new();
    for hit in tokens::scan(&text).iter().filter(|h| is_private_hit(h)) {
        let line = text[..hit.range.start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
            + 1;
        let list = if hit.kind == tokens::Kind::Account {
            &mut accounts
        } else {
            &mut ips
        };
        if list.last() != Some(&line) {
            list.push(line);
        }
    }
    let mut out: Vec<FindingKind> = accounts
        .into_iter()
        .map(|line| FindingKind::AccountPattern { line })
        .collect();
    out.extend(ips.into_iter().map(|line| FindingKind::PrivateIp { line }));
    out.extend(
        foreign_product_lines(&text)
            .into_iter()
            .map(|line| FindingKind::ForeignProduct { line }),
    );
    out
}

/// Zeilen (ab 1), in denen ein Name aus [`FOREIGN_PRODUCTS`] steht, gleich
/// in welcher Schreibung.
fn foreign_product_lines(text: &[u8]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (k, line) in text.split(|&b| b == b'\n').enumerate() {
        let lower = line.to_ascii_lowercase();
        if FOREIGN_PRODUCTS
            .iter()
            .any(|name| lower.windows(name.len()).any(|w| w == name.as_bytes()))
        {
            lines.push(k + 1);
        }
    }
    lines
}

/// Ist der Inhalt eine Testdatei im Fixture-Schema mit Abrufzeit? Erkannt
/// am Inhalt: ein JSON-Objekt mit `schema_version` und `fetched_at` auf der
/// obersten Ebene, auch in UTF-16 oder mit BOM, gleich welche Endung.
pub fn is_fixture_content(content: &[u8]) -> bool {
    let text = as_scannable(content);
    let body = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text);
    let start = body.iter().position(|b| !b.is_ascii_whitespace());
    if start.is_none_or(|i| body[i] != b'{') {
        return false;
    }
    serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(body)
        .is_ok_and(|m| m.contains_key("schema_version") && m.contains_key("fetched_at"))
}

/// Befund für eine Fixture-Datei unter `path`, falls sie nicht in
/// `fixtures/synthetic/` liegt.
pub fn fixture_finding(path: &str, is_fixture: bool) -> Option<FindingKind> {
    let normalized = format!("/{}", path.replace('\\', "/"));
    (is_fixture && !normalized.contains(&format!("/{SYNTHETIC_FIXTURES}")))
        .then_some(FindingKind::RealFixture)
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| GitError(format!("git {}: {e}", args.join(" "))))?;
    if !output.status.success() {
        return Err(GitError(format!(
            "git {} schlug fehl: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

fn split_nul(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// Commits, die geprüft werden müssen, älteste zuerst.
fn commits_to_check(opts: &Options) -> Result<Vec<String>, GitError> {
    let remotes = format!("--remotes={}", opts.remote);
    let mut args = vec!["rev-list", "--reverse", opts.rev.as_str()];
    if !opts.all_history {
        // Ohne Zweige des Remotes (erster Push) liefert das die ganze Historie.
        args.extend(["--not", remotes.as_str()]);
    }
    let out = git(&opts.repo, &args)?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// Ein Eintrag aus `git ls-tree`.
struct TreeEntry {
    sha: String,
    path: String,
}

fn tree_blobs(repo: &Path, commit: &str) -> Result<Vec<TreeEntry>, GitError> {
    let out = git(repo, &["ls-tree", "-r", "-z", "--full-tree", commit])?;
    let mut entries = Vec::new();
    for record in split_nul(&out) {
        // Format: "<mode> <type> <sha>\t<path>"
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split_whitespace();
        let (_mode, kind, sha) = (parts.next(), parts.next(), parts.next());
        if kind == Some("blob")
            && let Some(sha) = sha
        {
            entries.push(TreeEntry {
                sha: sha.to_owned(),
                path: path.to_owned(),
            });
        }
    }
    Ok(entries)
}

/// Liest mehrere Objekte über `git cat-file --batch`.
fn read_objects(repo: &Path, shas: &[String]) -> Result<Vec<Vec<u8>>, GitError> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| GitError(format!("git cat-file: {e}")))?;
    let mut stdin = child.stdin.take().expect("stdin ist gepiped");
    let input: String = shas.iter().map(|s| format!("{s}\n")).collect();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut reader = BufReader::new(child.stdout.take().expect("stdout ist gepiped"));
    let mut objects = Vec::with_capacity(shas.len());
    for sha in shas {
        let mut header = String::new();
        reader
            .read_line(&mut header)
            .map_err(|e| GitError(format!("git cat-file: {e}")))?;
        let size: usize = header
            .split_whitespace()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| {
                GitError(format!(
                    "git cat-file: unerwartete Antwort für {sha}: {header:?}"
                ))
            })?;
        let mut content = vec![0; size + 1]; // plus abschließendes \n
        reader
            .read_exact(&mut content)
            .map_err(|e| GitError(format!("git cat-file: {e}")))?;
        content.pop();
        objects.push(content);
    }
    writer
        .join()
        .expect("Schreib-Thread")
        .map_err(|e| GitError(format!("git cat-file: {e}")))?;
    child
        .wait()
        .map_err(|e| GitError(format!("git cat-file: {e}")))?;
    Ok(objects)
}

fn short(sha: &str) -> String {
    format!("Commit {}", &sha[..sha.len().min(9)])
}

/// Prüft einen Commit-Kopf: Adressen von Autor und Committer, Session-Link.
fn commit_findings(sha: &str, object: &[u8]) -> Vec<Finding> {
    let text = String::from_utf8_lossy(object);
    let mut out = Vec::new();
    let location = short(sha);
    let (header, message) = text.split_once("\n\n").unwrap_or((&text, ""));
    for line in header.lines() {
        if let Some(rest) = line
            .strip_prefix("author ")
            .or_else(|| line.strip_prefix("committer "))
        {
            let email = rest
                .split_once('<')
                .and_then(|(_, r)| r.split_once('>'))
                .map(|(e, _)| e);
            if !email.is_some_and(|e| e.ends_with(NOREPLY_SUFFIX)) {
                out.push(Finding {
                    location: location.clone(),
                    path: None,
                    kind: FindingKind::AuthorEmail,
                });
            }
        }
    }
    if message.contains(SESSION_LINK) {
        out.push(Finding {
            location: location.clone(),
            path: None,
            kind: FindingKind::SessionLink,
        });
    }
    for kind in content_findings(object) {
        out.push(Finding {
            location: location.clone(),
            path: Some("(Commit-Nachricht)".into()),
            kind,
        });
    }
    out
}

/// Inhalt einer Datei im Stand: bei Links das Ziel (so speichert Git sie),
/// bei Ordnern (Submodule) nichts. `Ok(None)` heißt „gelöscht“.
fn read_working_file(full: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let meta = match std::fs::symlink_metadata(full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(full)?;
        return Ok(Some(target.to_string_lossy().into_owned().into_bytes()));
    }
    if meta.is_dir() {
        return Ok(Some(Vec::new()));
    }
    std::fs::read(full).map(Some)
}

/// Wurzel des Repos, auch wenn `repo` ein Unterordner ist.
fn toplevel(repo: &Path) -> Result<PathBuf, GitError> {
    let out = git(repo, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
}

/// Führt alle Prüfungen aus.
pub fn run(opts: &Options) -> Result<Report, GitError> {
    let mut report = Report::default();
    let root = toplevel(&opts.repo)?;

    // 1. Stand im Arbeitsordner, ab der Wurzel.
    let files = split_nul(&git(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?);
    for path in &files {
        for kind in path_findings(path) {
            report.findings.push(Finding {
                location: "Stand".into(),
                path: Some(path.clone()),
                kind,
            });
        }
        // Gelöschte, aber noch versionierte Dateien gibt es im Stand nicht mehr;
        // jeder andere Lesefehler ist ein Befund.
        let kinds = match read_working_file(&root.join(path)) {
            Ok(None) => continue,
            Ok(Some(content)) => {
                report.files_checked += 1;
                let mut kinds = content_findings(&content);
                kinds.extend(fixture_finding(path, is_fixture_content(&content)));
                kinds
            }
            Err(e) => vec![FindingKind::Unreadable(e.kind().to_string())],
        };
        for kind in kinds {
            report.findings.push(Finding {
                location: "Stand".into(),
                path: Some(path.clone()),
                kind,
            });
        }
    }

    // 2. Noch nicht gepushte Commits.
    let opts = &Options {
        repo: root.clone(),
        ..opts.clone()
    };
    let commits = commits_to_check(opts)?;
    report.commits_checked = commits.len();
    let commit_objects = read_objects(&root, &commits)?;
    let mut seen_blobs = HashSet::new();
    let mut blob_shas = Vec::new();
    let mut blob_origin = Vec::new();
    // Jedes Vorkommen (Commit, Pfad, Inhalt): die Fixture-Regel hängt vom
    // Pfad ab und gilt deshalb für jedes, nicht nur für das erste.
    let mut occurrences: Vec<(String, String, String)> = Vec::new();
    for (sha, object) in commits.iter().zip(&commit_objects) {
        report.findings.extend(commit_findings(sha, object));
        for entry in tree_blobs(&root, sha)? {
            for kind in path_findings(&entry.path) {
                report.findings.push(Finding {
                    location: short(sha),
                    path: Some(entry.path.clone()),
                    kind,
                });
            }
            occurrences.push((short(sha), entry.path.clone(), entry.sha.clone()));
            if seen_blobs.insert(entry.sha.clone()) {
                blob_shas.push(entry.sha);
                blob_origin.push((short(sha), entry.path));
            }
        }
    }
    let blobs = read_objects(&root, &blob_shas)?;
    report.blobs_checked = blobs.len();
    let mut fixture_blobs = HashSet::new();
    for ((content, (location, path)), sha) in blobs.iter().zip(blob_origin).zip(&blob_shas) {
        if is_fixture_content(content) {
            fixture_blobs.insert(sha.clone());
        }
        for kind in content_findings(content) {
            report.findings.push(Finding {
                location: location.clone(),
                path: Some(path.clone()),
                kind,
            });
        }
    }
    for (location, path, sha) in occurrences {
        if let Some(kind) = fixture_finding(&path, fixture_blobs.contains(&sha)) {
            report.findings.push(Finding {
                location,
                path: Some(path),
                kind,
            });
        }
    }

    // Gleiche Pfadbefunde aus mehreren Commits nur einmal je Commit melden.
    let mut unique = HashSet::new();
    report.findings.retain(|f| unique.insert(format!("{f}")));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Künstliche Kontonummer, zur Laufzeit zusammengesetzt, damit der
    /// Quelltext selbst nicht auf das Muster passt.
    fn fake_account(prefix: &str, digits: &str) -> String {
        format!("{prefix}{digits}")
    }

    fn account_lines(content: &[u8]) -> Vec<usize> {
        content_findings(content)
            .into_iter()
            .filter_map(|k| match k {
                FindingKind::AccountPattern { line } => Some(line),
                _ => None,
            })
            .collect()
    }

    fn ip_lines(content: &[u8]) -> Vec<usize> {
        content_findings(content)
            .into_iter()
            .filter_map(|k| match k {
                FindingKind::PrivateIp { line } => Some(line),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn pattern_matches_all_account_forms() {
        for (prefix, digits) in [
            ("U", "1234567"),
            ("U", "12345678"),
            ("DU", "1234567"),
            ("DF", "12345678"),
            ("F", "7654321"),
            ("I", "1234567"),
        ] {
            let text = format!("Konto {} hier", fake_account(prefix, digits));
            assert_eq!(account_lines(text.as_bytes()), vec![1], "{prefix}{digits}");
        }
    }

    #[test]
    fn pattern_ignores_near_misses() {
        for text in [
            fake_account("U", "123456"),    // zu kurz
            fake_account("U", "123456789"), // zu lang
            fake_account("XU", "1234567"),  // kein Wortanfang
            fake_account("u", "1234567"),   // klein
            fake_account("A", "1234567"),   // falscher Buchstabe
            fake_account("U", "1234567x"),  // kein Wortende
        ] {
            assert!(account_lines(text.as_bytes()).is_empty(), "{text}");
        }
    }

    #[test]
    fn account_in_a_file_name_with_underscore_is_found() {
        let path = format!("exports/{}_2026.csv", fake_account("U", "1234567"));
        assert_eq!(path_findings(&path), vec![FindingKind::PathPattern]);
        let ula = ["fd00", "", "7"].join(":");
        assert_eq!(ip_lines(format!("host {ula}\n").as_bytes()), vec![1]);
    }

    #[test]
    fn line_numbers_are_reported() {
        let text = format!(
            "a\nb {}\nc\n{}\n",
            fake_account("U", "1234567"),
            fake_account("DU", "7654321")
        );
        assert_eq!(account_lines(text.as_bytes()), vec![2, 4]);
    }

    #[test]
    fn path_rules() {
        assert_eq!(
            path_findings("recordings/x.json"),
            vec![FindingKind::LocalDir("recordings/")]
        );
        assert_eq!(
            path_findings("fixtures/real/SPY_5m.json"),
            vec![FindingKind::LocalDir("fixtures/real/")]
        );
        assert_eq!(
            path_findings("crates/a/target/debug/x"),
            vec![FindingKind::LocalDir("target/")]
        );
        assert_eq!(
            path_findings("lokal/umgebung.md"),
            vec![FindingKind::LocalDir("lokal/")]
        );
        assert_eq!(
            path_findings(".ki-lab-rohdaten/a.md"),
            vec![FindingKind::LocalDir(".ki-lab-rohdaten/")]
        );
        assert_eq!(
            path_findings("frames/0001.BIN"),
            vec![FindingKind::RawExtension("bin")]
        );
        assert_eq!(
            path_findings("x.msg"),
            vec![FindingKind::RawExtension("msg")]
        );
        assert!(path_findings("fixtures/synthetic/contracts.json").is_empty());
        assert!(path_findings("crates/kw-core/src/reports.rs").is_empty());
        assert!(path_findings("docs/lokal.md").is_empty());
    }

    // --- Tests mit echten temporären Git-Repos ---

    struct TestRepo {
        dir: tempfile::TempDir,
    }

    impl TestRepo {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let repo = TestRepo { dir };
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "user.email", "1+test@users.noreply.github.com"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn git(&self, args: &[&str]) -> String {
            String::from_utf8(git(self.path(), args).unwrap()).unwrap()
        }

        fn write(&self, rel: &str, content: &str) {
            let p = self.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }

        fn commit_all(&self, msg: &str) {
            self.git(&["add", "-A", "-f"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", msg]);
        }

        fn run(&self, all_history: bool) -> Report {
            run(&Options {
                all_history,
                ..Options::new(self.path())
            })
            .unwrap()
        }
    }

    fn kinds(report: &Report) -> Vec<(String, Option<String>, FindingKind)> {
        report
            .findings
            .iter()
            .map(|f| (f.location.clone(), f.path.clone(), f.kind.clone()))
            .collect()
    }

    #[test]
    fn clean_repo_is_green() {
        let repo = TestRepo::new();
        repo.write("README.md", "hallo\n");
        repo.commit_all("start");
        let report = repo.run(false);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert_eq!(report.commits_checked, 1);
        assert_eq!(report.files_checked, 1);
    }

    #[test]
    fn hit_in_working_state_is_found() {
        let repo = TestRepo::new();
        repo.write("README.md", "hallo\n");
        repo.commit_all("start");
        // neue, noch nicht versionierte Datei
        repo.write(
            "notes.txt",
            &format!("x\n{}\n", fake_account("U", "1234567")),
        );
        let report = repo.run(false);
        assert_eq!(
            kinds(&report),
            vec![(
                "Stand".into(),
                Some("notes.txt".into()),
                FindingKind::AccountPattern { line: 2 }
            )]
        );
    }

    #[test]
    fn hit_in_unpushed_commit_is_found_even_if_removed_later() {
        let repo = TestRepo::new();
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare"]).unwrap();
        repo.write("README.md", "hallo\n");
        repo.commit_all("start");
        repo.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
        repo.git(&["push", "-q", "origin", "main"]);

        // Commit mit Treffer und Mitschnitt, danach wieder entfernt
        repo.write(
            "data.json",
            &format!("{{\"acct\": \"{}\"}}\n", fake_account("DU", "1234567")),
        );
        repo.write("captures/frame.bin", "roh");
        repo.commit_all("mit Treffer");
        let bad = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::remove_file(repo.path().join("data.json")).unwrap();
        std::fs::remove_dir_all(repo.path().join("captures")).unwrap();
        repo.commit_all("aufgeräumt");

        let report = repo.run(false);
        assert_eq!(
            report.commits_checked, 2,
            "nur die zwei ungepushten Commits"
        );
        let loc = short(&bad);
        let found = kinds(&report);
        assert!(
            found.contains(&(
                loc.clone(),
                Some("data.json".into()),
                FindingKind::AccountPattern { line: 1 }
            )),
            "{found:?}"
        );
        assert!(
            found.contains(&(
                loc.clone(),
                Some("captures/frame.bin".into()),
                FindingKind::LocalDir("captures/")
            )),
            "{found:?}"
        );
        assert!(
            found.contains(&(
                loc,
                Some("captures/frame.bin".into()),
                FindingKind::RawExtension("bin")
            )),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|(l, _, _)| l == "Stand"),
            "Stand ist sauber: {found:?}"
        );
    }

    #[test]
    fn pushed_history_is_skipped_unless_all_history() {
        let repo = TestRepo::new();
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare"]).unwrap();
        repo.write("old.txt", &fake_account("U", "7654321"));
        repo.commit_all("alt");
        std::fs::remove_file(repo.path().join("old.txt")).unwrap();
        repo.commit_all("weg");
        repo.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
        repo.git(&["push", "-q", "origin", "main"]);
        repo.commit_all("neu");

        assert!(repo.run(false).findings.is_empty());
        let all = repo.run(true);
        assert_eq!(all.commits_checked, 3);
        assert_eq!(all.findings.len(), 1, "{:?}", all.findings);
        assert_eq!(all.findings[0].path.as_deref(), Some("old.txt"));
    }

    #[test]
    fn first_push_checks_whole_history() {
        let repo = TestRepo::new();
        repo.write("a.txt", &fake_account("I", "12345678"));
        repo.commit_all("eins");
        std::fs::remove_file(repo.path().join("a.txt")).unwrap();
        repo.commit_all("zwei");
        let report = repo.run(false);
        assert_eq!(report.commits_checked, 2);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    }

    #[test]
    fn commit_header_rules() {
        let repo = TestRepo::new();
        repo.write("a.txt", "a");
        repo.git(&["add", "-A"]);
        repo.git(&[
            "-c",
            "user.email=privat@example.com",
            "commit",
            "-q",
            "-m",
            "x\n\nClaude-Session: https://claude.ai/code/session_123",
        ]);
        let found: Vec<FindingKind> = repo
            .run(false)
            .findings
            .into_iter()
            .map(|f| f.kind)
            .collect();
        assert!(found.contains(&FindingKind::AuthorEmail), "{found:?}");
        assert!(found.contains(&FindingKind::SessionLink), "{found:?}");
    }

    #[test]
    fn account_number_in_commit_message_is_found() {
        let repo = TestRepo::new();
        repo.git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("Konto {}", fake_account("U", "1234567")),
        ]);
        let found: Vec<FindingKind> = repo
            .run(false)
            .findings
            .into_iter()
            .map(|f| f.kind)
            .collect();
        assert_eq!(found, vec![FindingKind::AccountPattern { line: 5 }]);
    }

    #[test]
    fn finding_display_never_contains_the_match() {
        let f = Finding {
            location: "Stand".into(),
            path: Some("a.txt".into()),
            kind: FindingKind::AccountPattern { line: 3 },
        };
        assert_eq!(f.to_string(), "Stand a.txt:3: Kontonummer-Muster");
        // Auch ein Treffer im Pfad wird in der Anzeige ersetzt.
        let f = Finding {
            location: "Stand".into(),
            path: Some(format!("notes/{}.txt", fake_account("U", "1234567"))),
            kind: FindingKind::PathPattern,
        };
        assert_eq!(
            f.to_string(),
            "Stand notes/<Konto>.txt: Pfad enthält Kontonummer-Muster oder private IP"
        );
    }

    fn ip(parts: [&str; 4]) -> String {
        parts.join(".")
    }

    #[test]
    fn private_ipv4_ranges() {
        for addr in [
            ip(["10", "0", "0", "5"]),
            ip(["172", "16", "1", "1"]),
            ip(["172", "31", "255", "1"]),
            ip(["192", "168", "1", "20"]),
        ] {
            let text = format!("host {addr}:7496");
            assert_eq!(ip_lines(text.as_bytes()), vec![1], "{addr}");
        }
        for addr in [
            ip(["127", "0", "0", "1"]),
            ip(["172", "15", "0", "1"]),
            ip(["172", "32", "0", "1"]),
            ip(["8", "8", "8", "8"]),
            "10.1.2".to_owned(),
            ip(["110", "0", "0", "1"]),
        ] {
            assert!(ip_lines(addr.as_bytes()).is_empty(), "{addr}");
        }
    }

    #[test]
    fn foreign_product_names_are_found_in_any_case() {
        let name = format!("Trading{}", "View");
        let text = format!(
            "Zeile eins\nwie bei {name}\n{}\nPine{} v6\n",
            name.to_uppercase(),
            "Script"
        );
        assert_eq!(
            content_findings(text.as_bytes()),
            vec![
                FindingKind::ForeignProduct { line: 2 },
                FindingKind::ForeignProduct { line: 3 },
                FindingKind::ForeignProduct { line: 4 },
            ]
        );
        // Wörter, die nur Teile enthalten, sind erlaubt.
        assert!(content_findings(b"trading view of the pine tree").is_empty());
    }

    #[test]
    fn utf16_with_bom_is_scanned() {
        let text = format!("Konto {}\n", fake_account("U", "1234567"));
        let mut le = vec![0xFF, 0xFE];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        for bytes in [le, be] {
            assert_eq!(
                content_findings(&bytes),
                vec![FindingKind::AccountPattern { line: 1 }]
            );
        }
    }

    #[test]
    fn fixture_content_is_recognised_by_shape_not_suffix() {
        let json = br#"{"schema_version": 1, "fetched_at": 1, "bars": []}"#;
        assert!(is_fixture_content(json));
        assert!(is_fixture_content(
            &[b"\xEF\xBB\xBF\n  ".as_slice(), json].concat()
        ));
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(
            std::str::from_utf8(json)
                .unwrap()
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        assert!(is_fixture_content(&utf16));
        assert!(!is_fixture_content(br#"{"schema_version": 1}"#));
        assert!(!is_fixture_content(
            br#"[{"schema_version": 1, "fetched_at": 1}]"#
        ));
        // Quelltext mit dem Text darin ist keine Testdatei.
        assert!(!is_fixture_content(
            br##"let j = br#"{"schema_version": 1, "fetched_at": 1}"#;"##
        ));
        assert_eq!(
            fixture_finding("data/spy.json.bak", true),
            Some(FindingKind::RealFixture)
        );
        assert_eq!(fixture_finding("fixtures/synthetic/spy.json", true), None);
        assert_eq!(fixture_finding("data/spy.json", false), None);
    }

    #[test]
    fn copied_fixture_is_found_at_every_path() {
        // Erst erlaubt unter fixtures/synthetic/, dann unverändert kopiert und
        // vor der Prüfung wieder entfernt: die Kopie muss auffallen.
        let repo = TestRepo::new();
        let json = r#"{"schema_version": 1, "fetched_at": 1, "bars": []}"#;
        repo.write("fixtures/synthetic/a.json", json);
        repo.commit_all("synthetisch");
        repo.write("data/sample.json.bak", json);
        repo.commit_all("kopie");
        let copy = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        std::fs::remove_file(repo.path().join("data/sample.json.bak")).unwrap();
        repo.commit_all("weg");
        let found = kinds(&repo.run(false));
        assert_eq!(
            found,
            vec![(
                short(&copy),
                Some("data/sample.json.bak".into()),
                FindingKind::RealFixture
            )]
        );
    }

    #[test]
    fn account_number_in_path_is_found() {
        let found = path_findings(&format!("notes/{}.txt", fake_account("DU", "1234567")));
        assert_eq!(found, vec![FindingKind::PathPattern]);
    }

    #[test]
    fn only_the_named_remote_counts_as_published() {
        let repo = TestRepo::new();
        let backup = tempfile::tempdir().unwrap();
        git(backup.path(), &["init", "-q", "--bare"]).unwrap();
        repo.write("old.txt", &fake_account("U", "7654321"));
        repo.commit_all("alt");
        repo.git(&["remote", "add", "backup", backup.path().to_str().unwrap()]);
        repo.git(&["push", "-q", "backup", "main"]);
        // Auf „backup“ liegt der Commit, auf „origin“ nicht: er wird geprüft.
        let report = repo.run(false);
        assert_eq!(report.commits_checked, 1);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.path.as_deref() == Some("old.txt")),
            "{:?}",
            report.findings
        );
    }

    #[test]
    fn run_from_subdirectory_checks_the_whole_repo() {
        let repo = TestRepo::new();
        repo.write("sub/a.txt", "a\n");
        repo.commit_all("start");
        repo.write("top.txt", &fake_account("U", "1234567"));
        let report = run(&Options::new(repo.path().join("sub"))).unwrap();
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.path.as_deref() == Some("top.txt")),
            "{:?}",
            report.findings
        );
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_a_finding() {
        use std::os::unix::fs::PermissionsExt;
        let repo = TestRepo::new();
        repo.write("a.txt", "a\n");
        repo.commit_all("start");
        let p = repo.path().join("a.txt");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = std::fs::read(&p).is_ok(); // etwa als root
        let report = repo.run(false);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        if !readable_anyway {
            assert!(
                report
                    .findings
                    .iter()
                    .any(|f| matches!(f.kind, FindingKind::Unreadable(_))),
                "{:?}",
                report.findings
            );
        }
    }
}
