//! Reiner Kern von kerzen-watch.
//!
//! Hier liegt alles, was ohne Grafikkarte und ohne TWS testbar sein muss:
//! Kerzen und ihre Prüfregeln, Instrumente, Handelszeitpläne und -zeiten, die
//! Ansicht mit der Kerzenform in physischen Pixeln, Verschieben und Zoomen
//! ([`nav`]) und das gemeinsame JSON-Schema der Testdateien. Kein Modul hier darf Ein- oder
//! Ausgabe machen, außer den ausdrücklich benannten Lese- und
//! Schreibhilfen für Testdateien in [`fixture`].

pub mod bar;
mod exact;
pub mod fixture;
pub mod geometry;
pub mod hours;
pub mod instrument;
pub mod nav;
pub mod schedule;
pub mod tz;
pub mod view;

pub use bar::{Bar, BarError, BarSize, Series, SeriesError};
pub use fixture::{Fixture, FixtureError, SCHEMA_VERSION};
pub use geometry::{Column, Direction, Hint, Part, Rect, Scene};
pub use hours::{MarketHours, MarketStatus};
pub use instrument::{Instrument, InstrumentKind};
pub use nav::{Input, Navigator};
pub use schedule::{Session, TradingSchedule};
pub use view::{PlotRect, Viewport};
