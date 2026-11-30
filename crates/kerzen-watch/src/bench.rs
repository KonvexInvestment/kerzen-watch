//! Bench-Modus (Plan S3.3, Beweis 7): `cargo run --release -p kerzen-watch -- --bench`.
//!
//! - 100 000 künstliche Kerzen, fester Startwert, also bei jedem Lauf gleich.
//! - Skript mit einer Eingabe je Bild: Verschieben und Zoomen über den
//!   ganzen Bereich bis „alle Kerzen in der Fläche“, durch denselben
//!   [`Navigator`] wie im Fenster.
//! - Offscreen ohne Vsync, Zielgröße wie die echten Bildschirme: 2880 × 5120
//!   bei Skalierung 2,0 (Mac), 2160 × 3840 bei 1,5 (Windows).
//! - Gemessen wird Bild für Bild: CPU vom Bildanfang (Eingabe) bis zum
//!   Absenden, dann `device.poll` mit Warten bis zum Abschluss. Die
//!   Arbeitszeit ist beides zusammen; bestanden heißt p99 ≤ 6,9 ms.
//! - Die ersten [`WARMUP`] Bilder zählen nicht (Pipelines, Puffer, Schrift).

use std::time::{Duration, Instant};

use kw_core::{Bar, Input, Navigator, PlotRect, geometry};
use kw_render::{Headless, Offscreen, Palette, Renderer, TARGET_FORMAT, gpu};

/// Anzahl der künstlichen Kerzen.
pub const BARS: usize = 100_000;

/// Grenze für das 99. Perzentil der Arbeitszeit je Bild.
pub const LIMIT_MS: f64 = 6.9;

/// Bilder zum Aufwärmen, nicht gemessen.
pub const WARMUP: usize = 30;

/// Größe und Länge eines Laufs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchConfig {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub frames: usize,
}

impl BenchConfig {
    /// Zielgröße des Bildschirms dieses Systems (Plan S3.3).
    pub fn for_this_system(frames: usize) -> BenchConfig {
        if cfg!(windows) {
            BenchConfig {
                width: 2160,
                height: 3840,
                scale: 1.5,
                frames,
            }
        } else {
            BenchConfig {
                width: 2880,
                height: 5120,
                scale: 2.0,
                frames,
            }
        }
    }
}

/// Künstliche Reihe: Zufallsweg um 4000 mit Tick 0,25, ab und zu ein
/// Ausreißer. Fester Startwert (xorshift64), Zeiten im Minutentakt.
pub fn synthetic_bars(n: usize) -> Vec<Bar> {
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // 53 Bit in [0, 1)
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let tick = 0.25;
    let snap = |p: f64| (p / tick).round() * tick;
    let mut close = 4000.0;
    (0..n)
        .map(|i| {
            let open = close;
            close = snap(open + (next() - 0.5) * 8.0);
            let reach = if next() < 0.002 { 60.0 } else { 3.0 };
            let high = snap(open.max(close) + next() * reach);
            let low = snap(open.min(close) - next() * reach);
            Bar {
                time: 1_700_000_000 + 60 * i as i64,
                open,
                high,
                low,
                close,
            }
        })
        .collect()
}

/// Eine Eingabe je Bild, in vier Abschnitten:
/// 1. Verschieben beim Startabstand zu den älteren Kerzen hin (dort ist
///    die Reihe lang genug, keine Grenze), Maus wandert mit.
/// 2. Zoom mit dem Touchpad heraus bis „alle Kerzen in der Fläche“ und
///    wieder hinein, im Wechsel.
/// 3. Ganz herausgezoomt hin und her verschieben (größte Verdichtung).
/// 4. Mausrad-Zoom und Ziehen im Wechsel.
pub fn script(width: u32, frames: usize) -> Vec<Input> {
    let w = f64::from(width);
    let quarter = frames.div_ceil(4).max(1);
    (0..frames)
        .map(|i| {
            let phase = i / quarter;
            let j = i % quarter;
            let x = w * (0.1 + 0.8 * ((j % 97) as f64 / 97.0));
            match phase {
                0 if j.is_multiple_of(2) => Input::CursorMoved { x, y: 100.0 },
                0 => Input::Pixels { x: 13.7, y: 0.0 },
                1 => {
                    let out = (j / 90).is_multiple_of(2);
                    Input::Pixels {
                        x: 0.0,
                        y: if out { -60.0 } else { 60.0 },
                    }
                }
                2 if j < 120 => Input::Pinch(-1.0),
                // Hin und her, je Richtung höchstens 150 · 7 px.
                2 => Input::Pixels {
                    x: if (j / 150).is_multiple_of(2) {
                        7.0
                    } else {
                        -7.0
                    },
                    y: 0.0,
                },
                _ => match j % 4 {
                    0 => Input::Lines {
                        x: 0.0,
                        y: if (j / 60).is_multiple_of(2) {
                            1.0
                        } else {
                            -1.0
                        },
                    },
                    1 => Input::Press,
                    2 => Input::CursorMoved { x, y: 200.0 },
                    _ => Input::Release,
                },
            }
        })
        .collect()
}

