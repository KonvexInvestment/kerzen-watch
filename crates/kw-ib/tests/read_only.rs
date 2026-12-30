//! Nur-Lesen-Quelltexttest (Plan, Tests `kw-ib`).
//!
//! 1. Kein Rust-Quelltext unter `crates/` nennt einen Namen, mit dem sich
//!    über `ibapi` Orders, Einstellungen oder Anzeigegruppen ändern ließen,
//!    oder die Kontoliste aus dem Handshake liest. Gesucht wird über die
//!    ganze Datei, damit ein Zeilenumbruch vor der Klammer nichts versteckt.
//! 2. Nur `kw-ib/src/ib.rs` darf den `ibapi`-Client anfassen, und dort nur
//!    die Methoden der Positivliste. Außerhalb nennt kein Quelltext den
//!    Client-Typ; in `ib.rs` heißt jede Bindung eines Clients `client`, damit
//!    die Positivliste jeden Aufruf sieht. Die Verbindungsfunktionen dort
//!    sind privat; nach außen gibt es nur `Session`.
//!
//! Die Namen werden zur Laufzeit zusammengesetzt, damit diese Datei selbst
//! nicht anschlägt.

use std::path::{Path, PathBuf};

use regex::Regex;

fn forbidden() -> Vec<(String, Regex)> {
    let words: Vec<String> = vec![
        ["ibapi::", "orders"].concat(),
        ["place", "_order"].concat(),
        ["submit", "_order"].concat(),
        ["submit", "_oca_orders"].concat(),
        ["cancel", "_order"].concat(),
        ["global", "_cancel"].concat(),
        ["exercise", "_options"].concat(),
        ["next", "_order_id"].concat(),
        ["next_valid", "_order_id"].concat(),
        ["order", "_builder"].concat(),
        ["update", "_config"].concat(),
        ["replace", "_fa"].concat(),
        ["set_server", "_log_level"].concat(),
        ["switch_market", "_data_type"].concat(),
        ["display", "_groups"].concat(),
        ["subscribe_to", "_group_events"].concat(),
        ["update_display", "_group"].concat(),
        ["handshake_managed", "_accounts"].concat(),
        ["managed", "_accounts"].concat(),
        ["auto_open", "_orders"].concat(),
        // Dazu in `ibapi` 6.
        ["submit", "_orders"].concat(),
        ["cancel", "_order_with"].concat(),
        ["global", "_cancel_with"].concat(),
        ["analyze", "_order"].concat(),
        ["find", "_order"].concat(),
        ["find", "_order_by_perm_id"].concat(),
        ["peek_next", "_order_id"].concat(),
        ["fa", "_config"].concat(),
        ["display", "_group_events"].concat(),
    ];
    let mut out: Vec<(String, Regex)> = words
        .into_iter()
        .map(|w| {
            let re = Regex::new(&format!(r"\b{}\b", regex::escape(&w))).unwrap();
            (w, re)
        })
        .collect();
    // Aufruf der Order-Methode, auch mit Leerraum oder Zeilenumbruch vor der Klammer
    let call = ["ord", "er"].concat();
    out.push((
        format!("{call}("),
        Regex::new(&format!(r"\b{call}\s*\(")).unwrap(),
    ));
    out
}

/// Methoden des `ibapi`-Clients, die `ib.rs` aufrufen darf.
const ALLOWED_CLIENT_METHODS: &[&str] = &[
    "server_version",
    "contract_details",
    "historical_data",
    "historical_schedule",
    "disconnect",
    // Lebenszeichen der Live-Sitzung (Plan S5.1), nur lesend.
    "server_time",
    // Mehrere Charts an einer Verbindung: Beide bleiben in `ibapi` und
    // senden nichts an die TWS. `notice_stream` meldet sich beim internen
    // Nachrichtenbus an (`message_bus.notice_subscribe()`), `is_connected`
    // liest den Zustand des Sockets.
    "notice_stream",
    "is_connected",
    // Watchlist: laufende Kurse (`reqMktData`), nur lesend. Den
    // Marktdatentyp umzuschalten bleibt verboten (Liste oben). Dieselbe
    // Methode liefert die Kennzahlen der Optionen im Depot
    // (`Session::option_market_data`, Paket „Options-Vorteil“): IV, Delta
    // und Modellpreis rechnet die TWS, das Abo ändert nichts.
    "market_data",
    // Optionen im Chart: offene Positionen (`reqPositions`), nur lesend.
    // Das Konto jeder Position liest das Programm nie (Test unten).
    "positions",
    // Ticker und Watchlist: Tickersuche (`reqMatchingSymbols`, Antwort
    // `symbolSamples`), nur lesend: Sie liefert Kontrakte zu einem Suchtext
    // und ändert nichts an Konto, Orders oder Einstellungen. Über die Bremse
    // mit höchstens einer Suche je Sekunde (`throttle::SEARCH_GAP`).
    "matching_symbols",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if name != "target" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

fn all_sources() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    rust_files(crates, &mut files);
    assert!(files.len() >= 5, "zu wenige Dateien gefunden: {files:?}");
    files
        .into_iter()
        .map(|f| {
            let text = std::fs::read_to_string(&f).unwrap();
            (f, text)
        })
        .collect()
}

