//! Bench-Modus (Plan S3.3, Beweis 7): `cargo run --release -p kerzen-watch -- --bench`.
//!
//! - 100 000 künstliche Kerzen, fester Startwert, also bei jedem Lauf gleich.
//! - Skript mit einem Schritt je Bild (eine oder mehrere Eingaben):
//!   Verschieben und Zoomen über den ganzen Bereich bis „alle Kerzen in der
//!   Fläche“, durch denselben [`Navigator`] wie im Fenster.
//! - Gezeichnet und gemessen werden wie im Fenster nur Schritte, die die
//!   Ansicht ändern; Schritte an einem Anschlag zählen als übersprungen.
//!   Bestanden heißt auch: jeder Abschnitt hat genug bewegte Bilder, und
//!   ganz herausgezoomt wurde verschoben ([`Coverage`]).
//! - Offscreen ohne Vsync, Zielgröße wie die echten Bildschirme: 2880 × 5120
//!   bei Skalierung 2,0 (Mac), 2160 × 3840 bei 1,5 (Windows).
//! - Gemessen wird Bild für Bild: CPU vom Bildanfang (Eingabe) bis zum
//!   Absenden, dann `device.poll` mit Warten bis zum Abschluss. Die
//!   Arbeitszeit ist beides zusammen; bestanden heißt p99 ≤ 6,9 ms.
//! - Die ersten [`WARMUP`] gezeichneten Bilder zählen nicht (Pipelines,
//!   Puffer, Schrift).
//! - Seit S4 enthält jedes Bild Preisachse und Zeitachse, mit der Maus
//!   über der Fläche auch das Fadenkreuz; die Fläche der Kerzen ist
//!   entsprechend kleiner. Zeitachse und Breite der Preisachse werden wie
//!   im Fenster einmal vor dem Lauf berechnet.
//! - Ein Bild entsteht wie im Fenster, wenn sich die Ansicht oder das
//!   Fadenkreuz ändert ([`crosshair::cross_key`]); die Entscheidung liegt in
//!   der Messung. Der fünfte Abschnitt bewegt nur die Maus über der ganz
//!   herausgezoomten Reihe (Codex S4 R1): viele Kerzen je Spalte, die
//!   Werte des Fadenkreuzes werden zusammengefasst.

use std::time::{Duration, Instant};

use kw_core::indicators::{self, IndicatorSet};
use kw_core::studies::StudyLayer;
use kw_core::{Bar, ChartLayout, Decor, Input, Navigator, PlotRect, chart_scene, crosshair};
use kw_render::{Headless, Offscreen, Palette, Renderer, TARGET_FORMAT, gpu, offscreen};

use crate::chart::{Axes, Chart};

/// Anzahl der künstlichen Kerzen.
pub const BARS: usize = 100_000;

/// Grenze für das 99. Perzentil der Arbeitszeit je Bild.
pub const LIMIT_MS: f64 = 6.9;

/// Bilder zum Aufwärmen, nicht gemessen.
pub const WARMUP: usize = 30;

/// Höchstens so viele Schritte je Lauf (ohne Aufwärmen); mehr wäre nur
/// Speicher und Zeit ohne Aussage.
pub const MAX_STEPS: usize = 1_000_000;

/// Abschnitte des Skripts.
pub const PHASES: usize = 5;

/// Abschnitt, in dem nur die Maus das Fadenkreuz bewegt.
pub const CROSS_PHASE: usize = 4;

/// Mindestens so viele bewegte, gemessene Bilder je Abschnitt außer
/// [`CROSS_PHASE`].
pub const MIN_MOVED_PER_PHASE: usize = 150;

/// Mindestens so viele gemessene Bilder, in denen nur das Fadenkreuz wandert.
pub const MIN_CROSS_ONLY: usize = 150;

/// Mindestens so viele gemessene Bilder, die ganz herausgezoomt verschieben.
pub const MIN_PANNED_AT_MIN: usize = 150;

