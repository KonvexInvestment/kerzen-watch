//! Handelszeitplan, wie ihn `historical_schedules` liefert.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

/// Eine Handelssitzung. Zeiten in UTC-Sekunden, `end` ist exklusiv.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Handelstag, dem IB die Sitzung zuordnet.
    pub ref_date: Date,
    pub start: i64,
    pub end: i64,
}

/// Handelszeitplan eines Instruments für einen Zeitraum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradingSchedule {
    /// Zeitzonenname, wie IB ihn meldet.
    pub time_zone: String,
    pub sessions: Vec<Session>,
}
