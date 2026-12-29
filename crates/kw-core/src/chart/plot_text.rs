//! Texte in der Kerzenfläche: Name, Werte, Indikatoren, Zustand und
//! Linientexte.
//!
//! Eine Zeile besteht aus Stücken ([`Piece`]): Namen und Beschriftungen in
//! Inter, Werte in Fira Mono. Statt eines Kastens liegt hinter jeder Zeile
//! nur der Grund des Charts, damit sie über Kerzen lesbar bleibt.
//!
//! Die Breite von Inter rechnet [`ui_width`] aus den Vorschüben der
//! mitgelieferten Schrift, ohne Schriftsystem im Kern;
//! `kw-render/tests/ui_width.rs` prüft sie an der Schrift.

use super::ChartLayout;
use crate::geometry::{Face, Ink, Label, Overlay, Scene, TextStyle};
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Vorschübe von Inter in Tausendsteln der Schriftgröße, Zeichen 32 bis 126.
#[rustfmt::skip]
const MEDIUM: [u16; 95] = [
    267, 304, 494, 639, 646, 993, 653, 313, 369, 369, 521, 667, 303, 462, 303, 370,
    646, 415, 616, 627, 656, 603, 630, 571, 629, 630, 303, 315, 667, 667, 667, 527,
    982, 709, 657, 733, 722, 603, 589, 748, 745, 272, 575, 688, 565, 913, 756, 767,
    642, 769, 648, 646, 653, 740, 709, 1003, 701, 696, 641, 369, 370, 369, 477, 463,
    337, 568, 618, 577, 618, 587, 379, 620, 602, 252, 252, 559, 252, 888, 602, 604,
    618, 618, 387, 539, 340, 602, 575, 829, 557, 575, 559, 440, 346, 440, 667,
];
#[rustfmt::skip]
const BOLD: [u16; 95] = [
    237, 338, 552, 649, 655, 1016, 672, 339, 377, 377, 559, 679, 334, 468, 334, 388,
    674, 431, 630, 646, 676, 622, 649, 582, 651, 649, 334, 343, 679, 679, 679, 560,
    1016, 747, 662, 740, 722, 607, 587, 750, 747, 281, 584, 719, 565, 932, 762, 771,
    648, 777, 657, 655, 667, 732, 747, 1038, 738, 731, 664, 377, 388, 377, 487, 476,
    365, 581, 630, 588, 630, 596, 398, 632, 623, 271, 271, 580, 271, 913, 623, 613,
    630, 630, 407, 560, 366, 623, 600, 850, 580, 602, 573, 469, 372, 469, 679,
];

/// Vorschub eines Zeichens als Anteil der Schriftgröße. Unbekannte Zeichen
/// zählen breit, damit ein Text eher zu früh gekürzt als abgeschnitten wird.
fn advance(c: char, bold: bool) -> f64 {
    let base = match c {
        'Ä' => 'A',
        'Ö' => 'O',
        'Ü' => 'U',
        'ä' => 'a',
        'ö' => 'o',
        'ü' => 'u',
        'ß' => '8',
        '·' => '.',
        '−' | '×' | '±' => '+',
        '–' => '-',
        c => c,
    };
    let table = if bold { &BOLD } else { &MEDIUM };
    let known = (base as usize)
        .checked_sub(32)
        .and_then(|i| table.get(i))
        .copied();
    f64::from(known.unwrap_or(match c {
        '…' => 1002,
        'Δ' => 743,
        'σ' => 658,
        '»' => 660,
        _ => 1046,
    })) / 1000.0
}

/// Breite eines Texts in Inter in physischen Pixeln. Größen und Gewichte
/// wie in `kw-render` (`text.rs`); für [`Face::Mono`] gilt
/// [`TextMetrics::width`].
pub fn ui_width(text: &str, face: Face, scale: f64) -> f64 {
    let sum = |bold| text.chars().map(|c| advance(c, bold)).sum::<f64>();
    let em = match face {
        Face::Title => sum(true),
        Face::Caption | Face::Button => (sum(true) + sum(false)) / 2.0,
        Face::Body | Face::Tool | Face::Mono => sum(false),
    };
    em * font_size(face) * scale
}

fn font_size(face: Face) -> f64 {
    match face {
        Face::Title => 15.0,
        Face::Mono | Face::Body | Face::Button => 13.0,
        Face::Caption => 11.5,
        Face::Tool => 10.5,
    }
}

