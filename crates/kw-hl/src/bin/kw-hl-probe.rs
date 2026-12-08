//! `kw-hl-probe`: Nur lesende Probe gegen die öffentliche Hyperliquid-API
//! (HIP-3-Märkte, Symbol-Matching, Freitagsanker und implizite Wochenendkerzen).

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use jiff::Timestamp;
use jiff::civil::{Time, Weekday};
use jiff::tz::TimeZone;
use kw_core::weekend::{
    Anchor, MatchKind, WeekendWindow, anchor_time_of, hl_interval, match_instrument,
    transform_weekend_bars, weekend_window,
};
use kw_core::{Bar, BarSize, Instrument, InstrumentKind, Tick};
use kw_hl::api::{InfoApi, MarketDataSource, WS_URL};
use kw_hl::wire::WsSub;
use kw_hl::ws::WsConn;

#[derive(Parser)]
#[command(
    name = "kw-hl-probe",
    about = "Nur lesende Probe gegen die Hyperliquid-API (HIP-3) für den Wochenendhandel"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Lädt `allPerpMetas` und zeigt aktive DEXes sowie Beispiel-Zuordnungen.
    Markets,
    /// Berechnet Freitagsanker, Basis und implizite Wochenendkerzen für ein Symbol.
    Weekend {
        /// IB-Symbol, etwa ES, NQ, SPY, QQQ, NVDA, GC, CL, 6E, 6J.
        symbol: String,
        /// Kerzengröße: 1m, 5m, 15m, 30m, 1h, 4h, 1d.
        bar_size: BarSize,
        /// IB-Freitagsschluss für die Basisrechnung (z. B. 6050).
        #[arg(long)]
        ib_close: f64,
        /// Optionaler Referenzzeitpunkt in ISO-UTC (Standard: aktuelles oder letztes Wochenende).
        #[arg(long)]
        at: Option<String>,
        /// Optional: so viele Sekunden live am WebSocket mithören.
        #[arg(long, default_value_t = 0)]
        ws_secs: u64,
    },
}

fn sample_instrument(symbol: &str) -> Instrument {
    let up = symbol.trim().to_ascii_uppercase();
    let (kind, trading_class, min_tick, tz) = match up.as_str() {
        "ES" | "MES" | "NQ" | "MNQ" | "RTY" | "M2K" | "YM" | "MYM" => {
            (InstrumentKind::Future, up.as_str(), 0.25, "US/Central")
        }
        "VX" => (InstrumentKind::Future, "VX", 0.05, "US/Central"),
        "ZN" => (InstrumentKind::Future, "ZN", 1.0 / 64.0, "US/Central"),
        "GC" | "MGC" => (InstrumentKind::Future, up.as_str(), 0.1, "US/Eastern"),
        "SI" | "SIL" => (InstrumentKind::Future, up.as_str(), 0.005, "US/Eastern"),
        "CL" | "MCL" | "BZ" | "NG" | "HG" | "PL" | "PA" | "HO" => {
            (InstrumentKind::Future, up.as_str(), 0.01, "US/Eastern")
        }
        "6E" | "EUR" => (InstrumentKind::Future, "6E", 0.00005, "US/Central"),
        "6B" | "GBP" => (InstrumentKind::Future, "6B", 0.0001, "US/Central"),
        "6J" | "JPY" => (InstrumentKind::Future, "6J", 0.0000005, "US/Central"),
        "SPX" | "XSP" | "NDX" | "RUT" | "VIX" => {
            (InstrumentKind::Index, up.as_str(), 0.01, "US/Eastern")
        }
        _ => (InstrumentKind::Stock, up.as_str(), 0.01, "US/Eastern"),
    };
    let trading_class = trading_class.to_owned();
    let ib_symbol = match up.as_str() {
        "6E" => "EUR",
        "6B" => "GBP",
        "6J" => "JPY",
        other => other,
    }
    .to_owned();
    Instrument {
        con_id: 1,
        kind,
        symbol: ib_symbol,
        local_symbol: up,
        exchange: if kind == InstrumentKind::Future {
            "CME".into()
        } else {
            "SMART".into()
        },
        primary_exchange: None,
        trading_class,
        currency: "USD".into(),
        multiplier: None,
        min_tick,
        time_zone: tz.into(),
        contract_month: None,
        last_trade_date: None,
        liquid_hours: None,
        trading_hours: None,
    }
}

fn most_recent_weekend(kind: InstrumentKind, now: Timestamp) -> WeekendWindow {
    if let Some(w) = weekend_window(kind, "USD", now) {
        return w;
    }
    let tz = TimeZone::get("America/New_York").unwrap();
    let mut day = tz.to_datetime(now).date();
    while day.weekday() != Weekday::Saturday {
        day = day.yesterday().unwrap();
    }
    let sat = day
        .to_datetime(Time::new(12, 0, 0, 0).unwrap())
        .to_zoned_datetime(tz)
        .unwrap()
        .timestamp();
    weekend_window(kind, "USD", sat).expect("Samstag liegt im Wochenendfenster")
}

