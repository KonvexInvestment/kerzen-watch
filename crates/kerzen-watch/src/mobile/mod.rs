//! Lesemodell für die Apple-Geräte. Bewusste Positivliste: keine
//! Stückzahl, Einstand, GuV oder Kontodaten. Depot nur als Kursgruppe.
pub mod auth;
mod helper;
pub use helper::Helper;
pub mod server;
pub mod tailscale;

use crate::pane::Pane;
use crate::watchlist::{GroupId, Item, Slot, Watchlist};
use jiff::Timestamp;
use kw_core::{Bar, BarSize, Indicator, indicators::Place};
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub const MAX_GRID: usize = 16;

/// Die IDs stammen aus der freigegebenen Liste. JSON als einzelner
/// Query-Wert bewahrt auch Plus, Kommas und Schrägstriche in Formeln.
fn grid_ids<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<String>, D::Error> {
    use serde::de::Error;
    let ids: Vec<String> =
        serde_json::from_str(&String::deserialize(input)?).map_err(D::Error::custom)?;
    if !(1..=MAX_GRID).contains(&ids.len())
        || ids
            .iter()
            .enumerate()
            .any(|(i, id)| id.is_empty() || id.len() > 128 || ids[..i].contains(id))
    {
        return Err(D::Error::custom("Ungültiges TV-Raster"));
    }
    Ok(ids)
}

#[derive(Default, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub symbol: Option<String>,
    #[serde(default, deserialize_with = "grid_ids")]
    pub grid: Vec<String>,
    pub interval: Option<BarSize>,
    #[serde(default)]
    pub compact: bool,
    /// Nur der Server entscheidet anhand der Kopplung, nie die URL.
    #[serde(skip)]
    pub include_depot: bool,
    /// Ebenso die Gerätenummer. Nach ihr gibt der Mac beim Trennen die
    /// reservierten Reihen frei.
    #[serde(skip)]
    pub device: usize,
}

#[derive(Serialize, Debug)]
pub struct Snapshot {
    version: u8,
    at: i64,
    groups: Vec<Group>,
    rows: Vec<Row>,
    pub chart: Option<Series>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<DeviceInfo>,
    /// Für [`DeviceInfo::depot_pending`]; das Gerät trägt erst der Server ein.
    #[serde(skip)]
    depot_pending: bool,
    // Ein leeres Array signalisiert mobilen Geräten die Unterstützung für Raster.
    pub grid: Vec<Series>,
    pub note: Option<&'static str>,
}

#[derive(Serialize, Debug)]
struct DeviceInfo {
    number: usize,
    depot: bool,
    /// Das Gerät darf das Depot sehen, aber es ist seit dem Start noch nicht
    /// geladen. Die App behält dann Depot-Gruppe und Auswahl, statt
    /// die fehlende Gruppe für ein leeres Depot zu halten.
    #[serde(rename = "depotPending", skip_serializing_if = "std::ops::Not::not")]
    depot_pending: bool,
}

#[derive(Serialize, Debug)]
struct Group {
    title: String,
    symbols: Vec<String>,
}

#[derive(Serialize, Debug)]
struct Row {
    id: String,
    name: String,
    price: String,
    change: String,
    stale: bool,
    spark: Vec<f64>,
    performance: [Option<f64>; 4],
    open: Vec<BarSize>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    id: String,
    name: String,
    interval: BarSize,
    tick: f64,
    zone: String,
    status: String,
    extended: bool,
    continuous: bool,
    weekend_from: Option<i64>,
    bars: Vec<Bar>,
    studies: Vec<Study>,
}

#[derive(Serialize, Debug)]
struct Study {
    label: String,
    overlay: bool,
    lines: Vec<Vec<Option<f64>>>,
}

impl Snapshot {
    pub fn attach_chart(&mut self, item: &Item, series: Series) {
        self.chart = self.visible_series(item, series);
    }

