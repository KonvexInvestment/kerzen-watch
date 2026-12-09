//! Rechtsklick-Kontextmenü im Chart (rein, ohne GPU und Fenstersystem).
//!
//! Öffnet sich an der Mausposition im Chart oder auf der Preisachse, klemmt
//! sich ins Fenster ein und schaltet bei niedrigen Fenstern automatisch auf
//! kompakte Abstände um.

use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::geometry::{Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Aktion eines Eintrags im Rechtsklick-Kontextmenü.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextAction {
    /// Setzt einen Preis-Alarm am angeklickten Kurs.
    AddPriceAlert(f64),
    /// Entfernt einen vorhandenen Alarm (nach ID).
    RemoveAlert(u64),
    /// Hängt einen Linien-Alarm an die angeklickte Zeichnung (nach ID).
    AddDrawingAlert(u64),
    /// Entfernt die angeklickte Zeichnung (nach ID).
    RemoveDrawing(u64),
    /// Legt eine horizontale Linie am angeklickten Kurs an.
    AddHorizontalLine(f64),
    /// Stellt die automatische Preisskala wieder her.
    ResetPriceScale,
    /// Schaltet die logarithmische Preisskala der Zelle um.
    ToggleLogScale,
    /// Schaltet Vor-/Nachbörse (ETH) um.
    ToggleExtendedHours,
    /// Schaltet Gitterlinien um.
    ToggleGrid,
    /// Schaltet Sitzungsgrenzen (Session-Breaks) um.
    ToggleSessionBreaks,
    /// Schaltet Vortages- und Overnight-Levels (PDH/PDL/PDC) um.
    ToggleKeyLevels,
    /// Schaltet Positionslinien und Options-Teile (Kennzahlen, ±1σ,
    /// Verfallsmarken, Auszahlungsprofil) in allen Charts um.
    TogglePositions,
    /// Löscht alle Alarme des aktuellen Symbols.
    ClearSymbolAlerts,
}

/// Ein Eintrag oder eine Trennlinie im Kontextmenü.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextEntry {
    Item {
        label: String,
        /// `Some(true)` → `●`, `Some(false)` → `○`, `None` → schlichter Befehl.
        active: Option<bool>,
        action: ContextAction,
    },
    Separator,
}

impl ContextEntry {
    pub fn command(label: impl Into<String>, action: ContextAction) -> ContextEntry {
        ContextEntry::Item {
            label: label.into(),
            active: None,
            action,
        }
    }

