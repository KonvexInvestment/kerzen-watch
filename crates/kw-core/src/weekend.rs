//! Wochenendhandel über Hyperliquid (HIP-3 und Haupt-DEX), rein.
//!
//! Wenn die regulären Börsen am Freitagabend schließen (US-Aktien/Indizes um
//! 16:00 New York, US-Futures um 16:00 Chicago bzw. 17:00 New York), liefert
//! IB bis zur Wiedereröffnung (Sonntag 17:00 Chicago bei Futures, Montag 09:30
//! New York bei Aktien und Indizes) keine neuen Kerzen. Auf Hyperliquid laufen
//! HIP-3-Perpetuals (vor allem `xyz:*`) rund um die Uhr weiter.
//!
//! Weil Perpetuals anders bepreist sind als Futures oder ETFs (Carry/Basis,
//! Index- zu ETF-Faktor, Kehrwert bei `6J`/`xyz:JPY`), rechnet dieses Modul
//! einen **impliziten Preis** ab dem letzten IB-Schluss am Freitag:
//!
//! - normal: `P_impl(t) = P_IB · (P_HL(t) / P_HL(t_Anker))`
//! - Kehrwert (`6J` gegen `xyz:JPY`): `P_impl(t) = P_IB · (P_HL(t_Anker) / P_HL(t))`
//!
//! Die multiplikative Skalierung bewahrt die exakte prozentuale Veränderung
//! über das Wochenende, erhält die Futures-Basis (Carry ist prozentual), trägt
//! auch skalierte Proxys wie `SPY → xyz:SP500` oder `QQQ → xyz:XYZ100` und
//! bewahrt bei OHLC-Kerzen `Low ≤ Open, Close ≤ High`.
//!
//! Hyperliquid-Kerzen werden nur als Überlagerung hinter der letzten IB-Kerze
//! zusammengesetzt ([`compose_bars`]); die IB-Reihe und der Plattencache
//! bleiben unberührt. Sobald IB nach dem Wochenende eine neue Kerze liefert
//! oder das Wochenendfenster endet, fällt die Überlagerung von selbst weg.

use jiff::Timestamp;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;

use crate::bar::{Bar, BarSize};
use crate::decimal::{MAX_DECIMALS, format_fixed};
use crate::instrument::{Instrument, InstrumentKind};

/// Vorrang der HIP-3-DEXes bei gleichem Ticker (Liquidität: `xyz` weit vorn).
pub const DEX_PRIORITY: &[&str] = &["xyz", "para", "io"];

/// Größter zulässiger Abstand zwischen dem Ende einer Intraday-IB-Kerze
/// (`1m`–`1h`) und dem offiziellen Sitzungsschluss (deckt dünn gehandelte
/// Aktien ohne Trade in den letzten Minuten vor Schluss ab, schließt aber
/// veraltete Caches von früher am Tag oder Vortagen zuverlässig aus).
pub const MAX_CLOSE_GAP_SECS: i64 = 30 * 60;

/// Ticker auf HIP-3-DEXes, die Rohstoffe, Devisen, Indizes, Renditen,
/// Krypto-Kennzahlen, Pre-IPO- oder Auslands-Perps sind und deshalb nie
/// zufällig auf eine US-Aktie gleichen Kürzels passen dürfen (etwa `CL` =
/// Colgate-Palmolive gegen `xyz:CL` = Rohöl, `GOLD` = Barrick Gold gegen
/// `xyz:GOLD` = Goldpreis).
const NON_STOCK_TICKERS: &[&str] = &[
    "10Y",
    "2Y",
    "30Y",
    "ALUMINIUM",
    "ANSEM",
    "ANTH",
    "ANTHROPIC",
    "BOT",
    "BRENTOIL",
    "BTCD",
    "BVIV",
    "CAMBRICON",
    "CBRS",
    "CL",
    "COPPER",
    "CORN",
    "CXMT",
    "DRAM",
    "DRV",
    "DXY",
    "EUR",
    "GAS",
    "GBP",
    "GIGADEV",
    "GOLD",
    "H100",
    "HO",
    "HYPE2",
    "HYUNDAI",
    "IBIDEN",
    "IBOV",
    "JIO",
    "JP225",
    "JPY",
    "KIOXIA",
    "KR200",
    "KRW",
    "KSTR",
    "LYTE",
    "MINIMAX",
    "MUU",
    "NATGAS",
    "NCLD",
    "NIFTY",
    "OAI",
    "OIL",
    "OTHERS",
    "OURA",
    "PALLADIUM",
    "PLATINUM",
    "PRL",
    "PURRDAT",
    "RELIANCE",
    "SHAZ",
    "SHEIN",
    "SILVER",
    "SKHX",
    "SKHY",
    "SMALL2000",
    "SMSN",
    "SNXX",
    "SOFTBANK",
    "SP500",
    "SPCX",
    "TCNT",
    "TENCENT",
    "TOTAL2",
    "TREAD",
    "UNITREE",
    "URANIUM",
    "US500",
    "USBOND",
    "USTECH",
    "VAR",
    "VIX",
    "VOL",
    "WHEAT",
    "XIAOMI",
    "XYZ100",
    "ZHIPU",
];

/// Art der Zuordnung zwischen IB-Instrument und Hyperliquid-Perp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchKind {
    /// Direkter HIP-3-Perp derselben Aktie oder desselben ETFs (`NVDA` → `xyz:NVDA`).
    Direct,
    /// Future auf denselben Basiswert (`ES` → `xyz:SP500`, `GC` → `xyz:GOLD`).
    Future,
    /// Index (`SPX`, `XSP` → `xyz:SP500`, `NDX` → `xyz:XYZ100`).
    Index,
    /// ETF-Proxy (`SPY` → `xyz:SP500`, `QQQ` → `xyz:XYZ100`, `GLD` → `xyz:GOLD`).
    Proxy,
}

/// Gefundener Hyperliquid-Perp zu einem IB-Instrument.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MarketMatch {
    /// Coin-Name für Hyperliquid-REST und -WebSocket, etwa `"xyz:SP500"` oder `"BTC"`.
    pub coin: String,
    /// Name der HIP-3-DEX (`Some("xyz")`), oder `None` für die Haupt-DEX.
    pub dex: Option<String>,
    pub kind: MatchKind,
    /// `true`, wenn der Hyperliquid-Perp im Kehrwert notiert (z. B. `xyz:JPY`
    /// als USD/JPY gegen CME `6J` in USD je JPY).
    pub inverted: bool,
}

impl MarketMatch {
    /// Zerlegt `coin` in DEX-Präfix (vor `:`) und Coin-Name.
    pub fn of(coin: &str, kind: MatchKind, inverted: bool) -> MarketMatch {
        let dex = coin.split_once(':').map(|(d, _)| d.to_owned());
        MarketMatch {
            coin: coin.to_owned(),
            dex,
            kind,
            inverted,
        }
    }
}

/// Erstes aktives Symbol aus `candidates`, das in `active_coins` vorkommt.
fn first_active<'a>(candidates: &[&'a str], active_coins: &[String]) -> Option<&'a str> {
    candidates
        .iter()
        .copied()
        .find(|cand| active_coins.iter().any(|a| a == cand))
}

/// Ordnet ein aufgelöstes IB-Instrument einem aktiven (nicht delisteten)
/// Hyperliquid-Perp zu. `active_coins` stammt aus `allPerpMetas` (nur Einträge
/// ohne `isDelisted`). `None`, wenn Hyperliquid kein passendes aktives Papier
/// führt oder das Instrument nicht in USD notiert.
pub fn match_instrument(instrument: &Instrument, active_coins: &[String]) -> Option<MarketMatch> {
    if instrument.is_early() || !instrument.currency.eq_ignore_ascii_case("USD") {
        return None;
    }
    let sym = instrument.symbol.trim().to_ascii_uppercase();
    let cls = instrument.trading_class.trim().to_ascii_uppercase();
    match instrument.kind {
        InstrumentKind::Future => match_future(&sym, &cls, active_coins),
        InstrumentKind::Index => match_index(&sym, active_coins),
        InstrumentKind::Stock => match_stock(&sym, active_coins),
    }
}

