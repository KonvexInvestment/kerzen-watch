//! Kontraktauflösung (Plan S1.4), rein und mit eingesetzter Uhr testbar.
//!
//! Der IB-Adapter wandelt jede Antwort von `contract_details` in einen
//! [`Candidate`]. Hier wird daraus genau ein Kontrakt gewählt:
//! 1. Filter je Instrument (Handelsklasse, Multiplikator, Art, Währung),
//! 2. erst danach `--month` oder die Wahl des nächsten nicht abgelaufenen
//!    Kontrakts.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use kw_core::{Instrument, InstrumentKind};

/// Was auf der Kommandozeile steht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstrumentSpec {
    /// US-Aktie oder ETF; `exchange` wählt bei mehreren Treffern die Primärbörse.
    Stock {
        symbol: String,
        exchange: Option<String>,
    },
    Future(FutureRoot),
}

/// Unterstützte Futures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FutureRoot {
    /// Cboe-VIX-Future, Monatskontrakt.
    Vx,
    /// CME E-mini Russell 2000.
    Rty,
}

/// Abfrage an `contract_details`, ohne ibapi-Typen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractQuery {
    pub symbol: &'static str,
    pub sec_type: &'static str,
    pub exchange: &'static str,
    pub currency: &'static str,
}

/// Regeln je Futures-Wurzel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FutureRules {
    pub query_symbol: &'static str,
    pub exchange: &'static str,
    pub trading_class: &'static str,
    pub multiplier: f64,
    pub close: CloseTime,
}

/// Schlusszeit des auslaufenden Kontrakts am letzten Handelstag, in Börsenzeit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseTime {
    pub time_zone: &'static str,
    pub hour: i8,
    pub minute: i8,
    pub source: &'static str,
}

impl FutureRoot {
    pub fn rules(self) -> FutureRules {
        match self {
            // Cboe: „Trading hours for expiring VX futures contracts end at
            // 8:00 a.m. Chicago time on the final settlement date.“
            // Monatskontrakte haben das Kürzel „VX“ ohne Wochennummer;
            // Wochenkontrakte heißen „VX“ plus Wochennummer (VX01–VX53).
            // Mini-VIX (VXM) hat Multiplikator 100.
            FutureRoot::Vx => FutureRules {
                query_symbol: "VIX",
                exchange: "CFE",
                trading_class: "VX",
                multiplier: 1000.0,
                close: CloseTime {
                    time_zone: "America/Chicago",
                    hour: 8,
                    minute: 0,
                    source: "https://www.cboe.com/tradable_products/vix/vix_futures/specifications",
                },
            },
            // CME: „Trading terminates at 9:30 a.m. ET on the 3rd Friday of
            // the contract month.“ (RTY, Vertragsseite und Clearing-Notiz)
            FutureRoot::Rty => FutureRules {
                query_symbol: "RTY",
                exchange: "CME",
                trading_class: "RTY",
                multiplier: 50.0,
                close: CloseTime {
                    time_zone: "America/New_York",
                    hour: 9,
                    minute: 30,
                    source: "https://www.cmegroup.com/markets/equities/russell/e-mini-russell-2000.contractSpecs.html",
                },
            },
        }
    }
}

impl InstrumentSpec {
    /// `VX` und `RTY` sind Futures, alles andere eine Aktie.
    pub fn parse(symbol: &str, exchange: Option<&str>) -> InstrumentSpec {
        match symbol.to_ascii_uppercase().as_str() {
            "VX" => InstrumentSpec::Future(FutureRoot::Vx),
            "RTY" => InstrumentSpec::Future(FutureRoot::Rty),
            other => InstrumentSpec::Stock {
                symbol: other.to_owned(),
                exchange: exchange.map(str::to_ascii_uppercase),
            },
        }
    }

    /// Abfrage an `contract_details`. Für Aktien liefert der Aufrufer das
    /// Symbol, deshalb gibt es hier nur die festen Teile.
    pub fn query(&self) -> (String, ContractQuery) {
        match self {
            InstrumentSpec::Stock { symbol, .. } => (
                symbol.clone(),
                ContractQuery {
                    symbol: "",
                    sec_type: "STK",
                    exchange: "SMART",
                    currency: "USD",
                },
            ),
            InstrumentSpec::Future(root) => {
                let r = root.rules();
                (
                    r.query_symbol.to_owned(),
                    ContractQuery {
                        symbol: r.query_symbol,
                        sec_type: "FUT",
                        exchange: r.exchange,
                        currency: "USD",
                    },
                )
            }
        }
    }

