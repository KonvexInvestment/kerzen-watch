//! Bildtakt im echten Fenster (Plan S3.3, Beweis 7, Teil „Vsync“).
//!
//! `kerzen-watch --synthetic --auto-pan 10` verschiebt nach dem ersten Bild
//! zehn Sekunden lang in jedem Bild um [`STEP_LOGICAL`] logische Pixel und
//! merkt sich, wann jedes Bild an die Oberfläche ging. Danach ist das
//! Fenster still. Die Auswertung hier ist nur eine Gegenprobe; maßgeblich
//! ist die externe Messung (Instruments bzw. PresentMon).
//!
//! Verpasste Bilder zählt nur die externe Messung: Sie kennt den Takt des
//! Bildschirms. Das Programm kennt ihn nicht verlässlich (am Mac meldete
//! das System 100 Hz, Instruments maß 120 Hz), und aus den eigenen
//! Abständen allein ließe sich ein gleichmäßiger halber Takt nicht von
//! einem vollen unterscheiden. Die Gegenprobe beschreibt deshalb nur den
//! eigenen Takt: Median und längster Abstand und wie viele Abstände
//! deutlich länger als der Median sind.

use std::time::{Duration, Instant};

/// Verschiebung je Bild in logischen Pixeln.
pub const STEP_LOGICAL: f64 = 3.0;

/// Abstände über diesem Vielfachen des Medians zählen als lang.
pub const LONG_FACTOR: f64 = 1.5;

/// Beschreibung des eigenen Takts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// Gezeigte Bilder.
    pub frames: usize,
    /// Zeit vom ersten bis zum letzten Bild.
    pub span_ms: f64,
    /// Median der Abstände.
    pub median_ms: f64,
    /// Längster Abstand zweier Bilder.
    pub worst_ms: f64,
    /// Abstände länger als [`LONG_FACTOR`] · Median.
    pub long: usize,
}

impl Pace {
    pub fn text(&self) -> String {
        format!(
            "Bildtakt (Gegenprobe im Programm, nur Beschreibung): {} Bilder in {:.3} s, Median-Abstand {:.3} ms ({:.1} Hz), längster Abstand {:.3} ms, {} Abstände länger als {LONG_FACTOR} · Median; verpasste Bilder zählt die externe Messung",
            self.frames,
            self.span_ms / 1000.0,
            self.median_ms,
            1000.0 / self.median_ms,
            self.worst_ms,
            self.long
        )
    }
}

/// Beschreibung der Zeitpunkte (Sekunden ab beliebigem Nullpunkt,
/// aufsteigend); `None` bei weniger als zwei Bildern.
pub fn describe(times: &[f64]) -> Option<Pace> {
    let mut d: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    if d.is_empty() {
        return None;
    }
    d.sort_by(f64::total_cmp);
    let n = d.len();
    // Bei gerader Anzahl der Mittelwert der beiden mittleren Abstände.
    let median = if n.is_multiple_of(2) {
        (d[n / 2 - 1] + d[n / 2]) / 2.0
    } else {
        d[n / 2]
    };
    let worst = d[n - 1];
    Some(Pace {
        frames: times.len(),
        span_ms: (times[times.len() - 1] - times[0]) * 1000.0,
        median_ms: median * 1000.0,
        worst_ms: worst * 1000.0,
        long: d.iter().filter(|&&x| x > LONG_FACTOR * median).count(),
    })
}

/// Zustand des automatischen Verschiebens.
#[derive(Debug, Clone)]
pub struct AutoPan {
    duration: Duration,
    started: Option<Instant>,
    presents: Vec<Instant>,
    /// +1 oder −1; dreht an einer Grenze.
    direction: f64,
    finished: bool,
}

impl AutoPan {
    pub fn new(duration: Duration) -> AutoPan {
        AutoPan {
            duration,
            started: None,
            presents: Vec::new(),
            direction: 1.0,
            finished: false,
        }
    }

    /// Nach jedem gezeigten Bild: `true`, solange weiter verschoben wird.
    pub fn presented(&mut self, now: Instant) -> bool {
        if self.finished {
            return false;
        }
        let started = *self.started.get_or_insert(now);
        self.presents.push(now);
        if now.duration_since(started) >= self.duration {
            self.finished = true;
        }
        !self.finished
    }

    /// Die Dauer ist um.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn direction(&self) -> f64 {
        self.direction
    }

    pub fn turn(&mut self) {
        self.direction = -self.direction;
    }

    /// Beschreibung des eigenen Takts.
    pub fn describe(&self) -> Option<Pace> {
        let first = *self.presents.first()?;
        let times: Vec<f64> = self
            .presents
            .iter()
            .map(|t| t.duration_since(first).as_secs_f64())
            .collect();
        describe(&times)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_frames_have_no_long_intervals() {
        let p = 1.0 / 144.0;
        let times: Vec<f64> = (0..1441).map(|i| f64::from(i) * p).collect();
        let pace = describe(&times).unwrap();
        assert_eq!((pace.frames, pace.long), (1441, 0));
        assert!((pace.median_ms - 6.944).abs() < 0.01);
        assert!((pace.worst_ms - 6.944).abs() < 0.01);
        assert!((pace.span_ms - 10_000.0).abs() < 1e-6);
    }

    #[test]
    fn a_doubled_interval_is_long() {
        let p = 0.01;
        let mut times: Vec<f64> = (0..100).map(|i| f64::from(i) * p).collect();
        // Bild 50 fehlt: ab dort alles eine Periode später.
        for t in &mut times[50..] {
            *t += p;
        }
        let pace = describe(&times).unwrap();
        assert_eq!(pace.long, 1);
        assert!((pace.worst_ms - 20.0).abs() < 1e-9);
        assert!((pace.median_ms - 10.0).abs() < 1e-9);
    }

    /// Codex R1: Ein gleichmäßiger halber Takt sieht von innen gleichmäßig
    /// aus; deshalb behauptet die Gegenprobe keine verpassten Bilder.
    #[test]
    fn half_rate_is_described_not_judged() {
        let times: Vec<f64> = (0..61).map(|i| f64::from(i) / 60.0).collect();
        let pace = describe(&times).unwrap();
        assert_eq!(pace.long, 0);
        assert!(pace.text().contains("60.0 Hz"));
        assert!(pace.text().contains("externe Messung"));
    }

    /// Codex R2: gerade Anzahl, Median aus den beiden mittleren Abständen.
    #[test]
    fn even_count_median_is_the_mean_of_the_middle_pair() {
        let pace = describe(&[0.0, 0.008, 0.040]).unwrap();
        assert!((pace.median_ms - 20.0).abs() < 1e-9);
        assert_eq!(pace.long, 1);
    }

    #[test]
    fn too_few_frames_give_nothing() {
        assert_eq!(describe(&[]), None);
        assert_eq!(describe(&[0.0]), None);
    }

    #[test]
    fn auto_pan_runs_for_its_duration_then_stops() {
        let mut a = AutoPan::new(Duration::from_millis(30));
        let t0 = Instant::now();
        assert!(a.presented(t0));
        assert!(a.presented(t0 + Duration::from_millis(10)));
        assert!(!a.is_finished());
        assert!(!a.presented(t0 + Duration::from_millis(30)));
        assert!(a.is_finished());
        // danach bleibt es still, auch bei weiteren Bildern
        assert!(!a.presented(t0 + Duration::from_millis(40)));
        let pace = a.describe().unwrap();
        assert_eq!(pace.frames, 3);
        a.turn();
        assert_eq!(a.direction(), -1.0);
    }
}