fn match_future(symbol: &str, trading_class: &str, active_coins: &[String]) -> Option<MarketMatch> {
    // Erst Handelsklasse prüfen (unterscheidet z. B. 6E/M6E, VX/VXM), dann Symbol.
    let (candidates, inverted): (&[&str], bool) = match (trading_class, symbol) {
        ("ES" | "MES", _) | (_, "ES" | "MES") => (&["xyz:SP500", "mkts:US500"], false),
        ("NQ" | "MNQ", _) | (_, "NQ" | "MNQ") => (&["xyz:XYZ100", "mkts:USTECH"], false),
        ("RTY" | "M2K", _) | (_, "RTY" | "M2K") => (&["mkts:SMALL2000", "xyz:RTY"], false),
        ("NKD", _) | (_, "NKD") => (&["xyz:JP225"], false),
        ("VX" | "VXM", _) | (_, "VX" | "VIX") => (&["xyz:VIX"], false),
        ("GC" | "MGC", _) | (_, "GC" | "MGC") => (&["xyz:GOLD"], false),
        ("SI" | "SIL", _) | (_, "SI" | "SIL") => (&["xyz:SILVER"], false),
        ("CL" | "MCL" | "QM", _) | (_, "CL" | "MCL" | "QM") => (&["xyz:CL"], false),
        ("BZ", _) | (_, "BZ") => (&["xyz:BRENTOIL"], false),
        ("NG" | "QG" | "MNG", _) | (_, "NG" | "QG" | "MNG") => (&["xyz:NATGAS"], false),
        ("HG" | "MHG", _) | (_, "HG") => (&["xyz:COPPER"], false),
        ("PL", _) | (_, "PL") => (&["xyz:PLATINUM"], false),
        ("PA", _) | (_, "PA") => (&["xyz:PALLADIUM"], false),
        ("HO", _) | (_, "HO") => (&["xyz:HO"], false),
        ("6E" | "M6E" | "E7", _) | (_, "EUR") => (&["xyz:EUR"], false),
        ("6B" | "M6B", _) | (_, "GBP") => (&["xyz:GBP"], false),
        ("6J" | "M6J", _) | (_, "JPY") => (&["xyz:JPY"], true),
        ("BTC" | "MBT", _) | (_, "BRR" | "BTC" | "MBT") => (&["BTC"], false),
        ("ETH" | "MET", _) | (_, "ETH" | "MET") => (&["ETH"], false),
        // US-Anleihe-Futures (ZB, ZN, ZT, ZF, UB, TN) bewusst nicht zugeordnet:
        // `para:10Y` usw. sind Renditen, keine Anleihekurse.
        // CBOT-Agrar-Futures (ZC, ZW) schließen freitags schon 13:20 Chicago
        // statt 16:00 Chicago und bleiben deshalb ausgespart.
        _ => return None,
    };
    let coin = first_active(candidates, active_coins)?;
    Some(MarketMatch::of(coin, MatchKind::Future, inverted))
}

fn match_index(symbol: &str, active_coins: &[String]) -> Option<MarketMatch> {
    let candidates: &[&str] = match symbol {
        "SPX" | "XSP" => &["xyz:SP500", "mkts:US500"],
        "NDX" => &["xyz:XYZ100", "mkts:USTECH"],
        "RUT" => &["mkts:SMALL2000", "xyz:RUT"],
        "VIX" => &["xyz:VIX"],
        _ => return None,
    };
    let coin = first_active(candidates, active_coins)?;
    Some(MarketMatch::of(coin, MatchKind::Index, false))
}

fn find_direct_hip3(symbol: &str, active_coins: &[String]) -> Option<String> {
    for dex in DEX_PRIORITY {
        let wanted = format!("{dex}:{symbol}");
        if active_coins.iter().any(|c| c == &wanted) {
            return Some(wanted);
        }
    }
    let mut others: Vec<&str> = active_coins
        .iter()
        .filter_map(|c| {
            let (dex, ticker) = c.split_once(':')?;
            (!DEX_PRIORITY.contains(&dex) && ticker == symbol).then_some(c.as_str())
        })
        .collect();
    others.sort_unstable();
    others.first().map(|&coin| coin.to_owned())
}

fn match_stock(symbol: &str, active_coins: &[String]) -> Option<MarketMatch> {
    // 1. Bekannte ETF-Proxys auf hochliquide Index-, Rohstoff-, FX- oder Krypto-Perps.
    let proxy: Option<(&[&str], bool)> = match symbol {
        "SPY" | "VOO" | "IVV" | "SPLG" | "SPYM" => Some((&["xyz:SP500", "mkts:US500"], false)),
        "QQQ" | "QQQM" => Some((&["xyz:XYZ100", "mkts:USTECH"], false)),
        "GLD" | "IAU" | "GLDM" => Some((&["xyz:GOLD"], false)),
        "SLV" => Some((&["xyz:SILVER"], false)),
        "USO" => Some((&["xyz:CL"], false)),
        "BNO" => Some((&["xyz:BRENTOIL"], false)),
        "UNG" => Some((&["xyz:NATGAS"], false)),
        "CPER" => Some((&["xyz:COPPER"], false)),
        "PPLT" => Some((&["xyz:PLATINUM"], false)),
        "PALL" => Some((&["xyz:PALLADIUM"], false)),
        "FXE" => Some((&["xyz:EUR"], false)),
        "FXB" => Some((&["xyz:GBP"], false)),
        "FXY" => Some((&["xyz:JPY"], true)),
        "IBIT" | "FBTC" | "BITB" | "ARKB" | "GBTC" | "HODL" | "EZBC" => Some((&["BTC"], false)),
        "ETHA" | "FETH" | "ETHE" | "ETHW" => Some((&["ETH"], false)),
        _ => None,
    };
    if let Some((candidates, inverted)) = proxy
        && let Some(coin) = first_active(candidates, active_coins)
    {
        return Some(MarketMatch::of(coin, MatchKind::Proxy, inverted));
    }

    // 2. Direkter HIP-3-Aktien-/ETF-Perp (nur auf HIP-3-DEXes, nie Haupt-DEX).
    if symbol.is_empty()
        || !symbol.bytes().all(|b| b.is_ascii_alphanumeric())
        || NON_STOCK_TICKERS.binary_search(&symbol).is_ok()
    {
        return None;
    }
    if let Some(coin) = find_direct_hip3(symbol, active_coins) {
        return Some(MarketMatch::of(&coin, MatchKind::Direct, false));
    }

    // 3. Anteilsklassen-Proxy, falls die andere Klasse direkt auf HIP-3 läuft.
    if symbol == "GOOG" {
        return find_direct_hip3("GOOGL", active_coins)
            .map(|coin| MarketMatch::of(&coin, MatchKind::Proxy, false));
    }
    None
}

/// Halboffenes Wochenendfenster `[start, end)` in Unix-Sekunden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeekendWindow {
    /// Regulärer Freitags-Handelsschluss (Unix-Sekunden).
    pub start: i64,
    /// Reguläre Wiedereröffnung nach dem Wochenende (Unix-Sekunden).
    pub end: i64,
}

impl WeekendWindow {
    pub fn contains(self, ts: i64) -> bool {
        ts >= self.start && ts < self.end
    }
}

/// Referenzzeitzone des Wochenendplans für USD-Instrumente:
/// US-Futures (CME, CBOT, CFE, NYMEX, COMEX) schließen alle einheitlich
/// Freitag 16:00 Chicago (= 17:00 New York) und öffnen Sonntag 17:00 Chicago
/// (= 18:00 New York); US-Aktien und -Indizes laufen nach New York.
fn schedule_zone(kind: InstrumentKind) -> Option<TimeZone> {
    match kind {
        InstrumentKind::Future => TimeZone::get("America/Chicago").ok(),
        InstrumentKind::Stock | InstrumentKind::Index => TimeZone::get("America/New_York").ok(),
    }
}

pub(crate) fn date_shift(date: Date, days: i32) -> Option<Date> {
    let mut d = date;
    if days >= 0 {
        for _ in 0..days {
            d = d.tomorrow().ok()?;
        }
    } else {
        for _ in 0..(-days) {
            d = d.yesterday().ok()?;
        }
    }
    Some(d)
}

pub(crate) fn civil_to_sec(tz: &TimeZone, date: Date, hour: i8, minute: i8) -> Option<i64> {
    let t = Time::new(hour, minute, 0, 0).ok()?;
    let zoned = date.to_datetime(t).to_zoned_datetime(tz.clone()).ok()?;
    Some(zoned.timestamp().as_second())
}

/// Karfreitag nach dem gregorianischen Osterdatum (Meeus/Jones/Butcher).
fn good_friday(year: i16) -> Option<Date> {
    let y = i32::from(year);
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = ((h + l - 7 * m + 114) % 31) + 1;
    let easter = Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()?;
    date_shift(easter, -2)
}

/// US-Feiertage, an denen US-Börsen am Freitag ganztägig geschlossen sind
/// (inkl. Freitag als beobachteter Feiertag, wenn Juneteenth, Independence Day
/// oder Weihnachten auf Samstag fällt — z. B. Fr 3. Juli 2026).
fn is_us_closed_friday(d: Date) -> bool {
    d.weekday() == Weekday::Friday
        && (good_friday(d.year()) == Some(d)
            || matches!(
                (d.month(), d.day()),
                (1, 1) | (6, 18) | (6, 19) | (7, 3) | (7, 4) | (12, 24) | (12, 25)
            ))
}

