//! Menü „Indikatoren“ unter dem gleichnamigen Feld der Kopfleiste
//! ([`crate::topbar`]): je Art aus [`Indicator::MENU`] eine Zeile mit
//! Haken, Namen und kurzer Beschreibung. Ein Klick schaltet die Art in der
//! aktiven Zelle um ([`crate::indicators::toggle_kind`]): ist sie gewählt,
//! fallen alle ihrer Art weg, sonst kommt sie mit den Standardwerten dazu.
//! Gewählte Zeilen nennen ihre Werte (`SMA 50, SMA 200`). Unten steht, wie
//! eigene Werte getippt werden (`/sma 50`). In schmalen Fenstern fallen
//! Beschreibungen und Hinweis weg; in niedrigen erst der Hinweis, dann
//! rücken die Zeilen zusammen, bevor es kein Menü gibt (Codex Analyse R1).
//!
//! ```text
//! ┌──────────────────────────────────────────────┐
//! │ Indikatoren                                  │
//! ├──────────────────────────────────────────────┤
//! │ ✓ Vol      Volumen                           │
//! │   SMA 20   Gleitender Durchschnitt           │
//! │ ✓ RSI 14   Relative Stärke (Fläche unten)    │
//! │   VP 24    Volumenprofil (sichtbarer Bereich)│
//! │ Eigene Werte tippen: /sma 50, /macd 5 35 5   │
//! └──────────────────────────────────────────────┘
//! ```

use crate::chart::PAD_Y_LOGICAL;
use crate::geometry::{Ink, Scene, TextStyle};
use crate::indicators::Indicator;
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::topbar::{UiBox, area, label, overlay, push_ui_line};
use crate::{Face, ui};

/// Beschriftung des Felds in der Kopfleiste.
pub const INDICATORS_LABEL: &str = "Indikatoren";
/// Hinweis unten im Menü.
pub const MENU_HINT: &str = "Eigene Werte tippen: /sma 50, /macd 5 35 5";
/// Höchstens so viele Zeichen für die gewählten Werte einer Zeile.
const MAX_NAME_CHARS: usize = 24;

/// Kurze Beschreibung einer Art.
pub fn description(indicator: Indicator) -> &'static str {
    match indicator {
        Indicator::Volume => "Volumen",
        Indicator::Sma(_) => "Gleitender Durchschnitt",
        Indicator::Ema(_) => "Exponentieller Durchschnitt",
        Indicator::Vwap => "VWAP ab Sitzungsbeginn",
        Indicator::Bollinger(..) => "Bollinger-Bänder",
        Indicator::Rsi(_) => "Relative Stärke (Fläche unten)",
        Indicator::Atr(_) => "Average True Range (Fläche unten)",
        Indicator::Macd(..) => "MACD mit Signal (Fläche unten)",
        Indicator::VolumeProfile(_) => "Volumenprofil (sichtbarer Bereich)",
        Indicator::Pivots(..) => "Pivot-Hochs und -Tiefs",
        Indicator::TdSequential => "TD Sequential: Setup 9, Countdown 13",
        Indicator::YearlyOpen => "Jahreseröffnungen (nur live)",
    }
}

/// Eine Zeile des Menüs.
#[derive(Debug, Clone, PartialEq)]
struct MenuRow {
    rect: UiBox,
    /// Eintrag aus [`Indicator::MENU`].
    entry: Indicator,
    /// Gewählte Werte der Art oder, ohne Wahl, die Standardwerte.
    name: String,
    chosen: bool,
}

/// Lage des Menüs in physischen Pixeln (Fensterkoordinaten).
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorMenuLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    scale: f64,
    metrics: TextMetrics,
    rows: Vec<MenuRow>,
    /// Abstand des Namens vom linken Rand der Zeile und der Beschreibung.
    name_x: i64,
    desc_x: i64,
    /// Mit Beschreibungen (sonst zu schmal).
    with_desc: bool,
    /// Mit Hinweis unten (nur mit Beschreibungen und genug Höhe).
    with_hint: bool,
    /// Abstand des Textes vom oberen und unteren Rand einer Zeile.
    row_pad: i64,
}