/// Größe und Länge eines Laufs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchConfig {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub frames: usize,
}

impl BenchConfig {
    /// Prüft die Schrittzahl, bevor Skript und GPU angelegt werden.
    pub fn check(&self) -> Result<(), String> {
        if (1..=MAX_STEPS).contains(&self.frames) {
            Ok(())
        } else {
            Err(format!(
                "{} Schritte: erlaubt sind 1 bis {MAX_STEPS}",
                self.frames
            ))
        }
    }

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
                // Ohne eigene Zufallszahl, damit die Preise gleich bleiben.
                volume: (800.0 + ((i * 7919) % 2400) as f64 + (close - open).abs() * 300.0).round(),
            }
        })
        .collect()
}

/// Was vor einem Bild geschieht.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Abschnitt `0..PHASES`.
    pub phase: usize,
    pub inputs: Vec<Input>,
}

/// Ein Schritt je Bild, in fünf Abschnitten:
/// 1. Verschieben beim Startabstand zu den älteren Kerzen hin (dort ist
///    die Reihe lang genug, keine Grenze), Maus wandert mit.
/// 2. Zoom mit dem Touchpad heraus bis „alle Kerzen in der Fläche“ und
///    wieder hinein, im Wechsel.
/// 3. Ganz herausgezoomt hin und her verschieben (größte Verdichtung).
/// 4. Mausrad-Zoom und Ziehen im Wechsel; ein Ziehschritt ist Drücken,
///    Bewegen und Loslassen vor demselben Bild.
/// 5. Ganz herauszoomen, dann nur die Maus über die Fläche bewegen.
pub fn script(width: u32, steps: usize) -> Vec<Step> {
    let w = f64::from(width);
    let quarter = steps.div_ceil(PHASES).max(1);
    (0..steps)
        .map(|i| {
            let phase = i / quarter;
            let j = i % quarter;
            let x = w * (0.1 + 0.8 * ((j % 97) as f64 / 97.0));
            let inputs = match phase {
                0 => vec![
                    Input::CursorMoved { x, y: 100.0 },
                    Input::Pixels { x: 13.7, y: 0.0 },
                ],
                1 => {
                    let out = (j / 90).is_multiple_of(2);
                    vec![Input::Pixels {
                        x: 0.0,
                        y: if out { -60.0 } else { 60.0 },
                    }]
                }
                2 if j < 120 => vec![Input::Pinch(-1.0)],
                // Hin und her, je Richtung höchstens 150 · 7 px.
                2 => vec![Input::Pixels {
                    x: if (j / 150).is_multiple_of(2) {
                        7.0
                    } else {
                        -7.0
                    },
                    y: 0.0,
                }],
                CROSS_PHASE.. if j < 60 => vec![Input::Pinch(-1.0)],
                CROSS_PHASE.. => vec![Input::CursorMoved {
                    x,
                    y: 100.0 + (j % 40) as f64 * 9.0,
                }],
                _ if j.is_multiple_of(2) => vec![
                    Input::CursorMoved { x, y: 200.0 },
                    Input::Lines {
                        x: 0.0,
                        y: if (j / 60).is_multiple_of(2) {
                            1.0
                        } else {
                            -1.0
                        },
                    },
                ],
                _ => {
                    let d = if (j / 2).is_multiple_of(2) {
                        23.0
                    } else {
                        -23.0
                    };
                    vec![
                        Input::CursorMoved { x, y: 200.0 },
                        Input::Press,
                        Input::CursorMoved { x: x + d, y: 200.0 },
                        Input::Release,
                    ]
                }
            };
            Step {
                phase: phase.min(PHASES - 1),
                inputs,
            }
        })
        .collect()
}