/// Verkürzte Handelstage an US-Aktienbörsen (Schluss 13:00 New York):
/// Black Friday (Freitag nach dem 4. Donnerstag im November = 23.–29.11.)
/// sowie 3. Juli und 24. Dezember, wenn sie auf Mo–Do fallen (am Freitag sind
/// sie beobachtete Ganztagesfeiertage und werden bereits über
/// [`is_us_closed_friday`] abgefangen).
pub(crate) fn is_us_early_close_day(d: Date) -> bool {
    let black_friday =
        d.weekday() == Weekday::Friday && d.month() == 11 && (23..=29).contains(&d.day());
    let holiday_eve =
        d.weekday() != Weekday::Friday && matches!((d.month(), d.day()), (7, 3) | (12, 24));
    black_friday || holiday_eve
}

/// Handelstag und Schlusszeit der letzten US-Sitzung vor dem Wochenende von `friday`.
fn session_close_for_friday(
    kind: InstrumentKind,
    tz: &TimeZone,
    friday: Date,
    extended_hours: bool,
) -> Option<(Date, i64)> {
    let close_date = if is_us_closed_friday(friday) {
        date_shift(friday, -1)?
    } else {
        friday
    };
    let close_hour = match kind {
        InstrumentKind::Stock if extended_hours => {
            if is_us_early_close_day(close_date) {
                17
            } else {
                20
            }
        }
        InstrumentKind::Stock | InstrumentKind::Index if is_us_early_close_day(close_date) => 13,
        _ => 16,
    };
    let sec = civil_to_sec(tz, close_date, close_hour, 0)?;
    Some((close_date, sec))
}

/// Wochenendfenster für `kind` und `currency` zum Zeitpunkt `now` (reguläre
/// Handelszeit bei Aktien/Indizes, volle Handelszeit bei Futures).
pub fn weekend_window(
    kind: InstrumentKind,
    currency: &str,
    now: Timestamp,
) -> Option<WeekendWindow> {
    weekend_window_for(kind, currency, false, now)
}

/// Wie [`weekend_window`], berücksichtigt aber optional Vor-/Nachbörse (`ETH`)
/// bei US-Aktien/ETFs: Dann läuft IB freitags bis 20:00 New York (an
/// verkürzten Handelstagen bis 17:00) und montags ab 04:00 New York, sodass
/// Hyperliquid erst dazwischen übernimmt.
pub fn weekend_window_for(
    kind: InstrumentKind,
    currency: &str,
    extended_hours: bool,
    now: Timestamp,
) -> Option<WeekendWindow> {
    if !currency.eq_ignore_ascii_case("USD") {
        return None;
    }
    let tz = schedule_zone(kind)?;
    let dt = tz.to_datetime(now);
    let d = dt.date();
    let friday = match dt.weekday() {
        Weekday::Thursday => {
            let f = date_shift(d, 1)?;
            if !is_us_closed_friday(f) {
                return None;
            }
            f
        }
        Weekday::Friday => d,
        Weekday::Saturday => date_shift(d, -1)?,
        Weekday::Sunday => date_shift(d, -2)?,
        Weekday::Monday if matches!(kind, InstrumentKind::Stock | InstrumentKind::Index) => {
            date_shift(d, -3)?
        }
        _ => return None,
    };
    let (_, start) = session_close_for_friday(kind, &tz, friday, extended_hours)?;
    let end = match kind {
        InstrumentKind::Future => civil_to_sec(&tz, date_shift(friday, 2)?, 17, 0)?,
        InstrumentKind::Stock if extended_hours => civil_to_sec(&tz, date_shift(friday, 3)?, 4, 0)?,
        InstrumentKind::Stock | InstrumentKind::Index => {
            civil_to_sec(&tz, date_shift(friday, 3)?, 9, 30)?
        }
    };
    let sec = now.as_second();
    (sec >= start && sec < end).then_some(WeekendWindow { start, end })
}

/// Hyperliquid-Intervall für eine Kerzengröße. `4h` und `1D` holen `1h`-Kerzen
/// ab dem Freitagsanker und fassen sie selbst zusammen, damit keine halbe
/// Freitags-4h-Kerze über den Börsenschluss hinweg entsteht. `1W` bekommt keine
/// künstliche Wochenkerze.
pub fn hl_interval(bar_size: BarSize) -> Option<&'static str> {
    match bar_size {
        BarSize::M1 => Some("1m"),
        BarSize::M5 => Some("5m"),
        BarSize::M15 => Some("15m"),
        BarSize::M30 => Some("30m"),
        BarSize::H1 | BarSize::H4 | BarSize::D1 => Some("1h"),
        BarSize::W1 => None,
    }
}

/// Exakter Ankerzeitpunkt (Unix-Sekunden) der letzten IB-Kerze vor dem
/// Wochenende `window`.
///
/// Stellt sicher, dass `last_bar` tatsächlich den **abgeschlossenen** Schluss
/// der letzten regulären Handelssitzung vor `window` bildet — ein veralteter
/// Cache oder eine noch laufend zwischengespeicherte Kerze (z. B. eine am
/// Freitagmorgen um 10:00 ET gespeicherte Tageskerze) gibt `None` zurück:
/// - `ib_covered_at`: Zeitpunkt (Unix-Sekunden), bis zu dem IB-Daten die Reihe
///   nachweislich abdeckten (laufender Live-Stream oder `CachedSeries::saved_at`);
///   muss mindestens den offiziellen Sitzungsschluss `window.start` erreichen
///   (`ib_covered_at >= window.start`), damit eine vorzeitig abgebrochene Reihe
///   (etwa 15:45-Kerze um 15:46 gecacht) nicht als Freitagsschluss gilt.
/// - `1D`: Handelstag wird in `exchange_tz` bestimmt (wichtig z. B. für
///   COMEX-Futures wie `GC` in `US/Eastern`, deren Mitternacht in Chicago noch
///   auf dem Vortag liegt) und muss dem Schlusstag von `window` entsprechen.
/// - `4h`: muss am Schlusstag liegen und den Sitzungsschluss `window.start`
///   erreichen; der Anker wird auf `window.start` geklemmt.
/// - `1m`–`1h`: muss innerhalb von [`MAX_CLOSE_GAP_SECS`] vor `window.start`
///   enden (oder an einem verkürzten Futures-Feiertag zwischen 12:00 und 16:00
///   Chicago).
/// - Bei verkürzten Futures-Tagen (Black Friday, 3.7., 24.12.) lehnen `4h` und
///   `1D` ab, weil die frühen CME/COMEX/NYMEX-Schlusszeiten je Produkt
///   abweichen (12:15 bis 13:45 CT).
pub fn anchor_time_of(
    last_bar: &Bar,
    bar_size: BarSize,
    kind: InstrumentKind,
    currency: &str,
    exchange_tz: &TimeZone,
    ib_covered_at: Option<i64>,
    window: WeekendWindow,
) -> Option<i64> {
    if bar_size == BarSize::W1 || !currency.eq_ignore_ascii_case("USD") {
        return None;
    }
    if last_bar.time >= window.start {
        return None;
    }
    let covered_at = ib_covered_at?;
    let sched_tz = schedule_zone(kind)?;
    let close_date = sched_tz
        .to_datetime(Timestamp::from_second(window.start).ok()?)
        .date();
    let bar_ts = Timestamp::from_second(last_bar.time).ok()?;

    // Verkürzter Futures-Handelstag (Black Friday, 3. Juli Mo–Do, 24. Dez Mo–Do):
    // Produkt-Schlusszeiten liegen je Börse zwischen 12:15 und 13:45 Chicago
    // (Viertelstunden-Raster); nur 1m/5m/15m treffen den echten Schluss exakt,
    // während 30m/1h/4h/1D bis zu 45 min daneben lägen.
    let anchor = if kind == InstrumentKind::Future && is_us_early_close_day(close_date) {
        if matches!(
            bar_size,
            BarSize::M30 | BarSize::H1 | BarSize::H4 | BarSize::D1
        ) {
            return None;
        }
        let bar_end = last_bar
            .time
            .saturating_add(bar_size.seconds())
            .min(window.start);
        let earliest = civil_to_sec(&sched_tz, close_date, 12, 0)?;
        (bar_end >= earliest && bar_end <= window.start).then_some(bar_end)?
    } else {
        match bar_size {
            BarSize::D1 => {
                // IB kodiert Tageskerzen auf Mitternacht in der Börsenzeitzone.
                let bar_date = exchange_tz.to_datetime(bar_ts).date();
                (bar_date == close_date).then_some(window.start)?
            }
            BarSize::H4 => {
                let bar_date = sched_tz.to_datetime(bar_ts).date();
                let bar_end = last_bar.time.saturating_add(bar_size.seconds());
                (bar_date == close_date && bar_end >= window.start).then_some(window.start)?
            }
            BarSize::W1 => return None,
            _ => {
                let bar_end = last_bar.time.saturating_add(bar_size.seconds());
                let clamped = bar_end.min(window.start);
                (window.start.saturating_sub(clamped) <= MAX_CLOSE_GAP_SECS).then_some(clamped)?
            }
        }
    };
    (covered_at >= window.start).then_some(anchor)
}