/// Perzentil nach dem Rang der sortierten Werte (`p` in 0..=100).
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// Kennzahlen einer Messreihe in Millisekunden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

impl Stats {
    pub fn of(values: &[Duration]) -> Stats {
        let mut ms: Vec<f64> = values.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
        ms.sort_by(f64::total_cmp);
        Stats {
            p50: percentile(&ms, 50.0),
            p90: percentile(&ms, 90.0),
            p99: percentile(&ms, 99.0),
            max: ms.last().copied().unwrap_or(f64::NAN),
        }
    }
}

/// Ergebnis eines Laufs.
#[derive(Debug, Clone)]
pub struct Report {
    pub adapter: String,
    pub config: BenchConfig,
    pub measured: usize,
    pub cpu: Stats,
    pub total: Stats,
    pub rects: (usize, usize),
    pub min_spacing_px: f64,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.total.p99 <= LIMIT_MS
    }

    pub fn text(&self) -> String {
        let c = self.config;
        let line = |name: &str, s: Stats| {
            format!(
                "{name}: p50 {:.3} ms, p90 {:.3} ms, p99 {:.3} ms, max {:.3} ms",
                s.p50, s.p90, s.p99, s.max
            )
        };
        format!(
            "kerzen-watch Bench (Beweis 7)\n{}\nZiel {} × {} px, Skalierung {}, {} Kerzen, {} Bilder gemessen (+{} zum Aufwärmen)\nRechtecke je Bild {} bis {}, kleinster Abstand {:.4} px je Kerze\n{}\n{}\np99 der Arbeitszeit {:.3} ms, Grenze {LIMIT_MS} ms: {}",
            self.adapter,
            c.width,
            c.height,
            c.scale,
            BARS,
            self.measured,
            WARMUP,
            self.rects.0,
            self.rects.1,
            self.min_spacing_px,
            line("CPU bis Absenden", self.cpu),
            line("Arbeitszeit (CPU + Warten auf die GPU)", self.total),
            self.total.p99,
            if self.passed() {
                "bestanden"
            } else {
                "nicht bestanden"
            }
        )
    }
}

