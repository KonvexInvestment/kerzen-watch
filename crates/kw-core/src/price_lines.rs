//! Waagrechte Preislinien (Funktion „Optionen im Chart“): Positionen aus
//! IB ([`crate::holdings`]) und eigene Linien von Hand.
//!
//! Eine Linie ist 1 px hoch und reicht über die ganze Fläche; der
//! Breakeven einer Option ist gestrichelt. An der Preisachse steht ihr
//! Preis in einem Kasten in der Farbe der Linie, rechts in der Fläche ihr
//! Text. Liegt der Preis außerhalb der Ansicht, steht nur der Text am oberen
//! bzw. unteren Rand der Fläche, mit ▲ bzw. ▼ davor. Gezeichnet wird in
//! [`crate::chart::chart_scene`].

use crate::decimal::{Tick, format_fixed};
use crate::view::Viewport;

/// Art einer Linie; bestimmt die Farbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    /// Verkaufter Put und sein Breakeven.
    ShortPut,
    /// Verkaufter Call und sein Breakeven.
    ShortCall,
    /// Gekaufte Option (Put oder Call).
    LongOption,
    /// Einstand einer Aktien-, Index- oder Futures-Position.
    Entry,
    /// Eigene Linie von Hand.
    Manual,
    /// Automatische Sitzungs-Referenz (PDH, PDL, PDC, PMH/PML, ONH/ONL).
    KeyLevel,
    /// Aktiver Preis-Alarm.
    Alert,
    /// Erwartete Bewegung bis zum Verfall (±1σ aus der impliziten
    /// Volatilität) und die Verfallsmarke ([`crate::option_view`]).
    ExpectedMove,
}

impl LineKind {
    pub const ALL: [LineKind; 8] = [
        LineKind::ShortPut,
        LineKind::ShortCall,
        LineKind::LongOption,
        LineKind::Entry,
        LineKind::Manual,
        LineKind::KeyLevel,
        LineKind::Alert,
        LineKind::ExpectedMove,
    ];
}

/// Eine waagrechte Linie.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceLine {
    pub price: f64,
    pub kind: LineKind,
    /// Text rechts in der Fläche; leer = nur der Preis an der Achse (in
    /// der Ansicht) bzw. der Preis als Text (außerhalb).
    pub text: String,
    /// Gestrichelt (Breakeven).
    pub dashed: bool,
}

/// Schlichte Texte für Zellen im Raster (Wunsch nach dem Live-Test): je
/// Linie nur ihr erster Teil vor ` · `, etwa `-1 P 85` ohne Verfall,
/// Resttage, Abstand und Kennzahlen; gestrichelte Linien (Breakevens und
/// erwartete Bewegung) ohne Text, also nur gestrichelt mit dem Preis an der
/// Achse und außerhalb der Ansicht gar nicht.
pub fn plain_lines(lines: &mut [PriceLine]) {
    for l in lines {
        if l.dashed {
            l.text.clear();
        } else if let Some(k) = l.text.find(" · ") {
            l.text.truncate(k);
        }
    }
}

/// Abstand in logischen Pixeln, in dem die Maus eine Linie trifft.
pub const HIT_LOGICAL: f64 = 4.0;
/// Strich und Lücke einer gestrichelten Linie in logischen Pixeln.
pub const DASH_LOGICAL: f64 = 6.0;
pub const GAP_LOGICAL: f64 = 4.0;

/// Die Linie aus `prices`, deren Zeile der physischen Mausposition `y` am
/// nächsten liegt, höchstens `tolerance` Pixel entfernt; bei Gleichstand
/// die erste. Nur innerhalb der Fläche.
pub fn line_at(prices: &[f64], view: &Viewport, y: f64, tolerance: f64) -> Option<usize> {
    let top = f64::from(view.plot.y0);
    let bottom = top + f64::from(view.plot.height);
    if !(top..bottom).contains(&y) {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for (i, &p) in prices.iter().enumerate() {
        // Mitte der Zeile, auf der die Linie liegt.
        let row = top + view.local_row(p) as f64 + 0.5;
        let d = (row - y).abs();
        if d <= tolerance && best.is_none_or(|(_, b)| d < b) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// Rundet einen Preis auf den Tick, ohne Rest aus der Rechnung in `f64`
/// (der Text mit den Stellen des Ticks wird wieder gelesen). Ohne gültigen
/// Tick bleibt der Preis.
pub fn snap(price: f64, min_tick: f64) -> f64 {
    let Some(tick) = Tick::of(min_tick) else {
        return price;
    };
    let steps = (price / tick.value()).round();
    let rounded = steps * tick.value();
    format_fixed(rounded, tick.decimals())
        .parse()
        .ok()
        .filter(|p: &f64| p.is_finite())
        .unwrap_or(price)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_lines_keep_only_the_first_part() {
        let line = |text: &str, dashed: bool| PriceLine {
            price: 1.0,
            kind: LineKind::ShortPut,
            text: text.to_owned(),
            dashed,
        };
        let mut lines = vec![
            line("-1 P 85 · 31.12. · 28 T · -24.0%", false),
            line("BE P 85 · -27.5%", true),
            line("+25 @ 296.35", false),
            line("", false),
        ];
        plain_lines(&mut lines);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["-1 P 85", "", "+25 @ 296.35", ""]);
    }
    use crate::view::PlotRect;

    fn view() -> Viewport {
        let bars: Vec<crate::Bar> = (0..10)
            .map(|i| crate::Bar {
                time: 1_796_000_000 + 60 * i,
                open: 100.0,
                high: 110.0,
                low: 90.0,
                close: 100.0,
                volume: 0.0,
            })
            .collect();
        let plot = PlotRect {
            x0: 0,
            y0: 0,
            width: 400,
            height: 200,
        };
        Viewport::start(&bars, plot, 1.0, 0.01)
    }

    #[test]
    fn the_nearest_line_within_the_tolerance_is_hit() {
        let v = view();
        let prices = [100.0, 100.2, 105.0];
        let y = |p: f64| v.local_row(p) as f64 + 0.5;
        assert_eq!(line_at(&prices, &v, y(105.0), 4.0), Some(2));
        assert_eq!(line_at(&prices, &v, y(105.0) + 3.9, 4.0), Some(2));
        assert_eq!(line_at(&prices, &v, y(105.0) + 30.0, 4.0), None);
        // Zwei Linien nah beieinander: die nähere.
        assert_eq!(line_at(&prices, &v, y(100.2), 4.0), Some(1));
        // Außerhalb der Fläche nie.
        assert_eq!(line_at(&prices, &v, -1.0, 4.0), None);
        assert_eq!(line_at(&prices, &v, 200.0, 400.0), None);
        assert_eq!(line_at(&[], &v, 50.0, 4.0), None);
    }

    #[test]
    fn snapping_lands_on_the_tick_without_float_rest() {
        assert_eq!(snap(540.123, 0.01), 540.12);
        assert_eq!(snap(0.1 + 0.2, 0.1), 0.3);
        assert_eq!(snap(5001.13, 0.25), 5001.25);
        assert_eq!(snap(17.52, 0.05), 17.5);
        assert_eq!(snap(17.5, 0.0), 17.5);
        assert_eq!(snap(17.5, f64::NAN), 17.5);
    }
}