    /// `true` = nur reguläre Handelszeit (Aktien), `false` = volle Zeit (Futures).
    pub fn use_rth(&self) -> bool {
        matches!(self, InstrumentSpec::Stock { .. })
    }
}

/// Ein Treffer aus `contract_details`, ohne ibapi-Typen.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub con_id: i64,
    pub sec_type: String,
    pub symbol: String,
    pub local_symbol: String,
    pub exchange: String,
    pub primary_exchange: String,
    pub currency: String,
    pub trading_class: String,
    /// Wie IB ihn liefert, etwa `"1000"`; bei Aktien leer.
    pub multiplier: String,
    /// `JJJJMM`, bei Aktien leer.
    pub contract_month: String,
    pub last_trade_date: Option<Date>,
    pub min_tick: f64,
    pub time_zone: String,
}

impl Candidate {
    fn multiplier_value(&self) -> Option<f64> {
        self.multiplier.trim().parse().ok()
    }

    /// Kurzbeschreibung für Fehlermeldungen.
    pub fn describe(&self) -> String {
        format!(
            "{} conId {} Klasse {} Mult {} Monat {} letzter Tag {} Börse {}/{}",
            self.local_symbol,
            self.con_id,
            self.trading_class,
            if self.multiplier.is_empty() {
                "-"
            } else {
                &self.multiplier
            },
            if self.contract_month.is_empty() {
                "-"
            } else {
                &self.contract_month
            },
            self.last_trade_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "-".into()),
            self.exchange,
            if self.primary_exchange.is_empty() {
                "-"
            } else {
                &self.primary_exchange
            },
        )
    }

    /// Übernahme ins Kernmodell.
    pub fn to_instrument(&self, kind: InstrumentKind) -> Instrument {
        Instrument {
            con_id: self.con_id,
            kind,
            symbol: self.symbol.clone(),
            local_symbol: self.local_symbol.clone(),
            exchange: self.exchange.clone(),
            primary_exchange: (!self.primary_exchange.is_empty())
                .then(|| self.primary_exchange.clone()),
            trading_class: self.trading_class.clone(),
            currency: self.currency.clone(),
            multiplier: self.multiplier_value(),
            min_tick: self.min_tick,
            time_zone: self.time_zone.clone(),
            contract_month: (!self.contract_month.is_empty()).then(|| self.contract_month.clone()),
            last_trade_date: self.last_trade_date,
        }
    }
}

/// Warum keine eindeutige Wahl möglich war.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectError {
    /// Nach den Filtern blieb nichts übrig.
    NoMatch { received: usize },
    /// Mehrere Aktien passen; `--exchange` wählt.
    Ambiguous(Vec<String>),
    /// `--month` passt zu keinem gefilterten Kontrakt.
    MonthNotFound {
        month: String,
        available: Vec<String>,
    },
    /// `--month` passt, der Kontrakt ist aber abgelaufen.
    MonthExpired {
        month: String,
        expired_at: Timestamp,
    },
    /// Alle gefilterten Kontrakte sind abgelaufen.
    AllExpired,
    /// Ein gefilterter Kontrakt hat keinen letzten Handelstag.
    MissingLastTradeDate(String),
    /// `--month` hat nicht das Format JJJJ-MM.
    BadMonth(String),
    /// Zeitzone der Schlusszeit unbekannt (sollte nie vorkommen).
    TimeZone(String),
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectError::NoMatch { received } => write!(
                f,
                "kein passender Kontrakt ({received} Treffer vor den Filtern)"
            ),
            SelectError::Ambiguous(list) => write!(
                f,
                "mehrdeutig, --exchange wählt die Primärbörse:\n  {}",
                list.join("\n  ")
            ),
            SelectError::MonthNotFound { month, available } => {
                write!(
                    f,
                    "kein Kontrakt für {month}; vorhanden: {}",
                    available.join(", ")
                )
            }
            SelectError::MonthExpired { month, expired_at } => {
                write!(f, "Kontrakt {month} ist seit {expired_at} abgelaufen")
            }
            SelectError::AllExpired => write!(f, "alle passenden Kontrakte sind abgelaufen"),
            SelectError::MissingLastTradeDate(c) => write!(f, "kein letzter Handelstag bei {c}"),
            SelectError::BadMonth(m) => write!(f, "--month {m:?}: erwartet JJJJ-MM"),
            SelectError::TimeZone(e) => write!(f, "Zeitzone: {e}"),
        }
    }
}

impl std::error::Error for SelectError {}