/// So viele Pixel steht die Grundlinie tiefer als die von Fira Mono in
/// derselben Zeile (Zeilenhöhe 16 logisch). Der Renderer rundet jede
/// Grundlinie auf ganze Pixel, deshalb die Differenz der gerundeten Werte.
fn baseline_drop(face: Face, scale: f64) -> i64 {
    let baseline = |face| match face {
        Face::Mono => 12.355,
        face => 8.0 + 0.3638 * font_size(face),
    };
    (baseline(face) * scale).round() as i64 - (baseline(Face::Mono) * scale).round() as i64
}

/// Ein Stück einer Zeile, `gap` logische Pixel nach dem vorigen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    pub text: String,
    pub face: Face,
    pub style: TextStyle,
    pub gap: f64,
}

pub(crate) fn piece(text: impl Into<String>, face: Face, style: TextStyle, gap: f64) -> Piece {
    Piece {
        text: text.into(),
        face,
        style,
        gap,
    }
}

/// Rand um einen Text, der den Grund des Charts bekommt, logisch.
pub(crate) const CLEAR_LOGICAL: f64 = 4.0;

/// Maße der Texte in der Kerzenfläche in physischen Pixeln.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlotText {
    metrics: TextMetrics,
    scale: f64,
    /// Abstand der Legende vom linken und des Zustands vom rechten Rand.
    pub left: i64,
    /// Abstand der ersten Zeile vom oberen Rand.
    pub top: i64,
    /// Höhe einer Zeile der Legende.
    pub row_h: i64,
    /// Abstand der Linientexte vom oberen und unteren Rand der Fläche.
    pub edge: i64,
    /// Rand des Grunds um einen Text ([`CLEAR_LOGICAL`]).
    pub clear: i64,
    /// Höhe einer Textzeile.
    pub box_h: i64,
}

impl PlotText {
    /// In kleinen Zellen eines Rasters bleibt der enge Abstand der Kästen,
    /// sonst fehlte der Platz für die Werte des Fadenkreuzes
    /// ([`super::min_cell_logical`]).
    pub fn new(layout: &ChartLayout, metrics: TextMetrics) -> PlotText {
        let scale = layout.scale;
        let px = |v: f64| (v * scale).round() as i64;
        let roomy = layout.is_roomy();
        let box_h = i64::from(layout.box_h);
        PlotText {
            metrics,
            scale,
            left: if roomy {
                px(12.0)
            } else {
                i64::from(layout.pad_x)
            },
            top: if roomy {
                px(8.0)
            } else {
                i64::from(layout.pad_y)
            },
            row_h: box_h + if roomy { px(4.0) } else { 0 },
            edge: if roomy { px(8.0) } else { 0 },
            clear: px(CLEAR_LOGICAL),
            box_h,
        }
    }

    pub fn width(&self, text: &str, face: Face) -> i64 {
        if face == Face::Mono {
            i64::from(self.metrics.box_width(text, self.scale))
        } else {
            ui_width(text, face, self.scale).ceil() as i64
        }
    }

    pub fn gap(&self, logical: f64) -> i64 {
        (logical * self.scale).round() as i64
    }

    /// Breite einer Zeile; der Abstand vor dem ersten Stück zählt nicht.
    pub fn row_width(&self, row: &[Piece]) -> i64 {
        row.iter()
            .enumerate()
            .map(|(k, p)| {
                let gap = if k > 0 { self.gap(p.gap) } else { 0 };
                gap + self.width(&p.text, p.face)
            })
            .sum()
    }

    /// Texte einer Zeile ab `left` auf gemeinsamer Grundlinie; `top` ist die
    /// obere Kante der `box_h` hohen Textzeile. Dazu je Stück seine linke
    /// Kante.
    pub fn labels(
        &self,
        row: Vec<Piece>,
        left: i64,
        top: i64,
        clip: PlotRect,
    ) -> Vec<(i64, Label)> {
        let mut x = left;
        let mut out = Vec::with_capacity(row.len());
        for (k, p) in row.into_iter().enumerate() {
            if k > 0 {
                x += self.gap(p.gap);
            }
            let width = self.width(&p.text, p.face);
            let up = baseline_drop(p.face, self.scale);
            out.extend(
                super::label(p.text, x, top - up, p.style, clip)
                    .map(|l| (x, Label { face: p.face, ..l })),
            );
            x += width;
        }
        out
    }

    /// Breite des Kastens um einen Text an einer Linie ([`Self::note`]).
    pub fn note_width(&self, text: &str) -> i64 {
        self.width(text, Face::Caption) + 2 * self.clear
    }

