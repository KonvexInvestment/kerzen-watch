//! Rechtsklick-Kontextmenü im Chart (rein, ohne GPU und Fenstersystem).
//!
//! Öffnet sich an der Mausposition im Chart oder auf der Preisachse, klemmt
//! sich ins Fenster ein und schaltet bei niedrigen Fenstern automatisch auf
//! kompakte Abstände um. Das Layout ordnet die Einträge selbst in drei
//! Gruppen: Aktionen, Schalter, Löschen. Ein Tastenkürzel in Klammern am
//! Ende einer Beschriftung ([`split_shortcut`]) steht rechtsbündig.

use crate::alerts::fit_text;
use crate::nav::normalize_scale;
use crate::text::TextMetrics;
use crate::toolrail::split_shortcut;
use crate::{Face, Ink, Scene, TextStyle, ui};

/// Die übrigen Schalter heißen wie im Einstellungsmenü.
pub use crate::settings::{
    EXTENDED_HOURS_LABEL, GRID_LABEL, KEY_LEVELS_LABEL, POSITIONS_LABEL, SESSION_BREAKS_LABEL,
};
pub const LOG_SCALE_LABEL: &str = "Logarithmische Skala";

/// Aktion eines Eintrags im Rechtsklick-Kontextmenü.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextAction {
    /// Setzt einen Preis-Alarm am angeklickten Kurs.
    AddPriceAlert(f64),
    /// Entfernt einen vorhandenen Alarm (nach ID).
    RemoveAlert(u64),
    /// Hängt einen Linien-Alarm an die angeklickte Zeichnung (nach ID).
    AddDrawingAlert(u64),
    /// Verlängert eine schon beendete Trendlinie (nach ID) als Strahl in die
    /// Zukunft und hängt einen Linien-Alarm daran.
    ExtendLineAlert(u64),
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
    /// Schaltet die Kursmarken von Vortag, Vorbörse und Nacht um.
    ToggleKeyLevels,
    /// Schaltet Positionslinien und Options-Teile (Kennzahlen, ±1σ,
    /// Verfallsmarken, Auszahlungsprofil) in allen Charts um.
    TogglePositions,
    /// Fragt nach, bevor alle Alarme des Symbols gelöscht werden: Das Menü
    /// bleibt offen, erst der zweite Klick löscht.
    AskClearSymbolAlerts,
    /// Löscht die bestätigten Alarme (nach ID) des aktuellen Symbols.
    ClearSymbolAlerts(Vec<u64>),
}

impl ContextAction {
    /// Entfernt etwas und steht deshalb abgesetzt unten im Menü.
    fn removes(&self) -> bool {
        matches!(
            self,
            ContextAction::RemoveAlert(_)
                | ContextAction::RemoveDrawing(_)
                | ContextAction::AskClearSymbolAlerts
                | ContextAction::ClearSymbolAlerts(_)
        )
    }
}

/// Ein Eintrag oder eine Trennlinie im Kontextmenü.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextEntry {
    Item {
        label: String,
        /// Stand eines Schalters, `None` bei einem schlichten Befehl.
        active: Option<bool>,
        action: ContextAction,
    },
    /// Ohne Wirkung auf das Bild: Die Gruppen trennt das Layout.
    Separator,
}

/// Gruppen des Menüs von oben nach unten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Action,
    Switch,
    Remove,
}

impl ContextEntry {
    fn group(&self) -> Option<Group> {
        match self {
            ContextEntry::Item {
                active: Some(_), ..
            } => Some(Group::Switch),
            ContextEntry::Item { action, .. } if action.removes() => Some(Group::Remove),
            ContextEntry::Item { .. } => Some(Group::Action),
            ContextEntry::Separator => None,
        }
    }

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
    shortcut: Option<String>,
    active: Option<bool>,
    group: Group,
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
    scale: f64,
    metrics: TextMetrics,
    rows: Vec<MenuRow>,
    separators: Vec<i64>,
}

/// Breite, die ein Schalter samt Abstand zum Text belegt, logisch.
const SWITCH_LOGICAL: f64 = 28.0 + 24.0;
/// Abstand zwischen Text und Tastenkürzel, logisch.
const SHORTCUT_GAP_LOGICAL: f64 = 28.0;