/// Kerzengröße, die der IB-Vorlader am Wochenende für einen fehlenden
/// Freitagsanker abfragt: normal `1h`, an verkürzten Futures-Feiertagen
/// (Black Friday, 3.7., 24.12.) `5m`, damit Viertelstundenschlüsse wie 12:15
/// oder 13:15 Chicago exakt verankert werden.
pub fn weekend_refresh_bar_size(kind: InstrumentKind, window: WeekendWindow) -> BarSize {
    if kind == InstrumentKind::Future
        && let Some(tz) = schedule_zone(kind)
        && let Ok(ts) = Timestamp::from_second(window.start)
        && is_us_early_close_day(tz.to_datetime(ts).date())
    {
        return BarSize::M5;
    }
    BarSize::H1
}

/// Basis-Anker zwischen IB-Freitagsschluss und Hyperliquid-Referenzpreis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Zeitpunkt des IB-Schlusses (Unix-Sekunden).
    pub time: i64,
    /// Letzter IB-Preis an diesem Schluss.
    pub ib_price: f64,
    /// Hyperliquid-Referenzpreis zum selben Zeitpunkt.
    pub hl_price: f64,
    /// `true`, wenn der Hyperliquid-Perp im Kehrwert notiert.
    pub inverted: bool,
}

impl Anchor {
    /// Baut einen Anker; verlangt endliche, positive Preise.
    pub fn new(time: i64, ib_price: f64, hl_price: f64, inverted: bool) -> Option<Anchor> {
        (ib_price.is_finite() && ib_price > 0.0 && hl_price.is_finite() && hl_price > 0.0)
            .then_some(Anchor {
                time,
                ib_price,
                hl_price,
                inverted,
            })
    }

    /// Sicherheitsprüfung gegen falsche Namensgleichheit:
    /// - bei [`MatchKind::Direct`] müssen IB- und HL-Anker innerhalb von ±25 %
    ///   (`0,75..=1,33`) liegen,
    /// - bei nicht invertierten Futures innerhalb von `0,5..=2,0`,
    /// - Proxys (`SPY → xyz:SP500`) und Kehrwert-FX dürfen beliebig skalieren.
    pub fn sanity_check(&self, kind: MatchKind) -> bool {
        let ratio = self.ib_price / self.hl_price;
        if !(ratio.is_finite() && ratio > 0.0) {
            return false;
        }
        match kind {
            MatchKind::Direct => (0.75..=1.33).contains(&ratio),
            MatchKind::Future if !self.inverted => (0.5..=2.0).contains(&ratio),
            MatchKind::Future | MatchKind::Index | MatchKind::Proxy => true,
        }
    }

    /// Impliziter IB-Preis zu einem Hyperliquid-Preis, ungerundet.
    pub fn implied_raw(&self, hl_price: f64) -> Option<f64> {
        if !(hl_price.is_finite() && hl_price > 0.0) {
            return None;
        }
        let val = if self.inverted {
            self.ib_price * (self.hl_price / hl_price)
        } else {
            self.ib_price * (hl_price / self.hl_price)
        };
        (val.is_finite() && val > 0.0).then_some(val)
    }

    /// Impliziter IB-Preis, sauber auf `decimals` Nachkommastellen gerundet
    /// (höchstens [`MAX_DECIMALS`]), damit Achse und Fadenkreuz kein
    /// Gleitkomma-Rauschen auf 8 Stellen aufbläht.
    pub fn implied_price(&self, hl_price: f64, decimals: u32) -> Option<f64> {
        round_to_decimals(self.implied_raw(hl_price)?, decimals)
    }

    /// Implizite Kerze aus einer Hyperliquid-Kerze. Bei Kehrwert-Notierung
    /// tauschen High und Low, damit `Low ≤ Open, Close ≤ High` bleibt.
    pub fn implied_bar(&self, hl_bar: &Bar, decimals: u32) -> Option<Bar> {
        hl_bar.validate().ok()?;
        let open = self.implied_price(hl_bar.open, decimals)?;
        let close = self.implied_price(hl_bar.close, decimals)?;
        let (high, low) = if self.inverted {
            (
                self.implied_price(hl_bar.low, decimals)?,
                self.implied_price(hl_bar.high, decimals)?,
            )
        } else {
            (
                self.implied_price(hl_bar.high, decimals)?,
                self.implied_price(hl_bar.low, decimals)?,
            )
        };
        let bar = Bar {
            time: hl_bar.time,
            open,
            high,
            low,
            close,
            volume: 0.0,
        };
        bar.validate().ok()?;
        Some(bar)
    }

    /// Prozentuale Veränderung über das Wochenende seit dem Freitagsanker.
    pub fn change_percent(&self, hl_price: f64) -> Option<f64> {
        if !(hl_price.is_finite() && hl_price > 0.0) {
            return None;
        }
        let pct = if self.inverted {
            (self.hl_price / hl_price - 1.0) * 100.0
        } else {
            (hl_price - self.hl_price) / self.hl_price * 100.0
        };
        pct.is_finite().then_some(pct)
    }

    /// Basis am Anker in Prozent (`(IB - HL) / HL * 100`), nur sinnvoll bei
    /// gleich skalierten Paaren (nicht invertiert).
    pub fn basis_percent(&self) -> Option<f64> {
        if self.inverted {
            return None;
        }
        let pct = (self.ib_price - self.hl_price) / self.hl_price * 100.0;
        pct.is_finite().then_some(pct)
    }
}

/// Rundet `value` dezimal auf höchstens `decimals` Stellen (`<= MAX_DECIMALS`)
/// und liest den gerundeten Dezimaltext exakt als `f64` zurück.
pub fn round_to_decimals(value: f64, decimals: u32) -> Option<f64> {
    if !(value.is_finite() && value > 0.0) {
        return None;
    }
    let d = decimals.min(MAX_DECIMALS);
    let rounded: f64 = format_fixed(value, d).parse().ok()?;
    (rounded.is_finite() && rounded > 0.0).then_some(rounded)
}

/// Fasst aufsteigend sortierte Kerzen ab `origin` in feste Abschnitte der
/// Länge `bucket_secs` zusammen (für `4h`-Wochenendkerzen aus `1h`-Kerzen).
pub fn aggregate_bars(bars: &[Bar], bucket_secs: i64, origin: i64) -> Vec<Bar> {
    if bucket_secs <= 0 {
        return Vec::new();
    }
    let mut out: Vec<Bar> = Vec::new();
    for &b in bars {
        if b.time < origin || b.validate().is_err() {
            continue;
        }
        let k = (b.time - origin).div_euclid(bucket_secs);
        let bucket_time = origin.saturating_add(k.saturating_mul(bucket_secs));
        match out.last_mut() {
            Some(cur) if cur.time == bucket_time => {
                cur.high = cur.high.max(b.high);
                cur.low = cur.low.min(b.low);
                cur.close = b.close;
            }
            Some(cur) if bucket_time < cur.time => continue,
            _ => out.push(Bar {
                time: bucket_time,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: 0.0,
            }),
        }
    }
    out
}

/// Fasst aufsteigend sortierte Intraday-Kerzen je Kalendertag in `tz` zu
/// Tageskerzen mit Mitternacht-Zeitstempel zusammen (wie IB-Tageskerzen),
/// nur für Tage streng nach `after_time`.
pub fn aggregate_daily_weekend(bars: &[Bar], tz: &TimeZone, after_time: i64) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for &b in bars {
        if b.validate().is_err() {
            continue;
        }
        let Ok(ts) = Timestamp::from_second(b.time) else {
            continue;
        };
        let day = tz.to_datetime(ts).date();
        let Some(midnight) = civil_to_sec(tz, day, 0, 0) else {
            continue;
        };
        if midnight <= after_time {
            continue;
        }
        match out.last_mut() {
            Some(cur) if cur.time == midnight => {
                cur.high = cur.high.max(b.high);
                cur.low = cur.low.min(b.low);
                cur.close = b.close;
            }
            Some(cur) if midnight < cur.time => continue,
            _ => out.push(Bar {
                time: midnight,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: 0.0,
            }),
        }
    }
    out
}

