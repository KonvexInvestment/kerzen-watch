//! Instrument, wie es aus den IB-Kontraktdetails übernommen wird.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::hours::MarketHours;

/// Art des Instruments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstrumentKind {
    /// US-Aktie oder ETF, reguläre Handelszeit.
    Stock,
    /// Bestimmter Futures-Kontrakt, volle Handelszeit.
    Future,
    /// US-Index wie SPX oder VIX, reguläre Handelszeit (Funktion „Optionen
    /// im Chart“: Basiswert von Indexoptionen).
    Index,
}

/// Ein aufgelöstes Instrument. Die conId bleibt für eine ganze Sitzung fest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub con_id: i64,
    pub kind: InstrumentKind,
    pub symbol: String,
    pub local_symbol: String,
    pub exchange: String,
    pub primary_exchange: Option<String>,
    pub trading_class: String,
    pub currency: String,
    /// Kontraktgröße; bei Aktien leer.
    pub multiplier: Option<f64>,
    pub min_tick: f64,
    /// Zeitzonenname, wie IB ihn meldet (etwa `US/Eastern`).
    pub time_zone: String,
    /// Kontraktmonat `JJJJMM`, nur bei Futures.
    pub contract_month: Option<String>,
    /// Letzter Handelstag in Börsenzeit, nur bei Futures.
    pub last_trade_date: Option<Date>,
    /// Reguläre Handelszeiten (`liquidHours`) aus IB-Kontraktdetails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquid_hours: Option<MarketHours>,
    /// Volle Handelszeiten (`tradingHours`) aus IB-Kontraktdetails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trading_hours: Option<MarketHours>,
}

impl Instrument {
    /// Börsenzeitzone nach [`crate::tz::normalize_time_zone`]: `EST` wird
    /// New York mit Sommerzeit, nicht die feste Zone UTC−5. `None` bei einem
    /// unbekannten Namen.
    pub fn exchange_time_zone(&self) -> Option<TimeZone> {
        crate::tz::exchange_zone(&self.time_zone)
    }

    /// Eigene IB-Sitzung für den Wochenendhandel mit derselben conId wie SMART.
    pub fn is_early(&self) -> bool {
        self.kind == InstrumentKind::Stock && self.exchange.eq_ignore_ascii_case("EARLY")
    }

    /// `true`, wenn das Instrument eine US-Aktie bzw. ein US-ETF ist, für die
    /// der Schalter „Vor-/Nachbörse Aktien (ETH)“ gilt (USD, Börsenzeitzone
    /// `America/New_York`). Ausländische Aktien (z. B. über conId in EUR)
    /// bleiben davon unberührt.
    pub fn supports_us_eth(&self) -> bool {
        self.kind == InstrumentKind::Stock
            && !self.is_early()
            && self.currency.eq_ignore_ascii_case("USD")
            && self
                .exchange_time_zone()
                .is_some_and(|tz| tz.iana_name() == Some("America/New_York"))
    }

    /// Passende IB-Handelszeiten für die gewählte Handelszeit (`extended_hours`):
    /// - Futures und US-Aktien mit ETH: ausschließlich volle `trading_hours`
    ///   (kein Ausweichen auf `liquid_hours`, sonst würden Overnight-/Vorbörsen-Kerzen
    ///   fälschlich als außerhalb der Sitzung gewertet);
    /// - Aktien mit RTH: ausschließlich `liquid_hours`;
    /// - Indizes: `liquid_hours`, sonst `trading_hours`.
    pub fn hours_for(&self, extended_hours: bool) -> Option<&MarketHours> {
        match self.kind {
            InstrumentKind::Future => self.trading_hours.as_ref(),
            InstrumentKind::Stock
                if self.is_early() || (extended_hours && self.supports_us_eth()) =>
            {
                self.trading_hours.as_ref()
            }
            InstrumentKind::Stock => self.liquid_hours.as_ref(),
            InstrumentKind::Index => self.liquid_hours.as_ref().or(self.trading_hours.as_ref()),
        }
    }

    /// `true`, wenn die passenden Handelszeiten fehlen oder `now_sec` nicht mehr
    /// abdecken (z. B. bei lang gecachten Futures-Kontrakten nach Ablauf des
    /// mehrtägigen IB-Kalenderfensters).
    pub fn hours_need_refresh(&self, now_sec: i64, extended_hours: bool) -> bool {
        self.hours_for(extended_hours)
            .is_none_or(|h| !h.is_covered(now_sec))
    }