    pub fn toggle(label: impl Into<String>, active: bool, action: ContextAction) -> ContextEntry {
        ContextEntry::Item {
            label: label.into(),
            active: Some(active),
            action,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct MenuRow {
    top: i64,
    height: i64,
    text: String,
    style: TextStyle,
    entry_index: usize,
}

/// Berechnetes Layout des Rechtsklick-Kontextmenüs in Fensterkoordinaten.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    pad_x: i64,
    pad_y: i64,
    scale: f64,
    metrics: TextMetrics,
    rows: Vec<MenuRow>,
    separators: Vec<i64>,
}

impl ContextMenuLayout {
    pub fn new(
        anchor: (f64, f64),
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        entries: &[ContextEntry],
    ) -> Option<ContextMenuLayout> {
        if entries.is_empty() {
            return None;
        }
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));
        let normal_pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let compact_pad_y = (2.0 * scale).round().max(1.0) as i64;
        let tight_pad_y = (1.0 * scale).round().max(1.0) as i64;

        let formatted: Vec<Option<(String, TextStyle)>> = entries
            .iter()
            .map(|e| match e {
                ContextEntry::Item { label, active, .. } => {
                    let (text, style) = match active {
                        Some(true) => (format!("● {label}"), TextStyle::Crosshair),
                        Some(false) => (format!("○ {label}"), TextStyle::Normal),
                        None => (format!("  {label}"), TextStyle::Normal),
                    };
                    Some((text, style))
                }
                ContextEntry::Separator => None,
            })
            .collect();

        let max_text_w = formatted
            .iter()
            .flatten()
            .map(|(t, _)| text_w(t))
            .max()
            .unwrap_or(0);
        let w = max_text_w + 4 * pad_x;
        if w > ww {
            return None;
        }

        // Normale → kompakte → enge Zeilenhöhe probieren; passt selbst die enge
        // nicht komplett, entfallen Trennlinien zuerst, danach nur so viele
        // Zeilen wie ins Fenster passen (mindestens die primären Aktionen oben).
        for (pad_y, keep_seps) in [
            (normal_pad_y, true),
            (compact_pad_y, true),
            (tight_pad_y, true),
            (tight_pad_y, false),
        ] {
            let row_h = box_h + 2 * pad_y;
            let sep_h = if keep_seps {
                (5.0 * scale).round().max(3.0) as i64
            } else {
                0
            };
            let mut rows = Vec::new();
            let mut separators = Vec::new();
            let mut top = pad_y;
            for (idx, item) in formatted.iter().enumerate() {
                match item {
                    Some((text, style)) => {
                        rows.push(MenuRow {
                            top,
                            height: row_h,
                            text: text.clone(),
                            style: *style,
                            entry_index: idx,
                        });
                        top += row_h;
                    }
                    None if keep_seps && !rows.is_empty() => {
                        separators.push(top + sep_h / 2);
                        top += sep_h;
                    }
                    None => {}
                }
            }
            let mut h = top + pad_y;
            if h > wh && !keep_seps {
                // Auf extrem niedrigen Fenstern (z. B. 193 px) nur die obersten
                // Einträge behalten, die vollständig hineinpassen.
                while rows.len() > 1 && h > wh {
                    rows.pop();
                    h = rows.last().map_or(2 * pad_y, |r| r.top + r.height + pad_y);
                }
            }
            if h <= wh && !rows.is_empty() {
                let margin = (4.0 * scale).round() as i64;
                let mx = margin.min((ww - w).max(0) / 2);
                let my = margin.min((wh - h).max(0) / 2);
                let ax = anchor.0.round() as i64;
                let ay = anchor.1.round() as i64;
                let x0 = if ax + w + mx <= ww {
                    ax.max(mx)
                } else {
                    (ax - w).clamp(mx, ww - w - mx)
                };
                let y0 = if ay + h + my <= wh {
                    ay.max(my)
                } else {
                    (ay - h).clamp(my, wh - h - my)
                };
                return Some(ContextMenuLayout {
                    x0,
                    y0,
                    width: w,
                    height: h,
                    pad_x,
                    pad_y,
                    scale,
                    metrics,
                    rows,
                    separators,
                });
            }
        }
        None
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    /// Index des getroffenen Eintrags in der ursprünglichen `entries`-Liste.
    pub fn hit(&self, x: f64, y: f64) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        let ly = y - self.y0 as f64;
        self.rows
            .iter()
            .find(|r| (r.top as f64..(r.top + r.height) as f64).contains(&ly))
            .map(|r| r.entry_index)
    }
}