/// Ein Lauf auf dem Hochleistungsadapter, offscreen.
pub fn run(config: BenchConfig) -> Result<Report, String> {
    let gpu = Headless::new().map_err(|e| format!("GPU: {e}"))?;
    let info = gpu.adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(format!(
            "Software-Adapter, Messung ohne Aussage: {}",
            gpu::describe(&info)
        ));
    }
    let (device, queue) = (&gpu.device, &gpu.queue);
    let target = Offscreen::new(device, config.width, config.height, TARGET_FORMAT);
    let mut renderer = Renderer::new(device, queue, TARGET_FORMAT, Palette::default());
    let bars = synthetic_bars(BARS);
    let plot = PlotRect {
        x0: 0,
        y0: 0,
        width: config.width,
        height: config.height,
    };
    let mut nav = Navigator::new(0.25);
    nav.layout(&bars, plot, config.scale);
    let inputs = script(config.width, config.frames + WARMUP);
    let (mut cpu, mut total) = (Vec::new(), Vec::new());
    let (mut fewest, mut most) = (usize::MAX, 0usize);
    let mut min_spacing = f64::INFINITY;
    for (i, input) in inputs.into_iter().enumerate() {
        let t0 = Instant::now();
        nav.input(&bars, input);
        let view = nav.layout(&bars, plot, config.scale);
        let scene = geometry::scene(&bars, &view);
        renderer
            .prepare(
                device,
                queue,
                config.width,
                config.height,
                config.scale,
                &scene,
            )
            .map_err(|e| format!("Text: {e}"))?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bench"),
        });
        renderer
            .render(&mut encoder, target.view())
            .map_err(|e| format!("Text: {e}"))?;
        let index = queue.submit(Some(encoder.finish()));
        let t1 = Instant::now();
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: Some(Duration::from_secs(10)),
            })
            .map_err(|e| format!("Warten auf die GPU: {e}"))?;
        let t2 = Instant::now();
        renderer.after_frame();
        if i >= WARMUP {
            cpu.push(t1 - t0);
            total.push(t2 - t0);
            fewest = fewest.min(scene.rects.len());
            most = most.max(scene.rects.len());
            min_spacing = min_spacing.min(view.spacing_px());
        }
    }
    Ok(Report {
        adapter: gpu::describe(&info),
        config,
        measured: total.len(),
        cpu: Stats::of(&cpu),
        total: Stats::of(&total),
        rects: (fewest, most),
        min_spacing_px: min_spacing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kw_core::view::SUBPIXEL;

    #[test]
    fn synthetic_bars_are_valid_and_repeatable() {
        let a = synthetic_bars(10_000);
        assert_eq!(a, synthetic_bars(10_000));
        for w in a.windows(2) {
            assert!(w[0].time < w[1].time);
        }
        for b in &a {
            b.validate().expect("gültige Kerze");
        }
        // Ausreißer kommen vor.
        assert!(a.iter().any(|b| b.high - b.open.max(b.close) > 10.0));
    }

    #[test]
    fn percentile_uses_the_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), 50.0);
        assert_eq!(percentile(&v, 99.0), 99.0);
        assert_eq!(percentile(&v, 100.0), 100.0);
        assert_eq!(percentile(&[3.0], 99.0), 3.0);
        assert!(percentile(&[], 50.0).is_nan());
    }

    #[test]
    /// Auf beiden Zielgrößen gleich geprüft, unabhängig vom System, auf dem
    /// der Test läuft (die Schwellen hängen nicht an einer Größe).
    fn script_reaches_the_most_zoomed_out_view_and_pans_there() {
        for (width, height, scale) in [(2880, 5120, 2.0), (2160, 3840, 1.5)] {
            let frames = 2000;
            let quarter = frames / 4;
            let bars = synthetic_bars(BARS);
            let plot = PlotRect {
                x0: 0,
                y0: 0,
                width,
                height,
            };
            let mut nav = Navigator::new(0.25);
            nav.layout(&bars, plot, scale);
            let inputs = script(width, frames);
            assert_eq!(inputs.len(), frames);
            let (min, max) = kw_core::nav::spacing_limits(plot, scale, BARS);
            let mut changed = [0usize; 4];
            let (mut at_min, mut panned_at_min, mut largest) = (0, 0, 0);
            for (i, input) in inputs.into_iter().enumerate() {
                let before = *nav.view().unwrap();
                let moved = nav.input(&bars, input);
                let v = *nav.view().unwrap();
                changed[i / quarter] += usize::from(moved);
                at_min += usize::from(v.spacing == min);
                panned_at_min += usize::from(moved && before.spacing == min && v.spacing == min);
                largest = largest.max(v.spacing);
            }
            let size = format!("{width}x{height}");
            // Ganz heraus: weniger als ein Pixel je Kerze, viele Bilder lang,
            // und dort wird wirklich verschoben (größte Verdichtung).
            assert!(min < SUBPIXEL, "{size}");
            assert!(at_min > 200, "{size}: {at_min}");
            assert!(panned_at_min > 100, "{size}: {panned_at_min}");
            // Hinein bis über den Startabstand.
            let start = (8.0 * scale) as i64 * SUBPIXEL;
            assert!(largest > start && largest <= max, "{size}");
            // Jeder Abschnitt bewegt die Ansicht in vielen Bildern.
            for (phase, n) in changed.iter().enumerate() {
                assert!(*n > quarter / 5, "{size}, Abschnitt {phase}: {n}");
            }
        }
    }

    #[test]
    fn report_passes_only_below_the_limit() {
        let stats = |p99| Stats {
            p50: 1.0,
            p90: 2.0,
            p99,
            max: 9.0,
        };
        let mut r = Report {
            adapter: "Adapter".into(),
            config: BenchConfig::for_this_system(10),
            measured: 10,
            cpu: stats(1.0),
            total: stats(6.9),
            rects: (1, 2),
            min_spacing_px: 0.03,
        };
        assert!(r.passed());
        assert!(r.text().contains("bestanden"));
        r.total = stats(6.91);
        assert!(!r.passed());
        assert!(r.text().contains("nicht bestanden"));
    }
}
