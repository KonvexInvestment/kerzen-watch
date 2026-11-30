//! Reiner Kern von kerzen-watch.
//!
//! Hier liegt alles, was ohne Grafikkarte und ohne TWS testbar sein muss:
//! Kerzen und ihre Prüfregeln, Instrumente, Handelszeitpläne und -zeiten und das
//! gemeinsame JSON-Schema der Testdateien. Kein Modul hier darf Ein- oder
//! Ausgabe machen, außer den ausdrücklich benannten Lese- und
//! Schreibhilfen für Testdateien in [`fixture`].

pub mod bar;
pub mod fixture;
pub mod hours;
pub mod instrument;
pub mod schedule;
pub mod tz;

pub use bar::{Bar, BarError, BarSize, Series, SeriesError};
pub use fixture::{Fixture, FixtureError, SCHEMA_VERSION};
pub use hours::{MarketHours, MarketStatus};
pub use instrument::{Instrument, InstrumentKind};
pub use schedule::{Session, TradingSchedule};