/// Name einer Zeile: die gewählten Werte der Art, sonst die Standardwerte.
fn row_name(entry: Indicator, chosen: &[Indicator]) -> (String, bool) {
    let same: Vec<String> = chosen
        .iter()
        .filter(|c| c.same_kind(entry))
        .map(|c| c.label())
        .collect();
    if same.is_empty() {
        return (entry.label(), false);
    }
    let mut name = same.join(", ");
    if name.chars().count() > MAX_NAME_CHARS {
        name = name.chars().take(MAX_NAME_CHARS - 1).collect::<String>() + "…";
    }
    (name, true)
}

impl IndicatorMenuLayout {
    /// Menü unter `anchor` (dem Feld der Kopfleiste), rechtsbündig; `None`,
    /// wenn es nicht ins Fenster passt.
    pub fn new(
        anchor: UiBox,
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        chosen: &[Indicator],
    ) -> Option<IndicatorMenuLayout> {
        let scale = normalize_scale(scale);
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let pad = (10.0 * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let header_h = box_h + 2 * pad_y;
        let row_h = box_h + 2 * pad_y;
        let check_w = (18.0 * scale).round() as i64;
        let col_gap = (14.0 * scale).round() as i64;
        let sep = scale.round().max(1.0) as i64;

        let named: Vec<(Indicator, String, bool)> = Indicator::MENU
            .iter()
            .map(|&e| {
                let (name, on) = row_name(e, chosen);
                (e, name, on)
            })
            .collect();
        let name_w = named.iter().map(|(_, n, _)| text_w(n)).max().unwrap_or(0);
        let desc_w = named
            .iter()
            .map(|(e, ..)| text_w(description(*e)))
            .max()
            .unwrap_or(0);
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let width_with = |desc: bool| {
            let rows_w = check_w + name_w + if desc { col_gap + desc_w } else { 0 };
            rows_w
                .max(text_w(INDICATORS_LABEL))
                .max(if desc { text_w(MENU_HINT) } else { 0 })
                + 2 * pad
        };
        // In schmalen Fenstern ohne Beschreibung und Hinweis (Codex
        // Indikatoren R1).
        let with_desc = width_with(true) <= ww;
        let w = width_with(with_desc);
        let rows_n = named.len() as i64;
        // In niedrigen Fenstern erst ohne Hinweis, dann mit halbem und
        // ohne Innenabstand der Zeilen (Codex Analyse R1).
        let height_of = |hint: bool, pad: i64| {
            let hint_h = if hint { row_h } else { 0 };
            header_h + sep + rows_n * (box_h + 2 * pad) + hint_h + pad_y
        };
        let (with_hint, row_pad) = [
            (with_desc, (9.0 * scale).round() as i64),
            (with_desc, pad_y),
            (false, pad_y),
            (false, pad_y / 2),
            (false, 0),
        ]
        .into_iter()
        .find(|&(hint, pad)| height_of(hint, pad) <= wh)?;
        let row_h = box_h + 2 * row_pad;
        let h = height_of(with_hint, row_pad);
        if w > ww || h > wh {
            return None;
        }
        let (ax, ay, aw, ah) = anchor;
        let margin = (4.0 * scale).round() as i64;
        let mx = margin.min((ww - w).max(0) / 2);
        let my = margin.min((wh - h).max(0) / 2);
        let x0 = (ax + aw - w).clamp(mx, ww - w - mx);
        let y0 = (ay + ah + (4.0 * scale).round() as i64).clamp(my, wh - h - my);
        let top = y0 + header_h + sep;
        let rows = named
            .into_iter()
            .enumerate()
            .map(|(k, (entry, name, chosen))| MenuRow {
                rect: (x0 + sep, top + k as i64 * row_h, w - 2 * sep, row_h),
                entry,
                name,
                chosen,
            })
            .collect();
        Some(IndicatorMenuLayout {
            x0,
            y0,
            width: w,
            height: h,
            scale,
            metrics,
            rows,
            name_x: pad + check_w,
            desc_x: pad + check_w + name_w + col_gap,
            with_desc,
            with_hint,
            row_pad,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    /// Eintrag aus [`Indicator::MENU`] unter der Maus.
    pub fn hit(&self, x: f64, y: f64) -> Option<Indicator> {
        self.rows
            .iter()
            .find(|r| {
                let (rx, ry, rw, rh) = r.rect;
                (rx as f64..(rx + rw) as f64).contains(&x)
                    && (ry as f64..(ry + rh) as f64).contains(&y)
            })
            .map(|r| r.entry)
    }
}

/// Zeichnet das Menü über alles Darunterliegende; `hover`: Eintrag unter
/// der Maus.
pub fn indicator_menu_scene(l: &IndicatorMenuLayout, hover: Option<Indicator>, scene: &mut Scene) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let sep = l.scale.round().max(1.0) as i64;
    let pad = (10.0 * l.scale).round() as i64;
    let pad_y = (PAD_Y_LOGICAL * l.scale).round() as i64;
    let box_h = i64::from(l.metrics.box_height(l.scale));
    let header_h = box_h + 2 * pad_y;
    let clip = area(l.x0, l.y0, l.width, l.height);

    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);
    scene
        .overlays
        .extend(overlay(l.x0, l.y0 + header_h, l.width, sep, Ink::Axis));
    ui::text(
        scene,
        (l.x0 + pad, l.y0, l.width - 2 * pad, header_h),
        box_h,
        INDICATORS_LABEL,
        Face::Title,
        TextStyle::Strong,
    );

    let stroke = (1.6 * l.scale).max(1.0) as f32;
    for r in &l.rows {
        let (rx, ry, rw, rh) = r.rect;
        ui::menu_row(scene, r.rect, l.scale, r.chosen, hover == Some(r.entry));
        let text_top = ry + l.row_pad;
        if r.chosen {
            // Haken links in der Zeile.
            let cx = (l.x0 + pad) as f64;
            let cy = ry as f64 + rh as f64 * 0.5;
            let s = l.scale;
            push_ui_line(
                scene,
                cx,
                cy,
                cx + 3.5 * s,
                cy + 3.5 * s,
                stroke,
                Ink::Accent,
                clip,
            );
            push_ui_line(
                scene,
                cx + 3.5 * s,
                cy + 3.5 * s,
                cx + 10.0 * s,
                cy - 4.0 * s,
                stroke,
                Ink::Accent,
                clip,
            );
        }
        let style = if r.chosen {
            TextStyle::Crosshair
        } else {
            TextStyle::Strong
        };
        let row_clip = area(rx, ry, rw, rh);
        scene
            .labels
            .extend(label(&r.name, l.x0 + l.name_x, text_top, style, row_clip));
        if l.with_desc {
            ui::text(
                scene,
                (l.x0 + l.desc_x, ry, l.width - l.desc_x - pad / 2, rh),
                box_h,
                description(r.entry),
                Face::Body,
                TextStyle::Normal,
            );
        }
    }
    if !l.with_hint {
        return;
    }
    let hint_top = l
        .rows
        .last()
        .map_or(l.y0 + header_h, |r| r.rect.1 + r.rect.3)
        + pad_y;
    ui::text(
        scene,
        (l.x0 + pad, hint_top, l.width - 2 * pad, box_h),
        box_h,
        MENU_HINT,
        Face::Caption,
        TextStyle::Normal,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 16.0,
    };

    #[test]
    fn rows_name_the_chosen_values_and_hit_their_entry() {
        let chosen = [Indicator::Volume, Indicator::Sma(50), Indicator::Sma(200)];
        let l = IndicatorMenuLayout::new((900, 4, 90, 24), 1200, 800, 1.0, METRICS, &chosen)
            .expect("passt");
        assert_eq!(l.rows.len(), Indicator::MENU.len());
        assert_eq!(l.rows[1].name, "SMA 50, SMA 200");
        assert!(l.rows[0].chosen && l.rows[1].chosen && !l.rows[2].chosen);
        assert_eq!(l.rows[2].name, "EMA 20");
        // Rechtsbündig am Feld, unter der Kopfleiste, ganz im Fenster.
        assert_eq!(l.x0 + l.width, 990);
        assert!(l.y0 >= 28 && l.y0 + l.height <= 800);
        for r in &l.rows {
            let (x, y, w, h) = r.rect;
            let hit = l.hit((x + w / 2) as f64, (y + h / 2) as f64);
            assert_eq!(hit, Some(r.entry));
        }
        assert_eq!(l.hit(l.x0 as f64 + 2.0, l.y0 as f64 + 2.0), None);
        assert!(l.contains(l.x0 as f64, l.y0 as f64));
        assert!(!l.contains((l.x0 + l.width) as f64, l.y0 as f64));
    }

    #[test]
    fn too_small_windows_get_no_menu() {
        assert!(IndicatorMenuLayout::new((0, 0, 50, 20), 200, 120, 1.0, METRICS, &[]).is_none());
    }

    #[test]
    fn narrow_windows_drop_the_descriptions() {
        let chosen = [Indicator::Sma(50), Indicator::Sma(100), Indicator::Sma(200)];
        let wide =
            IndicatorMenuLayout::new((300, 4, 90, 24), 1200, 600, 1.0, METRICS, &chosen).unwrap();
        assert!(wide.with_desc);
        let narrow =
            IndicatorMenuLayout::new((300, 4, 90, 24), 360, 600, 1.0, METRICS, &chosen).unwrap();
        assert!(!narrow.with_desc && narrow.width <= 360);
        assert!(narrow.height < wide.height);
    }

    #[test]
    fn low_windows_drop_the_hint_and_pack_the_rows() {
        // Physische Pixel: ein breites Fenster in Mindesthöhe, logisch
        // `MIN_WINDOW_LOGICAL.1`, bei üblichen Skalierungen; dazu 314 px bei
        // 115 % (Codex Analyse R1). Das Menü kommt, passt ganz ins Fenster,
        // und jeder Eintrag ist zu treffen.
        let min_h = crate::chart::MIN_WINDOW_LOGICAL.1;
        let mut cases: Vec<(f64, u32)> = [1.0, 1.15, 1.25, 1.5, 2.0]
            .iter()
            .map(|&s| (s, (min_h * s).floor() as u32))
            .collect();
        cases.push((1.15, 314));
        for (scale, win_h) in cases {
            let win_w = (1600.0 * scale) as u32;
            let anchor = (win_w as i64 - 300, 4, 120, (28.0 * scale) as i64);
            let l = IndicatorMenuLayout::new(anchor, win_w, win_h, scale, METRICS, &[])
                .unwrap_or_else(|| panic!("kein Menü bei {scale} und {win_h} px"));
            assert!(l.y0 >= 0 && l.y0 + l.height <= i64::from(win_h), "{scale}");
            assert!(!l.with_hint, "{scale}: zu niedrig für den Hinweis");
            for r in &l.rows {
                let (x, y, w, h) = r.rect;
                assert!(y + h <= l.y0 + l.height);
                assert_eq!(l.hit((x + w / 2) as f64, (y + h / 2) as f64), Some(r.entry));
            }
        }
        // Bei 115 % braucht das volle Menü 412 px: Bei 401 fällt nur der
        // Hinweis weg, bei 363 rücken auch die Zeilen zusammen.
        let menu = |h: u32| {
            IndicatorMenuLayout::new((1500, 4, 120, 32), 1840, h, 1.15, METRICS, &[]).unwrap()
        };
        let full = menu(412);
        assert!(full.with_hint && full.row_pad == 5 && full.height == 412);
        let no_hint = menu(401);
        assert!(!no_hint.with_hint && no_hint.row_pad == 5);
        let packed = menu(363);
        assert!(!packed.with_hint && packed.row_pad < 5);
        assert!(packed.height <= 363);
        // Darunter kein Menü.
        assert!(
            IndicatorMenuLayout::new((1500, 4, 120, 32), 1840, 200, 1.15, METRICS, &[]).is_none()
        );
        // Im Bild: mit Hinweis eine Zeile mehr Text als ohne.
        let count = |l: &IndicatorMenuLayout| {
            let mut scene = Scene::default();
            indicator_menu_scene(l, None, &mut scene);
            scene.layers[0].labels.len()
        };
        assert_eq!(count(&full), count(&no_hint) + 1);
        assert!(
            scene_texts(&packed).iter().all(|t| t != MENU_HINT),
            "ohne Hinweis"
        );
    }

    fn scene_texts(l: &IndicatorMenuLayout) -> Vec<String> {
        let mut scene = Scene::default();
        indicator_menu_scene(l, None, &mut scene);
        scene.all_labels().map(|l| l.text.clone()).collect()
    }

    #[test]
    fn long_choices_are_cut() {
        let chosen = [
            Indicator::Bollinger(20, 20),
            Indicator::Bollinger(50, 25),
            Indicator::Bollinger(100, 30),
        ];
        let (name, on) = row_name(Indicator::Bollinger(20, 20), &chosen);
        assert!(on);
        assert_eq!(name.chars().count(), MAX_NAME_CHARS);
        assert!(name.ends_with('…'));
    }
}
