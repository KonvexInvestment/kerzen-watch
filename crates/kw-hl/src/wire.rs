//! JSON-Nachrichten der öffentlichen Hyperliquid-API (`/info` und WebSocket),
//! rein und ohne Netz testbar.

use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use kw_core::Bar;
use serde::Deserialize;
use serde_json::{Value, json};

/// Abonnement auf dem öffentlichen Hyperliquid-WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WsSub {
    /// Laufende Kerzen eines Coins (Haupt-DEX `"BTC"` oder HIP-3 `"xyz:SP500"`).
    Candle { coin: String, interval: String },
    /// Aktuelle Mid-Preise einer DEX (`None`: Haupt-DEX, `Some("xyz")`: HIP-3).
    AllMids { dex: Option<String> },
}

/// Ausgewertete Nachricht vom Hyperliquid-WebSocket.
#[derive(Debug, Clone, PartialEq)]
pub enum WsMessage {
    Candle {
        coin: String,
        interval: String,
        bar: Bar,
    },
    AllMids(HashMap<String, f64>),
    Pong,
    Error(String),
    Ignored,
}

/// Anfrage für alle Perp-DEXes (Haupt-DEX plus alle HIP-3-DEXes).
pub fn all_perp_metas_body() -> Value {
    json!({ "type": "allPerpMetas" })
}

/// Anfrage für aktuelle Mid-Preise einer DEX (`None`: Haupt-DEX).
pub fn all_mids_body(dex: Option<&str>) -> Value {
    match dex {
        Some(d) if !d.is_empty() => json!({ "type": "allMids", "dex": d }),
        _ => json!({ "type": "allMids" }),
    }
}

/// Anfrage für historische Kerzen (`start_ms` und `end_ms` in Unix-Millisekunden).
pub fn candle_snapshot_body(coin: &str, interval: &str, start_ms: i64, end_ms: i64) -> Value {
    json!({
        "type": "candleSnapshot",
        "req": {
            "coin": coin,
            "interval": interval,
            "startTime": start_ms,
            "endTime": end_ms,
        }
    })
}

/// WebSocket-An- oder Abmeldung (`method`: `"subscribe"` oder `"unsubscribe"`).
pub fn ws_sub_message(method: &str, sub: &WsSub) -> String {
    let payload = match sub {
        WsSub::Candle { coin, interval } => json!({
            "method": method,
            "subscription": {
                "type": "candle",
                "coin": coin,
                "interval": interval,
            }
        }),
        WsSub::AllMids { dex: Some(dex) } if !dex.is_empty() => json!({
            "method": method,
            "subscription": {
                "type": "allMids",
                "dex": dex,
            }
        }),
        WsSub::AllMids { .. } => json!({
            "method": method,
            "subscription": {
                "type": "allMids",
            }
        }),
    };
    payload.to_string()
}

/// Lebenszeichen für den Hyperliquid-WebSocket (alle ~30 s nötig).
pub fn ws_ping() -> &'static str {
    r#"{"method":"ping"}"#
}

#[derive(Deserialize)]
struct PerpMeta {
    #[serde(default)]
    universe: Vec<PerpAsset>,
}

#[derive(Deserialize)]
struct PerpAsset {
    name: String,
    #[serde(default, rename = "isDelisted")]
    is_delisted: bool,
}

