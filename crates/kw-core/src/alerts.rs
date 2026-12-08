//! Preis- und Zeichnungs-Alarme samt In-App-Toast, rein (ohne I/O und GPU).
//!
//! Ein Alarm überwacht ein Symbol (gleicher Schlüssel wie [`crate::drawings`]
//! bzw. Watchlist: `SPY`, `SPY@ARCA`, `ES`, `#756733`) entweder auf einem
//! festen Preis ([`AlertTarget::Price`]) oder gekoppelt an eine bestehende
//! Zeichnung ([`AlertTarget::Drawing`]: Horizontale Linie, Trendlinie oder
//! Strahl). Ausgelöst wird strikt bei einer echten Preis-Kreuzung zwischen dem
//! vorher beobachteten und dem neuen Kurs, damit historische Kerzenspitzen
//! oder Erst-Snapshots beim Start keine Fehlalarme erzeugen.

use serde::{Deserialize, Serialize};

use crate::bar::{Bar, BarSize};
use crate::chart::{PAD_X_LOGICAL, PAD_Y_LOGICAL};
use crate::crosshair::price_format_exact;
use crate::decimal::Tick;
use crate::drawings::{Drawing, DrawingShape, time_to_index};
use crate::geometry::{Ink, Label, Overlay, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_lines::{LineKind, PriceLine};
use crate::text::TextMetrics;
use crate::view::PlotRect;

/// Kerzenindex-Geometrie eines offenen Charts für liniengekoppelte Alarme
/// (Trendlinie/Strahl). Die Preisskala (`log_scale`) und Ursprungs-Kerzengröße
/// (`bar_size`) gehören fest zum Alarm selbst ([`AlertTarget::Drawing`]), sodass
/// andere oder geschlossene Zellen die Zielkurve nie verfälschen.
#[derive(Debug, Clone, Copy)]
pub struct AlertGeom<'a> {
    pub bars: &'a [Bar],
    pub bar_seconds: i64,
}

/// Mindestabstand zwischen zwei Auslösungen eines wiederholenden Alarms.
pub const REPEAT_COOLDOWN_SECS: i64 = 60;

/// Bedingung, unter der ein Alarm auslöst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AlertCondition {
    /// Kreuzt das Niveau von unten oder von oben.
    #[default]
    Crossing,
    /// Steigt auf oder über das Niveau (`prev < target && cur >= target`).
    CrossingUp,
    /// Fällt auf oder unter das Niveau (`prev > target && cur <= target`).
    CrossingDown,
}

impl AlertCondition {
    pub fn mark(self) -> &'static str {
        match self {
            AlertCondition::Crossing => "◆",
            AlertCondition::CrossingUp => "▲",
            AlertCondition::CrossingDown => "▼",
        }
    }
}

/// Ziel eines Alarms: fester Preis oder gekoppelt an eine Zeichnung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AlertTarget {
    Price(f64),
    Drawing {
        drawing_id: u64,
        /// Preisskala (`log`) des Charts beim Anlegen (für Trendlinie/Strahl).
        #[serde(default)]
        log_scale: bool,
        /// Kerzengröße des Charts beim Anlegen (für Kerzenindex-Geometrie bei
        /// Trendlinie/Strahl; `None` bei Horizontaler Linie).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bar_size: Option<BarSize>,
    },
}

/// Ein gespeicherter Preis- oder Linien-Alarm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub id: u64,
    pub symbol: String,
    pub target: AlertTarget,
    #[serde(default)]
    pub condition: AlertCondition,
    #[serde(default)]
    pub repeat: bool,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub last_triggered: Option<i64>,
}

fn default_enabled() -> bool {
    true
}

impl Alert {
    pub fn is_valid(&self) -> bool {
        if self.id == 0 || self.symbol.is_empty() {
            return false;
        }
        match self.target {
            AlertTarget::Price(p) => p.is_finite(),
            AlertTarget::Drawing { drawing_id, .. } => drawing_id > 0,
        }
    }
}