/// Wendet einen Schritt an und entscheidet wie das Fenster nach jeder
/// Eingabe, ob ein Bild nötig ist: Ansicht geändert oder Fadenkreuz anders
/// als im zuletzt gezeichneten Bild (`App::window_event`). Ein Schritt ist
/// ein Bild, wie mehrere Ereignisse vor einem Bild (Codex S4 R2).
/// Ergebnis: (Ansicht geändert, Bild nötig).
fn apply_like_window(
    nav: &mut Navigator,
    bars: &[Bar],
    step: &Step,
    drawn_cross: Option<CrossKey>,
) -> (bool, bool) {
    let (mut changed, mut want) = (false, false);
    for &input in &step.inputs {
        let c = nav.input(bars, input);
        changed |= c;
        // Wie im Fenster nach jeder Eingabe nachgeschlagen, auch wenn sich
        // die Ansicht schon geändert hat (gleiche Arbeit, Codex S4 R3).
        let cross_moved = Some(cross_key(nav, bars)) != drawn_cross;
        want |= c || cross_moved;
    }
    (changed, want)
}

/// Was das Fadenkreuz trifft; gleich bedeutet: kein neues Bild nötig.
type CrossKey = Option<(usize, usize, i64)>;

/// Was die gemessenen Bilder abdecken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Coverage {
    /// Bewegte, gemessene Bilder je Abschnitt.
    pub moved: [usize; PHASES],
    /// Gemessene Bilder in [`CROSS_PHASE`] beim kleinsten Abstand, in denen
    /// nur das Fadenkreuz wanderte.
    pub cross_only: usize,
    /// Davon ganz herausgezoomt verschoben (Abstand vorher und nachher am
    /// kleinsten Wert).
    pub panned_at_min: usize,
    /// Schritte ohne Änderung von Ansicht und Fadenkreuz (nicht gezeichnet).
    pub skipped: usize,
}

impl Coverage {
    pub fn ok(&self) -> bool {
        self.moved[..CROSS_PHASE]
            .iter()
            .all(|&n| n >= MIN_MOVED_PER_PHASE)
            && self.cross_only >= MIN_CROSS_ONLY
            && self.panned_at_min >= MIN_PANNED_AT_MIN
    }
}

/// Fadenkreuz wie im Fenster: was es in der aktuellen Ansicht trifft.
fn cross_key(nav: &Navigator, bars: &[Bar]) -> CrossKey {
    nav.view()
        .and_then(|v| crosshair::cross_key(bars, v, nav.cursor()))
}

/// Spielt das Skript ohne GPU durch: Abdeckung wie in [`run`].
#[cfg(test)]
pub fn simulate(config: BenchConfig) -> Coverage {
    let chart = Chart::synthetic();
    let axes = Axes::new(&chart, kw_render::metrics());
    let plot = layout_for(&config, &axes).plot;
    let bars = chart.bars;
    let mut nav = Navigator::new(0.25);
    nav.layout(&bars, plot, config.scale);
    let mut coverage = Coverage::default();
    let mut drawn = 0;
    let mut drawn_cross = None;
    for step in script(config.width, config.frames + WARMUP) {
        let before = nav.view().map(|v| v.spacing);
        let (changed, want) = apply_like_window(&mut nav, &bars, &step, drawn_cross);
        if !want {
            coverage.skipped += 1;
            continue;
        }
        drawn_cross = Some(cross_key(&nav, &bars));
        let view = nav.layout(&bars, plot, config.scale);
        drawn += 1;
        if drawn > WARMUP {
            count(
                &mut coverage,
                &step,
                changed,
                before,
                view.spacing,
                plot,
                config.scale,
            );
        }
    }
    coverage
}

/// Aufteilung des Ziels wie im Fenster.
pub(crate) fn layout_for(config: &BenchConfig, axes: &Axes) -> ChartLayout {
    axes.layout(config.width, config.height, config.scale)
}