fn run_markets() -> ExitCode {
    let api = InfoApi::new();
    let coins = match api.active_coins() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Fehler: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut by_dex: BTreeMap<&str, usize> = BTreeMap::new();
    for c in &coins {
        let dex = c.split_once(':').map_or("(main)", |(d, _)| d);
        *by_dex.entry(dex).or_default() += 1;
    }
    println!("Aktive Hyperliquid-Perps: {}", coins.len());
    for (dex, count) in by_dex {
        println!("  {dex:10} {count} aktive Coins");
    }
    println!("\nBeispiel-Matching (IB → Hyperliquid):");
    for (label, inst) in [
        ("ES (FUT)", sample_instrument("ES")),
        ("MES (FUT)", sample_instrument("MES")),
        ("NQ (FUT)", sample_instrument("NQ")),
        ("RTY (FUT)", sample_instrument("RTY")),
        ("VX (FUT)", sample_instrument("VX")),
        ("YM (FUT)", sample_instrument("YM")),
        ("ZN (FUT)", sample_instrument("ZN")),
        ("GC (FUT)", sample_instrument("GC")),
        ("CL (FUT)", sample_instrument("CL")),
        ("6E (FUT)", sample_instrument("6E")),
        ("6J (FUT)", sample_instrument("6J")),
        ("SPX (IND)", sample_instrument("SPX")),
        ("SPY (ETF)", sample_instrument("SPY")),
        ("QQQ (ETF)", sample_instrument("QQQ")),
        ("NVDA (STK)", sample_instrument("NVDA")),
        ("AAPL (STK)", sample_instrument("AAPL")),
        ("MELI (STK)", sample_instrument("MELI")),
        (
            "CL (STK)",
            Instrument {
                kind: InstrumentKind::Stock,
                symbol: "CL".into(),
                trading_class: "CL".into(),
                ..sample_instrument("SPY")
            },
        ),
        (
            "GOLD (STK)",
            Instrument {
                kind: InstrumentKind::Stock,
                symbol: "GOLD".into(),
                trading_class: "GOLD".into(),
                ..sample_instrument("SPY")
            },
        ),
    ] {
        match match_instrument(&inst, &coins) {
            Some(m) => println!(
                "  {label:12} → {:14} ({:?}{})",
                m.coin,
                m.kind,
                if m.inverted { ", invertiert" } else { "" }
            ),
            None => println!("  {label:12} → — (kein aktives Pendant)"),
        }
    }
    ExitCode::SUCCESS
}

