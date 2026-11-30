//! Nur lesende Anbindung an die TWS über `ibapi` 5.8 (sync).
//!
//! - [`select`]: Kontraktauflösung, rein und mit eingesetzter Uhr.
//! - [`classify`]: Fehlerklassen der TWS-Meldungen.
//! - [`throttle`]: Bremse für Abfragen.
//! - [`ib`]: Adapter zu `ibapi` mit Fristen.
//! - [`recording`]: Auswertung des Mitschnitts.
//! - [`stream_check`]: Prüfung der Folge `Historical → End → Update` in der Probe.
//!
//! Es gibt keine Order-Funktionen; ein Quelltexttest
//! (`tests/read_only.rs`) wacht darüber.

pub mod classify;
pub mod ib;
pub mod recording;
pub mod select;
pub mod stream_check;
pub mod throttle;