fn hits_in(text: &str, rules: &[(String, Regex)]) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    for (word, re) in rules {
        for m in re.find_iter(text) {
            hits.push((line_of(text, m.start()), word.clone()));
        }
    }
    hits
}

/// Aufrufe am Client in `text`: `client.<methode>(` auch über Zeilen hinweg.
fn client_calls(text: &str) -> Vec<(usize, String)> {
    let re = Regex::new(r"\bclient\s*\.\s*([a-z_][a-z0-9_]*)\s*\(").unwrap();
    re.captures_iter(text)
        .map(|c| {
            let m = c.get(1).unwrap();
            (line_of(text, m.start()), m.as_str().to_owned())
        })
        .collect()
}

/// Stellen, die den Client-Typ nennen (Import, Pfad, Typangabe, Builder).
fn client_type_refs(text: &str) -> Vec<usize> {
    let re = Regex::new(
        r"(?:ibapi|blocking|client)::(?:\{[^}]*?)?\bClient\b|\bClient\s*::|\bClientBuilder\b|:\s*&?\s*(?:mut\s+)?Client\b|<\s*Client\s*>",
    )
    .unwrap();
    re.find_iter(text)
        .map(|m| line_of(text, m.start()))
        .collect()
}

/// Namen, an die in `ib.rs` ein Client gebunden wird: Felder und Parameter
/// vom Typ `Client`, `let x = Client::…` und das Auspacken eines
/// Verbindungsergebnisses `(x, …)`.
fn client_bindings(text: &str) -> Vec<(usize, String)> {
    let patterns = [
        r"\b([a-z_][a-z0-9_]*)\s*:\s*&?\s*(?:mut\s+)?Client\b",
        r"\blet\s+(?:mut\s+)?([a-z_][a-z0-9_]*)\s*(?::[^=;]*)?=\s*Client\s*::",
        r"\(\s*(?:mut\s+)?([a-z_][a-z0-9_]*)\s*,\s*(?:mut\s+)?_?[a-z0-9_]*\s*\)\s*=\s*connect",
        r"Ok\(\(\s*(?:mut\s+)?([a-z_][a-z0-9_]*)\s*,",
    ];
    let mut out = Vec::new();
    for p in patterns {
        let re = Regex::new(p).unwrap();
        for c in re.captures_iter(text) {
            let m = c.get(1).unwrap();
            out.push((line_of(text, m.start()), m.as_str().to_owned()));
        }
    }
    out
}

/// Stellen in `ib.rs`, an denen der Client geborgt, neu gebunden oder
/// weitergegeben wird, statt eine Methode aufzurufen: `self.client` muss
/// direkt `.methode(` folgen; `&client`, `&self.client`, `= client`,
/// `= self.client` und `f(client)` sind verboten. Sonst könnte ein Alias
/// (`let c = &self.client; c.x()`) jede Methode an der Positivliste vorbei
/// aufrufen.
fn client_escapes(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    // Auch über die geteilte Verbindung (`self.link.client`, Mehrere Charts).
    let field = Regex::new(r"\bself\s*\.\s*(?:link\s*\.\s*)?client\b").unwrap();
    let call = Regex::new(r"^\s*\.\s*[a-z_][a-z0-9_]*\s*\(").unwrap();
    for m in field.find_iter(text) {
        if !call.is_match(&text[m.end()..]) {
            out.push(line_of(text, m.start()));
        }
    }
    let alias = Regex::new(
        r"&\s*(?:mut\s+)?(?:self\s*\.\s*(?:link\s*\.\s*)?)?client\b|=\s*(?:self\s*\.\s*(?:link\s*\.\s*)?)?client\s*[;,)]|[(,]\s*client\s*\)",
    )
    .unwrap();
    out.extend(alias.find_iter(text).map(|m| line_of(text, m.start())));
    out.sort_unstable();
    out.dedup();
    out
}

fn is_ib_adapter(path: &Path) -> bool {
    path.ends_with(Path::new("kw-ib/src/ib.rs"))
}

#[test]
fn no_order_settings_or_account_calls_anywhere() {
    let rules = forbidden();
    let mut hits = Vec::new();
    for (file, text) in all_sources() {
        for (line, word) in hits_in(&text, &rules) {
            hits.push(format!("{}:{line}: {word}", file.display()));
        }
    }
    assert!(hits.is_empty(), "verbotene Aufrufe:\n{}", hits.join("\n"));
}

