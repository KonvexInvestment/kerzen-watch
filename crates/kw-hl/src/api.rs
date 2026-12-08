//! Blockierender HTTPS-Adapter an den öffentlichen Lese-Endpunkt `/info` von
//! Hyperliquid.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use kw_core::Bar;
use serde_json::Value;

use crate::wire;

/// Öffentlicher Lese-Endpunkt von Hyperliquid (Mainnet).
pub const INFO_URL: &str = "https://api.hyperliquid.xyz/info";
/// Öffentlicher WebSocket-Endpunkt von Hyperliquid (Mainnet).
pub const WS_URL: &str = "wss://api.hyperliquid.xyz/ws";

/// Frist für einzelne HTTPS-Anfragen.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Höchstens so viele Kerzen pro `candleSnapshot`-Abfrage (Hyperliquid-Grenze
/// ist 5 000; Puffer für überlappende Ränder).
const MAX_BARS_PER_CHUNK: i64 = 4_000;
/// Suchfenster für den 1m-Anker vor dem Freitags-Handelsschluss.
const ANCHOR_M1_LOOKBACK_SECS: i64 = 15 * 60;
/// Rückfall-Suchfenster für dünne HIP-3-Märkte (1h-Kerzen).
const ANCHOR_H1_LOOKBACK_SECS: i64 = 4 * 3600;

/// Fehler aus der Hyperliquid-Anbindung.
#[derive(Debug, Clone)]
pub enum HlError {
    Http(String),
    Parse(String),
    Ws(String),
}

impl fmt::Display for HlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HlError::Http(e) => write!(f, "Hyperliquid HTTP: {e}"),
            HlError::Parse(e) => write!(f, "Hyperliquid Antwort: {e}"),
            HlError::Ws(e) => write!(f, "Hyperliquid WebSocket: {e}"),
        }
    }
}

impl std::error::Error for HlError {}

/// Quelle für Hyperliquid-Marktdaten (im Produktivbetrieb [`InfoApi`], in
/// Tests ein Nachbau ohne Netz).
pub trait MarketDataSource: Send {
    /// Alle aktiven (nicht delisteten) Perp-Coins über Haupt-DEX und HIP-3.
    fn active_coins(&self) -> Result<Vec<String>, HlError>;

    /// Historische Kerzen im Zeitraum `[start_sec, end_sec]` (Unix-Sekunden).
    fn candle_snapshot(
        &self,
        coin: &str,
        interval: &str,
        start_sec: i64,
        end_sec: i64,
    ) -> Result<Vec<Bar>, HlError>;

    /// Hyperliquid-Referenzpreis am IB-Schlusszeitpunkt `anchor_sec`
    /// (Schluss der letzten 1m-Kerze vor `anchor_sec`, Rückfall auf 1h).
    fn anchor_price(&self, coin: &str, anchor_sec: i64) -> Result<Option<f64>, HlError>;

    /// Aktuelle Mid-Preise einer DEX (`None`: Haupt-DEX, `Some("xyz")`: HIP-3).
    fn all_mids(&self, dex: Option<&str>) -> Result<HashMap<String, f64>, HlError>;
}

/// Liest bei gesetztem `SSL_CERT_FILE` (z. B. Firmenproxy) die Zertifikate aus
/// der PEM-Datei, damit HTTPS und WebSocket dieselben Stammzertifikate nutzen.
pub(crate) fn ssl_cert_file_certs() -> Option<Vec<ureq::tls::Certificate<'static>>> {
    let path = std::env::var("SSL_CERT_FILE").ok()?;
    let bytes = std::fs::read(&path).ok()?;
    let certs: Vec<ureq::tls::Certificate<'static>> = ureq::tls::parse_pem(&bytes)
        .filter_map(Result::ok)
        .filter_map(|item| match item {
            ureq::tls::PemItem::Certificate(c) => Some(c),
            _ => None,
        })
        .collect();
    (!certs.is_empty()).then_some(certs)
}

/// TLS-Konfiguration: nutzt bei gesetztem `SSL_CERT_FILE` (z. B. Firmenproxy)
/// dessen Stammzertifikate, sonst die eingebetteten Mozilla-Wurzeln (`WebPki`).
fn tls_config() -> ureq::tls::TlsConfig {
    let mut builder = ureq::tls::TlsConfig::builder();
    if let Some(certs) = ssl_cert_file_certs() {
        builder = builder.root_certs(ureq::tls::RootCerts::new_with_certs(&certs));
    }
    builder.build()
}

