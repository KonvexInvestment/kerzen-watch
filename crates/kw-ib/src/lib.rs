//! Nur lesende Anbindung an die TWS über `ibapi` 5.8 (sync).
//!
//! - [`select`]: Kontraktauflösung, rein und mit eingesetzter Uhr.
//! - [`classify`]: Fehlerklassen der TWS-Meldungen.
//! - [`throttle`]: Bremse für Abfragen.
//! - [`lines`]: Zähler der belegten Datenlinien.
//! - [`ib`]: Adapter zu `ibapi` mit Fristen.
//! - [`recording`]: Auswertung des Mitschnitts.
//! - [`stream_check`]: Prüfung der Folge `Historical → End → Update` in der Probe.
//! - [`live`]: Zustände und Neustarts der Live-Verbindung, rein.
//! - [`local`]: private Ausgabeordner und Mitschnitt.
//! - [`replay`]: Beweis 10, Reihe aus dem Mitschnitt nachbauen und vergleichen.
//! - [`worker`]: Thread je Chart, der die Live-Verbindung hält.
//! - [`hub`]: eine Verbindung für alle Charts, mit Cache der Kontrakte und
//!   Reihen ([`cache`]) und einem gemeinsamen Stream je Reihe ([`feed`]).
//! - [`search`]: Tickersuche bei IB für das Suchfeld, entprellt und gebremst.
//! - [`greeks`]: laufende Kennzahlen der Optionen im Depot (IV, Delta,
//!   Modellpreis, Bid/Ask) an der gemeinsamen Verbindung.
//! - [`continuous`]: fortlaufende Futures-Charts, Kette der Kontrakte und
//!   Nachladen über Kontraktgrenzen.
//!
//! Es gibt keine Order-Funktionen; ein Quelltexttest
//! (`tests/read_only.rs`) wacht darüber.

pub mod backfill;
pub mod cache;
pub mod classify;
pub mod continuous;
pub mod feed;
pub mod greeks;
pub mod hub;
pub mod ib;
pub mod ibtime;
pub mod lines;
pub mod live;
pub mod local;
pub mod positions;
pub mod prefetch;
pub mod quotes;
pub mod recording;
pub mod replay;
pub mod search;
pub mod select;
pub mod stream_check;
pub mod throttle;
pub mod worker;
pub mod year_open;