/// Ergebnis eines gerade ausgelösten Alarms.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggeredAlert {
    pub alert_id: u64,
    pub symbol: String,
    pub price: f64,
    pub target_price: f64,
    pub crossed_up: bool,
    pub triggered_at: i64,
    pub note: String,
}

impl TriggeredAlert {
    /// Kurzer Meldungstext für Toast und Desktop-Benachrichtigung.
    /// Nutzt für beide Kurse [`price_format_exact`], damit Off-Tick-Werte
    /// (etwa Anleihe-Settlements oder interpolierte Strahl-Ziele) nie auf
    /// einen anderen Zweiunddreißigstel-Kurs gerundet werden.
    pub fn message(&self, tick: Option<Tick>) -> String {
        let dir = if self.crossed_up { "▲" } else { "▼" };
        let cur = price_format_exact(self.price, tick).text(self.price);
        let tgt = price_format_exact(self.target_price, tick).text(self.target_price);
        if self.note.is_empty() {
            format!("Alarm {} {dir} {} (Ziel {})", self.symbol, cur, tgt)
        } else {
            format!("Alarm {} {dir} {} – {}", self.symbol, cur, self.note)
        }
    }
}

/// `true`, wenn an diese Zeichnungsform ein Linien-Alarm gehängt werden kann.
pub fn supports_drawing_alert(shape: &DrawingShape) -> bool {
    matches!(
        shape,
        DrawingShape::HorizontalLine { .. }
            | DrawingShape::Trendline { .. }
            | DrawingShape::Ray { .. }
    )
}

