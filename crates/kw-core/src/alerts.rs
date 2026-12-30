//! Preis- und Zeichnungs-Alarme samt In-App-Toast, rein (ohne I/O und GPU).
//!
//! Ein Alarm überwacht ein Symbol (gleicher Schlüssel wie [`crate::drawings`]
//! bzw. Watchlist: `SPY`, `SPY@ARCA`, `ES`, `#756733`) entweder auf einem
//! festen Preis ([`AlertTarget::Price`]) oder gekoppelt an eine bestehende
//! Zeichnung ([`AlertTarget::Drawing`]: Horizontale Linie, Trendlinie oder
//! Strahl). Ausgelöst wird strikt bei einer echten Preis-Kreuzung zwischen dem
//! vorher beobachteten und dem neuen Kurs, damit historische Kerzenspitzen
//! oder Erst-Snapshots beim Start keine Fehlalarme erzeugen.

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::bar::{Bar, BarSize};
use crate::bar_clock::BarClock;
use crate::crosshair::price_format_exact;
use crate::decimal::Tick;
use crate::drawings::{Anchor, Drawing, DrawingShape};
use crate::geometry::{Face, Ink, Scene, TextStyle};
use crate::nav::normalize_scale;
use crate::price_lines::{LineKind, PriceLine};
use crate::text::TextMetrics;
use crate::toolrail::{IconPen, arc};
use crate::topbar::area;
use crate::ui;

/// Kerzenindex-Geometrie eines offenen Charts für liniengekoppelte Alarme
/// (Trendlinie/Strahl). Die Preisskala (`log_scale`) und Ursprungs-Kerzengröße
/// (`bar_size`) gehören fest zum Alarm selbst ([`AlertTarget::Drawing`]), sodass
/// andere oder geschlossene Zellen die Zielkurve nie verfälschen.
#[derive(Debug, Clone, Copy)]
pub struct AlertGeom<'a> {
    pub bars: &'a [Bar],
    pub bar_seconds: i64,
    /// Zeitzone der Börse.
    pub zone: &'a TimeZone,
    /// Beginn und Ende des Wochenendhandels in `bars`.
    pub weekend: Option<(i64, i64)>,
}

impl<'a> AlertGeom<'a> {
    /// Zeitachse wie im Chart: Nächte und Wochenenden haben keine Kerzen,
    /// ein Strahl steht dort still.
    pub fn clock(&self) -> BarClock<'a> {
        BarClock::new(self.bars, self.bar_seconds)
            .zone(self.zone)
            .weekend(self.weekend)
    }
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
    /// Wie vor der Alarmzentrale zählen implizite Kurse nur, wenn der
    /// Wochenendhandel auch für die ganze App eingeschaltet ist.
    #[serde(default = "default_enabled")]
    pub weekend: bool,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// Lage der Zeit `at_secs` auf der Linie von `a` nach `b`: 0 bei `a`, 1 bei