    /// Text an einer Linie (Roll, Verfall, Jahreseröffnung) mit seinem
    /// Kasten ab `left`, in der Schrift der Preislinien.
    pub fn note(
        &self,
        text: String,
        left: i64,
        top: i64,
        style: TextStyle,
        clip: PlotRect,
    ) -> Option<((i64, i64, i64, i64), Label)> {
        let rect = (left, top, self.note_width(&text), self.box_h);
        let row = vec![piece(text, Face::Caption, style, 0.0)];
        let (_, label) = self.labels(row, left + self.clear, top, clip).pop()?;
        Some((rect, label))
    }

    /// Eine Zeile der Legende: Grund des Charts hinter dem Text, darüber die
    /// Stücke mittig in [`Self::row_h`]. Gibt die linken Kanten der Stücke
    /// und die rechte Kante der Zeile zurück.
    pub fn legend_row(
        &self,
        scene: &mut Scene,
        row: Vec<Piece>,
        left: i64,
        top: i64,
        clip: PlotRect,
    ) -> (Vec<i64>, i64) {
        let right = left + self.row_width(&row);
        let edge = i64::from(clip.x0) + i64::from(clip.width);
        scene.overlays.extend(self.ground((
            left - self.clear,
            top,
            (right + self.clear).min(edge) - left + self.clear,
            self.row_h,
        )));
        let inner = top + (self.row_h - self.box_h) / 2;
        let (lefts, labels): (Vec<i64>, Vec<Label>) =
            self.labels(row, left, inner, clip).into_iter().unzip();
        scene.labels.extend(labels);
        (lefts, right)
    }

    /// Grund des Charts hinter einem Text, mit runden Ecken.
    pub fn ground(&self, (x, y, w, h): (i64, i64, i64, i64)) -> Option<Overlay> {
        super::overlay(x, y, w, h, Ink::Background).map(|o| Overlay {
            radius: (TAG_RADIUS_LOGICAL * self.scale).round() as u16,
            ..o
        })
    }
}

/// Eckenradius der Preisschilder und des Grunds hinter Texten, logisch.
pub(crate) const TAG_RADIUS_LOGICAL: f64 = 4.0;

/// Schild an der Preisachse: dieselbe Form für Kurs, Linien und Fadenkreuz.
pub(crate) fn axis_tag(layout: &ChartLayout, top: i64, height: i64, ink: Ink) -> Option<Overlay> {
    let inset = (2.0 * layout.scale).round() as i64;
    let left = i64::from(layout.plot.width) + 1 + inset;
    tag(
        (left, top, i64::from(layout.width) - left - inset, height),
        layout.scale,
        ink,
    )
}

/// Preis in seinem Schild an der Achse mit seiner linken Kante: wie die
/// Achsenbeschriftung ab `left`. Zu lange Preise abseits des Ticks (etwa
/// `110.896250` neben `110'25.5`) rücken nach links und verlieren
/// Nachkommastellen, bis sie ins Schild passen.
pub(crate) fn tag_price(
    layout: &ChartLayout,
    text: &PlotText,
    price: f64,
    mut shown: String,
    left: i64,
) -> (String, i64) {
    let inset = text.gap(4.0);
    let first = i64::from(layout.plot.width) + 1 + inset;
    let end = i64::from(layout.width) - inset;
    let decimals = shown.split_once('.').map_or(0, |(_, d)| d.len());
    for d in (2..decimals).rev() {
        if text.width(&shown, Face::Mono) <= end - first {
            break;
        }
        shown = format!("{price:.d$}");
    }
    let left = left.min(end - text.width(&shown, Face::Mono)).max(first);
    (shown, left)
}

/// Schild auf der Zeitachse in der Fläche `rect`, mit etwas Luft darüber
/// und darunter.
pub(crate) fn time_tag(
    (x, y, w, h): (i64, i64, i64, i64),
    scale: f64,
    ink: Ink,
) -> Option<Overlay> {
    let air = (2.0 * scale).round() as i64;
    tag((x, y + air, w, h - 2 * air), scale, ink)
}

fn tag((x, y, w, h): (i64, i64, i64, i64), scale: f64, ink: Ink) -> Option<Overlay> {
    super::overlay(x, y, w, h, ink).map(|o| Overlay {
        radius: (TAG_RADIUS_LOGICAL * scale).round() as u16,
        ..o
    })
}