/// `JJJJ-MM` → `JJJJMM`.
pub fn parse_month(text: &str) -> Result<String, SelectError> {
    let bad = || SelectError::BadMonth(text.to_owned());
    let (y, m) = text.split_once('-').ok_or_else(bad)?;
    if y.len() != 4 || m.len() != 2 || !y.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let month = u8::from_str(m).map_err(|_| bad())?;
    if !(1..=12).contains(&month) {
        return Err(bad());
    }
    Ok(format!("{y}{m}"))
}

/// Ende des Handels: letzter Handelstag plus Schlusszeit in Börsenzeit.
pub fn expires_at(last_trade_date: Date, close: CloseTime) -> Result<Timestamp, SelectError> {
    let tz = TimeZone::get(close.time_zone).map_err(|e| SelectError::TimeZone(e.to_string()))?;
    let time = Time::new(close.hour, close.minute, 0, 0)
        .map_err(|e| SelectError::TimeZone(e.to_string()))?;
    last_trade_date
        .to_datetime(time)
        .to_zoned_datetime(tz)
        .map(|z| z.timestamp())
        .map_err(|e| SelectError::TimeZone(e.to_string()))
}

/// Filter für Futures; wirkt vor dem Sortieren und vor `--month`.
pub fn future_filter(root: FutureRoot, c: &Candidate) -> bool {
    let r = root.rules();
    c.sec_type == "FUT"
        && c.currency == "USD"
        && c.exchange == r.exchange
        && c.trading_class == r.trading_class
        && c.multiplier_value() == Some(r.multiplier)
}

/// Wählt einen Futures-Kontrakt: mit `month` genau diesen, sonst den
/// nächsten, der zu `now` noch nicht abgelaufen ist.
pub fn select_future(
    root: FutureRoot,
    candidates: &[Candidate],
    month: Option<&str>,
    now: Timestamp,
) -> Result<Candidate, SelectError> {
    let close = root.rules().close;
    let mut filtered: Vec<(&Candidate, Timestamp)> = Vec::new();
    for c in candidates.iter().filter(|c| future_filter(root, c)) {
        let date = c
            .last_trade_date
            .ok_or_else(|| SelectError::MissingLastTradeDate(c.describe()))?;
        filtered.push((c, expires_at(date, close)?));
    }
    if filtered.is_empty() {
        return Err(SelectError::NoMatch {
            received: candidates.len(),
        });
    }
    filtered.sort_by_key(|&(c, at)| (at, c.con_id));

    if let Some(month) = month {
        let wanted = parse_month(month)?;
        let hits: Vec<_> = filtered
            .iter()
            .filter(|(c, _)| c.contract_month == wanted)
            .collect();
        return match hits.as_slice() {
            [] => Err(SelectError::MonthNotFound {
                month: month.to_owned(),
                available: filtered
                    .iter()
                    .map(|(c, _)| c.contract_month.clone())
                    .collect(),
            }),
            [(c, at)] if now >= *at => Err(SelectError::MonthExpired {
                month: month.to_owned(),
                expired_at: *at,
            }),
            [(c, _)] => Ok((*c).clone()),
            many => Err(SelectError::Ambiguous(
                many.iter().map(|(c, _)| c.describe()).collect(),
            )),
        };
    }

    let mut open = filtered.iter().filter(|(_, at)| now < *at);
    let first = open.next().ok_or(SelectError::AllExpired)?;
    if let Some(second) = open.next()
        && second.1 == first.1
    {
        return Err(SelectError::Ambiguous(vec![
            first.0.describe(),
            second.0.describe(),
        ]));
    }
    Ok(first.0.clone())
}