/// Zählt ein gemessenes Bild: Ansicht bewegt, oder in [`CROSS_PHASE`]
/// beim kleinsten Abstand nur das Fadenkreuz (Codex S4 R2).
fn count(
    c: &mut Coverage,
    step: &Step,
    changed: bool,
    before: Option<i64>,
    after: i64,
    plot: PlotRect,
    scale: f64,
) {
    let (min, _) = kw_core::nav::spacing_limits(plot, scale, BARS);
    if !changed {
        if step.phase == CROSS_PHASE && after == min {
            c.cross_only += 1;
        }
        return;
    }
    c.moved[step.phase] += 1;
    if before == Some(min) && after == min {
        c.panned_at_min += 1;
    }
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
    pub coverage: Coverage,
    pub cpu: Stats,
    pub total: Stats,
    pub rects: (usize, usize),
    pub min_spacing_px: f64,
}

impl Report {
    /// p99 in der Grenze und das Skript hat alle Abschnitte abgedeckt.
    pub fn passed(&self) -> bool {
        self.total.p99 <= LIMIT_MS && self.coverage.ok()
    }

    pub fn text(&self) -> String {
        let c = self.config;
        let line = |name: &str, s: Stats| {
            format!(
                "{name}: p50 {:.3} ms, p90 {:.3} ms, p99 {:.3} ms, max {:.3} ms",
                s.p50, s.p90, s.p99, s.max
            )
        };
        let cov = self.coverage;
        let verdict = match (self.total.p99 <= LIMIT_MS, cov.ok()) {
            (true, true) => "bestanden",
            (false, _) => "nicht bestanden",
            (true, false) => "nicht bestanden, Skript deckt nicht alles ab (mehr Bilder nötig)",
        };
        format!(
            "kerzen-watch Bench (Beweis 7)\n{}\nZiel {} × {} px, Skalierung {}, {} Kerzen, {} Schritte: {} bewegte Bilder gemessen (+{} zum Aufwärmen), {} ohne Änderung übersprungen\nBewegte Bilder je Abschnitt {:?} (mindestens {MIN_MOVED_PER_PHASE} in den ersten {CROSS_PHASE}), ganz herausgezoomt verschoben {} (mindestens {MIN_PANNED_AT_MIN}), nur Fadenkreuz bewegt {} (mindestens {MIN_CROSS_ONLY})\nRechtecke je Bild {} bis {}, kleinster Abstand {:.4} px je Kerze\n{}\n{}\np99 der Arbeitszeit {:.3} ms, Grenze {LIMIT_MS} ms: {verdict}",
            self.adapter,
            c.width,
            c.height,
            c.scale,
            BARS,
            c.frames + WARMUP,
            self.measured,
            WARMUP,
            cov.skipped,
            cov.moved,
            cov.panned_at_min,
            cov.cross_only,
            self.rects.0,
            self.rects.1,
            self.min_spacing_px,
            line("CPU bis Absenden", self.cpu),
            line("Arbeitszeit (CPU + Warten auf die GPU)", self.total),
            self.total.p99,
        )
    }
}