/// Wandelt rohe Hyperliquid-Kerzen (`hl_interval(bar_size)`) mit dem Basisanker
/// `anchor` in implizite Wochenendkerzen streng nach `last_ib_time` im
/// Wochenendfenster `[window.start, window.end)` um. Kerzen vor `window.start`
/// werden immer verworfen, damit Hyperliquid nie reguläre Handelssitzungen
/// übermalt.
pub fn transform_weekend_bars(
    anchor: Anchor,
    bar_size: BarSize,
    tz: &TimeZone,
    last_ib_time: i64,
    window: WeekendWindow,
    raw_hl_bars: &[Bar],
    decimals: u32,
) -> Vec<Bar> {
    if bar_size == BarSize::W1 {
        return Vec::new();
    }
    let lower = window.start.max(anchor.time);
    let mut filtered: Vec<Bar> = raw_hl_bars
        .iter()
        .copied()
        .filter(|b| b.time >= lower && b.time < window.end && b.validate().is_ok())
        .collect();
    // Stabile Sortierung und Deduplizierung: bei doppeltem Zeitstempel zählt
    // die jüngste Kerze.
    filtered.sort_by_key(|b| b.time);
    let mut deduped: Vec<Bar> = Vec::with_capacity(filtered.len());
    for b in filtered {
        match deduped.last_mut() {
            Some(last) if last.time == b.time => *last = b,
            _ => deduped.push(b),
        }
    }
    let shaped: Vec<Bar> = match bar_size {
        BarSize::H4 => aggregate_bars(&deduped, BarSize::H4.seconds(), lower),
        BarSize::D1 => aggregate_daily_weekend(&deduped, tz, last_ib_time),
        BarSize::W1 => return Vec::new(),
        _ => deduped,
    };
    let mut out = Vec::with_capacity(shaped.len());
    let mut prev_time = last_ib_time;
    for b in shaped {
        if b.time <= prev_time || b.time >= window.end {
            continue;
        }
        if let Some(implied) = anchor.implied_bar(&b, decimals) {
            prev_time = implied.time;
            out.push(implied);
        }
    }
    out
}

/// Berechnet nur den betroffenen Wochenend-Eimer für eine einzelne neue oder
/// berichtigte Hyperliquid-Kerze `updated_raw` (aus einer aufsteigend
/// sortierten, deduplizierten Liste `raw_hl_bars`), ohne die ganze Geschichte
/// neu umzurechnen. Bei `1m`–`1h` O(1), bei `4h` höchstens 4 Rohkerzen, bei
/// `1D` höchstens 24 Rohkerzen.
#[allow(clippy::too_many_arguments)]
pub fn transform_weekend_bucket(
    anchor: Anchor,
    bar_size: BarSize,
    tz: &TimeZone,
    last_ib_time: i64,
    window: WeekendWindow,
    raw_hl_bars: &[Bar],
    updated_raw: Bar,
    decimals: u32,
) -> Option<Bar> {
    if bar_size == BarSize::W1 || updated_raw.validate().is_err() {
        return None;
    }
    let lower = window.start.max(anchor.time);
    if updated_raw.time < lower || updated_raw.time >= window.end {
        return None;
    }
    let bucket_bar = match bar_size {
        BarSize::H4 => {
            let step = BarSize::H4.seconds();
            let k = (updated_raw.time - lower).div_euclid(step);
            let start = lower.saturating_add(k.saturating_mul(step));
            let end = start.saturating_add(step).min(window.end);
            if start <= last_ib_time || start >= window.end {
                return None;
            }
            let lo = raw_hl_bars.partition_point(|b| b.time < start);
            let hi = raw_hl_bars.partition_point(|b| b.time < end);
            fold_bucket(start, &raw_hl_bars[lo..hi])?
        }
        BarSize::D1 => {
            let ts = Timestamp::from_second(updated_raw.time).ok()?;
            let day = tz.to_datetime(ts).date();
            let midnight = civil_to_sec(tz, day, 0, 0)?;
            let next_midnight = civil_to_sec(tz, date_shift(day, 1)?, 0, 0)?;
            if midnight <= last_ib_time || midnight >= window.end {
                return None;
            }
            let slice_start = midnight.max(lower);
            let slice_end = next_midnight.min(window.end);
            let lo = raw_hl_bars.partition_point(|b| b.time < slice_start);
            let hi = raw_hl_bars.partition_point(|b| b.time < slice_end);
            fold_bucket(midnight, &raw_hl_bars[lo..hi])?
        }
        BarSize::W1 => return None,
        _ => {
            if updated_raw.time <= last_ib_time {
                return None;
            }
            updated_raw
        }
    };
    anchor.implied_bar(&bucket_bar, decimals)
}

fn fold_bucket(time: i64, slice: &[Bar]) -> Option<Bar> {
    let mut acc: Option<Bar> = None;
    for &b in slice {
        if b.validate().is_err() {
            continue;
        }
        match &mut acc {
            Some(cur) => {
                cur.high = cur.high.max(b.high);
                cur.low = cur.low.min(b.low);
                cur.close = b.close;
            }
            None => {
                acc = Some(Bar {
                    time,
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: 0.0,
                });
            }
        }
    }
    acc
}