/// Löst den Zielpreis eines Alarms zum Zeitpunkt `at_secs` auf.
///
/// - [`AlertTarget::Price`] und [`DrawingShape::HorizontalLine`]: unabhängig
///   von Skala und Zeitrahmen überall auswertbar.
/// - [`DrawingShape::Trendline`] und [`DrawingShape::Ray`]: an die beim
///   Anlegen gespeicherte Geometrie (`log_scale`, `bar_size`) gebunden. Fehlt
///   in `geoms` eine offene Reihe mit passender Kerzengröße, wird `None`
///   zurückgegeben (Auswertung pausiert, statt still auf Sekunden-Interpolation
///   oder eine andere Skala umzuschalten).
pub fn resolve_target_price(
    target: &AlertTarget,
    drawings: &[Drawing],
    at_secs: i64,
    geoms: &[AlertGeom<'_>],
) -> Option<f64> {
    match *target {
        AlertTarget::Price(p) => p.is_finite().then_some(p),
        AlertTarget::Drawing {
            drawing_id,
            log_scale,
            bar_size,
        } => {
            let d = drawings.iter().find(|d| d.id == drawing_id)?;
            match d.shape {
                DrawingShape::HorizontalLine { price } => price.is_finite().then_some(price),
                DrawingShape::Trendline { a, b } | DrawingShape::Ray { a, b } => {
                    let is_ray = matches!(d.shape, DrawingShape::Ray { .. });
                    let geom = geoms.iter().find(|g| {
                        !g.bars.is_empty()
                            && bar_size.is_none_or(|bs| g.bar_seconds == bs.seconds())
                    })?;
                    let xa = time_to_index(geom.bars, geom.bar_seconds, a.time)?;
                    let xb = time_to_index(geom.bars, geom.bar_seconds, b.time)?;
                    let xt = time_to_index(geom.bars, geom.bar_seconds, at_secs)?;
                    let dx = xb - xa;
                    if dx.abs() <= 1e-9 {
                        return None;
                    }
                    let t = (xt - xa) / dx;
                    if is_ray {
                        if t < 0.0 {
                            return None;
                        }
                    } else if !(0.0..=1.0).contains(&t) {
                        return None;
                    }
                    let p = if log_scale && a.price > 0.0 && b.price > 0.0 {
                        (a.price.ln() + t * (b.price.ln() - a.price.ln())).exp()
                    } else {
                        a.price + t * (b.price - a.price)
                    };
                    p.is_finite().then_some(p)
                }
                _ => None,
            }
        }
    }
}

/// Prüft alle aktiven Alarme für `symbol` gegen den Übergang
/// `(prev_time, prev_price) → (cur_time, cur_price)`.
///
/// Jede Beobachtung wird gegen das zeitgleiche Zielniveau verglichen, sodass
/// auch geneigte Trendlinien/Strahlen korrekt auslösen, wenn die Linie den
/// Kurs einholt. Einmalige Alarme (`!repeat`) schalten sich bei Auslösung
/// sofort auf `enabled = false`; wiederholende Alarme halten
/// [`REPEAT_COOLDOWN_SECS`] Abstand ein.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_alerts(
    alerts: &mut [Alert],
    symbol: &str,
    prev_time: i64,
    prev_price: f64,
    cur_time: i64,
    cur_price: f64,
    drawings: &[Drawing],
    geoms: &[AlertGeom<'_>],
) -> Vec<TriggeredAlert> {
    if !prev_price.is_finite() || !cur_price.is_finite() {
        return Vec::new();
    }
    let mut fired = Vec::new();
    for a in alerts.iter_mut() {
        if !a.enabled || !a.symbol.eq_ignore_ascii_case(symbol) {
            continue;
        }
        if a.repeat
            && a.last_triggered
                .is_some_and(|t| cur_time.saturating_sub(t) < REPEAT_COOLDOWN_SECS)
        {
            continue;
        }
        let Some(prev_target) = resolve_target_price(&a.target, drawings, prev_time, geoms) else {
            continue;
        };
        let Some(cur_target) = resolve_target_price(&a.target, drawings, cur_time, geoms) else {
            continue;
        };
        let prev_diff = prev_price - prev_target;
        let cur_diff = cur_price - cur_target;
        let up = prev_diff < 0.0 && cur_diff >= 0.0;
        let down = prev_diff > 0.0 && cur_diff <= 0.0;
        let hit = match a.condition {
            AlertCondition::Crossing => up || down,
            AlertCondition::CrossingUp => up,
            AlertCondition::CrossingDown => down,
        };
        if !hit {
            continue;
        }
        a.last_triggered = Some(cur_time);
        if !a.repeat {
            a.enabled = false;
        }
        fired.push(TriggeredAlert {
            alert_id: a.id,
            symbol: a.symbol.clone(),
            price: cur_price,
            target_price: cur_target,
            crossed_up: up,
            triggered_at: cur_time,
            note: a.note.clone(),
        });
    }
    fired
}

/// Erzeugt waagrechte Alarm-Linien ([`LineKind::Alert`]) für den Chart von
/// `symbol`: alle aktiven Preis-Alarme sowie Alarme auf horizontalen Linien.
/// Bei Trendlinien/Strahlen wird das aktuelle Zielniveau bei `at_secs` in
/// derselben gebundenen Geometrie eingeblendet, sofern `geoms` die passende
/// Kerzengröße liefert.
pub fn alert_lines(
    alerts: &[Alert],
    symbol: &str,
    drawings: &[Drawing],
    at_secs: i64,
    geoms: &[AlertGeom<'_>],
) -> Vec<PriceLine> {
    let mut out = Vec::new();
    for a in alerts {
        if !a.enabled || !a.symbol.eq_ignore_ascii_case(symbol) {
            continue;
        }
        let Some(price) = resolve_target_price(&a.target, drawings, at_secs, geoms) else {
            continue;
        };
        let tag = match a.target {
            AlertTarget::Price(_) => "Alarm",
            AlertTarget::Drawing { .. } => "Linien-Alarm",
        };
        let text = if a.note.is_empty() {
            format!("{} {tag}", a.condition.mark())
        } else {
            format!("{} {tag}: {}", a.condition.mark(), a.note)
        };
        out.push(PriceLine {
            price,
            kind: LineKind::Alert,
            text,
            dashed: true,
        });
    }
    out
}

/// Treffer im In-App-Alarm-Toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertToastHit {
    /// Klick auf den Text: wechselt im aktiven Chart auf das ausgelöste Symbol.
    Focus,
    /// Klick auf `×`: schließt den Toast sofort.
    Dismiss,
}

/// Lage des In-App-Alarm-Toasts oben im Fenster (physische Pixel).
#[derive(Debug, Clone, PartialEq)]
pub struct AlertToastLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    close_x: i64,
    pad_x: i64,
    pad_y: i64,
    scale: f64,
    metrics: TextMetrics,
    text: String,
    sub: String,
}