fn run_weekend(
    symbol: &str,
    bar_size: BarSize,
    ib_close: f64,
    at: Option<&str>,
    ws_secs: u64,
) -> ExitCode {
    let inst = sample_instrument(symbol);
    let now = match at {
        Some(text) => match text.parse::<Timestamp>() {
            Ok(t) => t,
            Err(e) => {
                eprintln!("--at ungültig: {e}");
                return ExitCode::from(2);
            }
        },
        None => Timestamp::now(),
    };
    let window = most_recent_weekend(inst.kind, now);
    let api = InfoApi::new();
    let coins = match api.active_coins() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Fehler bei allPerpMetas: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(matched) = match_instrument(&inst, &coins) else {
        println!("{symbol}: kein aktives Hyperliquid-Pendant gefunden.");
        return ExitCode::SUCCESS;
    };
    let Some(interval) = hl_interval(bar_size) else {
        println!("{bar_size}: keine Wochenendkerzen für diese Kerzengröße.");
        return ExitCode::SUCCESS;
    };
    let fake_last_ib = Bar {
        time: window.start - bar_size.seconds().min(3600),
        open: ib_close,
        high: ib_close,
        low: ib_close,
        close: ib_close,
        volume: 0.0,
    };
    let tz = inst.exchange_time_zone().unwrap_or(TimeZone::UTC);
    let Some(anchor_time) = anchor_time_of(
        &fake_last_ib,
        bar_size,
        inst.kind,
        &inst.currency,
        &tz,
        Some(window.start),
        window,
    ) else {
        eprintln!("Ankerzeit nicht bestimmbar");
        return ExitCode::FAILURE;
    };
    let hl_anchor = match api.anchor_price(&matched.coin, anchor_time) {
        Ok(Some(p)) => p,
        Ok(None) => {
            eprintln!(
                "Kein Hyperliquid-Anker für {} bei {anchor_time}",
                matched.coin
            );
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("Fehler beim Anker: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(anchor) = Anchor::new(anchor_time, ib_close, hl_anchor, matched.inverted) else {
        eprintln!("Ungültige Ankerpreise");
        return ExitCode::FAILURE;
    };
    if !anchor.sanity_check(matched.kind) {
        eprintln!(
            "Basis-Prüfung fehlgeschlagen: IB {} vs HL {} ({:?})",
            ib_close, hl_anchor, matched.kind
        );
        return ExitCode::FAILURE;
    }
    let end_sec = now.as_second().min(window.end);
    let raw = match api.candle_snapshot(&matched.coin, interval, anchor_time, end_sec) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("Fehler bei candleSnapshot: {e}");
            return ExitCode::FAILURE;
        }
    };
    let decimals = Tick::of(inst.min_tick).map_or(2, |t| t.decimals());
    let implied = transform_weekend_bars(
        anchor,
        bar_size,
        &tz,
        fake_last_ib.time,
        window,
        &raw,
        decimals,
    );
    println!(
        "{} ({:?}) → {} ({:?}{})",
        inst.local_symbol,
        inst.kind,
        matched.coin,
        matched.kind,
        if matched.inverted { ", invertiert" } else { "" }
    );
    println!(
        "Fenster: {} bis {}",
        Timestamp::from_second(window.start).unwrap(),
        Timestamp::from_second(window.end).unwrap()
    );
    println!(
        "Anker @ {}: IB = {ib_close}, HL = {hl_anchor}{}",
        Timestamp::from_second(anchor_time).unwrap(),
        match (matched.kind, anchor.basis_percent()) {
            (MatchKind::Direct | MatchKind::Future, Some(b)) => format!(" (Basis {b:+.2}%)"),
            _ => String::new(),
        }
    );
    println!(
        "Rohkerzen ({interval}): {}, implizite Kerzen ({bar_size}): {}",
        raw.len(),
        implied.len()
    );
    for (tag, slice) in [
        ("Anfang", &implied[..implied.len().min(3)]),
        ("Ende", &implied[implied.len().saturating_sub(3)..]),
    ] {
        println!("  {tag}:");
        for b in slice {
            println!(
                "    {}  O={} H={} L={} C={}",
                Timestamp::from_second(b.time).unwrap(),
                b.open,
                b.high,
                b.low,
                b.close
            );
        }
    }
    if ws_secs > 0 {
        println!("\nVerbinde WebSocket für {ws_secs} s …");
        match WsConn::connect(WS_URL) {
            Ok(mut conn) => {
                let mut subs = std::collections::BTreeSet::new();
                subs.insert(WsSub::Candle {
                    coin: matched.coin.clone(),
                    interval: interval.to_owned(),
                });
                subs.insert(WsSub::AllMids {
                    dex: matched.dex.clone(),
                });
                if let Err(e) = conn.sync_subscriptions(&subs) {
                    eprintln!("Abo fehlgeschlagen: {e}");
                    return ExitCode::FAILURE;
                }
                let end = Instant::now() + Duration::from_secs(ws_secs);
                let (mut candles, mut mids, mut errors, mut other) = (0u32, 0u32, 0u32, 0u32);
                let mut ws_failed = false;
                while Instant::now() < end {
                    match conn.poll() {
                        Ok(Some(msg)) => match msg {
                            kw_hl::wire::WsMessage::Candle {
                                coin,
                                interval,
                                bar,
                            } => {
                                candles += 1;
                                if candles <= 3 {
                                    println!("  WS Candle #{candles}: {coin} {interval} {bar:?}");
                                }
                            }
                            kw_hl::wire::WsMessage::AllMids(map) => {
                                mids += 1;
                                if mids <= 2 {
                                    let sample = map.get(&matched.coin).copied();
                                    println!(
                                        "  WS AllMids #{mids}: {} Coins ({} = {:?})",
                                        map.len(),
                                        matched.coin,
                                        sample
                                    );
                                }
                            }
                            kw_hl::wire::WsMessage::Error(e) => {
                                errors += 1;
                                ws_failed = true;
                                eprintln!("  WS Fehler #{errors}: {e}");
                            }
                            _ => other += 1,
                        },
                        Ok(None) => {}
                        Err(e) => {
                            ws_failed = true;
                            eprintln!("WS-Fehler: {e}");
                            break;
                        }
                    }
                }
                println!(
                    "WebSocket: {candles} Kerzen, {mids} AllMids, {errors} Fehler, {other} sonstige."
                );
                conn.close();
                if ws_failed {
                    return ExitCode::FAILURE;
                }
            }
            Err(e) => {
                eprintln!("WebSocket fehlgeschlagen: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Markets => run_markets(),
        Command::Weekend {
            symbol,
            bar_size,
            ib_close,
            at,
            ws_secs,
        } => run_weekend(&symbol, bar_size, ib_close, at.as_deref(), ws_secs),
    }
}