/// Setzt IB-Kerzen und implizite Wochenendkerzen für die Anzeige zusammen.
///
/// Gibt `(alle_kerzen, zeit_der_ersten_wochenendkerze)` zurück. Sobald kein
/// Wochenendfenster gilt oder IB schon eine Kerze bei oder nach `window.start`
/// geliefert hat, bleiben nur die IB-Kerzen (`None`).
pub fn compose_bars(
    ib_bars: &[Bar],
    weekend_bars: &[Bar],
    window: Option<WeekendWindow>,
) -> (Vec<Bar>, Option<i64>) {
    let mut out = ib_bars.to_vec();
    let (Some(window), Some(last_ib)) = (window, ib_bars.last()) else {
        return (out, None);
    };
    if last_ib.time >= window.start || weekend_bars.is_empty() {
        return (out, None);
    }
    let mut prev = last_ib.time;
    let mut first_weekend = None;
    for &b in weekend_bars {
        if b.time > prev && b.time < window.end && b.validate().is_ok() {
            if first_weekend.is_none() {
                first_weekend = Some(b.time);
            }
            prev = b.time;
            out.push(b);
        }
    }
    (out, first_weekend)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn inst(kind: InstrumentKind, symbol: &str, trading_class: &str, currency: &str) -> Instrument {
        Instrument {
            con_id: 1,
            kind,
            symbol: symbol.into(),
            local_symbol: symbol.into(),
            exchange: "CME".into(),
            primary_exchange: None,
            trading_class: trading_class.into(),
            currency: currency.into(),
            multiplier: None,
            min_tick: 0.25,
            time_zone: "US/Central".into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    fn active() -> Vec<String> {
        [
            "BTC",
            "ETH",
            "xyz:SP500",
            "xyz:XYZ100",
            "xyz:GOLD",
            "xyz:SILVER",
            "xyz:CL",
            "xyz:BRENTOIL",
            "xyz:NATGAS",
            "xyz:COPPER",
            "xyz:PLATINUM",
            "xyz:PALLADIUM",
            "xyz:HO",
            "xyz:EUR",
            "xyz:GBP",
            "xyz:JPY",
            "xyz:JP225",
            "xyz:NVDA",
            "xyz:AAPL",
            "xyz:GOOGL",
            "xyz:TSLA",
            "xyz:TLT",
            "xyz:SMH",
            "xyz:ANT",
            "para:ANTH",
            "para:HYPE2",
            "para:SMH",
            "para:MELI",
            "para:10Y",
            "io:GOOGL",
            "io:NVDA",
            "io:IONQ",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[test]
    fn non_stock_blocklist_is_sorted_for_binary_search() {
        for w in NON_STOCK_TICKERS.windows(2) {
            assert!(w[0] < w[1], "unsortiert: {} >= {}", w[0], w[1]);
        }
    }

    #[test]
    fn explicit_early_stock_never_becomes_an_implied_perp_price() {
        let mut stock = inst(InstrumentKind::Stock, "GOOGL", "GOOGL", "USD");
        let coins = ["xyz:GOOGL".to_owned()];
        assert!(match_instrument(&stock, &coins).is_some());
        stock.exchange = "EARLY".into();
        assert_eq!(match_instrument(&stock, &coins), None);
    }

    #[test]
    fn futures_indices_proxies_and_stocks_match_and_avoid_collisions() {
        let coins = active();
        // Futures
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "ES", "ES", "USD"), &coins),
            Some(MarketMatch::of("xyz:SP500", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "MNQ", "MNQ", "USD"), &coins),
            Some(MarketMatch::of("xyz:XYZ100", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "GC", "GC", "USD"), &coins),
            Some(MarketMatch::of("xyz:GOLD", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "CL", "CL", "USD"), &coins),
            Some(MarketMatch::of("xyz:CL", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "QM", "QM", "USD"), &coins),
            Some(MarketMatch::of("xyz:CL", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "MNG", "MNG", "USD"), &coins),
            Some(MarketMatch::of("xyz:NATGAS", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "NKD", "NKD", "USD"), &coins),
            Some(MarketMatch::of("xyz:JP225", MatchKind::Future, false))
        );
        // FX: EUR direkt, JPY invertiert (xyz:JPY = USD/JPY, CME 6J = JPY/USD)
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "EUR", "6E", "USD"), &coins),
            Some(MarketMatch::of("xyz:EUR", MatchKind::Future, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "JPY", "6J", "USD"), &coins),
            Some(MarketMatch::of("xyz:JPY", MatchKind::Future, true))
        );
        // Nicht gelistet / delistet: None
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "RTY", "RTY", "USD"), &coins),
            None
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "VIX", "VX", "USD"), &coins),
            None
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Future, "ZN", "ZN", "USD"), &coins),
            None
        );
        // Indizes
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Index, "SPX", "SPX", "USD"), &coins),
            Some(MarketMatch::of("xyz:SP500", MatchKind::Index, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Index, "XSP", "XSP", "USD"), &coins),
            Some(MarketMatch::of("xyz:SP500", MatchKind::Index, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Index, "NDX", "NDX", "USD"), &coins),
            Some(MarketMatch::of("xyz:XYZ100", MatchKind::Index, false))
        );
        // ETF-Proxys
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "SPY", "SPY", "USD"), &coins),
            Some(MarketMatch::of("xyz:SP500", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "SPYM", "SPYM", "USD"), &coins),
            Some(MarketMatch::of("xyz:SP500", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "QQQ", "QQQ", "USD"), &coins),
            Some(MarketMatch::of("xyz:XYZ100", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "GLD", "GLD", "USD"), &coins),
            Some(MarketMatch::of("xyz:GOLD", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "FXE", "FXE", "USD"), &coins),
            Some(MarketMatch::of("xyz:EUR", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "FXB", "FXB", "USD"), &coins),
            Some(MarketMatch::of("xyz:GBP", MatchKind::Proxy, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "FXY", "FXY", "USD"), &coins),
            Some(MarketMatch::of("xyz:JPY", MatchKind::Proxy, true))
        );
        for btc_etf in ["IBIT", "GBTC", "HODL", "EZBC"] {
            assert_eq!(
                match_instrument(
                    &inst(InstrumentKind::Stock, btc_etf, btc_etf, "USD"),
                    &coins
                ),
                Some(MarketMatch::of("BTC", MatchKind::Proxy, false))
            );
        }
        for eth_etf in ["ETHA", "ETHE", "ETHW"] {
            assert_eq!(
                match_instrument(
                    &inst(InstrumentKind::Stock, eth_etf, eth_etf, "USD"),
                    &coins
                ),
                Some(MarketMatch::of("ETH", MatchKind::Proxy, false))
            );
        }
        // Anteilsklassen-Proxy GOOG → xyz:GOOGL (Fallback io:GOOGL; direkter xyz:GOOG hat Vorrang)
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "GOOG", "GOOG", "USD"), &coins),
            Some(MarketMatch::of("xyz:GOOGL", MatchKind::Proxy, false))
        );
        let io_only = vec!["io:GOOGL".to_owned()];
        assert_eq!(
            match_instrument(
                &inst(InstrumentKind::Stock, "GOOG", "GOOG", "USD"),
                &io_only
            ),
            Some(MarketMatch::of("io:GOOGL", MatchKind::Proxy, false))
        );
        let with_direct_goog = vec!["xyz:GOOG".to_owned(), "xyz:GOOGL".to_owned()];
        assert_eq!(
            match_instrument(
                &inst(InstrumentKind::Stock, "GOOG", "GOOG", "USD"),
                &with_direct_goog
            ),
            Some(MarketMatch::of("xyz:GOOG", MatchKind::Direct, false))
        );
        // Direkte Aktien: Vorrang xyz > para > io
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "NVDA", "NVDA", "USD"), &coins),
            Some(MarketMatch::of("xyz:NVDA", MatchKind::Direct, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "SMH", "SMH", "USD"), &coins),
            Some(MarketMatch::of("xyz:SMH", MatchKind::Direct, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "MELI", "MELI", "USD"), &coins),
            Some(MarketMatch::of("para:MELI", MatchKind::Direct, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "IONQ", "IONQ", "USD"), &coins),
            Some(MarketMatch::of("io:IONQ", MatchKind::Direct, false))
        );
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "ANT", "ANT", "USD"), &coins),
            Some(MarketMatch::of("xyz:ANT", MatchKind::Direct, false))
        );
        // Kollisionsschutz: Colgate-Palmolive (CL), Barrick (GOLD), Pre-IPO (ANTH), Krypto (BTC, HYPE2)
        for bad_stock in ["CL", "GOLD", "ANTH", "BTC", "ETH", "EUR", "10Y", "HYPE2"] {
            assert_eq!(
                match_instrument(
                    &inst(InstrumentKind::Stock, bad_stock, bad_stock, "USD"),
                    &coins
                ),
                None,
                "{bad_stock} darf nicht als Aktie passen"
            );
        }
        // Nicht-USD wird abgelehnt.
        assert_eq!(
            match_instrument(&inst(InstrumentKind::Stock, "NVDA", "NVDA", "EUR"), &coins),
            None
        );
    }

    #[test]
    fn basis_implied_price_preserves_percentage_move_and_ohlc() {
        // Nutzerbeispiel: ES 6050, Hyperliquid 6000.
        let anchor = Anchor::new(1_796_000_000, 6050.0, 6000.0, false).unwrap();
        assert!(anchor.sanity_check(MatchKind::Future));
        assert!((anchor.basis_percent().unwrap() - (50.0 / 6000.0 * 100.0)).abs() < 1e-12);
        // -1 % auf Hyperliquid (6000 → 5940) ergibt exakt -1 % auf ES (6050 → 5989.50).
        assert_eq!(anchor.implied_price(5940.0, 2), Some(5989.5));
        assert!((anchor.change_percent(5940.0).unwrap() - (-1.0)).abs() < 1e-12);
        // 6050 * 5950 / 6000 = 5999.5833... → sauber 5999.58 (2 Stellen, kein 8-Stellen-Rauschen).
        assert_eq!(anchor.implied_price(5950.0, 2), Some(5999.58));
        // OHLC-Kerze bleibt gültig.
        let hl_bar = Bar {
            time: 1_796_000_300,
            open: 6000.0,
            high: 6030.0,
            low: 5940.0,
            close: 5950.0,
            volume: 0.0,
        };
        let imp = anchor.implied_bar(&hl_bar, 2).unwrap();
        assert_eq!(
            imp,
            Bar {
                time: 1_796_000_300,
                open: 6050.0,
                high: 6080.25,
                low: 5989.5,
                close: 5999.58,
                volume: 0.0,
            }
        );
        assert!(imp.validate().is_ok());

        // Skalierter Proxy: SPY 605 gegen xyz:SP500 6000 (≈ 1:10).
        let spy = Anchor::new(1_796_000_000, 605.0, 6000.0, false).unwrap();
        assert!(spy.sanity_check(MatchKind::Proxy));
        assert!(!spy.sanity_check(MatchKind::Direct));
        assert_eq!(spy.implied_price(5940.0, 2), Some(598.95));

        // Bitcoin-ETF-Proxy (synthetische Preise): IBIT 50.00 gegen BTC 100 000.0
        // (Umrechnungsfaktor 0.0005 BTC/Anteil); -10 % auf BTC ergibt exakt 45.00.
        let ibit = Anchor::new(1_796_000_000, 50.0, 100_000.0, false).unwrap();
        assert!(ibit.sanity_check(MatchKind::Proxy));
        assert_eq!(ibit.implied_price(90_000.0, 2), Some(45.0));
        assert!((ibit.change_percent(90_000.0).unwrap() - (-10.0)).abs() < 1e-12);
        let btc_bar = Bar {
            time: 1_796_000_300,
            open: 100_000.0,
            high: 102_000.0,
            low: 88_000.0,
            close: 90_000.0,
            volume: 0.0,
        };
        let imp_ibit = ibit.implied_bar(&btc_bar, 2).unwrap();
        assert!(imp_ibit.validate().is_ok());
        assert_eq!(imp_ibit.open, 50.0);
        assert_eq!(imp_ibit.high, 51.0);
        assert_eq!(imp_ibit.low, 44.0);
        assert_eq!(imp_ibit.close, 45.0);

        // Kehrwert (6J in USD/JPY gegen xyz:JPY in JPY/USD): High und Low tauschen.
        let jpy = Anchor::new(1_796_000_000, 0.00625, 160.0, true).unwrap();
        assert!(jpy.sanity_check(MatchKind::Future));
        assert_eq!(jpy.basis_percent(), None);
        let jpy_bar = Bar {
            time: 1_796_000_300,
            open: 160.0,
            high: 162.0,
            low: 158.0,
            close: 161.6,
            volume: 0.0,
        };
        let imp_jpy = jpy.implied_bar(&jpy_bar, 6).unwrap();
        assert!(imp_jpy.validate().is_ok());
        assert!(imp_jpy.high > imp_jpy.open && imp_jpy.low < imp_jpy.open);
        assert!(imp_jpy.close < imp_jpy.open);

        // Invertierter FX-ETF-Proxy (FXY gegen xyz:JPY): steigendes USD/JPY senkt FXY.
        let fxy = Anchor::new(1_796_000_000, 60.0, 150.0, true).unwrap();
        assert!(fxy.sanity_check(MatchKind::Proxy));
        assert_eq!(fxy.basis_percent(), None);
        assert_eq!(fxy.implied_price(153.0, 2), Some(58.82));
        assert!(
            (fxy.change_percent(153.0).unwrap() - ((150.0 / 153.0 - 1.0) * 100.0)).abs() < 1e-12
        );
    }

    #[test]
    fn weekend_window_handles_futures_stocks_and_dst() {
        // Winterzeit (EST/CST): Fr 4.12.2026 bis Mo 7.12.2026.
        // Futures: Fr 16:00 CST (22:00 UTC) bis So 17:00 CST (23:00 UTC).
        assert_eq!(
            weekend_window(InstrumentKind::Future, "USD", ts("2026-12-04T21:59:59Z")),
            None
        );
        let fw = weekend_window(InstrumentKind::Future, "USD", ts("2026-12-04T22:00:00Z")).unwrap();
        assert_eq!(fw.start, ts("2026-12-04T22:00:00Z").as_second());
        assert_eq!(fw.end, ts("2026-12-06T23:00:00Z").as_second());
        assert_eq!(
            weekend_window(InstrumentKind::Future, "USD", ts("2026-12-06T22:59:59Z")),
            Some(fw)
        );
        assert_eq!(
            weekend_window(InstrumentKind::Future, "USD", ts("2026-12-06T23:00:00Z")),
            None
        );

        // Aktien: Fr 16:00 EST (21:00 UTC) bis Mo 09:30 EST (14:30 UTC).
        assert_eq!(
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-04T20:59:59Z")),
            None
        );
        let sw = weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-04T21:00:00Z")).unwrap();
        assert_eq!(sw.start, ts("2026-12-04T21:00:00Z").as_second());
        assert_eq!(sw.end, ts("2026-12-07T14:30:00Z").as_second());
        assert_eq!(
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-07T14:29:59Z")),
            Some(sw)
        );
        assert_eq!(
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-07T14:30:00Z")),
            None
        );

        // Zeitumstellung am 1.11.2026 (Ende Sommerzeit):
        // Fr 30.10. 16:00 CDT = 21:00 UTC, So 1.11. 17:00 CST = 23:00 UTC (50 h statt 49 h).
        let dst =
            weekend_window(InstrumentKind::Future, "USD", ts("2026-10-31T12:00:00Z")).unwrap();
        assert_eq!(dst.start, ts("2026-10-30T21:00:00Z").as_second());
        assert_eq!(dst.end, ts("2026-11-01T23:00:00Z").as_second());
        assert_eq!(dst.end - dst.start, 50 * 3600);
    }

    #[test]
    fn anchor_time_handles_intraday_4h_daily_early_close_and_staleness() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let chi = TimeZone::get("America/Chicago").unwrap();
        let sw = weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-05T12:00:00Z")).unwrap();
        let fw = weekend_window(InstrumentKind::Future, "USD", ts("2026-12-05T12:00:00Z")).unwrap();
        let mk = |iso: &str| Bar {
            time: ts(iso).as_second(),
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 0.0,
        };
        // SPY 5m letzter Balken Fr 15:55 EST (20:55 UTC) → 21:00 UTC.
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T20:55:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            Some(ts("2026-12-04T21:00:00Z").as_second())
        );
        // SPY 4h letzter Balken Fr 13:30 EST (18:30 UTC) → geklemmt auf 16:00 EST (21:00 UTC).
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T18:30:00Z"),
                BarSize::H4,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            Some(ts("2026-12-04T21:00:00Z").as_second())
        );
        // Tageskerze Fr 00:00 EST (05:00 UTC), erst nach Schluss gespeichert → 16:00 EST.
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start + 60),
                sw
            ),
            Some(ts("2026-12-04T21:00:00Z").as_second())
        );
        // Dieselbe Freitags-Tageskerze, aber um 10:00 EST (15:00 UTC) gecacht (oder ohne saved_at):
        // unvollständig → abgelehnt!
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(ts("2026-12-04T15:00:00Z").as_second()),
                sw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                None,
                sw
            ),
            None
        );
        // COMEX-Future in US/Eastern (z. B. GC): Tageskerze Fr 00:00 EST (= Do 23:00 CST)
        // muss als Freitag erkannt werden und auf Fr 16:00 CST (22:00 UTC) ankern!
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Future,
                "USD",
                &ny,
                Some(fw.start),
                fw
            ),
            Some(ts("2026-12-04T22:00:00Z").as_second())
        );
        // Stale-Cache von Mittwoch oder Freitagvormittag (11:00 EST): abgelehnt!
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-02T20:55:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T16:00:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-02T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            None
        );
        // Dünn gehandelte Aktie: letzte 5m-Kerze 15:40–15:45 EST.
        // Vor 16:00 EST gecacht (15:46 EST) → noch kein Schlussnachweis → abgelehnt!
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T20:40:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(ts("2026-12-04T20:46:00Z").as_second()),
                sw
            ),
            None
        );
        // Erst wenn IB mindestens bis 16:00 EST abdeckte, gilt 15:45 EST als Schlussanker.
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T20:40:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            Some(ts("2026-12-04T20:45:00Z").as_second())
        );
        // Black Friday 2026-11-27: US-Aktien schließen um 13:00 EST (18:00 UTC).
        let bf_sw =
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-11-28T12:00:00Z")).unwrap();
        assert_eq!(bf_sw.start, ts("2026-11-27T18:00:00Z").as_second());
        // Sowohl 5m, 4h (09:30..13:30 EST) als auch 1D ankern exakt auf 13:00 EST!
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T17:55:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(bf_sw.start),
                bf_sw
            ),
            Some(ts("2026-11-27T18:00:00Z").as_second())
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T14:30:00Z"),
                BarSize::H4,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(bf_sw.start),
                bf_sw
            ),
            Some(ts("2026-11-27T18:00:00Z").as_second())
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T05:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(bf_sw.start),
                bf_sw
            ),
            Some(ts("2026-11-27T18:00:00Z").as_second())
        );
        // Black Friday Futures: 5m bis 12:15 CST (18:15 UTC) ankert exakt;
        // 30m/1h/4h/1D werden abgelehnt, weil sie 12:15 nicht treffen.
        let bf_fw =
            weekend_window(InstrumentKind::Future, "USD", ts("2026-11-28T12:00:00Z")).unwrap();
        assert_eq!(
            weekend_refresh_bar_size(InstrumentKind::Future, bf_fw),
            BarSize::M5
        );
        assert_eq!(
            weekend_refresh_bar_size(InstrumentKind::Future, fw),
            BarSize::H1
        );
        assert_eq!(
            weekend_refresh_bar_size(InstrumentKind::Stock, bf_sw),
            BarSize::H1
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T18:10:00Z"),
                BarSize::M5,
                InstrumentKind::Future,
                "USD",
                &chi,
                Some(bf_fw.start),
                bf_fw
            ),
            Some(ts("2026-11-27T18:15:00Z").as_second())
        );
        // Vor 16:00 CST gecacht (z. B. 12:16 CST) genügt noch nicht als Schlussnachweis.
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T18:10:00Z"),
                BarSize::M5,
                InstrumentKind::Future,
                "USD",
                &chi,
                Some(ts("2026-11-27T18:16:00Z").as_second()),
                bf_fw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T18:00:00Z"),
                BarSize::H1,
                InstrumentKind::Future,
                "USD",
                &chi,
                Some(bf_fw.start),
                bf_fw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T18:00:00Z"),
                BarSize::M30,
                InstrumentKind::Future,
                "USD",
                &chi,
                Some(bf_fw.start),
                bf_fw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-27T06:00:00Z"),
                BarSize::D1,
                InstrumentKind::Future,
                "USD",
                &chi,
                Some(bf_fw.start),
                bf_fw
            ),
            None
        );
        // Karfreitag 2026-04-03 (Ostern 2026-04-05): Wochenende beginnt Do 16:00 EDT (20:00 UTC).
        let gf_sw =
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-04-03T12:00:00Z")).unwrap();
        assert_eq!(gf_sw.start, ts("2026-04-02T20:00:00Z").as_second());
        assert_eq!(
            anchor_time_of(
                &mk("2026-04-02T04:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(gf_sw.start),
                gf_sw
            ),
            Some(ts("2026-04-02T20:00:00Z").as_second())
        );
        // Independence Day am Samstag (2026-07-04): Freitag 2026-07-03 ist ganztägig
        // geschlossen (beobachteter Feiertag) → Schluss Do 2026-07-02 16:00 EDT (20:00 UTC).
        let jul4_sat =
            weekend_window(InstrumentKind::Stock, "USD", ts("2026-07-03T12:00:00Z")).unwrap();
        assert_eq!(jul4_sat.start, ts("2026-07-02T20:00:00Z").as_second());
        assert_eq!(
            anchor_time_of(
                &mk("2026-07-02T04:00:00Z"),
                BarSize::D1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(jul4_sat.start),
                jul4_sat
            ),
            Some(ts("2026-07-02T20:00:00Z").as_second())
        );
        // Independence Day am Freitag (2025-07-04): Do 2025-07-03 verkürzt (13:00 EDT = 17:00 UTC).
        let jul4_fri =
            weekend_window(InstrumentKind::Stock, "USD", ts("2025-07-04T12:00:00Z")).unwrap();
        assert_eq!(jul4_fri.start, ts("2025-07-03T17:00:00Z").as_second());
        // Wochenkerze & IB-Kerze nach Wochenendbeginn: None.
        assert_eq!(
            anchor_time_of(
                &mk("2026-11-30T05:00:00Z"),
                BarSize::W1,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start),
                sw
            ),
            None
        );
        assert_eq!(
            anchor_time_of(
                &mk("2026-12-04T21:00:00Z"),
                BarSize::M5,
                InstrumentKind::Stock,
                "USD",
                &ny,
                Some(sw.start + 300),
                sw
            ),
            None
        );
    }

    #[test]
    fn transform_never_emits_before_window_start_and_bucket_matches_full() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let sw = weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-05T12:00:00Z")).unwrap();
        // Anker 10 min vor Schluss (dünne Aktie), Rohkerze vor window.start darf nie erscheinen!
        let anchor = Anchor::new(sw.start - 600, 100.0, 100.0, false).unwrap();
        let raw = vec![
            Bar {
                time: sw.start - 300,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 0.0,
            },
            Bar {
                time: sw.start,
                open: 100.5,
                high: 102.0,
                low: 100.0,
                close: 101.0,
                volume: 0.0,
            },
        ];
        let out = transform_weekend_bars(anchor, BarSize::M5, &ny, sw.start - 900, sw, &raw, 2);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time, sw.start);
        assert_eq!(
            transform_weekend_bucket(
                anchor,
                BarSize::M5,
                &ny,
                sw.start - 900,
                sw,
                &raw,
                raw[0],
                2
            ),
            None
        );
        assert_eq!(
            transform_weekend_bucket(
                anchor,
                BarSize::M5,
                &ny,
                sw.start - 900,
                sw,
                &raw,
                raw[1],
                2
            ),
            Some(out[0])
        );

        // 4h-Bucket-Korrektur im ersten Eimer (nicht Tail!) stimmt exakt mit Vollumrechnung überein.
        let mut h1: Vec<Bar> = (0..6)
            .map(|k| Bar {
                time: sw.start + k * 3600,
                open: 100.0 + k as f64,
                high: 102.0 + k as f64,
                low: 99.0 + k as f64,
                close: 101.0 + k as f64,
                volume: 0.0,
            })
            .collect();
        h1[1].high = 120.0;
        let full = transform_weekend_bars(anchor, BarSize::H4, &ny, sw.start - 3600, sw, &h1, 2);
        let bucket0 =
            transform_weekend_bucket(anchor, BarSize::H4, &ny, sw.start - 3600, sw, &h1, h1[1], 2);
        assert_eq!(bucket0, Some(full[0]));
        assert_eq!(bucket0.unwrap().high, 120.0);
    }

    #[test]
    fn aggregate_and_compose_keep_order_and_drop_when_ib_reopens() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let sw = weekend_window(InstrumentKind::Stock, "USD", ts("2026-12-05T12:00:00Z")).unwrap();
        let anchor = Anchor::new(sw.start, 605.0, 6000.0, false).unwrap();
        let h1: Vec<Bar> = (0..6)
            .map(|k| Bar {
                time: sw.start + k * 3600,
                open: 6000.0 + k as f64 * 10.0,
                high: 6020.0 + k as f64 * 10.0,
                low: 5990.0 + k as f64 * 10.0,
                close: 6010.0 + k as f64 * 10.0,
                volume: 0.0,
            })
            .collect();
        let h4 = transform_weekend_bars(anchor, BarSize::H4, &ny, sw.start - 3600, sw, &h1, 2);
        assert_eq!(h4.len(), 2);
        assert_eq!(h4[0].time, sw.start);
        assert_eq!(h4[1].time, sw.start + 4 * 3600);
        // Tageskerze am Samstag (Sa 00:00 EST = 05:00 UTC).
        let sat_h1 = vec![
            Bar {
                time: ts("2026-12-05T05:00:00Z").as_second(),
                open: 6000.0,
                high: 6060.0,
                low: 5980.0,
                close: 6030.0,
                volume: 0.0,
            },
            Bar {
                time: ts("2026-12-05T06:00:00Z").as_second(),
                open: 6030.0,
                high: 6090.0,
                low: 6010.0,
                close: 6060.0,
                volume: 0.0,
            },
        ];
        let d1 = transform_weekend_bars(
            anchor,
            BarSize::D1,
            &ny,
            ts("2026-12-04T05:00:00Z").as_second(),
            sw,
            &sat_h1,
            2,
        );
        assert_eq!(d1.len(), 1);
        assert_eq!(d1[0].time, ts("2026-12-05T05:00:00Z").as_second());
        assert_eq!(d1[0].open, 605.0);
        assert_eq!(d1[0].close, 611.05);

        // compose_bars hängt an, und lässt alles fallen, sobald IB wieder liefert.
        let fri = Bar {
            time: sw.start - 300,
            open: 604.0,
            high: 605.5,
            low: 603.5,
            close: 605.0,
            volume: 0.0,
        };
        let (both, from) = compose_bars(&[fri], &h4, Some(sw));
        assert_eq!(both.len(), 3);
        assert_eq!(from, Some(sw.start));
        let reopened = Bar {
            time: sw.end,
            open: 606.0,
            high: 607.0,
            low: 605.5,
            close: 606.5,
            volume: 0.0,
        };
        let (only_ib, from) = compose_bars(&[fri, reopened], &h4, Some(sw));
        assert_eq!(only_ib.len(), 2);
        assert_eq!(from, None);
    }

    proptest::proptest! {
        #[test]
        fn implied_bars_always_validate_and_respect_decimals(
            ib_anchor in 1.0f64..100_000.0,
            hl_anchor in 0.5f64..100_000.0,
            lo in 0.5f64..50_000.0,
            d_open in 0.0f64..1_000.0,
            d_close in 0.0f64..1_000.0,
            d_high in 0.0f64..1_000.0,
            inverted in proptest::bool::ANY,
            decimals in 0u32..=6,
        ) {
            let open = lo + d_open;
            let close = lo + d_close;
            let high = open.max(close) + d_high;
            let raw = Bar { time: 1_796_000_000, open, high, low: lo, close, volume: 0.0 };
            let anchor = Anchor::new(1_795_999_700, ib_anchor, hl_anchor, inverted).unwrap();
            if let Some(bar) = anchor.implied_bar(&raw, decimals) {
                proptest::prop_assert!(bar.validate().is_ok());
                for v in [bar.open, bar.high, bar.low, bar.close] {
                    proptest::prop_assert!(crate::decimal::shortest_decimals(v) <= decimals);
                }
            }
        }
    }

    #[test]
    fn extended_hours_stock_weekend_window_waits_for_20_et_and_ends_at_04_et() {
        // Freitag 18:00 New York (= 23:00 UTC im Dezember): RTH schon zu, ETH läuft noch.
        let fri_eth: Timestamp = "2026-12-04T23:00:00Z".parse().unwrap();
        assert!(weekend_window(InstrumentKind::Stock, "USD", fri_eth).is_some());
        assert!(weekend_window_for(InstrumentKind::Stock, "USD", true, fri_eth).is_none());
        // Samstag 12:00 UTC: beide im Wochenende.
        let sat: Timestamp = "2026-12-05T12:00:00Z".parse().unwrap();
        let w = weekend_window_for(InstrumentKind::Stock, "USD", true, sat).unwrap();
        assert!(w.start < sat.as_second() && sat.as_second() < w.end);
        // Montag 06:00 New York (= 11:00 UTC im Dezember): RTH noch zu, ETH schon offen.
        let mon_eth: Timestamp = "2026-12-07T11:00:00Z".parse().unwrap();
        assert!(weekend_window(InstrumentKind::Stock, "USD", mon_eth).is_some());
        assert!(weekend_window_for(InstrumentKind::Stock, "USD", true, mon_eth).is_none());
    }
}