/// Wählt eine Aktie. Mehrere Treffer werden mit Liste abgewiesen, außer
/// `exchange` wählt genau einen über die Primärbörse.
pub fn select_stock(
    candidates: &[Candidate],
    exchange: Option<&str>,
) -> Result<Candidate, SelectError> {
    let filtered: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| c.sec_type == "STK" && c.currency == "USD")
        .filter(|c| exchange.is_none_or(|e| c.primary_exchange.eq_ignore_ascii_case(e)))
        .collect();
    match filtered.as_slice() {
        [] => Err(SelectError::NoMatch {
            received: candidates.len(),
        }),
        [one] => Ok((*one).clone()),
        many => Err(SelectError::Ambiguous(
            many.iter().map(|c| c.describe()).collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn fut(
        local: &str,
        class: &str,
        mult: &str,
        month: &str,
        last: Date,
        con_id: i64,
    ) -> Candidate {
        Candidate {
            con_id,
            sec_type: "FUT".into(),
            symbol: "VIX".into(),
            local_symbol: local.into(),
            exchange: "CFE".into(),
            primary_exchange: String::new(),
            currency: "USD".into(),
            trading_class: class.into(),
            multiplier: mult.into(),
            contract_month: month.into(),
            last_trade_date: Some(last),
            min_tick: 0.05,
            time_zone: "US/Central".into(),
        }
    }

    /// Selbst gebaute VX-Liste: Monatskontrakte Dez/Jan/Feb, ein näherer
    /// Wochenkontrakt und Mini-VIX (VXM). Keine Preise, keine Konten.
    fn vx_list() -> Vec<Candidate> {
        vec![
            fut("VXF7", "VX", "1000", "202701", date(2027, 1, 20), 3),
            fut("VX50Z6", "VX50", "1000", "202612", date(2026, 12, 9), 10),
            fut("VXMZ6", "VXM", "100", "202612", date(2026, 12, 16), 20),
            fut("VXZ6", "VX", "1000", "202612", date(2026, 12, 16), 2),
            fut("VXG7", "VX", "1000", "202702", date(2027, 2, 17), 4),
        ]
    }

    fn rty_list() -> Vec<Candidate> {
        let mk = |local: &str, month: &str, last, id| Candidate {
            symbol: "RTY".into(),
            exchange: "CME".into(),
            trading_class: "RTY".into(),
            multiplier: "50".into(),
            min_tick: 0.1,
            ..fut(local, "RTY", "50", month, last, id)
        };
        vec![
            mk("RTYH7", "202703", date(2027, 3, 19), 31),
            mk("RTYZ6", "202612", date(2026, 12, 18), 30),
            // Micro (M2K) hätte eine andere Klasse und Multiplikator 5
            Candidate {
                trading_class: "M2K".into(),
                multiplier: "5".into(),
                ..mk("M2KZ6", "202612", date(2026, 12, 18), 40)
            },
        ]
    }

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn vx_default_is_monthly_and_rolls_at_close_time() {
        // Schlusszeit VXZ6: 16.12.2026 08:00 Chicago = 14:00 UTC (CST, UTC−6).
        let before = at("2026-12-16T13:59:59Z");
        let after = at("2026-12-16T14:00:00Z");
        let list = vx_list();
        assert_eq!(
            select_future(FutureRoot::Vx, &list, None, at("2026-11-30T12:00:00Z"))
                .unwrap()
                .local_symbol,
            "VXZ6"
        );
        assert_eq!(
            select_future(FutureRoot::Vx, &list, None, before)
                .unwrap()
                .local_symbol,
            "VXZ6"
        );
        assert_eq!(
            select_future(FutureRoot::Vx, &list, None, after)
                .unwrap()
                .local_symbol,
            "VXF7"
        );
    }

    #[test]
    fn vx_never_picks_weekly_or_mini() {
        // Der Wochenkontrakt VX50Z6 verfällt früher, wird aber nie gewählt.
        let list = vx_list();
        let chosen =
            select_future(FutureRoot::Vx, &list, None, at("2026-12-01T00:00:00Z")).unwrap();
        assert_eq!(chosen.local_symbol, "VXZ6");
        assert!(!future_filter(FutureRoot::Vx, &list[1]), "Wochenkontrakt");
        assert!(!future_filter(FutureRoot::Vx, &list[2]), "Mini-VIX");
    }

    #[test]
    fn rty_rolls_at_0930_eastern() {
        // 18.12.2026 09:30 New York = 14:30 UTC (EST, UTC−5).
        let list = rty_list();
        assert_eq!(
            select_future(FutureRoot::Rty, &list, None, at("2026-12-18T14:29:59Z"))
                .unwrap()
                .local_symbol,
            "RTYZ6"
        );
        assert_eq!(
            select_future(FutureRoot::Rty, &list, None, at("2026-12-18T14:30:00Z"))
                .unwrap()
                .local_symbol,
            "RTYH7"
        );
    }

    #[test]
    fn month_selects_after_filtering() {
        let list = vx_list();
        let now = at("2026-11-30T12:00:00Z");
        // Für 2026-12 gibt es drei Rohtreffer (VXZ6, VX50Z6, VXMZ6); nach dem Filter genau einen.
        assert_eq!(
            select_future(FutureRoot::Vx, &list, Some("2026-12"), now)
                .unwrap()
                .local_symbol,
            "VXZ6"
        );
        assert_eq!(
            select_future(FutureRoot::Vx, &list, Some("2027-02"), now)
                .unwrap()
                .local_symbol,
            "VXG7"
        );
        assert_eq!(
            select_future(FutureRoot::Rty, &rty_list(), Some("2027-03"), now)
                .unwrap()
                .local_symbol,
            "RTYH7"
        );
        match select_future(FutureRoot::Vx, &list, Some("2027-06"), now) {
            Err(SelectError::MonthNotFound { available, .. }) => {
                assert_eq!(available, ["202612", "202701", "202702"])
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn expired_month_is_rejected() {
        let list = vx_list();
        match select_future(
            FutureRoot::Vx,
            &list,
            Some("2026-12"),
            at("2026-12-16T14:00:00Z"),
        ) {
            Err(SelectError::MonthExpired { expired_at, .. }) => {
                assert_eq!(expired_at, at("2026-12-16T14:00:00Z"))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn all_expired_and_no_match() {
        let list = vx_list();
        assert_eq!(
            select_future(FutureRoot::Vx, &list, None, at("2027-03-01T00:00:00Z")),
            Err(SelectError::AllExpired)
        );
        assert_eq!(
            select_future(
                FutureRoot::Vx,
                &list[1..3],
                None,
                at("2026-11-30T00:00:00Z")
            ),
            Err(SelectError::NoMatch { received: 2 })
        );
        assert_eq!(
            select_future(FutureRoot::Rty, &list, None, at("2026-11-30T00:00:00Z")),
            Err(SelectError::NoMatch { received: 5 })
        );
    }

    #[test]
    fn missing_last_trade_date_is_an_error() {
        let mut list = vx_list();
        list[0].last_trade_date = None;
        assert!(matches!(
            select_future(FutureRoot::Vx, &list, None, at("2026-11-30T00:00:00Z")),
            Err(SelectError::MissingLastTradeDate(_))
        ));
    }

    #[test]
    fn multiplier_is_compared_as_number() {
        let mut c = vx_list().remove(3);
        c.multiplier = "1000.0".into();
        assert!(future_filter(FutureRoot::Vx, &c));
        c.multiplier = "100".into();
        assert!(!future_filter(FutureRoot::Vx, &c));
    }

    #[test]
    fn month_format() {
        assert_eq!(parse_month("2027-03"), Ok("202703".into()));
        for bad in [
            "202703", "2027-3", "2027-13", "2027-00", "27-03", "2027/03", "abcd-01",
        ] {
            assert!(parse_month(bad).is_err(), "{bad}");
        }
    }

    fn stk(primary: &str, id: i64) -> Candidate {
        Candidate {
            con_id: id,
            sec_type: "STK".into(),
            symbol: "XYZ".into(),
            local_symbol: "XYZ".into(),
            exchange: "SMART".into(),
            primary_exchange: primary.into(),
            currency: "USD".into(),
            trading_class: "XYZ".into(),
            multiplier: String::new(),
            contract_month: String::new(),
            last_trade_date: None,
            min_tick: 0.01,
            time_zone: "US/Eastern".into(),
        }
    }

    #[test]
    fn stock_single_hit_and_ambiguity() {
        assert_eq!(select_stock(&[stk("ARCA", 1)], None).unwrap().con_id, 1);
        let two = [stk("NASDAQ", 1), stk("NYSE", 2)];
        match select_stock(&two, None) {
            Err(SelectError::Ambiguous(list)) => assert_eq!(list.len(), 2),
            other => panic!("{other:?}"),
        }
        assert_eq!(select_stock(&two, Some("nyse")).unwrap().con_id, 2);
        assert_eq!(
            select_stock(&two, Some("ARCA")),
            Err(SelectError::NoMatch { received: 2 })
        );
        assert_eq!(
            select_stock(&[], None),
            Err(SelectError::NoMatch { received: 0 })
        );
    }

    #[test]
    fn spec_parsing() {
        assert_eq!(
            InstrumentSpec::parse("vx", None),
            InstrumentSpec::Future(FutureRoot::Vx)
        );
        assert_eq!(
            InstrumentSpec::parse("RTY", Some("x")),
            InstrumentSpec::Future(FutureRoot::Rty)
        );
        assert_eq!(
            InstrumentSpec::parse("spy", Some("arca")),
            InstrumentSpec::Stock {
                symbol: "SPY".into(),
                exchange: Some("ARCA".into())
            }
        );
        assert!(InstrumentSpec::parse("SPY", None).use_rth());
        assert!(!InstrumentSpec::parse("VX", None).use_rth());
        let (sym, q) = InstrumentSpec::parse("VX", None).query();
        assert_eq!(
            (sym.as_str(), q.sec_type, q.exchange, q.currency),
            ("VIX", "FUT", "CFE", "USD")
        );
    }

    #[test]
    fn close_time_sources_are_recorded() {
        for root in [FutureRoot::Vx, FutureRoot::Rty] {
            assert!(root.rules().close.source.starts_with("https://"));
        }
    }
}
