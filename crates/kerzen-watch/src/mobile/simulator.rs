//! Lokaler Integrationstest mit den Debug-Apps im Simulator. Niemals eine
//! TWS-Verbindung, Tailscale-Freigabe oder Benutzerdatei öffnen.
use super::*;
use crate::{chart::Chart, live::Live};
use kw_core::InstrumentKind;
use kw_ib::cache::{SeriesHours, SeriesKey};
use kw_ib::prefetch::market::{Data, Update};
use kw_ib::quotes::{Quote, QuoteRow, QuoteStatus};
use std::net::{Ipv4Addr, TcpListener};
use std::time::{Duration, Instant};

fn pane(symbol: &str, interval: BarSize, index: usize) -> Pane {
    let price = |k: f64| {
        let v = 125.0
            + index as f64 * 24.0
            + (k * 0.051 + index as f64).sin() * 6.0
            + (k * 0.197).sin() * 1.8
            + (k * 1.92).sin() * 0.76
            + k * 0.04;
        (v * 100.0).round() / 100.0
    };
    let seconds = interval.seconds();
    let end = Timestamp::now().as_second() / seconds * seconds;
    let bars = (0..365)
        .map(|k| {
            let open = price(k as f64 - 1.0);
            let close = price(k as f64);
            Bar {
                time: end - (364 - k) * seconds,
                open,
                close,
                high: (open.max(close) * 100. + 25.).round() / 100.,
                low: (open.min(close) * 100. - 38.).round() / 100.,
                volume: ((k * 71) % 320 + 12) as f64,
            }
        })
        .collect();
    let chart = Chart {
        title: "Testdaten".into(),
        bars,
        bar_size: interval,
        min_tick: 0.01,
        time_zone: kw_core::tz::exchange_zone("US/Eastern").unwrap(),
        kind: InstrumentKind::Stock,
    };
    let mut p = Pane::new(
        index as u64,
        chart,
        Some(Live::new(symbol, interval, None)),
        kw_render::metrics(),
    );
    p.set_indicators(&[Indicator::Sma(20), Indicator::Rsi(14)]);
    p
}

/// Betriebsart aus dem Inhalt der Markierungsdatei. Leer heißt Normalbetrieb.
/// Der Test im Simulator schreibt sie um, weil die Schnittstelle nur liest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Normal,
    /// Mit `OMIKRON`, das nur im Depot steht.
    Depot,
    /// Der Mac ist neu gestartet und hat noch keine Positionen.
    Waiting,
    /// Dieses Gerät trennen. Danach leert der Testserver die Datei.
    Revoke(usize),
}

impl Mode {
    fn parse(text: &str) -> Self {
        let text = text.trim();
        match text {
            "depot" => Self::Depot,
            "depot-wartet" => Self::Waiting,
            _ => text
                .strip_prefix("trennen ")
                .and_then(|n| n.parse().ok())
                .map_or(Self::Normal, Self::Revoke),
        }
    }
}

pub(super) fn example(query: &Query) -> Snapshot {
    example_in(query, Mode::Normal)
}

fn example_in(query: &Query, mode: Mode) -> Snapshot {
    let mut list = Watchlist::parse(
        "[Testdaten]\nALFA\nBETA\nGAMMA\nDELTA\nEPSILON\n[Weitere]\nTAU\nZETA\nETA\nOMEGA\n[Raster]\nIOTA\nKAPPA\nLAMBDA\nMU\nNU\nXI\nRHO\nSIGMA\nTHETA\nPHI\nPSI\n",
    );
    let mut keys: Vec<String> = list.items().iter().map(|item| item.word()).collect();
    if mode == Mode::Depot {
        keys.push("OMIKRON".into());
    }
    let mut rows = vec![];
    for (i, key) in keys.iter().enumerate() {
        let p = pane(key, BarSize::M5, i);
        let con_id = 100 + i as i64;
        let price = p.chart.bars.last().unwrap().close;
        rows.push(QuoteRow {
            key: key.clone(),
            con_id: Some(con_id),
            quote: Quote {
                last: Some(price),
                close: Some(price + if i % 2 == 0 { -2. } else { 1. }),
            },
            min_tick: Some(0.01),
            status: QuoteStatus::Live,
            stale: i == 6,
            delayed: i == 4,
            premarket: false,
            name: None,
            unknown: false,
            last_ticks: vec![],
            generation: 1,
        });
        for data in [
            Data::Session(p.chart.bars[279..].iter().map(|b| b.close).collect()),
            Data::Daily([
                Some(price - 3.),
                Some(price + 4.),
                Some(price - 24.),
                Some(price + 10.),
            ]),
        ] {
            list.update_stats(Update {
                key: key.clone(),
                series: SeriesKey {
                    con_id,
                    bar_size: BarSize::M5,
                    hours: SeriesHours::Regular,
                    continuous: false,
                },
                epoch: 0,
                data,
            });
        }
    }
    list.set_quotes(rows);
    if mode != Mode::Waiting {
        let held = ["ALFA", "GAMMA", "OMIKRON"].map(|name| kw_core::holdings::DepotTarget {
            currency: None,
            label: name.to_owned(),
            key: kw_core::holdings::DepotKey::Symbol(name.into()),
            con_id: None,
        });
        list.set_depot(&held[..if mode == Mode::Depot { 3 } else { 2 }]);
    }
    let primary = pane("ALFA", BarSize::M5, 0);
    let (mut output, requested) = overview(&list, [&primary].into_iter(), query);
    for item in requested {
        let Some(interval) = query.interval else {
            continue;
        };
        let index = keys.iter().position(|k| *k == item.word()).unwrap();
        let p = pane(&item.symbol, interval, index);
        let mut series = Series::from_pane(&item, &p, query.compact || !query.grid.is_empty());
        series.status = "Testdaten".to_owned();
        if query.grid.is_empty() {
            output.attach_chart(&item, series);
        } else {
            output.attach_tile(&item, series);
        }
    }
    output
}

#[test]
#[ignore = "Interaktiver Test mit Apple-Simulatoren, nur mit KW_SIMULATOR_TEST"]
fn mobile_simulator() {
    let Some(flag) = std::env::var_os("KW_SIMULATOR_TEST").map(std::path::PathBuf::from) else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let auth = auth::Access::new(temp.path().join("test.json"), "simulator");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 39182)).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let server = server::Server::start(listener, auth, move |event| {
        let _ = tx.send(event);
    })
    .unwrap();
    let end = Instant::now() + Duration::from_secs(1800);
    while flag.exists() && Instant::now() < end {
        let mode = Mode::parse(&std::fs::read_to_string(&flag).unwrap_or_default());
        if let Mode::Revoke(number) = mode {
            server.access.lock().unwrap().revoke(number).unwrap();
            std::fs::write(&flag, "").unwrap();
            println!("Simulator · Gerät {number} getrennt");
        }
        {
            let mut auth = server.access.lock().unwrap();
            let now = Instant::now();
            if auth.challenge(now).is_none() {
                auth.issue(now).unwrap();
                println!(
                    "Simulator · simulator.test.ts.net · {}",
                    auth.challenge(now).unwrap().0
                );
            }
        }
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(server::Event::Read(query, reply)) => {
                let _ = reply.send(example_in(&query, mode));
            }
            Ok(server::Event::PairingChanged) => {
                let mut auth = server.access.lock().unwrap();
                if auth.count() == 1 && !auth.shares_depot() {
                    auth.toggle_depot_for(1).unwrap();
                }
            }
            Err(_) => {}
        }
    }
}