/// Ein Lauf auf dem Hochleistungsadapter, offscreen.
pub fn run(config: BenchConfig) -> Result<Report, String> {
    config.check()?;
    let gpu = Headless::new().map_err(|e| format!("GPU: {e}"))?;
    let info = gpu.adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(format!(
            "Software-Adapter, Messung ohne Aussage: {}",
            gpu::describe(&info)
        ));
    }
    let (device, queue) = (&gpu.device, &gpu.queue);
    offscreen::check_size(&device.limits(), config.width, config.height)?;
    let target = Offscreen::new(device, config.width, config.height, TARGET_FORMAT);
    let mut renderer = Renderer::new(device, queue, TARGET_FORMAT, Palette::default());
    let chart = Chart::synthetic();
    let axes = Axes::new(&chart, kw_render::metrics());
    // Wie jeder neue Chart mit Volumen (Codex Indikatoren R1).
    let mut studies = IndicatorSet::new(&indicators::default_list(), chart.session_rule());
    studies.update(&chart.bars, kw_core::Change::Full);
    let layer = StudyLayer {
        outputs: studies.outputs(),
    };
    let bars = chart.bars;
    let layout = layout_for(&config, &axes);
    let plot = layout.plot;
    let mut nav = Navigator::new(0.25);
    nav.layout(&bars, plot, config.scale);
    let (mut cpu, mut total) = (Vec::new(), Vec::new());
    let (mut fewest, mut most) = (usize::MAX, 0usize);
    let mut min_spacing = f64::INFINITY;
    let mut coverage = Coverage::default();
    let mut drawn = 0;
    let mut drawn_cross = None;
    for step in script(config.width, config.frames + WARMUP) {
        let before = nav.view().map(|v| v.spacing);
        let t0 = Instant::now();
        // Wie im Fenster: ohne Änderung von Ansicht oder Fadenkreuz kein Bild.
        let (changed, want) = apply_like_window(&mut nav, &bars, &step, drawn_cross);
        if !want {
            coverage.skipped += 1;
            continue;
        }
        drawn_cross = Some(cross_key(&nav, &bars));
        let view = nav.layout(&bars, plot, config.scale);
        let decor = Decor {
            studies: Some(&layer),
            ..axes.decor()
        };
        let scene = chart_scene(&bars, &view, &layout, decor, nav.cursor());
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
        drawn += 1;
        if drawn > WARMUP {
            count(
                &mut coverage,
                &step,
                changed,
                before,
                view.spacing,
                plot,
                config.scale,
            );
            cpu.push(t1 - t0);
            total.push(t2 - t0);
            fewest = fewest.min(scene.rects.len());
            most = most.max(scene.rects.len());
            min_spacing = min_spacing.min(view.spacing_px());
        }
    }
    // Ohne gemessenes Bild gäbe es nur NaN und Platzhalter (Codex S3 R3).
    if total.is_empty() {
        return Err(format!(
            "zu wenige bewegte Bilder: {drawn} gezeichnet, {WARMUP} davon zum Aufwärmen nötig; mehr Schritte angeben"
        ));
    }
    Ok(Report {
        adapter: gpu::describe(&info),
        config,
        measured: total.len(),
        coverage,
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

    /// Fadenkreuz im Raster, von der Eingabe bis zur fertigen Szene ohne GPU.
    /// `cargo test --release -p kerzen-watch bench_crosshair_grid -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_crosshair_grid() {
        use crate::pane::{Extras, Pane, compose};
        use kw_core::raster::{Grid, cells};
        let metrics = kw_render::metrics();
        let area = PlotRect {
            x0: 0,
            y0: 0,
            width: 2560,
            height: 1440,
        };
        for (side, n, full) in [
            (1, BARS, true),
            (4, 20_000, false),
            (4, 20_000, true),
            (4, BARS, true),
        ] {
            let cells = cells(area, Grid::new(side, side).unwrap(), 1);
            let mut panes = Vec::new();
            for (i, &cell) in cells.iter().enumerate() {
                let mut chart = Chart::synthetic();
                chart.bars.truncate(n);
                let mut p = Pane::new(i as u64, chart, None, metrics);
                p.raster = side > 1;
                p.view(cell, 1.0).unwrap();
                if full {
                    p.input(Input::Pinch(-10.0), cell, 1.0);
                }
                panes.push(p);
            }
            let visible = panes[0].nav.view().unwrap().drawn_range(n).len();
            let mut times = Vec::new();
            let mut prev = None;
            for i in 0..110 {
                let start = Instant::now();
                let x = 25.0 + f64::from(i * 7 % 450);
                let y = 55.0 + f64::from(i * 3 % 180);
                panes[0].input(Input::CursorMoved { x, y }, cells[0], 1.0);
                let sync = panes[0].sync_time_at(cells[0], 1.0);
                let extras = panes
                    .iter()
                    .enumerate()
                    .map(|(k, p)| Extras {
                        name: Some(format!("SYN{k} · 1m")),
                        show_log: p.shows_log(true),
                        show_grid: true,
                        show_jump: true,
                        show_last_price: true,
                        sync_time: if k == 0 { None } else { sync },
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                let (scene, crosses) = compose(&mut panes, &cells, area, 0, 1.0, &extras);
                std::hint::black_box((&scene, &crosses));
                let elapsed = start.elapsed();
                if i >= 10 {
                    assert_ne!(prev, crosses[0]);
                    times.push(elapsed);
                }
                prev = crosses[0];
            }
            println!(
                "{side}×{side}, {visible}/{n} sichtbar, ms: {:?}",
                Stats::of(&times)
            );
        }
    }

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
    /// der Test läuft: Jeder Abschnitt bewegt genug Bilder, ganz
    /// herausgezoomt wird verschoben, und es wird bis über den Startabstand
    /// hineingezoomt.
    fn script_covers_every_phase_on_both_targets() {
        for (width, height, scale) in [(2880, 5120, 2.0), (2160, 3840, 1.5)] {
            let config = BenchConfig {
                width,
                height,
                scale,
                frames: 3000,
            };
            let cov = simulate(config);
            assert!(cov.ok(), "{width}x{height}: {cov:?}");
            // Fläche wie im Lauf: Fenster ohne Achsen.
            let axes = Axes::new(&Chart::synthetic(), kw_render::metrics());
            let plot = layout_for(&config, &axes).plot;
            assert!(plot.width < width && plot.height < height);
            let (min, _) = kw_core::nav::spacing_limits(plot, scale, BARS);
            assert!(min < SUBPIXEL);
            // Größter Abstand im Skript über dem Startabstand.
            let bars = synthetic_bars(BARS);
            let mut nav = Navigator::new(0.25);
            nav.layout(&bars, plot, scale);
            let mut largest = 0;
            for step in script(width, 3030) {
                apply_like_window(&mut nav, &bars, &step, None);
                largest = largest.max(nav.view().unwrap().spacing);
            }
            assert!(
                largest > (8.0 * scale) as i64 * SUBPIXEL,
                "{width}x{height}"
            );
        }
    }

    /// Codex R2: unsinnige Schrittzahlen werden vor allem anderen abgelehnt.
    #[test]
    fn step_counts_are_bounded() {
        let with = |frames| BenchConfig {
            frames,
            ..BenchConfig::for_this_system(1)
        };
        assert!(with(1).check().is_ok());
        assert!(with(MAX_STEPS).check().is_ok());
        assert!(with(0).check().is_err());
        assert!(with(MAX_STEPS + 1).check().is_err());
        assert!(with(usize::MAX).check().is_err());
    }

    /// Codex R1: Ein kurzer Lauf deckt nicht alles ab und besteht nicht.
    #[test]
    fn a_short_run_does_not_cover_the_script() {
        let config = BenchConfig {
            width: 2880,
            height: 5120,
            scale: 2.0,
            frames: 100,
        };
        assert!(!simulate(config).ok());
    }

    /// Ziehschritte sind ein Bild: Drücken, Bewegen, Loslassen.
    #[test]
    fn a_drag_step_moves_and_leaves_no_drag_behind() {
        let steps = script(2880, 4000);
        let drag = steps
            .iter()
            .find(|s| s.inputs.contains(&Input::Press))
            .unwrap();
        assert_eq!(drag.phase, 3);
        assert_eq!(drag.inputs.last(), Some(&Input::Release));
    }

    #[test]
    fn report_passes_only_below_the_limit_and_with_coverage() {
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
            coverage: Coverage {
                moved: [MIN_MOVED_PER_PHASE; PHASES],
                cross_only: MIN_CROSS_ONLY,
                panned_at_min: MIN_PANNED_AT_MIN,
                skipped: 0,
            },
        };
        assert!(r.passed());
        assert!(r.text().contains(": bestanden"));
        r.total = stats(6.91);
        assert!(!r.passed());
        assert!(r.text().contains("nicht bestanden"));
        r.total = stats(1.0);
        r.coverage.moved[2] -= 1;
        assert!(!r.passed());
        assert!(r.text().contains("deckt nicht alles ab"));
        r.coverage.moved[2] += 1;
        r.coverage.cross_only -= 1;
        assert!(!r.passed());
    }
}