impl ContextMenuLayout {
    pub fn new(
        anchor: (f64, f64),
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        entries: &[ContextEntry],
    ) -> Option<ContextMenuLayout> {
        let scale = normalize_scale(scale);
        let px = |logical: f64| (logical * scale).round() as i64;
        let pad_x = px(14.0);
        let box_h = i64::from(metrics.box_height(scale));
        let text_w = |t: &str| ui::ui_width_px(t, Face::Body, scale);
        let key_w = |t: &str| ui::ui_width_px(t, Face::Caption, scale);
        let (ww, wh) = (i64::from(win_w), i64::from(win_h));

        let mut rows: Vec<MenuRow> = entries
            .iter()
            .enumerate()
            .filter_map(|(entry_index, entry)| {
                let ContextEntry::Item { label, active, .. } = entry else {
                    return None;
                };
                let (text, key) = split_shortcut(label);
                Some(MenuRow {
                    top: 0,
                    height: 0,
                    text: text.to_owned(),
                    shortcut: key.map(str::to_owned),
                    active: *active,
                    group: entry.group()?,
                    entry_index,
                })
            })
            .collect();
        rows.sort_by_key(|r| r.group);

        // Platz rechts vom Text für Schalter oder Kürzel.
        let tail = |r: &MenuRow| match (&r.shortcut, r.active) {
            (_, Some(_)) => px(SWITCH_LOGICAL),
            (Some(key), None) => px(SHORTCUT_GAP_LOGICAL) + key_w(key),
            (None, None) => 0,
        };
        let content = rows.iter().map(|r| text_w(&r.text) + tail(r)).max()?;
        let w = (content + 2 * pad_x).max(px(200.0)).min(ww);
        for r in &mut rows {
            let room = w - 2 * pad_x - tail(r);
            r.text = fit_text(&r.text, room, &text_w);
            if r.text.is_empty() {
                return None;
            }
        }

        // Normale → kompakte → enge Zeilenhöhe probieren; passt selbst die enge
        // nicht komplett, entfallen Trennlinien zuerst, danach Schalter von
        // unten (sie stehen auch in den Einstellungen), zuletzt Befehle.
        for (pad_y, sep_h) in [
            (px(7.0), px(9.0)),
            (px(4.0), px(7.0)),
            (px(2.0).max(1), px(5.0).max(3)),
            (px(1.0).max(1), px(5.0).max(3)),
            (px(1.0).max(1), 0),
        ] {
            let row_h = box_h + 2 * pad_y;
            let edge = pad_y.min(px(6.0));
            let mut kept = rows.clone();
            loop {
                let mut separators = Vec::new();
                let mut top = edge;
                let mut group = kept[0].group;
                for r in &mut kept {
                    if r.group != group {
                        group = r.group;
                        if sep_h > 0 {
                            separators.push(top + sep_h / 2);
                            top += sep_h;
                        }
                    }
                    (r.top, r.height) = (top, row_h);
                    top += row_h;
                }
                let h = top + edge;
                if h > wh {
                    if sep_h > 0 || kept.len() == 1 {
                        break;
                    }
                    let last_switch = kept.iter().rposition(|r| r.group == Group::Switch);
                    kept.remove(last_switch.unwrap_or(kept.len() - 1));
                    continue;
                }
                let margin = px(4.0);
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
                    scale,
                    metrics,
                    rows: kept,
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
    let line_h = i64::from(l.metrics.box_height(l.scale));
    ui::popup(scene, (l.x0, l.y0, l.width, l.height), l.scale);
    for &sy in &l.separators {
        scene.overlays.extend(crate::topbar::overlay(
            l.x0 + l.pad_x,
            l.y0 + sy,
            l.width - 2 * l.pad_x,
            sep,
            Ink::Axis,
        ));
    }
    for r in &l.rows {
        let hover = hover == Some(r.entry_index);
        let rect = (l.x0, l.y0 + r.top, l.width, r.height);
        ui::menu_row(scene, rect, l.scale, false, hover);
        let inner = ui::inset(rect, l.pad_x, 0);
        if let Some(on) = r.active {
            ui::switch(scene, inner, l.scale, on);
        }
        if let Some(key) = &r.shortcut {
            let w = ui::ui_width_px(key, Face::Caption, l.scale);
            // Bis an die Kante offen, falls der Satz etwas breiter ausfällt.
            let room = (inner.0 + inner.2 - w, rect.1, w + l.pad_x, rect.3);
            ui::text(scene, room, line_h, key, Face::Caption, TextStyle::Faint);
        }
        let style = match r.group {
            Group::Remove => ui::Control::Danger.style(hover),
            Group::Switch if r.active == Some(false) && !hover => TextStyle::Normal,
            Group::Action | Group::Switch => TextStyle::Strong,
        };
        ui::text(scene, inner, line_h, &r.text, Face::Body, style);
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
            ContextEntry::command(
                "Alarm bei 500.00 anlegen (Alt+A)",
                ContextAction::AddPriceAlert(500.0),
            ),
            ContextEntry::command(
                "Horizontale Linie bei 500.00",
                ContextAction::AddHorizontalLine(500.0),
            ),
            ContextEntry::Separator,
            ContextEntry::toggle(LOG_SCALE_LABEL, true, ContextAction::ToggleLogScale),
            ContextEntry::toggle(GRID_LABEL, true, ContextAction::ToggleGrid),
            ContextEntry::toggle(
                SESSION_BREAKS_LABEL,
                false,
                ContextAction::ToggleSessionBreaks,
            ),
            ContextEntry::toggle(KEY_LEVELS_LABEL, false, ContextAction::ToggleKeyLevels),
            ContextEntry::toggle(POSITIONS_LABEL, false, ContextAction::TogglePositions),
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
        // Sieben Einträge und das Kürzel.
        assert_eq!(scene.all_labels().count(), 8);
        // Der Schalter „Positionen“ zeigt seinen Stand wie die Levels und
        // trifft über seine Zeile.
        let label = scene
            .all_labels()
            .find(|t| t.text == POSITIONS_LABEL)
            .expect("Eintrag Positionen");
        assert_eq!(label.style, TextStyle::Normal);
        assert_eq!(
            short.hit(f64::from(label.left), f64::from(label.top) + 1.0),
            Some(7)
        );
        let on = [ContextEntry::toggle(
            POSITIONS_LABEL,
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
        assert_eq!(texts, [(POSITIONS_LABEL, TextStyle::Strong)]);
    }

    /// Zeilen als (Eintrag, Text) von oben nach unten.
    fn rows(m: &ContextMenuLayout) -> Vec<(usize, &str)> {
        m.rows
            .iter()
            .map(|r| (r.entry_index, r.text.as_str()))
            .collect()
    }

    #[test]
    fn removing_stays_apart_below_and_survives_low_windows() {
        let entries = [
            ContextEntry::command("Zeichnung löschen", ContextAction::RemoveDrawing(3)),
            ContextEntry::command("Alarm bei 5 (Alt+A)", ContextAction::AddPriceAlert(5.0)),
            ContextEntry::Separator,
            ContextEntry::command("Preisskala automatisch", ContextAction::ResetPriceScale),
            ContextEntry::toggle(LOG_SCALE_LABEL, false, ContextAction::ToggleLogScale),
            ContextEntry::toggle(GRID_LABEL, true, ContextAction::ToggleGrid),
        ];
        for scale in [1.0, 1.5, 2.0] {
            let side = (600.0 * scale) as u32;
            let m = ContextMenuLayout::new((9.0, 9.0), side, side, scale, METRICS, &entries);
            let m = m.unwrap();
            assert_eq!(
                rows(&m),
                [
                    (1, "Alarm bei 5"),
                    (3, "Preisskala automatisch"),
                    (4, LOG_SCALE_LABEL),
                    (5, GRID_LABEL),
                    (0, "Zeichnung löschen"),
                ]
            );
            assert_eq!(m.separators.len(), 2);
            for r in &m.rows {
                let y = (m.y0 + r.top + r.height / 2) as f64;
                assert_eq!(m.hit(m.x0 as f64 + 20.0, y), Some(r.entry_index));
            }

            let mut scene = Scene::default();
            context_menu_scene(&m, None, &mut scene);
            let label = |text: &str| scene.all_labels().find(|l| l.text == text).unwrap();
            assert_eq!(label("Alarm bei 5").style, TextStyle::Strong);
            assert_eq!(label("Zeichnung löschen").style, TextStyle::Down);
            let key = label("Alt+A");
            assert_eq!(key.style, TextStyle::Faint);
            let key_end = i64::from(key.left) + ui::ui_width_px("Alt+A", Face::Caption, scale);
            assert_eq!(key_end, m.x0 + m.width - m.pad_x, "rechtsbündig");
        }
        // Zu niedrig für alles: Schalter weichen, Befehle bleiben.
        let low = ContextMenuLayout::new((9.0, 9.0), 600, 60, 1.0, METRICS, &entries).unwrap();
        assert!(low.height <= 60);
        assert_eq!(
            rows(&low),
            [
                (1, "Alarm bei 5"),
                (3, "Preisskala automatisch"),
                (0, "Zeichnung löschen"),
            ]
        );
    }

    #[test]
    fn long_labels_shorten_in_narrow_windows() {
        let entries = [
            ContextEntry::command(
                "Alarm an einer sehr langen Beschriftung (Alt+A)",
                ContextAction::AddPriceAlert(1.0),
            ),
            ContextEntry::toggle(KEY_LEVELS_LABEL, true, ContextAction::ToggleKeyLevels),
        ];
        let m = ContextMenuLayout::new((9.0, 9.0), 220, 200, 1.0, METRICS, &entries).unwrap();
        assert!(m.x0 >= 0 && m.x0 + m.width <= 220);
        assert!(m.rows.iter().all(|r| r.text.ends_with('…')));
        assert_eq!(m.rows[0].shortcut.as_deref(), Some("Alt+A"));
        assert!(ContextMenuLayout::new((9.0, 9.0), 40, 200, 1.0, METRICS, &entries).is_none());
        assert!(ContextMenuLayout::new((9.0, 9.0), 900, 200, 1.0, METRICS, &[]).is_none());
    }
}