/// Optionen im Chart: Positionen kommen mit der Kontonummer. Kein
/// Quelltext liest sie, auch nicht über ein Muster wie `Position { account,
/// .. }`; übernommen werden nur Kontrakt, Stückzahl und Einstand
/// (`ib::holding_of`). Einzige Ausnahme ist genau eine Stelle in `ib.rs`,
/// die daraus einen Hash mit zufälligem Schlüssel macht (`AccountKeys`,
/// privat in `ib.rs`).
#[test]
fn the_account_of_a_position_is_never_read() {
    let field = ["acc", "ount"].concat();
    let access = Regex::new(&format!(r"\.\s*{field}\b")).unwrap();
    let pattern = Regex::new(&format!(r"\b{field}\s*[,:}}]")).unwrap();
    assert!(access.is_match(&format!("p . {field};")));
    assert!(pattern.is_match(&format!("Position {{ {field}, .. }}")));
    assert!(!access.is_match(&format!("{field}_at(x)")));
    let mut hits = Vec::new();
    let allowed = format!("self.0.hash_one(p.{field}.as_str())");
    for (file, mut text) in all_sources() {
        if file.ends_with(Path::new("kw-ib/tests/read_only.rs")) {
            continue;
        }
        if is_ib_adapter(&file) {
            assert_eq!(text.matches(&allowed).count(), 1, "Hash des Kontos");
            text = text.replacen(&allowed, "", 1);
        }
        for m in access.find_iter(&text).chain(pattern.find_iter(&text)) {
            hits.push(format!("{}:{}", file.display(), line_of(&text, m.start())));
        }
    }
    assert!(hits.is_empty(), "Konto gelesen:\n{}", hits.join("\n"));
}