/// `b`, gezählt in Kerzen des Charts, an den der Alarm gebunden ist. `None`
/// ohne offenen Chart dieser Kerzengröße und bei senkrechten Linien.
fn along(
    a: Anchor,
    b: Anchor,
    bar_size: Option<BarSize>,
    at_secs: i64,
    geoms: &[AlertGeom<'_>],
) -> Option<f64> {
    let clock = geoms
        .iter()
        .find(|g| !g.bars.is_empty() && bar_size.is_none_or(|bs| g.bar_seconds == bs.seconds()))?
        .clock();
    let (xa, xb, xt) = (
        clock.index(a.time)?,
        clock.index(b.time)?,
        clock.index(at_secs)?,
    );
    let dx = xb - xa;
    (dx.abs() > 1e-9).then(|| (xt - xa) / dx)
}

/// Löst den Zielpreis eines Alarms zum Zeitpunkt `at_secs` auf.
///
/// - [`AlertTarget::Price`] und [`DrawingShape::HorizontalLine`]: unabhängig
///   von Skala und Zeitrahmen überall auswertbar.
/// - [`DrawingShape::Trendline`] und [`DrawingShape::Ray`]: an die beim
///   Anlegen gespeicherte Geometrie (`log_scale`, `bar_size`) gebunden. Fehlt
///   in `geoms` eine offene Reihe mit passender Kerzengröße, wird `None`
///   zurückgegeben (Auswertung pausiert, statt still auf Sekunden-Interpolation
///   oder eine andere Skala umzuschalten). Ebenso `None` außerhalb der
///   gezeichneten Linie ([`line_ended`]).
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
                    let end = match d.shape {
                        DrawingShape::Ray { .. } => f64::INFINITY,
                        _ => 1.0,
                    };
                    let t = along(a, b, bar_size, at_secs, geoms)?;
                    if !(0.0..=end).contains(&t) {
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

/// `true`, wenn die Linie eines Alarms links von `at_secs` endet: Sie
/// erreicht keinen Kurs mehr, der Alarm kann nicht auslösen. Das gilt für
/// Trendlinien rechts ihres Endes und für nach links gezogene Strahlen.
pub fn line_ended(
    target: &AlertTarget,
    drawings: &[Drawing],
    at_secs: i64,
    geoms: &[AlertGeom<'_>],
) -> bool {
    let AlertTarget::Drawing {
        drawing_id,
        bar_size,
        ..
    } = *target
    else {
        return false;
    };
    let Some(d) = drawings.iter().find(|d| d.id == drawing_id) else {
        return false;
    };
    let (a, b, ray) = match d.shape {
        DrawingShape::Trendline { a, b } => (a, b, false),
        DrawingShape::Ray { a, b } => (a, b, true),
        _ => return false,
    };
    along(a, b, bar_size, at_secs, geoms).is_some_and(|t| {
        if a.time <= b.time {
            !ray && t > 1.0
        } else {
            t < 0.0
        }
    })
}

/// Trendlinie als Strahl, der über ihr rechtes Ende hinausläuft; `None` bei
/// anderen Formen.
pub fn extended_right(shape: &DrawingShape) -> Option<DrawingShape> {
    match *shape {
        DrawingShape::Trendline { a, b } if a.time <= b.time => Some(DrawingShape::Ray { a, b }),
        DrawingShape::Trendline { a, b } => Some(DrawingShape::Ray { a: b, b: a }),
        _ => None,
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

/// Inhalt eines Hinweises, aus dem Meldungstext gelesen.
#[derive(Debug, Clone, PartialEq, Default)]
struct ToastText {
    /// Symbol oder, bei anderen Hinweisen, der ganze Text.
    title: String,
    /// Kurs und Richtung eines Alarms.
    price: Option<(bool, String)>,
    /// Ziel, Notiz oder Erklärung.
    detail: String,
}

impl ToastText {
    /// Liest [`TriggeredAlert::message`] mit oder ohne vorangestellte Quelle
    /// („IB · Alarm SPY ▲ 506.30 (Ziel 506.25)“) und Hinweise der Form
    /// „SPY · Erklärung“. Alles andere bleibt als Titel stehen.
    fn of(text: &str) -> ToastText {
        ToastText::alarm(text).unwrap_or_else(|| {
            let (title, detail) = text.split_once(" · ").unwrap_or((text, ""));
            let mut rest = detail.chars();
            ToastText {
                title: title.to_owned(),
                price: None,
                detail: rest
                    .next()
                    .map(|c| c.to_uppercase().chain(rest).collect())
                    .unwrap_or_default(),
            }
        })
    }

    fn alarm(text: &str) -> Option<ToastText> {
        let (origin, rest) = match text.split_once(" · ") {
            Some((origin, rest)) if rest.starts_with("Alarm ") => (origin, rest),
            _ => ("", text),
        };
        let rest = rest.strip_prefix("Alarm ")?;
        let (at, up) = [(" ▲ ", true), (" ▼ ", false)]
            .into_iter()
            .filter_map(|(mark, up)| Some((rest.find(mark)?, up)))
            .min()?;
        let (title, rest) = (&rest[..at], &rest[at + " ▲ ".len()..]);
        let (price, detail) = rest.split_once(' ').unwrap_or((rest, ""));
        let mut detail = match detail.strip_prefix('(').and_then(|d| d.split_once(')')) {
            Some((target, more)) => format!("{target}{more}"),
            None => detail.strip_prefix("– ").unwrap_or(detail).to_owned(),
        };
        // Implizite Kurse tragen wie in der Watchlist ein `~`.
        let weekend = origin.starts_with("Wochenende");
        if weekend {
            let gap = if detail.is_empty() { "" } else { " · " };
            detail = format!("Wochenendkurs{gap}{detail}");
        }
        Some(ToastText {
            title: title.to_owned(),
            price: Some((up, format!("{}{price}", if weekend { "~" } else { "" }))),
            detail,
        })
    }
}

/// Lage des In-App-Alarm-Toasts oben im Fenster (physische Pixel).
#[derive(Debug, Clone, PartialEq)]
pub struct AlertToastLayout {
    pub x0: i64,
    pub y0: i64,
    pub width: i64,
    pub height: i64,
    close_x: i64,
    scale: f64,
    line_h: i64,
    text: ToastText,
    /// Zeilen unter dem Titel, höchstens zwei.
    detail: Vec<String>,
    /// Kurze Angabe zu weiteren Alarmen.
    extra: String,
}

/// Längster Text im Toast in Zeichen, bevor überhaupt gemessen wird:
/// Notizen aus `alarme.json` haben keine Grenze (Codex Abschluss R2).
const TOAST_MAX_CHARS: usize = 300;

/// `text`, gekürzt mit `…`, bis er in `avail` passt; leer, wenn nicht
/// einmal `…` passt. Die Länge sucht eine Halbierung, also nur wenige
/// Messungen auch bei langen Notizen.
pub(crate) fn fit_text(text: &str, avail: i64, width: &impl Fn(&str) -> i64) -> String {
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

/// Bricht `text` an Wortgrenzen auf höchstens zwei Zeilen um, die in
/// `first_room` und `room` passen; der Rest wird gekürzt.
fn two_lines(text: &str, first_room: i64, room: i64, width: &impl Fn(&str) -> i64) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let first = fit_text(text, first_room, width);
    let Some(fitting) = first.strip_suffix('…').filter(|_| first != text) else {
        return vec![first];
    };
    // Die Kürzung endet mitten im Wort: bis zum letzten Leerzeichen zurück.
    let whole_word = text[fitting.len()..].starts_with(' ');
    let end = if whole_word {
        Some(fitting.len())
    } else {
        fitting.rfind(' ')
    };
    match end {
        Some(end) if end > 0 => vec![
            text[..end].to_owned(),
            fit_text(text[end..].trim_start(), room, width),
        ],
        _ => vec![first],
    }
}

/// Maße des Hinweises in logischen Pixeln.
const TOAST_PAD: f64 = 12.0;
/// Glocke samt Abstand zum Text.
const TOAST_MARK: f64 = 26.0;
/// Spalte des Kreuzes.
const TOAST_CLOSE: f64 = 34.0;
/// Größte Textbreite: Lange Notizen brechen um, statt quer zu laufen.
const TOAST_MAX_TEXT: f64 = 320.0;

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
        let px = |logical: f64| (logical * scale).round() as i64;
        let line_h = i64::from(metrics.box_height(scale));
        let width = |face| move |t: &str| ui::ui_width_px(t, face, scale);
        let (title_w, small_w) = (width(Face::Title), width(Face::Caption));
        let margin = px(10.0);
        // Breite höchstens bis vor `right_edge` (Preisachse), Texte werden
        // dafür umgebrochen und gekürzt (Codex Abschluss R1).
        let fixed = px(TOAST_PAD + TOAST_MARK + TOAST_CLOSE);
        let avail = ((right_edge - 2 * margin).min(i64::from(win_w) - px(16.0)) - fixed)
            .min(px(TOAST_MAX_TEXT));
        if avail < px(40.0) {
            return None;
        }
        let mut text = ToastText::of(text);
        let price_w = text
            .price
            .as_ref()
            .map_or(0, |(_, p)| px(TOAST_ARROW) + title_w(p));
        text.title = fit_text(&text.title, avail - price_w, &title_w);
        let mut extra = match extra_count {
            0 => String::new(),
            1 => "1 weiterer".to_owned(),
            n => format!("{n} weitere"),
        };
        let mut extra_w = small_w(&extra) + px(16.0);
        // Ohne Platz für beides geht das Ziel vor.
        if extra.is_empty() || avail - extra_w < px(80.0) {
            (extra, extra_w) = (String::new(), 0);
        }
        let detail = two_lines(&text.detail, avail - extra_w, avail, &small_w);
        let line_w = |i: usize| detail.get(i).map_or(0, |d| small_w(d));
        let detail_w = (line_w(0) + extra_w).max(line_w(1));
        let main_w = (title_w(&text.title) + price_w).max(detail_w).min(avail);
        let w = fixed + main_w;
        let rows = detail.len().max(usize::from(!extra.is_empty())) as i64;
        let h = 2 * px(10.0) + line_h + if rows > 0 { px(3.0) + rows * line_h } else { 0 };
        let my = margin.min((i64::from(win_h) - top_y - h).max(0));
        if main_w <= 0 || top_y + my + h > i64::from(win_h) {
            return None;
        }
        let mx = margin.min((i64::from(win_w) - w).max(0) / 2);
        let x0 = (right_edge - w - mx).clamp(mx, i64::from(win_w) - w - mx);
        Some(AlertToastLayout {
            x0,
            y0: top_y + my,
            width: w,
            height: h,
            close_x: x0 + w - px(TOAST_CLOSE),
            scale,
            line_h,
            text,
            detail,
            extra,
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

/// Platz für den Pfeil zwischen Symbol und Kurs, logisch.
const TOAST_ARROW: f64 = 24.0;

/// Zeichnet den In-App-Alarm-Toast über das Fensterbild.
pub fn alert_toast_scene(l: &AlertToastLayout, scene: &mut Scene) {
    // Eigene Ebene über allem davor, auch über Text.
    let scene = scene.layer();
    let px = |logical: f64| (logical * l.scale).round() as i64;
    let rect = (l.x0, l.y0, l.width, l.height);
    ui::popup(scene, rect, l.scale);
    let clip = area(l.x0, l.y0, l.width, l.height);
    let left = l.x0 + px(TOAST_PAD + TOAST_MARK);
    let top = l.y0 + px(10.0);

    // Glocke: in Alarmfarbe nur bei einem ausgelösten Alarm.
    let ink = if l.text.price.is_some() {
        Ink::Line(LineKind::Alert)
    } else {
        Ink::Icon
    };
    let mark = (l.x0 + px(TOAST_PAD), top, px(16.0), l.line_h);
    let mut pen = IconPen::new(scene, mark, l.scale, ink, clip);
    let mut bell = vec![(-5.5, 3.5), (-4.0, 1.5)];
    bell.extend(arc((0.0, -2.0), 4.0, 180.0, 360.0));
    bell.extend([(4.0, 1.5), (5.5, 3.5), (-5.5, 3.5)]);
    pen.path(&bell);
    pen.path(&[(-1.0, 6.0), (1.0, 6.0)]);

    // Zeilen bleiben vor der Spalte des Kreuzes.
    let mut put = |x: i64, y: i64, text: &str, face, style| {
        let room = (x, y, l.close_x - x, l.line_h);
        ui::text(scene, room, l.line_h, text, face, style);
    };
    put(left, top, &l.text.title, Face::Title, TextStyle::Strong);
    if let Some((up, price)) = &l.text.price {
        let arrow = left + ui::ui_width_px(&l.text.title, Face::Title, l.scale) + px(6.0);
        let (mark, style) = if *up {
            ("▲", TextStyle::Up)
        } else {
            ("▼", TextStyle::Down)
        };
        put(arrow, top, mark, Face::Caption, style);
        let x = arrow + px(TOAST_ARROW - 6.0);
        put(x, top, price, Face::Title, TextStyle::Strong);
    }
    let below = top + l.line_h + px(3.0);
    for (i, line) in l.detail.iter().enumerate() {
        let y = below + i as i64 * l.line_h;
        put(left, y, line, Face::Caption, TextStyle::Normal);
    }
    let extra_x = l.close_x - ui::ui_width_px(&l.extra, Face::Caption, l.scale);
    put(extra_x, below, &l.extra, Face::Caption, TextStyle::Faint);

    let close = (l.close_x, top, px(TOAST_CLOSE), l.line_h);
    let mut pen = IconPen::new(scene, close, l.scale, Ink::Icon, clip);
    for d in [-3.5, 3.5] {
        pen.path(&[(-3.5, -d), (3.5, d)]);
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
            weekend: true,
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
            zone: &TimeZone::UTC,
            weekend: None,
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
            zone: &TimeZone::UTC,
            weekend: None,
        };
        let geom_h1 = AlertGeom {
            bars: &gap_bars,
            bar_seconds: BarSize::H1.seconds(),
            zone: &TimeZone::UTC,
            weekend: None,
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

        // Ohne Platz für beides geht das Ziel vor den weiteren Alarmen.
        let msg = "IB · Alarm SPY ▲ 5.10 (Ziel 5.00)";
        let tight = AlertToastLayout::new(0, 200, 200, 300, 1.0, metrics, msg, 3).unwrap();
        assert_eq!(
            (tight.detail.as_slice(), tight.extra.as_str()),
            (&["Ziel 5.00".to_owned()][..], "")
        );
        let wide = AlertToastLayout::new(0, 600, 600, 300, 1.0, metrics, msg, 3).unwrap();
        assert_eq!(wide.extra, "3 weitere");

        // Lange Notiz bei breitem Fenster: Der Toast endet vor `right_edge`
        // (Preisachse), die Notiz läuft über zwei Zeilen und ist gekürzt.
        let long = "Alarm SPY ▲ 505.25 (Ziel 505.00) ".to_owned() + &"Notiz ".repeat(40);
        let capped = AlertToastLayout::new(36, 700, 1600, 700, 1.0, metrics, &long, 0).unwrap();
        assert!(capped.x0 + capped.width <= 700, "endet vor der Preisachse");
        assert_eq!(capped.text.title, "SPY");
        assert_eq!(capped.detail.len(), 2);
        assert!(capped.detail[0].starts_with("Ziel 505.00 Notiz"));
        assert!(capped.detail[1].ends_with('…'));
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

    #[test]
    fn toast_reads_every_message_it_gets() {
        let parts = |text: &str| {
            let t = ToastText::of(text);
            let price = t.price.map(|(up, p)| (up, p.to_owned()));
            (t.title, price, t.detail)
        };
        let is = |title: &str, price: Option<(bool, &str)>, detail: &str| {
            let price = price.map(|(up, p)| (up, p.to_owned()));
            (title.to_owned(), price, detail.to_owned())
        };
        let mut fired = TriggeredAlert {
            alert_id: 1,
            symbol: "BRK B".into(),
            price: 506.3,
            target_price: 506.25,
            crossed_up: true,
            triggered_at: 0,
            note: String::new(),
        };
        let tick = Tick::of(0.01);
        assert_eq!(
            parts(&fired.message(tick)),
            is("BRK B", Some((true, "506.30")), "Ziel 506.25")
        );
        fired.crossed_up = false;
        fired.note = "Ausbruch (Woche)".into();
        assert_eq!(
            parts(&format!("IB · {}", fired.message(tick))),
            is("BRK B", Some((false, "506.30")), "Ausbruch (Woche)")
        );
        assert_eq!(
            parts(&format!("Wochenende ~ · {}", fired.message(tick))),
            is(
                "BRK B",
                Some((false, "~506.30")),
                "Wochenendkurs · Ausbruch (Woche)"
            )
        );
        assert_eq!(
            parts("SPY, QQQ · kein IB-Echtzeitkurs für Alarm"),
            is("SPY, QQQ", None, "Kein IB-Echtzeitkurs für Alarm")
        );
        assert_eq!(parts("Nur Text"), is("Nur Text", None, ""));
    }

    #[test]
    fn toast_lines_break_between_words() {
        let width = |t: &str| t.chars().count() as i64;
        let lines = |t: &str, avail| two_lines(t, avail, avail, &width);
        assert_eq!(lines("", 10), Vec::<String>::new());
        assert_eq!(lines("kurz", 10), ["kurz"]);
        assert_eq!(lines("eins zwei drei", 10), ["eins zwei", "drei"]);
        assert_eq!(lines("Übergröße läuft aus", 10), ["Übergröße", "läuft aus"]);
        assert_eq!(
            lines("eins zwei drei vier fünf", 10),
            ["eins zwei", "drei vier…"]
        );
        assert_eq!(lines("Wortungetüm", 6), ["Wortu…"]);
        assert_eq!(lines("endet mit…", 20), ["endet mit…"]);
    }

    /// Linie von `a` nach `b` (Kerze, Preis) auf Kerzen von 200 s ab 1000.
    fn line(a: (i64, f64), b: (i64, f64), ray: bool) -> Drawing {
        let at = |(i, price): (i64, f64)| Anchor {
            time: 1000 + 200 * i,
            price,
        };
        let (a, b) = (at(a), at(b));
        Drawing {
            id: 1,
            shape: if ray {
                DrawingShape::Ray { a, b }
            } else {
                DrawingShape::Trendline { a, b }
            },
            color: Default::default(),
            style: Default::default(),
            width: Default::default(),
        }
    }

    #[test]
    fn a_line_that_ends_before_now_is_reported_and_can_be_extended() {
        let bars: Vec<Bar> = (0..20)
            .map(|i| Bar {
                time: 1000 + 200 * i,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect();
        let geoms = [AlertGeom {
            bars: &bars,
            bar_seconds: 200,
            zone: &TimeZone::UTC,
            weekend: None,
        }];
        let target = AlertTarget::Drawing {
            drawing_id: 1,
            log_scale: false,
            bar_size: None,
        };
        let now = 1000 + 200 * 15;
        let ended = |d: &Drawing| line_ended(&target, std::slice::from_ref(d), now, &geoms);
        let price =
            |d: &Drawing| resolve_target_price(&target, std::slice::from_ref(d), now, &geoms);
        // Beide Zeichenrichtungen enden bei Kerze 10.
        for (a, b) in [((0, 100.0), (10, 110.0)), ((10, 110.0), (0, 100.0))] {
            let d = line(a, b, false);
            assert!(ended(&d));
            assert_eq!(price(&d), None);
            let longer = Drawing {
                shape: extended_right(&d.shape).unwrap(),
                ..d
            };
            assert!(!ended(&longer));
            assert!((price(&longer).unwrap() - 115.0).abs() < 1e-9);
        }
        // Reicht bis Kerze 18 oder beginnt erst dort: nicht zu Ende.
        assert!(!ended(&line((0, 100.0), (18, 110.0), false)));
        let later = line((17, 100.0), (18, 110.0), false);
        assert!(!ended(&later));
        assert_eq!(price(&later), None);
        // Ein nach links gezogener Strahl endet an seinem Anfang.
        let left = line((10, 110.0), (0, 100.0), true);
        assert!(ended(&left));
        assert_eq!(extended_right(&left.shape), None);
    }

    #[test]
    fn a_ray_alarm_rests_after_the_close() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let at = |day: i8, h: i8, m: i8, s: i8| {
            let t = jiff::civil::date(2026, 11, day).at(h, m, s, 0);
            zone.to_timestamp(t).unwrap().as_second()
        };
        // Zehn Handelstage in 5m, nur regulärer Handel, zuletzt Dienstag.
        let bars: Vec<Bar> = [4, 5, 6, 9, 10, 11, 12, 13, 16, 17]
            .into_iter()
            .flat_map(|d| (0..78).map(move |i| (d, i)))
            .map(|(d, i)| Bar {
                time: at(d, 9, 30, 0) + 300 * i,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect();
        let geoms = [AlertGeom {
            bars: &bars,
            bar_seconds: 300,
            zone: &zone,
            weekend: None,
        }];
        // Steigt je Kerze um 1 und liegt um 15:55 bei 100, zum Schluss bei 101.
        let ray = |price| Anchor {
            time: at(17, 15, 55, 0),
            price,
        };
        let shape = DrawingShape::Ray {
            a: Anchor {
                time: at(17, 15, 50, 0),
                price: 99.0,
            },
            b: ray(100.0),
        };
        let drawings = [Drawing {
            shape,
            ..line((0, 0.0), (1, 1.0), true)
        }];
        let target = AlertTarget::Drawing {
            drawing_id: 1,
            log_scale: false,
            bar_size: None,
        };
        let fired = |from: (i64, f64), to: (i64, f64)| {
            let mut alerts = [mk_alert(
                1,
                "SPY",
                target.clone(),
                AlertCondition::Crossing,
                false,
            )];
            evaluate_alerts(
                &mut alerts,
                "SPY",
                from.0,
                from.1,
                to.0,
                to.1,
                &drawings,
                &geoms,
            )
            .len()
        };
        // Nachbörse knapp über und knapp unter der Linie, kaum bewegt.
        for p in [101.05, 100.95] {
            let evening = (at(17, 17, 0, 0), p);
            assert_eq!(fired(evening, (at(17, 19, 0, 0), p + 0.01)), 0);
            assert_eq!(fired(evening, (at(18, 9, 29, 0), p - 0.01)), 0);
        }
        // In der letzten Kerze steigt die Linie dagegen über den Kurs.
        let last = (at(17, 15, 55, 1), 100.5);
        assert_eq!(fired(last, (at(17, 15, 59, 0), 100.5)), 1);
    }
}