/// Schlusskurs der letzten vollständig abgeschlossenen Kerze (`time + bar_secs <= anchor_sec`).
/// Verhindert beim 1h-Rückfall, dass eine noch laufende Stundenkerze künftige
/// Kursbewegungen nach dem IB-Schluss in den Anker einmischt.
pub(crate) fn last_completed_close(bars: &[Bar], bar_secs: i64, anchor_sec: i64) -> Option<f64> {
    bars.iter()
        .rfind(|b| b.time.saturating_add(bar_secs) <= anchor_sec)
        .map(|b| b.close)
}

/// HTTPS-Leser für `/info`.
#[derive(Clone)]
pub struct InfoApi {
    agent: ureq::Agent,
    url: String,
}

impl InfoApi {
    pub fn new() -> InfoApi {
        InfoApi::with_url(INFO_URL)
    }

    pub fn with_url(url: impl Into<String>) -> InfoApi {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .user_agent("kerzen-watch/0.1")
            .tls_config(tls_config())
            .build();
        InfoApi {
            agent: config.into(),
            url: url.into(),
        }
    }

    fn post(&self, body: &Value) -> Result<String, HlError> {
        let mut resp = self
            .agent
            .post(&self.url)
            .send_json(body)
            .map_err(|e| HlError::Http(e.to_string()))?;
        resp.body_mut()
            .read_to_string()
            .map_err(|e| HlError::Http(e.to_string()))
    }
}

impl Default for InfoApi {
    fn default() -> InfoApi {
        InfoApi::new()
    }
}

impl MarketDataSource for InfoApi {
    fn active_coins(&self) -> Result<Vec<String>, HlError> {
        let text = self.post(&wire::all_perp_metas_body())?;
        wire::parse_active_coins(&text).map_err(HlError::Parse)
    }

    fn candle_snapshot(
        &self,
        coin: &str,
        interval: &str,
        start_sec: i64,
        end_sec: i64,
    ) -> Result<Vec<Bar>, HlError> {
        if end_sec <= start_sec {
            return Ok(Vec::new());
        }
        let step_secs = wire::interval_seconds(interval)
            .map(|s| s.saturating_mul(MAX_BARS_PER_CHUNK))
            .unwrap_or(end_sec - start_sec);
        let mut all: Vec<Bar> = Vec::new();
        let mut cursor = start_sec;
        while cursor < end_sec {
            let next = cursor.saturating_add(step_secs).min(end_sec);
            let start_ms = cursor.saturating_mul(1000);
            let end_ms = next.saturating_mul(1000);
            let body = wire::candle_snapshot_body(coin, interval, start_ms, end_ms);
            let text = self.post(&body)?;
            let chunk = wire::parse_candles(&text).map_err(HlError::Parse)?;
            all.extend(chunk);
            if next <= cursor {
                break;
            }
            cursor = next;
        }
        all.sort_by_key(|b| b.time);
        let mut deduped: Vec<Bar> = Vec::with_capacity(all.len());
        for bar in all {
            match deduped.last_mut() {
                Some(last) if last.time == bar.time => *last = bar,
                _ => deduped.push(bar),
            }
        }
        Ok(deduped)
    }

    fn anchor_price(&self, coin: &str, anchor_sec: i64) -> Result<Option<f64>, HlError> {
        let m1 = self.candle_snapshot(
            coin,
            "1m",
            anchor_sec.saturating_sub(ANCHOR_M1_LOOKBACK_SECS),
            anchor_sec,
        )?;
        if let Some(close) = last_completed_close(&m1, 60, anchor_sec) {
            return Ok(Some(close));
        }
        let h1 = self.candle_snapshot(
            coin,
            "1h",
            anchor_sec.saturating_sub(ANCHOR_H1_LOOKBACK_SECS),
            anchor_sec,
        )?;
        Ok(last_completed_close(&h1, 3600, anchor_sec))
    }

    fn all_mids(&self, dex: Option<&str>) -> Result<HashMap<String, f64>, HlError> {
        let text = self.post(&wire::all_mids_body(dex))?;
        wire::parse_all_mids(&text).map_err(HlError::Parse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_anchor_skips_incomplete_hourly_candle_spanning_anchor() {
        let anchor = 1_796_000_000 + 900; // :15 nach der vollen Stunde
        let h1 = vec![
            Bar {
                time: 1_796_000_000 - 3600,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            },
            Bar {
                time: 1_796_000_000, // endet erst 45 min nach anchor!
                open: 100.5,
                high: 105.0,
                low: 100.0,
                close: 104.0,
                volume: 0.0,
            },
        ];
        assert_eq!(last_completed_close(&h1, 3600, anchor), Some(100.5));
        assert_eq!(
            last_completed_close(&h1, 3600, 1_796_000_000 + 3600),
            Some(104.0)
        );
    }
}
