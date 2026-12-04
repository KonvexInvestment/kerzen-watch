//! Nur lesende Anbindung an die öffentliche Hyperliquid-API (HIP-3 und
//! Haupt-DEX) für den Wochenendhandel.
//!
//! - [`wire`]: JSON-Nachrichten für `/info` und den öffentlichen WebSocket,
//!   rein und offline testbar.
//! - [`api`]: Blockierender HTTPS-Abruf (`/info`: `allPerpMetas`,
//!   `candleSnapshot`, `allMids`).
//! - [`ws`]: Blockierender WebSocket-Stream (`candle`, `allMids`, `ping`).
//! - [`worker`]: Ein gemeinsamer Hintergrund-Thread ([`WeekendWorker`]) für
//!   alle Fenster und die Watchlist. Unter der Woche bleibt er im Leerlauf
//!   ohne Verbindung; am Wochenende holt er die Freitagsanker, berechnet
//!   implizite Preise und Kerzen und streamt live weiter.
//!
//! Es gibt keinerlei Schreib-, Signier- oder Handelsfunktionen; genutzt werden
//! ausschließlich die öffentlichen Lesekanäle.

pub mod api;
pub mod wire;
pub mod worker;
pub mod ws;

pub use api::{HlError, INFO_URL, InfoApi, WS_URL};
pub use worker::{ChartWatch, QuoteWatch, WeekendEvent, WeekendInfo, WeekendQuote, WeekendWorker};
