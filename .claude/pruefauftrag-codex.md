# Fester Prüfauftrag für Codex (kerzen-watch)

Vorlage für die eine Prüfrunde je Paket (nur Codex). Die Runde läuft über den Review-Befehl des Codex-Plugins, nicht über `rescue` (Bennett, 2026-12-02): `node <Plugin-Ordner>/scripts/codex-companion.mjs review --wait --scope working-tree` (offene Änderungen) bzw. `--scope branch --base main` (ganzer Zweig), aus dem Arbeitsordner. Der Review nimmt keinen eigenen Text; die koordinierende Sitzung legt die Invarianten unten bei der Auswertung an. Braucht eine Runde einen Schwerpunkt, geht derselbe Weg mit `adversarial-review` und dem Text unten als Fokus.

---

Read-only code review by Codex. Do NOT change any file, do not commit, and do not connect to a TWS or the network.

Repository: <Arbeitsordner> (git worktree, branch `<Zweig>`, based on `main`). Review `git diff main` plus the new files <neue Dateien>. Read `CLAUDE.md` (invariants) and the README section "Benutzen" first.

Feature "<Paket>": <drei bis acht Zeilen: was gebaut wurde, wo es liegt>.

Standing invariants to check in every round:
1. IB access is read-only: only `crates/kw-ib/src/ib.rs` touches the `ibapi` client, and only through the allowlist in `crates/kw-ib/tests/read_only.rs`.
2. Account numbers are never read except the one hash in `ib.rs` (`AccountKeys`). Raw positions never leave `ib.rs`. TWS notices about accounts or positions are passed on by code only.
3. Background threads attach to the shared `Hub` and never start a connection themselves. Requests go through the throttle; background requests only run when it has been quiet, checked and reserved under one lock.
4. `kw-core` has no dependency on `ibapi`, `wgpu` or `winit`.
5. Nothing private enters the repo: no market data, recordings, account numbers, IPs, hostnames or hardware brands.
6. Physical vs. logical pixels in the window code, macOS vs. Windows modifier keys, and events that must still reach pan, zoom and crosshair.

Look for real defects only, ranked by severity:
- correctness;
- state after reconnect;
- races;
- privacy leaks;
- UI logic;
- panics on small sizes or empty data.

You may run `cargo test` or `cargo clippy` (`export PATH="$HOME/.rustup/toolchains/1.98.1-aarch64-apple-darwin/bin:$PATH"`), but no `cargo run` of the app or kw-probe against a TWS.

Report: findings with file:line, what is wrong, a concrete failure scenario and a suggested fix. Mark suspicions as such. Skip style nits. Under 800 words.
