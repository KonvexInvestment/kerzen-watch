//! Bildtakt im echten Fenster (Plan S3.3, Beweis 7, Teil „Vsync“).
//!
//! `kerzen-watch --synthetic --auto-pan 10` verschiebt nach dem ersten Bild
//! zehn Sekunden lang in jedem Bild um [`STEP_LOGICAL`] logische Pixel und
//! merkt sich, wann jedes Bild an die Oberfläche ging. Danach ist das
//! Fenster still. Die Auswertung hier ist nur eine Gegenprobe; maßgeblich
//! ist die externe Messung (Instruments bzw. PresentMon).
//!
//! Verpasst heißt: Bei der Bildwiederholrate des Bildschirms hätte es mehr
//! Bilder geben müssen. Erwartet sind `round(Dauer / Periode)` Abstände;
//! jeder fehlende zählt als verpasstes Bild. Als Periode dient der Median
//! der gemessenen Abstände: Die Rate, die das System für den Bildschirm
//! meldet, stimmte am Mac nicht mit dem tatsächlichen Takt überein (100
//! statt 120 Hz laut Instruments).

use std::time::{Duration, Instant};

/// Verschiebung je Bild in logischen Pixeln.
pub const STEP_LOGICAL: f64 = 3.0;

/// Höchstens dieser Anteil verpasster Bilder (Beweis 7).
pub const MAX_MISSED: f64 = 0.01;

/// Ergebnis der Gegenprobe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// Gezeigte Bilder.
    pub frames: usize,
    /// Erwartete Abstände bei der Bildwiederholrate.
    pub expected: u64,
    /// Fehlende Abstände.
    pub missed: u64,
    pub period_ms: f64,
    /// Längster Abstand zweier Bilder.
    pub worst_ms: f64,
}

impl Pace {
    pub fn missed_share(&self) -> f64 {
        if self.expected == 0 {
            0.0
        } else {
            self.missed as f64 / self.expected as f64
        }
    }

    pub fn text(&self) -> String {
        format!(
            "Bildtakt (Gegenprobe im Programm): {} Bilder, Periode {:.3} ms, erwartet {} Abstände, verpasst {} ({:.2} %, Grenze {} %), längster Abstand {:.3} ms",
            self.frames,
            self.period_ms,
            self.expected,
            self.missed,
            100.0 * self.missed_share(),
            100.0 * MAX_MISSED,
            self.worst_ms
        )
    }
}

/// Auswertung der Zeitpunkte (Sekunden ab beliebigem Nullpunkt, aufsteigend)
/// bei `period` Sekunden je Bild; `None` bei weniger als zwei Bildern.
pub fn analyze(times: &[f64], period: f64) -> Option<Pace> {
    if times.len() < 2 || !(period.is_finite() && period > 0.0) {
        return None;
    }
    let span = times[times.len() - 1] - times[0];
    let intervals = (times.len() - 1) as u64;
    let expected = ((span / period).round() as u64).max(intervals);
    let worst = times.windows(2).map(|w| w[1] - w[0]).fold(0.0f64, f64::max);
    Some(Pace {
        frames: times.len(),
        expected,
        missed: expected - intervals,
        period_ms: period * 1000.0,
        worst_ms: worst * 1000.0,
    })
}

/// Median der Abstände aufeinanderfolgender Zeitpunkte.
pub fn median_interval(times: &[f64]) -> Option<f64> {
    let mut d: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    if d.is_empty() {
        return None;
    }
    d.sort_by(f64::total_cmp);
    Some(d[d.len() / 2])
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

    pub fn direction(&self) -> f64 {
        self.direction
    }

    pub fn turn(&mut self) {
        self.direction = -self.direction;
    }

    /// Gegenprobe mit dem Median der Abstände als Periode.
    pub fn analyze(&self) -> Option<Pace> {
        let first = *self.presents.first()?;
        let times: Vec<f64> = self
            .presents
            .iter()
            .map(|t| t.duration_since(first).as_secs_f64())
            .collect();
        analyze(&times, median_interval(&times)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_frames_miss_nothing() {
        let p = 1.0 / 144.0;
        let times: Vec<f64> = (0..1441).map(|i| f64::from(i) * p).collect();
        let pace = analyze(&times, p).unwrap();
        assert_eq!((pace.frames, pace.expected, pace.missed), (1441, 1440, 0));
        assert!((pace.worst_ms - 6.944).abs() < 0.01);
    }

    #[test]
    fn a_doubled_interval_is_one_missed_frame() {
        let p = 0.01;
        let mut times: Vec<f64> = (0..100).map(|i| f64::from(i) * p).collect();
        // Bild 50 fehlt: ab dort alles eine Periode später.
        for t in &mut times[50..] {
            *t += p;
        }
        let pace = analyze(&times, p).unwrap();
        assert_eq!((pace.expected, pace.missed), (100, 1));
        assert!((pace.missed_share() - 0.01).abs() < 1e-12);
        assert!((pace.worst_ms - 20.0).abs() < 1e-9);
    }

    #[test]
    fn too_few_frames_or_bad_period_give_nothing() {
        assert_eq!(analyze(&[0.0], 0.01), None);
        assert_eq!(analyze(&[0.0, 0.01], 0.0), None);
        assert_eq!(analyze(&[0.0, 0.01], f64::NAN), None);
    }

    #[test]
    fn auto_pan_runs_for_its_duration_then_stops() {
        let mut a = AutoPan::new(Duration::from_millis(30));
        let t0 = Instant::now();
        assert!(a.presented(t0));
        assert!(a.presented(t0 + Duration::from_millis(10)));
        assert!(!a.presented(t0 + Duration::from_millis(30)));
        // danach bleibt es still, auch bei weiteren Bildern
        assert!(!a.presented(t0 + Duration::from_millis(40)));
        let pace = a.analyze().unwrap();
        assert_eq!(pace.frames, 3);
        // Abstände 10 und 20 ms: Median 20 ms, erwartet 2 Abstände, keiner fehlt.
        assert_eq!((pace.expected, pace.missed), (2, 0));
        assert_eq!(median_interval(&[0.0, 0.01, 0.02, 0.05]), Some(0.01));
        assert_eq!(median_interval(&[1.0]), None);
        a.turn();
        assert_eq!(a.direction(), -1.0);
    }
}