/// Optionen im Chart: Rohdaten der Positionen (mit Konto, `Debug` und
/// `Serialize`) verlassen `ib.rs` nicht. Außerhalb nennt kein Quelltext
/// das Modul `ibapi::accounts` oder den Typ der Abo-Meldungen; in `ib.rs`
/// steht der Typ einer Position in keiner öffentlichen Zeile. Nach außen
/// gibt es nur `PositionFeed` und `PositionEvent` (Codex Optionen R1).
#[test]
fn raw_positions_stay_in_the_adapter() {
    let module = Regex::new(&format!(r"\bibapi\s*::\s*{}\b", ["acc", "ounts"].concat())).unwrap();
    let update = Regex::new(&format!(r"\b{}\b", ["Position", "Update"].concat())).unwrap();
    let public = Regex::new(&format!(r"(?m)^\s*pub\b.*\b{}(Update)?\b", "Position")).unwrap();
    assert!(module.is_match(&format!("use ibapi::{}::X;", ["acc", "ounts"].concat())));
    assert!(public.is_match("    pub fn key(p: &Position) -> u64 {"));
    assert!(!public.is_match("pub enum PositionEvent {"));
    let mut hits = Vec::new();
    for (file, text) in all_sources() {
        if file.ends_with(Path::new("kw-ib/tests/read_only.rs")) {
            continue;
        }
        let rules: Vec<&Regex> = if is_ib_adapter(&file) {
            vec![&public]
        } else {
            vec![&module, &update]
        };
        for re in rules {
            for m in re.find_iter(&text) {
                hits.push(format!("{}:{}", file.display(), line_of(&text, m.start())));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "rohe Positionen außerhalb von ib.rs:\n{}",
        hits.join("\n")
    );
}

#[test]
fn only_the_adapter_touches_the_client_and_only_allowed_methods() {
    let client_module = ["ibapi::client", ""].concat();
    let mut bad = Vec::new();
    let mut adapter_seen = false;
    for (file, text) in all_sources() {
        if file.ends_with(Path::new("tests/read_only.rs")) {
            continue;
        }
        if is_ib_adapter(&file) {
            adapter_seen = true;
            let calls = client_calls(&text);
            assert!(
                calls.iter().any(|(_, m)| m == "historical_data"),
                "Positivliste greift nicht: keine Aufrufe in ib.rs gefunden"
            );
            for (line, method) in calls {
                if !ALLOWED_CLIENT_METHODS.contains(&method.as_str()) {
                    bad.push(format!("{}:{line}: client.{method}", file.display()));
                }
            }
            let bindings = client_bindings(&text);
            assert!(
                bindings.iter().any(|(_, n)| n == "client"),
                "Bindungsprüfung greift nicht: keine Client-Bindung in ib.rs gefunden"
            );
            for (line, name) in bindings {
                if name != "client" {
                    bad.push(format!(
                        "{}:{line}: Client an „{name}“ gebunden, Positivliste sieht nur „client“",
                        file.display()
                    ));
                }
            }
            for line in client_escapes(&text) {
                bad.push(format!(
                    "{}:{line}: Client geborgt oder weitergegeben statt Methode aufgerufen",
                    file.display()
                ));
            }
            for line in pub_connect_fns(&text) {
                bad.push(format!(
                    "{}:{line}: öffentliche Verbindungsfunktion gibt den Client heraus",
                    file.display()
                ));
            }
        } else {
            for line in client_type_refs(&text) {
                bad.push(format!(
                    "{}:{line}: Client-Typ außerhalb von ib.rs",
                    file.display()
                ));
            }
            if let Some(m) = text.find(&client_module) {
                bad.push(format!(
                    "{}:{}: {client_module} außerhalb von ib.rs",
                    file.display(),
                    line_of(&text, m)
                ));
            }
            for (line, method) in client_calls(&text) {
                bad.push(format!(
                    "{}:{line}: client.{method} außerhalb von ib.rs",
                    file.display()
                ));
            }
        }
    }
    assert!(adapter_seen, "kw-ib/src/ib.rs nicht gefunden");
    assert!(bad.is_empty(), "nicht erlaubt:\n{}", bad.join("\n"));
}

/// Öffentliche Funktionen, deren Rückgabe einen `Client` enthält.
fn pub_connect_fns(text: &str) -> Vec<usize> {
    let re = Regex::new(r"\bpub(?:\([^)]*\))?\s+fn\s+[a-z_0-9]+[^{;]*->[^{;]*\bClient\b").unwrap();
    re.find_iter(text)
        .map(|m| line_of(text, m.start()))
        .collect()
}

#[test]
fn client_rules_catch_examples() {
    assert_eq!(
        client_bindings("fn x(c: Client) {}\nlet (conn, n) = connect(e)?;"),
        [(1, "c".to_owned()), (2, "conn".to_owned())]
    );
    assert_eq!(
        client_bindings("struct S { client: Client }\nlet (client, notices) = connect(e)?;")
            .iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>(),
        ["client", "client"]
    );
    assert_eq!(client_type_refs("use ibapi::Client;"), [1]);
    assert_eq!(
        client_type_refs("use ibapi::client::blocking::{Client, X};"),
        [1]
    );
    assert_eq!(client_type_refs("let b = ClientBuilder::new();"), [1]);
    assert!(client_type_refs("println!(\"Client-ID {id}\");").is_empty());
    assert_eq!(
        pub_connect_fns("pub fn connect(e: &E) -> Result<(Client, N), E> {"),
        [1]
    );
    assert!(pub_connect_fns("fn connect(e: &E) -> Result<(Client, N), E> {").is_empty());
    // Codex-Beispiel aus Runde 3: ein geborgter Alias umgeht die Aufrufprüfung.
    let alias = "fn f(&self) -> bool {\n    let connection = &self.client;\n    connection.is_connected()\n}";
    assert_eq!(client_calls(alias), []);
    assert_eq!(client_escapes(alias), [2]);
    for bad in [
        "let c = self.client;",
        "let c = &self.link.client;",
        "let c = self.link.client;",
        "helper(&self.link.client);",
        "helper(&client);",
        "helper(client)",
        "let x = (self.client, 1);",
    ] {
        assert!(!client_escapes(bad).is_empty(), "{bad}");
    }
    for fine in [
        "self.client.server_version()",
        "self.link.client.server_version()",
        "self.link\n    .client\n    .historical_data(&c)",
        "self\n    .client\n    .historical_data(&c)",
        "let (client, notices) = connect(endpoint)?;",
        "Session { client, notices }",
        "if let Err(mpsc::SendError(Ok((client, _notices)))) = sent {",
        "client.disconnect();",
    ] {
        assert!(client_escapes(fine).is_empty(), "{fine}");
    }
}

#[test]
fn rules_catch_examples() {
    let rules = forbidden();
    let sample = format!("client.{}(&c, &o);", ["place", "_order"].concat());
    assert!(!hits_in(&sample, &rules).is_empty());
    let sample = format!("let x = client.{}(&contract);", ["ord", "er"].concat());
    assert!(!hits_in(&sample, &rules).is_empty());
    // Zeilenumbruch vor der Klammer
    let sample = format!(
        "let x = client\n    .{}\n    (&contract);",
        ["ord", "er"].concat()
    );
    assert_eq!(hits_in(&sample, &rules).first().map(|h| h.0), Some(2));
    // „border(“ oder „reorder(“ sind keine Treffer
    assert!(hits_in("border(1); reorder(2)", &rules).is_empty());
    // Client-Aufrufe über Zeilen hinweg
    let calls = client_calls("self.client\n    .historical_data(&c)\n    .fetch()");
    assert_eq!(calls, [(2, "historical_data".to_owned())]);
}