/// Liest die Antwort von `allPerpMetas` und behält nur aktive (nicht
/// delistete) Coins ohne Doppelte.
pub fn parse_active_coins(text: &str) -> Result<Vec<String>, String> {
    let metas: Vec<PerpMeta> =
        serde_json::from_str(text).map_err(|e| format!("allPerpMetas ungültig: {e}"))?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for meta in metas {
        for asset in meta.universe {
            let name = asset.name.trim();
            if !asset.is_delisted && !name.is_empty() && seen.insert(name.to_owned()) {
                out.push(name.to_owned());
            }
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct RawCandle {
    t: i64,
    #[serde(default)]
    s: String,
    #[serde(default)]
    i: String,
    o: String,
    h: String,
    l: String,
    c: String,
}

fn raw_to_bar(raw: &RawCandle) -> Option<Bar> {
    if raw.t < 0 {
        return None;
    }
    let time = raw.t.div_euclid(1000);
    Timestamp::from_second(time).ok()?;
    let bar = Bar {
        time,
        open: raw.o.parse().ok()?,
        high: raw.h.parse().ok()?,
        low: raw.l.parse().ok()?,
        close: raw.c.parse().ok()?,
        volume: 0.0,
    };
    bar.validate().ok()?;
    Some(bar)
}

/// Liest die Antwort von `candleSnapshot`, verwirft ungültige Kerzen, sortiert
/// aufsteigend nach Zeit und behält bei doppelter Zeit die letzte Kerze.
pub fn parse_candles(text: &str) -> Result<Vec<Bar>, String> {
    let raw: Vec<RawCandle> =
        serde_json::from_str(text).map_err(|e| format!("candleSnapshot ungültig: {e}"))?;
    let mut bars: Vec<Bar> = raw.iter().filter_map(raw_to_bar).collect();
    bars.sort_by_key(|b| b.time);
    let mut deduped: Vec<Bar> = Vec::with_capacity(bars.len());
    for bar in bars {
        match deduped.last_mut() {
            Some(last) if last.time == bar.time => *last = bar,
            _ => deduped.push(bar),
        }
    }
    Ok(deduped)
}

/// Liest die Antwort von `allMids` (`{"xyz:SP500": "7328.95", ...}`).
/// Ungültige, nicht positive oder nicht endliche Einträge fallen weg.
pub fn parse_all_mids(text: &str) -> Result<HashMap<String, f64>, String> {
    let raw: HashMap<String, String> =
        serde_json::from_str(text).map_err(|e| format!("allMids ungültig: {e}"))?;
    Ok(parse_mids_map(raw))
}

fn parse_mids_map(raw: HashMap<String, String>) -> HashMap<String, f64> {
    raw.into_iter()
        .filter_map(|(coin, price)| {
            let p: f64 = price.parse().ok()?;
            (p.is_finite() && p > 0.0).then_some((coin, p))
        })
        .collect()
}

#[derive(Deserialize)]
struct WsEnvelope {
    channel: String,
    #[serde(default)]
    data: Value,
}

#[derive(Deserialize)]
struct WsMidsData {
    mids: HashMap<String, String>,
}

/// Liest eine eingehende Textnachricht des Hyperliquid-WebSockets.
pub fn parse_ws_message(text: &str) -> WsMessage {
    let Ok(env) = serde_json::from_str::<WsEnvelope>(text) else {
        return WsMessage::Ignored;
    };
    match env.channel.as_str() {
        "pong" => WsMessage::Pong,
        "candle" => match serde_json::from_value::<RawCandle>(env.data) {
            Ok(raw) => match raw_to_bar(&raw) {
                Some(bar) if !raw.s.is_empty() && !raw.i.is_empty() => WsMessage::Candle {
                    coin: raw.s,
                    interval: raw.i,
                    bar,
                },
                _ => WsMessage::Ignored,
            },
            Err(_) => WsMessage::Ignored,
        },
        "allMids" => match serde_json::from_value::<WsMidsData>(env.data) {
            Ok(data) => WsMessage::AllMids(parse_mids_map(data.mids)),
            Err(_) => WsMessage::Ignored,
        },
        "error" => {
            let msg = env
                .data
                .as_str()
                .map_or_else(|| env.data.to_string(), str::to_owned);
            WsMessage::Error(msg)
        }
        _ => WsMessage::Ignored,
    }
}

/// Länge eines Hyperliquid-Intervalls in Sekunden; `None` für unbekannte.
pub fn interval_seconds(interval: &str) -> Option<i64> {
    match interval {
        "1m" => Some(60),
        "3m" => Some(3 * 60),
        "5m" => Some(5 * 60),
        "15m" => Some(15 * 60),
        "30m" => Some(30 * 60),
        "1h" => Some(3600),
        "2h" => Some(2 * 3600),
        "4h" => Some(4 * 3600),
        "1d" => Some(86_400),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_coins_drops_delisted_and_duplicates() {
        let json = r#"[
            {"universe": [{"name": "BTC"}, {"name": "OLD", "isDelisted": true}]},
            {"universe": [{"name": "xyz:SP500"}, {"name": "xyz:VIX", "isDelisted": true}, {"name": "xyz:SP500"}]}
        ]"#;
        assert_eq!(parse_active_coins(json).unwrap(), ["BTC", "xyz:SP500"]);
    }

    #[test]
    fn candles_convert_ms_to_sec_validate_and_dedup() {
        let json = r#"[
            {"t": 1796000600000, "T": 1796000899999, "s": "xyz:SP500", "i": "5m", "o": "6010.0", "h": "6020.0", "l": "6005.0", "c": "6015.0"},
            {"t": 1796000300000, "T": 1796000599999, "s": "xyz:SP500", "i": "5m", "o": "6000.0", "h": "6012.0", "l": "5995.0", "c": "6010.0"},
            {"t": 1796000600000, "T": 1796000899999, "s": "xyz:SP500", "i": "5m", "o": "6010.0", "h": "6025.0", "l": "6005.0", "c": "6022.0"},
            {"t": 1796000900000, "T": 1796001199999, "s": "xyz:SP500", "i": "5m", "o": "0.0", "h": "10.0", "l": "0.0", "c": "5.0"}
        ]"#;
        let bars = parse_candles(json).unwrap();
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].time, 1_796_000_300);
        assert_eq!(bars[1].time, 1_796_000_600);
        assert_eq!(bars[1].close, 6022.0);
    }

    #[test]
    fn all_mids_and_ws_messages_parse_cleanly() {
        let mids = parse_all_mids(r#"{"xyz:SP500":"6000.5","BAD":"0","NAN":"NaN"}"#).unwrap();
        assert_eq!(mids.len(), 1);
        assert_eq!(mids.get("xyz:SP500"), Some(&6000.5));

        assert_eq!(parse_ws_message(r#"{"channel":"pong"}"#), WsMessage::Pong);
        assert_eq!(
            parse_ws_message(r#"{"channel":"subscriptionResponse","data":{}}"#),
            WsMessage::Ignored
        );
        let candle_msg = r#"{"channel":"candle","data":{"t":1796000300000,"T":1796000599999,"s":"xyz:SP500","i":"5m","o":"6000.0","h":"6005.0","l":"5990.0","c":"5995.0"}}"#;
        assert_eq!(
            parse_ws_message(candle_msg),
            WsMessage::Candle {
                coin: "xyz:SP500".into(),
                interval: "5m".into(),
                bar: Bar {
                    time: 1_796_000_300,
                    open: 6000.0,
                    high: 6005.0,
                    low: 5990.0,
                    close: 5995.0,
                    volume: 0.0,
                }
            }
        );
        let mids_msg = r#"{"channel":"allMids","data":{"mids":{"xyz:NVDA":"138.84"}}}"#;
        match parse_ws_message(mids_msg) {
            WsMessage::AllMids(map) => assert_eq!(map.get("xyz:NVDA"), Some(&138.84)),
            other => panic!("AllMids erwartet: {other:?}"),
        }
        assert_eq!(
            parse_ws_message(r#"{"channel":"error","data":"invalid coin"}"#),
            WsMessage::Error("invalid coin".into())
        );
    }

    #[test]
    fn ws_subscription_payloads_include_dex_only_for_hip3() {
        let hip3 = ws_sub_message(
            "subscribe",
            &WsSub::AllMids {
                dex: Some("xyz".into()),
            },
        );
        let v: Value = serde_json::from_str(&hip3).unwrap();
        assert_eq!(v["subscription"]["dex"], "xyz");

        let main = ws_sub_message("subscribe", &WsSub::AllMids { dex: None });
        let v: Value = serde_json::from_str(&main).unwrap();
        assert!(v["subscription"].get("dex").is_none());

        let candle = ws_sub_message(
            "unsubscribe",
            &WsSub::Candle {
                coin: "xyz:SP500".into(),
                interval: "5m".into(),
            },
        );
        let v: Value = serde_json::from_str(&candle).unwrap();
        assert_eq!(v["method"], "unsubscribe");
        assert_eq!(v["subscription"]["coin"], "xyz:SP500");
        assert_eq!(v["subscription"]["interval"], "5m");
    }
}