/// Name eines Charts, etwa `SPY · 5m · ETH`: das Symbol kräftig, die
/// Kerzengröße normal, der Rest zurückgenommen und ausgeschrieben.
pub(crate) fn name_pieces(name: &str) -> Vec<Piece> {
    name.split(" · ")
        .enumerate()
        .map(|(k, part)| match (k, part) {
            (0, symbol) => piece(symbol, Face::Title, TextStyle::Crosshair, 0.0),
            (_, "ETH") => piece("Vor- und Nachbörse", Face::Body, TextStyle::Faint, 8.0),
            (1, size) => piece(size, Face::Body, TextStyle::Normal, 8.0),
            (_, hint) => piece(hint, Face::Body, TextStyle::Faint, 8.0),
        })
        .collect()
}

/// Werte des Fadenkreuzes, etwa `O 4500.25`: Buchstabe zurückgenommen, Wert
/// kräftig.
pub(crate) fn value_pieces<'a>(parts: impl IntoIterator<Item = &'a String>) -> Vec<Piece> {
    parts
        .into_iter()
        .filter_map(|p| p.split_once(' '))
        .flat_map(|(key, value)| {
            [
                piece(key, Face::Body, TextStyle::Normal, 12.0),
                piece(value, Face::Mono, TextStyle::Crosshair, 4.0),
            ]
        })
        .collect()
}

/// Text einer Preislinie: der erste Teil in ihrer Farbe, die Angaben danach
/// zurückgenommen. Nur Gewinn und Verlust tragen die Kursfarbe.
pub(crate) fn line_pieces(text: &str, face: Face, style: TextStyle) -> Vec<Piece> {
    text.split(" · ")
        .enumerate()
        .map(|(k, part)| {
            let style = if k == 0 {
                style
            } else if part.contains("GuV +") {
                TextStyle::Up
            } else if part.contains("GuV -") {
                TextStyle::Down
            } else {
                TextStyle::Normal
            };
            piece(part, face, style, 8.0)
        })
        .collect()
}

/// Zustand oder Eingabe in der Fläche.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Notice {
    pub text: String,
    /// Getippte Eingabe mit Treffern: Spalten in Fira Mono, in einem Menü.
    pub typed: bool,
    /// Kurse fehlen, sind alt oder verzögert.
    pub warns: bool,
}

/// Meldungen der Verbindung mit ihrem Klartext. Warnungen stehen mit `true`.
const NOTICES: [(&str, &str, bool); 10] = [
    ("lädt", "Lädt …", false),
    ("live", "Live", false),
    ("verzögert", "Kurse verzögert", true),
    ("veraltet", "Kurse veraltet", true),
    ("getrennt", "TWS getrennt", true),
    ("keine Daten", "Keine Daten", true),
    ("keine Berechtigung", "Keine Berechtigung", true),
    ("andere Sitzung", "Andere Sitzung", true),
    ("Kontrakt unbekannt", "Kontrakt unbekannt", true),
    ("Client-ID belegt", "Client-ID belegt", true),
];

impl Notice {
    /// `status` wie in [`super::Decor::status`]. Bei Formeln steht das
    /// Symbol davor (`SPY: veraltet`).
    pub fn of(status: &str) -> Notice {
        if status.starts_with("Eingabe:") || status.contains('\n') {
            return Notice {
                text: status.to_owned(),
                typed: true,
                warns: false,
            };
        }
        let (symbol, state) = match status.split_once(": ") {
            Some((s, rest)) if NOTICES.iter().any(|n| rest.starts_with(n.0)) => (Some(s), rest),
            _ => (None, status),
        };
        if let Some((from, to, warns)) = NOTICES.iter().find(|n| state.starts_with(n.0)) {
            let text = format!("{to}{}", &state[from.len()..]);
            return Notice {
                text: symbol.map_or(text.clone(), |s| format!("{s}: {text}")),
                typed: false,
                warns: *warns,
            };
        }
        // Wochenende und Vorbörse: nur mit einer Meldung darin eine Warnung.
        Notice {
            text: status.to_owned(),
            typed: false,
            warns: NOTICES.iter().any(|n| n.2 && status.contains(n.0)),
        }
    }

    pub fn style(&self) -> TextStyle {
        if self.warns {
            TextStyle::Drawing(crate::DrawingColor::Amber)
        } else {
            TextStyle::Normal
        }
    }

    pub fn face(&self) -> Face {
        if self.typed { Face::Mono } else { Face::Body }
    }
}