/// Zeichnet das Rechtsklick-Kontextmenü über die bestehende Szene.
pub fn context_menu_scene(l: &ContextMenuLayout, hover: Option<usize>, scene: &mut Scene) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let sep = l.scale.round().max(1.0) as i64;
    let clip = PlotRect {
        x0: i32::try_from(l.x0).unwrap_or(0),
        y0: i32::try_from(l.y0).unwrap_or(0),
        width: u32::try_from(l.width.max(0)).unwrap_or(0),
        height: u32::try_from(l.height.max(0)).unwrap_or(0),
    };
    let push_ov = |scene: &mut Scene, x: i64, y: i64, w: i64, h: i64, ink: Ink| {
        if w > 0
            && h > 0
            && let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                i32::try_from(x),
                i32::try_from(y),
                u32::try_from(w),
                u32::try_from(h),
            )
        {
            scene.overlays.push(Overlay { x, y, w, h, ink });
        }
    };
    push_ov(scene, l.x0, l.y0, l.width, l.height, Ink::PanelBack);
    for (x, y, w, h) in [
        (l.x0, l.y0, l.width, sep),
        (l.x0, l.y0 + l.height - sep, l.width, sep),
        (l.x0, l.y0, sep, l.height),
        (l.x0 + l.width - sep, l.y0, sep, l.height),
    ] {
        push_ov(scene, x, y, w, h, Ink::Axis);
    }
    for &sy in &l.separators {
        push_ov(
            scene,
            l.x0 + l.pad_x,
            l.y0 + sy,
            l.width - 2 * l.pad_x,
            sep,
            Ink::Axis,
        );
    }
    for r in &l.rows {
        let is_hover = hover == Some(r.entry_index);
        if is_hover {
            push_ov(
                scene,
                l.x0 + sep,
                l.y0 + r.top,
                l.width - 2 * sep,
                r.height,
                Ink::HoverBack,
            );
        }
        if let (Ok(left), Ok(top)) = (
            i32::try_from(l.x0 + 2 * l.pad_x),
            i32::try_from(l.y0 + r.top + l.pad_y),
        ) {
            scene.labels.push(Label {
                text: r.text.clone(),
                left,
                top,
                style: if is_hover {
                    TextStyle::Crosshair
                } else {
                    r.style
                },
                clip,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: TextMetrics = TextMetrics {
        advance: 7.0,
        line_height: 15.0,
    };

    #[test]
    fn context_menu_flips_inside_window_and_hits_rows() {
        let entries = vec![
            ContextEntry::command("Alarm bei 500.00", ContextAction::AddPriceAlert(500.0)),
            ContextEntry::command(
                "Horizontale Linie bei 500.00",
                ContextAction::AddHorizontalLine(500.0),
            ),
            ContextEntry::Separator,
            ContextEntry::toggle("Logarithmische Skala", true, ContextAction::ToggleLogScale),
            ContextEntry::toggle("Gitterlinien", true, ContextAction::ToggleGrid),
            ContextEntry::toggle("Sitzungsgrenzen", false, ContextAction::ToggleSessionBreaks),
            ContextEntry::toggle(
                "Levels: Vortag, Vorbörse, Nacht",
                false,
                ContextAction::ToggleKeyLevels,
            ),
            ContextEntry::toggle(
                crate::settings::POSITIONS_LABEL,
                false,
                ContextAction::TogglePositions,
            ),
        ];
        // Klick nahe der rechten unteren Ecke klappt sauber ins Fenster hinein.
        let m = ContextMenuLayout::new((1190.0, 690.0), 1200, 700, 1.0, METRICS, &entries).unwrap();
        assert!(m.x0 >= 0 && m.x0 + m.width <= 1200);
        assert!(m.y0 >= 0 && m.y0 + m.height <= 700);
        assert_eq!(
            m.hit(m.x0 as f64 + 12.0, m.y0 as f64 + m.rows[0].top as f64 + 4.0),
            Some(0)
        );
        assert_eq!(
            m.hit(m.x0 as f64 + 12.0, m.y0 as f64 + m.rows[2].top as f64 + 4.0),
            Some(3)
        );
        // Auch in einem niedrigen einzeiligen Fenster (193 px Höhe) kompakt nutzbar.
        let short =
            ContextMenuLayout::new((100.0, 50.0), 520, 193, 1.0, METRICS, &entries).unwrap();
        assert!(short.height <= 193);
        let mut scene = Scene::default();
        context_menu_scene(&short, Some(0), &mut scene);
        assert_eq!(scene.all_labels().count(), 7);
        // Der Schalter „Positionen“ zeigt seinen Stand wie die Levels und
        // trifft über seine Zeile.
        let label = scene
            .all_labels()
            .find(|t| t.text == "○ Positionen")
            .expect("Eintrag Positionen");
        assert_eq!(label.style, TextStyle::Normal);
        assert_eq!(
            short.hit(f64::from(label.left), f64::from(label.top) + 1.0),
            Some(7)
        );
        let on = [ContextEntry::toggle(
            crate::settings::POSITIONS_LABEL,
            true,
            ContextAction::TogglePositions,
        )];
        let m = ContextMenuLayout::new((10.0, 10.0), 400, 300, 1.0, METRICS, &on).unwrap();
        let mut scene = Scene::default();
        context_menu_scene(&m, None, &mut scene);
        let texts: Vec<(&str, TextStyle)> = scene
            .all_labels()
            .map(|t| (t.text.as_str(), t.style))
            .collect();
        assert_eq!(texts, [("● Positionen", TextStyle::Crosshair)]);
    }
}