    /// Prüft die Angaben, die eine Abfrage und die Anzeige festlegen: conId
    /// im IB-Bereich `1..=i32::MAX`, ein endlicher, positiver minTick und
    /// eine bekannte Zeitzone.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=i64::from(i32::MAX)).contains(&self.con_id) {
            return Err(format!(
                "conId {} außerhalb von 1..=2147483647",
                self.con_id
            ));
        }
        if !(self.min_tick.is_finite() && self.min_tick > 0.0) {
            return Err(format!(
                "minTick {} ist nicht endlich und positiv",
                self.min_tick
            ));
        }
        if crate::decimal::Tick::of(self.min_tick).is_none() {
            return Err(format!(
                "minTick {} hat mehr als {} Nachkommastellen oder ist zu groß",
                self.min_tick,
                crate::decimal::MAX_TICK_DECIMALS
            ));
        }
        if self.exchange_time_zone().is_none() {
            return Err(format!("unbekannte Zeitzone {:?}", self.time_zone));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ib_time_zone_names_resolve_from_bundled_database() {
        for name in [
            "US/Eastern",
            "US/Central",
            "America/New_York",
            "America/Chicago",
        ] {
            assert!(TimeZone::get(name).is_ok(), "{name}");
        }
        let east = TimeZone::get("US/Eastern").unwrap();
        let ny = TimeZone::get("America/New_York").unwrap();
        // 2.11.2026 14:30 UTC ist in beiden Zonen 9:30 (nach Ende der Sommerzeit).
        let ts = jiff::Timestamp::from_second(1_793_629_800).unwrap();
        assert_eq!(
            ts.to_zoned_datetime(east).time(),
            ts.to_zoned_datetime(ny.clone()).time()
        );
        assert_eq!(
            ts.to_zoned_datetime(ny).time(),
            jiff::civil::time(9, 30, 0, 0)
        );
    }

    fn spy(time_zone: &str, con_id: i64) -> Instrument {
        Instrument {
            con_id,
            kind: InstrumentKind::Stock,
            symbol: "SPY".into(),
            local_symbol: "SPY".into(),
            exchange: "SMART".into(),
            primary_exchange: Some("ARCA".into()),
            trading_class: "SPY".into(),
            currency: "USD".into(),
            multiplier: None,
            min_tick: 0.01,
            time_zone: time_zone.into(),
            contract_month: None,
            last_trade_date: None,
            liquid_hours: None,
            trading_hours: None,
        }
    }

    #[test]
    fn stored_est_label_uses_new_york_rules() {
        // Eine ältere Testdatei mit „EST“: die SPY-Eröffnung am 30.10.2026
        // (13:30 UTC, Sommerzeit) ist 9:30, nicht 8:30.
        let zone = spy("EST", 756_733).exchange_time_zone().unwrap();
        let ts: jiff::Timestamp = "2026-10-30T13:30:00Z".parse().unwrap();
        assert_eq!(
            ts.to_zoned_datetime(zone).time(),
            jiff::civil::time(9, 30, 0, 0)
        );
    }

    #[test]
    fn validate_rejects_bad_con_id_and_zone() {
        assert!(spy("US/Eastern", 756_733).validate().is_ok());
        assert!(spy("US/Eastern", 0).validate().is_err());
        assert!(
            spy("US/Eastern", i64::from(i32::MAX) + 1)
                .validate()
                .is_err()
        );
        assert!(spy("Mars/Olympus", 756_733).validate().is_err());
        for tick in [0.0, -0.01, f64::NAN, f64::INFINITY, 1e-17, 1e40] {
            let mut i = spy("US/Eastern", 756_733);
            i.min_tick = tick;
            assert!(i.validate().is_err(), "{tick}");
        }
    }

    #[test]
    fn full_session_hours_never_fall_back_to_liquid_hours() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let liquid = MarketHours::parse(&["20261208:0930-20261208:1600"], &ny).unwrap();
        let mut stock = spy("America/New_York", 756_733);
        stock.liquid_hours = Some(liquid.clone());
        stock.trading_hours = None;
        assert!(stock.hours_for(false).is_some());
        assert!(
            stock.hours_for(true).is_none(),
            "ETH-Aktie darf nicht auf liquidHours ausweichen"
        );

        let mut fut = spy("America/Chicago", 123_456);
        fut.kind = InstrumentKind::Future;
        fut.liquid_hours = Some(liquid);
        fut.trading_hours = None;
        assert!(
            fut.hours_for(false).is_none(),
            "Future darf nicht auf liquidHours ausweichen"
        );
    }
}