/// Längster Text im Toast in Zeichen, bevor überhaupt gemessen wird:
/// Notizen aus `alarme.json` haben keine Grenze (Codex Abschluss R2).
const TOAST_MAX_CHARS: usize = 300;

/// `text`, gekürzt mit `…`, bis er in `avail` passt; leer, wenn nicht
/// einmal `…` passt. Die Länge sucht eine Halbierung, also nur wenige
/// Messungen auch bei langen Notizen.
fn fit_text(text: &str, avail: i64, width: &impl Fn(&str) -> i64) -> String {
    let chars: Vec<char> = text.chars().take(TOAST_MAX_CHARS + 1).collect();
    let cut = |n: usize| -> String {
        chars[..n].iter().collect::<String>().trim_end().to_owned() + "…"
    };
    if chars.len() <= TOAST_MAX_CHARS && width(text) <= avail {
        return text.to_owned();
    }
    // Größtes n mit passender Kürzung (die Breite wächst mit n).
    let (mut lo, mut hi) = (0usize, chars.len().min(TOAST_MAX_CHARS));
    if width(&cut(0)) > avail {
        return String::new();
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&cut(mid)) <= avail {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

impl AlertToastLayout {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        top_y: i64,
        right_edge: i64,
        win_w: u32,
        win_h: u32,
        scale: f64,
        metrics: TextMetrics,
        text: &str,
        extra_count: usize,
    ) -> Option<AlertToastLayout> {
        let scale = normalize_scale(scale);
        let pad_x = (PAD_X_LOGICAL * scale).round() as i64;
        let pad_y = (PAD_Y_LOGICAL * scale).round() as i64;
        let box_h = i64::from(metrics.box_height(scale));
        let text_w = |t: &str| i64::from(metrics.box_width(t, scale));
        let sub = if extra_count > 0 {
            format!("+{extra_count} weitere · Klick öffnet · × schließt")
        } else {
            "Klick öffnet Symbol · × schließt".to_owned()
        };
        let accent_w = (3.0 * scale).round().max(2.0) as i64;
        let close_w = text_w("×") + 2 * pad_x;
        let margin = (10.0 * scale).round() as i64;
        // Breite höchstens bis vor `right_edge` (Preisachse), Texte werden
        // dafür gekürzt (Codex Abschluss R1).
        let fixed = accent_w + 2 * pad_x + close_w;
        let avail = (right_edge - 2 * margin).min(i64::from(win_w) - 2 * pad_x);
        let text = fit_text(text, avail - fixed, &text_w);
        let sub = fit_text(&sub, avail - fixed, &text_w);
        let main_w = text_w(&text).max(text_w(&sub));
        let w = fixed + main_w;
        let h = 2 * box_h + 3 * pad_y;
        if main_w <= 0 || w <= close_w + 4 * pad_x || h > i64::from(win_h) - top_y - pad_y {
            return None;
        }
        let mx = margin.min((i64::from(win_w) - w).max(0) / 2);
        let x0 = (right_edge - w - mx).clamp(mx, i64::from(win_w) - w - mx);
        let my = margin.min((i64::from(win_h) - top_y - h).max(0));
        let y0 = top_y + my;
        if y0 + h > i64::from(win_h) {
            return None;
        }
        Some(AlertToastLayout {
            x0,
            y0,
            width: w,
            height: h,
            close_x: x0 + w - close_w,
            pad_x,
            pad_y,
            scale,
            metrics,
            text,
            sub,
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x0 as f64..(self.x0 + self.width) as f64).contains(&x)
            && (self.y0 as f64..(self.y0 + self.height) as f64).contains(&y)
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<AlertToastHit> {
        if !self.contains(x, y) {
            return None;
        }
        if x >= self.close_x as f64 {
            Some(AlertToastHit::Dismiss)
        } else {
            Some(AlertToastHit::Focus)
        }
    }
}

/// Zeichnet den In-App-Alarm-Toast über das Fensterbild.
pub fn alert_toast_scene(l: &AlertToastLayout, scene: &mut Scene) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let sep = l.scale.round().max(1.0) as i64;
    let accent_w = (3.0 * l.scale).round().max(2.0) as i64;
    let box_h = i64::from(l.metrics.box_height(l.scale));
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
    push_ov(
        scene,
        l.x0,
        l.y0,
        accent_w,
        l.height,
        Ink::Line(LineKind::Alert),
    );
    for (x, y, w, h) in [
        (l.x0, l.y0, l.width, sep),
        (l.x0, l.y0 + l.height - sep, l.width, sep),
        (l.x0 + l.width - sep, l.y0, sep, l.height),
    ] {
        push_ov(scene, x, y, w, h, Ink::Line(LineKind::Alert));
    }
    let text_clip = PlotRect {
        x0: i32::try_from(l.x0 + accent_w).unwrap_or(0),
        y0: clip.y0,
        width: u32::try_from((l.close_x - l.x0 - accent_w).max(0)).unwrap_or(0),
        height: clip.height,
    };
    if let (Ok(left), Ok(top1), Ok(top2)) = (
        i32::try_from(l.x0 + accent_w + l.pad_x),
        i32::try_from(l.y0 + l.pad_y),
        i32::try_from(l.y0 + 2 * l.pad_y + box_h),
    ) {
        scene.labels.push(Label {
            text: l.text.clone(),
            left,
            top: top1,
            style: TextStyle::Line(LineKind::Alert),
            clip: text_clip,
        });
        scene.labels.push(Label {
            text: l.sub.clone(),
            left,
            top: top2,
            style: TextStyle::Normal,
            clip: text_clip,
        });
    }
    if let (Ok(left), Ok(top)) = (
        i32::try_from(l.close_x + l.pad_x),
        i32::try_from(l.y0 + l.pad_y),
    ) {
        scene.labels.push(Label {
            text: "×".into(),
            left,
            top,
            style: TextStyle::Strong,
            clip,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawings::{Anchor, LineStyle, StrokeWidth};
    use crate::geometry::DrawingColor;

    fn mk_alert(
        id: u64,
        symbol: &str,
        target: AlertTarget,
        condition: AlertCondition,
        repeat: bool,
    ) -> Alert {
        Alert {
            id,
            symbol: symbol.into(),
            target,
            condition,
            repeat,
            enabled: true,
            note: String::new(),
            last_triggered: None,
        }
    }

    #[test]
    fn price_alert_triggers_on_true_crossing_and_respects_once_vs_repeat() {
        let mut alerts = vec![
            mk_alert(
                1,
                "SPY",
                AlertTarget::Price(500.0),
                AlertCondition::CrossingUp,
                false,
            ),
            mk_alert(
                2,
                "SPY",
                AlertTarget::Price(495.0),
                AlertCondition::Crossing,
                true,
            ),
        ];
        // Bereits oberhalb: kein Auslösen ohne echte Kreuzung.
        assert!(evaluate_alerts(&mut alerts, "SPY", 990, 501.0, 1000, 502.0, &[], &[]).is_empty());
        // Kreuzung nach oben über 500.0: Alarm 1 löst einmalig aus und deaktiviert sich.
        let fired = evaluate_alerts(&mut alerts, "SPY", 1000, 499.5, 1010, 500.2, &[], &[]);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].alert_id, 1);
        assert!(fired[0].crossed_up);
        assert!(!alerts[0].enabled);

        // Erneutes Kreuzen löst einmaligen Alarm 1 nicht mehr aus.
        assert!(evaluate_alerts(&mut alerts, "SPY", 1090, 499.0, 1100, 501.0, &[], &[]).is_empty());

        // Wiederholender Alarm 2 löst bei Fall unter 495 aus, hält 60 s Cooldown.
        let f2 = evaluate_alerts(&mut alerts, "SPY", 1990, 496.0, 2000, 494.5, &[], &[]);
        assert_eq!(f2.len(), 1);
        assert_eq!(f2[0].alert_id, 2);
        assert!(!f2[0].crossed_up);
        assert!(alerts[1].enabled);
        assert!(evaluate_alerts(&mut alerts, "SPY", 2020, 494.0, 2030, 495.5, &[], &[]).is_empty());
        let f3 = evaluate_alerts(&mut alerts, "SPY", 2060, 494.0, 2065, 495.5, &[], &[]);
        assert_eq!(f3.len(), 1);
        assert!(f3[0].crossed_up);
    }

    #[test]
    fn drawing_alert_tracks_contemporaneous_slope_and_bound_chart_geometry() {
        let drawings = vec![
            Drawing {
                id: 10,
                color: DrawingColor::Blue,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
                shape: DrawingShape::Ray {
                    a: Anchor {
                        time: 1000,
                        price: 100.0,
                    },
                    b: Anchor {
                        time: 2000,
                        price: 110.0,
                    },
                },
            },
            Drawing {
                id: 11,
                color: DrawingColor::Blue,
                style: LineStyle::Solid,
                width: StrokeWidth::Thin,
                shape: DrawingShape::Trendline {
                    a: Anchor {
                        time: 1000,
                        price: 100.0,
                    },
                    b: Anchor {
                        time: 2000,
                        price: 400.0,
                    },
                },
            },
        ];
        // Gleichmäßige Kerzenreihe (1000..2000 in 200s-Abständen über 5 Kerzen).
        let ray_bars: Vec<Bar> = (0..=5)
            .map(|i| Bar {
                time: 1000 + i * 200,
                open: 100.0,
                high: 110.0,
                low: 95.0,
                close: 105.0,
                volume: 1.0,
            })
            .collect();
        let ray_geom = AlertGeom {
            bars: &ray_bars,
            bar_seconds: 200,
        };
        let ray_target = AlertTarget::Drawing {
            drawing_id: 10,
            log_scale: false,
            bar_size: None,
        };
        // Ohne offene Kerzenreihe pausiert ein geneigter Linien-Alarm.
        assert_eq!(
            resolve_target_price(&ray_target, &drawings, 2200, &[]),
            None
        );
        // Ray bei t = 2200 (1 Kerze über b hinaus): Zielpreis = 112.0.
        assert_eq!(
            resolve_target_price(&ray_target, &drawings, 2200, &[ray_geom]),
            Some(112.0)
        );
        // Steigender Strahl holt langsamer steigenden Kurs ein:
        // bei t = 1000 Ziel 100, Kurs 101 (+1 über Strahl);
        // bei t = 1200 Ziel 102, Kurs 101.5 (-0.5 unter Strahl) → Kreuzung nach unten!
        let mut alerts = vec![mk_alert(
            3,
            "ES",
            ray_target,
            AlertCondition::CrossingDown,
            false,
        )];
        let fired = evaluate_alerts(
            &mut alerts,
            "ES",
            1000,
            101.0,
            1200,
            101.5,
            &drawings,
            &[ray_geom],
        );
        assert_eq!(fired.len(), 1);
        assert!(!fired[0].crossed_up);
        assert!((fired[0].target_price - 102.0).abs() < 1e-9);

        // Gebundene Log-Skala + Kerzengröße (5m): 100 → 400 halbwegs passiert auf
        // Log-Skala exakt 200 (nicht 250); ein anderer Zeitrahmen (1h) löst nicht aus!
        let gap_bars = vec![
            Bar {
                time: 1000,
                open: 100.0,
                high: 105.0,
                low: 95.0,
                close: 100.0,
                volume: 1.0,
            },
            Bar {
                time: 1200,
                open: 200.0,
                high: 205.0,
                low: 195.0,
                close: 200.0,
                volume: 1.0,
            },
            Bar {
                time: 2000,
                open: 400.0,
                high: 405.0,
                low: 395.0,
                close: 400.0,
                volume: 1.0,
            },
        ];
        let geom_m5 = AlertGeom {
            bars: &gap_bars,
            bar_seconds: BarSize::M5.seconds(),
        };
        let geom_h1 = AlertGeom {
            bars: &gap_bars,
            bar_seconds: BarSize::H1.seconds(),
        };
        let bound_log = AlertTarget::Drawing {
            drawing_id: 11,
            log_scale: true,
            bar_size: Some(BarSize::M5),
        };
        assert_eq!(
            resolve_target_price(&bound_log, &drawings, 2500, &[geom_m5]),
            None
        );
        assert_eq!(
            resolve_target_price(&bound_log, &drawings, 1200, &[geom_h1]),
            None
        );
        let mid_log =
            resolve_target_price(&bound_log, &drawings, 1200, &[geom_h1, geom_m5]).unwrap();
        assert!((mid_log - 200.0).abs() < 1e-6, "mid_log={mid_log}");

        // Off-Tick-Anleihekurs wird in der Alarmmeldung nicht auf 112'16 gerundet.
        let bond_tick = Tick::of(1.0 / 32.0);
        let trig = TriggeredAlert {
            alert_id: 9,
            symbol: "ZB".into(),
            price: 112.51,
            target_price: 112.5,
            crossed_up: true,
            triggered_at: 2000,
            note: String::new(),
        };
        let msg = trig.message(bond_tick);
        assert!(msg.contains("112.51"), "Off-Tick-Wert erhalten: {msg}");
        assert!(
            msg.contains("112'16"),
            "Exakter Tick-Zielkurs im 32tel-Format: {msg}"
        );
    }

    #[test]
    fn toast_layout_hits_focus_and_dismiss_and_clamps_in_narrow_windows() {
        let metrics = TextMetrics {
            advance: 7.0,
            line_height: 15.0,
        };
        let toast = AlertToastLayout::new(
            36,
            900,
            1200,
            700,
            1.0,
            metrics,
            "Alarm SPY ▲ 505.25 (Ziel 505.00)",
            1,
        )
        .unwrap();
        assert_eq!(
            toast.hit(toast.x0 as f64 + 10.0, toast.y0 as f64 + 10.0),
            Some(AlertToastHit::Focus)
        );
        assert_eq!(
            toast.hit(toast.close_x as f64 + 4.0, toast.y0 as f64 + 10.0),
            Some(AlertToastHit::Dismiss)
        );
        let mut scene = Scene::default();
        alert_toast_scene(&toast, &mut scene);
        assert!(
            scene.layers[0]
                .labels
                .iter()
                .any(|l| l.text.contains("SPY"))
        );

        // Schmaler Viewport bei 1× mit sehr langem Text: kein clamp-Panic!
        let narrow = AlertToastLayout::new(
            36,
            320,
            320,
            300,
            1.0,
            metrics,
            "Alarm SUPERLANGES_SYMBOL ▲ 123456.78 (Ziel 123456.00) – Ausbruch",
            3,
        )
        .unwrap();
        assert!(narrow.x0 >= 0 && narrow.x0 + narrow.width <= 320);
        assert!(narrow.y0 >= 36 && narrow.y0 + narrow.height <= 300);

        // Lange Notiz bei breitem Fenster: Der Toast endet vor `right_edge`
        // (Preisachse), der Text ist gekürzt.
        let long = "Alarm SPY ▲ 505.25 (Ziel 505.00) ".to_owned() + &"Notiz ".repeat(40);
        let capped = AlertToastLayout::new(36, 700, 1600, 700, 1.0, metrics, &long, 0).unwrap();
        assert!(capped.x0 + capped.width <= 700, "endet vor der Preisachse");
        assert!(capped.text.ends_with('…'));
        assert!(capped.text.starts_with("Alarm SPY"));
        // Sehr lange Notiz: gekürzt, ohne jede Länge einzeln zu messen.
        let huge = "x".repeat(100_000);
        let calls = std::cell::Cell::new(0);
        let width = |t: &str| {
            calls.set(calls.get() + 1);
            t.chars().count() as i64 * 7
        };
        let fitted = fit_text(&huge, 700, &width);
        assert!(fitted.ends_with('…') && width(&fitted) <= 700);
        assert!(calls.get() < 20, "nur wenige Messungen: {}", calls.get());
        assert_eq!(fit_text("kurz", 700, &width), "kurz");
    }
}