    pub fn attach_tile(&mut self, item: &Item, series: Series) {
        if let Some(tile) = self.visible_series(item, series) {
            self.grid.push(tile);
        }
    }

    fn visible_series(&self, item: &Item, mut series: Series) -> Option<Series> {
        if item.is_contract() {
            let id = mobile_id(item);
            let row = self.rows.iter().find(|r| r.id == id)?;
            series.id = id;
            series.name.clone_from(&row.name);
            if series.status.contains(&item.symbol) {
                series.status = "Kurs wird geladen".into();
            }
        }
        Some(series)
    }
}

impl Series {
    pub fn from_pane(item: &Item, pane: &Pane, compact: bool) -> Self {
        let chart = &pane.chart;
        let start = chart
            .bars
            .len()
            .saturating_sub(if compact { 56 } else { 360 });
        let mut studies = vec![];
        if !compact {
            for out in pane.indicators.outputs() {
                // Keine verschobenen, geometrischen oder ereignisbasierten
                // Studien als gewöhnliche Preislinie interpretieren.
                if matches!(
                    out.indicator,
                    Indicator::Volume
                        | Indicator::VolumeProfile(_)
                        | Indicator::Ichimoku(..)
                        | Indicator::Pivots(..)
                        | Indicator::YearlyOpen
                        | Indicator::TdSequential
                        | Indicator::ParabolicSar(..)
                ) {
                    continue;
                }
                let lines: Vec<_> = out
                    .lines
                    .iter()
                    .filter(|line| line.len() == chart.bars.len())
                    .map(|line| {
                        line[start..]
                            .iter()
                            .map(|&v| v.is_finite().then(|| shortened(v)))
                            .collect()
                    })
                    .collect();
                if !lines.is_empty() {
                    studies.push(Study {
                        label: out.indicator.label(),
                        overlay: out.indicator.place() == Place::Price,
                        lines,
                    });
                }
            }
        }
        Self {
            id: item.word(),
            name: pane.display_name(),
            interval: pane.bar_size_effective(),
            tick: chart.min_tick,
            zone: chart.time_zone.iana_name().unwrap_or("UTC").to_owned(),
            status: pane.overlay_text().unwrap_or_else(|| {
                if chart.bars.is_empty() {
                    "keine Kerzen".to_owned()
                } else {
                    "live".to_owned()
                }
            }),
            extended: pane.is_stock_eth_active(),
            continuous: pane.continuous(),
            weekend_from: pane.live.as_ref().and_then(|l| l.weekend_from()),
            bars: chart.bars[start..].to_vec(),
            studies,
        }
    }
}

/// Kürzt einen Indikatorwert für die Übertragung auf acht geltende Ziffern,
/// mindestens vier Nachkommastellen. Geltende Ziffern statt fester Stellen,
/// weil Titel unter einem Dollar, Devisen und Formeln kleine Werte haben. In
/// der Linie ist die Abweichung (ein Zehnmillionstel des Werts) nicht zu sehen.
///
/// Der Rest wird abgeschnitten, und eine 0 oder 5 am Ende steigt dabei um
/// eins. Gewöhnliches Runden träfe manchmal genau die Mitte zwischen zwei
/// Anzeigestellen, und das Gerät zeigte beim Ablesen eine andere letzte
/// Ziffer als mit dem vollen Wert. Auf welcher Seite der Mitte der Wert liegt,
/// zeigt erst der Vergleich mit ihm selbst, denn schon das Produkt ist gerundet.
fn shortened(value: f64) -> f64 {
    // Zehnerpotenzen bis 10^22 sind als f64 exakt.
    let places = (7.0 - value.abs().log10().floor()).clamp(4.0, 22.0);
    let unit = 10f64.powi(places as i32);
    let mut digits = (value.abs() * unit).floor();
    if digits % 5.0 == 0.0 {
        let cut = digits / unit;
        if cut < value.abs() {
            digits += 1.0;
        } else if cut > value.abs() {
            digits -= 1.0;
        }
    }
    (digits / unit).copysign(value)
}