/// Zeilen aus Stücken wieder lesen, für Tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Kasten eines Texts (links, oben, rechts, unten) in seiner Schrift.
    /// Stücke einer Zeile haben dieselbe obere Kante, auch wenn Inter um
    /// einen Pixel verschoben gezeichnet wird.
    pub(crate) fn text_box(l: &Label, metrics: TextMetrics, scale: f64) -> (i64, i64, i64, i64) {
        let width = match l.face {
            Face::Mono => i64::from(metrics.box_width(&l.text, scale)),
            face => ui_width(&l.text, face, scale).ceil() as i64,
        };
        let drop = baseline_drop(l.face, scale);
        let (left, top) = (i64::from(l.left), i64::from(l.top) + drop);
        let height = i64::from(metrics.box_height(scale));
        (left, top, left + width, top + height)
    }

    /// Zeilen der Szene in Zeichenreihenfolge: aufeinanderfolgende Texte mit
    /// gleicher Grundlinie und gleichem Ausschnitt, ihre Stücke mit zwei
    /// Leerzeichen verbunden. Prüft, dass sich die Stücke nicht überlappen.
    pub(crate) fn rows(scene: &Scene, metrics: TextMetrics, scale: f64) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut last: Option<(i64, PlotRect, i64)> = None;
        for l in &scene.labels {
            let (left, line, end, _) = text_box(l, metrics, scale);
            match last {
                Some((y, clip, right)) if y == line && clip == l.clip && left > right => {
                    let row = out.last_mut().expect("eine Zeile");
                    row.push_str("  ");
                    row.push_str(&l.text);
                }
                _ => out.push(l.text.clone()),
            }
            last = Some((line, l.clip, end));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_are_plain_words_and_only_missing_prices_warn() {
        let of = |s: &str| {
            let n = Notice::of(s);
            (n.text, n.warns)
        };
        assert_eq!(of("lädt"), ("Lädt …".into(), false));
        assert_eq!(of("veraltet"), ("Kurse veraltet".into(), true));
        assert_eq!(of("QQQ: verzögert"), ("QQQ: Kurse verzögert".into(), true));
        assert_eq!(
            of("getrennt, neuer Versuch in 5 s"),
            ("TWS getrennt, neuer Versuch in 5 s".into(), true)
        );
        for calm in [
            "Wochenende · xyz:SP500",
            "IB Vorbörse · 501.07",
            "Trendlinie: 2 Punkte (Esc)",
        ] {
            assert_eq!(of(calm), (calm.into(), false));
        }
        assert!(of("Wochenende · xyz:SP500 · veraltet").1);
        assert!(Notice::of("Eingabe: AAP\n> AAPL").typed);
        assert_eq!(Notice::of("veraltet").face(), Face::Body);
    }

    #[test]
    fn long_prices_stay_inside_their_tag() {
        let metrics = TextMetrics {
            advance: 7.8,
            line_height: 16.0,
        };
        let layout = ChartLayout::new(400, 300, 1.0, metrics, 8);
        let text = PlotText::new(&layout, metrics);
        let left = i64::from(layout.plot.width) + 1 + 8;
        let of = |price: f64, shown: &str| tag_price(&layout, &text, price, shown.into(), left);
        assert_eq!(of(110.75, "110.75"), ("110.75".into(), left));
        // 78 Pixel Achse: neun Zeichen passen nur weiter links, zehn gar nicht.
        let (shown, at) = of(110.89625, "110.896250");
        assert!(shown.starts_with("110.896") && shown.len() < 10, "{shown}");
        let end = at + text.width(&shown, Face::Mono);
        assert!(at < left && end <= 400 - 4, "{shown} {at} {end}");
    }

    #[test]
    fn the_symbol_leads_and_the_session_is_spelled_out() {
        let row = name_pieces("ETH · 5m · ETH");
        let texts: Vec<&str> = row.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["ETH", "5m", "Vor- und Nachbörse"]);
        assert_eq!(row[0].face, Face::Title);
        assert_eq!(row[2].style, TextStyle::Faint);
    }

    #[test]
    fn a_line_text_leads_in_its_colour() {
        let line = TextStyle::Line(crate::LineKind::ShortPut);
        let row = line_pieces("-2 P 540 · 19.12. · GuV +412", Face::Caption, line);
        let styles: Vec<TextStyle> = row.iter().map(|p| p.style).collect();
        assert_eq!(styles, [line, TextStyle::Normal, TextStyle::Up]);
        assert_eq!(
            line_pieces("A · verz. GuV -3", Face::Caption, line)[1].style,
            TextStyle::Down
        );
    }
}