/// Ein stabiler Schlüssel hält mehrere Kontraktmonate auseinander. Die App
/// bekommt keine IB-Nummer und darf nur aktuell sichtbare Zeilen auswählen.
fn mobile_id(item: &Item) -> String {
    if !item.is_contract() {
        return item.word();
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, item.symbol.as_bytes());
    let mut id = String::from("depot:");
    use std::fmt::Write;
    for byte in &digest.as_ref()[..12] {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Auflösung über diese konkrete Liste statt Parsen eines fremden Tickers.
/// Auch eine zugeklappte Gruppe bleibt unterwegs verfügbar.
pub fn overview<'a>(
    list: &Watchlist,
    panes: impl Iterator<Item = &'a Pane>,
    query: &Query,
) -> (Snapshot, Vec<Item>) {
    let mut groups = vec![];
    let mut rows: Vec<Row> = vec![];
    // Eine Auflösung für alle Kacheln. Kein Symbol aus der Anfrage wird
    // selbst geparst oder ungeprüft an die Datenquelle weitergereicht.
    let mut selections: Vec<_> = query
        .symbol
        .iter()
        .chain(&query.grid)
        .map(|id| (id, None))
        .collect();
    let mut select = |id: &str, item: &Item| {
        if let Some((_, slot)) = selections.iter_mut().find(|(key, _)| *key == id) {
            *slot = Some(item.clone());
        }
    };
    let mut append_group = |title: &str, group: GroupId, indices: Vec<usize>| {
        let mut symbols = Vec::new();
        for k in indices {
            let slot = Slot::Item(group, k);
            let Some(item) = list.item_at(slot) else {
                continue;
            };
            if group != GroupId::Depot && item.has_contract() {
                continue;
            }
            let id = mobile_id(item);
            if rows.iter().any(|r| r.id == id) {
                symbols.push(id);
                continue;
            }
            let Some(row) = list.market_row(slot) else {
                continue;
            };
            select(&id, item);
            symbols.push(id.clone());
            rows.push(Row {
                id,
                name: row.label.symbol,
                price: row.label.price,
                change: row.label.change,
                stale: row.label.stale,
                spark: if query.compact {
                    vec![]
                } else {
                    downsample(row.spark, 36)
                },
                performance: row.extra.map(|v| v.map(shortened)),
                open: vec![],
            });
        }
        if !symbols.is_empty() {
            groups.push(Group {
                title: title.into(),
                symbols,
            });
        }
    };
    if query.include_depot {
        append_group(crate::watchlist::DEPOT, GroupId::Depot, list.depot_shown());
    }
    for (g, group) in list.groups().iter().enumerate() {
        append_group(
            &group.name,
            GroupId::User(g),
            (0..group.items.len()).collect(),
        );
    }
    let mut open = Vec::new();
    for pane in panes {
        let Some(item) = pane.current_item() else {
            continue;
        };
        let id = mobile_id(&item);
        if item.has_contract() && !(item.is_contract() && rows.iter().any(|r| r.id == id)) {
            continue;
        }
        select(&id, &item);
        let interval = pane.bar_size_effective();
        if !open.contains(&id) {
            open.push(id.clone());
        }
        if let Some(row) = rows.iter_mut().find(|r| r.id == id) {
            if !row.open.contains(&interval) {
                row.open.push(interval);
            }
        } else {
            let bars = &pane.chart.bars;
            let spark = if query.compact {
                vec![]
            } else {
                bars[bars.len().saturating_sub(36)..]
                    .iter()
                    .map(|b| b.close)
                    .collect()
            };
            rows.push(Row {
                id,
                name: item.key(),
                price: bars
                    .last()
                    .map(|b| pane.price_text_exact(b.close))
                    .unwrap_or_else(|| "…".into()),
                change: String::new(),
                stale: bars.is_empty()
                    || pane.live.as_ref().map_or_else(
                        || pane.overlay_text().is_some(),
                        |live| !live.is_live_or_weekend() && live.premarket().is_none(),
                    ),
                spark,
                performance: [None; 4],
                open: vec![interval],
            });
        }
    }
    if !open.is_empty() {
        groups.insert(
            usize::from(
                groups
                    .first()
                    .is_some_and(|g| g.title == crate::watchlist::DEPOT),
            ),
            Group {
                title: "Am Mac geöffnet".into(),
                symbols: open,
            },
        );
    }
    (
        Snapshot {
            version: 1,
            at: Timestamp::now().as_second(),
            groups,
            rows,
            chart: None,
            device: None,
            depot_pending: query.include_depot && !list.depot_loaded(Instant::now()),
            grid: Vec::new(),
            note: None,
        },
        selections
            .into_iter()
            .filter_map(|(_, item)| item)
            .collect(),
    )
}

fn downsample(values: &[f64], limit: usize) -> Vec<f64> {
    if values.len() <= limit {
        return values.to_vec();
    }
    (0..limit)
        .map(|k| values[k * (values.len() - 1) / (limit - 1)])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chart::Chart, live::Live};
    use kw_core::Change;

    #[test]
    fn only_listed_symbols_and_real_windows_no_portfolio_or_arbitrary_requests() {
        let list = Watchlist::parse("[Index] zu\nSPY\n=SPY/QQQ\n[Test]\nSPY\n");
        let (s, invalid) = overview(
            &list,
            std::iter::empty(),
            &Query {
                symbol: Some("QQQ".into()),
                ..Query::default()
            },
        );
        assert!(
            invalid.is_empty(),
            "Teil der Formel ist kein freigegebenes Symbol"
        );
        assert_eq!(s.rows.len(), 2);
        assert_eq!(s.groups[0].symbols, ["SPY", "=SPY/QQQ"]);
        assert_eq!(s.groups[1].symbols, ["SPY"]);
        let text = serde_json::to_string(&s).unwrap();
        for forbidden in [
            "Depot", "account", "held", "holdings", "con_id", "host", "password",
        ] {
            assert!(!text.contains(forbidden));
        }
        let (_, allowed) = overview(
            &list,
            std::iter::empty(),
            &Query {
                symbol: Some("=SPY/QQQ".into()),
                ..Query::default()
            },
        );
        assert_eq!(allowed[0].word(), "=SPY/QQQ");
    }

    #[test]
    fn series_use_the_last_bars_and_preserve_missing_indicator_samples() {
        let chart = Chart::synthetic();
        let live = Live::new("TEST", chart.bar_size, None);
        let mut pane = Pane::new(1, chart, Some(live), kw_render::metrics());
        pane.chart.bars.truncate(365);
        pane.data_changed(Change::Full);
        pane.set_indicators(&[Indicator::Sma(20), Indicator::Rsi(14)]);
        let item = Item::parse("TEST").unwrap();
        let s = Series::from_pane(&item, &pane, false);
        assert_eq!(s.bars, pane.chart.bars[5..]);
        assert_eq!(s.studies.len(), 2);
        assert!(s.studies[0].overlay);
        assert!(!s.studies[1].overlay);
        assert_eq!(s.studies[0].lines[0].len(), 360);
        assert_eq!(s.studies[0].lines[0][0], None);
        assert!(s.studies[0].lines[0][14].is_some());
        let watch = Series::from_pane(&item, &pane, true);
        assert_eq!(watch.bars, pane.chart.bars[309..]);
        assert!(watch.studies.is_empty());
    }

    #[test]
    fn shortened_indicator_values_read_the_same_on_the_device() {
        let mut values = vec![
            0.0,
            540.12,
            540.125,
            540.135,
            540.1249999999,
            1.234_999_999_9,
            99.999_999_999_9,
            112.515_625,
            1_234_567_890.0,
            123_456_789.015,
            // Tagesänderung knapp über und unter der Mitte.
            (42.89 / 40.0 - 1.0) * 100.0,
            7.225_f64.next_up(),
            7.225_f64.next_down(),
        ];
        // Aktien, Cent-Werte, Devisen, Yen-Future, Index, Volumensummen.
        for base in [
            540.12, 0.0231, 0.4567, 1.08345, 0.0064125, 45_123.4, 7.3e9, 3.2e-7,
        ] {
            values.extend((1..400).map(|k| base * (1.0 + f64::from(k).sqrt() / 97.0)));
        }
        for v in values.iter().flat_map(|&v| [v, -v]) {
            let short = shortened(v);
            assert!(
                (short - v).abs() <= (v.abs() * 1e-7).max(1e-22),
                "{v} → {short}"
            );
            let digits = short.abs().to_string();
            let digits = digits.trim_start_matches(['0', '.']).len();
            // Ganze Volumensummen behalten alle Stellen vor dem Komma.
            assert!(digits <= 9 || v.abs() >= 1e4, "{v} → {short}");
            // Zwei Stellen in der Ableseliste, sonst das Format des Ticks.
            let places = (7.0 - v.abs().log10().floor()).clamp(4.0, 22.0) as usize;
            for n in 0..places {
                assert_eq!(format!("{short:.n$}"), format!("{v:.n$}"), "{v} → {short}");
            }
        }
    }

    #[test]
    fn a_depot_is_pending_only_until_the_first_report_and_only_for_shared_devices() {
        let mut list = Watchlist::parse("[Test]\nALFA\n");
        let pending = |list: &Watchlist, include_depot| {
            let query = Query {
                include_depot,
                ..Query::default()
            };
            overview(list, std::iter::empty(), &query).0.depot_pending
        };
        assert!(pending(&list, true));
        assert!(!pending(&list, false));
        // Gemeldet und leer heißt geladen: keine Positionen.
        list.set_depot(&[]);
        assert!(!pending(&list, true));
        assert!(!pending(&list, false));
        // Der Basiswert einer Option fehlt noch, also auch ihre Zeile.
        list.set_depot_incomplete(true);
        assert!(pending(&list, true));
        assert!(!pending(&list, false));
        assert!(list.depot_loaded(Instant::now() + crate::watchlist::DEPOT_LOOKUP));
        list.set_depot_incomplete(false);
        assert!(!pending(&list, true));
        // Eine Option auf die Aktie `ES` bekommt ihre Zeile erst mit der Nummer.
        let mut target = kw_core::holdings::DepotTarget {
            currency: None,
            key: kw_core::holdings::DepotKey::Symbol("ES".into()),
            label: "ES".into(),
            con_id: None,
        };
        list.set_depot(std::slice::from_ref(&target));
        assert!(pending(&list, true));
        target.con_id = Some(1);
        list.set_depot(&[target]);
        assert!(!pending(&list, true));
    }

    #[test]
    fn depot_first_reuses_quotes_and_resolves_only_visible_contracts() {
        use kw_core::holdings::{DepotKey, DepotTarget};
        let mut list = Watchlist::parse("[Depot] zu\n[Test]\nALFA\nBETA\n");
        list.set_depot(&[
            DepotTarget {
                currency: None,
                key: DepotKey::Symbol("ALFA".into()),
                label: "ALFA".into(),
                con_id: None,
            },
            DepotTarget {
                currency: None,
                key: DepotKey::Contract(12345678),
                label: "ES".into(),
                con_id: Some(12345678),
            },
        ]);
        let mut query = Query {
            include_depot: true,
            ..Default::default()
        };
        let (s, _) = overview(&list, std::iter::empty(), &query);
        assert_eq!(s.groups[0].title, "Depot");
        assert_eq!(s.rows.len(), 3);
        assert_eq!(s.groups[1].symbols, ["ALFA", "BETA"]);
        let id = s.groups[0].symbols[1].clone();
        assert!(id.starts_with("depot:"));
        query.symbol = Some(id.clone());
        let (mut series, item) = overview(&list, std::iter::empty(), &query);
        let item = item.into_iter().next().unwrap();
        assert_eq!(item.symbol, "#12345678");
        let live = Live::new(&item.symbol, BarSize::M5, None);
        let pane = Pane::new(1, live.empty_chart(), Some(live), kw_render::metrics());
        series.attach_chart(&item, Series::from_pane(&item, &pane, true));
        assert_eq!(series.chart.as_ref().unwrap().id, id);
        assert!(
            !serde_json::to_string(&series)
                .unwrap()
                .contains("#12345678")
        );
        query.include_depot = false;
        assert!(overview(&list, [&pane].into_iter(), &query).1.is_empty());
        list.set_depot(&[]);
        query.include_depot = true;
        assert!(overview(&list, [&pane].into_iter(), &query).1.is_empty());
    }

    #[test]
    fn open_windows_merge_intervals_without_sharing_contract_numbers() {
        let mut panes = vec![];
        for (i, (name, size)) in [
            ("ALFA", BarSize::M5),
            ("ALFA", BarSize::H1),
            ("#12345", BarSize::M5),
        ]
        .into_iter()
        .enumerate()
        {
            let live = Live::new(name, size, None);
            panes.push(Pane::new(
                i as u64,
                live.empty_chart(),
                Some(live),
                kw_render::metrics(),
            ));
        }
        let list = Watchlist::parse("[Test]\nBETA\nALFA\n");
        let query = Query {
            symbol: Some("#12345".into()),
            ..Query::default()
        };
        let (snapshot, found) = overview(&list, panes.iter(), &query);
        assert!(found.is_empty());
        assert_eq!(snapshot.groups[0].symbols, ["ALFA"]);
        assert_eq!(snapshot.rows.len(), 2);
        assert_eq!(snapshot.rows[1].open, [BarSize::M5, BarSize::H1]);
        assert!(!serde_json::to_string(&snapshot).unwrap().contains("#12345"));
    }
    #[test]
    fn grid_instrument_order_scope_and_compact_candles() {
        let query = Query {
            grid: ["BETA", "DELTA", "=SPY/QQQ", "PRIVATE", "SPY"]
                .map(String::from)
                .to_vec(),
            interval: Some(BarSize::M5),
            ..Default::default()
        };
        let mut list = Watchlist::parse("[Index] zu\nSPY\n=SPY/QQQ\n[Test]\nBETA\nSPY\nDELTA\n");
        list.set_depot(&[kw_core::holdings::DepotTarget {
            currency: None,
            key: kw_core::holdings::DepotKey::Symbol("PRIVATE".into()),
            label: "PRIVATE".into(),
            con_id: Some(12345),
        }]);
        let (snapshot, items) = overview(&list, std::iter::empty(), &query);
        assert_eq!(
            items.iter().map(Item::word).collect::<Vec<_>>(),
            ["BETA", "DELTA", "=SPY/QQQ", "SPY"]
        );
        assert!(
            !serde_json::to_string(&snapshot)
                .unwrap()
                .contains("PRIVATE")
        );
        let mut grid = Query::default();
        let first = simulator::example(&grid);
        grid.grid = first
            .rows
            .iter()
            .rev()
            .take(MAX_GRID)
            .map(|row| row.id.clone())
            .collect();
        grid.interval = Some(BarSize::M15);
        let full = simulator::example(&grid);
        assert_eq!(full.grid.len(), MAX_GRID);
        assert!(full.chart.is_none());
        for (s, id) in full.grid.iter().zip(&grid.grid) {
            assert_eq!(s.id, *id);
            assert_eq!(s.interval, BarSize::M15);
            assert_eq!(s.bars.len(), 56);
            assert!(s.studies.is_empty());
        }
        assert!(serde_json::to_vec(&full).unwrap().len() < 200_000);
    }
}

#[cfg(test)]
mod simulator;
